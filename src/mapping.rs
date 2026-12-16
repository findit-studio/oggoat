//! The mappings: how each codec's packets lie in an Ogg stream.
//!
//! Ogg knows packets and positions, and nothing of what they mean
//! (RFC 3533, section 4). A mapping says the rest for one codec: the
//! header packets a stream opens with, which of them end their page, and
//! the granule position of each packet after them. This crate writes five
//! — [`opus`], [`vorbis`], [`flac`], [`theora`] and [`vp8`] — the five
//! FFmpeg's Ogg writer carries beside Speex (`ogg_init`, `oggenc.c`
//! 509–514 in FFmpeg 9.0.1), which the family has dropped.
//!
//! Each mapping is two types. Its **headers** are made of what an encoder
//! hands a muxer — FFmpeg's codec extradata, or for VP8, which has none,
//! the stream's own parameters — judged once, and refused by name where
//! they are not as the mapping reads them ([`HeaderRefusal`]). Its
//! **timeline** is the granule position rule, a state that borrows
//! nothing: a packet and the timeline before it give the packet's position
//! and the timeline after it, or a refusal by name ([`PacketRefusal`]),
//! and nothing is changed until the caller keeps the new one.
//!
//! # What a packet states
//!
//! A packet states where it lies in time as an encoder states it
//! ([`Packet`]): its presentation time and, where the caller has one, its
//! duration, in ticks of the stream's own clock ([`TickRate`]) — **48 kHz
//! for Opus, whatever rate the encoder was fed**, the sample rate for
//! Vorbis and FLAC, the frame rate for Theora and VP8. The clock is the
//! stream's and never the caller's: a caller whose packets count another
//! one — an encoder's time base, a container's — converts before it
//! writes, and a packet in the wrong clock is refused by name, at the
//! first one where its own bytes show it.
//!
//! What a packet's own bytes say is read from the packet, never taken on
//! the caller's word:
//!
//! - **how many samples an audio packet holds** — an Opus packet's first
//!   bytes (`opus::packet_samples`), a FLAC frame's header, a Vorbis
//!   packet's mode and the block sizes of the setup header
//!   ([`vorbis::Headers::block_size`]). A
//!   stated duration is held to them ([`PacketRefusal::DurationDisagrees`]),
//!   and a packet that states none ([`Packet::without_duration`]) lasts
//!   what it holds: a position is never made of a duration the caller did
//!   not have;
//! - **whether a video packet is a key frame, and whether it is shown**:
//!   the granule position says it to every reader, and a position that
//!   says it of a frame that is not one breaks their seeking.
//!
//! An audio stream's times are held to its samples, too: each packet is
//! presented where the one before it ended ([`PacketRefusal::Gap`],
//! [`PacketRefusal::Overlap`]), and only a stream's last packet ends
//! before its samples do ([`PacketRefusal::AfterCut`]). A page's position
//! counts the samples of the packets it completes and nothing else, so a
//! time that disagrees with them has no position to be written at.
//!
//! # The rules, mapping by mapping
//!
//! | mapping | headers, and where they lie | a packet's position | its page |
//! |---|---|---|---|
//! | [`opus`] | `OpusHead` alone on the first page; `OpusTags` from the second, ending its page (RFC 7845, section 3) | the samples at 48 kHz through its end, the pre-skip among them: the position before it and the samples its own first byte states, the first packet's as stated, a last packet's cut short as stated (section 4) | shared |
//! | [`vorbis`] | the identification header alone on the first page; the comment and setup headers from the second, the setup ending its page (the Vorbis I specification, appendix A.2) | the samples through its end: the position before it and a quarter of its block and of the block before it, the first packet's as stated, a last packet's cut short as stated | shared |
//! | [`flac`] | `0x7F FLAC`, the mapping's version, the count of the headers after it, `fLaC` and the STREAMINFO block, alone on the first page; the comment block from the second, the last block, ending its page (RFC 9639, section 10.1) | the samples through its end: the position before it and the block size its frame header states | shared |
//! | [`theora`] | the identification header alone on the first page; the comment and setup headers from the second, the setup ending its page (the Theora specification, appendix A.2) | its key frame's count above the stream's shift, the frames since below it (appendix A.2.3) | a key frame alone; a frame after a gap ending on the page of the frame before it |
//! | [`vp8`] | `OVP80` and the stream's dimensions and rates alone on the first page; the comment from the second, ending its page | the frames through its end above bit 32 — an invisible frame's those through the end of the frame shown after it — at bit 30 three on a frame shown and on an invisible one the invisible frames before it since the last shown, 0 to 3, as FFmpeg's writer counts them, the frames since the key frame at bit 3 | a key frame alone; a frame after a gap, or after an invisible frame its run's second or later, ending on the page of the frame before it |
//!
//! The comment header is this crate's own in every mapping, made of the
//! caller's [`Comment`](crate::comment::Comment) behind the mapping's
//! prefix: the comment an encoder left in its extradata, Vorbis's and
//! Theora's, is not written, as FFmpeg's writer does not write it
//! (`ogg_init`, `oggenc.c` 582–604).

use crate::page::{GranulePosition, PACKET_BYTES_MAX, Placement, SEGMENT_BYTES, SEGMENTS_MAX};

pub mod flac;
pub mod opus;
pub mod theora;
pub mod vorbis;
pub mod vp8;

/// A packet as an encoder hands it over: its bytes, and where it lies in
/// time, in ticks of its stream's clock ([`TickRate`]).
///
/// # The clock is the stream's
///
/// The ticks are those of the track's own clock
/// ([`Codec::tick_rate`](crate::mux::Codec::tick_rate)), and the caller
/// converts to them: **an Opus packet's times count 1/48000 of a second,
/// whatever rate its encoder was fed** — an encoder fed 24 kHz states its
/// times in 1/24000, and they are doubled before they are written — and a
/// Vorbis or FLAC packet's count samples, a Theora or VP8 packet's
/// frames. Times in another clock are not rescaled here: they disagree
/// with the samples the packets hold, and are refused by name
/// ([`PacketRefusal::DurationDisagrees`], [`PacketRefusal::OpusLateCut`],
/// [`PacketRefusal::Gap`], [`PacketRefusal::Overlap`]).
///
/// The conversion is the caller's, made with its own clocks: mediaio's
/// (`mediaio::time::Timebase::checked_rescale_with`, of the `mediatime`
/// crate) makes it exactly. Each end of a packet is rescaled on its own —
/// its time, and its time and duration — and the duration is their
/// difference, so that packets that meet in the source's clock meet in
/// the stream's under any rounding; a duration unknown stays unknown; an
/// instant the stream's clock cannot count, or one past an `i64` in it,
/// is the rescale's to name. The laws of `tests/clock.rs` hold that
/// conversion over clocks of other rates and of other fractions, a time
/// before zero, a time between two ticks and one past an `i64`, and
/// `tests/readers.rs` holds libopus's packets at 24 kHz, so converted, to
/// FFmpeg's reading of them.
///
/// # The duration is stated, or it is not
///
/// A caller that has the packet's duration states it ([`Self::new`]),
/// and it is held to what the packet's own bytes say. A caller that has
/// none says so ([`Self::without_duration`]) — never a duration of zero,
/// which states that the packet is cut to nothing — and the packet lasts
/// what its mapping reads from it: the samples an audio packet holds, a
/// tick for a frame of video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
  data: &'a [u8],
  pts: i64,
  duration: Option<u64>,
}

impl<'a> Packet<'a> {
  /// The packet of `data`, presented at `pts` for `duration`, both in
  /// ticks of the stream's clock.
  pub const fn new(data: &'a [u8], pts: i64, duration: u64) -> Self {
    Self {
      data,
      pts,
      duration: Some(duration),
    }
  }

  /// The packet of `data`, presented at `pts` ticks of the stream's
  /// clock, its duration not known to the caller: its mapping reads it
  /// from the packet — the samples an Opus, Vorbis or FLAC packet holds,
  /// one tick for a Theora or VP8 frame.
  pub const fn without_duration(data: &'a [u8], pts: i64) -> Self {
    Self {
      data,
      pts,
      duration: None,
    }
  }

