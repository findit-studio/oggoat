//! FLAC in Ogg (RFC 9639, section 10.1).
//!
//! # The headers
//!
//! Two. The first packet is the mapping's own, of 51 bytes: `0x7F FLAC`,
//! the mapping's version 1.0, the count of the header packets after it,
//! the `fLaC` signature, and the STREAMINFO block behind its block header
//! ([`StreamInfo::first_packet`]). It stands alone on the stream's first
//! page, which is so always 79 bytes. The second is the comment as a
//! metadata block of type 4, marked the last block, ending its page, so
//! that the first frame begins a fresh one. An encoder hands over the
//! STREAMINFO block as its extradata ([`StreamInfo::from_extradata`]).
//!
//! A comment longer than a page — one with a picture in it — is continued
//! across pages, and every one of them states zero: RFC 9639 has the
//! header pages' position "MUST be 0", which is more particular than
//! RFC 3533's no position on a page no packet ends on (section 6).
//! FFmpeg's reader and symphonia's read it so.
//!
//! # The position
//!
//! The samples through a packet's end, at the stream's sample rate, each
//! packet one frame. A frame's header states the samples of its block,
//! and the [`Timeline`] counts by them: a position is the one before it
//! and the block size, whatever duration the caller states, or none. A
//! stated duration is held to the block size — a frame is never cut
//! short, an encoder codes its last block short — and each frame is
//! presented where the one before it ended
//! ([`PacketRefusal::DurationDisagrees`], [`PacketRefusal::Gap`],
//! [`PacketRefusal::Overlap`]).
//!
//! A packet that does not open with a frame's header is refused by name
//! ([`PacketRefusal::FlacNotAFrame`]) — the packet of no bytes FFmpeg's
//! encoder ends with among them, which carries a STREAMINFO to rewrite
//! and no frame — and so is a frame of another stream than the
//! STREAMINFO's: of another sample rate, channel count or bit depth, or
//! of a block past the greatest it states
//! ([`PacketRefusal::FlacOtherStream`]).
//!
//! # One frame a packet
//!
//! A packet is one frame (RFC 9639, section 10.1), and the position counts
//! one. libavformat's reader of FLAC's own files hands over more in one
//! packet where its parser does not read a frame's header: it takes the
//! frame for the end of the one before. So each frame whose number takes
//! seven bytes ([below](self#the-number-a-frame-codes)) lies in the packet
//! of the last frame of six, whose header and duration are that one
//! frame's. Written so, the file would state that frame's samples alone,
//! libFLAC would play them all, and FFmpeg none after the first frame's. A
//! packet with a second frame in it is refused by name
//! ([`PacketRefusal::FlacSecondFrame`]); it is not taken apart.
//!
//! A frame does not state its length, and what it codes may look like a
//! header, so a second frame is known by all of these together: a sync
//! code; behind it a whole header, its checksum right, of a frame of this
//! stream; the number that follows the first frame's; and right before it
//! the end of the first frame, by the checksum of sixteen bits that closes
//! a frame. That checksum alone does not tell: it closes over two whole
//! frames as it does over one. The sync code is looked for over the whole
//! packet, sixty-four bytes at a time, and the rest is read only where one
//! stands.
//!
//! What is left to chance. Were a frame's coded bytes uniform and
//! independent, it would be taken for two at any one of its bytes with a
//! chance of 1.15 × 2⁻⁵⁷ at most, one in 1.25 × 10¹⁷. That is the sum over
//! every header this reader takes there, of the stream that leaves it the
//! most: both sync codes; the four layouts of two channels; the depth
//! stated or left to the STREAMINFO; every block up to the greatest a
//! STREAMINFO can state; 48 kHz in each of the five ways a header has; a
//! number below 128, in one byte or in more than it needs; then a right
//! checksum of eight bits, a first subframe of one of the 39 types, and
//! the checksum of sixteen bits closing over the bytes before. Each byte
//! more that the number needs makes it 256 times rarer, and one channel,
//! or more than two, four times. Coded sound need not fall so: a frame
//! that keeps its samples verbatim carries the PCM as it is, and PCM
//! chosen for the purpose makes a frame that FFmpeg decodes as one be
//! refused as two. A second frame whose header is damaged, or whose
//! number does not follow, is not found, and neither are other bytes
//! behind a frame.
//!
//! # The number a frame codes
//!
//! A frame states where it begins a second time, in its own header: the
//! number of its first sample, where the blocks are of sizes of their own,
//! or its own number, where they are all of one size but the last (RFC
//! 9639, section 9.1.5). libFLAC reads it, whatever the pages state, and
//! puts silence where a number jumps. So each frame after the first is
//! held to begin, by its number, where the one before it ended by its own
//! ([`PacketRefusal::FlacNumber`]): a frame left out, one written twice,
//! one out of its order, or one after a short block of a stream of one
//! block size is refused.
//!
//! The number of the first frame is any: the frames of a cut keep the
//! numbers their encoder gave them, and every reader plays such a stream
//! whole, from zero. libFLAC alone seeks by the numbers
//! (`FLAC__stream_decoder_seek_absolute`): in a stream whose first frame is
//! not numbered from zero, it lands that many samples elsewhere, or fails.
//! The packets are the caller's bytes and are written as they are, and the
//! stream is reported by name ([`Uncarried::FlacNumberedFrom`]); encoded
//! again, its frames are numbered from zero.
//!
//! A number past 31 bits, a sample's some twelve hours into a recording of
//! blocks of sizes of their own, is coded in seven bytes (RFC 9639, section
//! 9.1.5). Such a frame is a frame, which libFLAC decodes; FFmpeg's reader
//! takes no number of seven bytes, and gives the packet the duration of
//! the last frame it read a header of, which is another's where the block
//! size changes — and decodes none of them. It is refused by name
//! ([`PacketRefusal::FlacNumberUnread`]).
//!
//! What a number counts is read as libFLAC reads it: samples, where the
//! frame's header says the block sizes vary or the STREAMINFO states two
//! of them; or else blocks of the size the STREAMINFO states.
//!
//! A STREAMINFO block states the samples the stream holds, or zero where
//! they are not known ([`StreamInfo::total_samples`]): FFmpeg's encoder
//! hands its block over so, and states them in the block it hands over
//! at its end, which a file it has finished holds. Other than zero, they
//! are held to the stream written: a frame that ends past them is refused
//! by name ([`PacketRefusal::FlacPastTotal`]), and so is the end of a
//! stream short of them ([`EndRefusal::FlacShortOfTotal`]), which leaves
//! the track open. A reader takes the stream's length from the block and
//! plays the samples of its frames, and the block's MD5 of the samples
//! is of every one of them: a stream of other samples than the block
//! states is one no reader reads as both.
//!
//! The MD5 is not this crate's to count: that would mean decoding the
//! frames. It is written as handed over, and a caller that writes other
//! samples than the block was handed over with — a stream cut short —
//! restates the block ([`StreamInfo::with_total_samples`]): the samples
//! it writes, or zero, and the MD5 zeroed, which states that it is not
//! known (RFC 9639, section 8.2) and which libFLAC does not check — unless
//! the caller knows the MD5 of exactly the samples it writes. libFLAC
//! checks an MD5 stated against the samples it decodes, and fails a file
//! of others. A block that states no total and an MD5 — which no encoder
//! hands over: FFmpeg's states both or neither — is reported by name
//! ([`Uncarried::FlacMd5WithoutTotal`]).
//!
//! A muxer over a sink that seeks restates the block itself
//! ([`Sink::Seekable`]): the stream's first page states no total and no
//! MD5 until the track ends, and is then written again of the block as
//! handed over, where the stream holds the samples it states, or of the
//! samples written and no MD5 — reported, where the block stated either
//! ([`Uncarried::FlacRestated`]) — and of no total past the 36 bits the
//! block counts in, reported too ([`Uncarried::FlacTotalUnstated`]). Such
//! a stream is held to no total.
//!
//! [`Uncarried::FlacMd5WithoutTotal`]: crate::mux::Uncarried::FlacMd5WithoutTotal
//! [`Uncarried::FlacNumberedFrom`]: crate::mux::Uncarried::FlacNumberedFrom
//! [`Uncarried::FlacRestated`]: crate::mux::Uncarried::FlacRestated
//! [`Uncarried::FlacTotalUnstated`]: crate::mux::Uncarried::FlacTotalUnstated
//! [`Sink::Seekable`]: crate::mux::Sink::Seekable
//!
//! A stream begins at zero: a first frame presented elsewhere is refused
//! by name ([`PacketRefusal::FlacStartsElsewhere`]). FFmpeg's reader reads
//! every FLAC stream from zero, whatever its first page of frames states
//! — its own writer's file of a stream that begins late among them, as
//! `a_flac_stream_that_begins_late_is_refused` holds — so that no page
//! carries a later start to it.

