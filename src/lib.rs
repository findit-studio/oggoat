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
//! - **What is taken reads back as it was stated.** What FFmpeg 9.0's
//!   libavformat, opusfile, libvorbisfile and libFLAC hand an
//!   application of a file is what the caller stated: a header's fields,
//!   every packet's bytes, time, duration and key flag, the samples, the
//!   tags, the chapters and the pictures. What one of them would hand
//!   back otherwise is refused or reported, by name.
//! - **Refusals by name.** What a stream cannot state, or a reader would
//!   misread — times that disagree with a packet's samples, a gap in a
//!   sound stream's times, a tag a reader takes for a chapter, a video
//!   stream that opens on a frame that is not a key frame — is refused
//!   before anything is changed, by a variant that names it, and the same
//!   packet, corrected, is taken.
//! - **Nothing left out in silence.** What is taken, and a reader hands
//!   back otherwise, is in a muxer's report ([`mux::Muxer::report`],
//!   [`mux::Uncarried`]), and how many entries one call adds at most is
//!   known from the table ([`mux::Muxer::packet_entries_max`]).
//! - **The sink is the caller's.** [`io::Writer`] hands its sink back
//!   whatever happens ([`io::OpenError`], [`io::FinishError`]). An error
//!   from [`io::Writer::finish`] means the stream is not delivered.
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
//!   are written in the order of the table a muxer is opened with, but a
//!   Theora track's come first ([`mux`], on the order of the streams): a
//!   caller that muxes other video with sound puts the video track first.
//! - **A sink nothing else moves**, from [`io::Writer::open_seekable`] to
//!   the end of [`io::Writer::finish`].
//!
//! # Copying the packets of another file
//!
//! A packet demuxed by libavformat is written with the time and the
//! duration its `AVPacket` has, or as
//! [`mapping::Packet::without_duration`] where that duration is zero,
//! which is an `AVPacket`'s word for one not known. Of Ogg, MP4 and FLAC's
//! own files that is all there is to do, but for what follows:
//!
//! - **An Ogg Vorbis file's short blocks after long ones** are timed late
//!   and short by libavformat's Ogg demuxer. Their ends are right, and the
//!   writer places them by those, and says so once a track
//!   ([`mux::Uncarried::VorbisPacketStarts`]). There is nothing for the
//!   caller to do.
//! - **An Ogg Vorbis file whose sound lies on one page** — up to a second
//!   of it, of FFmpeg's writer — is timed late whole. Its first packet,
//!   which gives no sample and belongs before zero, is stated at zero, and
//!   everything after it a first packet's duration late, but for the last
//!   packet's end, which is right (`vorbis_packet`, `oggparsevorbis.c`
//!   467–522 in FFmpeg 9.0.1). The packets tell such a file: the first is
//!   at zero, and the stream's are all of one `AVPacket.pos`. With `D` the
//!   first packet's duration, the caller writes every packet `D` earlier
//!   than it is stated, each lasting what it states, but the last, which
//!   lasts `D` more than it states: counted modulo 2³², as a duration
//!   below zero is stated 2³² too great. A last packet stated with no time
//!   is written `D` before the end the packet before it states, lasting
//!   `D`. Written as it comes, such a file is refused by name at a last
//!   packet of a duration below zero, has no time to write one at that
//!   states none, and is otherwise taken as sound that begins late, which
//!   the report says ([`mux::Uncarried::VorbisLateStart`]).
//! - **Matroska and WebM count milliseconds**, which state no sample. Of
//!   sound, the caller counts samples in their place: each packet begins
//!   where the one before it ended, which the codec's own rule answers of
//!   a packet that states no duration (a mapping's `Timeline::place`,
//!   [`mapping::Placed::end`]), and lasts what it holds, the last less the
//!   samples its `AV_PKT_DATA_SKIP_SAMPLES` drops from its end. The count
//!   is held to the container's times:
//!   - it begins at `-initial_padding` only where the container's own
//!     first time is that, within the container's rounding, a tick of its
//!     clock. A track that was cut, or starts late, begins at the
//!     container's time;
//!   - a packet whose time is further from the count than that comes after
//!     a gap, and is written at the container's time, where it is refused
//!     by name ([`mapping::PacketRefusal::Gap`]). The count run over the
//!     gap would move all the sound after it. Two kinds of file are
//!     refused with no gap in their sound, as their times are not its: a
//!     WebM file whose muxer timed each Vorbis packet by its end, as
//!     Google's and older FFmpeg's do, wherever the block size changes;
//!     and a Vorbis track of mkvmerge's, whose first packet mkvmerge has
//!     last half of what the codec's rule has it last
//!     ([`mapping::PacketRefusal::Overlap`]). That is refused at the first
//!     packet after the first whose time the container states: the
//!     second, where each packet has a block of its own, or a whole lace
//!     later, where mkvmerge laces them, as libavformat counts the times
//!     inside a lace from its first. Of FFmpeg's test file
//!     `xiph_lacing.mka`, whose first eight packets are one lace, it is the
//!     ninth. Such times are put right where the file is read: the writer
//!     does not guess at them.
//!
//!   Of video, each frame is written at the tick nearest its time, with no
//!   duration.
//! - **A range cut from a FLAC stream** is timed by the caller from zero,
//!   and keeps its frames as they are. Their numbers do not begin at zero,
//!   so it plays from its start in every reader, and libFLAC seeks in it
//!   elsewhere than asked or not at all: the report says so
//!   ([`mux::Uncarried::FlacNumberedFrom`]).
//! - **A FLAC file past 2³¹ samples whose blocks vary in size** — twelve
//!   hours and more at 48 kHz, of Flake's writer — is not handed over
//!   whole: libavformat's reader reads no frame's number of seven bytes,
//!   and hands every frame that codes one over in the packet of the last
//!   that does not. That packet is refused by name
//!   ([`mapping::PacketRefusal::FlacSecondFrame`]), and so is each such
//!   frame in a packet of its own
//!   ([`mapping::PacketRefusal::FlacNumberUnread`]), which FFmpeg does not
//!   decode. Everything before them is taken.
//!
//! A file's chapters and pictures are fields of its comment to
//! libvorbisfile and opusfile, and are none to this crate
//! ([`comment`]): the README works an example of passing them on.
//!
//! # Features
//!
//! - `std` (default): [`io`], and the detection at run time of the
//!   processor's carry-less multiply.
//! - `alloc`: [`mux`]. Without it the crate is `no_std` and allocates
//!   nothing: [`crc`], [`page`], [`comment`], [`picture`] and [`mapping`]
//!   over buffers the caller gives.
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

/// The README's examples, compiled and run as the crate's own are.
#[cfg(all(doctest, feature = "std"))]
#[doc = include_str!("../README.md")]
struct Readme;
