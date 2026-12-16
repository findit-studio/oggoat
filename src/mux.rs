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
//! holds its first header packet alone, before any other page; then the
//! pages of each track's other headers, track by track, the last of them
//! ended there, so that a track's first packet of data begins a page.
//!
//! **The first pages are in the table's order, but a Theora track's come
//! first**: the Theora specification has a Theora stream's first page
//! open the group of streams it is muxed with (Appendix A.3.2). The rest
//! keep the table's order. A reader numbers the streams by their first
//! pages, and [`Muxer::reader_index`] names the stream it reads each
//! track as; with no Theora track behind another, track `n` reads back as
//! stream `n`, as from FFmpeg's writer (`ogg_write_header`, `oggenc.c`).
//!
//! After them, a page leaves when its stream finishes it, in the call
//! that finished it — or earlier, where the other tracks have gone on
//! past it. A page held whose last packet ended a page's span before the
//! packet being written begins — the duration
//! [`Options::with_page_duration`] sets, a second by default as in
//! FFmpeg's writer (`oggenc.c` 93–94), or a second where it sets none —
//! is handed out before that packet's pages. So packets written in the
//! order of their times give pages in that order as far as one page's
//! span, and the muxer holds no page back but each track's open one:
//! nothing queues, and nothing grows with the stream. Two pages of a
//! track wait for its end, whatever the other tracks do: a video track's
//! last frame — a frame after a gap shares its page with the frame before
//! it (see [`theora`](crate::mapping::theora#the-page)), so of video all
//! but the last frame leaves so, and the last stays until the track has
//! a packet after it or ends — and every track's last page, which states
//! where the track ends. So **a caller ends each track when its packets
//! end** ([`Muxer::end_track`]), and its last pages keep their order
//! with the other tracks'. A track ended later — by [`Muxer::finish`],
//! after the others have gone on — has them lie a page's span or more
//! after pages whose times are later, and the report says so
//! ([`Uncarried::PagesLate`]): every reader still reads every packet at
//! its time. A page holds [`Options::with_page_bytes`] at most where that
//! is set.
//!
//! [`Muxer::finish`] ends every track that [`Muxer::end_track`] has not,
//! in the order of their last packets' times. A track ends on the page of
//! its last packet — but where FFmpeg's reader would time that page
//! otherwise than its position says, it ends on a page of no packet after
//! it, which RFC 3533 allows (section 4): a video track's, whose last
//! page the reader times forward a frame at a time from the page before,
//! where a frame after a gap must be timed back from its page's position;
//! and a Vorbis or Opus track's whose page held is still its first of
//! data, which the reader times back from its position, and would time
//! forward as a last page. A packet cut short ends its track at once, on
//! its page: only a last page is cut, and only the stream's last packet
//! is. An end its mapping rules out — an Opus stream shorter than its
//! pre-skip, which a reader must not take, or the file's first Opus
//! stream with no packet and a pre-skip, for which opusfile refuses the
//! file — is refused by name like a packet ([`MuxRefusal::TrackEnd`]),
//! and the track stays open; so is an end that would leave no track with
//! a packet ([`MuxRefusal::NothingWritten`]), a file no reader plays.
//!
//! # A FLAC stream's length, over a sink that seeks
//!
//! A FLAC track's first page holds its STREAMINFO block, which states the
//! samples the stream holds and their MD5 — known, of an encoder's
//! block, only once the encoder has ended, and of a caller's, only once
//! it has handed over its last frame. Over a sink that cannot seek
//! ([`Sink::Unseekable`], the default) the page is written of the block
//! as handed over, and a stream of other samples than it states is
//! refused by name ([`PacketRefusal::FlacPastTotal`],
//! [`EndRefusal::FlacShortOfTotal`]): the caller restates the block
//! itself ([`flac::StreamInfo::with_total_samples`]).
//!
//! Over a sink that seeks ([`Sink::Seekable`]), the page is written of
//! the block restated to no total and no MD5, which states that they are
//! not known (RFC 9639, section 8.2) — so that a file cut off before its
//! end is read as far as it goes — and the stream is held to no total.
//! When the track ends, the page is restated, of the same 79 bytes: the
//! block as handed over where the track holds exactly the samples it
//! states, its MD5 with it; and otherwise the samples written and no
//! MD5, which is of samples the stream does not hold — reported by name
//! where the block stated either ([`Uncarried::FlacRestated`]). A stream
//! past the 36 bits the block counts samples in states no total, and is
//! reported ([`Uncarried::FlacTotalUnstated`]): a recording does not end
//! there. Once the muxer has finished, [`Muxer::patches`] hands out each
//! restated page and where it goes, counted from the muxer's first byte,
//! for the caller to write over the page written — the page layout and
//! its checksum stay this crate's. [`crate::io::Writer::open_seekable`]
//! writes them.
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
//! One call may add several: a packet those of its own, and one for each
//! other track whose pages it finds late. How many one adds at most is
//! known once the table is ([`Muxer::packet_entries_max`],
//! [`Muxer::end_entries_max`], [`Muxer::finish_entries_max`]).
//!
//! - **An encoder's own comment header** ([`Uncarried::EncoderComment`]).
//!   Vorbis's and Theora's extradata hold one; the comment written is the
//!   track's [`Comment`], behind the mapping's prefix, as in FFmpeg's
//!   writer (`ogg_init`, `oggenc.c` 582–604). The encoder's is kept where
//!   a caller can read it, to carry over what it wants of it
//!   ([`vorbis::Headers::encoder_comment`],
//!   [`theora::Headers::encoder_comment`]).
//! - **A comment's field FFmpeg's reader hands back otherwise**
//!   ([`Uncarried::CommentField`]): an empty value, one of a NUL or of a
//!   `;`, a name it changes, or one another field's to it (see
//!   [`crate::comment`], on what the reader keeps of a field). The field
//!   is written whole.
//! - **FLAC metadata blocks past STREAMINFO**
//!   ([`Uncarried::FlacBlocks`]). A seek table, a picture or an
//!   application block in the extradata is not written: the stream's
//!   headers are the STREAMINFO block and the comment.
//! - **A FLAC MD5 beside no total** ([`Uncarried::FlacMd5WithoutTotal`]):
//!   a STREAMINFO block that states the MD5 of samples it does not count,
//!   which libFLAC checks against the samples it decodes.
//! - **The samples and the MD5 a FLAC block states, where the stream ends
//!   of others**, over a sink that seeks ([`Uncarried::FlacRestated`]), and
//!   **the samples of one of more than the block counts**
//!   ([`Uncarried::FlacTotalUnstated`]): see [a FLAC stream's
//!   length](self#a-flac-streams-length-over-a-sink-that-seeks).
//! - **The samples a FLAC stream's frames are numbered from**, where that
//!   is not zero ([`Uncarried::FlacNumberedFrom`]): a range cut from a
//!   stream keeps its encoder's numbers, which libFLAC seeks by.
//! - **A track a library reader never opens**
//!   ([`Uncarried::NotFirstOfCodec`]): opusfile and libvorbisfile open the
//!   file's first stream of their codec alone. libFLAC opens a stream
//!   by its serial number, and FFmpeg's reader every stream.
//! - **The time before a Vorbis stream that begins after its zero**
//!   ([`Uncarried::VorbisLateStart`]): libvorbisfile counts a stream's
//!   samples from its first.
//! - **The start a Vorbis packet states past the end of the one before
//!   it**, where its end is the one its blocks give it
//!   ([`Uncarried::VorbisPacketStarts`]): libavformat's Ogg demuxer states
//!   a short block after a long one so ([`vorbis`]).
//! - **The times an invisible VP8 frame states**, where they are other
//!   than the ones it is read at ([`Uncarried::InvisibleFrameTimes`]).
//!   Such a frame is counted with the frame shown after it, whatever it
//!   states ([`vp8`]).
//! - **A video frame's duration other than a tick**
//!   ([`Uncarried::FrameDurations`]). A frame is counted where it is
//!   presented, and shown until the next one; no page states how long the
//!   last one lasts.
//! - **A track that ends with no packet** ([`Uncarried::NoPackets`]): its
//!   header pages and its last page are written, and they are a stream no
//!   reader plays; the file's other streams are read as written. And a
//!   Vorbis track of one packet ([`Uncarried::VorbisOnePacket`]), of
//!   which a decoder makes no sample.
//! - **The order of a track's last pages** ([`Uncarried::PagesLate`]),
//!   where the track is ended a page's span or more after its packets end
//!   (see [the order of the pages](self#the-order-of-the-pages)).
//!
//! Three things are the format's own or a reader's, of every stream, and
//! are not reported track by track. **A packet's presentation time,
//! beside where it ends:** a page states the position of the last packet
//! it completes, and nothing of the others — a reader counts back from
//! it, as each mapping rules. **A duration the caller did not state:**
//! the position is made of what the packet's own bytes state
//! ([`Packet::without_duration`]). **The start and the duration
//! libavformat sums a stream up in** (`AVStream.start_time` and
//! `duration`), beside its packets' times, which are the ones offered: it
//! makes them as it does of FFmpeg's own file of the packets. An Opus
//! stream's duration counts the pre-skip its start leaves out; and it
//! looks for a stream's last page in the file's last 65 307 bytes alone,
//! the most a page takes, so a track that ended further from the end has
//! no duration (`ogg_get_length`, `oggdec.c` in FFmpeg 9.0.1).
//!
//! A chapter is its number, its start and its title, and each is written
//! ([`crate::comment`]): there is no fourth thing to drop. FFmpeg's reader
//! keeps one chapter of a number for the whole file, so two tracks whose
//! chapters of one number are not the same are refused by name
//! ([`MuxOpenError::ChapterConflict`]).
//!
//! And FFmpeg's reader makes a stream of each track and of each picture,
//! and no more than a thousand of them unless its caller asks for more
//! (`avformat_new_stream`, `AVFormatContext.max_streams`): a table of more
//! is refused by name ([`MuxOpenError::TooManyStreams`]).

