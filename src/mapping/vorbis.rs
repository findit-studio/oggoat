//! Vorbis in Ogg (the Vorbis I specification, appendix A.2).
//!
//! # The headers
//!
//! Three. An encoder hands them over in one buffer, laced as Xiph laces
//! them ([`Headers::from_extradata`]): the identification header, a
//! comment header and the setup header. The identification header is
//! written alone on the stream's first page; the comment header —
//! `\x03vorbis`, this crate's comment and a framing bit, in the place of
//! the encoder's — and the setup header follow from the second page, the
//! setup ending its page, so that the first audio packet begins a fresh
//! one.
//!
//! # The position
//!
//! The samples through a packet's end, at the stream's sample rate. An
//! audio packet's first bits state its mode, a mode is of the short block
//! or the long, and the identification header states the size of each:
//! a packet gives a quarter of its own block and a quarter of the block
//! before it — the halves of the two windows that overlap (the Vorbis I
//! specification, 4.3.8). Which modes are of the long block lies at the
//! end of the setup header, behind its codebooks, floors, residues and
//! mappings, so the setup header is read through to them when the
//! headers are judged ([`Headers::new`]), and one that does not read is
//! refused by name ([`HeaderRefusal::VorbisSetup`]): the block a packet
//! is of is never guessed.
//!
//! The [`Timeline`] holds the caller's times to those samples:
//!
//! - the **first** packet gives no sample — there is no block before it —
//!   and ends where its times say: FFmpeg's encoders present it before
//!   the stream's zero, for a duration that ends it there. Where it
//!   states no duration, it lasts a quarter of its own block and of the
//!   block taken to lie before it — the first mode's, or, where its own
//!   is the long one, the block its window names in the bit after its
//!   mode (4.3.1) — as FFmpeg's parser counts it
//!   (`av_vorbis_parse_frame_flags`, `libavcodec/vorbis_parser.c` 216–265
//!   in FFmpeg 9.0.1), which is the duration those encoders state.
//!   FFmpeg's reader reads it ending where it ends, and lasting that long
//!   — but that it takes the short block to lie before a packet of the
//!   short — and a first packet that lasts otherwise, stated so, is
//!   reported by name
//!   ([`Uncarried::VorbisFirstDuration`](crate::mux::Uncarried::VorbisFirstDuration)):
//!   a decoder makes no sample of it, and the stream plays as stated;
//! - a **later** packet begins where the one before it ended
//!   ([`PacketRefusal::Gap`], [`PacketRefusal::Overlap`]) and lasts its
//!   samples. One that states a duration states them, or, the stream's
//!   **last**, fewer: an encoder ends a stream inside a block, and the
//!   position says where ([`PacketRefusal::AfterCut`] of a packet after
//!   it). More ticks than samples are refused by name
//!   ([`PacketRefusal::DurationDisagrees`]);
//! - a later packet that states a later start and a duration that **ends
//!   it where its blocks do** is in place: it begins where the one before
//!   it ended, and lasts its samples. libavformat's Ogg demuxer states a
//!   short block after a long one so. It times the packets of a page back
//!   from the page's position, each counted with its parser reset, which
//!   takes a short block to lie before a short one (`vorbis_packet`,
//!   `oggparsevorbis.c` 467–522 in FFmpeg 9.0.1): the end is right, and
//!   the start late. That such starts were restated is reported by name,
//!   once a track
//!   ([`Uncarried::VorbisPacketStarts`](crate::mux::Uncarried::VorbisPacketStarts)).
//!
//!   A packet lost before it, or samples counted twice, moves the end,
//!   and is refused as above — unless the packet's own end is moved back
//!   as far. A last packet cut by as many samples as were lost before it
//!   ends where its blocks put it: it is taken for one in place, and is
//!   read from the end of the packet before the gap, whole, and not where
//!   it states. The same entry says so, and cannot say which of the two it
//!   was; a caller that cuts packets out of a stream places those after
//!   them itself.
//!
//! The sound begins where the first packet ends: at zero, of a stream
//! encoded in the ordinary way. libvorbisfile counts a stream's samples
//! from there, so the time before a later start is nowhere in what it
//! reads, and the stream is reported by name
//! ([`Uncarried::VorbisLateStart`](crate::mux::Uncarried::VorbisLateStart)).
//!
//! A long block's window also says whether the block before it was long,
//! and FFmpeg's parser counts its samples by that, where libvorbis counts
//! them by the packet before it: one that names another block than that
//! packet's — a packet was lost between the two, or they were never one
//! stream's — is refused by name ([`PacketRefusal::VorbisBlockBefore`]).
//!
//! A packet that is not an audio packet of the stream's modes — empty,
//! its first bit a header's, its mode one the setup header does not have
//! — is refused by name ([`PacketRefusal::VorbisNotAudio`]): a decoder
//! passes over it, so its samples are none.
//!
//! As in an Opus stream ([`super::opus`]), a cut in a stream that began
//! after its zero has its page to itself: a reader works out where a
//! stream begins from the first page that states a position, and would
//! read a cut on that page as a later start.

use super::{
  HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, end_of, follows, position_of, split_xiph,
};
use crate::page::Placement;

/// The comment header's prefix: its packet type, and the codec's name.
pub const COMMENT_PREFIX: &[u8; 7] = b"\x03vorbis";

/// The bytes of an identification header.
const IDENTIFICATION_BYTES: usize = 30;

/// The most modes FFmpeg's reader takes, so that the bit after a mode is in
/// a packet's first byte: their count, six bits, states one more.
const MODES_MAX: u32 = 63;

/// A stream's identification and setup headers, judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Headers<'a> {
  identification: &'a [u8],
  setup: &'a [u8],
  /// The encoder's own comment header, where the extradata held one.
  encoder_comment: Option<&'a [u8]>,
  blocks: Blocks,
}

impl<'a> Headers<'a> {
  /// The headers in an encoder's extradata, as FFmpeg's hand them: three
  /// packets in Xiph's lacing, or behind 16-bit lengths. The comment
  /// header among them is the encoder's own, and is not written — the
  /// track's comment is, in its place: it is kept where it can be read
  /// ([`Self::encoder_comment`]).
  pub fn from_extradata(extradata: &'a [u8]) -> Result<Self, HeaderRefusal> {
    let [identification, comment, setup] =
      split_xiph(extradata, IDENTIFICATION_BYTES).ok_or(HeaderRefusal::XiphHeaders)?;
    let mut headers = Self::new(identification, setup)?;
    headers.encoder_comment = Some(comment);
    Ok(headers)
  }

  /// The identification header and the setup header, each a packet. The
  /// setup header is read through to its modes, and one that does not
  /// read is refused by name.
  pub fn new(identification: &'a [u8], setup: &'a [u8]) -> Result<Self, HeaderRefusal> {
    let opens = identification.len() == IDENTIFICATION_BYTES
      && &identification[..7] == b"\x01vorbis"
      // The version, the channels, the sample rate, within the signed 32
      // bits FFmpeg's reader reads it in, and the framing bit, which it
      // reads as the byte.
      && identification[7..11] == [0; 4]
      && identification[11] != 0
      && identification[12..16] != [0; 4]
      && identification[15] >> 7 == 0
      && identification[29] == 1;
    // The block sizes, each a power of two from 64 to 8192, the short no
    // greater than the long.
    let (short, long) = match identification.get(28) {
      Some(&sizes) if opens => (sizes & 0x0F, sizes >> 4),
      _ => return Err(HeaderRefusal::VorbisIdentification),
    };
    if !(6..=13).contains(&short) || !(short..=13).contains(&long) {
      return Err(HeaderRefusal::VorbisIdentification);
    }
    let modes = Modes::read(setup, identification[11]).ok_or(HeaderRefusal::VorbisSetup)?;
    Ok(Self {
      identification,
      setup,
      encoder_comment: None,
      blocks: Blocks {
        modes,
        exponents: [short, long],
      },
    })
  }

