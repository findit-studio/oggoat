//! The multiplexer: several logical streams in one physical stream, each
//! packet placed by its mapping.
//!
//! [`Muxer`] is the framing ([`crate::page`]) and the mappings
//! ([`crate::mapping`]) joined: a table of tracks in, each a codec's
//! headers and a comment; then packets, track by track, as an encoder
//! hands them over; and out of each call the pages it finished, as bytes
//! to write. It performs no I/O ([`crate::io`] is the adapter that does),
//! and it is the one place in the crate that allocates.
//!
//! # What it allocates, and when
//!
//! Everything at [`Muxer::open`], sized once, and nothing after:
//!
//! - one page buffer a track, of [`BODY_BYTES_MAX`] bytes;
//! - one buffer for every track's header packets, the comments encoded
//!   into it — given back once the header pages are read;
//! - the table of the tracks' states;
//! - the report's entries ([`MuxReport`]), as many as the table could
//!   ever give rise to.
//!
//! Each is asked for with `try_reserve_exact`, and a failure is an error
//! the caller sees ([`MuxOpenError::OutOfMemory`]), with nothing written.
//! Writing a packet allocates nothing, whatever its size: the memory a
//! muxer holds does not grow with the stream. This is the row of the
//! census this crate was written for (findit-studio/mediaio#97): FFmpeg's
//! Ogg writer allocates a list node for every page, and where that fails
//! hands `memset` a length of `SIZE_MAX` (`ogg_buffer_page`, `oggenc.c`
//! 189–212 and 247–253 in FFmpeg 9.0.1). Here a page has no node.
//!
//! # The order of the pages
//!
//! [`Muxer::headers`] hands out every track's header pages, as RFC 3533
//! rules a stream of several (section 4): each track's first page, which
//! holds its first header packet alone, before any other page, in the
//! table's order; then the pages of each track's other headers, track by
//! track, the last of them ended there, so that a track's first packet of
//! data begins a page.
//!
//! **The order of the first pages is the order of the table, and the
//! order of the table is the caller's to get right.** A reader numbers
//! the streams by their first pages, so that track `n` of the table reads
//! back as stream `n`, as from FFmpeg's writer (`ogg_write_header`,
//! `oggenc.c`), and the muxer does not reorder what it was given. RFC
//! 3533 leaves the order of the first pages to the mappings, and gives a
//! video stream's before an audio stream's as what one may rule (section
//! 4); Xiph's own tools put it so, for what names a file by its first
//! page. So a caller that muxes video with audio **puts the video track
//! first in the table**. A table in another order is written as it
//! stands, and nothing says so.
//!
//! After them, a page leaves when its stream finishes it, in the call
//! that finished it. The muxer holds no page back to sort it among the
//! other streams' — that queue is what grows with the stream in FFmpeg's
//! writer — so the order of the streams' pages is the order of the
//! caller's packets: packets written in the order of their times give
//! pages in that order, as far as one page's span. A page spans the
//! duration [`Options::with_page_duration`] sets, a second by default as
//! in FFmpeg's writer (`oggenc.c` 93–94), and holds
//! [`Options::with_page_bytes`] at most where that is set.
//!
//! Each stream's last closed page is held until the stream has something
//! after it ([`crate::page`]), so that the page which ends a stream is
//! the page of its last packet. [`Muxer::finish`] ends every track that
//! [`Muxer::end_track`] has not, in the order of their last packets'
//! times. An end its mapping rules out — an Opus stream shorter than its
//! pre-skip, which a reader must not take — is refused by name like a
//! packet ([`MuxRefusal::TrackEnd`]), and the track stays open.
//!
//! # Refusals
//!
//! Every rule is judged before anything is changed, and a refusal — of
//! the table ([`MuxOpenError`]) or of a call ([`MuxRefusal`]) — names what
//! was refused and leaves the muxer as it was: the same packet, corrected,
//! is taken. The pages of an admitted call are handed out one at a time
//! ([`Pages::next`]), and each must be read: a [`Pages`] let go before
//! its last page — dropped, or forgotten — leaves the stream cut
//! mid-packet, and the muxer failed: every later call is refused by name
//! ([`MuxRefusal::Failed`]). So a write that fails, in whatever takes the
//! pages, ends the output there.
//!
//! # What is not written, and the report of it
//!
//! What the muxer was handed and no page holds is said twice: here, and
//! at run time, in the report a muxer keeps ([`Muxer::report`],
//! [`MuxReport`]) — an entry for each, by track, so that a caller need
//! not have read this to know what its output lacks. A refusal names
//! what was not taken; the report names what was taken and not kept.
//!
//! - **An encoder's own comment header** ([`Uncarried::EncoderComment`]).
//!   Vorbis's and Theora's extradata hold one; the comment written is the
//!   track's [`Comment`], behind the mapping's prefix, as in FFmpeg's
//!   writer (`ogg_init`, `oggenc.c` 582–604). The encoder's is kept where
//!   a caller can read it, to carry over what it wants of it
//!   ([`vorbis::Headers::encoder_comment`],
//!   [`theora::Headers::encoder_comment`]).
//! - **FLAC metadata blocks past STREAMINFO**
//!   ([`Uncarried::FlacBlocks`]). A seek table, a picture or an
//!   application block in the extradata is not written: the stream's
//!   headers are the STREAMINFO block and the comment.
//! - **The times an invisible VP8 frame states**
//!   ([`Uncarried::InvisibleFrameTimes`]). Such a frame is counted with
//!   the frame shown after it, whatever it states ([`vp8`]).
//! - **A track that ends with no packet** ([`Uncarried::NoPackets`]): its
//!   header pages and its last page are written, and they are a stream no
//!   reader plays.
//!
//! Two things are the format's own, of every packet of every stream, and
//! are not reported track by track. **A packet's presentation time,
//! beside where it ends:** a page states the position of the last packet
//! it completes, and nothing of the others — a reader counts back from
//! it, as each mapping rules. **A duration the caller did not state:**
//! the position is made of what the packet's own bytes state
//! ([`Packet::without_duration`]).
//!
//! A chapter is its number, its start and its title, and each is written
//! ([`crate::comment`]): there is no fourth thing to drop.

