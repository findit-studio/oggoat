//! The framing: one logical bitstream's packets, laid into pages
//! (RFC 3533).
//!
//! [`LogicalStream`] is the whole of it. It performs no I/O and allocates
//! nothing: it takes a packet's bytes, lays them into the page it holds
//! open in a buffer the caller gave it, and hands out each finished page
//! as the bytes to write — a header and a body ([`Page`]). What it holds
//! is one page: no buffer grows with the stream.
//!
//! # A page
//!
//! A page is a header of 27 bytes, a segment table of up to 255 lacing
//! values, and the body those values measure, up to 65 025 bytes
//! (RFC 3533, section 6). A packet is cut into segments of 255 bytes and a
//! last one shorter — of no bytes where the packet's length is a multiple
//! of 255 — so that a lacing value below 255 ends a packet, and a page
//! whose last value is 255 ends inside one, which the next page continues
//! ([`Page::is_continued`]). The header states the position of the last
//! packet the page completes ([`GranulePosition`]), or none where it
//! completes no packet; the stream's serial number ([`Serial`]); the
//! page's number in its stream, from zero; and the checksum of the whole
//! page ([`crate::crc`]). The first page of a stream is marked so, and
//! holds the stream's first packet alone; the last is marked so.
//!
//! # Where a page ends
//!
//! A page is closed, by this module's own rules:
//!
//! - when its segment table is full;
//! - before a packet that does not fit in what is left of it, so that a
//!   packet starts a page wherever it must be continued at all — as
//!   FFmpeg's writer lays them (`ogg_buffer_data`, `oggenc.c` 238–242 in
//!   FFmpeg 9.0.1) — but where the packet after it is placed with it,
//!   and the two fit a page only from its last lacing value
//!   ([`Placement::WithPrevious`]);
//! - after the stream's first packet, which stands alone on the first
//!   page;
//! - after a packet that completes with the body at the caller's target or
//!   past it ([`LogicalStream::with_page_target`]);
//!
//! and by the caller's, packet by packet ([`Placement`]): a mapping names
//! the packets that must end their page, or have one to themselves.
//!
//! # The last page is held
//!
//! The page that ends a stream carries a mark, and a page handed out
//! cannot be marked. So a closed page stays in its buffer until the stream
//! has something after it: the next packet hands it out first, and
//! [`LogicalStream::finish`] hands it out marked. A page that ends inside
//! a packet is never the last, and is handed out at once.
//! [`LogicalStream::flush`] hands out what is held now, unmarked — the
//! header pages of a stream leave so, ahead of any other stream's data —
//! and a stream that ends with nothing held ends on a page of no segments,
//! which RFC 3533 allows (section 4).
//!
//! # Pages straight from the packet
//!
//! A packet with a whole page of bytes still to lay, at the start of a
//! page, is not copied: the page's body is the packet's own 65 025 bytes,
//! and only its header is made here ([`Pages`]). A packet that shares its
//! page with others, and a packet's last bytes, are copied into the buffer
//! once.
//!
//! # A refusal changes nothing
//!
//! [`LogicalStream::push`] judges a packet before it lays a byte
//! ([`PageRefusal`]), and a refused packet leaves the stream as it was.
//! The pages of an admitted packet are handed out one at a time
//! ([`Pages::next`]); a [`Pages`] let go before its last page — dropped,
//! or forgotten — leaves the packet half laid, and the stream failed:
//! every later call is refused by name ([`PageRefusal::Failed`]).

use core::fmt;

use crate::crc;

/// The bytes of a page's header before its segment table.
pub const HEADER_BYTES: usize = 27;
/// The most lacing values a page's segment table holds.
pub const SEGMENTS_MAX: usize = 255;
/// The bytes of a full segment, and the lacing value that says a packet
/// goes on.
pub const SEGMENT_BYTES: usize = 255;
/// The most bytes a page's body holds: 255 segments of 255 bytes.
pub const BODY_BYTES_MAX: usize = SEGMENTS_MAX * SEGMENT_BYTES;
/// The most bytes a page's header holds, its segment table full.
pub const HEADER_BYTES_MAX: usize = HEADER_BYTES + SEGMENTS_MAX;
/// The most bytes a page holds: 65 307 (RFC 3533, section 6).
pub const PAGE_BYTES_MAX: usize = HEADER_BYTES_MAX + BODY_BYTES_MAX;
/// The largest packet that fits one page: a packet of 65 025 bytes needs a
/// 256th lacing value, of zero.
pub const SINGLE_PAGE_PACKET_BYTES_MAX: usize = BODY_BYTES_MAX - 1;
/// The smallest buffer a [`LogicalStream`] takes: one full segment.
pub const BUFFER_BYTES_MIN: usize = SEGMENT_BYTES;
/// The most bytes a packet has ([`PageRefusal::PacketTooLong`]).
pub const PACKET_BYTES_MAX: usize = 1 << 30;

/// The header flag of a page that begins inside a packet.
const CONTINUED: u8 = 0x01;
/// The header flag of a stream's first page.
const FIRST: u8 = 0x02;
/// The header flag of a stream's last page.
const LAST: u8 = 0x04;

/// The granule position field of a page that completes no packet: `-1` in
/// two's complement (RFC 3533, section 6, field 4).
const NO_POSITION: u64 = u64::MAX;

/// A logical bitstream's serial number: what tells its pages from another
/// stream's in the same physical stream, where each must be unique
/// (RFC 3533, section 4).
///
/// The caller chooses it. This crate draws no random number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Serial(u32);

impl Serial {
  /// The serial number `value`.
  pub const fn new(value: u32) -> Self {
    Self(value)
  }

  /// The number.
  pub const fn get(self) -> u32 {
    self.0
  }
}

impl fmt::Display for Serial {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{:#010x}", self.0)
  }
}

/// A granule position: where a packet ends, in the units its mapping
/// gives the stream ([`crate::mapping`]).
///
/// The field is 64 bits, read by some as signed, and its value of all
/// ones says that a page completes no packet. So a position is at most
/// `i64::MAX`, and the type holds no other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GranulePosition(u64);

impl GranulePosition {
  /// The position of a header packet, and of a stream before any sample.
  pub const ZERO: Self = Self(0);
  /// The greatest position the field states.
  pub const MAX: Self = Self(i64::MAX as u64);

  /// The position `value`, or `None` past [`Self::MAX`].
  pub const fn new(value: u64) -> Option<Self> {
    if value <= Self::MAX.0 {
      Some(Self(value))
    } else {
      None
    }
  }

