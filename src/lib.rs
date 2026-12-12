//! A pure-Rust Ogg container writer: sans-I/O, constant memory, fallible
//! allocation, with the Opus, Vorbis, FLAC, Theora and VP8 mappings.
//!
//! The crate takes packets and hands back the bytes of finished pages.
//! It reads no file and writes none; what it holds is one page a stream,
//! whatever the stream's length; and where memory cannot be had it says
//! so, by name, and nothing is written. It was made for
//! findit-studio/mediaio#97, whose audit of FFmpeg's Ogg writer found a
//! page's list node allocated for every page and its failure handed to
//! `memset` as a length of `SIZE_MAX` (`oggenc.c` 189–212 and 247–253 in
//! FFmpeg 9.0.1): here a page has no node.
//!
//! # The layers
//!
//! | module | what it is | it needs |
//! |---|---|---|
//! | [`crc`] | the page checksum, by carry-less multiplication where the processor has it | `core` |
//! | [`page`] | the framing: one logical stream's packets laid into pages, in a buffer the caller gives | `core` |
//! | [`comment`] | the comment header — metadata, and chapters — encoded into a buffer the caller gives | `core` |
//! | [`picture`] | a comment's picture, made of an image's bytes as the readers read it | `core` |
//! | [`mapping`] | each codec's header packets and granule position rule | `core` |
//! | [`mux`] | the multiplexer: several streams, each packet placed by its mapping; allocates once, at open | `alloc` |
//! | [`io`] | the adapter that writes a multiplexer's pages to a [`std::io::Write`] | `std` |
//!
//! Nothing below [`io`] performs I/O, and nothing below [`mux`]
//! allocates.
//!
//! # Writing a stream
//!
//! A table of tracks opens a muxer, each track a codec's headers — made
//! of what an encoder hands over, its extradata — and a comment. The
//! header pages are read first; then each packet is written with the
//! times its encoder stated, and the pages it finished are read, each a
//! header and a body to write in that order.
//!
//! ```
//! # #[cfg(feature = "alloc")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use oggoat::{
//!   comment::{Chapter, Comment},
//!   mapping::{Packet, opus},
//!   mux::{Codec, Muxer, Options, Track},
//!   page::Serial,
//! };
//!
//! // An encoder's extradata: an `OpusHead` of two channels, a pre-skip
//! // of 312 samples, 48 kHz.
//! let extradata = b"OpusHead\x01\x02\x38\x01\x80\xBB\x00\x00\x00\x00\x00";
//! let fields = [("TITLE", "An example")];
//! let chapters = [Chapter::new(0, 0).with_title("The first")];
//! let track = Track::new(Serial::new(1), Codec::Opus(opus::Head::parse(extradata)?))
//!   .with_comment(Comment::new().with_fields(&fields).with_chapters(&chapters));
//!
//! let mut muxer = Muxer::open(&[track], Options::default())?;
//! let mut out = Vec::new();
//! let mut pages = muxer.headers()?;
//! while let Some(page) = pages.next() {
//!   out.extend_from_slice(page.header());
//!   out.extend_from_slice(page.body());
//! }
//! drop(pages);
//!
//! // Three packets of 20 ms, as an encoder times them: the first begins
//! // the pre-skip before the stream's zero.
//! let packet = [0xF8, 0xFF, 0xFE];
//! for index in 0..3 {
//!   let mut pages = muxer.write(0, Packet::new(&packet, index * 960 - 312, 960))?;
//!   while let Some(page) = pages.next() {
//!     out.extend_from_slice(page.header());
//!     out.extend_from_slice(page.body());
//!   }
//! }
//! let mut pages = muxer.finish()?;
//! while let Some(page) = pages.next() {
//!   out.extend_from_slice(page.header());
//!   out.extend_from_slice(page.body());
//! }
//! assert_eq!(&out[..4], b"OggS");
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "alloc"))]
//! # fn main() {}
//! ```
//!
//! [`io::Writer`] is the same over a sink, each call writing its pages;
//! over a file, [`io::Writer::open_seekable`] also writes a FLAC track's
//! first page again at the end, of the samples the track holds
//! ([`mux::Sink`], [`mux::Muxer::patches`]).
//! [`page::LogicalStream`] is the framing alone, for what brings its own
//! packets and positions.
//!
//! # What it holds itself to
//!
//! - **No I/O in the core.** Every call answers pages as bytes; the
//!   caller writes them, to whatever it writes to.
//! - **Constant memory.** A muxer allocates a page buffer a track, one
//!   buffer for the header packets, its table and its report, at open,
//!   sized once. A packet allocates nothing, whatever its size: a page's
//!   worth of a large packet is handed out as the packet's own bytes,
//!   uncopied.
//! - **Fallible allocation.** Each allocation is asked for with
//!   `try_reserve_exact`, and its failure is
//!   [`mux::MuxOpenError::OutOfMemory`], not a panic and not an abort.
//! - **Positions made of the packets.** A granule position is what a
//!   reader seeks and trims by, so it is made of what the packet's own
//!   bytes say — its samples, or what kind of frame it is — and a
//!   duration the caller states is held to them; a packet that states
//!   none ([`mapping::Packet::without_duration`]) lasts what it holds
//!   ([`mapping`]).
//! - **Refusals by name.** What a stream cannot state — times that
//!   disagree with a packet's samples, a gap in a sound stream's times,
//!   an Opus stream shorter than its pre-skip, a video stream that opens
//!   on a frame that is not a key frame — is refused before anything is
//!   changed, by a variant that names it, and the same packet,
//!   corrected, is taken.
//! - **Nothing left out in silence.** What a muxer was handed and its
//!   pages do not hold is in its report ([`mux::Muxer::report`],
//!   [`mux::Uncarried`]).
//! - **The sink is the caller's.** [`io::Writer`] hands its sink back
//!   whatever happens: with the report at a good end, with the error at
//!   a bad one ([`io::SinkError`]).
//!
//! # What the caller owes it
//!
//! - **Times in the stream's own clock.** A packet's time and duration
//!   count the track's ticks ([`mux::Codec::tick_rate`]): samples for
//!   Vorbis and FLAC, frames for Theora and VP8, and **1/48000 of a
//!   second for Opus, whatever rate the encoder was fed**
//!   ([`mapping::Packet`]). Times in another clock are the caller's to
//!   convert: unconverted, they disagree with the packets' samples and
//!   are refused by name.
//! - **The table in the order of the streams.** The streams' first pages
//!   are written in the order of the table a muxer is opened with, which
//!   is not reordered: a caller that muxes video with sound puts the
//!   video track first ([`mux::Muxer::open`]).
//!
//! # Features
//!
//! - `std` (default): [`io`], and the detection at run time of the
//!   processor's carry-less multiply.
//! - `alloc`: [`mux`]. Without it the crate is `no_std` and allocates
//!   nothing: [`crc`], [`page`], [`comment`] and [`mapping`] over buffers
//!   the caller gives.
//!
//! # Unsafe code
//!
//! One module allows it: [`crc`]'s two folds, which call the processor's
//! carry-less multiply through `core::arch`, behind the detection of the
//! feature they need. Everything else is under `deny(unsafe_code)`.
#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(docsrs, allow(unused_attributes))]
#![deny(missing_docs)]
#![deny(unsafe_code)]
#![allow(unused_extern_crates)]