use super::{
  EndRefusal, HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, end_of, follows, position_of,
};
use crate::page::Placement;

/// The bytes of a STREAMINFO block.
pub(crate) const STREAMINFO_BYTES: usize = 34;

/// The bytes of the mapping's first packet.
pub(crate) const FIRST_PACKET_BYTES: usize = 51;

/// The bytes of the block header a comment packet opens with.
pub(crate) const COMMENT_PREFIX_BYTES: usize = 4;

/// The most bytes a comment block holds: its length is 24 bits.
pub(crate) const COMMENT_BYTES_MAX: usize = 0x00FF_FFFF;

/// The block header of a comment of `bytes` bytes, the stream's last
/// metadata block: type 4, its flag set, and the length, most significant
/// byte first.
pub const fn comment_prefix(bytes: usize) -> Result<[u8; COMMENT_PREFIX_BYTES], HeaderRefusal> {
  if bytes > COMMENT_BYTES_MAX {
    return Err(HeaderRefusal::FlacCommentTooLong { bytes });
  }
  Ok([0x84, (bytes >> 16) as u8, (bytes >> 8) as u8, bytes as u8])
}

/// A stream's STREAMINFO block, judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamInfo {
  block: [u8; STREAMINFO_BYTES],
  /// The bytes the extradata held after the block.
  unwritten: usize,
}

impl StreamInfo {
  /// The STREAMINFO block an encoder handed over: its 34 bytes bare, as
  /// FFmpeg's encoder hands them, or behind `fLaC` and the block's
  /// header, as Matroska stores them. Refused by name where it is
  /// neither, or one no FLAC stream has
  /// ([`HeaderRefusal::FlacStreamInfo`]).
  ///
  /// Matroska keeps the stream's other metadata blocks behind it — a seek
  /// table, a picture, an application's — and they are not written: the
  /// stream's headers are this block and the track's comment. How many
  /// bytes were left behind is kept ([`Self::unwritten_bytes`]).
  pub fn from_extradata(extradata: &[u8]) -> Result<Self, HeaderRefusal> {
    let (block, unwritten) = match extradata {
      [b'f', b'L', b'a', b'C', kind, 0, 0, 34, stored @ ..] if kind & 0x7F == 0 => (
        stored.get(..STREAMINFO_BYTES),
        stored.len().saturating_sub(STREAMINFO_BYTES),
      ),
      bare => (Some(bare), 0),
    };
    let block: [u8; STREAMINFO_BYTES] = block
      .and_then(|block| block.try_into().ok())
      .ok_or(HeaderRefusal::FlacStreamInfo)?;
    let info = Self { block, unwritten };
    let (least, most) = info.block_sizes();
    if info.sample_rate() == 0 || least < 16 || least > most || info.bits() < 4 {
      return Err(HeaderRefusal::FlacStreamInfo);
    }
    Ok(info)
  }

  /// The least and the most samples of a block, the stream's last block
  /// left out of the least.
  const fn block_sizes(&self) -> (u16, u16) {
    let [a, b, c, d, ..] = self.block;
    (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]))
  }

  /// Whether the block states two block sizes, of which libFLAC takes each
  /// frame's number for its first sample's, whatever its header says.
  const fn counts_samples(&self) -> bool {
    let (least, most) = self.block_sizes();
    least != most
  }

  /// The bits of a sample: five bits, less one.
  const fn bits(&self) -> u8 {
    ((self.block[12] & 1) << 4 | self.block[13] >> 4) + 1
  }

  /// The bytes of the metadata blocks the extradata held after the
  /// STREAMINFO block, which no page of the stream holds: zero of a bare
  /// block.
  pub const fn unwritten_bytes(&self) -> usize {
    self.unwritten
  }

  /// The sample rate: 20 bits from the block's tenth byte.
  pub const fn sample_rate(&self) -> u32 {
    (self.block[10] as u32) << 12 | (self.block[11] as u32) << 4 | (self.block[12] as u32) >> 4
  }

  /// The channels: three bits, less one.
  pub const fn channels(&self) -> u8 {
    ((self.block[12] >> 1) & 7) + 1
  }

  /// The stream's clock: its sample rate.
  pub const fn tick_rate(&self) -> TickRate {
    TickRate::new(self.sample_rate(), 1)
  }

  /// The mapping's first packet, which states that `headers` header
  /// packets follow it.
  pub fn first_packet(&self, headers: u16) -> [u8; FIRST_PACKET_BYTES] {
    let mut packet = [0; FIRST_PACKET_BYTES];
    packet[..5].copy_from_slice(b"\x7FFLAC");
    packet[5] = 1;
    packet[6] = 0;
    packet[7..9].copy_from_slice(&headers.to_be_bytes());
    packet[9..13].copy_from_slice(b"fLaC");
    // The STREAMINFO block's header: type 0, not the last, 34 bytes.
    packet[13..17].copy_from_slice(&[0, 0, 0, STREAMINFO_BYTES as u8]);
    packet[17..].copy_from_slice(&self.block);
    packet
  }

  /// The samples of each channel the stream holds, as the block states
  /// them: 36 bits from the low four of its fourteenth byte. Zero states
  /// that they are not known — FFmpeg's encoder hands over its block so,
  /// and states them when it has ended — and other than zero they are held
  /// to the stream written ([`PacketRefusal::FlacPastTotal`],
  /// [`EndRefusal::FlacShortOfTotal`]).
  pub const fn total_samples(&self) -> u64 {
    ((self.block[13] & 0x0F) as u64) << 32
      | u32::from_be_bytes([
        self.block[14],
        self.block[15],
        self.block[16],
        self.block[17],
      ]) as u64
  }

  /// The MD5 of the stream's samples the block states (RFC 9639,
  /// section 8.2): its last sixteen bytes, all zero where it is not
  /// known.
  pub const fn md5(&self) -> [u8; 16] {
    let mut md5 = [0; 16];
    let mut at = 0;
    while at < md5.len() {
      md5[at] = self.block[STREAMINFO_BYTES - 16 + at];
      at += 1;
    }
    md5
  }

  /// The block restated of a stream of `total` samples of each channel —
  /// zero, where they are not known — and of samples whose MD5 is `md5`,
  /// or none known: of `None` the block's MD5 is zeroed, which states
  /// that (RFC 9639, section 8.2), in the same step. A caller that writes
  /// other samples than the block was handed over with — a stream cut
  /// short of them, or run on past them — restates both, or a reader
  /// takes the stream's length or its samples' MD5 from the block and
  /// finds others ([`PacketRefusal::FlacPastTotal`],
  /// [`EndRefusal::FlacShortOfTotal`]); this crate cannot count the MD5
  /// itself, which would mean decoding the frames. Refused by name past
  /// the 36 bits the block states a total in
  /// ([`HeaderRefusal::FlacTotalTooLarge`]).
  pub const fn with_total_samples(
    mut self,
    total: u64,
    md5: Option<[u8; 16]>,
  ) -> Result<Self, HeaderRefusal> {
    if total >> 36 != 0 {
      return Err(HeaderRefusal::FlacTotalTooLarge { total });
    }
    self.block[13] = self.block[13] & 0xF0 | (total >> 32) as u8;
    let low = (total as u32).to_be_bytes();
    let md5 = match md5 {
      Some(md5) => md5,
      None => [0; 16],
    };
    let mut at = 0;
    while at < 4 {
      self.block[14 + at] = low[at];
      at += 1;
    }
    let mut at = 0;
    while at < md5.len() {
      self.block[STREAMINFO_BYTES - 16 + at] = md5[at];
      at += 1;
    }
    Ok(self)
  }

  /// The block of a stream that ended `written` samples in: itself,
  /// where it states them, or else restated to them and no MD5 — the
  /// MD5 it states is of samples the stream does not hold — or to no
  /// total and no MD5 past the 36 bits it counts in. A block of no total
  /// is restated whatever was written, so that it states the samples,
  /// and no MD5 of samples it did not count.
  #[cfg(feature = "alloc")]
  pub(crate) fn ended_at(self, written: u64) -> Self {
    if written != 0 && written == self.total_samples() {
      return self;
    }
    self
      .with_total_samples(written, None)
      .unwrap_or(self.unknown())
  }

  /// The block restated to no total and no MD5: what is known of a
  /// stream before its end.
  #[cfg(feature = "alloc")]
  pub(crate) const fn unknown(mut self) -> Self {
    self.block[13] &= 0xF0;
    let mut at = 14;
    while at < STREAMINFO_BYTES {
      self.block[at] = 0;
      at += 1;
    }
    self
  }

  /// The timeline of the stream this block opens.
  pub const fn timeline(&self) -> Timeline {
    Timeline {
      info: *self,
      last: None,
    }
  }
}