use core::{fmt, time::Duration};
use std::{collections::TryReserveError, vec::Vec};

use crate::{
  comment::{Comment, CommentRefusal},
  mapping::{
    EndRefusal, HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, flac, opus, theora, vorbis,
    vp8,
  },
  page::{
    BODY_BYTES_MAX, Counts, GranulePosition, Handed, Laying, LogicalStream, Page, PageRefusal,
    Placement, Serial,
  },
};

/// The most header packets a mapping opens a stream with.
const HEADERS_MAX: usize = 3;

/// A track's codec: its headers, judged by its mapping
/// ([`crate::mapping`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Codec<'a> {
  /// Opus (RFC 7845).
  Opus(opus::Head<'a>),
  /// Vorbis.
  Vorbis(vorbis::Headers<'a>),
  /// FLAC (RFC 9639, section 10.1).
  Flac(flac::StreamInfo),
  /// Theora.
  Theora(theora::Headers<'a>),
  /// VP8.
  Vp8(vp8::Header),
}

impl Codec<'_> {
  /// The clock the track's packets state their times in: 48 kHz for
  /// Opus, whatever rate its encoder was fed; the sample rate for Vorbis
  /// and FLAC; the frame rate for Theora and VP8. A caller whose packets
  /// count another clock — an encoder's time base, a container's —
  /// converts to this one before it writes ([`Packet`]).
  pub const fn tick_rate(&self) -> TickRate {
    match self {
      Self::Opus(_) => opus::TICK_RATE,
      Self::Vorbis(headers) => headers.tick_rate(),
      Self::Flac(info) => info.tick_rate(),
      Self::Theora(headers) => headers.tick_rate(),
      Self::Vp8(header) => header.tick_rate(),
    }
  }

  /// The bytes before and after the comment in its header packet, a
  /// comment of `comment` bytes.
  fn comment_frame(&self, comment: usize) -> Result<(Frame, usize), HeaderRefusal> {
    Ok(match self {
      Self::Opus(_) => (Frame::Bytes(opus::TAGS_PREFIX), 0),
      // The framing bit, which a Vorbis comment header ends with.
      Self::Vorbis(_) => (Frame::Bytes(vorbis::COMMENT_PREFIX), 1),
      Self::Flac(_) => (Frame::Block(flac::comment_prefix(comment)?), 0),
      Self::Theora(_) => (Frame::Bytes(theora::COMMENT_PREFIX), 0),
      Self::Vp8(_) => (Frame::Bytes(vp8::COMMENT_PREFIX), 0),
    })
  }

  /// The bytes of the track's header packets together, its comment of
  /// `comment` bytes, or `None` past what a `usize` counts.
  fn header_bytes(&self, comment: usize) -> Result<Option<usize>, HeaderRefusal> {
    let (prefix, suffix) = self.comment_frame(comment)?;
    if let Self::Theora(_) = self {
      let bytes = comment.saturating_add(prefix.bytes().len() + suffix);
      if bytes > theora::HEADER_PACKET_BYTES_MAX {
        return Err(HeaderRefusal::TheoraHeaderTooLong { bytes });
      }
    }
    let others = match self {
      Self::Opus(head) => head.packet().len(),
      Self::Vorbis(headers) => headers.identification().len() + headers.setup().len(),
      Self::Flac(_) => flac::FIRST_PACKET_BYTES,
      Self::Theora(headers) => headers.identification().len() + headers.setup().len(),
      Self::Vp8(_) => vp8::FIRST_PACKET_BYTES,
    };
    Ok(
      comment
        .checked_add(prefix.bytes().len() + suffix)
        .and_then(|bytes| bytes.checked_add(others)),
    )
  }

  /// What of the track's headers no page will hold, and how many
  /// entries of the report its packets and its end may add.
  fn uncarried(&self, track: usize) -> (Option<Uncarried>, usize) {
    let comment = |comment: Option<&[u8]>| {
      comment.map(|comment| Uncarried::EncoderComment {
        track,
        bytes: comment.len(),
      })
    };
    match self {
      // A track that ends with no packet.
      Self::Opus(_) => (None, 1),
      Self::Vorbis(headers) => (comment(headers.encoder_comment()), 1),
      Self::Theora(headers) => (comment(headers.encoder_comment()), 1),
      Self::Flac(info) => (
        (info.unwritten_bytes() > 0).then_some(Uncarried::FlacBlocks {
          track,
          bytes: info.unwritten_bytes(),
        }),
        1,
      ),
      // And an invisible frame's times.
      Self::Vp8(_) => (None, 2),
    }
  }

  /// Whether the mapping has every header page state zero, a page a
  /// long comment is continued across among them: Theora's (Appendix
  /// A.2.1), Vorbis's (Appendix A.2) and FLAC's (RFC 9639, section 10.1).
  /// Opus has only the pages a header packet ends on state zero (RFC
  /// 7845, section 4), and the VP8 mapping says nothing of it, which
  /// leaves RFC 3533's rule.
  const fn header_pages_state_zero(&self) -> bool {
    matches!(self, Self::Vorbis(_) | Self::Flac(_) | Self::Theora(_))
  }

  fn timeline(&self) -> Timeline {
    match self {
      Self::Opus(head) => Timeline::Opus(head.timeline()),
      Self::Vorbis(headers) => Timeline::Vorbis(headers.timeline()),
      Self::Flac(info) => Timeline::Flac(info.timeline()),
      Self::Theora(headers) => Timeline::Theora(headers.timeline()),
      Self::Vp8(header) => Timeline::Vp8(header.timeline()),
    }
  }
}

/// What a mapping puts before the comment in its header packet.
enum Frame {
  /// The mapping's own prefix.
  Bytes(&'static [u8]),
  /// FLAC's metadata block header, which states the comment's length.
  Block([u8; flac::COMMENT_PREFIX_BYTES]),
}

impl Frame {
  fn bytes(&self) -> &[u8] {
    match self {
      Self::Bytes(bytes) => bytes,
      Self::Block(bytes) => bytes,
    }
  }
}

/// A track of the table a muxer is opened with: one logical stream.
///
/// A track's place in the table is its place in the output: the streams'
/// first pages are written in the table's order, and a reader numbers the
/// streams by them. Where video is muxed with audio, the video track goes
/// first ([the module](self), on the order of the pages).
///
/// The track's packets state their times in the clock of its codec
/// ([`Codec::tick_rate`]), which is the stream's and not the encoder's:
/// **an Opus track's ticks are 1/48000 of a second, whatever rate was
/// encoded**, and the caller converts ([`Packet`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Track<'a> {
  serial: Serial,
  codec: Codec<'a>,
  comment: Comment<'a>,
}

impl<'a> Track<'a> {
  /// A track of `codec`, its pages numbered `serial`, its comment header
  /// the vendor string alone.
  pub const fn new(serial: Serial, codec: Codec<'a>) -> Self {
    Self {
      serial,
      codec,
      comment: Comment::new(),
    }
  }

  /// The track with `comment` for its comment header: the metadata, and
  /// the chapters.
  #[must_use]
  pub const fn with_comment(mut self, comment: Comment<'a>) -> Self {
    self.comment = comment;
    self
  }

  /// The serial number.
  pub const fn serial(&self) -> Serial {
    self.serial
  }

  /// The codec.
  pub const fn codec(&self) -> &Codec<'a> {
    &self.codec
  }

  /// The comment.
  pub const fn comment(&self) -> &Comment<'a> {
    &self.comment
  }
}