use core::{fmt, time::Duration};
use std::{collections::TryReserveError, vec::Vec};

use crate::{
  comment::{CHAPTERS_MAX, Comment, CommentAt, CommentLoss, CommentRefusal},
  crc,
  mapping::{
    EndRefusal, HeaderRefusal, Instant, Packet, PacketRefusal, Placed, TickRate, flac, opus,
    theora, vorbis, vp8,
  },
  page::{
    BODY_BYTES_MAX, Counts, GranulePosition, HEADER_BYTES, Handed, Laying, LogicalStream,
    PACKET_BYTES_MAX, Page, PageRefusal, Placement, Serial,
  },
};

/// The most streams FFmpeg's reader makes of a file unless its caller
/// asks for more: `AVFormatContext.max_streams`
/// (`libavformat/options_table.h` in FFmpeg 9.0.1).
const READER_STREAMS_MAX: usize = 1000;

/// The most header packets a mapping opens a stream with.
const HEADERS_MAX: usize = 3;

/// The header packets a FLAC stream's first packet states follow it: the
/// comment block.
const FLAC_HEADERS_AFTER: u16 = 1;

/// The bytes of a FLAC stream's first page's header: one segment.
const FLAC_FIRST_HEADER_BYTES: usize = HEADER_BYTES + 1;

