<div align="center">
<h1>oggoat</h1>
</div>
<div align="center">

A pure-Rust Ogg container writer: sans-I/O, constant memory, fallible allocation, with the Opus, Vorbis, FLAC, Theora and VP8 mappings.

[<img alt="github" src="https://img.shields.io/badge/github-findit--studio/oggoat-8da0cb?style=for-the-badge&logo=Github" height="22">][Github-url]
<img alt="LoC" src="https://img.shields.io/endpoint?url=https%3A%2F%2Fgist.githubusercontent.com%2Fal8n%2F327b2a8aef9003246e45c6e47fe63937%2Fraw%2Foggoat" height="22">
[<img alt="Build" src="https://img.shields.io/github/actions/workflow/status/findit-studio/oggoat/ci.yml?logo=Github-Actions&style=for-the-badge" height="22">][CI-url]
[<img alt="codecov" src="https://img.shields.io/codecov/c/gh/findit-studio/oggoat?style=for-the-badge&token=6R3QFWRWHL&logo=codecov" height="22">][codecov-url]

[<img alt="docs.rs" src="https://img.shields.io/badge/docs.rs-oggoat-66c2a5?style=for-the-badge&labelColor=555555&logo=data:image/svg+xml;base64,PHN2ZyByb2xlPSJpbWciIHhtbG5zPSJodHRwOi8vd3d3LnczLm9yZy8yMDAwL3N2ZyIgdmlld0JveD0iMCAwIDUxMiA1MTIiPjxwYXRoIGZpbGw9IiNmNWY1ZjUiIGQ9Ik00ODguNiAyNTAuMkwzOTIgMjE0VjEwNS41YzAtMTUtOS4zLTI4LjQtMjMuNC0zMy43bC0xMDAtMzcuNWMtOC4xLTMuMS0xNy4xLTMuMS0yNS4zIDBsLTEwMCAzNy41Yy0xNC4xIDUuMy0yMy40IDE4LjctMjMuNCAzMy43VjIxNGwtOTYuNiAzNi4yQzkuMyAyNTUuNSAwIDI2OC45IDAgMjgzLjlWMzk0YzAgMTMuNiA3LjcgMjYuMSAxOS45IDMyLjJsMTAwIDUwYzEwLjEgNS4xIDIyLjEgNS4xIDMyLjIgMGwxMDMuOS01MiAxMDMuOSA1MmMxMC4xIDUuMSAyMi4xIDUuMSAzMi4yIDBsMTAwLTUwYzEyLjItNi4xIDE5LjktMTguNiAxOS45LTMyLjJWMjgzLjljMC0xNS05LjMtMjguNC0yMy40LTMzLjd6TTM1OCAyMTQuOGwtODUgMzEuOXYtNjguMmw4NS0zN3Y3My4zek0xNTQgMTA0LjFsMTAyLTM4LjIgMTAyIDM4LjJ2LjZsLTEwMiA0MS40LTEwMi00MS40di0uNnptODQgMjkxLjFsLTg1IDQyLjV2LTc5LjFsODUtMzguOHY3NS40em0wLTExMmwtMTAyIDQxLjQtMTAyLTQxLjR2LS42bDEwMi0zOC4yIDEwMiAzOC4ydi42em0yNDAgMTEybC04NSA0Mi41di03OS4xbDg1LTM4Ljh2NzUuNHptMC0xMTJsLTEwMiA0MS40LTEwMi00MS40di0uNmwxMDItMzguMiAxMDIgMzguMnYuNnoiPjwvcGF0aD48L3N2Zz4K" height="20">][doc-url]
[<img alt="crates.io" src="https://img.shields.io/crates/v/oggoat?style=for-the-badge&logo=data:image/svg+xml;base64,PD94bWwgdmVyc2lvbj0iMS4wIiBlbmNvZGluZz0iaXNvLTg4NTktMSI/Pg0KPCEtLSBHZW5lcmF0b3I6IEFkb2JlIElsbHVzdHJhdG9yIDE5LjAuMCwgU1ZHIEV4cG9ydCBQbHVnLUluIC4gU1ZHIFZlcnNpb246IDYuMDAgQnVpbGQgMCkgIC0tPg0KPHN2ZyB2ZXJzaW9uPSIxLjEiIGlkPSJMYXllcl8xIiB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHhtbG5zOnhsaW5rPSJodHRwOi8vd3d3LnczLm9yZy8xOTk5L3hsaW5rIiB4PSIwcHgiIHk9IjBweCINCgkgdmlld0JveD0iMCAwIDUxMiA1MTIiIHhtbDpzcGFjZT0icHJlc2VydmUiPg0KPGc+DQoJPGc+DQoJCTxwYXRoIGQ9Ik0yNTYsMEwzMS41MjgsMTEyLjIzNnYyODcuNTI4TDI1Niw1MTJsMjI0LjQ3Mi0xMTIuMjM2VjExMi4yMzZMMjU2LDB6IE0yMzQuMjc3LDQ1Mi41NjRMNzQuOTc0LDM3Mi45MTNWMTYwLjgxDQoJCQlsMTU5LjMwMyw3OS42NTFWNDUyLjU2NHogTTEwMS44MjYsMTI1LjY2MkwyNTYsNDguNTc2bDE1NC4xNzQsNzcuMDg3TDI1NiwyMDIuNzQ5TDEwMS44MjYsMTI1LjY2MnogTTQzNy4wMjYsMzcyLjkxMw0KCQkJbC0xNTkuMzAzLDc5LjY1MVYyNDAuNDYxbDE1OS4zMDMtNzkuNjUxVjM3Mi45MTN6IiBmaWxsPSIjRkZGIi8+DQoJPC9nPg0KPC9nPg0KPGc+DQo8L2c+DQo8Zz4NCjwvZz4NCjxnPg0KPC9nPg0KPGc+DQo8L2c+DQo8Zz4NCjwvZz4NCjxnPg0KPC9nPg0KPGc+DQo8L2c+DQo8Zz4NCjwvZz4NCjxnPg0KPC9nPg0KPGc+DQo8L2c+DQo8Zz4NCjwvZz4NCjxnPg0KPC9nPg0KPGc+DQo8L2c+DQo8Zz4NCjwvZz4NCjxnPg0KPC9nPg0KPC9zdmc+DQo=" height="22">][crates-url]
[<img alt="crates.io" src="https://img.shields.io/crates/d/oggoat?color=critical&logo=data:image/svg+xml;base64,PD94bWwgdmVyc2lvbj0iMS4wIiBzdGFuZGFsb25lPSJubyI/PjwhRE9DVFlQRSBzdmcgUFVCTElDICItLy9XM0MvL0RURCBTVkcgMS4xLy9FTiIgImh0dHA6Ly93d3cudzMub3JnL0dyYXBoaWNzL1NWRy8xLjEvRFREL3N2ZzExLmR0ZCI+PHN2ZyB0PSIxNjQ1MTE3MzMyOTU5IiBjbGFzcz0iaWNvbiIgdmlld0JveD0iMCAwIDEwMjQgMTAyNCIgdmVyc2lvbj0iMS4xIiB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHAtaWQ9IjM0MjEiIGRhdGEtc3BtLWFuY2hvci1pZD0iYTMxM3guNzc4MTA2OS4wLmkzIiB3aWR0aD0iNDgiIGhlaWdodD0iNDgiIHhtbG5zOnhsaW5rPSJodHRwOi8vd3d3LnczLm9yZy8xOTk5L3hsaW5rIj48ZGVmcz48c3R5bGUgdHlwZT0idGV4dC9jc3MiPjwvc3R5bGU+PC9kZWZzPjxwYXRoIGQ9Ik00NjkuMzEyIDU3MC4yNHYtMjU2aDg1LjM3NnYyNTZoMTI4TDUxMiA3NTYuMjg4IDM0MS4zMTIgNTcwLjI0aDEyOHpNMTAyNCA2NDAuMTI4QzEwMjQgNzgyLjkxMiA5MTkuODcyIDg5NiA3ODcuNjQ4IDg5NmgtNTEyQzEyMy45MDQgODk2IDAgNzYxLjYgMCA1OTcuNTA0IDAgNDUxLjk2OCA5NC42NTYgMzMxLjUyIDIyNi40MzIgMzAyLjk3NiAyODQuMTYgMTk1LjQ1NiAzOTEuODA4IDEyOCA1MTIgMTI4YzE1Mi4zMiAwIDI4Mi4xMTIgMTA4LjQxNiAzMjMuMzkyIDI2MS4xMkM5NDEuODg4IDQxMy40NCAxMDI0IDUxOS4wNCAxMDI0IDY0MC4xOTJ6IG0tMjU5LjItMjA1LjMxMmMtMjQuNDQ4LTEyOS4wMjQtMTI4Ljg5Ni0yMjIuNzItMjUyLjgtMjIyLjcyLTk3LjI4IDAtMTgzLjA0IDU3LjM0NC0yMjQuNjQgMTQ3LjQ1NmwtOS4yOCAyMC4yMjQtMjAuOTI4IDIuOTQ0Yy0xMDMuMzYgMTQuNC0xNzguMzY4IDEwNC4zMi0xNzguMzY4IDIxNC43MiAwIDExNy45NTIgODguODMyIDIxNC40IDE5Ni45MjggMjE0LjRoNTEyYzg4LjMyIDAgMTU3LjUwNC03NS4xMzYgMTU3LjUwNC0xNzEuNzEyIDAtODguMDY0LTY1LjkyLTE2NC45MjgtMTQ0Ljk2LTE3MS43NzZsLTI5LjUwNC0yLjU2LTUuODg4LTMwLjk3NnoiIGZpbGw9IiNmZmZmZmYiIHAtaWQ9IjM0MjIiIGRhdGEtc3BtLWFuY2hvci1pZD0iYTMxM3guNzc4MTA2OS4wLmkwIiBjbGFzcz0iIj48L3BhdGg+PC9zdmc+&style=for-the-badge" height="22">][crates-url]
<img alt="license" src="https://img.shields.io/badge/License-Apache%202.0/MIT-blue.svg?style=for-the-badge&fontColor=white&logoColor=f5c076&logo=data:image/svg+xml;base64,PCFET0NUWVBFIHN2ZyBQVUJMSUMgIi0vL1czQy8vRFREIFNWRyAxLjEvL0VOIiAiaHR0cDovL3d3dy53My5vcmcvR3JhcGhpY3MvU1ZHLzEuMS9EVEQvc3ZnMTEuZHRkIj4KDTwhLS0gVXBsb2FkZWQgdG86IFNWRyBSZXBvLCB3d3cuc3ZncmVwby5jb20sIFRyYW5zZm9ybWVkIGJ5OiBTVkcgUmVwbyBNaXhlciBUb29scyAtLT4KPHN2ZyBmaWxsPSIjZmZmZmZmIiBoZWlnaHQ9IjgwMHB4IiB3aWR0aD0iODAwcHgiIHZlcnNpb249IjEuMSIgaWQ9IkNhcGFfMSIgeG1sbnM9Imh0dHA6Ly93d3cudzMub3JnLzIwMDAvc3ZnIiB4bWxuczp4bGluaz0iaHR0cDovL3d3dy53My5vcmcvMTk5OS94bGluayIgdmlld0JveD0iMCAwIDI3Ni43MTUgMjc2LjcxNSIgeG1sOnNwYWNlPSJwcmVzZXJ2ZSIgc3Ryb2tlPSIjZmZmZmZmIj4KDTxnIGlkPSJTVkdSZXBvX2JnQ2FycmllciIgc3Ryb2tlLXdpZHRoPSIwIi8+Cg08ZyBpZD0iU1ZHUmVwb190cmFjZXJDYXJyaWVyIiBzdHJva2UtbGluZWNhcD0icm91bmQiIHN0cm9rZS1saW5lam9pbj0icm91bmQiLz4KDTxnIGlkPSJTVkdSZXBvX2ljb25DYXJyaWVyIj4gPGc+IDxwYXRoIGQ9Ik0xMzguMzU3LDBDNjIuMDY2LDAsMCw2Mi4wNjYsMCwxMzguMzU3czYyLjA2NiwxMzguMzU3LDEzOC4zNTcsMTM4LjM1N3MxMzguMzU3LTYyLjA2NiwxMzguMzU3LTEzOC4zNTcgUzIxNC42NDgsMCwxMzguMzU3LDB6IE0xMzguMzU3LDI1OC43MTVDNzEuOTkyLDI1OC43MTUsMTgsMjA0LjcyMywxOCwxMzguMzU3UzcxLjk5MiwxOCwxMzguMzU3LDE4IHMxMjAuMzU3LDUzLjk5MiwxMjAuMzU3LDEyMC4zNTdTMjA0LjcyMywyNTguNzE1LDEzOC4zNTcsMjU4LjcxNXoiLz4gPHBhdGggZD0iTTE5NC43OTgsMTYwLjkwM2MtNC4xODgtMi42NzctOS43NTMtMS40NTQtMTIuNDMyLDIuNzMyYy04LjY5NCwxMy41OTMtMjMuNTAzLDIxLjcwOC0zOS42MTQsMjEuNzA4IGMtMjUuOTA4LDAtNDYuOTg1LTIxLjA3OC00Ni45ODUtNDYuOTg2czIxLjA3Ny00Ni45ODYsNDYuOTg1LTQ2Ljk4NmMxNS42MzMsMCwzMC4yLDcuNzQ3LDM4Ljk2OCwyMC43MjMgYzIuNzgyLDQuMTE3LDguMzc1LDUuMjAxLDEyLjQ5NiwyLjQxOGM0LjExOC0yLjc4Miw1LjIwMS04LjM3NywyLjQxOC0xMi40OTZjLTEyLjExOC0xNy45MzctMzIuMjYyLTI4LjY0NS01My44ODItMjguNjQ1IGMtMzUuODMzLDAtNjQuOTg1LDI5LjE1Mi02NC45ODUsNjQuOTg2czI5LjE1Miw2NC45ODYsNjQuOTg1LDY0Ljk4NmMyMi4yODEsMCw0Mi43NTktMTEuMjE4LDU0Ljc3OC0zMC4wMDkgQzIwMC4yMDgsMTY5LjE0NywxOTguOTg1LDE2My41ODIsMTk0Ljc5OCwxNjAuOTAzeiIvPiA8L2c+IDwvZz4KDTwvc3ZnPg==" height="22">