  /// The position, as the field states it.
  pub const fn get(self) -> u64 {
    self.0
  }
}

impl fmt::Display for GranulePosition {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(f)
  }
}

/// Where a packet may lie among its neighbours, as its mapping rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Placement {
  /// It may share its pages with the packets before and after it.
  #[default]
  Shared,
  /// It ends its page: the next packet begins a fresh one. A mapping's
  /// last header packet lies so.
  Closing,
  /// It begins a fresh page and ends its page: no other packet shares a
  /// page with it. A stream's first packet lies so whatever is asked.
  Alone,
  /// It begins a fresh page, which the packets after it may share.
  Opening,
  /// It shares a page with the packet laid before it — and with every
  /// packet that one shares a page with so, back to the first not placed
  /// so, which begins that page: the page held is ended before that
  /// first packet — or before its last lacing value, where they do not
  /// fit a page together — and the packets are carried to the next page
  /// with this one. Refused where no packet is held to carry
  /// ([`PageRefusal::NoPacketToJoin`]) or they do not fit
  /// ([`PageRefusal::JoinTooLarge`]).
  WithPrevious,
}

/// A refusal of the framing's own. The stream is as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PageRefusal {
  /// The buffer cannot hold one full segment.
  #[error("a page buffer of {bytes} bytes cannot hold one segment of {BUFFER_BYTES_MIN}")]
  BufferTooSmall {
    /// The buffer's bytes.
    bytes: usize,
  },
  /// The stream's first packet does not fit its first page, where it
  /// stands alone and whole: a reader names the stream by that page.
  #[error("the stream's first packet of {bytes} bytes does not fit its first page of {most}")]
  FirstPacketTooLarge {
    /// The packet's bytes.
    bytes: usize,
    /// The most the first page holds: [`SINGLE_PAGE_PACKET_BYTES_MAX`],
    /// or the buffer's bytes where they are fewer.
    most: usize,
  },
  /// The packet is past [`PACKET_BYTES_MAX`]. The format holds a longer
  /// one; FFmpeg's reader gathers a packet in a buffer it doubles and
  /// cannot double past 2³¹ bytes (`ogg_new_buf`, `ogg_read_page`,
  /// `oggdec.c` in FFmpeg 9.0.1), and hands back one of 2³⁰ whole.
  #[error("a packet of {bytes} bytes is past {PACKET_BYTES_MAX}")]
  PacketTooLong {
    /// The packet's bytes.
    bytes: usize,
  },
  /// The packet ends before the one before it: positions in a stream do
  /// not go back.
  #[error("granule positions must not go back: {offered} after {last}")]
  PositionWentBack {
    /// The last position laid.
    last: GranulePosition,
    /// The position offered.
    offered: GranulePosition,
  },
  /// The stream has numbered every page 32 bits can.
  #[error("the stream has no page sequence number left")]
  SequenceExhausted,
  /// A packet placed with the one before it
  /// ([`Placement::WithPrevious`]) where none is held to share its page:
  /// none was laid since the page held was handed out, or it is the
  /// stream's first, which has its page to itself.
  #[error("no packet is held for this one to share a page with")]
  NoPacketToJoin,
  /// A packet placed with the one before it does not fit a page beside
  /// that packet's last lacing value — or, where that one was placed
  /// with the packets before it, beside the last lacing value of the
  /// first of them and the whole of the others.
  #[error(
    "a packet of {bytes} bytes does not fit a page beside the packets before it: {most} at most"
  )]
  JoinTooLarge {
    /// The packet's bytes.
    bytes: usize,
    /// The most that fits: zero where the packets before it leave the
    /// page no lacing value, and none fits.
    most: usize,
  },
  /// The stream has ended ([`LogicalStream::finish`]).
  #[error("the stream has ended")]
  Ended,
  /// A packet's pages were left unread ([`Pages`]), the packet half laid.
  #[error("the stream failed: a packet's pages were left unread")]
  Failed,
}

/// A finished page: the bytes to write, header then body.
///
/// The two lie apart — the header in the stream's own storage, the body
/// in the page buffer or in the packet itself — so that neither is copied
/// to stand beside the other. A sink that takes several buffers at once
/// can be handed both.
#[derive(Clone, Copy)]
pub struct Page<'a> {
  header: &'a [u8],
  body: &'a [u8],
}

impl<'a> Page<'a> {
  /// The header: 27 bytes and the segment table, the checksum in place.
  pub const fn header(&self) -> &'a [u8] {
    self.header
  }

  /// The body: the bytes the segment table measures.
  pub const fn body(&self) -> &'a [u8] {
    self.body
  }

  /// The page's bytes: the header's and the body's.
  pub const fn len(&self) -> usize {
    self.header.len() + self.body.len()
  }

  /// Never: a page holds its header at least.
  pub const fn is_empty(&self) -> bool {
    false
  }

  /// The segment table: one lacing value a segment.
  pub fn segments(&self) -> &'a [u8] {
    &self.header[HEADER_BYTES..]
  }

  /// Whether the page begins inside a packet the page before it left
  /// unfinished.
  pub const fn is_continued(&self) -> bool {
    self.header[5] & CONTINUED != 0
  }

  /// Whether this is its stream's first page.
  pub const fn is_first(&self) -> bool {
    self.header[5] & FIRST != 0
  }

  /// Whether this is its stream's last page.
  pub const fn is_last(&self) -> bool {
    self.header[5] & LAST != 0
  }

  /// The position of the last packet the page completes, or `None` where
  /// it completes none.
  pub fn granule_position(&self) -> Option<GranulePosition> {
    GranulePosition::new(u64::from_le_bytes(self.field::<8>(6)))
  }

  /// The stream's serial number.
  pub fn serial(&self) -> Serial {
    Serial(u32::from_le_bytes(self.field::<4>(14)))
  }

  /// The page's number in its stream, from zero.
  pub fn sequence(&self) -> u32 {
    u32::from_le_bytes(self.field::<4>(18))
  }

  /// The page's checksum, as its header states it.
  pub fn checksum(&self) -> u32 {
    u32::from_le_bytes(self.field::<4>(22))
  }

  fn field<const N: usize>(&self, at: usize) -> [u8; N] {
    let mut field = [0; N];
    field.copy_from_slice(&self.header[at..at + N]);
    field
  }
}