  /// The identification header packet.
  pub const fn identification(&self) -> &'a [u8] {
    self.identification
  }

  /// The setup header packet.
  pub const fn setup(&self) -> &'a [u8] {
    self.setup
  }

  /// The comment header packet the extradata held: the encoder's own,
  /// which no page of the stream holds. `None` of headers given apart
  /// ([`Self::new`]).
  pub const fn encoder_comment(&self) -> Option<&'a [u8]> {
    self.encoder_comment
  }

  /// The channels.
  pub const fn channels(&self) -> u8 {
    self.identification[11]
  }

  /// The sample rate, which is the stream's clock.
  pub const fn sample_rate(&self) -> u32 {
    u32::from_le_bytes([
      self.identification[12],
      self.identification[13],
      self.identification[14],
      self.identification[15],
    ])
  }

  /// The stream's clock: its sample rate.
  pub const fn tick_rate(&self) -> TickRate {
    TickRate::new(self.sample_rate(), 1)
  }

  /// The size of the block an audio packet is of, in samples, by the mode
  /// its first bits state: `None` of a packet that is no audio packet of
  /// the stream's modes. A packet after the stream's first gives a
  /// quarter of this and a quarter of the block before it.
  pub const fn block_size(&self, packet: &[u8]) -> Option<u16> {
    self.blocks.of(packet)
  }

  /// The timeline of the stream these headers open.
  pub const fn timeline(&self) -> Timeline {
    Timeline {
      blocks: self.blocks,
      start: 0,
      last: None,
      cut: None,
    }
  }
}

/// The bits `value` takes: the position of its highest set bit, zero of
/// zero (the Vorbis I specification, 9.2.1).
const fn ilog(value: u32) -> u32 {
  u32::BITS - value.leading_zeros()
}

/// The greatest number whose `dimensions`-th power is `entries` at most:
/// the values a codebook's lookup table of type 1 holds (9.2.3).
fn lookup1_values(entries: u32, dimensions: u32) -> Option<u32> {
  match dimensions {
    0 => None,
    1 => Some(entries),
    _ => {
      // Whether `base` to the power is within `entries`.
      let within = |base: u32| {
        let mut power = 1u64;
        for _ in 0..dimensions {
          power *= u64::from(base);
          if power > u64::from(entries) {
            return false;
          }
          if base == 1 {
            break;
          }
        }
        true
      };
      // A square within 24 bits has a root within 12.
      let (mut least, mut most) = (0u32, 1 << 12);
      while least < most {
        let middle = (least + most).div_ceil(2);
        if within(middle) {
          least = middle;
        } else {
          most = middle - 1;
        }
      }
      Some(least)
    }
  }
}

/// A reader of a header's bits, from each byte's least significant up
/// (the Vorbis I specification, 2.1.4).
struct Bits<'a> {
  bytes: &'a [u8],
  /// The bits read.
  at: u64,
}

impl Bits<'_> {
  /// The next `count` bits, 32 at most, as a number.
  fn read(&mut self, count: u32) -> Option<u32> {
    debug_assert!(count <= 32);
    let from = self.at;
    self.skip(u64::from(count))?;
    // Up to seven bits of the first byte lie before them.
    let mut window = 0u64;
    for (index, &byte) in self.bytes[(from / 8) as usize..].iter().take(5).enumerate() {
      window |= u64::from(byte) << (8 * index);
    }
    Some(((window >> (from % 8)) & ((1u64 << count) - 1)) as u32)
  }

  /// Passes over `count` bits.
  fn skip(&mut self, count: u64) -> Option<()> {
    let end = self.at.checked_add(count)?;
    if end > self.bytes.len() as u64 * 8 {
      return None;
    }
    self.at = end;
    Some(())
  }
}

/// The modes a setup header states: how many, and which are of the long
/// block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Modes {
  count: u8,
  /// A bit a mode, set where its block is the long one.
  long: u64,
}

impl Modes {
  /// Reads a setup header through to its modes, as the specification
  /// lays it out (4.2.4), of a stream of `channels` channels: `None`
  /// where it ends early, or states what a decoder must refuse — another
  /// codebook pattern, a lookup, floor, residue or mapping type it does
  /// not know, a field kept at zero that is not, no framing bit — or a
  /// lookup table whose length the specification leaves undefined, of
  /// type 1 in no dimension; and where FFmpeg's reader finds other modes
  /// in it ([`Self::found`]).
  ///
  /// Only how far each part reaches is read: the numbers the parts state
  /// of each other are the decoder's to hold. Nothing is allocated — what
  /// a floor or a residue states of its own length lies in an array of
  /// the format's own bound.
  fn read(setup: &[u8], channels: u8) -> Option<Self> {
    let mut bits = Bits {
      bytes: setup.strip_prefix(b"\x05vorbis")?,
      at: 0,
    };

    // The codebooks (3.2.1).
    for _ in 0..bits.read(8)? + 1 {
      // The pattern a codebook opens with: `BCV`.
      if bits.read(24)? != 0x56_43_42 {
        return None;
      }
      let dimensions = bits.read(16)?;
      let entries = bits.read(24)?;
      if bits.read(1)? == 1 {
        // Ordered: runs of entries, each run's codewords a bit longer.
        let mut length = bits.read(5)? + 1;
        let mut entry = 0;
        while entry < entries {
          let number = bits.read(ilog(entries - entry))?;
          if length > 32 || number > entries - entry {
            return None;
          }
          entry += number;
          length += 1;
        }
      } else if bits.read(1)? == 1 {
        // Sparse: a flag an entry, and a length where it is used.
        for _ in 0..entries {
          if bits.read(1)? == 1 {
            bits.skip(5)?;
          }
        }
      } else {
        bits.skip(u64::from(entries) * 5)?;
      }
      let values = match bits.read(4)? {
        0 => continue,
        1 => u64::from(lookup1_values(entries, dimensions)?),
        2 => u64::from(entries) * u64::from(dimensions),
        _ => return None,
      };
      // The least value and the step, each a 32-bit float.
      bits.skip(32 + 32)?;
      let value_bits = bits.read(4)? + 1;
      // The sequence flag, and the table.
      bits.skip(1 + values * u64::from(value_bits))?;
    }

    // The time domain transforms: placeholders, each zero (4.2.4.2).
    for _ in 0..bits.read(6)? + 1 {
      if bits.read(16)? != 0 {
        return None;
      }
    }

    // The floors (6.2.1 and 7.2.2).
    for _ in 0..bits.read(6)? + 1 {
      match bits.read(16)? {
        0 => {
          // The order, the rate, the bark map's size, and the amplitude's
          // bits and offset.
          bits.skip(8 + 16 + 16 + 6 + 8)?;
          let books = bits.read(4)? + 1;
          bits.skip(u64::from(books) * 8)?;
        }
        1 => {
          let partitions = bits.read(5)? as usize;
          let mut classes = [0u8; 31];
          let mut class_count = 0;
          for class in &mut classes[..partitions] {
            *class = bits.read(4)? as u8;
            class_count = class_count.max(usize::from(*class) + 1);
          }
          let mut dimensions = [0u8; 16];
          for dimension in &mut dimensions[..class_count] {
            *dimension = bits.read(3)? as u8 + 1;
            let subclasses = bits.read(2)?;
            if subclasses != 0 {
              // The master book.
              bits.skip(8)?;
            }
            bits.skip(8 << subclasses)?;
          }
          // The multiplier.
          bits.skip(2)?;
          let range_bits = bits.read(4)?;
          for &class in &classes[..partitions] {
            bits.skip(u64::from(dimensions[usize::from(class)]) * u64::from(range_bits))?;
          }
        }
        _ => return None,
      }
    }

    // The residues (8.6.1).
    for _ in 0..bits.read(6)? + 1 {
      if bits.read(16)? > 2 {
        return None;
      }
      // Where it begins and ends, and its partitions' size.
      bits.skip(24 + 24 + 24)?;
      let classifications = bits.read(6)? as usize + 1;
      // The class book.
      bits.skip(8)?;
      let mut cascades = [0u8; 64];
      for cascade in &mut cascades[..classifications] {
        let low = bits.read(3)?;
        let high = if bits.read(1)? == 1 { bits.read(5)? } else { 0 };
        *cascade = (high << 3 | low) as u8;
      }
      for cascade in &cascades[..classifications] {
        // A book for each pass the cascade names.
        bits.skip(u64::from(cascade.count_ones()) * 8)?;
      }
    }

    // The mappings (4.2.4.5).
    let mappings = bits.read(6)? + 1;
    for _ in 0..mappings {
      if bits.read(16)? != 0 {
        return None;
      }
      let submaps = if bits.read(1)? == 1 {
        bits.read(4)? + 1
      } else {
        1
      };
      if bits.read(1)? == 1 {
        // The coupling steps: a magnitude and an angle channel each.
        let steps = bits.read(8)? + 1;
        bits.skip(u64::from(steps) * 2 * u64::from(ilog(u32::from(channels) - 1)))?;
      }
      if bits.read(2)? != 0 {
        return None;
      }
      if submaps > 1 {
        // The submap of each channel.
        bits.skip(u64::from(channels) * 4)?;
      }
      // A time placeholder, a floor and a residue each.
      bits.skip(u64::from(submaps) * (8 + 8 + 8))?;
    }

    // The modes (4.2.4.6), and the framing bit after them.
    let count = bits.read(6)? + 1;
    let mut long = 0u64;
    for mode in 0..count {
      let flag = bits.read(1)?;
      // The window and the transform, each zero, and the mapping.
      if bits.read(16)? != 0 || bits.read(16)? != 0 || bits.read(8)? >= mappings {
        return None;
      }
      long |= u64::from(flag) << mode;
    }
    if bits.read(1)? != 1 {
      return None;
    }
    let end = setup.len() as u64 * 8 - (bits.bytes.len() as u64 * 8 - bits.at);
    (Self::found(setup, end) == Some(count) && count <= MODES_MAX).then_some(Self {
      count: count as u8,
      long,
    })
  }

