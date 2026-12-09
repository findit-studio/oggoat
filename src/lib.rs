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
//! [`io::Writer`] is the same over a sink, each call writing its pages.
//! [`page::LogicalStream`] is the framing alone, for what brings its own
//! packets and positions.
//!
//! # What it holds itself to
//!
//! - **No I/O in the core.** Every call answers pages as bytes; the
//!   caller writes them, to whatever it writes to.
//! - **Constant memory.** A muxer allocates a page buffer a track and one
//!   buffer for the header packets, at open, sized once. A packet
//!   allocates nothing, whatever its size: a page's worth of a large
//!   packet is handed out as the packet's own bytes, uncopied.
//! - **Fallible allocation.** Each allocation is asked for with
//!   `try_reserve_exact`, and its failure is
//!   [`mux::MuxOpenError::OutOfMemory`], not a panic and not an abort.
//! - **Refusals by name.** What a stream cannot state — a position that
//!   goes back, a gap in an Opus stream's times, a video stream that
//!   opens on a frame that is not a key frame — is refused before
//!   anything is changed, by a variant that names it, and the same
//!   packet, corrected, is taken.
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