/// Where a muxer's own rules close a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
  page_duration: Duration,
  page_bytes: usize,
}

impl Options {
  /// The defaults: a page spans a second, and holds what its segment
  /// table and its 65 025 bytes let it.
  pub const fn new() -> Self {
    Self {
      page_duration: Duration::from_secs(1),
      page_bytes: usize::MAX,
    }
  }

  /// A page is closed after the packet that ends `duration` or more past
  /// the time the page's first packet is presented at. Zero is no rule: a
  /// page is filled.
  #[must_use]
  pub const fn with_page_duration(mut self, duration: Duration) -> Self {
    self.page_duration = duration;
    self
  }

  /// A page is closed after the packet that brings its body to `bytes` or
  /// past them.
  #[must_use]
  pub const fn with_page_bytes(mut self, bytes: usize) -> Self {
    self.page_bytes = bytes;
    self
  }

  /// The duration a page spans, zero where there is no rule.
  pub const fn page_duration(&self) -> Duration {
    self.page_duration
  }

  /// The bytes that close a page, `usize::MAX` where there is no rule.
  pub const fn page_bytes(&self) -> usize {
    self.page_bytes
  }
}

impl Default for Options {
  fn default() -> Self {
    Self::new()
  }
}

/// A refusal of the table a muxer was to be opened with. Nothing was
/// written, and nothing is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MuxOpenError {
  /// The table is empty: a physical stream holds one logical stream at
  /// least.
  #[error("the table holds no track")]
  NoTracks,
  /// Two tracks state one serial number, which is all that tells their
  /// pages apart (RFC 3533, section 4).
  #[error("tracks {first} and {track} both state the serial number {serial}")]
  SerialRepeated {
    /// The first track of that number.
    first: usize,
    /// The later one.
    track: usize,
    /// The number.
    serial: Serial,
  },
  /// A track's comment is not one its header can state.
  #[error("track {track}'s comment: {refusal}")]
  Comment {
    /// The track.
    track: usize,
    /// What the comment was refused for.
    refusal: CommentRefusal,
  },
  /// A track's headers are not ones its mapping can write.
  #[error("track {track}'s headers: {refusal}")]
  Header {
    /// The track.
    track: usize,
    /// What the headers were refused for.
    refusal: HeaderRefusal,
  },
  /// The memory the muxer holds — a page buffer a track, the header
  /// packets, the table — could not be had.
  #[error("the muxer's buffers could not be given {bytes} bytes of memory")]
  OutOfMemory {
    /// The bytes of the allocation that failed.
    bytes: usize,
  },
}

/// A refusal of a call. The muxer is as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MuxRefusal {
  /// A packet, or the end, before the header pages were read
  /// ([`Muxer::headers`]).
  #[error("the header pages have not been read")]
  HeadersPending,
  /// The header pages asked for again.
  #[error("the header pages have been read")]
  HeadersWritten,
  /// A track the table does not have.
  #[error("track {track} of a table of {tracks}")]
  UnknownTrack {
    /// The track asked for.
    track: usize,
    /// The table's tracks.
    tracks: usize,
  },
  /// A call on a track that has ended ([`Muxer::end_track`]).
  #[error("track {track} has ended")]
  TrackEnded {
    /// The track.
    track: usize,
  },
  /// A call after the end ([`Muxer::finish`]).
  #[error("the stream has ended")]
  Finished,
  /// A call after a [`Pages`] was dropped with pages unread: the stream
  /// is cut where they would have been.
  #[error("the muxer failed: pages were left unread")]
  Failed,
  /// The packet is one its mapping's rule cannot place.
  #[error("track {track}'s packet: {refusal}")]
  Packet {
    /// The track.
    track: usize,
    /// What the packet was refused for.
    refusal: PacketRefusal,
  },
  /// The track's end is one its mapping rules out: the stream as it
  /// stands is one a reader must not take. The track is open, and packets
  /// that mend it are taken ([`Muxer::end_track`], [`Muxer::finish`]).
  #[error("track {track}'s end: {refusal}")]
  TrackEnd {
    /// The track.
    track: usize,
    /// What its end was refused for.
    refusal: EndRefusal,
  },
  /// The packet is one the framing cannot lay.
  #[error("track {track}'s pages: {refusal}")]
  Page {
    /// The track.
    track: usize,
    /// What it was refused for.
    refusal: PageRefusal,
  },
}