  /// The packet's bytes.
  pub const fn data(&self) -> &'a [u8] {
    self.data
  }

  /// The presentation time, in ticks.
  pub const fn pts(&self) -> i64 {
    self.pts
  }

  /// The duration the caller stated, in ticks, or `None` where it stated
  /// none.
  pub const fn duration(&self) -> Option<u64> {
    self.duration
  }

  /// Where the packet's stated times end, in ticks: its presentation time
  /// and its duration, or `None` where it states no duration, or 64 bits
  /// do not hold their sum.
  pub const fn end(&self) -> Option<i64> {
    match self.duration {
      Some(duration) => end_of(self.pts, duration),
      None => None,
    }
  }
}

/// `pts` and `duration` ticks after it, or `None` where 64 bits do not
/// hold the sum.
pub(crate) const fn end_of(pts: i64, duration: u64) -> Option<i64> {
  if duration > i64::MAX as u64 {
    return None;
  }
  pts.checked_add(duration as i64)
}

/// A stream's clock: the ticks in a second, as a fraction. A [`Packet`]'s
/// times count them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickRate {
  /// The ticks in `seconds` seconds.
  pub ticks: u32,
  /// The seconds `ticks` ticks take.
  pub seconds: u32,
}

impl TickRate {
  /// `ticks` ticks every `seconds` seconds.
  pub(crate) const fn new(ticks: u32, seconds: u32) -> Self {
    Self { ticks, seconds }
  }

  /// Whether the ticks from `start` to `end` last `nanos` nanoseconds or
  /// longer: whether a page that opens at one and ends at the other spans
  /// a page duration.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) const fn spans(&self, start: i64, end: i64, nanos: u128) -> bool {
    // (end − start) · seconds · 10⁹ ≥ nanos · ticks, exactly. The left is
    // below 2⁶⁴ · 2³² · 2³⁰ in magnitude, within 127 bits; the right is
    // whatever the product is, and where it passes what the left can be —
    // 128 bits, or the 127 of the signed — the span falls short of it.
    let span = (end as i128 - start as i128) * (self.seconds as i128) * 1_000_000_000;
    match nanos.checked_mul(self.ticks as u128) {
      Some(asked) if asked <= i128::MAX as u128 => span >= asked as i128,
      _ => false,
    }
  }

  /// `ticks` ticks, exactly, as nanoseconds and a part of one. The
  /// product is below 2⁶³ · 2³² · 2³⁰, within 127 bits.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) const fn instant(&self, ticks: i64) -> Instant {
    let product = (ticks as i128) * (self.seconds as i128) * 1_000_000_000;
    let per = self.ticks as i128;
    Instant {
      nanos: product.div_euclid(per),
      rest: product.rem_euclid(per) as u64,
      per: self.ticks as u64,
    }
  }

  /// Whether `left` ticks of this clock end before `right` ticks of
  /// `other`'s.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) const fn precedes(&self, left: i64, other: &Self, right: i64) -> bool {
    // left · seconds / ticks < right · other.seconds / other.ticks, the
    // rates positive: each product is within 128 bits.
    (left as i128) * (self.seconds as i128) * (other.ticks as i128)
      < (right as i128) * (other.seconds as i128) * (self.ticks as i128)
  }
}

/// A time, exactly: whole nanoseconds, rounded down, and `rest` of `per`
/// parts of the next — of a clock of `per` ticks in some seconds, which
/// no nanosecond need divide.
#[cfg(any(feature = "alloc", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Instant {
  nanos: i128,
  /// Below `per`.
  rest: u64,
  per: u64,
}

#[cfg(any(feature = "alloc", test))]
impl Instant {
  /// Whether this instant, `span` nanoseconds on, is `other` or before
  /// it: whether `other` is that long after it, or longer.
  pub(crate) const fn spans_to(&self, span: i128, other: &Self) -> bool {
    // The whole nanoseconds decide, but where they are the same; then
    // the parts, rest / per ≤ other.rest / other.per, each product
    // below 2³² · 2³².
    let whole = self.nanos.saturating_add(span);
    whole < other.nanos
      || whole == other.nanos
        && (self.rest as u128) * (other.per as u128) <= (other.rest as u128) * (self.per as u128)
  }

  /// The later of the two.
  pub(crate) const fn max(self, other: Self) -> Self {
    if self.spans_to(0, &other) {
      other
    } else {
      self
    }
  }
}

/// Holds a frame rate to the terms FFmpeg's reader keeps
/// ([`HeaderRefusal::FrameRateTooLarge`]).
const fn frame_rate(numerator: u32, denominator: u32) -> Result<(), HeaderRefusal> {
  if numerator > i32::MAX as u32 || denominator > i32::MAX as u32 {
    return Err(HeaderRefusal::FrameRateTooLarge {
      numerator,
      denominator,
    });
  }
  Ok(())
}

/// Where a mapping's rule puts a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
  /// The packet's granule position.
  pub position: GranulePosition,
  /// Where it may lie among its neighbours.
  pub placement: Placement,
  /// Where it begins, in ticks of the stream's clock: its presentation
  /// time — or, whatever time it stated, of a frame that is never shown
  /// the end of the frame shown before it, and of a Vorbis packet that
  /// ends where its blocks end it the end of the packet before it
  /// ([`vorbis`](self::vorbis#the-position)).
  pub start: i64,
  /// Where it ends, in ticks of the stream's clock, as the rule has it:
  /// the duration is the one the packet's bytes state, where the caller
  /// stated none.
  pub end: i64,
  /// Whether the stream ends with it: an Opus or Vorbis packet cut short,
  /// after which no packet is taken, and whose page a reader cuts at its
  /// end only where that page is the stream's last.
  pub ends: bool,
}