</div>

## Overview

`oggoat` writes Ogg. It takes packets and hands back the bytes of finished pages: it reads no file and writes none, it holds one page a stream whatever the stream's length, and where memory cannot be had it says so by name. It was made for [findit-studio/mediaio#97], whose audit of FFmpeg's Ogg writer found a list node allocated for every page and its failure handed to `memset` as a length of `SIZE_MAX`. Here a page has no node.

| module | what it is | it needs |
|---|---|---|
| `crc` | the page checksum, by carry-less multiplication where the processor has it | `core` |
| `page` | the framing: one logical stream's packets laid into pages, in a buffer the caller gives (an array, a slice, a boxed slice or a vector: `page::PageBuffer`) | `core` |
| `comment` | the comment header, metadata and chapters, encoded into a buffer the caller gives | `core` |
| `mapping` | each codec's header packets and granule position rule: Opus, Vorbis, FLAC, Theora, VP8 | `core` |
| `mux` | the multiplexer: several streams, each packet placed by its mapping; allocates once, at open | `alloc` |
| `io` | the adapter that writes a multiplexer's pages to a `std::io::Write` | `std` |

Nothing below `io` performs I/O, and nothing below `mux` allocates.

## Status

The writer is written and held to five readers; nothing is published. Reading is planned ([#1]). Speex is not mapped.

## Example

```rust
use oggoat::{
  comment::{Chapter, Comment},
  mapping::{Packet, opus},
  mux::{Codec, Muxer, Options, Track},
  page::Serial,
};

// An encoder's extradata: an `OpusHead` of two channels, a pre-skip
// of 312 samples, 48 kHz.
let extradata = b"OpusHead\x01\x02\x38\x01\x80\xBB\x00\x00\x00\x00\x00";
let fields = [("TITLE", "An example")];
let chapters = [Chapter::new(0, 0).with_title("The first")];
let track = Track::new(Serial::new(1), Codec::Opus(opus::Head::parse(extradata)?))
  .with_comment(Comment::new().with_fields(&fields).with_chapters(&chapters));

let mut muxer = Muxer::open(&[track], Options::default())?;
let mut out = Vec::new();
let mut pages = muxer.headers()?;
while let Some(page) = pages.next() {
  out.extend_from_slice(page.header());
  out.extend_from_slice(page.body());
}
drop(pages);

// A packet of 20 ms, as its encoder times it: the first begins the
// pre-skip before the stream's zero.
let mut pages = muxer.write(0, Packet::new(&[0xF8, 0xFF, 0xFE], -312, 960))?;
while let Some(page) = pages.next() {
  out.extend_from_slice(page.header());
  out.extend_from_slice(page.body());
}
drop(pages);

let mut pages = muxer.finish()?;
while let Some(page) = pages.next() {
  out.extend_from_slice(page.header());
  out.extend_from_slice(page.body());
}
```

`io::Writer` is the same over a sink, each call writing its pages. `page::LogicalStream` is the framing alone, for what brings its own packets and positions.

## What it holds itself to

- **No I/O in the core.** Every call answers pages as bytes; the caller writes them, to whatever it writes to.
- **Constant memory.** A muxer allocates a page buffer a track, one buffer for the header packets, its table and its report, at open, sized once. A packet allocates nothing, whatever its size: a page's worth of a large packet is handed out as the packet's own bytes, uncopied.
- **Fallible allocation.** Each allocation is asked for with `try_reserve_exact`, and its failure is `MuxOpenError::OutOfMemory`, not a panic and not an abort.
- **Positions made of the packets.** A granule position is what a reader seeks and trims by, so it is made of what the packet's own bytes say: an Opus packet's samples from its first byte, a FLAC frame's from its header, a Vorbis packet's from its mode and the setup header's block sizes, a video frame's kind from its first byte. A duration the caller states is held to them; a packet that states none (`Packet::without_duration`) lasts what it holds.
- **Refusals by name.** What a stream cannot state, or FFmpeg's reader would not read back as stated (times that disagree with a packet's samples, a gap in a sound stream's times, an Opus stream shorter than its pre-skip, a FLAC stream that begins anywhere but at zero, a short Vorbis block right after a long one that ends at zero, a video stream that opens on a frame that is not a key frame, a video frame after a gap that no layout has read at its time or that is longer than a page holds beside the frame before it, a video frame said to last nothing, a VP8 key frame inside a run of invisible frames, a frame that with the run of invisible frames before it is longer than a page holds, as no page may end inside the run, a video frame rate whose terms, reduced, pass 2³¹ − 1, a VP8 aspect ratio over zero, a Theora header longer than FFmpeg's reader keeps, an OpusHead longer than its version's fields, which opusfile refuses, or past a page, or of a channel count its mapping family does not have, a FLAC stream that holds more or fewer samples than its STREAMINFO states, where it states a number, length-prefixed extradata with bytes after its third packet, a chapter defined two ways, in one track's comment or across the tracks', a file with no packet to play, a first Opus stream with no packet and a pre-skip, which opusfile refuses) is refused before anything is changed, by a variant that names it, and the same packet, corrected, is taken. A video frame refused after a gap names the tick a frame is in step at, after the frame before it; every frame after the gap is refused the same until one is written there — of Theora, a packet of no bytes, which repeats the frame before; of VP8, which has none, a frame the encoder makes at that tick (refused once more where that frame itself follows a page read as zero or a run of two or more invisible frames, at the tick after it) — and then the frame is taken.
- **Nothing left out in silence.** What a muxer was handed and its pages do not hold, or FFmpeg's reader does not read as handed (the comment header in an encoder's extradata, a FLAC stream's other metadata blocks, a comment's value or chapter title cut at a NUL, a comment field FFmpeg's reader drops, merges with another, splits at a semicolon or reads as another picture, the times of a VP8 frame that is not shown, a video frame's duration other than a tick, a track that ended with no packet, a Vorbis track of one packet, which plays nothing, a Vorbis first packet, and an Opus or Vorbis last packet cut to no sample, whose duration FFmpeg's reader reads otherwise, an Opus channel mapping family opusfile does not open, an Opus or a Vorbis track after the file's first of its codec, which opusfile or libvorbisfile never opens, a FLAC STREAMINFO that states an MD5 beside no number of samples, a Theora frame rate written reduced, the order of a track's last pages where it ended late) is in its report, `Muxer::report`. A FLAC track after the first is not: libFLAC opens a FLAC stream by its serial number (`FLAC__stream_decoder_set_ogg_serial_number`), and the first where it is given none, so a player of a file of several opens each by its serial.
- **The sink is the caller's.** `io::Writer` takes its sink by value and hands it back whatever happens: with the report at a good end, and with the error where the table is refused, a track may not end, or the sink fails.

## What the caller owes it

- **Times in the stream's own clock.** A packet's time and duration count the track's ticks (`Codec::tick_rate`): samples for Vorbis and FLAC, frames for Theora and VP8, and **1/48000 of a second for Opus, whatever rate the encoder was fed**. An encoder that states another clock has its times converted by the caller — mediaio's clocks (`mediaio::time::Timebase::checked_rescale_with`) convert them exactly, each end of a packet on its own, as `tests/clock.rs` holds; times left unconverted disagree with the packets' samples and are refused by name.
- **A FLAC STREAMINFO of the samples written.** A STREAMINFO block states the samples of the stream and their MD5, and a reader takes the stream's length from it and libFLAC checks the samples it decodes against it. A caller that writes other samples than the block it was handed states — a stream cut short — restates it (`flac::StreamInfo::with_total_samples`): the samples written, or zero, and the MD5 zeroed, which states it is not known (RFC 9639, section 8.2), unless it knows the MD5 of exactly the samples it writes. The MD5 is not this crate's to count, which would mean decoding the frames; a number of samples the frames do not end at is refused by name.
- **A reader's stream numbers.** The streams' first pages are written in the order of the table a muxer is opened with, but a Theora track's come first, as the Theora specification has them (Appendix A.3.2): `Muxer::reader_index` names the stream a reader reads each track as.
- **Packets in the order of their times, and each track ended when its packets end.** A page held leaves once the other tracks' packets are a page's span past it, so pages lie in the order of their times; but a track's last page, and a video track's last frame, stay until the track ends. A track left for `Muxer::finish` to end after the others have gone on has them lie late, which the report names (`Uncarried::PagesLate`).

## Features

- `std` (default): `io`, and the detection at run time of the processor's carry-less multiply.
- `alloc`: `mux`. Without it the crate is `no_std` and allocates nothing: `crc`, `page`, `comment` and `mapping` over buffers the caller gives.

## The checksum

A page's CRC-32 (polynomial `0x04C11DB7`, not reflected) is folded by carry-less multiplication on x86 and x86_64 (`PCLMULQDQ`) and aarch64 (`PMULL`) from 64 bytes up, and by table below that and wherever the processor has neither. `crc::Road::taken` says which, and is the one asking that chooses it. `cargo bench --bench crc` measures the two beside each other, and `cargo test --release --lib crc::` holds both to the checksum's definition at every length a page has; a test build counts the runs folded, so that on a processor that has the multiply the laws fail where `crc::update` passes over it.

## Tests

The laws in `tests/` read what was written back through FFmpeg's Ogg demuxer and libavformat's API, opusfile, libvorbisfile, libFLAC, [symphonia] and the [`ogg`] crate, none of them a dependency of the library. Those that need FFmpeg look for `ffmpeg` and `ffprobe` on the `PATH`, or where `OGGOAT_FFMPEG` and `OGGOAT_FFPROBE` point, and one that finds no program, or a build without the encoder it needs, is skipped and says why. The libraries are read through four small programs, `ci/readers/`, which `ci/readers.sh` builds — opusfile's and libvorbisfile's against the libraries, libFLAC's against libFLAC 1.5.0 built from its release, libavformat's against the pinned FFmpeg's — and which `OGGOAT_OPUSFILE`, `OGGOAT_VORBISFILE`, `OGGOAT_FLAC` and `OGGOAT_AVFORMAT` point to; a law skips their reading, and says why, where they are not named. With `OGGOAT_READERS=required` a law that does not run, or skips a reader, fails: CI's `readers` lane sets it, over a pinned FFmpeg with every encoder the laws are about and the four readers built. opusfile and libvorbisfile read every file the laws write with an Opus or a Vorbis track — each its codec's first stream, the only one it opens — and hold it to the samples offered; libFLAC reads every FLAC track of a file the laws play, by its serial number, and checks the MD5 its STREAMINFO states. Which reader checks what, of which codec, is tabled at the head of `tests/readers.rs`.

#### License

`oggoat` is under the terms of both the MIT license and the
Apache License (Version 2.0).

See [LICENSE-APACHE](LICENSE-APACHE), [LICENSE-MIT](LICENSE-MIT) for details.

Copyright (c) 2026 FinDIT Studio authors.

[Github-url]: https://github.com/findit-studio/oggoat/
[CI-url]: https://github.com/findit-studio/oggoat/actions/workflows/ci.yml
[doc-url]: https://docs.rs/oggoat
[crates-url]: https://crates.io/crates/oggoat
[codecov-url]: https://app.codecov.io/gh/findit-studio/oggoat/
[#1]: https://github.com/findit-studio/oggoat/issues/1
[findit-studio/mediaio#97]: https://github.com/findit-studio/mediaio/issues/97
[symphonia]: https://crates.io/crates/symphonia
[`ogg`]: https://crates.io/crates/ogg