/// One thing a muxer was handed and its output does not hold, or holds
/// where no reader takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Uncarried {
  /// The comment header an encoder left in a Vorbis or a Theora track's
  /// extradata: the track's own [`Comment`] is written in its place
  /// ([`vorbis::Headers::encoder_comment`],
  /// [`theora::Headers::encoder_comment`]). Known at open.
  EncoderComment {
    /// The track, in the table the muxer was opened with.
    track: usize,
    /// The bytes of the header packet not written.
    bytes: usize,
  },
  /// The metadata blocks a FLAC track's extradata held after its
  /// STREAMINFO block — a seek table, a picture, an application's: the
  /// stream's headers are that block and the track's comment
  /// ([`flac::StreamInfo::unwritten_bytes`]). Known at open.
  FlacBlocks {
    /// The track.
    track: usize,
    /// The bytes of the blocks not written, their headers among them.
    bytes: usize,
  },
  /// The times a VP8 track's invisible frames state: such a frame is
  /// counted with the frame shown after it, and its own presentation time
  /// and duration are not read ([`vp8`]). Reported once a track, at the
  /// first such frame written.
  InvisibleFrameTimes {
    /// The track.
    track: usize,
  },
  /// A track that ended with no packet. Its header pages and its last
  /// page are written, and no reader has anything of it to play: opusfile
  /// refuses an Opus stream of a pre-skip and no audio, and FFmpeg's
  /// reader a file of headers alone. Reported when the track ends
  /// ([`Muxer::end_track`], [`Muxer::finish`]).
  NoPackets {
    /// The track.
    track: usize,
  },
}

/// What a muxer's output does not hold of what it was handed: what is
/// known at open, and what is learned while it writes
/// ([`Muxer::report`]).
///
/// Empty where every page holds what the table and the packets stated,
/// as far as [the module](self) lists what an Ogg stream leaves out.
///
/// It is not `Clone`: a copy asks for memory, and `Clone` has no way to
/// say that none was had but to abort the process. [`Self::try_clone`]
/// asks once, and says so.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MuxReport {
  uncarried: Vec<Uncarried>,
}

impl MuxReport {
  /// A copy of the report, its entries in memory asked for once, fallibly:
  /// an allocation that fails is an error the caller sees, as at
  /// [`Muxer::open`], and nothing is held.
  pub fn try_clone(&self) -> Result<Self, TryReserveError> {
    let mut uncarried = Vec::new();
    uncarried.try_reserve_exact(self.uncarried.len())?;
    // Within the capacity just reserved: no allocation.
    uncarried.extend_from_slice(&self.uncarried);
    Ok(Self { uncarried })
  }

  /// Each thing not carried. What is known at open comes first, in the
  /// table's order; what is learned while writing follows, in the order
  /// it was learned.
  pub fn uncarried(&self) -> &[Uncarried] {
    &self.uncarried
  }

  /// Whether everything was carried.
  pub fn is_empty(&self) -> bool {
    self.uncarried.is_empty()
  }
}

/// A mapping's granule position rule, whichever the track's is.
#[derive(Debug, Clone, Copy)]
enum Timeline {
  Opus(opus::Timeline),
  Vorbis(vorbis::Timeline),
  Flac(flac::Timeline),
  Theora(theora::Timeline),
  Vp8(vp8::Timeline),
}

impl Timeline {
  fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    Ok(match self {
      Self::Opus(timeline) => {
        let (next, placed) = timeline.place(packet)?;
        (Self::Opus(next), placed)
      }
      Self::Vorbis(timeline) => {
        let (next, placed) = timeline.place(packet)?;
        (Self::Vorbis(next), placed)
      }
      Self::Flac(timeline) => {
        let (next, placed) = timeline.place(packet)?;
        (Self::Flac(next), placed)
      }
      Self::Theora(timeline) => {
        let (next, placed) = timeline.place(packet)?;
        (Self::Theora(next), placed)
      }
      Self::Vp8(timeline) => {
        let (next, placed) = timeline.place(packet)?;
        (Self::Vp8(next), placed)
      }
    })
  }

  /// Whether the stream may end where it stands.
  fn end(&self) -> Result<(), EndRefusal> {
    match self {
      Self::Opus(timeline) => timeline.end(),
      Self::Vorbis(_) | Self::Flac(_) | Self::Theora(_) | Self::Vp8(_) => Ok(()),
    }
  }

  /// Whether `packet` is a frame the track never shows, whose times its
  /// rule does not read.
  fn passes_over_times(&self, packet: &Packet<'_>) -> bool {
    matches!(self, Self::Vp8(_)) && matches!(packet.data(), [first, ..] if first & 0x10 == 0)
  }
}

/// One track's state.
struct Stream {
  pages: LogicalStream<Vec<u8>>,
  timeline: Timeline,
  rate: TickRate,
  /// Where each header packet lies in the muxer's header buffer.
  headers: [(usize, usize); HEADERS_MAX],
  /// The header packets the mapping has.
  header_count: usize,
  /// The time the open page's first packet is presented at.
  page_start: i64,
  /// Where the last packet ended, or `None` before any.
  end: Option<i64>,
  /// Whether the report says that an invisible frame's times were passed
  /// over.
  times_reported: bool,
}