  /// The modes FFmpeg's reader finds in `setup`, whose framing bit ends
  /// `end` bits into it. It does not read the header through: it goes back
  /// from the last bit set, which it takes for the framing bit, over all
  /// that reads as a mode, and takes the farthest count that is of the
  /// modes behind it (`parse_setup_header`, `libavcodec/vorbis_parser.c`
  /// 79–172 in FFmpeg 9.0.1). `None` where another bit is the last set.
  fn found(setup: &[u8], mut end: u64) -> Option<u32> {
    let mut last = Bits {
      bytes: setup,
      at: end,
    };
    while last.at < setup.len() as u64 * 8 {
      if last.read(1)? == 1 {
        return None;
      }
    }
    // The bits from `from`, `count` of them.
    let at = |from: u64, count| {
      Bits {
        bytes: setup,
        at: from,
      }
      .read(count)
    };
    end -= 1;
    let (mut modes, mut found) = (0, None);
    while end >= 97 && at(end - 8, 8)? <= 63 && at(end - 40, 32)? == 0 {
      end -= 41;
      modes += 1;
      if at(end - 6, 6)? + 1 == modes {
        found = Some(modes);
      }
    }
    found
  }
}

/// What tells the block a packet is of: the stream's modes, and the two
/// sizes as the identification header states them, each a power of two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Blocks {
  modes: Modes,
  exponents: [u8; 2],
}

impl Blocks {
  /// The size of the long block or the short.
  const fn size(&self, long: bool) -> u16 {
    1 << self.exponents[long as usize]
  }

  /// The size of the block `packet` is of: its first bit clear, then its
  /// mode, in the bits the count of modes takes (4.3.1).
  const fn of(&self, packet: &[u8]) -> Option<u16> {
    let [first, ..] = *packet else {
      return None;
    };
    if first & 1 != 0 {
      return None;
    }
    // Six bits at most, so the mode lies within the first byte.
    let bits = ilog(self.modes.count as u32 - 1);
    if (first >> 1) & ((1u8 << bits) - 1) >= self.modes.count {
      return None;
    }
    Some(self.size(self.mode(first).0))
  }

  /// Whether a packet of the first byte `first` is of the long block, and
  /// the bits its mode takes.
  const fn mode(&self, first: u8) -> (bool, u32) {
    let bits = ilog(self.modes.count as u32 - 1);
    let mode = (first >> 1) & ((1u8 << bits) - 1);
    (self.modes.long >> mode & 1 == 1, bits)
  }

  /// The size of the block FFmpeg's reader takes to lie before a packet
  /// where no packet of its page does: of a packet of the long block, the
  /// one its window names, in the bit after its mode (4.3.1) — in a stream
  /// of one mode, whose mode takes no bit, the bit after that one; of the
  /// short, the short, where the reader's parser is reset for a page
  /// (`av_vorbis_parse_reset` and `av_vorbis_parse_frame_flags`,
  /// `libavcodec/vorbis_parser.c` 216–278 in FFmpeg 9.0.1).
  const fn read_before(&self, first: u8) -> u16 {
    match self.mode(first) {
      (true, bits) => {
        let bits = if bits == 0 { 1 } else { bits };
        self.size(first >> (bits + 1) & 1 == 1)
      }
      (false, _) => self.size(false),
    }
  }

  /// The size of the block taken to lie before a stream's first packet,
  /// which has none before it, by the packet's first byte: the first
  /// mode's, which the parser an encoder counts with starts from — or, of
  /// a packet of the long block, the one its window names.
  const fn before_first(&self, first: u8) -> u16 {
    if self.mode(first).0 {
      self.read_before(first)
    } else {
      self.size(self.modes.long & 1 == 1)
    }
  }

  /// The size of the block a packet of the long block says came before
  /// it, where that is not `previous`: by its window, or as FFmpeg's
  /// reader reads it ([`Self::read_before`]).
  fn names_another(&self, first: u8, previous: u16) -> Option<u16> {
    let (true, bits) = self.mode(first) else {
      return None;
    };
    let named = self.size(first >> (bits + 1) & 1 == 1);
    [named, self.read_before(first)]
      .into_iter()
      .find(|&size| size != previous)
  }
}

/// The position rule: see [the module](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
  blocks: Blocks,
  /// Where the stream begins: the first packet's end, in ticks.
  start: i64,
  /// Where the last packet ended, in ticks, and the size of its block.
  last: Option<(i64, u16)>,
  /// The last packet, where it was cut short: the ticks it stated, and
  /// the samples it held.
  cut: Option<(u64, u64)>,
}