/// A refusal of a stream's headers: they are not laid out as the mapping
/// reads them, or state what its packets cannot hold — each variant names
/// which. Nothing was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum HeaderRefusal {
  /// Opus: the extradata is shorter than an `OpusHead`, or than the
  /// channel mapping table its family and channel count need (RFC 7845,
  /// section 5.1).
  #[error("the OpusHead is {bytes} bytes, and needs {needed}")]
  OpusHeadTooShort {
    /// The extradata's bytes.
    bytes: usize,
    /// The bytes its own fields need.
    needed: usize,
  },
  /// Opus: the header is longer than its fields. RFC 7845 leaves room
  /// after them to a later version alone (section 5.1): the mapping table
  /// is omitted under family 0, and a reader of version 1 may treat more
  /// as invalid — opusfile does.
  #[error("an OpusHead is {bytes} bytes, and its fields {fields}")]
  OpusHeadTooLong {
    /// The extradata's bytes.
    bytes: usize,
    /// The bytes its fields take: 19, and the mapping table's where the
    /// family has one.
    fields: usize,
  },
  /// Opus: the extradata does not open with `OpusHead`.
  #[error("the Opus extradata does not open with `OpusHead`")]
  OpusHeadSignature,
  /// Opus: the header's version is past 1, the one RFC 7845 defines
  /// (section 5.1, field 2). A reader takes a later version of the same
  /// high four bits for a version 1 of more bytes, which states nothing
  /// this crate could hold its streams to; no encoder makes one.
  #[error("an OpusHead of version {version}, where there is none past 1")]
  OpusHeadVersion {
    /// The version byte.
    version: u8,
  },
  /// Opus: the header's channel mapping family is not 0, 1, 2 or 255, the
  /// four FFmpeg's decoder decodes (see
  /// [`opus`](self::opus#the-channel-mapping-families)). What its table
  /// holds is the family's own, and is not read.
  #[error("an OpusHead of mapping family {family}: 0, 1, 2 and 255 are written")]
  OpusFamily {
    /// The mapping family.
    family: u8,
  },
  /// Opus: no channel; more than two under mapping family 0, more than
  /// eight under family 1, or under family 2 a count other than (1 + n)²
  /// or two more, n up to 14 (RFC 8486, section 3.1); no stream, more
  /// coupled streams than streams, or more than 255 of the two; or a
  /// channel mapped to a stream the table does not have.
  #[error("the OpusHead's channel mapping is not one RFC 7845 allows")]
  OpusChannelMapping,
  /// Vorbis or Theora: the extradata is not three packets as Xiph laces
  /// them — a count of two, the first two lengths, the packets — nor
  /// three behind 16-bit lengths and nothing after them.
  #[error("the extradata is not three header packets")]
  XiphHeaders,
  /// Vorbis: the first packet is not an identification header — 30 bytes
  /// opening `\x01vorbis`, version 0, a channel, a sample rate, two block
  /// sizes from 64 to 8192 samples, the first no greater than the second,
  /// its framing bit set (the Vorbis I specification, 4.2.2) — or not one
  /// FFmpeg's reader opens the stream of: a sample rate past 2³¹ − 1,
  /// which it reads as none, or bits set beside the framing bit
  /// (`vorbis_parse_header`, `oggparsevorbis.c` in FFmpeg 9.0.1).
  #[error("the Vorbis identification header is not one a reader opens")]
  VorbisIdentification,
  /// Vorbis: the third packet does not open `\x05vorbis`, or does not
  /// read through to its modes as the specification lays a setup header
  /// out — its codebooks, floors, residues, mappings and modes, and the
  /// framing bit after them (4.2.4): this crate could not tell the block a
  /// packet is of. Or FFmpeg's reader, which looks for the modes from the
  /// header's end, finds others than it states: of sixty-four modes, with
  /// a bit set behind the framing bit, or where the parts before the modes
  /// pass for more of them (`parse_setup_header`,
  /// `libavcodec/vorbis_parser.c` in FFmpeg 9.0.1). One that does read
  /// through is held to no more: what its parts state of each other is the
  /// decoder's to judge.
  #[error(
    "the Vorbis setup header does not read through to its modes, or not to the ones FFmpeg's reader finds"
  )]
  VorbisSetup,
  /// FLAC: the extradata is not a STREAMINFO block of 34 bytes, bare or
  /// behind `fLaC` and its block header, or is one no stream has: of no
  /// sample rate, of samples of fewer than 4 bits, or of blocks of fewer
  /// than 16 samples or of more at least than at most (RFC 9639, section
  /// 8.2).
  #[error("the FLAC extradata is not a STREAMINFO block")]
  FlacStreamInfo,
  /// A track's header packets, its comment among them, are together past
  /// the most bytes a packet has ([`PageRefusal::PacketTooLong`]).
  ///
  /// [`PageRefusal::PacketTooLong`]: crate::page::PageRefusal::PacketTooLong
  #[error("header packets of {bytes} bytes are past {PACKET_BYTES_MAX}")]
  TooLong {
    /// Their bytes.
    bytes: usize,
  },
  /// FLAC: the comment is past the 24 bits a metadata block's length has.
  #[error("a FLAC comment block of {bytes} bytes is past its 24-bit length")]
  FlacCommentTooLong {
    /// The comment's bytes.
    bytes: usize,
  },
  /// FLAC: a number of samples restated past the 36 bits a STREAMINFO
  /// block states it in ([`flac::StreamInfo::with_total_samples`]).
  #[error("{total} samples are past the 36 bits a FLAC STREAMINFO block states them in")]
  FlacTotalTooLarge {
    /// The samples restated.
    total: u64,
  },
  /// Theora or VP8: a frame rate of a term past 2³¹ − 1. FFmpeg's reader
  /// keeps a stream's clock in signed 32-bit terms
  /// (`avpriv_set_pts_info`): it would read another clock than the one
  /// stated — of Theora one of 25 frames a second (`theora_header`,
  /// `oggparsetheora.c` 94–101 in FFmpeg 9.0.1), of VP8, where the terms
  /// do not reduce within them, the nearest it holds — and the frames at
  /// other times. A rate that reduces within them is the caller's to
  /// reduce.
  #[error(
    "a frame rate of {numerator}/{denominator}: FFmpeg's reader keeps its terms in signed 32 bits"
  )]
  FrameRateTooLarge {
    /// The frames.
    numerator: u32,
    /// The seconds they take.
    denominator: u32,
  },
  /// Theora: the first packet is not an identification header — 42 bytes
  /// opening `\x80theora`, version 3.2, a picture within its frame, a
  /// frame rate, no reserved pixel format, and its reserved bits zero (the
  /// Theora specification, 6.2) — or states a picture FFmpeg reads as of
  /// another size: one 16 pixels or more short of its frame either way,
  /// which its demuxer takes for the frame (`theora_header`,
  /// `oggparsetheora.c` 83–91 in FFmpeg 9.0.1), one of fewer than 18
  /// pixels across, which its decoder does not open
  /// (`theora_decode_header`, `vp3.c` 2873–2885), or a frame past the size
  /// it takes.
  #[error("the Theora identification header is not one a reader opens")]
  TheoraIdentification,
  /// Theora: a header packet — the setup header, or the comment header
  /// the track's comment makes — past 65 535 bytes. The format holds it,
  /// and FFmpeg's reader does not: it hands its decoder the headers each
  /// behind a 16-bit length (`theora_header`,
  /// `libavformat/oggparsetheora.c` 131–142 in FFmpeg 9.0.1), and decodes
  /// every picture of such a stream wrong, saying only "Invalid
  /// extradata!".
  #[error(
    "a Theora header packet of {bytes} bytes: FFmpeg's reader keeps a header's length in 16 bits"
  )]
  TheoraHeaderTooLong {
    /// The packet's bytes.
    bytes: usize,
  },
  /// Theora: the third packet does not open `\x82theora`.
  #[error("the Theora setup header does not open `\\x82theora`")]
  TheoraSetup,
  /// VP8: a width or a height of zero, or a picture past the size FFmpeg
  /// takes, 2³¹ bytes at 8 a pixel and 128 pixels more each way
  /// (`av_image_check_size2`): its reader hands back the size the frames
  /// state in its place.
  #[error("a VP8 stream of {width}x{height} is of no size FFmpeg's reader takes")]
  Vp8Dimensions {
    /// The width.
    width: u16,
    /// The height.
    height: u16,
  },
  /// VP8: a frame rate of a zero numerator or denominator.
  #[error("a VP8 frame rate of {numerator}/{denominator} counts no frame")]
  Vp8FrameRate {
    /// The numerator.
    numerator: u32,
    /// The denominator.
    denominator: u32,
  },
  /// VP8: an aspect ratio past the 24 bits each of its terms has.
  #[error("a VP8 aspect ratio of {numerator}:{denominator} is past its 24-bit fields")]
  Vp8AspectRatio {
    /// The numerator.
    numerator: u32,
    /// The denominator.
    denominator: u32,
  },
  /// VP8: an aspect ratio of a numerator other than zero over a
  /// denominator of zero, which states no ratio. FFmpeg's reader takes it
  /// for a ratio not known, as it takes `0:1`, the one a numerator of zero
  /// states ([`vp8::Header::with_aspect_ratio`]): the numerator is lost.
  #[error(
    "a VP8 aspect ratio of {numerator}:0 states no ratio: FFmpeg's reader takes it for one not known"
  )]
  Vp8AspectOverZero {
    /// The numerator.
    numerator: u32,
  },
}