impl Stream {
  /// Whether this track's last packet ended before `other`'s: a track of
  /// no packet before any of one.
  fn ended_before(&self, other: &Self) -> bool {
    match (self.end, other.end) {
      (None, Some(_)) => true,
      (Some(end), Some(others)) => self.rate.precedes(end, &other.rate, others),
      (_, None) => false,
    }
  }
}

/// Where a muxer is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
  /// The header pages are to be read.
  Headers,
  /// It takes packets.
  Packets,
  /// Every track has ended.
  Finished,
  /// Pages were left unread — or are being read: a call's pages leave the
  /// muxer so until the last of them is read, so that letting go of them
  /// by any road, a drop or a `mem::forget`, leaves it failed.
  Failed,
}

/// An Ogg multiplexer (see [the module](self)).
pub struct Muxer {
  streams: Vec<Stream>,
  /// Every track's header packets, until the header pages are read.
  header_bytes: Vec<u8>,
  report: MuxReport,
  page_nanos: u128,
  phase: Phase,
}

/// A buffer of `bytes` zero bytes, allocated once and fallibly.
fn zeroed(bytes: usize) -> Result<Vec<u8>, MuxOpenError> {
  /// The zeros are copied in a block at a time: `resize` writes them one
  /// by one wherever it is not optimised, and an interpreter takes
  /// seconds over a page of them.
  const ZEROS: [u8; 256] = [0; 256];
  let mut buffer = Vec::new();
  buffer
    .try_reserve_exact(bytes)
    .map_err(|_| MuxOpenError::OutOfMemory { bytes })?;
  // Within the capacity just reserved: no allocation.
  while buffer.len() < bytes {
    let block = (bytes - buffer.len()).min(ZEROS.len());
    buffer.extend_from_slice(&ZEROS[..block]);
  }
  Ok(buffer)
}