impl Timeline {
  /// The time a page's position states, in ticks: where the last packet
  /// it completes ends.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) fn ticks_through(&self, position: u64) -> i64 {
    i64::try_from(position).unwrap_or(i64::MAX)
  }

  /// Whether `packet`, placed as `placed`, is the stream's first packet
  /// and lasts other than FFmpeg's reader reads it: a quarter of its block
  /// and of the block it takes to lie before it ([`Blocks`]). The reader
  /// reads it ending where it ends, and beginning that long before.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) const fn reads_first_otherwise(&self, packet: &Packet<'_>, placed: &Placed) -> bool {
    let (None, Some(block), [first, ..]) =
      (self.last, self.blocks.of(packet.data()), packet.data())
    else {
      return false;
    };
    let read = (self.blocks.read_before(*first) / 4 + block / 4) as i64;
    placed.end - placed.start != read
  }

  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let block = self
      .blocks
      .of(packet.data())
      .ok_or(PacketRefusal::VorbisNotAudio)?;
    if let Some((stated, samples)) = self.cut {
      return Err(PacketRefusal::AfterCut { stated, samples });
    }
    // Where the packet begins: where it says, or, where its end alone is
    // the one its blocks give, where the one before it ended.
    let mut pts = packet.pts();
    let (duration, cut) = match self.last {
      // The first packet gives no sample, and ends where its times say:
      // with none stated, where FFmpeg's parser ends it.
      None => {
        // The block is one: the packet has a first byte.
        let before = self.blocks.before_first(packet.data()[0]);
        let counted = u64::from(before / 4 + block / 4);
        (packet.duration().unwrap_or(counted), None)
      }
      Some((last, previous)) => {
        // Of the block, the packet has a first byte.
        if let Some(named) = self.blocks.names_another(packet.data()[0], previous) {
          return Err(PacketRefusal::VorbisBlockBefore { named, previous });
        }
        let samples = u64::from(previous / 4 + block / 4);
        if ends_in_place(packet, last, samples) {
          pts = last;
          (samples, None)
        } else {
          let duration = match packet.duration() {
            None => samples,
            Some(stated) if stated > samples => {
              return Err(PacketRefusal::DurationDisagrees { stated, samples });
            }
            Some(stated) => stated,
          };
          follows(last, pts)?;
          (
            duration,
            (duration < samples).then_some((duration, samples)),
          )
        }
      }
    };
    let unrepresentable = PacketRefusal::Unrepresentable { pts, duration };
    let end = end_of(pts, duration).ok_or(unrepresentable)?;
    let position = position_of(end, 0).ok_or(unrepresentable)?;
    let start = if self.last.is_some() { self.start } else { end };
    // FFmpeg's reader times a page's packets after its first back from
    // the page's position, and reads each one's samples with no block
    // before it: a short block after a long one would be read short, and
    // late. It opens its page, whose first packet is timed by the page
    // before — unless that page states zero, which the reader takes for
    // no time at all and times the packet back as well.
    let short_after_long = self.last.is_some_and(|(_, previous)| block < previous);
    if short_after_long && self.last.is_some_and(|(last, _)| last == 0) {
      return Err(PacketRefusal::VorbisShortBlockAtZero { pts });
    }
    Ok((
      Self {
        start,
        last: Some((end, block)),
        cut,
        ..*self
      },
      Placed {
        position,
        // A cut packet is the stream's last, and its page the last page,
        // which the reader cuts at its end; the pages before it are timed
        // back from their positions, the first page's among them.
        placement: if cut.is_some() || short_after_long {
          Placement::Opening
        } else {
          Placement::Shared
        },
        start: pts,
        end,
        ends: cut.is_some(),
      },
    ))
  }
}

