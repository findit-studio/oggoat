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
| `picture` | a picture of a comment, made of an image's bytes | `core` |
| `mapping` | each codec's header packets and granule position rule: Opus, Vorbis, FLAC, Theora, VP8 | `core` |
| `mux` | the multiplexer: several streams, each packet placed by its mapping; allocates once, at open | `alloc` |
| `io` | the adapter that writes a multiplexer's pages to a `std::io::Write`, and seeks back where the sink seeks | `std` |

Nothing below `io` performs I/O, and nothing below `mux` allocates.

## Status

The writer is written and held to the readers below; nothing is published. Reading is planned ([#1]). Speex is not mapped.

## Example

```rust
use oggoat::{
  comment::{Chapter, Comment},
  mapping::{Packet, opus},
  mux::{Codec, Muxer, Options, Track},
  page::Serial,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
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

  // A packet of 20 ms, as its encoder times it: the first begins the
  // pre-skip before the stream's zero.
  let mut pages = muxer.write(0, Packet::new(&[0xF8, 0xFF, 0xFE], -312, 960))?;
  while let Some(page) = pages.next() {
    out.extend_from_slice(page.header());
    out.extend_from_slice(page.body());
  }

  let mut pages = muxer.finish()?;
  while let Some(page) = pages.next() {
    out.extend_from_slice(page.header());
    out.extend_from_slice(page.body());
  }
  Ok(())
}
```

`io::Writer` is the same over a sink, each call writing its pages. `page::LogicalStream` is the framing alone, for what brings its own packets and positions.

## Copying another file's tags

libvorbisfile and opusfile hand out a file's comment as its fields, each `NAME=value`, and a chapter and a picture are fields among them. Here they are not (`CommentRefusal::ChapterField`, `CommentRefusal::PictureField`): FFmpeg's reader makes a chapter or a picture of a field of their names and no tag, so a chapter is stated by its number and its start, and a picture by its image. This passes on every field of an ordinary file, read as libvorbisfile reads them:

```rust
use oggoat::{
  comment::{Chapter, Comment},
  picture::Picture,
};
use std::collections::BTreeMap;

/// A field's value out of base64 (RFC 4648, section 4).
fn base64(value: &str) -> Option<Vec<u8>> {
  let mut bytes = Vec::with_capacity(value.len() / 4 * 3);
  for group in value.trim_end_matches('=').as_bytes().chunks(4) {
    let mut word = 0;
    for (nth, &digit) in group.iter().enumerate() {
      let six = match digit {
        b'A'..=b'Z' => digit - b'A',
        b'a'..=b'z' => digit - b'a' + 26,
        b'0'..=b'9' => digit - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
      };
      word |= u32::from(six) << (18 - 6 * nth);
    }
    bytes.extend_from_slice(&word.to_be_bytes()[1..group.len()]);
  }
  Some(bytes)
}

/// The type, the description and the image of a picture block (RFC 9639,
/// section 8.8). The MIME type, the size, the depth and the count of
/// colours beside them are the image's own, and `Picture::from_image`
/// reads them of it.
fn picture(block: &[u8]) -> Option<(u32, &str, &[u8])> {
  fn part(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = bytes.split_first_chunk()?;
    rest.split_at_checked(u32::from_be_bytes(*len) as usize)
  }
  let (kind, rest) = block.split_first_chunk()?;
  let (_mime, rest) = part(rest)?;
  let (description, rest) = part(rest)?;
  let (image, _) = part(rest.get(16..)?)?;
  Some((u32::from_be_bytes(*kind), std::str::from_utf8(description).ok()?, image))
}

/// A chapter's number, and whether the field is its title's, of a name
/// `CHAPTERnnn` or `CHAPTERnnnNAME`.
fn chapter(name: &str) -> Option<(u16, bool)> {
  let name = name.to_ascii_uppercase();
  let number = name.strip_prefix("CHAPTER")?;
  let (number, title) = match number.strip_suffix("NAME") {
    Some(number) => (number, true),
    None => (number, false),
  };
  let digits = number.len() == 3 && number.bytes().all(|digit| digit.is_ascii_digit());
  digits.then_some((number.parse().ok()?, title))
}

/// A chapter's start, `HH:MM:SS.mmm`, in milliseconds.
fn start(value: &str) -> Option<u64> {
  let number = |at: std::ops::Range<usize>| value.get(at)?.parse::<u64>().ok();
  let (hours, minutes) = (number(0..2)?, number(3..5)?);
  let (seconds, ms) = (number(6..8)?, number(9..12)?);
  let laid = format!("{hours:02}:{minutes:02}:{seconds:02}.{ms:03}") == value;
  laid.then_some(((hours * 60 + minutes) * 60 + seconds) * 1000 + ms)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
  // What `ov_comment` gives of a file: its vendor string, and its fields.
  let vendor = "Xiph.Org libVorbis I 20200704 (Reducing Environment)";
  let read = [
    "TITLE=An example",
    "ARTIST=Somebody",
    "CHAPTER000=00:00:00.000",
    "CHAPTER000NAME=The first",
    "CHAPTER001=00:00:01.500",
    "CHAPTER001NAME=The second",
    "METADATA_BLOCK_PICTURE=AAAAAwAAAAlpbWFnZS9naWYAAAAJdGhlIGNvdmVyAAAAEAAAAAgAAAAYAAAABAAAABpH\
     SUY4OWEQAAgAgQAAAAAA////AAAAAAAAOw==",
  ];

  let (mut fields, mut blocks) = (Vec::new(), Vec::new());
  // The chapters by their numbers, the order a comment states them in.
  let mut chapters: BTreeMap<u16, (Option<u64>, Option<(&str, &str)>)> = BTreeMap::new();
  for field in read {
    let (name, value) = field.split_once('=').ok_or("a field of no name")?;
    if name.eq_ignore_ascii_case("METADATA_BLOCK_PICTURE") {
      blocks.push(base64(value).ok_or("a picture of no base64")?);
      continue;
    }
    match (chapter(name), start(value)) {
      (Some((number, true)), _) => chapters.entry(number).or_default().1 = Some((name, value)),
      (Some((number, false)), Some(at)) => chapters.entry(number).or_default().0 = Some(at),
      // A field like any other: a chapter's start of another layout too,
      // which the writer refuses by name where FFmpeg's reader reads one.
      _ => fields.push((name, value)),
    }
  }
  let chapters: Vec<Chapter<'_>> = chapters
    .into_iter()
    .filter_map(|(number, (start, title))| match (start, title) {
      (Some(start), None) => Some(Chapter::new(number, start)),
      (Some(start), Some((_, title))) => Some(Chapter::new(number, start).with_title(title)),
      // A title of no chapter is a tag to FFmpeg's reader, and one here.
      (None, title) => {
        fields.extend(title);
        None
      }
    })
    .collect();
  let pictures = blocks
    .iter()
    .map(|block| {
      let (kind, description, image) = picture(block).ok_or("a picture block cut short")?;
      Ok(Picture::from_image(kind, description, image)?)
    })
    .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;

  let comment = Comment::new()
    .with_vendor(vendor)
    .with_fields(&fields)
    .with_pictures(&pictures)
    .with_chapters(&chapters);

  // What is written is what was read: the same fields, and nothing beside
  // them. A chapter's name is written in capitals; names have no case.
  let mut written = vec![0; comment.encoded_len()?];
  comment.encode_into(&mut written)?;
  let mut bytes = 8 + vendor.len();
  for field in read {
    let field = [&(field.len() as u32).to_le_bytes()[..], field.as_bytes()].concat();
    assert!(written.windows(field.len()).any(|at| at.eq_ignore_ascii_case(&field)));
    bytes += field.len();
  }
  assert_eq!(written.len(), bytes);
  Ok(())
}
```

## Copying another file's packets

A packet demuxed by libavformat is written with the time and the duration its `AVPacket` has, or as `Packet::without_duration` where that duration is zero, which is an `AVPacket`'s word for one not known. Of Ogg, MP4 and FLAC's own files that is all there is to do, but for what follows:

- **An Ogg Vorbis file's short blocks after long ones** are timed late and short by libavformat's Ogg demuxer. Their ends are right, and the writer places them by those, and says so once a track (`Uncarried::VorbisPacketStarts`). There is nothing for the caller to do.
- **An Ogg Vorbis file whose sound lies on one page** — up to a second of it, of FFmpeg's writer — is timed late whole. Its first packet, which gives no sample and belongs before zero, is stated at zero, and everything after it a first packet's duration late, but for the last packet's end, which is right. The packets tell such a file: the first is at zero, and the stream's are all of one `AVPacket.pos`. With `D` the first packet's duration, the caller writes every packet `D` earlier than it is stated, each lasting what it states, but the last, which lasts `D` more than it states: counted modulo 2³², as a duration below zero is stated 2³² too great. A last packet stated with no time is written `D` before the end the packet before it states, lasting `D`. Written as it comes, such a file is refused by name at a last packet of a duration below zero, has no time to write one at that states none, and is otherwise taken as sound that begins late, which the report says (`Uncarried::VorbisLateStart`).
- **Matroska and WebM count milliseconds**, which state no sample. Of sound, the caller counts samples in their place: each packet begins where the one before it ended, which the codec's own rule answers of a packet that states no duration (`Timeline::place`, `Placed::end`), and lasts what it holds, the last less the samples its `AV_PKT_DATA_SKIP_SAMPLES` drops from its end. The count is held to the container's times:
  - it begins at `-initial_padding` only where the container's own first time is that, within the container's rounding, a tick of its clock. A track that was cut, or starts late, begins at the container's time;
  - a packet whose time is further from the count than that comes after a gap, and is written at the container's time, where it is refused by name (`PacketRefusal::Gap`). The count run over the gap would move all the sound after it. Two kinds of file are refused with no gap in their sound, as their times are not its: a WebM file whose muxer timed each Vorbis packet by its end, as Google's and older FFmpeg's do, wherever the block size changes; and a Vorbis track of mkvmerge's, whose first packet mkvmerge has last half of what the codec's rule has it last (`PacketRefusal::Overlap`). That is refused at the first packet after the first whose time the container states: the second, where each packet has a block of its own, or a whole lace later, where mkvmerge laces them, as libavformat counts the times inside a lace from its first. Of FFmpeg's test file `xiph_lacing.mka`, whose first eight packets are one lace, it is the ninth. Such times are put right where the file is read: the writer does not guess at them.

  Of video, each frame is written at the tick nearest its time, with no duration.
- **A range cut from a FLAC stream** is timed by the caller from zero, and keeps its frames as they are. Their numbers do not begin at zero, so it plays from its start in every reader, and libFLAC seeks in it elsewhere than asked or not at all: the report says so (`Uncarried::FlacNumberedFrom`).
- **A FLAC file past 2³¹ samples whose blocks vary in size** — twelve hours and more at 48 kHz, of Flake's writer; the reference encoder's and FFmpeg's blocks are of one size, whose frames number themselves and never reach it — is not handed over whole: libavformat's reader reads no frame's number of seven bytes, and hands every frame that codes one over in the packet of the last that does not. That packet is refused by name (`PacketRefusal::FlacSecondFrame`), and so is each such frame in a packet of its own (`PacketRefusal::FlacNumberUnread`), which FFmpeg does not decode. Everything before them is taken.

## What it holds itself to

- **No I/O in the core.** Every call answers pages as bytes; the caller writes them, to whatever it writes to.
- **Constant memory.** A muxer allocates a page buffer a track, one buffer for the header packets, its table and its report, at open, sized once. A packet allocates nothing, whatever its size: a page's worth of a large packet is handed out as the packet's own bytes, uncopied.
- **Fallible allocation.** Each allocation is asked for with `try_reserve_exact`, and its failure is `MuxOpenError::OutOfMemory`, not a panic and not an abort.
- **Positions made of the packets.** A granule position is what a reader seeks and trims by, so it is made of what the packet's own bytes say: an Opus packet's samples from its first byte, a FLAC frame's from its header, a Vorbis packet's from its mode and the setup header's block sizes, a video frame's kind from its first byte. A duration the caller states is held to them; a packet that states none (`Packet::without_duration`) lasts what it holds.
- **What is taken reads back as it was stated.** What FFmpeg 9.0's libavformat hands an application of a file, and opusfile, libvorbisfile and libFLAC of the streams of their codecs, is what the caller stated: a header's fields, every packet's bytes, time, duration and key flag, the samples, the tags, the chapters and the pictures. What one of them would hand back otherwise is refused or reported, by name.
- **Refusals by name.** What a stream cannot state, or a reader would misread, is refused before anything is changed, by a variant that says what it is and why: a track's headers (`HeaderRefusal`), its comment (`CommentRefusal`), a picture (`PictureRefusal`), the table (`MuxOpenError`), a packet (`PacketRefusal`), an end (`EndRefusal`). The same packet, corrected, is taken. A video frame refused after a gap names the tick a frame is to be written at first: of Theora, a packet of no bytes, which repeats the frame before it; of VP8, which has none, a frame its encoder makes there.
- **Nothing left out in silence.** What is taken, and a reader hands back otherwise, is in the report (`Muxer::report`, `Uncarried`): a field FFmpeg's reader renames, joins with another, cuts or drops; an Opus or a Vorbis track after the first of its codec, which opusfile or libvorbisfile never opens; the times of a VP8 frame that is never shown; a track whose last pages lie late; and what else `Uncarried` names. How many entries one call adds at most, a muxer says once its table is known (`Muxer::packet_entries_max`, `Muxer::end_entries_max`, `Muxer::finish_entries_max`), for a caller that copies them as they come.
- **Bounds.** A file is of a thousand streams at most, its pictures among them, which is what libavformat opens; a packet, and a comment, of 2³⁰ bytes; a sound stream's position is 2⁶² ticks at most.
- **The sink is the caller's.** `io::Writer` takes its sink by value and hands it back whatever happens: with the report at a good end, and with the error where the table is refused or the sink fails. An error from `Writer::finish` means the stream is not delivered: it names the stage it stopped at, and its report is of the stream the writer meant to write, never of what the sink holds.

## What the caller owes it

- **Times in the stream's own clock.** A packet's time and duration count the track's ticks (`Codec::tick_rate`): samples for Vorbis and FLAC, frames for Theora and VP8, and **1/48000 of a second for Opus, whatever rate the encoder was fed**. An encoder that states another clock has its times converted by the caller — mediaio's clocks (`mediaio::time::Timebase::checked_rescale_with`) convert them exactly, each end of a packet on its own, as `tests/clock.rs` holds; times left unconverted disagree with the packets' samples and are refused by name.
- **A FLAC STREAMINFO of the samples written.** A STREAMINFO block states the samples of the stream and their MD5; a reader takes the stream's length from it, and libFLAC checks what it decodes against it. Over a sink that seeks (`Writer::open_seekable`) the block is restated at the end, of the samples written. Over another, a caller that writes other samples than the block it was handed states restates it first (`flac::StreamInfo::with_total_samples`): the samples, or zero, and the MD5 of exactly those, or none. The MD5 is not this crate's to count, which would mean decoding the frames.
- **A sink nothing else moves.** From `Writer::open_seekable` to the end of `Writer::finish`, nothing but the writer moves the sink's position: each patch is a seek to its place, its bytes and one look at the position, and then a seek back to the end. A handle that shares the position breaks the contract; the writer may notice, and does not promise to.
- **A reader's stream numbers.** The streams' first pages are written in the order of the table a muxer is opened with, but a Theora track's come first, as the Theora specification has them (Appendix A.3.2): `Muxer::reader_index` names the stream a reader reads each track as.
- **Packets in the order of their times, and each track ended when its packets end.** A page held leaves once the other tracks' packets are a page's span past it, so pages lie in the order of their times; but a track's last page, and a video track's last frame, stay until the track ends. A track left for `Muxer::finish` to end after the others have gone on has them lie late, which the report names (`Uncarried::PagesLate`).

## Features

- `std` (default): `io`, and the detection at run time of the processor's carry-less multiply.
- `alloc`: `mux`. Without it the crate is `no_std` and allocates nothing: `crc`, `page`, `comment` and `mapping` over buffers the caller gives.

## The checksum

A page's CRC-32 (polynomial `0x04C11DB7`, not reflected) is folded by carry-less multiplication on x86 and x86_64 (`PCLMULQDQ`) and aarch64 (`PMULL`) from 64 bytes up, and by table below that and wherever the processor has neither. `crc::Road::taken` says which, and is the one asking that chooses it. `cargo bench --bench crc` measures the two beside each other, and `cargo test --release --lib crc::` holds both to the checksum's definition at every length a page has; a test build counts the runs folded, so that on a processor that has the multiply the laws fail where `crc::update` passes over it.

## Tests

The laws in `tests/` read what was written back through FFmpeg's Ogg demuxer and libavformat's API, opusfile, libvorbisfile, libFLAC, [symphonia] and the [`ogg`] crate, none of them a dependency of the library. Those that need FFmpeg look for `ffmpeg` and `ffprobe` on the `PATH`, or where `OGGOAT_FFMPEG` and `OGGOAT_FFPROBE` point, and one that finds no program, or a build without the encoder it needs, is skipped and says why. The libraries are read through four small programs, `ci/readers/`, which `ci/readers.sh` builds — opusfile's and libvorbisfile's against the libraries, libFLAC's against libFLAC 1.5.0 built from its release, libavformat's against the pinned FFmpeg's — and which `OGGOAT_OPUSFILE`, `OGGOAT_VORBISFILE`, `OGGOAT_FLAC` and `OGGOAT_AVFORMAT` point to; a law skips their reading, and says why, where they are not named. With `OGGOAT_READERS=required` a law that does not run, or skips a reader, fails: CI's `readers` lane sets it, over a pinned FFmpeg with every encoder the laws are about and the four readers built. opusfile and libvorbisfile read every file the laws write with an Opus or a Vorbis track — each its codec's first stream, the only one it opens — and hold it to the samples offered; libFLAC reads every FLAC track of a file the laws play, by its serial number, and checks the MD5 its STREAMINFO states. A FLAC stream is sought in as well as played, and what each seek returns is held to what the stream plays from there. One law copies ordinary files — of eight encoders and five containers, those the pinned FFmpeg does not make in `tests/media/` — as libavformat demuxes them, and holds each copy's sound or pictures, its clock, its times in seconds and its key frames to the file's. One attaches an image of every pixel format that FFmpeg's encoders of JPEG, GIF, BMP, TIFF and PNG take, and of every kind of still WebP. Two laws draw what they offer at random, packets and comments, and read all of it back; `OGGOAT_CASES` draws more. Which reader checks what, of which codec, is tabled at the head of `tests/readers.rs`.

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