#[cfg(all(not(feature = "std"), feature = "alloc"))]
extern crate alloc as std;

#[cfg(feature = "std")]
extern crate std;

// The unit tests of the layers that need only `core` are run without the
// `alloc` feature too, over the code as such a build compiles it: the
// tests themselves make their inputs in vectors, which no code outside
// them can name there.
#[cfg(all(test, not(feature = "alloc")))]
extern crate std;

pub mod comment;
pub mod crc;
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub mod io;
pub mod mapping;
#[cfg(feature = "alloc")]
#[cfg_attr(docsrs, doc(cfg(feature = "alloc")))]
pub mod mux;
pub mod page;
pub mod picture;

/// A reader of the files this crate writes, which [the report](mux::MuxReport)
/// names where it reads other than what was written: what each hands an
/// application, through its API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Reader {
  /// FFmpeg 9.0.1: libavformat, as it hands an application a file's
  /// streams, their metadata and their attached pictures, after
  /// `avformat_find_stream_info`. Not FFprobe's printing of them.
  Ffmpeg,
  /// opusfile 0.12: the first Opus stream of the file's first link
  /// (`op_open_file` and the rest), and the pictures of its comment
  /// (`opus_picture_tag_parse`).
  Opusfile,
  /// libvorbisfile: the first Vorbis stream of the file's first link
  /// (`ov_open` and the rest).
  Vorbisfile,
}

impl core::fmt::Display for Reader {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.write_str(match self {
      Self::Ffmpeg => "FFmpeg",
      Self::Opusfile => "opusfile",
      Self::Vorbisfile => "libvorbisfile",
    })
  }
}