/// Whether `packet`, after one that ended at `last`, states a later start
/// than that, and a duration that ends it where `samples` from there end.
///
/// One of no duration stated so — of zero ticks, which an FFmpeg packet
/// takes for a duration not known — states no end to go by, and its start
/// is a gap.
const fn ends_in_place(packet: &Packet<'_>, last: i64, samples: u64) -> bool {
  match (packet.duration(), packet.end(), end_of(last, samples)) {
    (Some(1..), Some(stated), Some(end)) => packet.pts() > last && stated == end,
    _ => false,
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// An identification header of `channels` channels at `rate` Hz, its
  /// blocks of 256 and 2048 samples.
  pub(crate) fn identification(channels: u8, rate: u32) -> Vec<u8> {
    let mut header = vec![0; IDENTIFICATION_BYTES];
    header[..7].copy_from_slice(b"\x01vorbis");
    header[11] = channels;
    header[12..16].copy_from_slice(&rate.to_le_bytes());
    header[28] = 0xB8;
    header[29] = 1;
    header
  }

  /// A writer of bits, from each byte's least significant up.
  pub(crate) struct Writer {
    bytes: Vec<u8>,
    bits: u64,
  }

  impl Writer {
    pub(crate) fn new(prefix: &[u8]) -> Self {
      Self {
        bytes: prefix.to_vec(),
        bits: prefix.len() as u64 * 8,
      }
    }

    pub(crate) fn put(&mut self, value: u64, count: u32) -> &mut Self {
      for bit in 0..count {
        if self.bits.is_multiple_of(8) {
          self.bytes.push(0);
        }
        *self.bytes.last_mut().expect("a byte") |= ((value >> bit & 1) as u8) << (self.bits % 8);
        self.bits += 1;
      }
      self
    }

    pub(crate) fn finish(&mut self) -> Vec<u8> {
      core::mem::take(&mut self.bytes)
    }
  }

  /// A codebook of `entries` entries, each codeword's length stated in
  /// five bits, and no lookup table.
  fn codebook(out: &mut Writer, entries: u32) {
    out.put(0x56_43_42, 24).put(1, 16).put(entries.into(), 24);
    out.put(0, 1).put(0, 1);
    for entry in 0..entries {
      out.put(u64::from(entry % 32), 5);
    }
    out.put(0, 4);
  }

  /// The parts of a setup header between its codebooks and its modes, as
  /// small as each is: a time placeholder, a floor of type 1 and no
  /// partition, a residue of one classification, and a mapping.
  fn middle(out: &mut Writer) {
    out.put(0, 6).put(0, 16);
    out.put(0, 6).put(1, 16).put(0, 5).put(1, 2).put(7, 4);
    out.put(0, 6).put(0, 16);
    out.put(0, 24).put(32, 24).put(15, 24).put(0, 6).put(0, 8);
    out.put(0, 3).put(0, 1);
    out.put(0, 6).put(0, 16).put(0, 1).put(0, 1).put(0, 2);
    out.put(0, 8).put(0, 8).put(0, 8);
  }

  /// The modes, each of the long block or the short, and the framing bit.
  fn modes(out: &mut Writer, long: &[bool]) {
    out.put(long.len() as u64 - 1, 6);
    for &long in long {
      out.put(long.into(), 1).put(0, 16).put(0, 16).put(0, 8);
    }
    out.put(1, 1);
  }

  /// A setup header a decoder opens, as small as one is, of the modes
  /// `long` states.
  pub(crate) fn setup(long: &[bool]) -> Vec<u8> {
    let mut out = Writer::new(b"\x05vorbis");
    out.put(0, 8);
    codebook(&mut out, 1);
    middle(&mut out);
    modes(&mut out, long);
    out.finish()
  }

  /// A setup header that takes every road the specification has: a
  /// codebook of each layout and each lookup table, a floor of each
  /// type, a residue with cascades, a mapping of two submaps with a
  /// coupling step, of a stream of two channels — and three modes.
  fn winding() -> Vec<u8> {
    let mut out = Writer::new(b"\x05vorbis");
    out.put(3, 8);
    // Ordered, 5 entries: runs of 2, 3 — the count of each in the bits
    // the entries left take — and a lookup of type 1: two dimensions,
    // so two values, of four bits each.
    out.put(0x56_43_42, 24).put(2, 16).put(5, 24).put(1, 1);
    out.put(0, 5).put(2, 3).put(3, 2);
    out.put(1, 4).put(0xDEAD_BEEF, 32).put(0x0BAD_F00D, 32);
    out.put(3, 4).put(1, 1).put(0xA5, 8);
    // Sparse, 6 entries, the second and the fifth unused, and a lookup
    // of type 2: three dimensions, so eighteen values of two bits.
    out
      .put(0x56_43_42, 24)
      .put(3, 16)
      .put(6, 24)
      .put(0, 1)
      .put(1, 1);
    for entry in 0..6 {
      if entry == 1 || entry == 4 {
        out.put(0, 1);
      } else {
        out.put(1, 1).put(entry, 5);
      }
    }
    out.put(2, 4).put(0, 32).put(0, 32).put(1, 4).put(0, 1);
    out.put(0xF_FFFF_FFFF, 36);
    // Dense, and no lookup; and a lookup of type 1 in one dimension,
    // which holds a value an entry.
    codebook(&mut out, 40);
    out
      .put(0x56_43_42, 24)
      .put(1, 16)
      .put(3, 24)
      .put(0, 1)
      .put(0, 1);
    out.put(0x7FFF, 15);
    out
      .put(1, 4)
      .put(0, 32)
      .put(0, 32)
      .put(0, 4)
      .put(0, 1)
      .put(7, 3);
    // One time placeholder.
    out.put(0, 6).put(0, 16);
    // A floor of type 0, of two books; and one of type 1: three
    // partitions of classes 1, 0 and 1, class 0 of two dimensions and no
    // subclass, class 1 of three and two subclass bits, a range of five
    // bits a value.
    out.put(1, 6);
    out.put(0, 16).put(0x12, 8).put(0x3456, 16).put(0x789A, 16);
    out
      .put(0x15, 6)
      .put(0xBC, 8)
      .put(1, 4)
      .put(0xFF, 8)
      .put(0xFF, 8);
    out.put(1, 16).put(3, 5).put(1, 4).put(0, 4).put(1, 4);
    out.put(1, 3).put(0, 2).put(0xFF, 8);
    out.put(2, 3).put(2, 2).put(0xFF, 8).put(0xFFFF_FFFF, 32);
    out.put(3, 2).put(5, 4);
    out.put((1 << 40) - 1, 3 * 5 + 2 * 5 + 3 * 5);
    // A residue of type 2, of two classifications: the first's cascade
    // of two passes behind its flag, the second's of one.
    out.put(0, 6).put(2, 16);
    out
      .put(0, 24)
      .put(1 << 20, 24)
      .put(31, 24)
      .put(1, 6)
      .put(0xFF, 8);
    out.put(0b001, 3).put(1, 1).put(0b00100, 5);
    out.put(0b100, 3).put(0, 1);
    out.put(0xFFFF, 16).put(0xFF, 8);
    // Two mappings: the first of two submaps and one coupling step, a
    // bit a channel of two; the second as small as one is.
    out.put(1, 6);
    out.put(0, 16).put(1, 1).put(1, 4).put(1, 1).put(0, 8);
    out.put(0, 1).put(1, 1).put(0, 2);
    out.put(0, 4).put(1, 4);
    out.put(0xFFFFFF, 24).put(0xFFFFFF, 24);
    out
      .put(0, 16)
      .put(0, 1)
      .put(0, 1)
      .put(0, 2)
      .put(0xFFFFFF, 24);
    // Three modes: long, short, long — the last of the second mapping.
    out.put(2, 6);
    out.put(1, 1).put(0, 32).put(0, 8);
    out.put(0, 1).put(0, 32).put(0, 8);
    out.put(1, 1).put(0, 32).put(1, 8);
    out.put(1, 1);
    out.finish()
  }

  /// **The extradata's first and third packets are the stream's
  /// headers**, and its second, the encoder's comment, is left behind.
  #[test]
  fn the_extradata_gives_the_identification_and_setup_headers() {
    let first = identification(2, 44_100);
    let setup = setup(&[false, true]);
    let mut extradata = vec![2, 30, 9];
    extradata.extend_from_slice(&first);
    extradata.extend_from_slice(b"\x03vorbis--");
    extradata.extend_from_slice(&setup);
    let headers = Headers::from_extradata(&extradata).expect("three headers");
    assert_eq!(headers.identification(), first);
    assert_eq!(headers.setup(), setup);
    // The encoder's comment header is not written, and is not lost.
    assert_eq!(headers.encoder_comment(), Some(&b"\x03vorbis--"[..]));
    assert_eq!(
      Headers::new(&first, &setup).map(|apart| apart.encoder_comment()),
      Ok(None)
    );
    assert_eq!(headers.channels(), 2);
    assert_eq!(headers.sample_rate(), 44_100);
    assert_eq!(headers.tick_rate(), TickRate::new(44_100, 1));
    assert_eq!(headers.blocks.size(false), 256);
    assert_eq!(headers.blocks.size(true), 2048);
    assert_eq!(headers.blocks.modes.count, 2);
  }

  /// **Headers a reader would not open are refused by name**: extradata
  /// that is not three packets, an identification header of another
  /// length, signature or version, of no channel, of no rate or of no
  /// framing bit, of a block size out of the format's range or a short
  /// block longer than the long, and a setup header of another type.
  #[test]
  fn headers_a_reader_would_not_open_are_refused() {
    let setup = setup(&[false]);
    assert_eq!(
      Headers::from_extradata(&[1, 2, 3]),
      Err(HeaderRefusal::XiphHeaders)
    );
    let good = identification(1, 8000);
    // Behind 16-bit lengths: whole, the three; with bytes after the
    // third, refused, not cut short of them.
    let mut wide = Vec::new();
    for packet in [&good[..], b"\x03vorbis", &setup] {
      wide.extend_from_slice(&(packet.len() as u16).to_be_bytes());
      wide.extend_from_slice(packet);
    }
    assert!(Headers::from_extradata(&wide).is_ok());
    wide.extend_from_slice(b"eleven byte");
    assert_eq!(
      Headers::from_extradata(&wide),
      Err(HeaderRefusal::XiphHeaders)
    );
    assert!(Headers::new(&good, &setup).is_ok());
    let spoil = |at: usize, byte: u8| {
      let mut header = good.clone();
      header[at] = byte;
      Headers::new(&header, &setup).map(|_| ())
    };
    for (at, byte) in [
      (0, 3),
      (6, b'z'),
      (7, 1),
      (11, 0),
      // A sample rate past 31 bits; the framing bit clear, and set beside
      // another.
      (15, 0x80),
      (29, 0),
      (29, 3),
      // Blocks of 32 samples, of 16 384, and a short one above the long.
      (28, 0xB5),
      (28, 0xE8),
      (28, 0x89),
    ] {
      assert_eq!(
        spoil(at, byte),
        Err(HeaderRefusal::VorbisIdentification),
        "{at} {byte:#x}"
      );
    }
    assert_eq!(spoil(15, 0x7F), Ok(()));
    // The least and the greatest block, and the two equal.
    for sizes in [0x66, 0xDD, 0xD6, 0x88] {
      assert_eq!(spoil(28, sizes), Ok(()), "{sizes:#x}");
    }
    assert_eq!(
      Headers::new(&identification(1, 0), &setup),
      Err(HeaderRefusal::VorbisIdentification)
    );
    assert_eq!(
      Headers::new(&good[..29], &setup),
      Err(HeaderRefusal::VorbisIdentification)
    );
    let mut comment = setup.clone();
    comment[0] = 3;
    assert_eq!(
      Headers::new(&good, &comment),
      Err(HeaderRefusal::VorbisSetup)
    );
  }

  /// **The setup header is read through to its modes**, by every road the
  /// specification has: each codebook layout and lookup table, each floor
  /// type, a residue's cascades, a mapping's submaps and coupling. The
  /// modes read are the ones written, and a packet's first bits name its
  /// block by them.
  #[test]
  fn the_setup_header_is_read_through_to_its_modes() {
    for long in [
      &[false][..],
      &[true],
      &[false, true],
      &[true, false, false, true, true],
    ] {
      let read = Modes::read(&setup(long), 1).expect("a setup header");
      assert_eq!(usize::from(read.count), long.len());
      for (mode, &long) in long.iter().enumerate() {
        assert_eq!(read.long >> mode & 1 == 1, long, "mode {mode}");
      }
    }
    // Sixty-three modes, the most FFmpeg's reader takes: every third long.
    let many: Vec<bool> = (0..64).map(|mode| mode % 3 == 0).collect();
    let read = Modes::read(&setup(&many[..63]), 1).expect("sixty-three modes");
    assert_eq!(read.count, 63);
    assert_eq!(read.long, 0x1249_2492_4924_9249);
    assert_eq!(Modes::read(&setup(&many), 1), None);

    let winding = winding();
    assert_eq!(
      Modes::read(&winding, 2),
      Some(Modes {
        count: 3,
        long: 0b101
      })
    );
    let identified = identification(2, 48_000);
    let headers = Headers::new(&identified, &winding).expect("headers");
    // Three modes take two bits, after the bit that says audio.
    assert_eq!(headers.block_size(&[0b000]), Some(2048));
    assert_eq!(headers.block_size(&[0b010]), Some(256));
    assert_eq!(headers.block_size(&[0b100, 0xFF]), Some(2048));
    // The bits past the mode are the packet's own.
    assert_eq!(headers.block_size(&[0b1111_1010]), Some(256));
    // A fourth mode the header does not have, a header, and no byte.
    assert_eq!(headers.block_size(&[0b110]), None);
    assert_eq!(headers.block_size(&[0b001]), None);
    assert_eq!(headers.block_size(&[]), None);
    // One mode takes no bit: every audio packet is of it.
    let one = setup(&[true]);
    let identified = identification(1, 8000);
    let headers = Headers::new(&identified, &one).expect("headers");
    assert_eq!(headers.block_size(&[0xFE]), Some(2048));
    assert_eq!(headers.block_size(&[0xFF]), None);
  }

  /// **A setup header that does not read through to its modes is
  /// refused**: one that ends early, at any byte; one whose framing bit
  /// is clear; and one that states what the specification has not — a
  /// codebook without its pattern, a lookup table, a floor, a residue or
  /// a mapping of a type unknown, a time placeholder, a mapping's
  /// reserved bits or a mode's window that is not zero, a mode of a
  /// mapping the header lacks.
  #[test]
  fn a_setup_header_that_does_not_read_through_to_its_modes_is_refused() {
    for (channels, good) in [(1, setup(&[false, true])), (2, winding())] {
      assert!(Modes::read(&good, channels).is_some());
      for len in 0..good.len() {
        assert_eq!(Modes::read(&good[..len], channels), None, "{len} bytes");
      }
      let mut unframed = good.clone();
      // The framing bit is the last bit written.
      let last = unframed.last_mut().expect("a byte");
      *last &= !(1 << (7 - last.leading_zeros()));
      assert_eq!(Modes::read(&unframed, channels), None);
      // Zeros may lie behind the framing bit, and no bit that is set.
      let mut longer = good.clone();
      longer.extend([0, 0]);
      assert_eq!(Modes::read(&longer, channels), Modes::read(&good, channels));
      longer.push(0x80);
      assert_eq!(Modes::read(&longer, channels), None);
    }
    // Each spoils one field of the small header: its bit, from the end
    // of the prefix, and the bits it is.
    let small = |spoil: &dyn Fn(&mut Writer)| {
      let mut out = Writer::new(b"\x05vorbis");
      spoil(&mut out);
      Modes::read(&out.finish(), 1)
    };
    type Part = fn(&mut Writer);
    let parts: [(&str, Part); 9] = [
      ("pattern", |out| {
        out.put(0, 8).put(0x56_43_43, 24);
      }),
      ("lookup", |out| {
        out.put(0, 8).put(0x56_43_42, 24).put(1, 16).put(1, 24);
        out.put(0, 2).put(0, 5).put(3, 4);
      }),
      ("ordered past its entries", |out| {
        out.put(0, 8).put(0x56_43_42, 24).put(1, 16).put(2, 24);
        out.put(1, 1).put(0, 5).put(3, 2);
      }),
      ("time", |out| {
        out.put(0, 8);
        codebook(out, 1);
        out.put(0, 6).put(1, 16);
      }),
      ("floor", |out| {
        out.put(0, 8);
        codebook(out, 1);
        out.put(0, 6).put(0, 16).put(0, 6).put(2, 16);
      }),
      ("residue", |out| {
        out.put(0, 8);
        codebook(out, 1);
        out.put(0, 6).put(0, 16);
        out.put(0, 6).put(1, 16).put(0, 5).put(1, 2).put(7, 4);
        out.put(0, 6).put(3, 16);
      }),
      ("mapping", |out| {
        out.put(0, 8);
        codebook(out, 1);
        out.put(0, 6).put(0, 16);
        out.put(0, 6).put(1, 16).put(0, 5).put(1, 2).put(7, 4);
        out.put(0, 6).put(0, 16);
        out.put(0, 24).put(32, 24).put(15, 24).put(0, 6).put(0, 8);
        out.put(0, 3).put(0, 1);
        out.put(0, 6).put(1, 16);
      }),
      ("window", |out| {
        out.put(0, 8);
        codebook(out, 1);
        middle(out);
        out
          .put(0, 6)
          .put(0, 1)
          .put(1, 16)
          .put(0, 16)
          .put(0, 8)
          .put(1, 1);
      }),
      ("mode's mapping", |out| {
        out.put(0, 8);
        codebook(out, 1);
        middle(out);
        out.put(0, 6).put(0, 1).put(0, 32).put(1, 8).put(1, 1);
      }),
    ];
    for (name, part) in parts {
      // Zeros after it, so that no road ends for want of bytes alone.
      let spoiled = small(&|out| {
        part(out);
        out.put(0, 64).put(0, 64).put(0, 64).put(0, 64);
      });
      assert_eq!(spoiled, None, "{name}");
    }
    // The same roads, whole: the small header reads.
    assert!(
      small(&|out| {
        out.put(0, 8);
        codebook(out, 1);
        middle(out);
        modes(out, &[false]);
      })
      .is_some()
    );
  }

  /// **A lookup table of type 1 holds the greatest root of its entries**:
  /// the number whose power of the dimensions is the entries at most.
  #[test]
  fn a_lookup_table_holds_the_greatest_root_of_its_entries() {
    assert_eq!(lookup1_values(5, 0), None);
    for (entries, dimensions, values) in [
      (0, 1, 0),
      (7, 1, 7),
      (0xFF_FFFF, 1, 0xFF_FFFF),
      (0, 2, 0),
      (1, 2, 1),
      (3, 2, 1),
      (4, 2, 2),
      (8, 2, 2),
      (9, 2, 3),
      (0xFF_FFFF, 2, 4095),
      (0xFF_E001, 2, 4095),
      (0xFF_E000, 2, 4094),
      (26, 3, 2),
      (27, 3, 3),
      (625, 4, 5),
      (624, 4, 4),
      (0xFF_FFFF, 24, 1),
      (0xFF_FFFF, 23, 2),
      (0xFF_FFFF, 65_535, 1),
      (0, 65_535, 0),
    ] {
      assert_eq!(
        lookup1_values(entries, dimensions),
        Some(values),
        "{entries} {dimensions}"
      );
    }
  }

  fn timeline() -> Timeline {
    Headers::new(&identification(2, 48_000), &setup(&[false, true]))
      .expect("headers")
      .timeline()
  }

  /// A packet of the short block, and one of the long, whose window says a
  /// short block came before it, and one whose window says a long one did:
  /// the bit after its mode.
  const SHORT: &[u8] = &[0b00, 0xAA];
  const LONG: &[u8] = &[0b10, 0xAA];
  const LONG_AFTER_LONG: &[u8] = &[0b110, 0xAA];

  /// **A packet's position is the samples through its end**: a quarter
  /// of its block and of the block before it past the position before
  /// it — with the durations an encoder states, and with none. A short
  /// block after a long one opens its page, which FFmpeg's reader times
  /// from the page before; every other packet shares one.
  #[test]
  fn a_position_is_the_samples_through_the_packets_end() {
    // The blocks, and the samples each packet gives after the one before
    // it: 64 of a short block's quarter, 512 of a long one's.
    let packets: [(&[u8], u64); 7] = [
      (SHORT, 0),
      (LONG, 576),
      (LONG_AFTER_LONG, 1024),
      (SHORT, 576),
      (SHORT, 128),
      (SHORT, 128),
      (LONG, 576),
    ];
    for stated in [true, false] {
      let mut timeline = timeline();
      // FFmpeg's encoders present the first packet before the zero, for
      // the duration their parser counts it: it ends at zero.
      let mut at = -128i64;
      for (index, (data, samples)) in packets.into_iter().enumerate() {
        let duration = if index == 0 { 128 } else { samples };
        let packet = if stated {
          Packet::new(data, at, duration)
        } else {
          Packet::without_duration(data, at)
        };
        let (next, placed) = timeline.place(&packet).expect("in step");
        at += duration as i64;
        assert_eq!(placed.position.get(), at as u64, "packet {index}");
        assert_eq!((placed.start, placed.end), (at - duration as i64, at));
        assert_eq!(timeline.ticks_through(placed.position.get()), at);
        let opens = index == 3;
        assert_eq!(
          placed.placement,
          if opens {
            Placement::Opening
          } else {
            Placement::Shared
          },
          "packet {index}"
        );
        assert!(!placed.ends);
        timeline = next;
      }
    }
  }

  /// **A first packet FFmpeg's reader reads otherwise is told apart**:
  /// the reader reads a first packet lasting a quarter of its block and of
  /// the short block before a short one, or of the block a long one's
  /// window names — 128, 576 or 1024 here. One that lasts that is read so,
  /// stated or counted; one stated otherwise is not, and no packet after
  /// the first is. Of a stream whose first mode is of the long block, a
  /// short first packet counted as FFmpeg's encoders count it — after the
  /// first mode's block — lasts 576, and is read lasting 128.
  #[test]
  fn a_first_packet_ffmpeg_reads_otherwise_is_told_apart() {
    let otherwise = |timeline: Timeline, packet: Packet<'_>| {
      let (_, placed) = timeline.place(&packet).expect("a first packet");
      timeline.reads_first_otherwise(&packet, &placed)
    };
    for (packet, read_otherwise) in [
      (Packet::new(SHORT, -128, 128), false),
      (Packet::without_duration(SHORT, -128), false),
      (Packet::new(LONG, -576, 576), false),
      (Packet::without_duration(LONG_AFTER_LONG, -1024), false),
      (Packet::new(SHORT, -127, 127), true),
      (Packet::new(SHORT, 0, 0), true),
      (Packet::new(LONG, -1024, 1024), true),
      (Packet::new(LONG_AFTER_LONG, -576, 576), true),
    ] {
      assert_eq!(otherwise(timeline(), packet), read_otherwise, "{packet:?}");
    }
    let (second, _) = timeline()
      .place(&Packet::new(SHORT, -128, 128))
      .expect("the first");
    let packet = Packet::new(SHORT, 0, 100);
    let (_, placed) = second.place(&packet).expect("a cut");
    assert!(!second.reads_first_otherwise(&packet, &placed));
    let long_first = Headers::new(&identification(2, 48_000), &setup(&[true, false]))
      .expect("headers")
      .timeline();
    // The second mode is of the short block: its bit set.
    let short = &[0b10, 0xAA];
    let (_, placed) = long_first
      .place(&Packet::without_duration(short, -576))
      .expect("a first packet");
    assert_eq!(placed.end - placed.start, 576);
    assert!(long_first.reads_first_otherwise(&Packet::without_duration(short, -576), &placed));
  }

  /// **The first packet ends where its times say**: it gives no sample,
  /// so a caller that counts it none, and presents it at the stream's
  /// zero, states the same stream as one that counts it as FFmpeg does.
  /// With no duration stated it is counted as FFmpeg's parser counts it:
  /// a quarter of its block and of the block taken to lie before it —
  /// the first mode's, or the one a long block's window names. A short
  /// block after a long first packet that ends at zero is refused: its
  /// page would follow one that states zero, which FFmpeg's reader takes
  /// for no time, and it would be timed back as a short block after none.
  #[test]
  fn the_first_packet_ends_where_its_times_say() {
    for (first, second) in [
      (Packet::new(LONG, -576, 576), 0),
      (Packet::new(LONG, 0, 0), 0),
      (Packet::without_duration(LONG, -576), 0),
      (Packet::without_duration(LONG_AFTER_LONG, -1024), 0),
      (Packet::without_duration(SHORT, -128), 0),
      // A short block states nothing of the block before it: the bit is
      // the packet's own.
      (Packet::without_duration(&[0b100, 0xAA], -128), 0),
      (Packet::new(SHORT, 1000, 24), 1024),
    ] {
      let (timeline, placed) = timeline().place(&first).expect("the first");
      assert_eq!(placed.position.get(), second as u64);
      let block = if first.data()[0] & 0b10 != 0 { 512 } else { 64 };
      let long = if block == 512 { LONG_AFTER_LONG } else { LONG };
      let (_, placed) = timeline
        .place(&Packet::without_duration(long, second))
        .expect("the second");
      assert_eq!(placed.position.get(), second as u64 + block + 512);
      let short = timeline.place(&Packet::without_duration(SHORT, second));
      if block == 512 && second == 0 {
        assert_eq!(short, Err(PacketRefusal::VorbisShortBlockAtZero { pts: 0 }));
      } else {
        let (_, placed) = short.expect("a short second");
        assert_eq!(placed.position.get(), second as u64 + block + 64);
      }
    }
    // After a long first packet that ends past zero, the short block
    // opens its page.
    let (late, _) = timeline()
      .place(&Packet::new(LONG, 1000, 24))
      .expect("the first");
    let (_, placed) = late
      .place(&Packet::without_duration(SHORT, 1024))
      .expect("the second");
    assert_eq!(placed.position.get(), 1024 + 512 + 64);
    assert_eq!(placed.placement, Placement::Opening);
    // A first packet that ends before the stream's zero has no position.
    assert_eq!(
      timeline().place(&Packet::new(SHORT, -3, 2)),
      Err(PacketRefusal::Unrepresentable {
        pts: -3,
        duration: 2
      })
    );
    assert_eq!(
      timeline().place(&Packet::without_duration(SHORT, -129)),
      Err(PacketRefusal::Unrepresentable {
        pts: -129,
        duration: 128
      })
    );
  }

  /// **A long block that names another block before it than the packet
  /// before it is of is refused by name**, whatever times it states, and
  /// the one that names it is taken. A short block names none. Where the
  /// two blocks are of one size, either name is that size; and of a stream
  /// of one mode, whose mode takes no bit, the block is named by the next
  /// bit, and FFmpeg's reader reads it in the one after: both are held.
  #[test]
  fn a_long_block_that_names_another_before_it_is_refused() {
    let after = |first: &[u8], second: &[u8], timeline: Timeline| {
      let (timeline, placed) = timeline
        .place(&Packet::new(first, 5000, 10))
        .expect("the first");
      timeline
        .place(&Packet::without_duration(second, placed.end))
        .map(|(_, second)| second.end - placed.end)
    };
    let refused = |named, previous| Err(PacketRefusal::VorbisBlockBefore { named, previous });
    assert_eq!(after(SHORT, LONG, timeline()), Ok(576));
    assert_eq!(
      after(SHORT, LONG_AFTER_LONG, timeline()),
      refused(2048, 256)
    );
    assert_eq!(after(LONG, LONG_AFTER_LONG, timeline()), Ok(1024));
    assert_eq!(after(LONG, LONG, timeline()), refused(256, 2048));
    assert_eq!(after(LONG, &[0b100, 0xAA], timeline()), Ok(576));
    let of = |sizes: u8, modes: &[bool]| {
      let mut identification = identification(2, 48_000);
      identification[28] = sizes;
      Headers::new(&identification, &setup(modes))
        .expect("headers")
        .timeline()
    };
    for long in [LONG, LONG_AFTER_LONG] {
      assert_eq!(after(LONG, long, of(0x88, &[false, true])), Ok(128));
    }
    for (bits, taken) in [
      (0b110, Ok(1024)),
      (0b100, refused(256, 2048)),
      (0b010, refused(256, 2048)),
    ] {
      assert_eq!(after(&[0b110], &[bits], of(0xB8, &[true])), taken);
    }
  }

  /// **Times the samples contradict are refused by name**: a packet that
  /// states more ticks than it gives samples, one presented after the
  /// last one's end or before it, and a packet after one cut short —
  /// which only the last is, an encoder ending its stream inside a block.
  #[test]
  fn times_the_samples_contradict_are_refused() {
    let (timeline, _) = timeline()
      .place(&Packet::new(SHORT, -128, 128))
      .expect("the first");
    assert_eq!(
      timeline.place(&Packet::new(SHORT, 0, 129)),
      Err(PacketRefusal::DurationDisagrees {
        stated: 129,
        samples: 128
      })
    );
    assert_eq!(
      timeline.place(&Packet::new(SHORT, 1, 128)),
      Err(PacketRefusal::Gap {
        expected: 0,
        offered: 1
      })
    );
    assert_eq!(
      timeline.place(&Packet::without_duration(SHORT, -1)),
      Err(PacketRefusal::Overlap {
        expected: 0,
        offered: -1
      })
    );
    let (cut, placed) = timeline
      .place(&Packet::new(LONG, 0, 100))
      .expect("the last, cut");
    assert_eq!(placed.position.get(), 100);
    // A cut packet opens its page and ends the stream there: FFmpeg's
    // reader cuts only the last page's packets, timed from the page
    // before.
    assert_eq!(placed.placement, Placement::Opening);
    assert!(placed.ends);
    assert_eq!(
      cut.place(&Packet::new(SHORT, 100, 576)),
      Err(PacketRefusal::AfterCut {
        stated: 100,
        samples: 576
      })
    );
    // Cut to nothing, it ends where the one before it did.
    let (_, placed) = timeline
      .place(&Packet::new(LONG, 0, 0))
      .expect("the last, cut whole");
    assert_eq!(placed.position.get(), 0);
    // So it does in a stream that began after its zero.
    let (late, _) = self::timeline()
      .place(&Packet::new(SHORT, 872, 128))
      .expect("a late start");
    let (late, placed) = late
      .place(&Packet::new(SHORT, 1000, 128))
      .expect("the second");
    assert_eq!(placed.placement, Placement::Shared);
    let (_, placed) = late
      .place(&Packet::new(SHORT, 1128, 28))
      .expect("the last, cut");
    assert_eq!(placed.position.get(), 1156);
    assert_eq!(placed.placement, Placement::Opening);
    assert!(placed.ends);
  }

  /// **A packet that ends where its blocks end it is in place, however
  /// late it states its start**: it begins where the one before it ended
  /// and lasts its samples, as one that states its own start does, and
  /// the stream goes on after it. libavformat's Ogg demuxer states a short
  /// block after a long one so, 128 ticks long in place of 576. An end a
  /// tick from there is a gap, whatever lies between; so is one stated by
  /// a packet of no tick, which states no end to go by; and one that
  /// starts early is an overlap or a duration of too many ticks. A packet
  /// lost before it is told only where its end is moved by that: one cut by
  /// as many samples as were lost is in place.
  #[test]
  fn a_packet_that_ends_where_its_blocks_do_is_in_place() {
    let (first, _) = timeline()
      .place(&Packet::new(SHORT, -128, 128))
      .expect("the first");
    let (long, _) = first
      .place(&Packet::new(LONG, 0, 576))
      .expect("a long block");
    let whole = long.place(&Packet::new(SHORT, 576, 576)).expect("whole");
    assert_eq!(
      (whole.1.start, whole.1.end, whole.1.ends),
      (576, 1152, false)
    );
    for ticks in [1, 128, 575] {
      let late = Packet::new(SHORT, 1152 - ticks, ticks as u64);
      assert_eq!(long.place(&late), Ok(whole), "{ticks}");
    }
    // Wherever the block before it is of the same size, too.
    assert_eq!(
      whole.0.place(&Packet::new(SHORT, 1200, 80)),
      whole.0.place(&Packet::new(SHORT, 1152, 128))
    );
    // Of a packet of 128 samples lost, the one after it is so too where it
    // is cut by those 128, and is after a gap where it is cut by others.
    let after_lost = |duration| whole.0.place(&Packet::new(LONG, 1280, duration));
    assert_eq!(
      after_lost(448),
      whole.0.place(&Packet::new(LONG, 1152, 576))
    );
    for duration in [447, 449, 576] {
      assert_eq!(
        after_lost(duration),
        Err(PacketRefusal::Gap {
          expected: 1152,
          offered: 1280
        })
      );
    }
    let gap = |offered| {
      Err(PacketRefusal::Gap {
        expected: 576,
        offered,
      })
    };
    for (pts, duration) in [
      (1024, 127),
      (1024, 129),
      (1025, 128),
      (1152, 0),
      (1152, 128),
    ] {
      assert_eq!(
        long.place(&Packet::new(SHORT, pts, duration)),
        gap(pts),
        "{pts} {duration}"
      );
    }
    assert_eq!(
      long.place(&Packet::without_duration(SHORT, 1024)),
      gap(1024)
    );
    assert_eq!(
      long.place(&Packet::new(SHORT, 448, 704)),
      Err(PacketRefusal::DurationDisagrees {
        stated: 704,
        samples: 576
      })
    );
    assert_eq!(
      long.place(&Packet::new(SHORT, 575, 576)),
      Err(PacketRefusal::Overlap {
        expected: 576,
        offered: 575
      })
    );
  }

  /// **A packet a decoder passes over is refused by name**: one of no
  /// bytes, a header among the audio, and a mode the setup header does
  /// not have.
  #[test]
  fn a_packet_that_is_not_audio_is_refused() {
    let timeline = Headers::new(&identification(2, 44_100), &setup(&[false, true, true]))
      .expect("headers")
      .timeline();
    for packet in [&[][..], &[1], b"\x05vorbis", &[0b110]] {
      assert_eq!(
        timeline.place(&Packet::new(packet, 0, 64)),
        Err(PacketRefusal::VorbisNotAudio)
      );
    }
  }
}