/// A refusal of a packet by its mapping's rule: the stream's positions
/// could not state it. The timeline is as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PacketRefusal {
  /// The packet's times are not a position: its presentation time and
  /// duration pass 64 bits, or lie before the stream's zero, or past the
  /// greatest position a page is given: 2⁶² ticks, past which FFmpeg's
  /// reader hands back no packet of an Opus stream
  /// (`oggparseopus.c` 143–146 in FFmpeg 9.0.1), and past 2⁶³ − 2⁴⁹ the
  /// packets of a Vorbis stream at other times (`RELATIVE_TS_BASE`,
  /// `avformat_internal.h` 105).
  #[error("a packet at {pts} for {duration} ticks lies at no granule position")]
  Unrepresentable {
    /// The presentation time.
    pts: i64,
    /// The duration: the one stated, or the one the packet's bytes state
    /// where the caller stated none.
    duration: u64,
  },
  /// Theora or VP8: the frame is presented before the frame shown
  /// before it.
  #[error("a frame is presented at {offered} ticks, before the last one's {last}")]
  TimeWentBack {
    /// Where the last frame shown is presented.
    last: i64,
    /// Where this one is.
    offered: i64,
  },
  /// Opus, Vorbis or FLAC: the packet states a duration its own bytes
  /// contradict.
  ///
  /// - It states **more** ticks than the samples it holds: a position
  ///   grows by the samples of the packets completed, and by nothing
  ///   else.
  /// - A FLAC frame states **another** duration than its header's block
  ///   size: a frame is never cut short, its last block is coded short.
  ///
  /// Fewer ticks than samples are a packet cut short, a stream's last
  /// ([`Self::AfterCut`], [`Self::OpusLateCut`]). Where a stream's first
  /// packet is refused so, by a ratio every packet after it would be, the
  /// times are in another clock than the stream's ([`Packet`]): an Opus
  /// packet's count 1/48000 of a second.
  #[error("a packet states a duration of {stated} ticks, and holds {samples} samples")]
  DurationDisagrees {
    /// The duration stated, in ticks.
    stated: u64,
    /// The samples the packet's own bytes state.
    samples: u64,
  },
  /// Opus, Vorbis or FLAC: the packet is presented later than the one
  /// before it ended. A page's position grows by the samples of the
  /// packets it completes, and by nothing else (RFC 7845, section 4): a
  /// gap in the times has no position, and is the caller's to fill — with
  /// packets of silence, or of concealment (section 4.1) — or to close by
  /// restating the times. A Vorbis packet that states a later start and
  /// ends where its blocks end it leaves no gap, and is taken
  /// ([`vorbis`](self::vorbis#the-position)).
  #[error("a packet is presented at {offered} ticks: the one before it ended at {expected}")]
  Gap {
    /// Where the last packet ended, in ticks.
    expected: i64,
    /// Where this one is presented.
    offered: i64,
  },
  /// Opus, Vorbis or FLAC: the packet is presented before the one before
  /// it ended: its samples would be counted twice.
  #[error("a packet is presented at {offered} ticks, before the last one ended at {expected}")]
  Overlap {
    /// Where the last packet ended, in ticks.
    expected: i64,
    /// Where this one is presented.
    offered: i64,
  },
  /// Opus or Vorbis: a packet after one that stated fewer ticks than the
  /// samples it held. Only a stream's last packet is cut short (RFC 7845,
  /// section 4.4): the one before this stated itself the last. The two
  /// counts are that packet's — where they differ by the ratio of two
  /// clocks, its times were in the wrong one ([`Packet`]).
  #[error(
    "a packet follows one that stated {stated} ticks of the {samples} samples it held: only a stream's last is cut short"
  )]
  AfterCut {
    /// The duration the packet cut short stated, in ticks.
    stated: u64,
    /// The samples it held.
    samples: u64,
  },
  /// Opus: the packet is empty, states a count of no frame or of more
  /// than its bytes could hold, or runs past 120 ms (RFC 6716, section
  /// 3.2; RFC 7845, section 3).
  #[error("the Opus packet's first bytes state no duration a decoder takes")]
  OpusPacket,
  /// Opus: the packet is cut short — the stream's last — and the stream
  /// ends with fewer samples than its header's pre-skip, which a player
  /// drops from the start: more to skip than the stream holds. A reader
  /// must treat such a stream as invalid (RFC 7845, section 4.5), and
  /// opusfile does.
  #[error(
    "an Opus stream would end after {samples} samples, fewer than its pre-skip of {pre_skip}"
  )]
  OpusBelowPreSkip {
    /// The samples from the stream's start through the packet's end.
    samples: u64,
    /// The pre-skip the stream's header states.
    pre_skip: u16,
  },
  /// Opus: the stream's first packet states fewer ticks than it holds
  /// samples, and begins past zero. Either its times are in a clock other
  /// than 48 kHz — an encoder fed 24 kHz states 480 ticks of a packet of
  /// 960 samples, and half the pre-skip — or the stream begins late and
  /// opens on a packet cut short, which no page can state: a reader takes
  /// a first page that states less than it holds for a stream that begins
  /// at zero and is cut at its end (RFC 7845, section 4.5). With a whole
  /// packet before it, a cut has a page of its own to be stated on.
  #[error(
    "an Opus stream's first packet states {stated} ticks of the {samples} samples it holds, and begins at {begin} samples, not at zero: times in a clock other than 48 kHz, or a late stream that opens on a cut packet"
  )]
  OpusLateCut {
    /// The position the packet begins at, the pre-skip in it.
    begin: u64,
    /// The duration stated, in ticks.
    stated: u64,
    /// The samples the packet's own bytes state.
    samples: u64,
  },
  /// Vorbis: the packet is empty, its first bit says it is a header, or
  /// it states a mode the setup header does not have: a decoder passes
  /// over it, and its samples are none (the Vorbis I specification,
  /// 4.3.1).
  #[error("the Vorbis packet is not an audio packet of the stream's modes")]
  VorbisNotAudio,
  /// FLAC: the packet does not open with a frame's header — its sync
  /// code, `0xFFF8` or `0xFFF9`, a block size, a
  /// sample rate, a channel assignment and a bit depth that are not
  /// reserved, its coded number, the header's own checksum, and behind it
  /// a subframe of a type that is not reserved (RFC 9639, sections 9.1 and
  /// 9.2.1): each packet after the headers is one frame (section 10.1).
  /// The packet of no bytes FFmpeg's encoder ends with, which carries its
  /// last STREAMINFO beside it, is refused so: a stream that is not
  /// seekable has no place to put it.
  #[error("the FLAC packet does not open with a frame's header")]
  FlacNotAFrame,
  /// FLAC: the frame is a valid one, whose number is coded in seven bytes:
  /// its first sample's, past 31 bits, in a stream of blocks of sizes of
  /// their own (RFC 9639, section 9.1.5) — past twelve hours at 48 kHz.
  /// libFLAC decodes it. FFmpeg's reader reads no number of seven bytes
  /// (`GET_UTF8`, `libavutil/common.h` in FFmpeg 9.0.1) and so no header
  /// of the frame: it decodes no such frame, and hands its packet over with
  /// the duration of the last frame it read a header of, another's where
  /// the block size changes.
  ///
  /// The refusal leaves the timeline as it was. A recording that long is
  /// written of blocks of one size, whose frames number themselves and
  /// stay within six bytes, or as a new stream.
  #[error(
    "a valid FLAC frame codes that it begins at sample {coded}, in seven bytes, a number FFmpeg's reader does not read"
  )]
  FlacNumberUnread {
    /// The sample the frame begins at, by the number it codes.
    coded: u64,
  },
  /// FLAC: the packet holds a second frame behind the first, and each
  /// packet after the headers is one frame (RFC 9639, section 10.1).
  /// libavformat's reader of FLAC's own files hands over such a packet
  /// where its parser does not read the second frame's header: at the first
  /// frame whose number takes seven bytes ([`Self::FlacNumberUnread`]),
  /// with every frame after it. The packet states the first frame's
  /// duration, and a reader would count and FFmpeg play that one alone.
  ///
  /// The refusal leaves the timeline as it was. The packet is not taken
  /// apart: the bytes before [`at`](Self::FlacSecondFrame::at) are the
  /// first frame, which is taken as a packet of its own (see
  /// [`flac`](self::flac#one-frame-a-packet), on how the second is known).
  /// The test is not certain: PCM chosen for the purpose, kept verbatim,
  /// can make a frame that FFmpeg decodes as one be refused as two.
  #[error(
    "the FLAC packet holds a second frame, from byte {at}, which codes that it begins at sample {coded}: a packet is one frame"
  )]
  FlacSecondFrame {
    /// The byte of the packet the second frame begins at.
    at: usize,
    /// The sample it begins at, by the number it codes.
    coded: u64,
  },
  /// FLAC: the frame's header states another sample rate, channel count
  /// or bit depth than the stream's STREAMINFO, or a block past the
  /// greatest it states (RFC 9639, section 8.2): the frame is another
  /// stream's. FFmpeg's decoder decodes no frame of another depth or of a
  /// larger block.
  #[error(
    "the FLAC frame states another sample rate, channel count or bit depth than the stream's STREAMINFO, or a block past its greatest"
  )]
  FlacOtherStream,
  /// FLAC: the frame's own header states that it begins at another sample
  /// than the one the frame before it ended at, by the number each codes
  /// (RFC 9639, section 9.1.5): a frame was left out, written twice or
  /// moved, or the one before it was a short one in a stream of blocks of
  /// one size, which only the last is. libFLAC puts silence where the
  /// number jumps, and reads other samples than the pages state (see
  /// [`flac`](self::flac#the-number-a-frame-codes)).
  ///
  /// The refusal leaves the timeline as it was. The frames of another
  /// encoding — one spliced on, or one edited — are numbered in their
  /// headers by their encoder: they are encoded again, or restated with
  /// numbers that follow, or written as a stream of their own.
  #[error(
    "a FLAC frame's header states that it begins at sample {coded}, after one that ended at {expected}: libFLAC would put silence between them"
  )]
  FlacNumber {
    /// The sample the frame before it ended at, by the number it coded.
    expected: u64,
    /// The sample this one begins at, by the number it codes.
    coded: u64,
  },
  /// Theora: the packet's first bit says it is a header.
  #[error("the Theora packet is a header, not a frame")]
  TheoraNotAFrame,
  /// Theora or VP8: the stream's first frame is not a key frame, so that
  /// no position says where its key frame is.
  #[error("the stream's first frame is not a key frame")]
  StartsOnInterFrame,
  /// Theora or VP8: the frame is further from its key frame than the
  /// position's field counts — Theora's of the shift its header states,
  /// VP8's of 27 bits.
  #[error("a frame {frames} frames past its key frame: the position counts {most}")]
  KeyFrameDistance {
    /// The frames since the key frame.
    frames: u64,
    /// The most the field counts.
    most: u64,
  },
  /// Theora or VP8: the frame is presented where the one shown before it
  /// is: a position names one frame.
  #[error("a frame is presented at {pts} ticks, as the one before it is")]
  FrameRepeated {
    /// Where both are presented.
    pts: i64,
  },
  /// Theora or VP8: a frame shown states a duration of zero. A frame
  /// shown lasts a tick at least; a caller that does not know how long
  /// says so ([`Packet::without_duration`]) — FFmpeg's zero, which means
  /// that, is a duration not known.
  #[error("a frame shown at {pts} ticks states that it lasts no time")]
  FrameLastsNothing {
    /// The frame's presentation time.
    pts: i64,
  },
  /// Theora or VP8: a frame shown after a gap — more than a tick after
  /// the frame shown before it — where that frame is the stream's first,
  /// or a VP8 frame right after a page whose position FFmpeg's reader
  /// takes for a time of zero. The reader times every packet of such a
  /// page back from its position, as it does the stream's first page,
  /// and the first packet of any other page at the position of the page
  /// before: no layout of the two frames has it read the gap (see
  /// [`theora`](self::theora#the-page)).
  ///
  /// The refusal leaves the timeline as it was, so every frame after this
  /// one lies after the same gap and is refused the same, until a frame
  /// is written at `bridge`, in step with the one before: of Theora, a
  /// packet of no bytes, which repeats the frame before it; of VP8, which
  /// has no frame of no bytes ([`PacketRefusal::Vp8NotAFrame`]), a frame its
  /// encoder makes there. This frame is then taken after it — or, of VP8,
  /// where the frame at `bridge` is itself one a gap cannot follow, the
  /// frame shown right after a page read as zero
  /// ([`vp8`](self::vp8#the-page)) or after a run's second invisible frame
  /// or later ([`PacketRefusal::Vp8GapAfterRun`]), refused once more,
  /// naming the tick after it; a frame written there takes the gap.
  #[error(
    "a frame at {pts} ticks after a gap behind the stream's first frame: FFmpeg's reader would time it a tick after that one; a frame at {bridge} ticks, in step with the one before, is to be written first"
  )]
  GapAfterFirstFrame {
    /// The frame's presentation time.
    pts: i64,
    /// The tick a frame is in step at, and no gap lies before: the tick
    /// after the frame shown before this one — of a VP8 stream that opens
    /// on an invisible key frame and has shown none, the time that one
    /// states.
    bridge: i64,
  },
  /// Theora or VP8: a frame shown after a gap, where the packet before it
  /// is a frame shown after a gap too. FFmpeg's reader reads a gap only
  /// into a packet that its page's position times, after the page's
  /// first: each of the two needs the one before it to open its page
  /// (see [`theora`](self::theora#the-page)).
  ///
  /// The refusal leaves the timeline as it was, so every frame after this
  /// one is refused the same, until a frame is written at `bridge`, in
  /// step with the one before: of Theora, a packet of no bytes, which
  /// repeats the frame before it; of VP8, a frame its encoder makes there.
  /// This frame is then taken after it.
  #[error(
    "a frame at {pts} ticks after a gap, right after another frame after a gap: FFmpeg's reader would time one of them a tick after the frame before it; a frame at {bridge} ticks, in step with the one before, is to be written first"
  )]
  GapAfterGap {
    /// The frame's presentation time.
    pts: i64,
    /// The tick after the frame before this one, which a frame there is
    /// in step with.
    bridge: i64,
  },
  /// Theora or VP8: a frame shown after a gap longer than a page holds
  /// beside the end of the frame before it ([`GAP_FRAME_BYTES_MAX`]).
  /// FFmpeg's reader reads the gap only where the frame ends on the page
  /// the frame before it ends on (see [`theora`](self::theora#the-page)).
  ///
  /// The refusal leaves the timeline as it was. A frame written at
  /// `bridge`, the tick before this one, takes the gap instead and leaves
  /// it none — of Theora, a packet of no bytes, which repeats the frame
  /// before it; of VP8, a frame its encoder makes there — and this frame
  /// is then taken after it, at any length. Of VP8, a frame after the
  /// second invisible frame of a run or later shares its page with more
  /// of the run, and the framing refuses one that does not fit beside
  /// them ([`PageRefusal::JoinTooLarge`]).
  ///
  /// [`PageRefusal::JoinTooLarge`]: crate::page::PageRefusal::JoinTooLarge
  #[error(
    "a frame of {bytes} bytes at {pts} ticks after a gap: it must end on the page of the frame before it, which holds {most} at most beside that one's end; a frame at {bridge} ticks, which takes the gap, is to be written first"
  )]
  GapFrameTooLarge {
    /// The frame's presentation time.
    pts: i64,
    /// Its length.
    bytes: usize,
    /// The longest a frame after a gap can be.
    most: usize,
    /// The tick before this frame's: a frame there takes the gap, and
    /// this one follows it in step.
    bridge: i64,
  },
  /// FLAC: the stream's first frame is presented elsewhere than at zero.
  /// RFC 9639 lets a stream begin later (section 10.1), but FFmpeg's
  /// reader times a FLAC stream's first frame at zero whatever its page
  /// states, and every frame of that page after it from there: it times
  /// no page back from its position (`flac_packet`, `oggparseflac.c`
  /// 84–108), where its Vorbis and Opus readers do. No page of the stream
  /// itself says otherwise to it — FFmpeg's own file of a stream that
  /// begins half a second in is read from zero. A caller begins the track
  /// at zero: with silence before its first frame, or its times moved
  /// to begin there.
  #[error("a FLAC stream's first frame at {pts} ticks: FFmpeg's reader would time it at zero")]
  FlacStartsElsewhere {
    /// The first frame's presentation time.
    pts: i64,
  },
  /// FLAC: a frame that ends past the samples the stream's STREAMINFO
  /// states it holds ([`flac::StreamInfo::total_samples`]). A reader takes
  /// the stream's length from that block — FFmpeg's reader its duration
  /// — and decodes the samples of its frames, and the two would differ;
  /// the block's MD5 of the samples would not be theirs. A block of a
  /// stream whose length is not known states zero, and holds no frame to
  /// it.
  ///
  /// A caller that writes more samples than the block was handed over
  /// with restates it ([`flac::StreamInfo::with_total_samples`]): the
  /// samples it writes, or zero, and the MD5 zeroed — which states that
  /// it is not known (RFC 9639, section 8.2), and which libFLAC does not
  /// check — unless it knows the MD5 of exactly the samples it writes.
  #[error(
    "a FLAC frame ends at {end} samples, past the {total} the stream's STREAMINFO states it holds; restate the block's total, and zero its MD5 unless it is of exactly the samples written"
  )]
  FlacPastTotal {
    /// Where the frame ends.
    end: i64,
    /// The samples the STREAMINFO states.
    total: u64,
  },
  /// Vorbis: a packet of the long block whose window names another block
  /// before it than the packet before it is of (the Vorbis I
  /// specification, 4.3.1). FFmpeg's reader counts the packet's samples by
  /// the block named, and libvorbis by the packet before it.
  #[error("a long Vorbis block after one of {previous} samples names one of {named} before it")]
  VorbisBlockBefore {
    /// The size of the block the packet names, in samples.
    named: u16,
    /// The size of the block before it.
    previous: u16,
  },
  /// Vorbis: a short block right after a long one whose end is the
  /// stream's zero. FFmpeg's reader reads a page's first packet against
  /// the block before it unless the page before states zero, when it
  /// reads it with no block before it, as it does every packet after a
  /// page's first: the short block would be read a block short and late,
  /// on whatever page it lay.
  #[error(
    "a short Vorbis block at {pts} right after a long one that ends at zero: FFmpeg's reader would read it short"
  )]
  VorbisShortBlockAtZero {
    /// The packet's presentation time.
    pts: i64,
  },
  /// VP8: a key frame inside a run of invisible frames — an invisible
  /// one right after another invisible frame, or one shown right after
  /// the second invisible frame of a run or a later one. A key frame
  /// has its page to itself, and a page that ended on either frame would
  /// end on a count at bit 30 that FFmpeg's reader takes no tick from:
  /// the frame read after it would be read a tick late (see
  /// [`vp8`](self::vp8#the-page)). No encoder is known to make one:
  /// libvpx shows every key frame, and makes runs of one.
  #[error(
    "a VP8 key frame at {pts} ticks inside a run of invisible frames: a page would end on the run's second frame or later, which FFmpeg's reader reads a tick late"
  )]
  Vp8KeyInRun {
    /// The frame's stated presentation time.
    pts: i64,
  },
  /// VP8: a frame — invisible, or the frame shown after them — that does
  /// not fit the page of the invisible frames of a run before it, from
  /// the run's second. No page ends on those, which FFmpeg's reader would
  /// read a tick late, so they lie on one page with the frame shown after
  /// them — from the last lacing value of the run's second, where that
  /// one begins on a page before — and a page holds 255 lacing values and
  /// 65,025 bytes (see [`vp8`](self::vp8#the-page)). The run is too long,
  /// or its frames too large, for one page: no layout has the reader read
  /// them at their times, and the encoder shows a frame sooner. No
  /// encoder is known to make one: libvpx makes runs of one.
  #[error(
    "a VP8 frame of {bytes} bytes at {pts} ticks does not fit the page of the run of invisible frames before it, which no page may end on, as FFmpeg's reader would read it a tick late: {most} bytes fit"
  )]
  Vp8RunPastPage {
    /// The frame's stated presentation time.
    pts: i64,
    /// The frame's bytes.
    bytes: usize,
    /// The most that fits: zero where the run leaves the page no lacing
    /// value.
    most: usize,
  },
  /// VP8: a frame shown after a gap, right after a frame shown after the
  /// second invisible frame of a run, or a later one. That frame ends on
  /// the page of the invisible frame before it, which no page may end on,
  /// so it does not begin its page; and FFmpeg's reader reads a gap only
  /// into a frame whose page begins with the frame before it, or with
  /// invisible frames before that one (see [`vp8`](self::vp8#the-page)).
  /// Or one right after a run of three invisible frames or more: the
  /// reader would read the third and those after it at this frame's time,
  /// past the gap.
  ///
  /// The refusal leaves the timeline as it was, so every frame after this
  /// one is refused the same, until a frame its encoder makes is written
  /// at `bridge`, in step with the one before, which begins its page.
  /// This frame is then taken after it.
  #[error(
    "a VP8 frame at {pts} ticks after a gap, right after a run of invisible frames or the frame shown after one: FFmpeg's reader would time one of them wrong; a frame at {bridge} ticks, in step with the one before, is to be written first"
  )]
  Vp8GapAfterRun {
    /// The frame's presentation time.
    pts: i64,
    /// The tick after the frame before this one, which a frame there is
    /// in step with.
    bridge: i64,
  },
  /// VP8: the packet does not open with a frame's tag: three bytes, of a
  /// version of the format from 0 to 3 (RFC 6386, section 9.1). FFmpeg's
  /// reader takes another packet for a key frame where the one before it
  /// was one (`parse`, `libavcodec/vp8_parser.c` 24–43 in FFmpeg 9.0.1).
  #[error("the VP8 packet does not open with a frame's tag")]
  Vp8NotAFrame,
  /// VP8: the frame ends past the 32 bits the position counts frames in.
  #[error("a VP8 frame ends at {end} ticks, past the position's 32 bits")]
  Vp8FrameCount {
    /// Where the frame ends.
    end: i64,
  },
}