impl fmt::Debug for Page<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Page")
      .field("serial", &self.serial())
      .field("sequence", &self.sequence())
      .field("granule_position", &self.granule_position())
      .field("continued", &self.is_continued())
      .field("first", &self.is_first())
      .field("last", &self.is_last())
      .field("segments", &self.segments().len())
      .field("body", &self.body.len())
      .finish()
  }
}

/// What a page's header states beside its segment table.
struct Mark {
  flags: u8,
  position: u64,
  serial: u32,
  sequence: u32,
}

/// Writes the header of a page of `segments` lacing values, which lie
/// behind the fixed part already, over `body`: its fields, and the
/// checksum of the whole page. Answers the page's bytes.
fn stamp(header: &mut [u8; HEADER_BYTES_MAX], segments: usize, mark: Mark, body: &[u8]) -> usize {
  let header = &mut header[..HEADER_BYTES + segments];
  header[..4].copy_from_slice(b"OggS");
  header[4] = 0;
  header[5] = mark.flags;
  header[6..14].copy_from_slice(&mark.position.to_le_bytes());
  header[14..18].copy_from_slice(&mark.serial.to_le_bytes());
  header[18..22].copy_from_slice(&mark.sequence.to_le_bytes());
  header[22..26].fill(0);
  header[26] = segments as u8;
  let sum = crc::update(crc::update(0, header), body);
  header[22..26].copy_from_slice(&sum.to_le_bytes());
  header.len() + body.len()
}

/// What a stream has laid and handed out so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
  /// The packets laid whole.
  pub packets: u64,
  /// The pages handed out.
  pub pages: u64,
  /// The bytes of those pages, headers and bodies.
  pub bytes: u64,
}

/// Where a stream is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
  /// It takes packets.
  Live,
  /// Its last page was handed out.
  Ended,
  /// A packet was left half laid — or is being laid: a packet's pages
  /// leave the stream so until the last of them is read, so that letting
  /// go of them by any road, a drop or a `mem::forget`, leaves it failed.
  Failed,
}

/// A page buffer: bytes in one place, the same however they are reached
/// and as many on every reach — an array, a mutable slice, and with
/// `alloc` a boxed slice or a vector ([`LogicalStream`]).
///
/// Sealed: the stream measures its buffer once and writes into it at
/// what it measured, which only holds of bytes that stay where they are.
/// A type of the caller's own is not taken, though it answers bytes by
/// [`AsRef`] and by [`AsMut`]: the two could be different bytes, or of
/// different lengths.
///
/// ```compile_fail
/// use oggoat::page::{LogicalStream, Serial};
///
/// /// Reads one region and writes another, shorter one.
/// struct TwoViews([u8; 4096], [u8; 1]);
/// impl AsRef<[u8]> for TwoViews {
///   fn as_ref(&self) -> &[u8] { &self.0 }
/// }
/// impl AsMut<[u8]> for TwoViews {
///   fn as_mut(&mut self) -> &mut [u8] { &mut self.1 }
/// }
/// let _ = LogicalStream::new(Serial::new(1), TwoViews([0; 4096], [0; 1]));
/// ```
pub trait PageBuffer: sealed::Bytes {}

impl<T: sealed::Bytes> PageBuffer for T {}

/// The one view of a [`PageBuffer`]'s bytes, which no type outside the
/// crate gives.
mod sealed {
  // The unit tests make their buffers in vectors, with `alloc` or not.
  #[cfg(any(feature = "alloc", test))]
  use std::{boxed::Box, vec::Vec};

  /// Bytes in one place, the same on every reach.
  pub trait Bytes {
    /// The bytes, to write.
    fn bytes(&mut self) -> &mut [u8];
    /// The bytes, to read.
    fn bytes_ref(&self) -> &[u8];
  }

  impl<const N: usize> Bytes for [u8; N] {
    fn bytes(&mut self) -> &mut [u8] {
      self
    }
    fn bytes_ref(&self) -> &[u8] {
      self
    }
  }

  impl Bytes for &mut [u8] {
    fn bytes(&mut self) -> &mut [u8] {
      self
    }
    fn bytes_ref(&self) -> &[u8] {
      self
    }
  }

  #[cfg(any(feature = "alloc", test))]
  impl Bytes for Box<[u8]> {
    fn bytes(&mut self) -> &mut [u8] {
      self
    }
    fn bytes_ref(&self) -> &[u8] {
      self
    }
  }

  // The stream holds the vector, and nothing changes its length.
  #[cfg(any(feature = "alloc", test))]
  impl Bytes for Vec<u8> {
    fn bytes(&mut self) -> &mut [u8] {
      self
    }
    fn bytes_ref(&self) -> &[u8] {
      self
    }
  }
}

/// One logical bitstream: its packets in, its pages out (see [the
/// module](self)).
///
/// `B` is the page buffer, the caller's ([`PageBuffer`]): an array, a
/// mutable slice, a boxed slice or a vector. The stream uses up to
/// [`BODY_BYTES_MAX`] of it and needs [`BUFFER_BYTES_MIN`]; with fewer
/// than [`BODY_BYTES_MAX`] its own pages are that much smaller, and a
/// packet's whole pages are still taken straight from the packet.
pub struct LogicalStream<B> {
  serial: Serial,
  buffer: B,
  /// The bytes of `buffer` the stream uses.
  capacity: usize,
  /// A page is closed once a packet completes with the body at this or
  /// past it.
  target: usize,
  /// The header of the page being handed out, and, from
  /// [`HEADER_BYTES`], the lacing values of the page held open.
  header: [u8; HEADER_BYTES_MAX],
  /// The lacing values of the page held open.
  segments: usize,
  /// The body bytes of the page held open.
  filled: usize,
  /// The position of the last packet the open page completes.
  position: Option<GranulePosition>,
  /// The position a page states where no packet ends on it.
  unended: u64,
  /// What the page being handed out leaves to the next.
  carry: Option<Carry>,
  /// Where the packets that end on one page with the last begin on the
  /// open page: the last packet's part, or — where it was placed with the
  /// packet before it — where that one's begin.
  chain: Part,
  /// Whether the open page begins inside a packet.
  continued: bool,
  /// Whether the open page is closed: nothing more is laid into it.
  closed: bool,
  /// Whether the page in the buffer, or one straight from a packet, was
  /// handed out, and is to be cleared before anything else.
  handed: bool,
  /// The next page's number.
  sequence: u64,
  /// The last position laid.
  last: GranulePosition,
  life: Life,
  counts: Counts,
}