impl Muxer {
  /// Judges the table and opens a muxer over it. The tracks are numbered
  /// from zero in the table's order; the header pages are read next
  /// ([`Self::headers`]).
  ///
  /// # The table's order is a contract
  ///
  /// The streams' first pages are written in the order of `tracks`, and
  /// the muxer does not reorder them: a caller that muxes video with
  /// audio puts the video track first, as the convention has it (see
  /// [the module](self), on the order of the pages). A table in another
  /// order is written as it stands.
  ///
  /// What the table holds that no page will is in the report from the
  /// start ([`Self::report`]).
  ///
  /// Nothing of `tracks` is borrowed past the call: the header packets
  /// are copied, once, into the muxer's own buffer.
  pub fn open(tracks: &[Track<'_>], options: Options) -> Result<Self, MuxOpenError> {
    if tracks.is_empty() {
      return Err(MuxOpenError::NoTracks);
    }
    // Decide first: every track's serial number, comment and headers,
    // before a byte of memory is asked for.
    let mut header_bytes = 0usize;
    let mut entries = 0usize;
    for (track, entry) in tracks.iter().enumerate() {
      let (known, later) = entry.codec.uncarried(track);
      // A track gives rise to three entries at most.
      entries += usize::from(known.is_some()) + later;
      if let Some(first) = tracks[..track]
        .iter()
        .position(|earlier| earlier.serial == entry.serial)
      {
        return Err(MuxOpenError::SerialRepeated {
          first,
          track,
          serial: entry.serial,
        });
      }
      let comment = entry
        .comment
        .encoded_len()
        .map_err(|refusal| MuxOpenError::Comment { track, refusal })?;
      header_bytes = entry
        .codec
        .header_bytes(comment)
        .map_err(|refusal| MuxOpenError::Header { track, refusal })?
        .and_then(|bytes| header_bytes.checked_add(bytes))
        .ok_or(MuxOpenError::OutOfMemory { bytes: usize::MAX })?;
    }

    let mut packets = zeroed(header_bytes)?;
    let mut streams = Vec::new();
    streams
      .try_reserve_exact(tracks.len())
      .map_err(|_| MuxOpenError::OutOfMemory {
        bytes: tracks.len().saturating_mul(size_of::<Stream>()),
      })?;
    // Every entry the table could ever give rise to, so that reporting
    // one while writing allocates nothing.
    let mut uncarried = Vec::new();
    uncarried
      .try_reserve_exact(entries)
      .map_err(|_| MuxOpenError::OutOfMemory {
        bytes: entries.saturating_mul(size_of::<Uncarried>()),
      })?;
    uncarried.extend(
      tracks
        .iter()
        .enumerate()
        .filter_map(|(track, entry)| entry.codec.uncarried(track).0),
    );
    let mut out = Out {
      bytes: &mut packets,
      at: 0,
    };
    for (track, entry) in tracks.iter().enumerate() {
      let (headers, header_count) = out
        .headers(&entry.codec, &entry.comment)
        .map_err(|refusal| MuxOpenError::Comment { track, refusal })?;
      let mut pages = LogicalStream::new(entry.serial, zeroed(BODY_BYTES_MAX)?)
        // The buffer is a whole page's.
        .map_err(|_| MuxOpenError::OutOfMemory {
          bytes: BODY_BYTES_MAX,
        })?
        .with_page_target(options.page_bytes);
      if entry.codec.header_pages_state_zero() {
        pages.set_unended_position(Some(GranulePosition::ZERO));
      }
      // Within the capacity reserved above: no allocation.
      streams.push(Stream {
        pages,
        timeline: entry.codec.timeline(),
        rate: entry.codec.tick_rate(),
        headers,
        header_count,
        page_start: 0,
        end: None,
        times_reported: false,
      });
    }
    debug_assert_eq!(out.at, header_bytes);
    Ok(Self {
      streams,
      header_bytes: packets,
      report: MuxReport { uncarried },
      page_nanos: options.page_duration.as_nanos(),
      phase: Phase::Headers,
    })
  }

  /// What the output does not hold of what the muxer was handed: what
  /// was known at open, and what has been learned since
  /// ([`MuxReport`]). It grows as the muxer writes, and is whole once
  /// the stream has ended.
  pub fn report(&self) -> &MuxReport {
    &self.report
  }

  /// The report, the muxer given up for it ([`Self::report`]).
  pub fn into_report(self) -> MuxReport {
    self.report
  }

  /// The tracks of the table.
  pub fn tracks(&self) -> usize {
    self.streams.len()
  }

  /// A track's serial number, or `None` for a track the table does not
  /// have.
  pub fn serial(&self, track: usize) -> Option<Serial> {
    self.streams.get(track).map(|stream| stream.pages.serial())
  }

  /// The clock a track's packets state their times in.
  pub fn tick_rate(&self, track: usize) -> Option<TickRate> {
    self.streams.get(track).map(|stream| stream.rate)
  }

  /// What a track has laid and handed out so far: its packets, the header
  /// packets among them, its pages and their bytes. The sum of every
  /// track's bytes is what a sink has been handed.
  pub fn counts(&self, track: usize) -> Option<Counts> {
    self.streams.get(track).map(|stream| stream.pages.counts())
  }

  /// The granule position of the last packet a track took: zero before
  /// any.
  pub fn last_position(&self, track: usize) -> Option<GranulePosition> {
    self
      .streams
      .get(track)
      .map(|stream| stream.pages.last_position())
  }

  /// Whether a track has ended.
  pub fn is_ended(&self, track: usize) -> Option<bool> {
    self
      .streams
      .get(track)
      .map(|stream| stream.pages.is_ended())
  }

  /// Whether the header pages are still to be read.
  pub fn headers_pending(&self) -> bool {
    self.phase == Phase::Headers
  }

  /// Whether the stream has ended: [`Self::finish`]'s pages were read.
  pub fn is_finished(&self) -> bool {
    self.phase == Phase::Finished
  }

  /// Whether the muxer failed — a call's pages were left unread — and
  /// refuses every call ([`MuxRefusal::Failed`]).
  pub fn is_failed(&self) -> bool {
    self.phase == Phase::Failed
  }

  /// Every track's header pages, in the order a physical stream opens
  /// with (see [the module](self)). Read once, before any packet.
  pub fn headers(&mut self) -> Result<Pages<'_, 'static>, MuxRefusal> {
    match self.phase {
      Phase::Headers => {}
      Phase::Packets => return Err(MuxRefusal::HeadersWritten),
      Phase::Finished => return Err(MuxRefusal::Finished),
      Phase::Failed => return Err(MuxRefusal::Failed),
    }
    Ok(Pages::over(
      self,
      Work::Headers(HeaderCursor {
        rest: false,
        nth: 0,
        packet: 0,
        stage: Stage::Begin,
        range: (0, 0),
      }),
      Phase::Packets,
    ))
  }

  /// Lays `packet` in `track`, placed as the track's mapping rules, and
  /// answers the pages it finishes — which may be none: a page leaves
  /// when it is full, when it has spanned its duration, or when the
  /// mapping ends it.
  ///
  /// The packet's bytes are borrowed until its pages are read, and not
  /// after.
  pub fn write<'p>(
    &mut self,
    track: usize,
    packet: Packet<'p>,
  ) -> Result<Pages<'_, 'p>, MuxRefusal> {
    self.takes_packets()?;
    let page_nanos = self.page_nanos;
    let stream = self.stream(track)?;
    let (timeline, placed) = stream
      .timeline
      .place(&packet)
      .map_err(|refusal| MuxRefusal::Packet { track, refusal })?;
    let len = packet.data().len();
    let page_start = if stream.pages.begins_page(len, placed.placement) {
      placed.start
    } else {
      stream.page_start
    };
    let placement = if placed.placement == Placement::Shared
      && page_nanos > 0
      && stream.rate.spans(page_start, placed.end, page_nanos)
    {
      Placement::Closing
    } else {
      placed.placement
    };
    let laying = stream
      .pages
      .begin(len, placed.position, placement)
      .map_err(|refusal| MuxRefusal::Page { track, refusal })?;
    // Admitted: only now is anything changed.
    let passed_over = !stream.times_reported && stream.timeline.passes_over_times(&packet);
    stream.timeline = timeline;
    stream.page_start = page_start;
    stream.end = Some(placed.end);
    if passed_over {
      stream.times_reported = true;
      self.note(Uncarried::InvisibleFrameTimes { track });
    }
    Ok(Pages::over(
      self,
      Work::Packet {
        track,
        data: packet.data(),
        laying,
      },
      Phase::Packets,
    ))
  }