/// A refusal of a stream's end by its mapping's rule: the stream as it
/// stands is one a reader must not take. The timeline is as it was, and
/// the stream is open: packets that mend it are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EndRefusal {
  /// Opus: the stream holds fewer samples than its header's pre-skip,
  /// which a player drops from the start: more to skip than the stream
  /// holds. A reader must treat a stream that ends so on its first page
  /// of audio as invalid (RFC 7845, section 4.5), and opusfile refuses
  /// one that ends so on any page.
  #[error("an Opus stream of {samples} samples is shorter than its pre-skip of {pre_skip}")]
  OpusBelowPreSkip {
    /// The samples from the stream's start through its last packet's end.
    samples: u64,
    /// The pre-skip the stream's header states.
    pre_skip: u16,
  },
  /// Opus: the stream holds no packet, and its header states a
  /// pre-skip: more to skip than the stream holds. opusfile reads a
  /// file's first Opus stream (`op_fetch_headers_impl`, `opusfile.c`
  /// 494–506), and where it holds no packet, refuses the file for a
  /// pre-skip other than zero (`op_find_initial_pcm_offset`, 851–858):
  /// the muxer refuses the end of that stream alone, and reports another
  /// Opus stream that ends so ([`Uncarried::NoPackets`]), which opusfile
  /// does not read and FFmpeg's reader reads as a stream of no packet.
  ///
  /// The track stays open. Write it packets of the pre-skip's samples or
  /// more — one of silence will do — or open the muxer without it; a
  /// header that states no pre-skip ends empty, reported.
  ///
  /// [`Uncarried::NoPackets`]: crate::mux::Uncarried::NoPackets
  #[error("an Opus stream of no packet whose header states a pre-skip of {pre_skip}")]
  OpusEmpty {
    /// The pre-skip the stream's header states.
    pre_skip: u16,
  },
  /// FLAC: the stream holds fewer samples than its STREAMINFO states
  /// ([`flac::StreamInfo::total_samples`]): a reader would take its length
  /// from the block, and decode fewer — FFmpeg's reader states the one and
  /// plays the other — and the block's checksum of the samples is of
  /// samples the stream does not hold. Frames past it are refused as they
  /// come ([`PacketRefusal::FlacPastTotal`]).
  ///
  /// The track stays open. Write it the rest of the stream's frames, or
  /// open the muxer with the block restated
  /// ([`flac::StreamInfo::with_total_samples`]): the samples written, or
  /// zero, a length not known — and the MD5 zeroed, which states that it
  /// is not known (RFC 9639, section 8.2), unless the caller knows the
  /// MD5 of exactly the samples it writes. The block's MD5 is of the
  /// samples it was handed over with: libFLAC checks it against the
  /// samples it decodes, and fails a file of fewer.
  #[error(
    "a FLAC stream of {written} samples, where its STREAMINFO states {total}: a reader would take its length from the one and play the other; restate the block's total, and zero its MD5 unless it is of exactly the samples written"
  )]
  FlacShortOfTotal {
    /// The samples through the stream's last frame's end.
    written: u64,
    /// The samples the STREAMINFO states.
    total: u64,
  },
}