impl<B: PageBuffer> LogicalStream<B> {
  /// A stream of the serial number `serial`, its pages built in `buffer`.
  pub fn new(serial: Serial, buffer: B) -> Result<Self, PageRefusal> {
    let bytes = buffer.bytes_ref().len();
    if bytes < BUFFER_BYTES_MIN {
      return Err(PageRefusal::BufferTooSmall { bytes });
    }
    Ok(Self {
      serial,
      buffer,
      capacity: bytes.min(BODY_BYTES_MAX),
      target: usize::MAX,
      header: [0; HEADER_BYTES_MAX],
      segments: 0,
      filled: 0,
      position: None,
      unended: NO_POSITION,
      carry: None,
      chain: Part {
        segment: 0,
        byte: 0,
        before: None,
      },
      continued: false,
      closed: false,
      handed: false,
      sequence: 0,
      last: GranulePosition::ZERO,
      life: Life::Live,
      counts: Counts::default(),
    })
  }

  /// Closes a page once a packet completes with its body at `bytes` or
  /// past it. By default a page is filled until its segment table is
  /// full, the buffer is, or a packet's [`Placement`] ends it.
  #[must_use]
  pub fn with_page_target(mut self, bytes: usize) -> Self {
    self.target = bytes.max(1);
    self
  }

  /// The stream's serial number.
  pub const fn serial(&self) -> Serial {
    self.serial
  }

  /// What the stream has laid and handed out.
  pub const fn counts(&self) -> Counts {
    self.counts
  }

  /// The position of the last packet laid: zero before any.
  pub const fn last_position(&self) -> GranulePosition {
    self.last
  }

  /// Has the pages no packet ends on state `position` from now on, or no
  /// position where it is `None`, as RFC 3533 has them (section 6), and
  /// as every stream's do until this is called.
  ///
  /// A mapping that has every header page state zero has a header page
  /// that a long comment is continued across state zero too: Theora's
  /// (Appendix A.2.1), Vorbis's (Appendix A.2) and FLAC's (RFC 9639,
  /// section 10.1). Its headers are laid so, and then this is called
  /// with `None` before the first data packet.
  pub const fn set_unended_position(&mut self, position: Option<GranulePosition>) {
    self.unended = match position {
      Some(position) => position.get(),
      None => NO_POSITION,
    };
  }

  /// Whether the page held open is fresh: the next packet begins it.
  pub const fn at_page_start(&self) -> bool {
    let open = self.open();
    open.closed || open.segments == 0
  }

  /// Whether the stream has ended.
  pub const fn is_ended(&self) -> bool {
    matches!(self.life, Life::Ended)
  }

  /// The buffer, handed back.
  pub fn into_buffer(self) -> B {
    self.buffer
  }

  /// Lays `packet`, which ends at `position`, and answers the pages it
  /// finishes — the page held before it among them, where one was. A
  /// header packet's position is zero.
  ///
  /// Every page must be read ([`Pages::next`]) before the stream is used
  /// again: see [the module](self).
  pub fn push<'s, 'p>(
    &'s mut self,
    packet: &'p [u8],
    position: GranulePosition,
    placement: Placement,
  ) -> Result<Pages<'s, 'p, B>, PageRefusal> {
    let laying = self.begin(packet.len(), position, placement)?;
    // Until the last page is read: whatever becomes of the pages.
    self.life = Life::Failed;
    Ok(Pages {
      stream: self,
      packet,
      laying,
    })
  }

