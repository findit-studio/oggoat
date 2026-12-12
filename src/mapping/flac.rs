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
//! packet one frame. A frame's header states the samples of its block
//! ([`frame_samples`]), and the [`Timeline`] counts by them: a position
//! is the one before it and the block size, whatever duration the caller
//! states, or none. A stated duration is held to the block size — a
//! frame is never cut short, an encoder codes its last block short — and
//! each frame is presented where the one before it ended
//! ([`PacketRefusal::DurationDisagrees`], [`PacketRefusal::Gap`],
//! [`PacketRefusal::Overlap`]).
//!
//! A packet that does not open with a frame's header is refused by name
//! ([`PacketRefusal::FlacNotAFrame`]) — the packet of no bytes FFmpeg's
//! encoder ends with among them, which carries a STREAMINFO to rewrite
//! and no frame.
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
//! samples written and no MD5 — reported, where the block stated one
//! ([`Uncarried::FlacMd5Dropped`]). Such a stream is held to no total.
//!
//! [`Uncarried::FlacMd5WithoutTotal`]: crate::mux::Uncarried::FlacMd5WithoutTotal
//! [`Uncarried::FlacMd5Dropped`]: crate::mux::Uncarried::FlacMd5Dropped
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
pub const STREAMINFO_BYTES: usize = 34;

/// The bytes of the mapping's first packet.
pub const FIRST_PACKET_BYTES: usize = 51;

/// The bytes of the block header a comment packet opens with.
pub const COMMENT_PREFIX_BYTES: usize = 4;

/// The most bytes a comment block holds: its length is 24 bits.
pub const COMMENT_BYTES_MAX: usize = 0x00FF_FFFF;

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
  /// header, as Matroska stores them. Refused by name where it is neither
  /// or states no sample rate.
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
    if info.sample_rate() == 0 {
      return Err(HeaderRefusal::FlacStreamInfo);
    }
    Ok(info)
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
      last: None,
      total: self.total_samples(),
    }
  }
}

/// The samples of each channel a frame holds — its block size — as its
/// header states it (RFC 9639, section 9.1), or `None` of a packet that
/// does not open with a frame's header.
///
/// The header is held to the sync code `0xFFF8` or `0xFFF9`; a block
/// size, a sample rate, a channel assignment and a bit depth that are not
/// reserved, and the reserved bit clear; a coded number of one to seven
/// bytes; and the checksum of the header's own bytes, which ends it. RFC
/// 9639 holds it to more, which is not held here: a frame number of six
/// bytes at most where the blocks are of a fixed size (section 9.1.5), and
/// no block of 65 536 samples (section 9.1.6).
pub const fn frame_samples(packet: &[u8]) -> Option<u32> {
  let [0xFF, 0xF8 | 0xF9, sizes, layout, rest @ ..] = packet else {
    return None;
  };
  let (block, rate) = (*sizes >> 4, *sizes & 0x0F);
  // A block size of zero, a sample rate of fifteen, the channel
  // assignments from eleven, a bit depth of three, and the last bit.
  if block == 0 || rate == 0x0F || *layout >> 4 > 10 || *layout >> 1 & 7 == 3 || *layout & 1 != 0 {
    return None;
  }
  // The coded number: the frame's, or its first sample's, as UTF-8 codes
  // a character, extended to seven bytes.
  let [first, ..] = rest else {
    return None;
  };
  let coded = match first.leading_ones() {
    0 => 1,
    ones @ 2..=7 => ones as usize,
    _ => return None,
  };
  let mut at = 1;
  while at < coded {
    if at >= rest.len() || rest[at] >> 6 != 0b10 {
      return None;
    }
    at += 1;
  }
  // A block size too uncommon for the four bits, less one, in a byte or
  // in two.
  let samples = match block {
    1 => 192,
    2..=5 => 576 << (block - 2),
    6 => {
      if at >= rest.len() {
        return None;
      }
      at += 1;
      rest[at - 1] as u32 + 1
    }
    7 => {
      if at + 1 >= rest.len() {
        return None;
      }
      at += 2;
      ((rest[at - 2] as u32) << 8 | rest[at - 1] as u32) + 1
    }
    _ => 256 << (block - 8),
  };
  // A sample rate too uncommon for the four bits: in a byte, or in two.
  at += match rate {
    12 => 1,
    13 | 14 => 2,
    _ => 0,
  };
  // The checksum of every byte before it: eight bits, of the polynomial
  // x⁸ + x² + x + 1, from zero.
  if at >= rest.len() {
    return None;
  }
  let (mut sum, mut index) = (0u8, 0);
  while index < 4 + at {
    sum ^= packet[index];
    let mut bit = 0;
    while bit < 8 {
      sum = if sum & 0x80 != 0 {
        sum << 1 ^ 0x07
      } else {
        sum << 1
      };
      bit += 1;
    }
    index += 1;
  }
  if sum != rest[at] {
    return None;
  }
  Some(samples)
}