/// What the page of a Theora or VP8 packet needs of the packet before
/// it (see [`theora`](self::theora#the-page)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Before {
  /// It is the stream's first packet, alone on the first data page, or
  /// the page that would end before it is read at zero.
  pub(crate) first: bool,
  /// It is a frame shown after a gap.
  pub(crate) gap: bool,
  /// It is a key frame, which ends its page.
  pub(crate) key: bool,
  /// VP8: no page may end on it — an invisible frame its run's second
  /// or later — and the frame after it ends on its page.
  pub(crate) unended: bool,
  /// VP8: it is a frame shown that ends on the page of such a frame.
  pub(crate) after_run: bool,
}

/// The longest Theora or VP8 frame after a gap: it ends on the page the
/// frame before it ends on (see [`theora`](self::theora#the-page)), which
/// holds at least that frame's last lacing value — 253 lacing values of
/// 255 bytes and one below, of a page's 255.
pub const GAP_FRAME_BYTES_MAX: usize = (SEGMENTS_MAX - 2) * SEGMENT_BYTES + SEGMENT_BYTES - 1;

/// Where a Theora or VP8 packet of `len` bytes lies, by the packet before
/// it — `None` before the stream's first — whether it is a key frame, and
/// whether it is a frame shown after a gap (see
/// [`theora`](self::theora#the-page) and [`vp8`](self::vp8#the-page));
/// `bridge` is the tick a frame shown next is in step at, which a
/// refusal of the gap names.
pub(crate) const fn frame_placement(
  before: Option<Before>,
  key: bool,
  gap: bool,
  pts: i64,
  bridge: i64,
  len: usize,
) -> Result<Placement, PacketRefusal> {
  let Some(before) = before else {
    return Ok(Placement::Alone);
  };
  if gap {
    if before.first {
      return Err(PacketRefusal::GapAfterFirstFrame { pts, bridge });
    }
    if before.gap {
      return Err(PacketRefusal::GapAfterGap { pts, bridge });
    }
    if before.after_run {
      return Err(PacketRefusal::Vp8GapAfterRun { pts, bridge });
    }
    if len > GAP_FRAME_BYTES_MAX {
      return Err(PacketRefusal::GapFrameTooLarge {
        pts,
        bytes: len,
        most: GAP_FRAME_BYTES_MAX,
        // A gap lies before `pts`, so the tick before it is after the
        // frame before: a frame there, short, takes the gap.
        bridge: pts - 1,
      });
    }
    return Ok(Placement::WithPrevious);
  }
  if before.unended {
    // A key frame has its page to itself: the page before it would end
    // on the frame before it.
    if key {
      return Err(PacketRefusal::Vp8KeyInRun { pts });
    }
    return Ok(Placement::WithPrevious);
  }
  Ok(if key {
    Placement::Alone
  } else if before.key {
    Placement::Opening
  } else {
    Placement::Shared
  })
}