  /// Hands out the page held now, as it is and unmarked, or `None` where
  /// nothing is held. The next packet begins a fresh page.
  ///
  /// A stream that ends just after a flush ends on a page of no segments
  /// ([`Self::finish`]).
  pub fn flush(&mut self) -> Result<Option<Page<'_>>, PageRefusal> {
    Ok(self.seal_held()?.then(|| self.held()))
  }

  /// Ends the stream: hands out its last page, marked so — the page held,
  /// or a page of no segments where none is.
  pub fn finish(&mut self) -> Result<Page<'_>, PageRefusal> {
    self.seal_last()?;
    Ok(self.held())
  }

  /// Judges a packet of `len` bytes ending at `position`, and answers the
  /// laying of it. Nothing is changed.
  pub(crate) fn begin(
    &self,
    len: usize,
    position: GranulePosition,
    placement: Placement,
  ) -> Result<Laying, PageRefusal> {
    self.live()?;
    if len > PACKET_BYTES_MAX {
      return Err(PageRefusal::PacketTooLong { bytes: len });
    }
    if position < self.last {
      return Err(PageRefusal::PositionWentBack {
        last: self.last,
        offered: position,
      });
    }
    let first = self.is_untouched();
    if first {
      let most = self.capacity.min(SINGLE_PAGE_PACKET_BYTES_MAX);
      if len > most {
        return Err(PageRefusal::FirstPacketTooLarge { bytes: len, most });
      }
    } else if placement == Placement::WithPrevious {
      // A packet held — on the open page, or left by the page handed out
      // to the next — and not the first page's: that one is alone.
      let open = self.open();
      if open.segments == 0 || self.sequence == 0 {
        return Err(PageRefusal::NoPacketToJoin);
      }
      if self.split_for(len).is_none() {
        // What is carried at the least: the first packet's last lacing
        // value, and the others whole.
        let (segment, byte) = self.chain_tail(&open);
        let free = SEGMENTS_MAX - (open.segments - segment);
        let most = match free {
          0 => 0,
          free => (free - 1) * SEGMENT_BYTES + SEGMENT_BYTES - 1,
        };
        let most = most.min(self.capacity - (open.filled - byte));
        return Err(PageRefusal::JoinTooLarge { bytes: len, most });
      }
    }
    // The pages this packet can hand out, and the last page after it:
    // the one held, the one closed to give it a fresh page, and one for
    // each page's worth of its bytes, counted at the smallest this
    // stream's own pages are.
    let own = (self.capacity / SEGMENT_BYTES * SEGMENT_BYTES) as u64;
    let most = 4 + len as u64 / own;
    if self.sequence + most > u64::from(u32::MAX) + 1 {
      return Err(PageRefusal::SequenceExhausted);
    }
    Ok(Laying {
      laid: 0,
      position,
      placement: if first { Placement::Alone } else { placement },
      joins: !first && placement == Placement::WithPrevious,
      step: Step::Before,
    })
  }

  /// Whether a packet of `len` bytes, placed so, begins a fresh page —
  /// of one placed with the packet before it, whether that one is not
  /// held.
  #[cfg(feature = "alloc")]
  pub(crate) fn begins_page(&self, len: usize, placement: Placement) -> bool {
    self.at_page_start()
      || matches!(placement, Placement::Alone | Placement::Opening)
      || !self.fits(len)
  }

  /// Where the open page is split for a packet of `len` bytes to lie
  /// beside the packets before it that end on one page with the last
  /// (`chain`): the lacing value and the byte the part carried
  /// to the next page begins at — the whole of the first of them on the
  /// page where they fit, or else its last lacing value — or `None` where
  /// neither fits.
  fn split_for(&self, len: usize) -> Option<(usize, usize)> {
    let open = self.open();
    if open.segments == 0 {
      return None;
    }
    let fits = |segment: usize, byte: usize| {
      len / SEGMENT_BYTES < SEGMENTS_MAX - (open.segments - segment)
        && len <= self.capacity - (open.filled - byte)
    };
    if fits(open.chain.segment, open.chain.byte) {
      return Some((open.chain.segment, open.chain.byte));
    }
    let (segment, byte) = self.chain_tail(&open);
    fits(segment, byte).then_some((segment, byte))
  }

  /// The last lacing value of the first packet that ends on one page
  /// with the last, on the open page, and the byte its part there
  /// begins at: each lacing value before it is a whole segment.
  fn chain_tail(&self, open: &Open) -> (usize, usize) {
    let mut segment = open.chain.segment;
    // Every packet on the page is whole by now: one of its lacing values
    // ends it.
    while segment + 1 < open.segments
      && usize::from(self.header[open.base + segment]) == SEGMENT_BYTES
    {
      segment += 1;
    }
    let byte = open.chain.byte + (segment - open.chain.segment) * SEGMENT_BYTES;
    (segment, byte)
  }

  /// Whether nothing was ever laid: the next packet is the stream's first.
  fn is_untouched(&self) -> bool {
    self.sequence == 0 && self.segments == 0 && !self.closed && !self.handed
  }

  /// Whether a packet of `len` bytes fits what is left of the open page.
  fn fits(&self, len: usize) -> bool {
    let open = self.open();
    // Its full segments, and the one below 255 that ends it.
    len / SEGMENT_BYTES < SEGMENTS_MAX - open.segments && len <= self.capacity - open.filled
  }

  /// The open page as the next packet finds it: the page held — or,
  /// where that one was handed out, the page after it, which begins with
  /// what it left to it ([`Self::turn`] makes it so).
  const fn open(&self) -> Open {
    if !self.handed {
      return Open {
        segments: self.segments,
        filled: self.filled,
        chain: self.chain,
        base: HEADER_BYTES,
        closed: self.closed,
      };
    }
    let (segment, byte, segments, filled) = match self.carry {
      Some(carry) => (carry.segment, carry.byte, carry.segments, carry.filled),
      None => (0, 0, 0, 0),
    };
    Open {
      segments: segments - segment,
      filled: filled - byte,
      chain: Part {
        segment: 0,
        byte: 0,
        before: None,
      },
      base: HEADER_BYTES + segment,
      closed: false,
    }
  }

  /// Lays `packet` — the same bytes at every call of one laying — until a
  /// page is finished, which is answered, or the packet is.
  pub(crate) fn lay(&mut self, laying: &mut Laying, packet: &[u8]) -> Option<Handed> {
    loop {
      self.turn();
      let rest = &packet[laying.laid..];
      match laying.step {
        Step::Done => return None,
        Step::Before => {
          if laying.placement == Placement::WithPrevious {
            // From here it lies as any packet that shares its page.
            laying.placement = Placement::Shared;
            // [`Self::begin`] judged that they fit: where the packets
            // before it that it joins begin the page, the page stays
            // open, closed or not, and this one ends on it.
            if let Some((segment, byte)) = self.split_for(rest.len())
              && segment > 0
            {
              self.seal_split(segment, byte);
              return Some(Handed::Held);
            }
          } else {
            let fresh = matches!(laying.placement, Placement::Alone | Placement::Opening)
              || !self.fits(rest.len());
            if self.segments > 0 && (self.closed || fresh) {
              self.seal(0, false);
              return Some(Handed::Held);
            }
          }
          if !laying.joins {
            self.chain = Part {
              segment: self.segments,
              byte: self.filled,
              before: self.position,
            };
          }
          laying.step = Step::Lay;
        }
        Step::Lay => {
          if self.segments == 0 && rest.len() >= BODY_BYTES_MAX {
            // A whole page of the packet, and more of it to come: the
            // body is the packet's own bytes.
            let at = laying.laid;
            self.seal_direct(&rest[..BODY_BYTES_MAX]);
            laying.laid += BODY_BYTES_MAX;
            return Some(Handed::Direct { at });
          }
          let free_segments = SEGMENTS_MAX - self.segments;
          let free_bytes = self.capacity - self.filled;
          if rest.len() >= SEGMENT_BYTES {
            let whole = (rest.len() / SEGMENT_BYTES)
              .min(free_segments)
              .min(free_bytes / SEGMENT_BYTES);
            if whole == 0 {
              // The page is full, and the packet goes on.
              self.seal(0, true);
              return Some(Handed::Held);
            }
            let bytes = whole * SEGMENT_BYTES;
            let (at, filled) = (self.segments, self.filled);
            self.buffer.bytes()[filled..filled + bytes].copy_from_slice(&rest[..bytes]);
            self.header[HEADER_BYTES + at..HEADER_BYTES + at + whole].fill(SEGMENT_BYTES as u8);
            self.segments += whole;
            self.filled += bytes;
            laying.laid += bytes;
            continue;
          }
          // The packet's last segment: the lacing value below 255 that
          // ends it, of no bytes where its length is a multiple of 255.
          if free_segments == 0 || free_bytes < rest.len() {
            self.seal(0, true);
            return Some(Handed::Held);
          }
          let (at, filled) = (self.segments, self.filled);
          self.buffer.bytes()[filled..filled + rest.len()].copy_from_slice(rest);
          self.header[HEADER_BYTES + at] = rest.len() as u8;
          self.segments += 1;
          self.filled += rest.len();
          laying.laid += rest.len();
          self.position = Some(laying.position);
          self.last = laying.position;
          self.counts.packets += 1;
          self.closed = matches!(laying.placement, Placement::Closing | Placement::Alone)
            || self.segments == SEGMENTS_MAX
            || self.filled >= self.target;
          laying.step = Step::Done;
          return None;
        }
      }
    }
  }

  /// The page [`Self::lay`] finished, over the packet it was laying.
  pub(crate) fn view<'a>(&'a self, handed: Handed, packet: &'a [u8]) -> Page<'a> {
    match handed {
      Handed::Held => self.held(),
      Handed::Direct { at } => Page {
        header: &self.header,
        body: &packet[at..at + BODY_BYTES_MAX],
      },
    }
  }

  /// Makes the page held now ready to hand out, unmarked, and answers
  /// whether one was held ([`Self::held`] is it).
  pub(crate) fn seal_held(&mut self) -> Result<bool, PageRefusal> {
    self.live()?;
    self.turn();
    if self.segments == 0 {
      return Ok(false);
    }
    self.seal(0, false);
    Ok(true)
  }

  /// The position the page handed out last states, or `None` where it
  /// states none.
  #[cfg(feature = "alloc")]
  pub(crate) fn handed_position(&self) -> Option<GranulePosition> {
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&self.header[6..14]);
    GranulePosition::new(u64::from_le_bytes(bytes))
  }

  /// Whether a page is held: packets laid on a page not yet handed out —
  /// on the open page, or left to it by the page handed out.
  #[cfg(feature = "alloc")]
  pub(crate) const fn holds(&self) -> bool {
    self.open().segments > 0
  }

  /// Judges an end of the stream that hands out `pages` pages, the last
  /// marked so: each needs a sequence number.
  #[cfg(feature = "alloc")]
  pub(crate) fn judge_end(&self, pages: u64) -> Result<(), PageRefusal> {
    self.live()?;
    if self.sequence + pages > u64::from(u32::MAX) + 1 {
      return Err(PageRefusal::SequenceExhausted);
    }
    Ok(())
  }

  /// Makes ready to hand out what the open page holds before the last
  /// packet's part on it — and before the packets that end on one page
  /// with it ([`Placement::WithPrevious`]) — which are carried to the next
  /// page, and answers whether anything was ([`Self::held`] is it): a page
  /// the packet after may still be laid beside leaves all but those.
  /// Where they begin the page, nothing is handed out.
  #[cfg(feature = "alloc")]
  pub(crate) fn seal_before_last(&mut self) -> Result<bool, PageRefusal> {
    self.live()?;
    self.turn();
    if self.segments == 0 || self.chain.segment == 0 {
      return Ok(false);
    }
    self.seal_split(self.chain.segment, self.chain.byte);
    Ok(true)
  }

  /// Whether [`Self::seal_before_last`] hands out a page: the open page
  /// holds something before the packets that end on one page with the
  /// last.
  #[cfg(feature = "alloc")]
  pub(crate) const fn leaves_before_last(&self) -> bool {
    let open = self.open();
    open.segments > 0 && open.chain.segment > 0
  }

  /// Ends the stream, and makes its last page ready to hand out
  /// ([`Self::held`] is it).
  pub(crate) fn seal_last(&mut self) -> Result<(), PageRefusal> {
    self.live()?;
    self.turn();
    if self.sequence > u64::from(u32::MAX) {
      return Err(PageRefusal::SequenceExhausted);
    }
    if self.segments == 0 {
      // A page of no segments states the stream's last position.
      self.position = Some(self.last);
    }
    self.seal(LAST, false);
    self.life = Life::Ended;
    Ok(())
  }

  fn live(&self) -> Result<(), PageRefusal> {
    match self.life {
      Life::Live => Ok(()),
      Life::Ended => Err(PageRefusal::Ended),
      Life::Failed => Err(PageRefusal::Failed),
    }
  }

  /// Clears the page handed out, so that the next begins — with the part
  /// of a packet it left to it, where it did.
  fn turn(&mut self) {
    if self.handed {
      self.handed = false;
      self.closed = false;
      self.segments = 0;
      self.filled = 0;
      self.position = None;
      self.chain = Part {
        segment: 0,
        byte: 0,
        before: None,
      };
      if let Some(carry) = self.carry.take() {
        self.header.copy_within(
          HEADER_BYTES + carry.segment..HEADER_BYTES + carry.segments,
          HEADER_BYTES,
        );
        self.buffer.bytes().copy_within(carry.byte..carry.filled, 0);
        self.segments = carry.segments - carry.segment;
        self.filled = carry.filled - carry.byte;
        // The packets carried are the last laid, and they end on this
        // page.
        self.position = Some(self.last);
      }
    }
  }

  /// Makes what the open page holds before lacing value `segment` and
  /// byte `byte` ready to hand out, and leaves the rest — the packets
  /// that end on one page with the last (`chain`), or the end of
  /// the first of them and the others — to the next page.
  fn seal_split(&mut self, segment: usize, byte: usize) {
    // Where the split falls inside the first packet, the next page begins
    // inside it.
    let inside = segment > self.chain.segment;
    self.carry = Some(Carry {
      segment,
      byte,
      segments: self.segments,
      filled: self.filled,
    });
    self.segments = segment;
    self.filled = byte;
    // The last packet the page ends is the one before the packets
    // carried.
    self.position = self.chain.before;
    self.seal(0, inside);
  }

  /// Makes the page held in the buffer ready to hand out, marked with
  /// `flags`, and says whether the page after it begins inside a packet.
  fn seal(&mut self, flags: u8, next_continued: bool) {
    let mark = self.mark(flags);
    let body = &self.buffer.bytes_ref()[..self.filled];
    let bytes = stamp(&mut self.header, self.segments, mark, body);
    self.turned(bytes, next_continued);
  }

  /// Makes a page of the packet's own bytes ready to hand out: 255
  /// segments of 255 bytes, which no packet ends in.
  fn seal_direct(&mut self, body: &[u8]) {
    self.header[HEADER_BYTES..].fill(SEGMENT_BYTES as u8);
    self.position = None;
    let mark = self.mark(0);
    let bytes = stamp(&mut self.header, SEGMENTS_MAX, mark, body);
    self.turned(bytes, true);
  }

  /// What the header of the page being handed out states beside its
  /// segments.
  fn mark(&self, flags: u8) -> Mark {
    let mut flags = flags;
    if self.continued {
      flags |= CONTINUED;
    }
    if self.sequence == 0 {
      flags |= FIRST;
    }
    Mark {
      flags,
      position: self.position.map_or(self.unended, GranulePosition::get),
      serial: self.serial.0,
      // `push` and `finish` keep the number within 32 bits.
      sequence: self.sequence as u32,
    }
  }

  /// Counts the page handed out, of `bytes`.
  fn turned(&mut self, bytes: usize, next_continued: bool) {
    self.sequence += 1;
    self.counts.pages += 1;
    self.counts.bytes += bytes as u64;
    self.continued = next_continued;
    self.handed = true;
  }

  /// The page held in the buffer, sealed.
  pub(crate) fn held(&self) -> Page<'_> {
    Page {
      header: &self.header[..HEADER_BYTES + self.segments],
      body: &self.buffer.bytes_ref()[..self.filled],
    }
  }
}