  /// Ends `track`, and answers its last page, marked so: the page of its
  /// last packet, or a page of no segments where that one has left.
  ///
  /// An end the track's mapping rules out is refused by name
  /// ([`MuxRefusal::TrackEnd`]) — an Opus stream shorter than its
  /// pre-skip — and the track stays open. A track that ends with no
  /// packet is ended, and reported ([`Uncarried::NoPackets`]).
  pub fn end_track(&mut self, track: usize) -> Result<Page<'_>, MuxRefusal> {
    self.takes_packets()?;
    let stream = self.stream(track)?;
    stream
      .timeline
      .end()
      .map_err(|refusal| MuxRefusal::TrackEnd { track, refusal })?;
    stream
      .pages
      .seal_last()
      .map_err(|refusal| MuxRefusal::Page { track, refusal })?;
    if stream.end.is_none() {
      self.note(Uncarried::NoPackets { track });
    }
    Ok(self.streams[track].pages.held())
  }

  /// Ends every track still open, and answers their last pages, in the
  /// order of the tracks' last packets' times. After them the muxer takes
  /// nothing.
  ///
  /// Every open track's end is judged first, and one its mapping rules
  /// out is refused by name ([`MuxRefusal::TrackEnd`]) with nothing
  /// ended: see [`Self::end_track`].
  pub fn finish(&mut self) -> Result<Pages<'_, 'static>, MuxRefusal> {
    self.takes_packets()?;
    for (track, stream) in self.streams.iter().enumerate() {
      if !stream.pages.is_ended() {
        stream
          .timeline
          .end()
          .map_err(|refusal| MuxRefusal::TrackEnd { track, refusal })?;
      }
    }
    Ok(Pages::over(self, Work::Finish, Phase::Finished))
  }

  /// Adds an entry to the report, within the capacity [`Self::open`]
  /// reserved for every entry the table could give rise to.
  fn note(&mut self, entry: Uncarried) {
    debug_assert!(self.report.uncarried.len() < self.report.uncarried.capacity());
    self.report.uncarried.push(entry);
  }

  fn takes_packets(&self) -> Result<(), MuxRefusal> {
    match self.phase {
      Phase::Packets => Ok(()),
      Phase::Headers => Err(MuxRefusal::HeadersPending),
      Phase::Finished => Err(MuxRefusal::Finished),
      Phase::Failed => Err(MuxRefusal::Failed),
    }
  }

  /// The open track `track`.
  fn stream(&mut self, track: usize) -> Result<&mut Stream, MuxRefusal> {
    let tracks = self.streams.len();
    let stream = self
      .streams
      .get_mut(track)
      .ok_or(MuxRefusal::UnknownTrack { track, tracks })?;
    if stream.pages.is_ended() {
      return Err(MuxRefusal::TrackEnded { track });
    }
    Ok(stream)
  }

  /// Lays header packets until a page is finished, which is answered with
  /// its track, or every header page has left — or the framing refuses,
  /// and the stream is cut there.
  fn next_header(&mut self, cursor: &mut HeaderCursor) -> Result<Option<(usize, Handed)>, Cut> {
    loop {
      if cursor.nth == self.streams.len() {
        if cursor.rest {
          // The header packets have left: their buffer is given back.
          self.header_bytes = Vec::new();
          return Ok(None);
        }
        *cursor = HeaderCursor {
          rest: true,
          nth: 0,
          packet: 1,
          stage: Stage::Begin,
          range: (0, 0),
        };
        continue;
      }
      let track = cursor.nth;
      let stream = &mut self.streams[track];
      match &mut cursor.stage {
        Stage::Begin => {
          let (from, to) = stream.headers[cursor.packet];
          cursor.range = (from, to);
          // A header packet's position is zero, and the page of the last
          // is ended by the flush after it.
          match stream
            .pages
            .begin(to - from, GranulePosition::ZERO, Placement::Shared)
          {
            Ok(laying) => cursor.stage = Stage::Lay(laying),
            Err(_) => return Err(Cut),
          }
        }
        Stage::Lay(laying) => {
          let (from, to) = cursor.range;
          if let Some(handed) = stream.pages.lay(laying, &self.header_bytes[from..to]) {
            return Ok(Some((track, handed)));
          }
          if cursor.rest && cursor.packet + 1 < stream.header_count {
            cursor.packet += 1;
            cursor.stage = Stage::Begin;
          } else {
            cursor.stage = Stage::Flush;
          }
        }
        Stage::Flush => {
          cursor.stage = Stage::Flushed;
          match stream.pages.seal_held() {
            Ok(true) => return Ok(Some((track, Handed::Held))),
            Ok(false) => {}
            Err(_) => return Err(Cut),
          }
        }
        Stage::Flushed => {
          if cursor.rest {
            // The track's header pages have left: a data page no packet
            // ends on states no position.
            stream.pages.set_unended_position(None);
          }
          cursor.nth += 1;
          cursor.packet = usize::from(cursor.rest);
          cursor.stage = Stage::Begin;
        }
      }
    }
  }

  /// Ends the open track whose last packet ended first, and answers it,
  /// or `None` once every track has ended.
  fn next_last(&mut self) -> Result<Option<(usize, Handed)>, Cut> {
    let mut next: Option<usize> = None;
    for (track, stream) in self.streams.iter().enumerate() {
      if stream.pages.is_ended() {
        continue;
      }
      if next.is_none_or(|first| stream.ended_before(&self.streams[first])) {
        next = Some(track);
      }
    }
    let Some(track) = next else {
      return Ok(None);
    };
    self.streams[track].pages.seal_last().map_err(|_| Cut)?;
    if self.streams[track].end.is_none() {
      self.note(Uncarried::NoPackets { track });
    }
    Ok(Some((track, Handed::Held)))
  }
}

/// The framing refused in the middle of a call's pages: the stream is cut
/// there, and the muxer stays failed.
struct Cut;

impl fmt::Debug for Muxer {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Muxer")
      .field("tracks", &self.streams.len())
      .field("phase", &self.phase)
      .finish_non_exhaustive()
  }
}

/// The header buffer, as it is filled.
struct Out<'a> {
  bytes: &'a mut [u8],
  at: usize,
}