/// Whether a packet opens with a frame's header ([`frame_samples`]).
pub const fn is_frame(packet: &[u8]) -> bool {
  frame_samples(packet).is_some()
}

/// The position rule: see [the module](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
  /// Where the last packet ended, in ticks.
  last: Option<i64>,
  /// The samples the stream's STREAMINFO states, or zero.
  total: u64,
}

impl Timeline {
  /// The time a page's position states, in ticks: where the last packet
  /// it completes ends.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) fn ticks_through(&self, position: u64) -> i64 {
    i64::try_from(position).unwrap_or(i64::MAX)
  }

  /// Whether the stream may end where it stands: where its STREAMINFO
  /// states its samples, once it holds them all
  /// ([`EndRefusal::FlacShortOfTotal`]).
  pub const fn end(&self) -> Result<(), EndRefusal> {
    // A stream begins at zero, so its last end is its samples.
    let written = match self.last {
      Some(last) => last as u64,
      None => 0,
    };
    if self.total != 0 && written != self.total {
      return Err(EndRefusal::FlacShortOfTotal {
        written,
        total: self.total,
      });
    }
    Ok(())
  }

  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let samples = u64::from(frame_samples(packet.data()).ok_or(PacketRefusal::FlacNotAFrame)?);
    if let Some(stated) = packet.duration()
      && stated != samples
    {
      return Err(PacketRefusal::DurationDisagrees { stated, samples });
    }
    match self.last {
      Some(last) => follows(last, packet.pts())?,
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
    if self.total != 0 && end as u64 > self.total {
      return Err(PacketRefusal::FlacPastTotal {
        end,
        total: self.total,
      });
    }
    Ok((
      Self {
        last: Some(end),
        total: self.total,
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

  /// A STREAMINFO block of `channels` channels at `rate` Hz, 16 bits.
  pub(crate) fn streaminfo(channels: u8, rate: u32) -> [u8; STREAMINFO_BYTES] {
    let mut block = [0; STREAMINFO_BYTES];
    block[..4].copy_from_slice(&[0x10, 0x00, 0x10, 0x00]);
    block[10] = (rate >> 12) as u8;
    block[11] = (rate >> 4) as u8;
    block[12] = ((rate & 0xF) as u8) << 4 | (channels - 1) << 1;
    block[13] = 0xF0;
    block
  }

  /// The checksum a frame's header ends with, of `bytes`: bit by bit, as
  /// RFC 9639 defines it (section 9.1.8).
  pub(crate) fn crc8(bytes: &[u8]) -> u8 {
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

  /// A frame's header, and a byte after it: a block of `samples` samples,
  /// stated in the four bits where they have a code and after the coded
  /// number where they have none, the frame's number `number`, two
  /// channels of 16 bits at 44.1 kHz.
  pub(crate) fn frame(samples: u32, number: u64) -> Vec<u8> {
    let code = match samples {
      192 => 1,
      576 | 1152 | 2304 | 4608 => 2 + (samples / 576).trailing_zeros() as u8,
      256..=32_768 if samples.is_power_of_two() => 8 + (samples / 256).trailing_zeros() as u8,
      1..=255 => 6,
      _ => 7,
    };
    let mut frame = vec![0xFF, 0xF8, code << 4 | 9, 0x18];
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
    frame.push(0xA5);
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
  /// sample rate.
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

  /// **A frame's header states its block size**: by each of the fifteen
  /// codes its four bits have, and in the byte or the two after the coded
  /// number, whatever bytes that number takes (RFC 9639, section 9.1.1).
  #[test]
  fn a_frames_header_states_its_block_size() {
    // The four frames RFC 9639 walks through, header checksums and all
    // (appendix D.1.4, D.2.7, D.2.8 and D.3.4): blocks of 1, 16, 3 and 24
    // samples, each stated in a byte after the frame's number.
    for (header, samples) in [
      ([0xFF, 0xF8, 0x69, 0x18, 0x00, 0x00, 0xBF], 1),
      ([0xFF, 0xF8, 0x69, 0x98, 0x00, 0x0F, 0x99], 16),
      ([0xFF, 0xF8, 0x69, 0x18, 0x01, 0x02, 0xA4], 3),
      ([0xFF, 0xF8, 0x68, 0x02, 0x00, 0x17, 0xE9], 24),
    ] {
      assert_eq!(frame_samples(&header), Some(samples), "{header:02x?}");
      assert_eq!(crc8(&header[..6]), header[6]);
    }
    // The codes, in their order.
    let coded = [
      192, 576, 1152, 2304, 4608, 0, 0, 256, 512, 1024, 2048, 4096, 8192, 16_384, 32_768,
    ];
    for (code, samples) in (1u8..).zip(coded) {
      if samples != 0 {
        let frame = frame(samples, 3);
        assert_eq!(frame[2] >> 4, code);
        assert_eq!(frame_samples(&frame), Some(samples), "code {code}");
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
        0xF_FFFF_FFFF,
      ] {
        assert_eq!(
          frame_samples(&frame(samples, number)),
          Some(samples),
          "{samples} {number:#x}"
        );
      }
    }
    assert_eq!(frame(1, 0)[2] >> 4, 6);
    assert_eq!(frame(256, 0)[2] >> 4, 8);
    assert_eq!(frame(257, 0)[2] >> 4, 7);
    // A sample rate after the block size, in a byte and in two: the
    // header's checksum lies past it.
    for (rate, bytes) in [(12u8, 1usize), (13, 2), (14, 2)] {
      let mut header = vec![0xFF, 0xF9, 0x60 | rate, 0x18, 0x00, 99];
      header.extend_from_slice(&[0x12, 0x34][..bytes]);
      header.push(crc8(&header));
      assert_eq!(frame_samples(&header), Some(100), "rate {rate}");
    }
  }

  /// **A packet that is not a frame is refused by name**: one of no
  /// bytes, as FFmpeg's encoder ends with, a metadata block, a sync code
  /// with its reserved bit set, a reserved block size, sample rate,
  /// channel assignment or bit depth, a coded number that is not one, a
  /// header cut short at any byte, and one whose checksum is another's.
  #[test]
  fn a_packet_that_is_not_a_frame_is_refused() {
    let timeline = StreamInfo::from_extradata(&streaminfo(2, 44_100))
      .expect("a block")
      .timeline();
    let good = frame(4096, 0);
    assert!(is_frame(&good));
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
    ];
    for packet in &packets {
      assert_eq!(
        timeline.place(&Packet::new(packet, 0, 4096)),
        Err(PacketRefusal::FlacNotAFrame),
        "{packet:02x?}"
      );
      assert!(!is_frame(packet));
    }
    // Every header cut short, of each layout; and each with a checksum
    // one bit off.
    let mut wide = vec![
      0xFF, 0xF9, 0x7D, 0x18, 0xE1, 0x80, 0x80, 0x12, 0x33, 0xAC, 0x44,
    ];
    wide.push(crc8(&wide));
    assert_eq!(frame_samples(&wide), Some(0x1234));
    for header in [&good[..good.len() - 1], &wide] {
      assert!(is_frame(header));
      for len in 0..header.len() {
        assert_eq!(frame_samples(&header[..len]), None, "{len} bytes");
      }
      let mut off = header.to_vec();
      *off.last_mut().expect("a checksum") ^= 0x10;
      assert_eq!(frame_samples(&off), None);
    }
    assert!(is_frame(&spoiled(1, 0xF9)));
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
      for (number, samples) in [4608u32, 4608, 4096, 44].into_iter().enumerate() {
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
    let frame = frame(4608, 0);
    let fresh = info.timeline();
    assert_eq!(
      fresh.end(),
      Err(EndRefusal::FlacShortOfTotal {
        written: 0,
        total: 9216
      })
    );
    let (one, _) = fresh
      .place(&Packet::without_duration(&frame, 0))
      .expect("the first");
    assert_eq!(
      one.end(),
      Err(EndRefusal::FlacShortOfTotal {
        written: 4608,
        total: 9216
      })
    );
    let (two, _) = one
      .place(&Packet::without_duration(&frame, 4608))
      .expect("the second");
    assert_eq!(two.end(), Ok(()));
    assert_eq!(
      two.place(&Packet::without_duration(&frame, 9216)),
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
      .place(&Packet::without_duration(&frame, 0))
      .expect("the first");
    assert_eq!(
      one.place(&Packet::without_duration(&frame, 4608)),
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
    for nth in 0..3 {
      timeline = timeline
        .place(&Packet::without_duration(&frame, nth * 4608))
        .expect("a frame")
        .0;
      assert_eq!(timeline.end(), Ok(()));
    }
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
    let frame = frame(4608, 0);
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
    let far = Timeline {
      last: Some(i64::MAX - 4607),
      total: 0,
    };
    assert_eq!(
      far.place(&Packet::without_duration(&frame, i64::MAX - 4607)),
      Err(PacketRefusal::Unrepresentable {
        pts: i64::MAX - 4607,
        duration: 4608
      })
    );
    let far = Timeline {
      last: Some(i64::MAX - 4608),
      total: 0,
    };
    assert_eq!(
      far
        .place(&Packet::without_duration(&frame, i64::MAX - 4608))
        .map(|(_, placed)| placed.position.get()),
      Ok(i64::MAX as u64)
    );
    let (timeline, _) = fresh
      .place(&Packet::new(&frame, 0, 4608))
      .expect("the first");
    assert_eq!(
      timeline.place(&Packet::new(&frame, 4609, 4608)),
      Err(PacketRefusal::Gap {
        expected: 4608,
        offered: 4609
      })
    );
    assert_eq!(
      timeline.place(&Packet::without_duration(&frame, 4607)),
      Err(PacketRefusal::Overlap {
        expected: 4608,
        offered: 4607
      })
    );
    assert!(
      timeline
        .place(&Packet::without_duration(&frame, 4608))
        .is_ok()
    );
  }
}