impl<B> fmt::Debug for LogicalStream<B> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("LogicalStream")
      .field("serial", &self.serial)
      .field("sequence", &self.sequence)
      .field("segments", &self.segments)
      .field("filled", &self.filled)
      .field("life", &self.life)
      .finish_non_exhaustive()
  }
}

/// Where a packet's part on the open page begins: its first lacing value
/// and byte, and the position of the packet the page ends before it,
/// `None` where none.
#[derive(Debug, Clone, Copy)]
struct Part {
  segment: usize,
  byte: usize,
  before: Option<GranulePosition>,
}

/// The open page as the next packet finds it ([`LogicalStream::open`]).
#[derive(Debug, Clone, Copy)]
struct Open {
  /// Its lacing values.
  segments: usize,
  /// Its body bytes.
  filled: usize,
  /// Where the packets on it that end on one page with the last begin.
  chain: Part,
  /// Where in the header its lacing values begin.
  base: usize,
  /// Whether it is closed: the next packet begins a fresh page.
  closed: bool,
}

/// What a page split before its last packets leaves to the next: the
/// lacing values and the bytes from where it was split to where the page
/// held ended.
#[derive(Debug, Clone, Copy)]
struct Carry {
  segment: usize,
  byte: usize,
  segments: usize,
  filled: usize,
}