impl Out<'_> {
  /// Writes `packet`, and answers where it lies.
  fn put(&mut self, packet: &[u8]) -> (usize, usize) {
    let from = self.at;
    self.bytes[from..from + packet.len()].copy_from_slice(packet);
    self.at += packet.len();
    (from, self.at)
  }

  /// Writes the comment header packet: the mapping's frame around the
  /// comment.
  fn comment(
    &mut self,
    codec: &Codec<'_>,
    comment: &Comment<'_>,
  ) -> Result<(usize, usize), CommentRefusal> {
    let len = comment.encoded_len()?;
    let from = self.at;
    // Judged at open, before the buffer was sized.
    let (prefix, suffix) = codec
      .comment_frame(len)
      .map_err(|_| CommentRefusal::TooLong)?;
    self.put(prefix.bytes());
    let written = comment.encode_into(&mut self.bytes[self.at..self.at + len])?;
    self.at += written;
    if suffix == 1 {
      self.put(&[1]);
    }
    Ok((from, self.at))
  }

  /// Writes a track's header packets, and answers where each lies, and
  /// how many they are.
  fn headers(
    &mut self,
    codec: &Codec<'_>,
    comment: &Comment<'_>,
  ) -> Result<([(usize, usize); HEADERS_MAX], usize), CommentRefusal> {
    let mut headers = [(0, 0); HEADERS_MAX];
    let count = match codec {
      Codec::Opus(head) => {
        headers[0] = self.put(head.packet());
        headers[1] = self.comment(codec, comment)?;
        2
      }
      Codec::Vorbis(packets) => {
        headers[0] = self.put(packets.identification());
        headers[1] = self.comment(codec, comment)?;
        headers[2] = self.put(packets.setup());
        3
      }
      Codec::Flac(info) => {
        // One header packet follows the first: the comment block.
        headers[0] = self.put(&info.first_packet(1));
        headers[1] = self.comment(codec, comment)?;
        2
      }
      Codec::Theora(packets) => {
        headers[0] = self.put(packets.identification());
        headers[1] = self.comment(codec, comment)?;
        headers[2] = self.put(packets.setup());
        3
      }
      Codec::Vp8(header) => {
        headers[0] = self.put(&header.first_packet());
        headers[1] = self.comment(codec, comment)?;
        2
      }
    };
    Ok((headers, count))
  }
}

/// Where the laying of the header packets has come.
struct HeaderCursor {
  /// Whether the first pages have left, and the other headers are laid.
  rest: bool,
  /// The track.
  nth: usize,
  /// The header packet of the track.
  packet: usize,
  stage: Stage,
  /// Where the packet being laid lies in the header buffer.
  range: (usize, usize),
}

/// What is next for the header packet a cursor is at.
enum Stage {
  /// To judge it.
  Begin,
  /// To lay it.
  Lay(Laying),
  /// To end the page of the track's last header packet of this pass.
  Flush,
  /// To go on to the next track.
  Flushed,
}

/// What a [`Pages`] is handing out the pages of.
enum Work<'p> {
  /// Every track's headers.
  Headers(HeaderCursor),
  /// One packet.
  Packet {
    track: usize,
    data: &'p [u8],
    laying: Laying,
  },
  /// The tracks' last pages.
  Finish,
  /// Nothing more.
  Done,
}

/// The pages a call finished, handed out one at a time
/// ([`Muxer::headers`], [`Muxer::write`], [`Muxer::finish`]).
///
/// Not an [`Iterator`]: each page borrows the muxer's storage, or the
/// packet's own bytes, and is given up before the next is asked for. The
/// work is done as the pages are read: a `Pages` let go before
/// [`Self::next`] answered `None` — dropped, or forgotten with
/// `mem::forget` — leaves the muxer failed. The muxer is marked failed
/// while a call's pages are out, and mended by the read of the last.
#[must_use = "a call's pages are made as they are read: read each, until `None`"]
pub struct Pages<'m, 'p> {
  muxer: &'m mut Muxer,
  work: Work<'p>,
  /// The phase the muxer is in once the last page is read.
  then: Phase,
}

impl<'m, 'p> Pages<'m, 'p> {
  /// The pages of `work`, after which the muxer is in the phase `then`:
  /// until then it is failed, whatever becomes of this.
  fn over(muxer: &'m mut Muxer, work: Work<'p>, then: Phase) -> Self {
    muxer.phase = Phase::Failed;
    Self { muxer, work, then }
  }
}

impl Pages<'_, '_> {
  /// The next finished page, or `None` once the call's work is done:
  /// write its header, then its body.
  // The pages borrow the muxer, which `Iterator` cannot say.
  #[allow(clippy::should_implement_trait)]
  pub fn next(&mut self) -> Option<Page<'_>> {
    let (track, handed) = self.advance()?;
    let packet: &[u8] = match &self.work {
      Work::Packet { data, .. } => data,
      Work::Headers(cursor) => &self.muxer.header_bytes[cursor.range.0..cursor.range.1],
      Work::Finish | Work::Done => &[],
    };
    Some(self.muxer.streams[track].pages.view(handed, packet))
  }

  /// Works until a page is finished, and answers the track it is of.
  fn advance(&mut self) -> Option<(usize, Handed)> {
    let muxer = &mut *self.muxer;
    let handed = match &mut self.work {
      Work::Headers(cursor) => muxer.next_header(cursor),
      Work::Packet {
        track,
        data,
        laying,
      } => Ok(
        muxer.streams[*track]
          .pages
          .lay(laying, data)
          .map(|handed| (*track, handed)),
      ),
      Work::Finish => muxer.next_last(),
      Work::Done => return None,
    };
    match handed {
      Ok(Some(handed)) => return Some(handed),
      // The last page was read: the muxer is whole again.
      Ok(None) => muxer.phase = self.then,
      // The stream is cut: the muxer stays failed.
      Err(Cut) => {}
    }
    self.work = Work::Done;
    None
  }
}

impl fmt::Debug for Pages<'_, '_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let work = match &self.work {
      Work::Headers(_) => "headers",
      Work::Packet { .. } => "packet",
      Work::Finish => "finish",
      Work::Done => "done",
    };
    f.debug_struct("Pages")
      .field("work", &work)
      .finish_non_exhaustive()
  }
}