/// What a frame's header states (RFC 9639, section 9.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Header {
  /// The samples of each channel the frame holds: its block size.
  samples: u32,
  /// The number the frame codes, of its first sample or of itself.
  number: u64,
  /// Whether the number takes seven bytes, which FFmpeg's reader does not
  /// read.
  long: bool,
  /// Whether the header says that the stream's block sizes vary.
  varies: bool,
  channels: u8,
  /// `None`, of either, where the header leaves it to the STREAMINFO.
  rate: Option<u32>,
  bits: Option<u8>,
}

impl Header {
  /// The header `packet` opens with, or `None` where it opens with none.
  ///
  /// It is held to the sync code `0xFFF8` or `0xFFF9`; a block size, a
  /// sample rate, a channel assignment and a bit depth that are not
  /// reserved, and the reserved bit clear; a coded number of seven bytes
  /// at most, and of six where it is the frame's own (RFC 9639, section
  /// 9.1.5); and the checksum of the header's own bytes, which ends it.
  /// The first subframe behind it is of a type that is not reserved,
  /// which FFmpeg's reader takes no header without.
  fn read(packet: &[u8], info: &StreamInfo) -> Option<Self> {
    let [0xFF, blocking @ (0xF8 | 0xF9), sizes, layout, coded @ ..] = packet else {
      return None;
    };
    let channels = match layout >> 4 {
      independent @ 0..=7 => independent + 1,
      // Left and side, side and right, middle and side.
      8..=10 => 2,
      _ => return None,
    };
    let bits = match layout >> 1 & 7 {
      0 => None,
      3 => return None,
      code => Some([8, 12, 0, 16, 20, 24, 32][usize::from(code) - 1]),
    };
    if layout & 1 != 0 {
      return None;
    }
    // The number, as UTF-8 codes a character, extended to seven bytes.
    let varies = blocking & 1 != 0;
    let (&first, mut rest) = coded.split_first()?;
    let more = match first.leading_ones() {
      0 => 0,
      ones @ 2..=6 => ones - 1,
      7 if varies || info.counts_samples() => 6,
      _ => return None,
    };
    let mut number = u64::from(first) & (0x7F >> more);
    for _ in 0..more {
      let byte = take(&mut rest, 1)?;
      if byte >> 6 != 0b10 {
        return None;
      }
      number = number << 6 | u64::from(byte & 0x3F);
    }
    // A block size too uncommon for the four bits, less one, in a byte or
    // in two; then a sample rate too uncommon, in a byte or in two.
    let samples = match sizes >> 4 {
      0 => return None,
      1 => 192,
      code @ 2..=5 => 576 << (code - 2),
      code @ 6..=7 => take(&mut rest, code - 5)? + 1,
      code => 256 << (code - 8),
    };
    let rate = match sizes & 0x0F {
      0 => None,
      12 => Some(take(&mut rest, 1)? * 1000),
      13 => Some(take(&mut rest, 2)?),
      14 => Some(take(&mut rest, 2)? * 10),
      15 => return None,
      code => Some(RATES[usize::from(code) - 1]),
    };
    let covered = packet.len() - rest.len();
    let sum = take(&mut rest, 1)?;
    // The first subframe's header: a bit of zero, and six of its type — a
    // constant, the samples, a fixed predictor of an order to four, or a
    // linear one — and one of the bits it wastes.
    let subframe = matches!(take(&mut rest, 1)? >> 1, 0 | 1 | 8..=12 | 32..=63);
    (u32::from(crc8(&packet[..covered])) == sum && subframe).then_some(Self {
      samples,
      number,
      long: more == 6,
      varies,
      channels,
      rate,
      bits,
    })
  }

  /// Whether the frame is one of the stream `info` states.
  fn is_of(&self, info: &StreamInfo) -> bool {
    self.samples <= u32::from(info.block_sizes().1)
      && self.channels == info.channels()
      && self.rate.is_none_or(|rate| rate == info.sample_rate())
      && self.bits.is_none_or(|bits| bits == info.bits())
  }

  /// The number of the frame's first sample, by the number it codes, as
  /// libFLAC reads it (`read_frame_header_`, `stream_decoder.c` in
  /// libFLAC 1.5.0).
  fn first_sample(&self, info: &StreamInfo) -> u64 {
    if self.varies || info.counts_samples() {
      self.number
    } else {
      self.number * u64::from(info.block_sizes().1)
    }
  }

  /// Where a second frame begins in `packet`, which this header opens, and
  /// the sample it codes to begin at: the first place where the header of
  /// a frame of the stream stands that codes the number after this one's,
  /// and the bytes before it are a whole frame, its checksum closing it
  /// ([the module](self#one-frame-a-packet)).
  fn second_frame(&self, packet: &[u8], info: &StreamInfo) -> Option<(usize, u64)> {
    let follows = self.first_sample(info) + u64::from(self.samples);
    // The bytes the checksum of 16 bits has covered: no byte is summed
    // twice, however many places pass for a header.
    let (mut sum, mut summed) = (0, 0);
    let mut from = 1;
    while let Some(at) = next_sync(packet, from) {
      from = at + 1;
      let follows_on = Self::read(&packet[at..], info)
        .is_some_and(|next| next.is_of(info) && next.first_sample(info) == follows);
      if follows_on {
        sum = crc16(sum, &packet[summed..at]);
        summed = at;
        if sum == 0 {
          return Some((at, follows));
        }
      }
    }
    None
  }
}

/// Where the next sync code of a frame begins in `bytes`, from `from` on:
/// `0xFFF8` or `0xFFF9`.
///
/// Whole blocks are asked first whether they hold one at all, by byte
/// operations alone, which the compiler makes wide: a frame holds none but
/// its own in all but a few.
fn next_sync(bytes: &[u8], from: usize) -> Option<usize> {
  const BLOCK: usize = 64;
  let is_sync = |first: u8, second: u8| (first == 0xFF) & (second & 0xFE == 0xF8);
  let mut rest = bytes.get(from..)?;
  while let Some(pairs) = rest.get(..=BLOCK) {
    let held = pairs[..BLOCK]
      .iter()
      .zip(&pairs[1..])
      .fold(0, |held, (&first, &second)| {
        held | u8::from(is_sync(first, second))
      });
    if held != 0 {
      break;
    }
    rest = &rest[BLOCK..];
  }
  let nth = rest.windows(2).position(|pair| is_sync(pair[0], pair[1]))?;
  Some(bytes.len() - rest.len() + nth)
}

/// The sample rates a frame's header has a code for, from the code 1.
const RATES: [u32; 11] = [
  88_200, 176_400, 192_000, 8_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000,
];

/// The next `bytes` bytes of `rest`, most significant first, `rest` moved
/// past them.
fn take(rest: &mut &[u8], bytes: u8) -> Option<u32> {
  let (taken, after) = rest.split_at_checked(usize::from(bytes))?;
  *rest = after;
  Some(
    taken
      .iter()
      .fold(0, |value, &byte| value << 8 | u32::from(byte)),
  )
}

/// The checksum a frame's header ends with, of the bytes before it: eight
/// bits, of the polynomial x⁸ + x² + x + 1, from zero.
fn crc8(bytes: &[u8]) -> u8 {
  bytes.iter().fold(0, |sum, &byte| {
    (0..8).fold(sum ^ byte, |sum, _| {
      if sum & 0x80 != 0 {
        sum << 1 ^ 0x07
      } else {
        sum << 1
      }
    })
  })
}

/// The checksum a frame ends with, of the bytes before it, `sum` the one of
/// those before `bytes`: sixteen bits, of the polynomial x¹⁶ + x¹⁵ + x² + 1,
/// from zero. Over a whole frame, its own checksum the last two bytes, it is
/// zero.
fn crc16(sum: u16, bytes: &[u8]) -> u16 {
  bytes.iter().fold(sum, |sum, &byte| {
    (0..8).fold(sum ^ u16::from(byte) << 8, |sum, _| {
      if sum & 0x8000 != 0 {
        sum << 1 ^ 0x8005
      } else {
        sum << 1
      }
    })
  })
}

/// The position rule: see [the module](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
  /// The block of the stream: what its frames are held to.
  info: StreamInfo,
  /// Where the last packet ended: in ticks, and by the number it coded.
  last: Option<(i64, u64)>,
}