/// Holds a packet presented at `pts` to where the one before it ended.
pub(crate) const fn follows(expected: i64, pts: i64) -> Result<(), PacketRefusal> {
  if pts > expected {
    return Err(PacketRefusal::Gap {
      expected,
      offered: pts,
    });
  }
  if pts < expected {
    return Err(PacketRefusal::Overlap {
      expected,
      offered: pts,
    });
  }
  Ok(())
}

/// The position `ticks` ticks from the stream's zero state, where the
/// field counts from `offset` ticks before it: `None` before the field's
/// zero, and past [`POSITION_MAX`].
pub(crate) fn position_of(ticks: i64, offset: u64) -> Option<GranulePosition> {
  u64::try_from(i128::from(ticks) + i128::from(offset))
    .ok()
    .filter(|&position| position <= POSITION_MAX)
    .and_then(GranulePosition::new)
}

/// The greatest position an audio page is given
/// ([`PacketRefusal::Unrepresentable`]).
const POSITION_MAX: u64 = 1 << 62;

/// Whether FFmpeg takes a picture of `width` by `height` pixels, where
/// `av_image_check_size2` does (`imgutils.c` 289–311, of no pixel format):
/// neither side 0, each within 31 bits, and the picture's bytes, at 8 a
/// pixel and 128 pixels more each way, within them. One it refuses it
/// reads as of no size, or of the size its frames state.
pub(crate) const fn takes_size(width: u32, height: u32) -> bool {
  const LIMIT: u64 = i32::MAX as u64;
  let (width, height) = (width as u64, height as u64);
  let stride = 8 * width + 8 * 128;
  width != 0
    && height != 0
    && width <= LIMIT
    && height <= LIMIT
    && stride < LIMIT
    && stride * (height + 128) < LIMIT
}

/// The three packets Xiph's lacing holds in one buffer, as FFmpeg's
/// encoders hand over Vorbis's and Theora's headers
/// (`avpriv_split_xiph_headers`, `libavcodec/xiph.c` 26–65 in
/// FFmpeg 9.0.1): a byte of two, the first two lengths, each the sum of
/// bytes of 255 and one below it, then the packets back to back — or,
/// where the first two bytes are `first` as a 16-bit length, each packet
/// behind its 16-bit length, most significant byte first, and nothing
/// after the third: bytes past it are no packet's, and a split that left
/// them would drop them unsaid.
pub(crate) fn split_xiph(extradata: &[u8], first: usize) -> Option<[&[u8]; 3]> {
  if extradata.len() >= 6 && usize::from(u16::from_be_bytes([extradata[0], extradata[1]])) == first
  {
    let mut rest = extradata;
    let mut packets = [&[][..]; 3];
    for packet in &mut packets {
      let (len, tail) = rest.split_first_chunk::<2>()?;
      let len = usize::from(u16::from_be_bytes(*len));
      (*packet, rest) = tail.split_at_checked(len)?;
    }
    return rest.is_empty().then_some(packets);
  }
  let (&count, mut rest) = extradata.split_first()?;
  if count != 2 {
    return None;
  }
  let mut lens = [0usize; 2];
  for len in &mut lens {
    loop {
      let (&byte, tail) = rest.split_first()?;
      rest = tail;
      *len = len.checked_add(usize::from(byte))?;
      if byte != 255 {
        break;
      }
    }
  }
  let (first, rest) = rest.split_at_checked(lens[0])?;
  let (second, third) = rest.split_at_checked(lens[1])?;
  Some([first, second, third])
}