/// What is left of a packet's laying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
  /// The pages that leave before the packet's first byte.
  Before,
  /// The packet's bytes, and the lacing value that ends it.
  Lay,
  /// Nothing.
  Done,
}

/// How far a packet's laying has come: a cursor that borrows nothing, so
/// that what drives several streams can keep it between pages.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Laying {
  /// The packet's bytes laid so far.
  laid: usize,
  position: GranulePosition,
  placement: Placement,
  /// Whether it was placed with the packet before it.
  joins: bool,
  step: Step,
}

/// The page a step of a laying finished.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Handed {
  /// The page in the buffer.
  Held,
  /// A page whose body is the packet's own bytes, from `at`.
  Direct {
    /// Where in the packet the page's body begins.
    at: usize,
  },
}

/// The pages a packet finishes, handed out one at a time
/// ([`LogicalStream::push`]).
///
/// Not an [`Iterator`]: each page borrows the stream's storage, and is
/// given up before the next is asked for. A `Pages` let go before
/// [`Self::next`] answered `None` — dropped, or forgotten with
/// `mem::forget` — leaves the stream failed: the stream is marked failed
/// while a packet's pages are out, and mended by the read of the last.
#[must_use = "a packet's pages are made as they are read: read each, until `None`"]
pub struct Pages<'s, 'p, B> {
  stream: &'s mut LogicalStream<B>,
  packet: &'p [u8],
  laying: Laying,
}

impl<B: PageBuffer> Pages<'_, '_, B> {
  /// The next finished page, or `None` once the packet is laid: write its
  /// header, then its body.
  // The pages borrow the stream, which `Iterator` cannot say.
  #[allow(clippy::should_implement_trait)]
  pub fn next(&mut self) -> Option<Page<'_>> {
    let Some(handed) = self.stream.lay(&mut self.laying, self.packet) else {
      // The packet is laid whole: the stream is live again.
      self.stream.life = Life::Live;
      return None;
    };
    Some(self.stream.view(handed, self.packet))
  }
}

impl<B> fmt::Debug for Pages<'_, '_, B> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Pages")
      .field("packet", &self.packet.len())
      .field("laying", &self.laying)
      .finish_non_exhaustive()
  }
}