/// The bytes of a FLAC stream's first page: the first packet alone.
const FLAC_FIRST_PAGE_BYTES: usize = FLAC_FIRST_HEADER_BYTES + flac::FIRST_PACKET_BYTES;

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
  /// `comment` bytes.
  fn header_bytes(&self, comment: usize) -> Result<usize, HeaderRefusal> {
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
    let bytes = comment
      .saturating_add(prefix.bytes().len() + suffix)
      .saturating_add(others);
    if bytes > PACKET_BYTES_MAX {
      return Err(HeaderRefusal::TooLong { bytes });
    }
    Ok(bytes)
  }

  /// How many entries of the report the track's packets and its end may
  /// add, over `sink`.
  const fn later(&self, sink: Sink) -> usize {
    match self {
      // A track that ends with no packet, or one whose pages leave late:
      // only a track with a packet has a time to be late by; and a last
      // packet cut to no sample.
      Self::Opus(_) => 2,
      // And a first packet FFmpeg's reader reads otherwise, a stream that
      // begins after its zero, and packets that state a later start than
      // theirs. A track of one packet has none of those and no cut, and
      // its own entry in their place.
      Self::Vorbis(_) => 5,
      // And the frames' durations.
      Self::Theora(_) => 2,
      // And an invisible frame's times.
      Self::Vp8(_) => 3,
      // And frames not numbered from zero; and its block restated, and its
      // samples past what that counts.
      Self::Flac(_) => match sink {
        Sink::Unseekable => 2,
        Sink::Seekable => 4,
      },
    }
  }

  /// The most entries one packet of the track adds to the report, but for
  /// the pages its call hands out late ([`Uncarried::PagesLate`]).
  const fn at_packet(&self) -> usize {
    match self {
      // A last packet cut to no sample; a first frame's number; a frame's
      // duration.
      Self::Opus(_) | Self::Flac(_) | Self::Theora(_) => 1,
      // A first packet FFmpeg's reader reads otherwise, and that the sound
      // begins late after it. One after the first is cut to no sample, or
      // states a later start than its own, and never both.
      Self::Vorbis(_) => 2,
      // An invisible frame's times, and its duration.
      Self::Vp8(_) => 2,
    }
  }

  /// The most entries the track's end adds to the report, over `sink`, but
  /// for its pages handed out late ([`Uncarried::PagesLate`]). A track that
  /// ends with no packet is reported so in place of that: it has no time to
  /// be late by.
  const fn at_end(&self, sink: Sink) -> usize {
    match self {
      Self::Opus(_) | Self::Theora(_) => 0,
      // A track of one packet; and a run of invisible frames a reader
      // times otherwise at the track's end.
      Self::Vorbis(_) | Self::Vp8(_) => 1,
      // Its block restated, and its samples past what that counts.
      Self::Flac(_) => match sink {
        Sink::Unseekable => 0,
        Sink::Seekable => 2,
      },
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

  /// The codec as its first pages are written over `sink`: a FLAC
  /// block restated to no total and no MD5 over a sink that seeks, and
  /// restated again at the track's end ([`Sink::Seekable`]).
  const fn over(self, sink: Sink) -> Self {
    match self.restated(sink) {
      Some(info) => Self::Flac(info.unknown()),
      None => self,
    }
  }

  /// The FLAC block handed over, of a track whose first page is restated
  /// at its end over `sink` ([`Sink::Seekable`]).
  const fn restated(&self, sink: Sink) -> Option<flac::StreamInfo> {
    match (self, sink) {
      (Self::Flac(info), Sink::Seekable) => Some(*info),
      _ => None,
    }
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
/// A track's place in the table is its number in every call. The
/// streams' first pages are written in the table's order, but a Theora
/// track's first, and a reader numbers the streams by them
/// ([`Muxer::reader_index`]; [the module](self), on the order of the
/// pages).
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

/// Where a muxer's own rules close a page, and what its pages are
/// written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
  page_duration: Duration,
  page_bytes: usize,
  sink: Sink,
}

impl Options {
  /// The defaults: a page spans a second, and holds what its segment
  /// table and its 65 025 bytes let it; and the pages go to a sink that
  /// cannot seek ([`Sink::Unseekable`]).
  pub const fn new() -> Self {
    Self {
      page_duration: Duration::from_secs(1),
      page_bytes: usize::MAX,
      sink: Sink::Unseekable,
    }
  }

  /// The pages go to `sink`: over one that seeks, a FLAC track's first
  /// page is restated at its end ([`Sink::Seekable`], [`Muxer::patches`]).
  #[must_use]
  pub const fn with_sink(mut self, sink: Sink) -> Self {
    self.sink = sink;
    self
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

  /// What the pages are written to.
  pub const fn sink(&self) -> Sink {
    self.sink
  }
}

/// Whether what a muxer's pages are written to can be written again
/// where it was: a file can, a pipe cannot. It decides one thing, a FLAC
/// track's first page (see [the module](self#a-flac-streams-length-over-a-sink-that-seeks)).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Sink {
  /// A sink written to and never back: a pipe, a socket — or a caller
  /// that writes no patch. Every page is as it is handed out, a FLAC
  /// track's first page of the block as handed over, and a stream of
  /// other samples than the block states is refused by name
  /// ([`PacketRefusal::FlacPastTotal`], [`EndRefusal::FlacShortOfTotal`]).
  #[default]
  Unseekable,
  /// A sink that seeks back: a file. A FLAC track's first page is
  /// written of its block restated to no total and no MD5, which a
  /// stream cut short leaves true, and its stream is not held to the
  /// block's samples; at the end the page is restated of what the stream
  /// holds, and is the caller's to write over the one written
  /// ([`Muxer::patches`]).
  Seekable,
}

/// Bytes to write over bytes already written, once the muxer has
/// finished, over a sink that seeks ([`Muxer::patches`]): a FLAC track's
/// first page, restated. As long as the bytes they replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patch {
  track: usize,
  offset: u64,
  page: [u8; FLAC_FIRST_PAGE_BYTES],
}

impl Patch {
  /// The track whose page it is.
  pub const fn track(&self) -> usize {
    self.track
  }

  /// Where the bytes go, counted from the muxer's first byte: the first
  /// of its first page.
  pub const fn offset(&self) -> u64 {
    self.offset
  }

  /// The bytes: a whole page, its checksum of them.
  pub const fn bytes(&self) -> &[u8] {
    &self.page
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
  /// Two tracks' comments state one chapter otherwise — another start, or
  /// another title. FFmpeg's reader reads every stream's comment into one
  /// table of chapters for the file, one of each number, and keeps of the
  /// two what neither track states (see [`crate::comment`], on chapters).
  /// The same chapter in several tracks' comments is one chapter to it.
  #[error("chapter {number}: track {track} states it otherwise than track {first}")]
  ChapterConflict {
    /// The chapter's number.
    number: u16,
    /// The track whose comment the reader reads first.
    first: usize,
    /// The other.
    track: usize,
  },
  /// The tracks and their pictures are more streams than FFmpeg's reader
  /// makes of a file: one of each, a thousand at most unless its caller
  /// asks for more (`AVFormatContext.max_streams`). It opens no file of
  /// more tracks, and drops a picture past them.
  #[error("{streams} tracks and pictures, of which FFmpeg's reader reads {most}")]
  TooManyStreams {
    /// The tracks and the pictures of their comments.
    streams: usize,
    /// The most it reads.
    most: usize,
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
  /// The end of the last open track, where no track has a packet: a
  /// stream of headers alone, which opusfile refuses and in which
  /// FFmpeg's reader finds nothing to read. The tracks are as they were,
  /// and a packet written to one mends it ([`Muxer::end_track`],
  /// [`Muxer::finish`]).
  #[error("no track has a packet: the stream would be headers alone")]
  NothingWritten,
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
  /// A FLAC track whose STREAMINFO block states an MD5 of the samples and
  /// no total of them ([`flac::StreamInfo::md5`],
  /// [`flac::StreamInfo::total_samples`]): no encoder hands that over —
  /// FFmpeg's states both, or neither — and the MD5 is of samples the
  /// block does not count, which this crate cannot hold the frames to.
  /// libFLAC checks it against the samples it decodes, and fails a file
  /// of others; FFmpeg's reader does not check it. The block is written as
  /// handed over: one restated with the MD5 zeroed states it is not known
  /// ([`flac::StreamInfo::with_total_samples`]). Known at open.
  FlacMd5WithoutTotal {
    /// The track.
    track: usize,
  },
  /// What a FLAC track's STREAMINFO block states of the samples — their
  /// number, or their MD5 — over a sink that seeks ([`Sink::Seekable`]),
  /// where the track ended of others. The first page is restated to the
  /// samples written and no MD5, which states that it is not known
  /// ([`flac::StreamInfo::with_total_samples`]): the MD5 handed over is
  /// not of them, and this crate cannot count theirs, which would mean
  /// decoding the frames. Reported when the track ends, of a block that
  /// stated either.
  FlacRestated {
    /// The track.
    track: usize,
    /// The samples the block handed over states: zero, where it states
    /// an MD5 alone.
    stated: u64,
    /// The samples written.
    written: u64,
  },
  /// The samples of a FLAC track, over a sink that seeks, that holds more
  /// than the 36 bits its STREAMINFO block counts them in. The block
  /// states zero, which is a number not known (RFC 9639, section 8.2);
  /// the stream's last page states the samples in full, as FFmpeg's reader
  /// reads them. Reported when the track ends.
  FlacTotalUnstated {
    /// The track.
    track: usize,
    /// The samples it holds.
    samples: u64,
  },
  /// A FLAC track whose first frame does not code the number zero: a range
  /// cut from a stream, whose frames keep the numbers their encoder gave
  /// them ([`flac`], on the number a frame codes). Every reader plays it
  /// whole from its start, where this crate counts it from zero. libFLAC
  /// seeks by the numbers (`FLAC__stream_decoder_seek_absolute`), and
  /// lands elsewhere than asked, or fails. The frames are written as
  /// handed over: numbers from zero take the frames encoded again.
  /// Reported when the first frame is written.
  FlacNumberedFrom {
    /// The track.
    track: usize,
    /// The sample the first frame codes itself to begin at.
    coded: u64,
  },
  /// The times a VP8 track's invisible frames state, where one states
  /// other than it is read at: such a frame is counted with the frame
  /// shown after it, and its own presentation time and duration are not
  /// written ([`vp8`]). FFmpeg's reader reads it where the frame shown
  /// before it ends, for a tick — but where the track ends on a run of
  /// them, the run's third frame and those after it a tick later, or the
  /// second on, where the track shows no frame. Reported once a track,
  /// where it is known: at the frame, or at the end of its run.
  InvisibleFrameTimes {
    /// The track.
    track: usize,
  },
  /// The durations a Theora or VP8 track's frames state, where one states
  /// other than a tick: a frame is counted where it is presented, and
  /// shown until the next frame's time, which is written; FFmpeg's reader
  /// reads every frame as a tick long, and no page states how long the
  /// last one lasts ([`theora`], [`vp8`]). Reported once a track, at the
  /// first such frame written.
  FrameDurations {
    /// The track.
    track: usize,
  },
  /// A place of the track's comment — a field, or a chapter's title —
  /// that FFmpeg's reader hands back other than it is written, and what
  /// it loses there (see [`crate::comment`], on what the reader keeps of
  /// a field). The field is written whole, and a reader of the comment's
  /// own fields reads it so. One for each such place and each thing lost
  /// there, in the order of the fields and then of the chapters. Known at
  /// open.
  CommentField {
    /// The track.
    track: usize,
    /// The field, or the chapter whose title it is.
    at: CommentAt,
    /// What the reader loses of it.
    loss: CommentLoss,
  },
  /// A track that ended with no packet, among others that have one: a
  /// file of none is refused ([`MuxRefusal::NothingWritten`]). Its
  /// header pages and its last page are written, and no reader has
  /// anything of it to play: FFmpeg's reader reads the file's other
  /// streams, and this one as a stream of no packet; opusfile and
  /// vorbisfile read the first stream of their codec alone, and read it
  /// as one of no sample where it is this — but for an Opus stream whose
  /// header states a pre-skip, which opusfile refuses with the file, and
  /// whose end is refused there ([`EndRefusal::OpusEmpty`]). Reported
  /// when the track ends ([`Muxer::end_track`], [`Muxer::finish`]).
  NoPackets {
    /// The track.
    track: usize,
  },
  /// A Vorbis track of one packet. A Vorbis decoder makes no sample of a
  /// stream's first packet, whose block only primes the next (Vorbis I,
  /// section 1.3.2): the track plays nothing. The packet is written as
  /// it is, and its position says where it ends; FFmpeg's reader, with no
  /// block before it to time it by, reads it at another time than
  /// offered: a packet that ends at zero as one that begins there (it
  /// takes a first page that states zero for a broken file's), so
  /// `(-128, 128)` as `(0, 128)`, and a packet cut short as its whole
  /// block, `(47 872, 64)` as `(47 808, 128)`. Reported when the track
  /// ends.
  VorbisOnePacket {
    /// The track.
    track: usize,
  },
  /// A Vorbis track whose first packet lasts other than FFmpeg's reader
  /// reads it: a quarter of its block and of the block before it, which
  /// the reader takes for the short block before a packet of the short,
  /// and the one a long block's window names before a long one
  /// ([`vorbis`], on the position). A decoder makes no sample of a
  /// stream's first packet, and its page states where it ends as stated:
  /// every reader plays the samples offered. FFmpeg's demuxer hands the
  /// packet over ending there, and lasting what it reads — offered at
  /// (15 873, 127), as (15 872, 128). A caller that states no duration
  /// has it counted as FFmpeg's encoders state it, which the reader reads
  /// but of a stream whose first mode is of the long block. Reported when
  /// the packet is written.
  VorbisFirstDuration {
    /// The track.
    track: usize,
  },
  /// The file's first Vorbis track, where its first packet ends after
  /// zero: the sound begins there, and libvorbisfile does not count the
  /// time before it. Its first sample is libvorbisfile's sample zero, and
  /// `ov_pcm_total` is of the samples alone; FFmpeg's reader reads every
  /// packet at its time. A stream encoded in the ordinary way has its
  /// first packet end at zero, before the first sample, and has no such
  /// entry.
  ///
  /// A caller that copies packets from libavformat's Ogg demuxer has this
  /// of a file of one page of sound, whose first packet that demuxer
  /// states at zero in place of before it: the packets are then late by
  /// the first one's duration, and are moved back by it before they are
  /// written ([the crate's documentation](crate) has the rule). Reported
  /// when the first packet is written. One of the file's later Vorbis
  /// tracks libvorbisfile never opens ([`Self::NotFirstOfCodec`]).
  VorbisLateStart {
    /// The track.
    track: usize,
    /// Where the sound begins, in samples: where the first packet ends.
    start: u64,
  },
  /// The times a Vorbis track's packets state to begin at, where one
  /// states a later time than the packet before it ended at, and a
  /// duration that ends it where its blocks end it. It is counted where
  /// they do, from the end of the packet before it, with every sample it
  /// gives: libavformat's Ogg demuxer states a short block after a long
  /// one so, late and short — and a last packet cut by as many samples as
  /// a packet lost before it held states the same ([`vorbis`], on the
  /// position). Reported once a track, at the first such packet written.
  VorbisPacketStarts {
    /// The track.
    track: usize,
  },
  /// The file's first Opus track, of a channel mapping family opusfile
  /// does not open: 2 or 255. opusfile reads a file's first Opus stream,
  /// and refuses the file where it is of either. The stream is written as
  /// handed over, and FFmpeg's reader reads every packet of it (see
  /// [`opus`](opus#the-channel-mapping-families)). Known at open.
  OpusFamily {
    /// The track.
    track: usize,
    /// Its channel mapping family.
    family: u8,
  },
  /// An Opus or a Vorbis track after the file's first of its codec: the
  /// library that reads its codec — opusfile, or libvorbisfile — opens the
  /// first stream of it alone, and offers no way to open another, so it
  /// never opens this one. The stream is written as handed over, and
  /// FFmpeg's reader reads every packet of it. One for each such track.
  /// Known at open. libFLAC opens a FLAC stream by its serial number
  /// (`FLAC__stream_decoder_set_ogg_serial_number`).
  NotFirstOfCodec {
    /// The track.
    track: usize,
  },
  /// An Opus or a Vorbis track's last packet cut to no sample: a duration
  /// of zero stated ([`Packet::new`]), which the writer keeps. The last
  /// page states the end of the packet before it, and opusfile,
  /// libvorbisfile and FFmpeg's decoders play none of the packet's
  /// samples, as stated. FFmpeg's demuxer hands the packet over with a
  /// duration other than the zero stated: an Opus packet's as one sample,
  /// the least it lets a packet trimmed at the stream's end last
  /// (`opus_packet`, `oggparseopus.c` 205–214); a Vorbis packet's as
  /// zero, which an FFmpeg packet takes for a duration not known
  /// (`vorbis_packet`, `oggparsevorbis.c` 571–587). A caller that remuxes
  /// what FFmpeg reads has that duration. Reported when the packet is
  /// written.
  CutToNoSample {
    /// The track.
    track: usize,
  },
  /// A track's pages that lie a page's span or more after a page whose
  /// time is later — the duration [`Options::with_page_duration`] sets,
  /// or a second where it sets none. A page of a track that has no
  /// packet after it stays until the track ends: a video track's last
  /// frame, and the last page of any track, which states the track's
  /// last position. A track ended when its packets end
  /// ([`Muxer::end_track`]) has its last pages leave in time; one that
  /// [`Muxer::finish`] ends, after the other tracks have gone on, has
  /// them leave late. Every reader still reads every packet at its time;
  /// one that keeps the pages it has read until their times come keeps
  /// that many more. Reported once a track, at the first such page — which
  /// may leave in another track's call, and with it those of every track
  /// that waits ([`Muxer::packet_entries_max`]).
  PagesLate {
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

  /// Whether the stream may end where it stands, `read` whether it is
  /// the file's first Opus stream: an Opus stream of no packet after it
  /// is one opusfile does not read, and its end is taken and reported
  /// ([`EndRefusal::OpusEmpty`], [`Uncarried::NoPackets`]). A FLAC stream
  /// short of the samples its STREAMINFO states is refused
  /// ([`EndRefusal::FlacShortOfTotal`]).
  fn end(&self, read: bool) -> Result<(), EndRefusal> {
    match self {
      Self::Opus(timeline) => match timeline.end() {
        Err(EndRefusal::OpusEmpty { .. }) if !read => Ok(()),
        end => end,
      },
      Self::Flac(timeline) => timeline.end(),
      Self::Vorbis(_) | Self::Theora(_) | Self::Vp8(_) => Ok(()),
    }
  }

  /// Whether `packet` is a frame the track never shows, whose times its
  /// rule does not read.
  fn hides(&self, packet: &Packet<'_>) -> bool {
    matches!(self, Self::Vp8(_)) && matches!(packet.data(), [first, ..] if first & 0x10 == 0)
  }

  /// Whether `packet` is a frame shown that states a duration other than
  /// a tick, which no page states ([`Uncarried::FrameDurations`]).
  fn drops_duration(&self, packet: &Packet<'_>) -> bool {
    let video = match self {
      Self::Theora(_) => true,
      Self::Vp8(_) => !self.hides(packet),
      _ => false,
    };
    video && packet.duration().is_some_and(|duration| duration != 1)
  }

  /// The time a page's position states, in the track's ticks: where the
  /// last packet it completes ends.
  fn ticks_through(&self, position: GranulePosition) -> i64 {
    let position = position.get();
    match self {
      Self::Opus(timeline) => timeline.ticks_through(position),
      Self::Vorbis(timeline) => timeline.ticks_through(position),
      Self::Flac(timeline) => timeline.ticks_through(position),
      Self::Theora(timeline) => timeline.ticks_through(position),
      Self::Vp8(timeline) => timeline.ticks_through(position),
    }
  }

  /// Whether the track is video: its pages are timed back from their
  /// positions after their first packet, which a frame after a gap needs
  /// the packet before it to be (see [`theora`]).
  const fn is_video(&self) -> bool {
    matches!(self, Self::Theora(_) | Self::Vp8(_))
  }

  /// Whether the track's last packet is to leave on a page of its own
  /// before a last page of no segments, rather than on the last page:
  /// FFmpeg's reader times the packets of a last page one after another
  /// from the page before, and those of any other page back from its
  /// position. Video's always do — a frame after a gap is timed so — and
  /// Vorbis's and Opus's where no page that states a position has left
  /// before the page held, from which the reader then learns where the
  /// stream begins.
  const fn ends_apart(&self, begun: bool) -> bool {
    match self {
      Self::Theora(_) | Self::Vp8(_) => true,
      Self::Vorbis(_) | Self::Opus(_) => !begun,
      Self::Flac(_) => false,
    }
  }

  /// Whether the track's last packet is one no page may end on, which
  /// leaves on a page of its own with the packets it ends on one page
  /// with: a VP8 track's invisible frame, its run's second or later (see
  /// [`vp8`](crate::mapping::vp8#the-page)). FFmpeg's reader would time
  /// the frames shown before it on that page a tick late.
  const fn ends_unended(&self) -> bool {
    match self {
      Self::Vp8(timeline) => timeline.ends_unended(),
      _ => false,
    }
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
  /// The time the last packet began at.
  last_start: i64,
  /// The time the packets that end on one page with the last begin at:
  /// the first of them not placed with the packet before it, which
  /// begins their page and its span. Where the last was placed so, this
  /// is the packet before it's start too — a VP8 run's invisible frames
  /// all begin where its first does — but it is kept as the page's own
  /// start, not read off how a mapping times its runs.
  chain_start: i64,
  /// The time the packet before the last began at, where there was one:
  /// of video, no later than the end of all a page held hands out
  /// without its last frame.
  previous_start: Option<i64>,
  /// Where the last packet ended, or `None` before any.
  end: Option<i64>,
  /// Whether a page that a packet ends on, behind the header pages, has
  /// left: a reader has where the stream begins from it.
  begun: bool,
  /// Whether the track ended with a packet cut short, which ends it.
  cut: bool,
  /// Whether the report says that an invisible frame is read at other
  /// times than it stated.
  times_reported: bool,
  /// Of the run of invisible frames a VP8 track's last packet is of,
  /// whether one states another time than it is read at: where a frame
  /// shown follows the run, and where the track ends on it.
  hidden: [bool; 2],
  /// Whether the report says that a frame's duration was not written.
  durations_reported: bool,
  /// Whether the report says that a Vorbis packet stated a later start
  /// than its blocks give it.
  starts_reported: bool,
  /// Whether the report says that a page of the track lies late.
  late_reported: bool,
  /// A FLAC track's first page, over a sink that seeks.
  restate: Option<Restate>,
}

/// A FLAC track's first page, over a sink that seeks: written of its
/// block restated to no total and no MD5, and restated at its end of
/// what it holds ([`Sink::Seekable`]).
struct Restate {
  /// The block handed over.
  handed: flac::StreamInfo,
  /// The page's header, as handed out: all of the page that the block
  /// does not make, but its checksum.
  header: [u8; FLAC_FIRST_HEADER_BYTES],
  /// Where the page lies, counted from the muxer's first byte, once it
  /// has been handed out.
  at: Option<u64>,
}

impl Restate {
  /// Keeps the page handed out at `at`, the track's first.
  fn hold(&mut self, at: u64, page: &Page<'_>) {
    if page.header().len() == FLAC_FIRST_HEADER_BYTES && page.len() == FLAC_FIRST_PAGE_BYTES {
      self.header.copy_from_slice(page.header());
      self.at = Some(at);
    }
  }

  /// The page restated, of a track of `written` samples.
  fn page(&self, written: u64) -> [u8; FLAC_FIRST_PAGE_BYTES] {
    let mut page = [0; FLAC_FIRST_PAGE_BYTES];
    page[..FLAC_FIRST_HEADER_BYTES].copy_from_slice(&self.header);
    page[FLAC_FIRST_HEADER_BYTES..].copy_from_slice(
      &self
        .handed
        .ended_at(written)
        .first_packet(FLAC_HEADERS_AFTER),
    );
    page[22..26].fill(0);
    let sum = crc::update(0, &page);
    page[22..26].copy_from_slice(&sum.to_le_bytes());
    page
  }
}

impl Stream {
  /// The samples a FLAC track holds: it begins at zero, so its last end.
  fn samples(&self) -> u64 {
    self.end.map_or(0, i64::unsigned_abs)
  }

  /// The pages the track's end hands out: the page held and a last page
  /// of no segments where its last packet leaves apart, or the last page
  /// alone.
  fn last_pages(&self) -> u64 {
    if self.end.is_some() && self.pages.holds() && self.timeline.ends_apart(self.begun) {
      // And the page held before the packets the last ends on one page
      // with, where it leaves apart from them.
      if self.timeline.ends_unended() && self.pages.leaves_before_last() {
        3
      } else {
        2
      }
    } else {
      1
    }
  }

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

/// The most entries one call adds to the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EntriesMax {
  /// A packet's.
  packet: usize,
  /// A track's end.
  end: usize,
  /// The file's end.
  finish: usize,
}

impl EntriesMax {
  /// Those of a table of `tracks`, over `sink`: what is said of the packet
  /// or of each track ended, and that the pages of every track but one lie
  /// late ([`Uncarried::PagesLate`]), which is said once a track.
  ///
  /// One track is first to state the latest time there is once the call is
  /// over. In a packet's call its pages are not late: another track hands
  /// out one page there at most, and the packet's own hands out its pages
  /// last. Nor are they at a track's end, but where it hands out a page of
  /// an earlier time before that one. Only a VP8 track does, which ends on
  /// a run of two invisible frames after a frame shown; and those two are
  /// read at one time whatever follows, so its end has nothing else to say.
  fn of(tracks: &[Track<'_>], sink: Sink) -> Self {
    let others = tracks.len() - 1;
    let packet = tracks.iter().map(|entry| entry.codec.at_packet());
    let ends = tracks.iter().map(|entry| entry.codec.at_end(sink));
    Self {
      packet: others + packet.max().unwrap_or(0),
      end: others.min(1) + ends.clone().max().unwrap_or(0),
      finish: others + ends.sum::<usize>(),
    }
  }
}

/// An Ogg multiplexer (see [the module](self)).
pub struct Muxer {
  streams: Vec<Stream>,
  /// Every track's header packets, until the header pages are read.
  header_bytes: Vec<u8>,
  report: MuxReport,
  entries_max: EntriesMax,
  page_nanos: u128,
  /// How long a track's page held may go without a packet after it, by
  /// another track's packets, before it leaves: a page's span, or a
  /// second where no span is set.
  hold_nanos: i128,
  /// The latest time a page of data handed out states.
  latest: Option<Instant>,
  /// The bytes of the pages handed out.
  handed: u64,
  phase: Phase,
}

/// The tracks in the order a reader reads their headers: every Theora
/// track's, then every other's, each in the table's order (see [the
/// module](self), on the order of the pages).
fn read_order<'t, 'a>(
  tracks: &'t [Track<'a>],
) -> impl Iterator<Item = (usize, &'t Track<'a>)> + Clone {
  let theora = |entry: &(usize, &Track<'_>)| matches!(entry.1.codec, Codec::Theora(_));
  let table = tracks.iter().enumerate();
  table
    .clone()
    .filter(theora)
    .chain(table.filter(move |entry| !theora(entry)))
}

/// Whether the library that reads `track`'s codec opens it: opusfile and
/// libvorbisfile open the file's first stream of theirs alone
/// ([`Uncarried::NotFirstOfCodec`]), and the first pages of their tracks
/// lie in the table's order.
fn opens(tracks: &[Track<'_>], track: usize) -> bool {
  let earlier = &tracks[..track];
  match tracks[track].codec {
    Codec::Opus(_) => !earlier
      .iter()
      .any(|entry| matches!(entry.codec, Codec::Opus(_))),
    Codec::Vorbis(_) => !earlier
      .iter()
      .any(|entry| matches!(entry.codec, Codec::Vorbis(_))),
    Codec::Flac(_) | Codec::Theora(_) | Codec::Vp8(_) => true,
  }
}

/// Every entry of the report `track` gives rise to at open, over `sink`.
fn known(tracks: &[Track<'_>], track: usize, sink: Sink, mut each: impl FnMut(Uncarried)) {
  let entry = &tracks[track];
  let opens = opens(tracks, track);
  let encoder_comment = match entry.codec.over(sink) {
    Codec::Opus(head) => {
      let family = head.mapping_family();
      if opens && family > 1 {
        each(Uncarried::OpusFamily { track, family });
      }
      None
    }
    Codec::Flac(info) => {
      let bytes = info.unwritten_bytes();
      if bytes > 0 {
        each(Uncarried::FlacBlocks { track, bytes });
      }
      if info.total_samples() == 0 && info.md5() != [0; 16] {
        each(Uncarried::FlacMd5WithoutTotal { track });
      }
      None
    }
    Codec::Vorbis(headers) => headers.encoder_comment(),
    Codec::Theora(headers) => headers.encoder_comment(),
    Codec::Vp8(_) => None,
  };
  if let Some(comment) = encoder_comment {
    each(Uncarried::EncoderComment {
      track,
      bytes: comment.len(),
    });
  }
  if !opens {
    each(Uncarried::NotFirstOfCodec { track });
  }
  entry
    .comment
    .losses(|at, loss| each(Uncarried::CommentField { track, at, loss }));
}

/// Judges every comment's chapters together, as FFmpeg's reader keeps
/// them for the file: in the order it reads the comments, one chapter of
/// each number ([`MuxOpenError::ChapterConflict`]). A field that titles a
/// chapter of a comment read before its own is no tag to the reader
/// ([`CommentRefusal::ChapterField`]).
fn judge_chapters(tracks: &[Track<'_>]) -> Result<(), MuxOpenError> {
  // The first track to state each number, counted from one; a table holds
  // `READER_STREAMS_MAX` tracks at most.
  let mut stated = [0u16; CHAPTERS_MAX];
  for (track, entry) in read_order(tracks) {
    let comment = &entry.comment;
    if let Some(index) = comment.titles(|number| stated.get(number).is_some_and(|&by| by != 0)) {
      return Err(MuxOpenError::Comment {
        track,
        refusal: CommentRefusal::ChapterField { index },
      });
    }
    for chapter in comment.chapters() {
      // Each number was held to 999 as its comment was judged, and each
      // comment's numbers climb.
      let number = chapter.number();
      let by = &mut stated[usize::from(number)];
      let Some(first) = usize::from(*by).checked_sub(1) else {
        *by = track as u16 + 1;
        continue;
      };
      let chapters = tracks[first].comment.chapters();
      let same = chapters
        .binary_search_by_key(&number, |chapter| chapter.number())
        .is_ok_and(|at| chapters[at] == *chapter);
      if !same {
        return Err(MuxOpenError::ChapterConflict {
          number,
          first,
          track,
        });
      }
    }
  }
  Ok(())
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
  /// # The order of the first pages
  ///
  /// The streams' first pages are written in the order of `tracks`, but
  /// a Theora track's first, as the Theora specification has them; the
  /// rest keep the table's order. A reader numbers the streams by them:
  /// [`Self::reader_index`] names the stream it reads each track as (see
  /// [the module](self), on the order of the pages).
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
    let streams = tracks.iter().fold(tracks.len(), |streams, entry| {
      streams.saturating_add(entry.comment.pictures().len())
    });
    if streams > READER_STREAMS_MAX {
      return Err(MuxOpenError::TooManyStreams {
        streams,
        most: READER_STREAMS_MAX,
      });
    }
    let mut header_bytes = 0usize;
    for (track, entry) in tracks.iter().enumerate() {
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
      let bytes = entry
        .codec
        .header_bytes(comment)
        .map_err(|refusal| MuxOpenError::Header { track, refusal })?;
      header_bytes = header_bytes
        .checked_add(bytes)
        .ok_or(MuxOpenError::OutOfMemory { bytes: usize::MAX })?;
    }
    judge_chapters(tracks)?;
    // The entries known, and those a track's packets and its end may add.
    let mut entries = 0usize;
    for (track, entry) in tracks.iter().enumerate() {
      known(tracks, track, options.sink, |_| entries += 1);
      entries += entry.codec.later(options.sink);
    }
    let entries_max = EntriesMax::of(tracks, options.sink);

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
    for track in 0..tracks.len() {
      known(tracks, track, options.sink, |entry| uncarried.push(entry));
    }
    let mut out = Out {
      bytes: &mut packets,
      at: 0,
    };
    for (track, entry) in tracks.iter().enumerate() {
      let codec = entry.codec.over(options.sink);
      let (headers, header_count) = out
        .headers(&codec, &entry.comment)
        .map_err(|refusal| MuxOpenError::Comment { track, refusal })?;
      let mut pages = LogicalStream::new(entry.serial, zeroed(BODY_BYTES_MAX)?)
        // The buffer is a whole page's.
        .map_err(|_| MuxOpenError::OutOfMemory {
          bytes: BODY_BYTES_MAX,
        })?
        .with_page_target(options.page_bytes);
      if codec.header_pages_state_zero() {
        pages.set_unended_position(Some(GranulePosition::ZERO));
      }
      let restate = entry.codec.restated(options.sink).map(|handed| Restate {
        handed,
        header: [0; FLAC_FIRST_HEADER_BYTES],
        at: None,
      });
      // Within the capacity reserved above: no allocation.
      streams.push(Stream {
        pages,
        timeline: codec.timeline(),
        rate: codec.tick_rate(),
        headers,
        header_count,
        page_start: 0,
        last_start: 0,
        chain_start: 0,
        previous_start: None,
        end: None,
        begun: false,
        cut: false,
        times_reported: false,
        hidden: [false; 2],
        durations_reported: false,
        starts_reported: false,
        late_reported: false,
        restate,
      });
    }
    debug_assert_eq!(out.at, header_bytes);
    Ok(Self {
      streams,
      header_bytes: packets,
      report: MuxReport { uncarried },
      entries_max,
      page_nanos: options.page_duration.as_nanos(),
      hold_nanos: match options.page_duration.as_nanos() {
        0 => 1_000_000_000,
        // A duration's nanoseconds are within 94 bits.
        nanos => nanos as i128,
      },
      latest: None,
      handed: 0,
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

  /// The most entries one call of [`Self::write`] adds to the report,
  /// whatever it is handed: those of the packet itself, two at most, and
  /// one for each other track of the table, whose page held may leave
  /// late before the packet's ([`Uncarried::PagesLate`]). It is a number
  /// of the table's, and the same for the muxer's life.
  ///
  /// A caller that copies the entries as they come, into memory it asks
  /// for before each call, asks for this many; of a track's end they are
  /// [`Self::end_entries_max`], and of the file's
  /// [`Self::finish_entries_max`]. No other call adds one, and neither
  /// does a call refused.
  pub const fn packet_entries_max(&self) -> usize {
    self.entries_max.packet
  }

  /// The most entries one call of [`Self::end_track`] adds to the report,
  /// whichever track it ends ([`Self::packet_entries_max`]): what the end
  /// tells of the track, and that its last pages leave late.
  pub const fn end_entries_max(&self) -> usize {
    self.entries_max.end
  }

  /// The most entries [`Self::finish`] adds to the report
  /// ([`Self::packet_entries_max`]): those of the end of every track.
  pub const fn finish_entries_max(&self) -> usize {
    self.entries_max.finish
  }

  /// The report, the muxer given up for it ([`Self::report`]).
  pub fn into_report(self) -> MuxReport {
    self.report
  }

  /// The bytes to write over bytes already written, over a sink that
  /// seeks ([`Sink::Seekable`]): each FLAC track's first page, restated
  /// of what the track holds, in the order of the tracks. None until the
  /// muxer has finished — every page of [`Self::finish`] read — and none
  /// of a muxer over a sink that cannot seek.
  ///
  /// A caller writes each where its offset says, counted from where the
  /// muxer's first byte was written, and the stream is whole; one that
  /// writes none leaves a stream whose FLAC tracks state no total and no
  /// MD5, which every reader reads. [`crate::io::Writer::open_seekable`]
  /// writes them.
  pub fn patches(&self) -> impl Iterator<Item = Patch> {
    let finished = self.phase == Phase::Finished;
    self
      .streams
      .iter()
      .enumerate()
      .filter_map(move |(track, stream)| {
        let restate = stream.restate.as_ref().filter(|_| finished)?;
        Some(Patch {
          track,
          offset: restate.at?,
          page: restate.page(stream.samples()),
        })
      })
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
    let joins = placed.placement == Placement::WithPrevious;
    let page_start = if joins {
      // The page begins with the packets before it that it joins.
      stream.chain_start
    } else if stream.pages.begins_page(len, placed.placement) {
      placed.start
    } else {
      stream.page_start
    };
    // A packet that brings its page to the page duration ends it.
    let placement = if page_nanos > 0 && stream.rate.spans(page_start, placed.end, page_nanos) {
      match placed.placement {
        Placement::Shared => Placement::Closing,
        Placement::Opening => Placement::Alone,
        placement => placement,
      }
    } else {
      placed.placement
    };
    // A frame after a VP8 run's second invisible frame or later lies on
    // the run's page, which no frame before it may end: where it does not
    // fit, the refusal is the mapping's, by name.
    let after_run = joins && stream.timeline.ends_unended();
    let laying = stream
      .pages
      .begin(len, placed.position, placement)
      .map_err(|refusal| match refusal {
        PageRefusal::JoinTooLarge { bytes, most } if after_run => MuxRefusal::Packet {
          track,
          refusal: PacketRefusal::Vp8RunPastPage {
            pts: packet.pts(),
            bytes,
            most,
          },
        },
        refusal => MuxRefusal::Page { track, refusal },
      })?;
    // Admitted: only now is anything changed.
    // A frame never shown is read where the one shown before it ends, for
    // a tick, or a tick after where the track ends on its run: which of
    // the two is known once the run is over.
    let hidden = match &timeline {
      Timeline::Vp8(after) if stream.timeline.hides(&packet) => {
        let reads = |late: bool| {
          packet.pts() == placed.start + i64::from(late)
            && packet.duration().is_none_or(|duration| duration == 1)
        };
        let [followed, ended] = stream.hidden;
        [
          followed || !reads(false),
          ended || !reads(after.reads_late()),
        ]
      }
      _ => [false; 2],
    };
    let times_changed =
      !stream.times_reported && (hidden == [true; 2] || hidden == [false; 2] && stream.hidden[0]);
    let drops_duration = !stream.durations_reported && stream.timeline.drops_duration(&packet);
    // A packet cut short ends its track, so one cut to no sample is its
    // last packet, and reported once; a first packet is one too.
    let cut_to_nothing = placed.ends && packet.duration() == Some(0);
    let first_otherwise = matches!(
      &stream.timeline,
      Timeline::Vorbis(timeline) if timeline.reads_first_otherwise(&packet, &placed)
    );
    let first = stream.end.is_none();
    let vorbis = matches!(timeline, Timeline::Vorbis(_));
    let begins_late = first && placed.end > 0;
    let starts_restated = !stream.starts_reported && vorbis && placed.start != packet.pts();
    let numbered_from = match &timeline {
      Timeline::Flac(after) if first => after.numbered_from(),
      _ => 0,
    };
    stream.timeline = timeline;
    stream.page_start = page_start;
    stream.previous_start = stream.end.map(|_| stream.last_start);
    stream.last_start = placed.start;
    if !joins {
      stream.chain_start = placed.start;
    }
    stream.end = Some(placed.end);
    stream.cut = placed.ends;
    stream.hidden = hidden;
    let at = stream.rate.instant(placed.start);
    if times_changed {
      stream.times_reported = true;
      self.note(Uncarried::InvisibleFrameTimes { track });
    }
    if drops_duration {
      self.streams[track].durations_reported = true;
      self.note(Uncarried::FrameDurations { track });
    }
    if cut_to_nothing {
      self.note(Uncarried::CutToNoSample { track });
    }
    if first_otherwise {
      self.note(Uncarried::VorbisFirstDuration { track });
    }
    if begins_late && self.first_vorbis() == Some(track) {
      self.note(Uncarried::VorbisLateStart {
        track,
        start: placed.end as u64,
      });
    }
    if starts_restated {
      self.streams[track].starts_reported = true;
      self.note(Uncarried::VorbisPacketStarts { track });
    }
    if numbered_from != 0 {
      self.note(Uncarried::FlacNumberedFrom {
        track,
        coded: numbered_from,
      });
    }
    Ok(Pages::over(
      self,
      Work::Packet {
        track,
        data: packet.data(),
        laying,
        step: PacketStep::Release(0),
        at,
        ends: placed.ends,
      },
      Phase::Packets,
    ))
  }

  /// Ends `track`, and answers its last pages: the page held, and a last
  /// page of no segments after it, where the track's mapping has its last
  /// packet leave so (see [the module](self), on the end); or else the
  /// page of its last packet, marked last; or a page of no segments
  /// where that one has left. A track that a packet cut short ended has
  /// no page left, and its end answers none.
  ///
  /// An end the track's mapping rules out is refused by name
  /// ([`MuxRefusal::TrackEnd`]) — an Opus stream shorter than its
  /// pre-skip, the file's first Opus stream with no packet and a
  /// pre-skip ([`EndRefusal::OpusEmpty`]), or a FLAC stream short of the
  /// samples its STREAMINFO states ([`EndRefusal::FlacShortOfTotal`]) —
  /// and the track stays open; so
  /// is the end of the last track open where no track has a packet
  /// ([`MuxRefusal::NothingWritten`]), judged first. A track that ends
  /// with no packet among others that have one is ended, and reported
  /// ([`Uncarried::NoPackets`]).
  ///
  /// A track is ended when its packets end: its last pages wait for its
  /// end, and leave late where the other tracks have gone on a page's
  /// span or more past it ([`Uncarried::PagesLate`]).
  pub fn end_track(&mut self, track: usize) -> Result<Pages<'_, 'static>, MuxRefusal> {
    self.takes_packets()?;
    let tracks = self.streams.len();
    let stream = self
      .streams
      .get(track)
      .ok_or(MuxRefusal::UnknownTrack { track, tracks })?;
    if stream.cut && stream.pages.is_ended() {
      return Ok(Pages::over(
        self,
        Work::End {
          track,
          stage: EndStage::Done,
        },
        Phase::Packets,
      ));
    }
    self.stream(track)?;
    if self.leaves_nothing(track) {
      return Err(MuxRefusal::NothingWritten);
    }
    let read = self.first_opus() == Some(track);
    let stream = &self.streams[track];
    stream
      .timeline
      .end(read)
      .map_err(|refusal| MuxRefusal::TrackEnd { track, refusal })?;
    stream
      .pages
      .judge_end(stream.last_pages())
      .map_err(|refusal| MuxRefusal::Page { track, refusal })?;
    Ok(Pages::over(
      self,
      Work::End {
        track,
        stage: EndStage::Start,
      },
      Phase::Packets,
    ))
  }

  /// Whether ending `track` leaves every track ended and none with a
  /// packet.
  fn leaves_nothing(&self, track: usize) -> bool {
    self
      .streams
      .iter()
      .enumerate()
      .all(|(nth, stream)| stream.end.is_none() && (nth == track || stream.pages.is_ended()))
  }

  /// The file's first Opus track: the stream opusfile reads
  /// ([`EndRefusal::OpusEmpty`]). The first pages keep the table's order
  /// but a Theora track's, so it is the table's first Opus track.
  fn first_opus(&self) -> Option<usize> {
    self
      .streams
      .iter()
      .position(|stream| matches!(stream.timeline, Timeline::Opus(_)))
  }

  /// The file's first Vorbis track: the stream libvorbisfile reads
  /// ([`Uncarried::VorbisLateStart`]).
  fn first_vorbis(&self) -> Option<usize> {
    self
      .streams
      .iter()
      .position(|stream| matches!(stream.timeline, Timeline::Vorbis(_)))
  }

  /// Ends every track still open, and answers their last pages, in the
  /// order of the tracks' last packets' times. After them the muxer takes
  /// nothing. A track whose packets ended a page's span or more before
  /// the other tracks' has those pages lie late, and reported
  /// ([`Uncarried::PagesLate`]): end it when its packets end
  /// ([`Self::end_track`]).
  ///
  /// Every open track's end is judged first, and one its mapping rules
  /// out is refused by name ([`MuxRefusal::TrackEnd`]) with nothing
  /// ended: see [`Self::end_track`].
  pub fn finish(&mut self) -> Result<Pages<'_, 'static>, MuxRefusal> {
    self.takes_packets()?;
    if self.streams.iter().all(|stream| stream.end.is_none()) {
      return Err(MuxRefusal::NothingWritten);
    }
    let read = self.first_opus();
    for (track, stream) in self.streams.iter().enumerate() {
      if !stream.pages.is_ended() {
        stream
          .timeline
          .end(read == Some(track))
          .map_err(|refusal| MuxRefusal::TrackEnd { track, refusal })?;
        stream
          .pages
          .judge_end(stream.last_pages())
          .map_err(|refusal| MuxRefusal::Page { track, refusal })?;
      }
    }
    Ok(Pages::over(self, Work::Finish(None), Phase::Finished))
  }

  /// Reports what the end of `track` leaves to play: nothing, where it
  /// has no packet ([`Uncarried::NoPackets`]), or of Vorbis one packet,
  /// of which a decoder makes no sample ([`Uncarried::VorbisOnePacket`]).
  /// Of a VP8 track that ends on a run of invisible frames, that one is
  /// read at another time than it states ([`Uncarried::InvisibleFrameTimes`]).
  /// And of a FLAC track over a sink that seeks, what its block stated
  /// and its first page will not ([`Uncarried::FlacRestated`]), and the
  /// samples no block counts ([`Uncarried::FlacTotalUnstated`]).
  fn note_end(&mut self, track: usize) {
    let stream = &self.streams[track];
    let written = stream.samples();
    let handed = stream.restate.as_ref().map(|restate| restate.handed);
    let hidden = stream.hidden[1] && !stream.times_reported;
    if stream.end.is_none() {
      self.note(Uncarried::NoPackets { track });
    } else if matches!(stream.timeline, Timeline::Vorbis(_))
      && stream.pages.counts().packets == stream.header_count as u64 + 1
    {
      self.note(Uncarried::VorbisOnePacket { track });
    }
    if hidden {
      self.note(Uncarried::InvisibleFrameTimes { track });
    }
    if let Some(handed) = handed {
      let stated = handed.total_samples();
      if (stated != 0 || handed.md5() != [0; 16]) && handed.ended_at(written) != handed {
        self.note(Uncarried::FlacRestated {
          track,
          stated,
          written,
        });
      }
      if written != 0 && handed.ended_at(written).total_samples() == 0 {
        self.note(Uncarried::FlacTotalUnstated {
          track,
          samples: written,
        });
      }
    }
  }

  /// Notes the time the page `track` handed out states, where it states
  /// one, and reports the track's pages late where that is a page's span
  /// or more before the time of a page handed out before it
  /// ([`Uncarried::PagesLate`]).
  fn timed(&mut self, track: usize) {
    let stream = &mut self.streams[track];
    // A track of no packet has no time, and is reported so.
    let (Some(position), Some(_)) = (stream.pages.handed_position(), stream.end) else {
      return;
    };
    stream.begun = true;
    // Exactly: of clocks that no nanosecond divides, a page a third of
    // one short of a span is not late.
    let time = stream.rate.instant(stream.timeline.ticks_through(position));
    let latest = self.latest.map_or(time, |latest| latest.max(time));
    self.latest = Some(latest);
    if time.spans_to(self.hold_nanos, &latest) && !stream.late_reported {
      self.streams[track].late_reported = true;
      self.note(Uncarried::PagesLate { track });
    }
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
      let track = self.track_at(cursor.nth);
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

  /// The next page of a packet's call: another track's page held too
  /// long, the packet's own, or the track's last.
  fn next_of_packet(
    &mut self,
    track: usize,
    data: &[u8],
    laying: &mut Laying,
    step: &mut PacketStep,
    at: Instant,
    ends: bool,
  ) -> Result<Option<(usize, Handed)>, Cut> {
    loop {
      match step {
        PacketStep::Release(other) => {
          let nth = *other;
          if nth == self.streams.len() {
            *step = PacketStep::Lay;
            continue;
          }
          *other += 1;
          if nth != track && self.stalls(nth, at) && self.release(nth)? {
            return Ok(Some((nth, Handed::Held)));
          }
        }
        PacketStep::Lay => {
          if let Some(handed) = self.streams[track].pages.lay(laying, data) {
            return Ok(Some((track, handed)));
          }
          if !ends {
            return Ok(None);
          }
          // A packet cut short ends its track, on its own page.
          *step = PacketStep::Ended;
          self.streams[track].pages.seal_last().map_err(|_| Cut)?;
          self.note_end(track);
          return Ok(Some((track, Handed::Held)));
        }
        PacketStep::Ended => return Ok(None),
      }
    }
  }

  /// Ends the open track whose last packet ended first, a page at a
  /// time, and answers each page's track, or `None` once every track has
  /// ended.
  fn next_last(
    &mut self,
    ending: &mut Option<(usize, EndStage)>,
  ) -> Result<Option<(usize, Handed)>, Cut> {
    loop {
      if let Some((track, stage)) = ending {
        if let Some(handed) = self.next_end(*track, stage)? {
          return Ok(Some((*track, handed)));
        }
        *ending = None;
      }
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
      *ending = Some((track, EndStage::Start));
    }
  }

  /// Ends `track` a page at a time: the page held before the packets its
  /// last packet ends on one page with, where they leave apart from it;
  /// the page held, where its last packet leaves apart from the last
  /// page; then the last page.
  fn next_end(&mut self, track: usize, stage: &mut EndStage) -> Result<Option<Handed>, Cut> {
    loop {
      let stream = &mut self.streams[track];
      match stage {
        EndStage::Start => {
          *stage = EndStage::Held;
          if stream.last_pages() == 3 {
            stream.pages.seal_before_last().map_err(|_| Cut)?;
            return Ok(Some(Handed::Held));
          }
        }
        EndStage::Held => {
          *stage = EndStage::Last;
          if stream.last_pages() == 2 {
            stream.pages.seal_held().map_err(|_| Cut)?;
            return Ok(Some(Handed::Held));
          }
        }
        EndStage::Last => {
          *stage = EndStage::Done;
          stream.pages.seal_last().map_err(|_| Cut)?;
          self.note_end(track);
          return Ok(Some(Handed::Held));
        }
        EndStage::Done => return Ok(None),
      }
    }
  }

  /// Whether `track`'s page held has gone without a packet after it for
  /// as long as a page spans, by a packet that begins `at` nanoseconds
  /// into the stream: since its last packet's end — or of video, whose
  /// last frame stays, since the frame before it began, no later than the
  /// end of what leaves.
  fn stalls(&self, track: usize, at: Instant) -> bool {
    let stream = &self.streams[track];
    let since = if stream.timeline.is_video() {
      stream.previous_start
    } else {
      stream.end
    };
    !stream.pages.is_ended()
      && stream.pages.holds()
      && since.is_some_and(|time| stream.rate.instant(time).spans_to(self.hold_nanos, &at))
  }

  /// Hands out what `track`'s page held may leave without the packets
  /// after it: all of it, or — of video, whose frame after a gap shares a
  /// page with the frame before it — all but its last packet and those it
  /// ends on one page with. Answers whether a page was.
  fn release(&mut self, track: usize) -> Result<bool, Cut> {
    let stream = &mut self.streams[track];
    if stream.timeline.is_video() {
      let released = stream.pages.seal_before_last().map_err(|_| Cut)?;
      if released {
        // The frames carried begin the next page, and its span.
        stream.page_start = stream.chain_start;
      }
      Ok(released)
    } else {
      stream.pages.seal_held().map_err(|_| Cut)
    }
  }

  /// The track the `nth` first page is of: every Theora track's, in the
  /// table's order, and then every other track's (see [the module](self),
  /// on the order of the pages).
  fn track_at(&self, nth: usize) -> usize {
    let theora = |stream: &Stream| matches!(stream.timeline, Timeline::Theora(_));
    let first = self
      .streams
      .iter()
      .enumerate()
      .filter(|(_, stream)| theora(stream));
    let rest = self
      .streams
      .iter()
      .enumerate()
      .filter(|(_, stream)| !theora(stream));
    first.chain(rest).nth(nth).map_or(nth, |(track, _)| track)
  }

  /// The stream a reader reads `track` as: the place of its first page
  /// among the streams' first pages, which is the table's place but
  /// where a Theora track's first page is put first (see [the
  /// module](self), on the order of the pages).
  pub fn reader_index(&self, track: usize) -> Option<usize> {
    let theora = |stream: &Stream| matches!(stream.timeline, Timeline::Theora(_));
    let own = theora(self.streams.get(track)?);
    // In one pass: the tracks of its kind before it, and every Theora
    // track, which comes before a track of another kind.
    let (mut before, mut theoras) = (0, 0);
    for (nth, stream) in self.streams.iter().enumerate() {
      let is = theora(stream);
      theoras += usize::from(is);
      before += usize::from(nth < track && is == own);
    }
    Some(if own { before } else { theoras + before })
  }
}

/// How far a track's end has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndStage {
  /// The page held before the packets the last ends on one page with is
  /// to leave, where they leave apart from it.
  Start,
  /// The page held is to leave, where the last packet leaves apart.
  Held,
  /// The last page is to leave.
  Last,
  /// The track has ended.
  Done,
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
      .map_err(|_| CommentRefusal::TooLong { bytes: len })?;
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
        headers[0] = self.put(&info.first_packet(FLAC_HEADERS_AFTER));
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
    step: PacketStep,
    /// Where the packet begins.
    at: Instant,
    /// Whether the track ends with it.
    ends: bool,
  },
  /// One track's last pages.
  End { track: usize, stage: EndStage },
  /// The open tracks' last pages, and the track being ended.
  Finish(Option<(usize, EndStage)>),
  /// Nothing more.
  Done,
}

/// How far a packet's call has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PacketStep {
  /// The other tracks' pages held too long, from this track on, leave
  /// first ([`Muxer::stalls`]).
  Release(usize),
  /// The packet is laid.
  Lay,
  /// The track's last page has left after it.
  Ended,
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
    let muxer = &mut *self.muxer;
    let packet: &[u8] = match &self.work {
      Work::Packet { data, .. } => data,
      Work::Headers(cursor) => &muxer.header_bytes[cursor.range.0..cursor.range.1],
      Work::End { .. } | Work::Finish(_) | Work::Done => &[],
    };
    let stream = &mut muxer.streams[track];
    let page = stream.pages.view(handed, packet);
    if let Some(restate) = &mut stream.restate
      && page.is_first()
    {
      restate.hold(muxer.handed, &page);
    }
    muxer.handed += page.len() as u64;
    Some(page)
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
        step,
        at,
        ends,
      } => muxer.next_of_packet(*track, data, laying, step, *at, *ends),
      Work::End { track, stage } => muxer
        .next_end(*track, stage)
        .map(|handed| handed.map(|handed| (*track, handed))),
      Work::Finish(ending) => muxer.next_last(ending),
      Work::Done => return None,
    };
    match handed {
      Ok(Some((track, handed))) => {
        // A header page states zero, before every page of data.
        muxer.timed(track);
        return Some((track, handed));
      }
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
      Work::End { .. } => "end",
      Work::Finish(_) => "finish",
      Work::Done => "done",
    };
    f.debug_struct("Pages")
      .field("work", &work)
      .finish_non_exhaustive()
  }
}