impl Timeline {
  /// The time a page's position states, in ticks: where the last packet
  /// it completes ends.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) fn ticks_through(&self, position: u64) -> i64 {
    i64::try_from(position).unwrap_or(i64::MAX)
  }

  /// The sample the stream's first frame codes itself to begin at, of a
  /// timeline after it: what libFLAC seeks past the sample asked for
  /// ([the module](self#the-number-a-frame-codes)).
  #[cfg(feature = "alloc")]
  pub(crate) const fn numbered_from(&self) -> u64 {
    match self.last {
      // A stream begins at zero, and its frames' numbers follow them.
      Some((end, number)) => number - end as u64,
      None => 0,
    }
  }

  /// Whether the stream may end where it stands: where its STREAMINFO
  /// states its samples, once it holds them all
  /// ([`EndRefusal::FlacShortOfTotal`]).
  pub const fn end(&self) -> Result<(), EndRefusal> {
    // A stream begins at zero, so its last end is its samples.
    let written = match self.last {
      Some((last, _)) => last as u64,
      None => 0,
    };
    let total = self.info.total_samples();
    if total != 0 && written != total {
      return Err(EndRefusal::FlacShortOfTotal { written, total });
    }
    Ok(())
  }

  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let header = Header::read(packet.data(), &self.info).ok_or(PacketRefusal::FlacNotAFrame)?;
    if !header.is_of(&self.info) {
      return Err(PacketRefusal::FlacOtherStream);
    }
    if header.long {
      return Err(PacketRefusal::FlacNumberUnread {
        coded: header.number,
      });
    }
    if let Some((at, coded)) = header.second_frame(packet.data(), &self.info) {
      return Err(PacketRefusal::FlacSecondFrame { at, coded });
    }
    let samples = u64::from(header.samples);
    if let Some(stated) = packet.duration()
      && stated != samples
    {
      return Err(PacketRefusal::DurationDisagrees { stated, samples });
    }
    let coded = header.first_sample(&self.info);
    match self.last {
      Some((last, expected)) => {
        follows(last, packet.pts())?;
        if coded != expected {
          return Err(PacketRefusal::FlacNumber { expected, coded });
        }
      }
      // FFmpeg's reader times a FLAC stream's first frame at zero, and
      // the frames after it on its page one after the other from there,
      // whatever the page states: a stream that begins elsewhere is read
      // as one that begins at zero.
      None if packet.pts() != 0 => {
        return Err(PacketRefusal::FlacStartsElsewhere { pts: packet.pts() });
      }
      None => {}
    }
    let unrepresentable = PacketRefusal::Unrepresentable {
      pts: packet.pts(),
      duration: samples,
    };
    let end = end_of(packet.pts(), samples).ok_or(unrepresentable)?;
    let position = position_of(end, 0).ok_or(unrepresentable)?;
    let total = self.info.total_samples();
    if total != 0 && end as u64 > total {
      return Err(PacketRefusal::FlacPastTotal { end, total });
    }
    Ok((
      Self {
        info: self.info,
        last: Some((end, coded + samples)),
      },
      Placed {
        position,
        placement: Placement::Shared,
        start: packet.pts(),
        end,
        ends: false,
      },
    ))
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// A STREAMINFO block of `channels` channels at `rate` Hz, 16 bits, in
  /// blocks of 4608 samples.
  pub(crate) fn streaminfo(channels: u8, rate: u32) -> [u8; STREAMINFO_BYTES] {
    let mut block = [0; STREAMINFO_BYTES];
    block[..4].copy_from_slice(&[0x12, 0x00, 0x12, 0x00]);
    block[10] = (rate >> 12) as u8;
    block[11] = (rate >> 4) as u8;
    block[12] = ((rate & 0xF) as u8) << 4 | (channels - 1) << 1;
    block[13] = 0xF0;
    block
  }

  /// A frame's header, and a byte after it: a block of `samples` samples,
  /// stated in the four bits where they have a code and after the coded
  /// number where they have none, the frame's number `number`, two
  /// channels of 16 bits at 44.1 kHz, the blocks of one size.
  pub(crate) fn frame(samples: u32, number: u64) -> Vec<u8> {
    headed([0xF8, 9, 0x18], samples, number)
  }

  /// A frame's header, and a byte after it, of the second byte, the
  /// sample rate's code, and the fourth byte given.
  fn headed([blocking, rate, layout]: [u8; 3], samples: u32, number: u64) -> Vec<u8> {
    let code = match samples {
      192 => 1,
      576 | 1152 | 2304 | 4608 => 2 + (samples / 576).trailing_zeros() as u8,
      256..=32_768 if samples.is_power_of_two() => 8 + (samples / 256).trailing_zeros() as u8,
      1..=255 => 6,
      _ => 7,
    };
    let mut frame = vec![0xFF, blocking, code << 4 | rate, layout];
    // The number, as UTF-8 extended to 36 bits codes it.
    match number {
      0..0x80 => frame.push(number as u8),
      _ => {
        let bytes = (2..=7)
          .find(|bytes| number < 1 << (5 * bytes + 1))
          .expect("within 36 bits");
        frame.push((0xFF00u16 >> bytes) as u8 | (number >> (6 * (bytes - 1))) as u8);
        for byte in (0..bytes - 1).rev() {
          frame.push(0x80 | (number >> (6 * byte)) as u8 & 0x3F);
        }
      }
    }
    match code {
      6 => frame.push((samples - 1) as u8),
      7 => frame.extend_from_slice(&((samples - 1) as u16).to_be_bytes()),
      _ => {}
    }
    frame.push(crc8(&frame));
    // A subframe of the samples themselves.
    frame.push(2);
    frame
  }

  /// **The extradata is the STREAMINFO block, bare or as Matroska stores
  /// it**, and its fields read as the format packs them. The blocks
  /// Matroska keeps behind it are not written, and are counted.
  #[test]
  fn the_extradata_is_the_streaminfo_block() {
    let block = streaminfo(2, 44_100);
    let bare = StreamInfo::from_extradata(&block).expect("a bare block");
    assert_eq!(bare.sample_rate(), 44_100);
    assert_eq!(bare.channels(), 2);
    assert_eq!(bare.tick_rate(), TickRate::new(44_100, 1));
    assert_eq!(bare.unwritten_bytes(), 0);
    for kind in [0x00, 0x80] {
      let mut stored: Vec<u8> = vec![b'f', b'L', b'a', b'C', kind, 0, 0, 34];
      stored.extend_from_slice(&block);
      let alone = StreamInfo::from_extradata(&stored).expect("a stored block");
      assert_eq!(alone, bare);
      // Matroska keeps the blocks after it too: a padding block of three
      // bytes behind its header.
      stored.extend_from_slice(&[0x81, 0, 0, 3, 0, 0, 0]);
      let behind = StreamInfo::from_extradata(&stored).expect("a stored block");
      assert_eq!(behind.unwritten_bytes(), 7);
      assert_eq!(behind.first_packet(1), bare.first_packet(1));
    }
    assert_eq!(
      StreamInfo::from_extradata(&streaminfo(8, 655_350)).map(|i| i.channels()),
      Ok(8)
    );
  }

  /// **Extradata that is no STREAMINFO block is refused by name**: of
  /// another length, bare; cut short behind its signature; or of no
  /// sample rate, of blocks of fewer than 16 samples or of more at least
  /// than at most, or of samples of 3 bits, where 4 are taken.
  #[test]
  fn extradata_that_is_no_streaminfo_block_is_refused() {
    let block = streaminfo(2, 44_100);
    for bytes in [&block[..33], &[0u8; 35][..], &[][..]] {
      assert_eq!(
        StreamInfo::from_extradata(bytes),
        Err(HeaderRefusal::FlacStreamInfo)
      );
    }
    let mut stored: Vec<u8> = vec![b'f', b'L', b'a', b'C', 0, 0, 0, 34];
    stored.extend_from_slice(&block[..30]);
    assert_eq!(
      StreamInfo::from_extradata(&stored),
      Err(HeaderRefusal::FlacStreamInfo)
    );
    assert_eq!(
      StreamInfo::from_extradata(&streaminfo(2, 0)),
      Err(HeaderRefusal::FlacStreamInfo)
    );
    for (least, most, bits, taken) in [
      (16, 16, 4, true),
      (16, 17, 4, true),
      (15, 16, 4, false),
      (17, 16, 4, false),
      (16, 16, 3, false),
    ] {
      let mut block = streaminfo(2, 44_100);
      block[..4].copy_from_slice(&[0, least, 0, most]);
      block[12] &= 0xFE;
      block[13] = (bits - 1) << 4;
      assert_eq!(StreamInfo::from_extradata(&block).is_ok(), taken);
    }
  }

  /// **The first packet is the mapping's 51 bytes**: the signature, the
  /// version, the count of headers, `fLaC`, and the block behind its
  /// header (RFC 9639, table 24).
  #[test]
  fn the_first_packet_is_the_mappings_51_bytes() {
    let block = streaminfo(1, 48_000);
    let packet = StreamInfo::from_extradata(&block)
      .expect("a block")
      .first_packet(1);
    assert_eq!(packet[..9], [0x7F, b'F', b'L', b'A', b'C', 1, 0, 0, 1]);
    assert_eq!(&packet[9..13], b"fLaC");
    assert_eq!(packet[13..17], [0, 0, 0, 34]);
    assert_eq!(packet[17..], block);
  }

  /// **A comment block's header states its type, that it is the last,
  /// and its length in 24 bits**, past which it is refused by name.
  #[test]
  fn a_comment_blocks_header_states_its_length() {
    assert_eq!(comment_prefix(0), Ok([0x84, 0, 0, 0]));
    assert_eq!(comment_prefix(0x01_02_03), Ok([0x84, 1, 2, 3]));
    assert_eq!(
      comment_prefix(COMMENT_BYTES_MAX),
      Ok([0x84, 0xFF, 0xFF, 0xFF])
    );
    assert_eq!(
      comment_prefix(COMMENT_BYTES_MAX + 1),
      Err(HeaderRefusal::FlacCommentTooLong {
        bytes: COMMENT_BYTES_MAX + 1
      })
    );
  }

  /// **A frame's header is read field by field**: its block size by each
  /// of the codes its four bits have, and in the byte or the two after
  /// the coded number (RFC 9639, section 9.1.1), whatever bytes that
  /// number takes; its number, through the 31 bits of six bytes; its
  /// sample rate by each code, and in the bytes after the block size; its
  /// channels, its bit depth, and whether the block sizes vary.
  #[test]
  fn a_frames_header_is_read_field_by_field() {
    // A subframe of the samples themselves behind each.
    let info = StreamInfo::from_extradata(&streaminfo(2, 44_100)).expect("a block");
    let read = |packet: &[u8]| Header::read(&[packet, &[2]].concat(), &info).expect("a frame");
    // The four frames RFC 9639 walks through, header checksums and all
    // (appendix D.1.4, D.2.7, D.2.8 and D.3.4): blocks of 1, 16, 3 and 24
    // samples, each stated in a byte after the frame's number.
    for (header, samples, number, channels, rate, bits) in [
      ([0xFF, 0xF8, 0x69, 0x18, 0, 0x00, 0xBF], 1, 0, 2, 44_100, 16),
      (
        [0xFF, 0xF8, 0x69, 0x98, 0, 0x0F, 0x99],
        16,
        0,
        2,
        44_100,
        16,
      ),
      ([0xFF, 0xF8, 0x69, 0x18, 1, 0x02, 0xA4], 3, 1, 2, 44_100, 16),
      ([0xFF, 0xF8, 0x68, 0x02, 0, 0x17, 0xE9], 24, 0, 1, 32_000, 8),
    ] {
      assert_eq!(
        read(&header),
        Header {
          samples,
          number,
          long: false,
          varies: false,
          channels,
          rate: Some(rate),
          bits: Some(bits),
        },
        "{header:02x?}"
      );
    }
    // The codes of the block sizes, in their order.
    let coded = [
      192, 576, 1152, 2304, 4608, 0, 0, 256, 512, 1024, 2048, 4096, 8192, 16_384, 32_768,
    ];
    for (code, samples) in (1u8..).zip(coded) {
      if samples != 0 {
        let frame = frame(samples, 3);
        assert_eq!(frame[2] >> 4, code);
        assert_eq!(read(&frame).samples, samples, "code {code}");
      }
    }
    // An uncommon size, in one byte and in two, at each end of each.
    for samples in [1, 44, 255, 257, 4097, 65_535, 65_536] {
      for number in [
        0u64,
        0x7F,
        0x80,
        0x7FF,
        0x800,
        0xFFFF,
        0x1F_FFFF,
        0x3FF_FFFF,
        0x7FFF_FFFF,
      ] {
        let header = read(&frame(samples, number));
        assert_eq!(
          (header.samples, header.number, header.long),
          (samples, number, false),
          "{samples} {number:#x}"
        );
      }
    }
    // A first sample's number past 31 bits, in seven bytes.
    for number in [1 << 31, 0xF_FFFF_FFFF] {
      let header = read(&headed([0xF9, 9, 0x18], 4097, number));
      assert_eq!(
        (header.samples, header.number, header.long),
        (4097, number, true)
      );
    }
    assert_eq!(frame(1, 0)[2] >> 4, 6);
    assert_eq!(frame(256, 0)[2] >> 4, 8);
    assert_eq!(frame(257, 0)[2] >> 4, 7);
    // The sample rates' codes, and the three that state one after the
    // block size: in thousands in a byte, as it is and in tens in two.
    for (code, rate) in (1..).zip(RATES) {
      assert_eq!(read(&headed([0xF8, code, 0x18], 256, 0)).rate, Some(rate));
    }
    assert_eq!(read(&headed([0xF8, 0, 0x18], 256, 0)).rate, None);
    for (code, bytes, rate) in [
      (12u8, &[0x12][..], 18_000),
      (13, &[0x12, 0x34], 0x1234),
      (14, &[0x12, 0x34], 46_600),
    ] {
      let mut header = vec![0xFF, 0xF9, 0x60 | code, 0x18, 0x00, 99];
      header.extend_from_slice(bytes);
      header.push(crc8(&header));
      let read = read(&header);
      assert_eq!((read.samples, read.rate), (100, Some(rate)), "code {code}");
      assert!(read.varies);
    }
    // The channel assignments and the bit depths.
    for code in 0..=10 {
      let channels = if code < 8 { code + 1 } else { 2 };
      let frame = headed([0xF8, 9, code << 4 | 8], 256, 0);
      assert_eq!(read(&frame).channels, channels, "assignment {code}");
    }
    for (code, bits) in [
      (0, None),
      (1, Some(8)),
      (2, Some(12)),
      (4, Some(16)),
      (5, Some(20)),
      (6, Some(24)),
      (7, Some(32)),
    ] {
      let frame = headed([0xF8, 9, 0x10 | code << 1], 256, 0);
      assert_eq!(read(&frame).bits, bits, "depth {code}");
    }
  }

  /// **A packet that is not a frame is refused by name**: one of no
  /// bytes, as FFmpeg's encoder ends with, a metadata block, a sync code
  /// with its reserved bit set, a reserved block size, sample rate,
  /// channel assignment or bit depth, a coded number that is not one — or
  /// is a frame's own in seven bytes, which no stream of blocks of one
  /// size has — a header cut short at any byte, one whose checksum is
  /// another's, and one before a subframe of a reserved type.
  #[test]
  fn a_packet_that_is_not_a_frame_is_refused() {
    let info = StreamInfo::from_extradata(&streaminfo(2, 44_100)).expect("a block");
    let timeline = info.timeline();
    let good = frame(4096, 0);
    assert!(Header::read(&good, &info).is_some());
    let spoiled = |at: usize, byte: u8| {
      let mut frame = good.clone();
      frame[at] = byte;
      // The checksum is the spoiled header's own.
      let end = frame.len() - 2;
      frame[end] = crc8(&frame[..end]);
      frame
    };
    let packets = [
      vec![],
      vec![0xFF],
      b"fLaC".to_vec(),
      spoiled(1, 0xFA),
      spoiled(0, 0xFE),
      // A block size of zero, and a sample rate of fifteen.
      spoiled(2, 0x09),
      spoiled(2, 0xCF),
      // Eleven channels, a bit depth of three, and the reserved bit.
      spoiled(3, 0xB8),
      spoiled(3, 0x16),
      spoiled(3, 0x19),
      // A coded number that opens as a continuation, and as nothing.
      spoiled(4, 0x80),
      spoiled(4, 0xFF),
      // Two bytes of a number, the second no continuation.
      spoiled(4, 0xC2),
      // A frame's own number of seven bytes.
      frame(4096, 1 << 31),
    ];
    for packet in &packets {
      assert_eq!(
        timeline.place(&Packet::new(packet, 0, 4096)),
        Err(PacketRefusal::FlacNotAFrame),
        "{packet:02x?}"
      );
    }
    // Every header cut short, of each layout; and each with a checksum
    // one bit off.
    let mut wide = vec![
      0xFF, 0xF9, 0x7D, 0x18, 0xE1, 0x80, 0x80, 0x12, 0x33, 0xAC, 0x44,
    ];
    wide.push(crc8(&wide));
    wide.push(2);
    let long = headed([0xF9, 9, 0x18], 4097, 1 << 31);
    for header in [&good, &wide, &long] {
      assert!(Header::read(header, &info).is_some());
      for len in 0..header.len() {
        assert_eq!(Header::read(&header[..len], &info), None, "{len} bytes");
      }
      let (sum, subframe) = (header.len() - 2, header.len() - 1);
      let mut off = header.clone();
      off[sum] ^= 0x10;
      assert_eq!(Header::read(&off, &info), None);
      // Every type a subframe has: of each, the bit of no waste and of
      // some.
      for byte in 0..=255u8 {
        let mut other = header.clone();
        other[subframe] = byte;
        let taken = matches!(byte, 0..=3 | 16..=25 | 64..=127);
        assert_eq!(Header::read(&other, &info).is_some(), taken, "{byte}");
      }
    }
    assert!(Header::read(&spoiled(1, 0xF9), &info).is_some());
  }

  /// **A frame whose number takes seven bytes is refused for that, by the
  /// number**: the first sample's, past 31 bits, of a stream whose frames
  /// say that its blocks vary, or whose STREAMINFO does. The frame a
  /// sample before it is taken, and the timeline stays there. One of
  /// another stream is refused as that.
  #[test]
  fn a_frame_whose_number_takes_seven_bytes_is_refused_by_it() {
    let fixed = StreamInfo::from_extradata(&streaminfo(2, 44_100)).expect("a block");
    let mut two_sizes = streaminfo(2, 44_100);
    two_sizes[..2].copy_from_slice(&[0, 16]);
    let two_sizes = StreamInfo::from_extradata(&two_sizes).expect("a block");
    for (info, second) in [(fixed, 0xF9), (two_sizes, 0xF9), (two_sizes, 0xF8)] {
      let frame = |number| headed([second, 9, 0x18], 4096, number);
      let (before, _) = info
        .timeline()
        .place(&Packet::new(&frame((1 << 31) - 4096), 0, 4096))
        .expect("within six bytes");
      for timeline in [info.timeline(), before] {
        let at = if timeline == before { 4096 } else { 0 };
        for coded in [1 << 31, 0xF_FFFF_FFFF] {
          assert_eq!(
            timeline.place(&Packet::new(&frame(coded), at, 4096)),
            Err(PacketRefusal::FlacNumberUnread { coded }),
            "{second:#x} {coded}"
          );
        }
      }
      assert_eq!(
        before.place(&Packet::new(
          &headed([second, 10, 0x18], 4096, 1 << 31),
          4096,
          4096
        )),
        Err(PacketRefusal::FlacOtherStream)
      );
    }
  }

  /// A whole frame: the header `headed` makes and its subframe's, `behind`
  /// of what the frame codes, and the checksum that closes it.
  fn whole(header: Vec<u8>, behind: &[u8]) -> Vec<u8> {
    let mut frame = [&header[..], behind].concat();
    let sum = crc16(0, &frame);
    frame.extend_from_slice(&sum.to_be_bytes());
    frame
  }

  /// **The checksum that closes a frame is the format's**, over the first
  /// frame RFC 9639 walks through (appendix D.1), in one part and in any
  /// two; and it is zero over the frame with it, and over two such frames.
  #[test]
  fn the_checksum_that_closes_a_frame_is_the_formats() {
    let frame = [
      0xFF, 0xF8, 0x69, 0x18, 0x00, 0x00, 0xBF, 0x03, 0x58, 0xFD, 0x03, 0x12, 0x8B, 0xAA, 0x9A,
    ];
    for at in 0..=13 {
      assert_eq!(crc16(crc16(0, &frame[..at]), &frame[at..13]), 0xAA9A);
    }
    assert_eq!(crc16(0, &frame), 0);
    assert_eq!(crc16(0, &[frame, frame].concat()), 0);
  }

  /// **The next sync code is found wherever it stands**: in packets of
  /// every length to three blocks of the scan, at every place, the last
  /// two bytes among them; from its own place and from any before it, and
  /// not from past it. One byte of it is none, nor are two that differ
  /// from one in any bit but the last.
  #[test]
  fn the_next_sync_code_is_found_wherever_it_stands() {
    let lens: &[usize] = if cfg!(miri) {
      &[0, 1, 2, 65, 66]
    } else {
      &[0, 1, 2, 3, 63, 64, 65, 66, 127, 128, 129, 130, 194]
    };
    for &len in lens {
      // Bytes that are half of one, whichever they stand beside.
      for filler in [0x00, 0xF8, 0xFF] {
        let mut packet = vec![filler; len];
        for from in 0..=len + 1 {
          assert_eq!(next_sync(&packet, from), None, "{filler:#x} {len} {from}");
        }
        for at in 0..len.saturating_sub(1) {
          for second in [0xF8, 0xF9] {
            packet[at..at + 2].copy_from_slice(&[0xFF, second]);
            // Before a code of these, 0xFF and the filler may be one.
            for from in [0, at.saturating_sub(64), at.saturating_sub(1), at] {
              let first =
                (from..=at).find(|&at| packet[at] == 0xFF && packet[at + 1] & 0xFE == 0xF8);
              assert_eq!(
                next_sync(&packet, from),
                first,
                "{filler:#x} {len} {at} {from}"
              );
            }
            assert_eq!(next_sync(&packet, at + 1), None, "{filler:#x} {len} {at}");
          }
          packet[at..at + 2].fill(filler);
        }
      }
    }
    for bit in 0..16 {
      let packet = (0xFFF8u16 ^ 1 << bit).to_be_bytes();
      assert_eq!(next_sync(&packet, 0), (bit == 0).then_some(0), "bit {bit}");
    }
  }

  /// **A packet of more than one frame is refused, by where the second
  /// begins and the sample it codes**: of two frames and of seven, of a
  /// first frame of any length, its second at each place of a block of
  /// the scan; of streams whose numbers count frames and samples; of
  /// numbers of each length, the second's the one longer among them, and
  /// the one of seven bytes, behind which libavformat hands them over. The
  /// timeline stays where it was, and takes the first frame alone. Where the
  /// first frame's own number takes seven bytes, the packet is refused by
  /// that, as the frame alone would be.
  #[test]
  fn a_packet_of_more_than_one_frame_is_refused_by_where_the_second_begins() {
    let fixed = StreamInfo::from_extradata(&streaminfo(2, 44_100)).expect("a block");
    let mut two_sizes = streaminfo(2, 44_100);
    two_sizes[..2].copy_from_slice(&[0, 16]);
    let two_sizes = StreamInfo::from_extradata(&two_sizes).expect("a block");
    for (info, second_byte, per) in [(fixed, 0xF8, 4608), (fixed, 0xF9, 1), (two_sizes, 0xF8, 1)] {
      let of =
        |number: u64, behind: &[u8]| whole(headed([second_byte, 9, 0x18], 4608, number), behind);
      let step = 4608 / per;
      // The last number of one, of two … of six bytes, and the next.
      for last in [
        0u64,
        0x7F,
        0x7FF,
        0xFFFF,
        0x1F_FFFF,
        0x3FF_FFFF,
        0x7FFF_FFFF,
      ] {
        if per != 1 && last == 0x7FFF_FFFF {
          // No frame of a stream of one size codes a number past it.
          continue;
        }
        for behind in (0..130).step_by(if cfg!(miri) { 43 } else { 1 }) {
          let first = of(last, &vec![0x55; behind]);
          let (alone, _) = info
            .timeline()
            .place(&Packet::without_duration(&first, 0))
            .expect("the first frame alone");
          assert_eq!(alone.last, Some((4608, last * per + 4608)));
          let next: Vec<u8> = (1..7)
            .flat_map(|nth| of(last + nth * step, &[0x55; 9]))
            .collect();
          let one_more = of(last + step, &[]);
          for joined in [&next, &one_more] {
            assert_eq!(
              info
                .timeline()
                .place(&Packet::without_duration(&[&first[..], joined].concat(), 0)),
              Err(PacketRefusal::FlacSecondFrame {
                at: first.len(),
                coded: last * per + 4608,
              }),
              "{second_byte:#x} {last:#x} {behind}"
            );
          }
        }
      }
      if per == 1 {
        let coded = 1 << 31;
        let long = [coded, coded + 4608].map(|number| of(number, &[0x55; 9]));
        assert_eq!(
          info
            .timeline()
            .place(&Packet::without_duration(&long.concat(), 0)),
          Err(PacketRefusal::FlacNumberUnread { coded })
        );
      }
    }
  }

  /// **A frame that codes what looks like a header is one frame**, and is
  /// taken: where one of what a second frame is known by is wanting, and
  /// everything else is there — its sync code, the checksum of its header,
  /// a header of this stream, the number that follows, a subframe behind
  /// it, or the end of a frame before it. With none wanting it is refused,
  /// and so is a second frame behind any of these, by its own place.
  #[test]
  fn a_frame_that_codes_what_looks_like_a_header_is_one_frame() {
    let info = StreamInfo::from_extradata(&streaminfo(2, 44_100)).expect("a block");
    let first = whole(frame(4608, 7), &[0x55; 70]);
    let next = frame(4608, 8);
    let (sum, subframe) = (next.len() - 2, next.len() - 1);
    let mut off = [next.clone(), next.clone(), next.clone()];
    off[0][1] = 0xFA;
    off[1][sum] ^= 1;
    off[2][subframe] = 0x0E;
    // Right in all but its sync code: the checksum is its own.
    off[0][sum] = crc8(&off[0][..sum]);
    let look_alikes = [
      off.to_vec(),
      vec![
        // Another rate, other channels, another depth, a greater block.
        headed([0xF8, 10, 0x18], 4608, 8),
        headed([0xF8, 9, 0x08], 4608, 8),
        headed([0xF8, 9, 0x1C], 4608, 8),
        headed([0xF8, 9, 0x18], 4609, 8),
        // The numbers beside the one that follows, and the same sample's
        // number in a header that counts them the other way.
        frame(4608, 6),
        frame(4608, 7),
        frame(4608, 9),
        headed([0xF9, 9, 0x18], 4608, 8),
        frame(4608, 8 * 4608),
      ],
    ]
    .concat();
    let fresh = info.timeline();
    let place = |packet: &[u8]| {
      fresh
        .place(&Packet::without_duration(packet, 0))
        .map(|(_, placed)| placed.end)
    };
    let refused = |at| {
      Err(PacketRefusal::FlacSecondFrame {
        at,
        coded: 8 * 4608,
      })
    };
    assert_eq!(
      place(&whole([&first[..], &next].concat(), &[])),
      refused(first.len())
    );
    let mut unclosed = first.clone();
    unclosed[40] ^= 1;
    for packet in look_alikes
      .iter()
      .map(|look_alike| [&first[..], look_alike].concat())
      .chain([[&unclosed[..], &next].concat()])
    {
      let one = whole(packet, &[0x55; 33]);
      assert_eq!(place(&one), Ok(4608), "{:02x?}", &one[first.len()..]);
      assert_eq!(
        place(&[&one[..], &next].concat()),
        refused(one.len()),
        "{:02x?}",
        &one[first.len()..]
      );
    }
    // Three headers that follow, none at a frame's end: the checksum of the
    // bytes before each is carried on to the next.
    let many = whole([&unclosed[..], &next, &next, &next].concat(), &[]);
    assert_eq!(place(&many), Ok(4608));
    assert_eq!(place(&[&many[..], &next].concat()), refused(many.len()));
  }

  /// **A frame of another stream than the STREAMINFO's is refused by
  /// name**: of another sample rate, channel count or bit depth, or of a
  /// block a sample past the greatest the block states. A frame that
  /// leaves its rate and its depth to the block is taken, and so is one
  /// of two channels coded as their difference.
  #[test]
  fn a_frame_of_another_stream_is_refused() {
    let fresh = StreamInfo::from_extradata(&streaminfo(2, 44_100))
      .expect("a block")
      .timeline();
    let placed = |frame: &[u8]| {
      fresh
        .place(&Packet::without_duration(frame, 0))
        .map(|(_, placed)| placed.end)
    };
    for (fields, samples, taken) in [
      ([0xF8, 9, 0x18], 4608, true),
      ([0xF8, 0, 0x10], 4608, true),
      ([0xF8, 9, 0xA8], 4608, true),
      ([0xF8, 10, 0x18], 4608, false),
      ([0xF8, 9, 0x08], 4608, false),
      ([0xF8, 9, 0x1C], 4608, false),
      ([0xF8, 9, 0x18], 4609, false),
    ] {
      assert_eq!(
        placed(&headed(fields, samples, 0)),
        if taken {
          Ok(i64::from(samples))
        } else {
          Err(PacketRefusal::FlacOtherStream)
        },
        "{fields:02x?} {samples}"
      );
    }
  }

  /// **Each frame's coded number follows the frame before it**: of blocks
  /// of one size, the frames' own numbers one after the other; of blocks
  /// that vary — as the frame's header says, or as the STREAMINFO's two
  /// block sizes do — the number of the sample each begins at. A jump, a
  /// repeat, a step back, and a frame after a short one of a stream of
  /// one size are refused by name, the timeline as it was. The first
  /// frame's number is any.
  #[test]
  fn a_frames_number_follows_the_frame_before_it() {
    let fixed = StreamInfo::from_extradata(&streaminfo(2, 44_100)).expect("a block");
    let mut two_sizes = streaminfo(2, 44_100);
    two_sizes[..2].copy_from_slice(&[0, 16]);
    let two_sizes = StreamInfo::from_extradata(&two_sizes).expect("a block");
    let varying = |samples, number| headed([0xF9, 9, 0x18], samples, number);
    // The stream; its first two frames; numbers that do not follow them,
    // and the one that does; and the sample each states, per number.
    type Frames = fn(u32, u64) -> Vec<u8>;
    for (info, frame, sizes, first, per) in [
      (fixed, frame as Frames, [4608, 4608], 0, 4608),
      (fixed, frame, [4608, 4608], 300, 4608),
      (fixed, varying, [4608, 1000], 0, 1),
      (two_sizes, varying, [100, 4608], 70_000, 1),
      (two_sizes, frame, [4608, 1000], 5, 1),
    ] {
      let step = |samples: u32| u64::from(samples) / per;
      let second = first + step(sizes[0]);
      let third = second + step(sizes[1]);
      let (one, _) = info
        .timeline()
        .place(&Packet::without_duration(&frame(sizes[0], first), 0))
        .expect("the first frame, at any number");
      let at = i64::from(sizes[0]);
      let (two, _) = one
        .place(&Packet::without_duration(&frame(sizes[1], second), at))
        .expect("the second");
      let at = at + i64::from(sizes[1]);
      // A frame left out, the last written twice, the first again, and
      // one number back.
      for number in [third + step(4608), second, first, third - 1] {
        assert_eq!(
          two.place(&Packet::without_duration(&frame(4608, number), at)),
          Err(PacketRefusal::FlacNumber {
            expected: third * per,
            coded: number * per,
          }),
          "{number} after {second}"
        );
      }
      assert!(
        two
          .place(&Packet::without_duration(&frame(4608, third), at))
          .is_ok()
      );
    }
    // A short block of a stream of one size is its last: the number of no
    // frame follows it.
    let (short, _) = fixed
      .timeline()
      .place(&Packet::without_duration(&frame(4607, 0), 0))
      .expect("the first");
    for number in 0..3 {
      assert_eq!(
        short.place(&Packet::without_duration(&frame(4608, number), 4607)),
        Err(PacketRefusal::FlacNumber {
          expected: 4607,
          coded: number * 4608,
        })
      );
    }
  }

  /// **A frame's position is the samples through its end**: the position
  /// before it and its block size — with the duration stated, and with
  /// none.
  #[test]
  fn a_position_is_the_samples_through_the_frames_end() {
    for stated in [true, false] {
      let mut timeline = StreamInfo::from_extradata(&streaminfo(2, 44_100))
        .expect("a block")
        .timeline();
      let mut at = 0i64;
      // An encoder's blocks, and its last, coded short.
      for (number, samples) in [4608u32, 4608, 4608, 44].into_iter().enumerate() {
        let frame = frame(samples, number as u64);
        let packet = if stated {
          Packet::new(&frame, at, samples.into())
        } else {
          Packet::without_duration(&frame, at)
        };
        let (next, placed) = timeline.place(&packet).expect("in step");
        assert_eq!((placed.start, placed.end), (at, at + i64::from(samples)));
        at += i64::from(samples);
        assert_eq!(placed.position.get(), at as u64);
        assert_eq!(timeline.ticks_through(placed.position.get()), at);
        assert_eq!(placed.placement, Placement::Shared);
        timeline = next;
      }
    }
  }

  /// **A stream is held to the samples its STREAMINFO states**: of a
  /// block that states 9216 — in the 36 bits from the low four of its
  /// fourteenth byte — two frames of 4608, the stream's end refused short
  /// of them and taken at them, and a third frame refused; of a block
  /// that states a length past 32 bits, its high bits read; of one that
  /// states none, any.
  #[test]
  fn a_stream_is_held_to_the_samples_its_streaminfo_states() {
    let mut block = streaminfo(2, 44_100);
    block[14..18].copy_from_slice(&9216u32.to_be_bytes());
    let info = StreamInfo::from_extradata(&block).expect("a block");
    assert_eq!(info.total_samples(), 9216);
    let frames: Vec<_> = (0..3).map(|number| frame(4608, number)).collect();
    let fresh = info.timeline();
    assert_eq!(
      fresh.end(),
      Err(EndRefusal::FlacShortOfTotal {
        written: 0,
        total: 9216
      })
    );
    let (one, _) = fresh
      .place(&Packet::without_duration(&frames[0], 0))
      .expect("the first");
    assert_eq!(
      one.end(),
      Err(EndRefusal::FlacShortOfTotal {
        written: 4608,
        total: 9216
      })
    );
    let (two, _) = one
      .place(&Packet::without_duration(&frames[1], 4608))
      .expect("the second");
    assert_eq!(two.end(), Ok(()));
    assert_eq!(
      two.place(&Packet::without_duration(&frames[2], 9216)),
      Err(PacketRefusal::FlacPastTotal {
        end: 13_824,
        total: 9216
      })
    );
    // A sample short: the frame that ends a sample past it is refused at
    // that frame, and the stream ends where it stands.
    let short = info
      .with_total_samples(9215, None)
      .expect("a total")
      .timeline();
    let (one, _) = short
      .place(&Packet::without_duration(&frames[0], 0))
      .expect("the first");
    assert_eq!(
      one.place(&Packet::without_duration(&frames[1], 4608)),
      Err(PacketRefusal::FlacPastTotal {
        end: 9216,
        total: 9215
      })
    );
    block[13] |= 0x0A;
    let wide = StreamInfo::from_extradata(&block).expect("a block");
    assert_eq!(wide.total_samples(), 0xA_0000_2400);
    assert_eq!(wide.sample_rate(), 44_100);
    let unknown = StreamInfo::from_extradata(&streaminfo(2, 44_100)).expect("a block");
    assert_eq!(unknown.total_samples(), 0);
    let mut timeline = unknown.timeline();
    assert_eq!(timeline.end(), Ok(()));
    for (frame, pts) in frames.iter().zip((0..).step_by(4608)) {
      timeline = timeline
        .place(&Packet::without_duration(frame, pts))
        .expect("a frame")
        .0;
      assert_eq!(timeline.end(), Ok(()));
    }
  }

  /// **The block of a stream that has ended states the samples written,
  /// and the MD5 of them or none**: the block handed over, of exactly its
  /// samples; of others, or where it stated none, the samples and no MD5;
  /// and of more than 36 bits count, neither, whatever it stated.
  #[cfg(feature = "alloc")]
  #[test]
  fn the_block_of_a_stream_that_ended_states_the_samples_written() {
    let unstated = StreamInfo::from_extradata(&streaminfo(2, 44_100)).expect("a block");
    let md5 = [0x51; 16];
    let of = |total, md5| unstated.with_total_samples(total, md5).expect("36 bits");
    let most = (1 << 36) - 1;
    for handed in [of(0, None), of(0, Some(md5)), of(9261, Some(md5))] {
      for (written, ended) in [
        (0, of(0, None)),
        (9260, of(9260, None)),
        (most, of(most, None)),
        (most + 1, of(0, None)),
        (most + 1 + 9261, of(0, None)),
      ] {
        assert_eq!(handed.ended_at(written), ended, "{handed:?} {written}");
      }
    }
    assert_eq!(of(9261, Some(md5)).ended_at(9261), of(9261, Some(md5)));
    assert_eq!(of(0, Some(md5)).ended_at(9261), of(9261, None));
  }

  /// **A block restated states the total given, and the MD5 given or
  /// none**: of a block of a total and an MD5, restated with another
  /// total and no MD5, the MD5 is zeroed in the same step — RFC 9639's
  /// MD5 not known — and with one, it is that; every other field stays,
  /// the high four bits of the total's byte among them, and the first
  /// packet carries the block restated. A total of 36 bits is taken, and
  /// one past it is refused by name.
  #[test]
  fn a_block_restated_states_the_total_and_the_md5_given_or_none() {
    let mut block = streaminfo(2, 44_100);
    block[14..18].copy_from_slice(&9261u32.to_be_bytes());
    let md5: [u8; 16] = core::array::from_fn(|at| 0xA0 | at as u8);
    block[18..].copy_from_slice(&md5);
    let info = StreamInfo::from_extradata(&block).expect("a block");
    assert_eq!((info.total_samples(), info.md5()), (9261, md5));

    let cut = info.with_total_samples(1024, None).expect("a total");
    assert_eq!((cut.total_samples(), cut.md5()), (1024, [0; 16]));
    let mut restated = block;
    restated[14..18].copy_from_slice(&1024u32.to_be_bytes());
    restated[18..].fill(0);
    assert_eq!(cut, StreamInfo::from_extradata(&restated).expect("a block"));
    assert_eq!(cut.first_packet(1)[17..], restated);
    assert_eq!(
      (cut.sample_rate(), cut.channels(), cut.unwritten_bytes()),
      (44_100, 2, 0)
    );

    let known = [7; 16];
    let kept = info.with_total_samples(0, Some(known)).expect("a total");
    assert_eq!((kept.total_samples(), kept.md5()), (0, known));
    let unknown = info.with_total_samples(0, None).expect("a total");
    assert_eq!((unknown.total_samples(), unknown.md5()), (0, [0; 16]));

    let most = (1 << 36) - 1;
    let wide = info.with_total_samples(most, None).expect("36 bits");
    assert_eq!(wide.total_samples(), most);
    assert_eq!(wide.first_packet(1)[17 + 13], 0xFF);
    assert_eq!(
      info.with_total_samples(1 << 36, None),
      Err(HeaderRefusal::FlacTotalTooLarge { total: 1 << 36 })
    );
  }

  /// **Times a frame's header contradicts are refused by name**: a
  /// duration that is not its block size — one of zero among them, which
  /// states a frame of no sample — a first frame presented anywhere but
  /// the stream's zero, which FFmpeg's reader would time at zero, a
  /// frame presented after the last one's end or before it, and one
  /// that would end past the clock's end.
  #[test]
  fn times_a_frames_header_contradicts_are_refused() {
    let fresh = StreamInfo::from_extradata(&streaminfo(2, 44_100))
      .expect("a block")
      .timeline();
    let (frame, second) = (frame(4608, 0), frame(4608, 1));
    for stated in [0, 4607, 4609] {
      assert_eq!(
        fresh.place(&Packet::new(&frame, 0, stated)),
        Err(PacketRefusal::DurationDisagrees {
          stated,
          samples: 4608
        })
      );
    }
    for pts in [-1, 1000, i64::MAX - 4608] {
      assert_eq!(
        fresh.place(&Packet::without_duration(&frame, pts)),
        Err(PacketRefusal::FlacStartsElsewhere { pts })
      );
    }
    // The last position a page is given, and one sample past it.
    let last = (1 << 62) - 4608;
    let far = |last| Timeline {
      last: Some((last, 0)),
      ..fresh
    };
    assert_eq!(
      far(last)
        .place(&Packet::without_duration(&frame, last))
        .map(|(_, placed)| placed.position.get()),
      Ok(1 << 62)
    );
    assert_eq!(
      far(last + 1).place(&Packet::without_duration(&frame, last + 1)),
      Err(PacketRefusal::Unrepresentable {
        pts: last + 1,
        duration: 4608
      })
    );
    let (timeline, _) = fresh
      .place(&Packet::new(&frame, 0, 4608))
      .expect("the first");
    assert_eq!(
      timeline.place(&Packet::new(&second, 4609, 4608)),
      Err(PacketRefusal::Gap {
        expected: 4608,
        offered: 4609
      })
    );
    assert_eq!(
      timeline.place(&Packet::without_duration(&second, 4607)),
      Err(PacketRefusal::Overlap {
        expected: 4608,
        offered: 4607
      })
    );
    assert!(
      timeline
        .place(&Packet::without_duration(&second, 4608))
        .is_ok()
    );
  }
}