#[cfg(test)]
mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// Three packets as Xiph laces them.
  fn laced(packets: [&[u8]; 3]) -> Vec<u8> {
    let mut out = vec![2];
    for packet in &packets[..2] {
      let mut len = packet.len();
      while len >= 255 {
        out.push(255);
        len -= 255;
      }
      out.push(len as u8);
    }
    for packet in packets {
      out.extend_from_slice(packet);
    }
    out
  }

  /// **A frame rate is held to the terms FFmpeg keeps**: 2³¹ − 1 over
  /// itself is taken, and a term one past it is refused by name on either
  /// side, whatever the two reduce to.
  #[test]
  fn a_frame_rate_is_held_to_the_terms_ffmpeg_keeps() {
    let most = i32::MAX as u32;
    assert_eq!(frame_rate(most, most), Ok(()));
    for (numerator, denominator) in [(most + 1, 1), (1, most + 1), (u32::MAX, u32::MAX)] {
      assert_eq!(
        frame_rate(numerator, denominator),
        Err(HeaderRefusal::FrameRateTooLarge {
          numerator,
          denominator
        })
      );
    }
  }

  /// **An instant is exact**: 1/30 s and 1/60 s are 16 666 666⅔ ns
  /// apart, which a span of 16 666 666 ns reaches and one of 16 666 667
  /// does not; of a time before zero, the nanoseconds round down and the
  /// part is above it; and the later of two is the later to the part.
  #[test]
  fn an_instant_is_exact() {
    let (thirty, sixty) = (TickRate::new(30, 1), TickRate::new(60, 1));
    let (early, late) = (sixty.instant(1), thirty.instant(1));
    assert!(early.spans_to(16_666_666, &late));
    assert!(!early.spans_to(16_666_667, &late));
    assert!(early.spans_to(0, &early));
    assert!(!late.spans_to(1, &late));
    // -312 of 48 000 is -6 500 000 ns exactly; -1 of 30, -33 333 334 ns
    // and two thirds of one on.
    let skip = TickRate::new(48_000, 1).instant(-312);
    assert_eq!((skip.nanos, skip.rest), (-6_500_000, 0));
    let before = thirty.instant(-1);
    assert_eq!(
      (before.nanos, before.rest, before.per),
      (-33_333_334, 20, 30)
    );
    assert!(before.spans_to(33_333_333, &thirty.instant(0)));
    assert!(!before.spans_to(33_333_334, &thirty.instant(0)));
    // A third of a second, and a tick of a clock a little slower: the
    // same nanosecond, the second later by its part.
    let (third, more) = (
      TickRate::new(3, 1).instant(1),
      TickRate::new(2_999_999_998, 1_000_000_000).instant(1),
    );
    assert_eq!((third.nanos, more.nanos), (333_333_333, 333_333_333));
    assert!(third.spans_to(0, &more) && !more.spans_to(0, &third));
    assert_eq!(third.max(more), more);
    assert_eq!(more.max(third), more);
    // The same time of two clocks is the same.
    let same = TickRate::new(6, 2).instant(1);
    assert!(third.spans_to(0, &same) && same.spans_to(0, &third));
  }

  /// **Xiph's lacing splits into the three packets it was made of**: at
  /// lengths below, at and above a lacing byte's 255, and a multiple of
  /// it — and the 16-bit form the same.
  #[test]
  fn xiph_lacing_splits_into_its_three_packets() {
    let bytes: Vec<u8> = (0..2000u32).map(|i| (i * 7) as u8).collect();
    for first in [1usize, 30, 254, 255, 256, 510, 511] {
      for second in [0usize, 1, 255, 600] {
        let packets = [
          &bytes[..first],
          &bytes[first..first + second],
          &bytes[900..1000],
        ];
        assert_eq!(
          split_xiph(&laced(packets), 30),
          Some(packets),
          "{first} {second}"
        );
      }
    }
    let packets = [&bytes[..30], &bytes[30..40], &bytes[40..300]];
    let mut wide = Vec::new();
    for packet in packets {
      wide.extend_from_slice(&(packet.len() as u16).to_be_bytes());
      wide.extend_from_slice(packet);
    }
    assert_eq!(split_xiph(&wide, 30), Some(packets));
    // Behind 16-bit lengths, a byte after the third packet is no
    // packet's: the buffer is refused, not split short of it.
    for tail in [&[0u8][..], b"identifiable"] {
      let mut longer = wide.clone();
      longer.extend_from_slice(tail);
      assert_eq!(split_xiph(&longer, 30), None);
    }
  }

  /// **Lacing that does not hold its packets is refused**: an empty
  /// buffer, a count other than two, a length that never ends, packets
  /// shorter than their lengths.
  #[test]
  fn lacing_that_does_not_hold_its_packets_is_refused() {
    assert_eq!(split_xiph(&[], 30), None);
    assert_eq!(split_xiph(&[3, 1, 1, 0, 0, 0], 30), None);
    assert_eq!(split_xiph(&[2, 255, 255], 30), None);
    assert_eq!(split_xiph(&[2, 4, 4, 0, 0, 0], 30), None);
    // The first two packets' bytes exactly, and a third of none.
    assert_eq!(
      split_xiph(&[2, 1, 1, 7, 8], 30),
      Some([&[7][..], &[8][..], &[][..]])
    );
  }

  /// **A packet ends where its time and duration sum**, and nowhere where
  /// 64 bits do not hold the sum, or it states no duration.
  #[test]
  fn a_packet_ends_where_its_time_and_duration_sum() {
    assert_eq!(Packet::new(&[], -312, 960).end(), Some(648));
    assert_eq!(Packet::new(&[], i64::MAX, 1).end(), None);
    assert_eq!(Packet::new(&[], 0, u64::MAX).end(), None);
    let unstated = Packet::without_duration(&[7], -312);
    assert_eq!(
      (unstated.data(), unstated.pts(), unstated.duration()),
      (&[7][..], -312, None)
    );
    assert_eq!(unstated.end(), None);
    assert_eq!(Packet::new(&[], 5, 0).duration(), Some(0));
    assert_eq!(position_of(-6, 5), None);
    assert_eq!(position_of(-6, 6), Some(GranulePosition::ZERO));
    let most = 1i64 << 62;
    assert_eq!(position_of(most, 0), GranulePosition::new(1 << 62));
    assert_eq!(position_of(most - 5, 5), GranulePosition::new(1 << 62));
    assert_eq!(position_of(most + 1, 0), None);
    assert_eq!(position_of(most, 1), None);
    assert_eq!(position_of(i64::MAX, u64::MAX), None);
  }

  /// **A packet follows where the last one ended**, and a time on either
  /// side of it is named for the side it is on.
  #[test]
  fn a_packet_follows_where_the_last_ended() {
    assert_eq!(follows(648, 648), Ok(()));
    assert_eq!(
      follows(648, 649),
      Err(PacketRefusal::Gap {
        expected: 648,
        offered: 649
      })
    );
    assert_eq!(
      follows(648, 647),
      Err(PacketRefusal::Overlap {
        expected: 648,
        offered: 647
      })
    );
  }

  /// **Two clocks compare by the instant their ticks name.**
  #[test]
  fn clocks_compare_by_the_instant() {
    let audio = TickRate::new(48_000, 1);
    let video = TickRate::new(30_000, 1001);
    // One frame of 29.97 fps ends at 1601.6 samples of 48 kHz.
    assert!(audio.precedes(1601, &video, 1));
    assert!(!audio.precedes(1602, &video, 1));
    assert!(video.precedes(1, &audio, 1602));
    // A second is 48 000 samples, and thirty frames of 29.97 fps, not
    // twenty-nine.
    assert!(audio.spans(-10, 47_990, 1_000_000_000));
    assert!(!audio.spans(-10, 47_989, 1_000_000_000));
    assert!(video.spans(0, 30, 1_000_000_000));
    assert!(!video.spans(0, 29, 1_000_000_000));
    assert!(!audio.spans(i64::MIN, i64::MAX, u128::MAX));
    assert!(audio.spans(i64::MIN, i64::MAX, 1 << 60));
  }

  /// **A span is compared exactly, at every clock**: at the widest span
  /// 64 bits hold and the slowest clock 32 bits state, the answer is the
  /// one the exact product gives, on either side of it — never one made
  /// of a bound clamped before the product.
  #[test]
  fn a_span_is_compared_exactly_at_every_clock() {
    let slowest = TickRate::new(1, u32::MAX);
    // (2⁶⁴ − 1) · (2³² − 1) · 10⁹ nanoseconds.
    let widest = (u64::MAX as u128) * (u32::MAX as u128) * 1_000_000_000;
    assert!(widest < u128::MAX && widest > i128::MAX as u128 >> 32);
    assert!(slowest.spans(i64::MIN, i64::MAX, widest));
    assert!(!slowest.spans(i64::MIN, i64::MAX, widest + 1));
    assert!(!slowest.spans(i64::MIN, i64::MAX, u128::MAX));
    // A product past 128 bits is past any span.
    let fastest = TickRate::new(u32::MAX, 1);
    assert!(!fastest.spans(i64::MIN, i64::MAX, u128::MAX));
    assert!(!fastest.spans(i64::MIN, i64::MAX, u128::MAX / 2));
    // One tick of the fastest clock is 1/(2³² − 1) s: a nanosecond is
    // spanned by five of them, and not by four.
    assert!(fastest.spans(0, 5, 1));
    assert!(!fastest.spans(0, 4, 1));
    // No ticks span no time, and ticks that go back span none.
    assert!(slowest.spans(5, 5, 0));
    assert!(!slowest.spans(5, 5, 1));
    assert!(!slowest.spans(5, 4, 0));
    // Large terms on both sides: 90 ticks of 90 000 every 1001 seconds
    // are 1.001 s exactly, and 89 fall short of it.
    let ntsc = TickRate::new(90_000, 1001);
    assert!(ntsc.spans(0, 90, 1_001_000_000));
    assert!(!ntsc.spans(0, 89, 1_001_000_000));
  }
}