#[cfg(test)]
mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  fn position(value: u64) -> GranulePosition {
    GranulePosition::new(value).expect("a position")
  }

  /// A stream whose first page has left, numbered zero.
  fn opened() -> LogicalStream<Vec<u8>> {
    let mut stream = LogicalStream::new(Serial::new(1), vec![0; BODY_BYTES_MAX]).expect("a buffer");
    let mut pages = stream
      .push(b"first", GranulePosition::ZERO, Placement::Shared)
      .expect("a first packet");
    assert!(pages.next().is_none());
    drop(pages);
    assert_eq!(
      stream.flush().expect("a page").map(|page| page.sequence()),
      Some(0)
    );
    stream
  }

  /// **A packet past 2³⁰ bytes is refused by name**, and one of them is
  /// taken.
  #[test]
  fn a_packet_past_the_most_bytes_is_refused() {
    let stream = opened();
    let begin = |len| {
      stream
        .begin(len, position(1), Placement::Shared)
        .map(|_| ())
    };
    assert_eq!(begin(PACKET_BYTES_MAX), Ok(()));
    assert_eq!(
      begin(PACKET_BYTES_MAX + 1),
      Err(PageRefusal::PacketTooLong {
        bytes: PACKET_BYTES_MAX + 1
      })
    );
  }

  /// **A page's number does not wrap**: a stream that could not number a
  /// packet's pages, and the last page after them, in 32 bits refuses
  /// the packet by name, before a byte of it is laid — and still ends,
  /// its last page numbered within them. The rest of the framing's laws
  /// read whole streams back, in `tests/framing.rs`; this one needs a
  /// stream four thousand million pages long, and sets the number.
  #[test]
  fn a_pages_number_does_not_wrap() {
    let mut stream = opened();
    stream.sequence = u64::from(u32::MAX) - 3;
    let mut pages = stream
      .push(b"a", position(1), Placement::Closing)
      .expect("a packet with numbers left");
    assert!(pages.next().is_none());
    drop(pages);
    // The packet after it hands the page out, numbered.
    let mut pages = stream
      .push(b"b", position(2), Placement::Closing)
      .expect("a packet with numbers left");
    assert_eq!(pages.next().map(|page| page.sequence()), Some(u32::MAX - 3));
    assert!(pages.next().is_none());
    drop(pages);
    let before = stream.counts();
    assert_eq!(
      stream
        .push(b"c", position(3), Placement::Shared)
        .map(|_| ()),
      Err(PageRefusal::SequenceExhausted)
    );
    assert_eq!(stream.counts(), before);
    let last = stream.finish().expect("the last page");
    assert_eq!((last.sequence(), last.is_last()), (u32::MAX - 2, true));
    assert_eq!(last.body(), b"b");

    // A packet is judged by the pages it fills: twenty of them do not
    // fit ten numbers, and one does.
    let mut stream = opened();
    stream.sequence = u64::from(u32::MAX) - 10;
    let large = vec![0u8; 20 * BODY_BYTES_MAX];
    assert_eq!(
      stream
        .push(&large, position(1), Placement::Shared)
        .map(|_| ()),
      Err(PageRefusal::SequenceExhausted)
    );
    assert!(
      stream
        .push(&large[..BODY_BYTES_MAX], position(1), Placement::Shared)
        .is_ok()
    );
  }

  /// **A header's fields lie where RFC 3533 puts them** (section 6): the
  /// capture pattern, the version, the flags, the position, the serial
  /// number, the page's number, the checksum and the segment table, each
  /// least significant byte first.
  #[test]
  fn a_headers_fields_lie_where_the_rfc_puts_them() {
    let mut stream =
      LogicalStream::new(Serial::new(0x0403_0201), vec![0; BODY_BYTES_MAX]).expect("a buffer");
    let mut pages = stream
      .push(b"abc", position(0x0807_0605_0403_0201), Placement::Shared)
      .expect("a packet");
    assert!(pages.next().is_none());
    drop(pages);
    let page = stream.finish().expect("a page");
    let header = page.header();
    assert_eq!(&header[..4], b"OggS");
    assert_eq!(header[4], 0);
    assert_eq!(header[5], FIRST | LAST);
    assert_eq!(header[6..14], [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(header[14..18], [1, 2, 3, 4]);
    assert_eq!(header[18..22], [0; 4]);
    assert_eq!(header[26..], [1, 3]);
    assert_eq!(page.body(), b"abc");
    // The checksum is of the whole page, its own field zero.
    let mut whole = header.to_vec();
    whole[22..26].fill(0);
    whole.extend_from_slice(page.body());
    assert_eq!(page.checksum(), crc::scalar(0, &whole));
    assert_eq!(header[22..26], page.checksum().to_le_bytes());
    assert_eq!(page.serial(), Serial::new(0x0403_0201));
    assert_eq!(
      page.granule_position(),
      Some(position(0x0807_0605_0403_0201))
    );
    assert_eq!(page.segments(), [3]);
    assert!(page.is_first() && page.is_last() && !page.is_continued());
    assert_eq!(std::format!("{}", page.serial()), "0x04030201");
  }

  /// Lays `packet` at `at`, placed so, reading every page it finishes.
  #[cfg(feature = "alloc")]
  fn lay_all(stream: &mut LogicalStream<Vec<u8>>, packet: &[u8], at: u64, placement: Placement) {
    let mut pages = stream
      .push(packet, position(at), placement)
      .expect("a packet");
    while pages.next().is_some() {}
  }

  /// What the stream answers of the open page — for a packet of each of
  /// `lens` bytes placed each way: whether it begins a page, how it would
  /// be laid or why not, where the page is split for it and whether it
  /// fits — and whether the page is fresh and whether one is held.
  #[cfg(feature = "alloc")]
  fn judged(stream: &LogicalStream<Vec<u8>>, lens: &[usize]) -> Vec<std::string::String> {
    let mut answers = vec![std::format!(
      "fresh {}, held {}",
      stream.at_page_start(),
      stream.holds()
    )];
    for &len in lens {
      for placement in [
        Placement::Shared,
        Placement::Closing,
        Placement::Alone,
        Placement::Opening,
        Placement::WithPrevious,
      ] {
        answers.push(std::format!(
          "{len} {placement:?}: begins {}, {:?}, split {:?}, fits {}",
          stream.begins_page(len, placement),
          stream.begin(len, position(1000), placement),
          stream.split_for(len),
          stream.fits(len),
        ));
      }
    }
    answers
  }

  /// **A page handed out is judged by the page it leaves**: once a page
  /// is handed out — whole, or all but its last packet, which is carried
  /// to the next page — the next packet is judged, and the page held
  /// answered of, as they are once the page is cleared and what it
  /// carried laid at the next page's head ([`LogicalStream::turn`]): a
  /// packet placed with the one before it joins the packet carried.
  /// Among the pages, one of 254 lacing values that leaves one, which a
  /// packet of 300 bytes fits beside the packet carried but not beside
  /// the page that left.
  #[cfg(feature = "alloc")]
  #[test]
  fn a_page_handed_out_is_judged_by_the_page_it_leaves() {
    let lens = [1, 254, 255, 300, 64_769, 64_770, 65_025];
    let ones: Vec<Vec<u8>> = vec![vec![7u8; 1]; 254];
    let layouts: [(&str, Vec<&[u8]>); 3] = [
      ("three packets", vec![&[1; 100], &[2; 100], &[3; 300]]),
      (
        "a packet of two pages and one",
        vec![&[1; 100], &[2; 70_000], &[3; 300]],
      ),
      (
        "254 lacing values and one",
        ones
          .iter()
          .map(Vec::as_slice)
          .chain([&[3u8; 1][..]])
          .collect(),
      ),
    ];
    for (layout, packets) in &layouts {
      for whole in [false, true] {
        let mut stream = opened();
        for (index, packet) in packets.iter().enumerate() {
          lay_all(&mut stream, packet, index as u64 + 1, Placement::Shared);
        }
        let handed = if whole {
          stream.seal_held().expect("a live stream")
        } else {
          stream.seal_before_last().expect("a live stream")
        };
        assert!(handed, "{layout}, whole {whole}: a page left");
        assert_eq!(stream.carry.is_some(), !whole, "{layout}");
        let before = judged(&stream, &lens);
        stream.turn();
        assert_eq!(before, judged(&stream, &lens), "{layout}, whole {whole}");
        // What is carried is held, and the packet after it may join it.
        assert_eq!(stream.holds(), !whole, "{layout}");
        assert_eq!(
          stream
            .begin(1, position(1000), Placement::WithPrevious)
            .map(|_| ()),
          if whole {
            Err(PageRefusal::NoPacketToJoin)
          } else {
            Ok(())
          },
          "{layout}"
        );
      }
    }
  }
}
