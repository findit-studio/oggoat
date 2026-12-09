//! The laws of the multiplexer ([`oggoat::mux`]) and of its adapter
//! ([`oggoat::io`]), over headers and packets made by hand
//! ([`support::synth`]): what it writes is read back by a reader made of
//! RFC 3533 alone and by the `ogg` crate's. The laws over an encoder's own
//! packets, read by FFmpeg and symphonia, are in `tests/readers.rs`.

mod support;

use std::time::Duration;

#[cfg(feature = "std")]
use oggoat::io::{WriteError, Writer};
use oggoat::{
  comment::{Chapter, Comment, CommentRefusal, VENDOR},
  mapping::{HeaderRefusal, Packet, PacketRefusal, flac, opus, theora, vorbis, vp8},
  mux::{Codec, MuxOpenError, MuxRefusal, Muxer, Options, Pages, Track},
  page::{BODY_BYTES_MAX, Serial},
};
use proptest::prelude::*;
use support::{RawStream, read_with_ogg_crate, synth};

/// The pre-skip of the Opus streams here: libopus's, at 48 kHz.
const PRE_SKIP: u16 = 312;
/// The key frame shift of the Theora streams here.
const SHIFT: u8 = 6;

/// A codec a track here is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
  Opus,
  Vorbis,
  Flac,
  Theora,
  Vp8,
}

const KINDS: [Kind; 5] = [
  Kind::Opus,
  Kind::Vorbis,
  Kind::Flac,
  Kind::Theora,
  Kind::Vp8,
];

/// The header bytes the tracks here borrow.
struct Material {
  opus: Vec<u8>,
  vorbis: [Vec<u8>; 2],
  flac: Vec<u8>,
  theora: [Vec<u8>; 2],
}

impl Material {
  fn new() -> Self {
    Self {
      opus: synth::opus_head(2, PRE_SKIP),
      vorbis: [
        synth::vorbis_identification(2, 44_100),
        synth::vorbis_setup(3000),
      ],
      flac: synth::flac_streaminfo(2, 96_000, 24),
      theora: [
        synth::theora_identification(320, 240, (30_000, 1001), SHIFT),
        synth::theora_setup(3000),
      ],
    }
  }

  fn codec(&self, kind: Kind) -> Codec<'_> {
    match kind {
      Kind::Opus => Codec::Opus(opus::Head::parse(&self.opus).expect("an OpusHead")),
      Kind::Vorbis => Codec::Vorbis(
        vorbis::Headers::new(&self.vorbis[0], &self.vorbis[1]).expect("Vorbis headers"),
      ),
      Kind::Flac => Codec::Flac(flac::StreamInfo::from_extradata(&self.flac).expect("STREAMINFO")),
      Kind::Theora => Codec::Theora(
        theora::Headers::new(&self.theora[0], &self.theora[1]).expect("Theora headers"),
      ),
      Kind::Vp8 => Codec::Vp8(vp8::Header::new(320, 240, (25, 1)).expect("a VP8 header")),
    }
  }

  /// The header packets the mapping of `kind` opens a stream with, its
  /// comment the bytes `comment` — each from the mapping's specification,
  /// not from the crate.
  fn headers(&self, kind: Kind, comment: &[u8]) -> Vec<Vec<u8>> {
    let around = |prefix: &[u8], suffix: &[u8]| [prefix, comment, suffix].concat();
    match kind {
      Kind::Opus => vec![self.opus.clone(), around(b"OpusTags", b"")],
      Kind::Vorbis => vec![
        self.vorbis[0].clone(),
        around(b"\x03vorbis", b"\x01"),
        self.vorbis[1].clone(),
      ],
      Kind::Flac => {
        // RFC 9639, section 10.1: the mapping's signature and version,
        // the count of the header packets after this one, the stream's
        // own signature and its STREAMINFO block; then the comment block,
        // the last, behind its type and its length.
        let mut first = b"\x7FFLAC\x01\x00\x00\x01fLaC\x00\x00\x00\x22".to_vec();
        first.extend_from_slice(&self.flac);
        let len = (comment.len() as u32).to_be_bytes();
        vec![first, around(&[0x84, len[1], len[2], len[3]], b"")]
      }
      Kind::Theora => vec![
        self.theora[0].clone(),
        around(b"\x81theora", b""),
        self.theora[1].clone(),
      ],
      Kind::Vp8 => {
        let mut first = b"OVP80\x01\x01\x00".to_vec();
        first.extend_from_slice(&320u16.to_be_bytes());
        first.extend_from_slice(&240u16.to_be_bytes());
        // An aspect ratio of 0:1 states none, as FFmpeg writes one it
        // does not know.
        first.extend_from_slice(&[0, 0, 0, 0, 0, 1]);
        first.extend_from_slice(&25u32.to_be_bytes());
        first.extend_from_slice(&1u32.to_be_bytes());
        vec![first, around(b"OVP80\x02\x20", b"")]
      }
    }
  }
}

/// A comment header's bytes, from the Vorbis I specification (section 5):
/// the vendor string and each field behind its length, the fields behind
/// their count.
fn comment_bytes(vendor: &str, fields: &[String]) -> Vec<u8> {
  let mut out = (vendor.len() as u32).to_le_bytes().to_vec();
  out.extend_from_slice(vendor.as_bytes());
  out.extend_from_slice(&(fields.len() as u32).to_le_bytes());
  for field in fields {
    out.extend_from_slice(&(field.len() as u32).to_le_bytes());
    out.extend_from_slice(field.as_bytes());
  }
  out
}

/// Writes every page `pages` hands out, and answers how many they were.
fn drain(mut pages: Pages<'_, '_>, out: &mut Vec<u8>) -> usize {
  let mut count = 0;
  while let Some(page) = pages.next() {
    out.extend_from_slice(page.header());
    out.extend_from_slice(page.body());
    count += 1;
  }
  count
}

fn write(
  muxer: &mut Muxer,
  track: usize,
  data: &[u8],
  pts: i64,
  duration: u64,
  out: &mut Vec<u8>,
) -> usize {
  let pages = muxer
    .write(track, Packet::new(data, pts, duration))
    .expect("a packet the muxer takes");
  drain(pages, out)
}

/// A muxer over one track of each of `kinds`, serial numbers from 100,
/// its header pages written.
fn opened(material: &Material, kinds: &[Kind], options: Options, out: &mut Vec<u8>) -> Muxer {
  let tracks: Vec<Track<'_>> = kinds
    .iter()
    .enumerate()
    .map(|(index, kind)| Track::new(Serial::new(100 + index as u32), material.codec(*kind)))
    .collect();
  let mut muxer = Muxer::open(&tracks, options).expect("a table");
  drain(muxer.headers().expect("header pages"), out);
  muxer
}

/// The streams of `bytes` by the reader of RFC 3533, in the order of
/// their serial numbers — and the `ogg` crate's reading, which must hold
/// the same packets at the same positions.
fn read_back(bytes: &[u8]) -> Vec<RawStream> {
  let mut streams = support::streams(&support::pages(bytes));
  let theirs = read_with_ogg_crate(bytes);
  assert_eq!(theirs.len(), streams.len());
  for ((serial, packets), stream) in theirs.iter().zip(&streams) {
    assert_eq!(*serial, stream.serial);
    assert_eq!(packets.len(), stream.packets.len());
    for (theirs, ours) in packets.iter().zip(&stream.packets) {
      assert_eq!(theirs.0, ours.data);
      assert_eq!(theirs.1, ours.granule);
    }
  }
  streams.sort_by_key(|stream| stream.serial);
  streams
}

/// **A stream opens with every track's first page, in the table's
/// order**, each holding its mapping's first header packet alone; then
/// each track's other headers, in that order, on pages of their own —
/// and every header packet is the one its mapping's specification
/// writes, the comment the track's own.
#[test]
fn a_stream_opens_with_every_tracks_first_page() {
  let material = Material::new();
  let kinds = [
    Kind::Opus,
    Kind::Theora,
    Kind::Vorbis,
    Kind::Vp8,
    Kind::Flac,
  ];
  let fields = [("TITLE", "a law"), ("ARTIST", "oggoat")];
  let chapters = [
    Chapter::new(0, 0).with_title("one"),
    Chapter::new(1, 61_500),
  ];
  let comment = Comment::new().with_fields(&fields).with_chapters(&chapters);
  let tracks: Vec<Track<'_>> = kinds
    .iter()
    .enumerate()
    .map(|(index, kind)| {
      Track::new(Serial::new(100 + index as u32), material.codec(*kind)).with_comment(comment)
    })
    .collect();
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  assert_eq!(muxer.tracks(), 5);
  assert!(muxer.headers_pending());
  let mut out = Vec::new();
  drain(muxer.headers().expect("header pages"), &mut out);
  assert!(!muxer.headers_pending());

  let pages = support::pages(&out);
  let serials: Vec<u32> = pages.iter().map(|page| page.serial).collect();
  // Every first page, then every track's other headers: the table's
  // order both times, so that track `n` reads back as stream `n`.
  assert_eq!(serials, [100, 101, 102, 103, 104, 100, 101, 102, 103, 104]);
  assert!(pages[..5].iter().all(|page| page.is_first()));
  assert!(pages.iter().all(|page| page.granule == 0));
  let header_bytes = out.len();

  // A packet of data in each track begins a page: no header shares one
  // with it.
  write(
    &mut muxer,
    0,
    &synth::opus_packet(1, 40),
    -i64::from(PRE_SKIP),
    960,
    &mut out,
  );
  write(
    &mut muxer,
    1,
    &synth::theora_frame(true, 2, 40),
    0,
    1,
    &mut out,
  );
  write(
    &mut muxer,
    2,
    &synth::vorbis_packet(3, 40),
    0,
    1024,
    &mut out,
  );
  write(
    &mut muxer,
    3,
    &synth::vp8_frame(true, true, 4, 40),
    0,
    1,
    &mut out,
  );
  write(&mut muxer, 4, &synth::flac_frame(5, 40), 0, 4096, &mut out);
  assert_eq!(
    out.len(),
    header_bytes,
    "each first packet is held on its page"
  );
  drain(muxer.finish().expect("an end"), &mut out);
  assert!(muxer.is_finished());

  let expected_comment = comment_bytes(
    VENDOR,
    &[
      "TITLE=a law".to_owned(),
      "ARTIST=oggoat".to_owned(),
      "CHAPTER000=00:00:00.000".to_owned(),
      "CHAPTER000NAME=one".to_owned(),
      "CHAPTER001=00:01:01.500".to_owned(),
    ],
  );
  let streams = read_back(&out);
  for (stream, kind) in streams.iter().zip(kinds) {
    let headers = material.headers(kind, &expected_comment);
    assert_eq!(stream.data()[..headers.len()], headers, "{kind:?}");
    assert_eq!(stream.packets.len(), headers.len() + 1, "{kind:?}");
    let data = stream.packets.last().expect("a packet");
    assert!(data.begins_page && data.ends_page, "{kind:?}");
    assert_eq!(data.first_page, stream.pages.len() - 1);
    assert!(stream.ended);
  }
}

/// **A comment past a page is continued across pages**, and reads back
/// whole: a header packet has no bound a page sets.
#[test]
#[cfg_attr(
  miri,
  ignore = "sums whole pages, which Miri interprets a byte at a time"
)]
fn a_comment_past_a_page_is_continued_across_pages() {
  let material = Material::new();
  let picture = "x".repeat(3 * BODY_BYTES_MAX + 7);
  let fields = [("METADATA_BLOCK_PICTURE", picture.as_str())];
  let comment = Comment::new().with_fields(&fields);
  for kind in KINDS {
    let track = Track::new(Serial::new(7), material.codec(kind)).with_comment(comment);
    let mut muxer = Muxer::open(&[track], Options::default()).expect("a table");
    let mut out = Vec::new();
    drain(muxer.headers().expect("header pages"), &mut out);
    drain(muxer.finish().expect("an end"), &mut out);
    let streams = read_back(&out);
    let expected = comment_bytes(VENDOR, &[format!("METADATA_BLOCK_PICTURE={picture}")]);
    let headers = material.headers(kind, &expected);
    assert_eq!(streams[0].data(), headers, "{kind:?}");
    assert!(streams[0].pages.len() >= 5, "{kind:?}");
    // No packet followed: the stream ends on a page of no segments.
    let last = streams[0].pages.last().expect("a page");
    assert!(last.is_last() && last.segments.is_empty(), "{kind:?}");
  }
}

/// **A page spans the page duration, and no more**: a second by default,
/// whatever the options say otherwise, and with no rule a page is filled.
#[test]
fn a_page_spans_the_page_duration() {
  let material = Material::new();
  let on_pages = |options: Options| {
    let mut out = Vec::new();
    let mut muxer = opened(&material, &[Kind::Opus], options, &mut out);
    for index in 0..120u64 {
      let pts = (index * 960) as i64 - i64::from(PRE_SKIP);
      write(
        &mut muxer,
        0,
        &synth::opus_packet(index, 30),
        pts,
        960,
        &mut out,
      );
    }
    drain(muxer.finish().expect("an end"), &mut out);
    let streams = read_back(&out);
    streams[0].pages[2..]
      .iter()
      .map(|page| page.segments.len())
      .collect::<Vec<_>>()
  };
  // Fifty packets of 20 ms are a second.
  assert_eq!(on_pages(Options::default()), [50, 50, 20]);
  assert_eq!(
    on_pages(Options::new().with_page_duration(Duration::from_millis(500))),
    [25, 25, 25, 25, 20]
  );
  assert_eq!(
    on_pages(Options::new().with_page_duration(Duration::ZERO)),
    [120]
  );
  // 30 bytes a packet: the seventh brings a page past 200.
  assert_eq!(
    on_pages(
      Options::new()
        .with_page_duration(Duration::ZERO)
        .with_page_bytes(200)
    )[..3],
    [7, 7, 7]
  );
  assert_eq!(Options::default().page_duration(), Duration::from_secs(1));
  assert_eq!(Options::default().page_bytes(), usize::MAX);
}

/// **A key frame begins a page, and stands alone on it**, in Theora and
/// in VP8, and so does the frame after a gap in the times: a reader that
/// seeks lands on a page whose position names the frame it wants.
#[test]
fn a_key_frame_stands_alone_on_its_page() {
  let material = Material::new();
  // A key frame; whether the frame is one, and the time it is shown at.
  let frames = [
    (true, 0),
    (false, 1),
    (false, 2),
    (true, 3),
    (false, 4),
    (false, 5),
    (false, 9),
    (false, 10),
    (false, 11),
  ];
  for kind in [Kind::Theora, Kind::Vp8] {
    let mut out = Vec::new();
    let options = Options::new().with_page_duration(Duration::ZERO);
    let mut muxer = opened(&material, &[kind], options, &mut out);
    for (index, (key, pts)) in frames.into_iter().enumerate() {
      let data = match kind {
        Kind::Theora => synth::theora_frame(key, index as u64, 50),
        _ => synth::vp8_frame(key, true, index as u64, 50),
      };
      write(&mut muxer, 0, &data, pts, 1, &mut out);
    }
    drain(muxer.finish().expect("an end"), &mut out);
    let streams = read_back(&out);
    let headers = if kind == Kind::Theora { 3 } else { 2 };
    let packets = &streams[0].packets[headers..];
    let alone: Vec<bool> = packets
      .iter()
      .map(|packet| packet.begins_page && packet.ends_page)
      .collect();
    assert_eq!(
      alone,
      [true, false, false, true, false, false, true, false, false],
      "{kind:?}"
    );
    let begins: Vec<bool> = packets.iter().map(|packet| packet.begins_page).collect();
    assert_eq!(
      begins,
      [true, true, false, true, true, false, true, true, false],
      "{kind:?}"
    );
  }
}

/// **A refused call changes nothing, and is named**: before the headers,
/// after them, of a track the table lacks, of a packet its mapping or the
/// framing cannot place, of a track that has ended, after the end — and
/// the muxer writes, byte for byte, what it writes where none was made.
#[test]
fn a_refused_call_changes_nothing() {
  let material = Material::new();
  let run = |with_refusals: bool| {
    let tracks = [
      Track::new(Serial::new(1), material.codec(Kind::Opus)),
      Track::new(Serial::new(2), material.codec(Kind::Theora)),
    ];
    let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
    let mut out = Vec::new();
    let refused = |muxer: &mut Muxer, track: usize, data: &[u8], pts: i64, duration: u64| {
      muxer
        .write(track, Packet::new(data, pts, duration))
        .map(|_| ())
        .expect_err("a refusal")
    };
    let packet = synth::opus_packet(1, 30);
    if with_refusals {
      assert_eq!(
        refused(&mut muxer, 0, &packet, 0, 960),
        MuxRefusal::HeadersPending
      );
      assert_eq!(
        muxer.end_track(0).map(|_| ()),
        Err(MuxRefusal::HeadersPending)
      );
      assert_eq!(muxer.finish().map(|_| ()), Err(MuxRefusal::HeadersPending));
    }
    drain(muxer.headers().expect("header pages"), &mut out);
    if with_refusals {
      assert_eq!(muxer.headers().map(|_| ()), Err(MuxRefusal::HeadersWritten));
      assert_eq!(
        refused(&mut muxer, 2, &packet, 0, 960),
        MuxRefusal::UnknownTrack {
          track: 2,
          tracks: 2
        }
      );
      assert_eq!(
        muxer.end_track(9).map(|_| ()),
        Err(MuxRefusal::UnknownTrack {
          track: 9,
          tracks: 2
        })
      );
      // An inter frame cannot open a video stream.
      assert_eq!(
        refused(&mut muxer, 1, &synth::theora_frame(false, 0, 9), 0, 1),
        MuxRefusal::Packet {
          track: 1,
          refusal: PacketRefusal::StartsOnInterFrame
        }
      );
      assert_eq!(
        refused(&mut muxer, 0, &[], 0, 960),
        MuxRefusal::Packet {
          track: 0,
          refusal: PacketRefusal::OpusPacket
        }
      );
    }
    write(&mut muxer, 0, &packet, -i64::from(PRE_SKIP), 960, &mut out);
    write(
      &mut muxer,
      1,
      &synth::theora_frame(true, 0, 90),
      0,
      1,
      &mut out,
    );
    if with_refusals {
      // A gap in an Opus stream's times has no position.
      assert_eq!(
        refused(&mut muxer, 0, &packet, 5000, 960),
        MuxRefusal::Packet {
          track: 0,
          refusal: PacketRefusal::OpusGap {
            expected: 1920,
            offered: 5000 + 960 + u64::from(PRE_SKIP),
          }
        }
      );
      assert_eq!(
        refused(&mut muxer, 1, &synth::theora_frame(false, 1, 9), 0, 1),
        MuxRefusal::Packet {
          track: 1,
          refusal: PacketRefusal::FrameRepeated { end: 1 }
        }
      );
    }
    write(
      &mut muxer,
      0,
      &packet,
      960 - i64::from(PRE_SKIP),
      960,
      &mut out,
    );
    write(
      &mut muxer,
      1,
      &synth::theora_frame(false, 1, 90),
      1,
      1,
      &mut out,
    );
    let last = muxer.end_track(0).expect("the track's last page");
    assert!(last.is_last());
    out.extend_from_slice(last.header());
    out.extend_from_slice(last.body());
    if with_refusals {
      assert_eq!(
        refused(&mut muxer, 0, &packet, 1920 - i64::from(PRE_SKIP), 960),
        MuxRefusal::TrackEnded { track: 0 }
      );
      assert_eq!(
        muxer.end_track(0).map(|_| ()),
        Err(MuxRefusal::TrackEnded { track: 0 })
      );
    }
    assert_eq!(muxer.is_ended(0), Some(true));
    assert_eq!(muxer.is_ended(1), Some(false));
    write(
      &mut muxer,
      1,
      &synth::theora_frame(false, 2, 90),
      2,
      1,
      &mut out,
    );
    drain(muxer.finish().expect("an end"), &mut out);
    if with_refusals {
      assert_eq!(refused(&mut muxer, 1, &packet, 3, 1), MuxRefusal::Finished);
      assert_eq!(muxer.end_track(1).map(|_| ()), Err(MuxRefusal::Finished));
      assert_eq!(muxer.finish().map(|_| ()), Err(MuxRefusal::Finished));
      assert_eq!(muxer.headers().map(|_| ()), Err(MuxRefusal::Finished));
    }
    out
  };
  let (with, without) = (run(true), run(false));
  assert_eq!(with, without);
  let streams = read_back(&with);
  assert_eq!(streams[0].packets.len(), 2 + 2);
  assert_eq!(streams[1].packets.len(), 3 + 3);
  assert!(streams.iter().all(|stream| stream.ended));
}

/// **Pages left unread fail the muxer**: a call's pages dropped before
/// the last leave the stream cut, and every later call is refused by
/// name.
#[test]
fn pages_left_unread_fail_the_muxer() {
  let material = Material::new();
  let failed = |muxer: &mut Muxer| {
    assert_eq!(
      muxer.write(0, Packet::new(&[0xF8], 0, 960)).map(|_| ()),
      Err(MuxRefusal::Failed)
    );
    assert_eq!(muxer.end_track(0).map(|_| ()), Err(MuxRefusal::Failed));
    assert_eq!(muxer.finish().map(|_| ()), Err(MuxRefusal::Failed));
    assert_eq!(muxer.headers().map(|_| ()), Err(MuxRefusal::Failed));
    assert!(muxer.is_failed());
    assert!(!muxer.is_finished());
  };
  let track = Track::new(Serial::new(1), material.codec(Kind::Opus));

  // The header pages, one read of two.
  let mut muxer = Muxer::open(&[track], Options::default()).expect("a table");
  let mut pages = muxer.headers().expect("header pages");
  assert!(pages.next().is_some());
  drop(pages);
  failed(&mut muxer);

  // A packet's pages, never asked for.
  let mut out = Vec::new();
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  drop(muxer.write(0, Packet::new(&synth::opus_packet(1, 9), 0, 960)));
  failed(&mut muxer);

  // The last pages, never asked for.
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  drop(muxer.finish());
  failed(&mut muxer);
}

/// **The end comes track by track, in the order of their last packets**:
/// a track of no packet first, on a page of no segments; and each page
/// that ends a track is the page of its last packet.
#[test]
fn the_end_comes_in_the_order_of_the_last_packets() {
  let material = Material::new();
  let kinds = [Kind::Theora, Kind::Opus, Kind::Vorbis, Kind::Flac];
  let mut out = Vec::new();
  let mut muxer = opened(&material, &kinds, Options::default(), &mut out);
  // Theora ends at three frames of 29.97 fps, 100.1 ms; Opus at 40 ms;
  // Vorbis at 2048 samples of 44.1 kHz, 46.4 ms; FLAC takes nothing.
  for frame in 0..3 {
    write(
      &mut muxer,
      0,
      &synth::theora_frame(frame == 0, frame, 20),
      frame as i64,
      1,
      &mut out,
    );
  }
  for index in 0..2i64 {
    write(
      &mut muxer,
      1,
      &synth::opus_packet(7, 20),
      index * 960 - i64::from(PRE_SKIP),
      960,
      &mut out,
    );
    write(
      &mut muxer,
      2,
      &synth::vorbis_packet(8, 20),
      index * 1024,
      1024,
      &mut out,
    );
  }
  let before = support::pages(&out).len();
  assert_eq!(drain(muxer.finish().expect("an end"), &mut out), 4);
  let pages = support::pages(&out);
  let last: Vec<(u32, bool, usize, u64)> = pages[before..]
    .iter()
    .map(|page| {
      (
        page.serial,
        page.is_last(),
        page.segments.len(),
        page.granule,
      )
    })
    .collect();
  assert_eq!(
    last,
    [
      (103, true, 0, 0),
      (101, true, 2, 1920),
      (102, true, 2, 2048),
      // The last frame is two past its key frame, the first.
      (100, true, 2, 1 << SHIFT | 2),
    ]
  );
  read_back(&out);
}

/// **A table a muxer cannot open is refused by name**, and nothing is
/// held: no track, a serial number stated twice, a comment or a header
/// its mapping cannot write.
#[test]
fn a_table_a_muxer_cannot_open_is_refused_by_name() {
  let material = Material::new();
  let open = |tracks: &[Track<'_>]| Muxer::open(tracks, Options::default()).map(|_| ());
  assert_eq!(open(&[]), Err(MuxOpenError::NoTracks));
  let opus = Track::new(Serial::new(5), material.codec(Kind::Opus));
  let vorbis = Track::new(Serial::new(6), material.codec(Kind::Vorbis));
  let flac = Track::new(Serial::new(5), material.codec(Kind::Flac));
  assert_eq!(
    open(&[opus, vorbis, flac]),
    Err(MuxOpenError::SerialRepeated {
      first: 0,
      track: 2,
      serial: Serial::new(5)
    })
  );
  let fields = [("TITLE", "fine"), ("NOT=A NAME", "refused")];
  let comment = Comment::new().with_fields(&fields);
  assert_eq!(
    open(&[opus, vorbis.with_comment(comment)]),
    Err(MuxOpenError::Comment {
      track: 1,
      refusal: CommentRefusal::FieldName { index: 1 }
    })
  );
  // A FLAC metadata block states its length in 24 bits. Miri is spared
  // the sixteen megabytes it would walk a byte at a time.
  if !cfg!(miri) {
    let long = "x".repeat(1 << 24);
    let fields = [("LYRICS", long.as_str())];
    let comment = Comment::new().with_fields(&fields);
    let flac = Track::new(Serial::new(7), material.codec(Kind::Flac)).with_comment(comment);
    let refused = open(&[opus, flac]);
    assert!(
      matches!(
        refused,
        Err(MuxOpenError::Header {
          track: 1,
          refusal: HeaderRefusal::FlacCommentTooLong { .. }
        })
      ),
      "{refused:?}"
    );
    // The same comment is one Opus's header states.
    assert_eq!(open(&[opus.with_comment(comment)]), Ok(()));
  }
  assert_eq!(
    format!(
      "{}",
      MuxOpenError::SerialRepeated {
        first: 0,
        track: 2,
        serial: Serial::new(5)
      }
    ),
    "tracks 0 and 2 both state the serial number 0x00000005"
  );
}

/// A sink that takes `room` bytes and then fails.
#[cfg(feature = "std")]
struct Failing {
  taken: Vec<u8>,
  room: usize,
}

#[cfg(feature = "std")]
impl std::io::Write for Failing {
  fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
    if self.room == 0 {
      return Err(std::io::Error::other("the sink is full"));
    }
    let take = bytes.len().min(self.room);
    self.taken.extend_from_slice(&bytes[..take]);
    self.room -= take;
    Ok(take)
  }

  fn flush(&mut self) -> std::io::Result<()> {
    Ok(())
  }
}

/// **The adapter writes the muxer's pages, and nothing else**: the same
/// bytes as the pages read by hand, their count what each track's counts
/// sum to — and a refusal writes no byte.
#[cfg(feature = "std")]
#[test]
fn the_adapter_writes_the_muxers_pages_and_nothing_else() {
  let material = Material::new();
  let kinds = [Kind::Vp8, Kind::Vorbis];
  // Fewer under Miri, which sums every page a byte at a time.
  let (frames, audio) = if cfg!(miri) { (6, 10) } else { (40, 70) };
  let frames: Vec<Vec<u8>> = (0..frames)
    .map(|index| synth::vp8_frame(index % 12 == 0, true, index, 700))
    .collect();
  let audio: Vec<Vec<u8>> = (0..audio)
    .map(|index| synth::vorbis_packet(100 + index, 90))
    .collect();

  let mut by_hand = Vec::new();
  let mut muxer = opened(&material, &kinds, Options::default(), &mut by_hand);
  let tracks: Vec<Track<'_>> = kinds
    .iter()
    .enumerate()
    .map(|(index, kind)| Track::new(Serial::new(100 + index as u32), material.codec(*kind)))
    .collect();
  let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
  assert_eq!(writer.get_ref(), &by_hand);

  let (mut frame, mut block) = (0usize, 0usize);
  while frame < frames.len() || block < audio.len() {
    // Whichever ends first: a frame of 25 fps, or 1024 samples of 44.1 kHz.
    let video_next = block == audio.len()
      || (frame < frames.len() && (frame + 1) * 44_100 <= (block + 1) * 1024 * 25);
    if video_next {
      write(&mut muxer, 0, &frames[frame], frame as i64, 1, &mut by_hand);
      writer
        .write(0, Packet::new(&frames[frame], frame as i64, 1))
        .expect("a frame");
      frame += 1;
    } else {
      let pts = block as i64 * 1024;
      write(&mut muxer, 1, &audio[block], pts, 1024, &mut by_hand);
      writer
        .write(1, Packet::new(&audio[block], pts, 1024))
        .expect("a block");
      block += 1;
    }
  }
  // A refusal reaches the sink with no byte.
  let before = writer.written();
  assert!(matches!(
    writer.write(1, Packet::new(&audio[0], 0, 1024)),
    Err(WriteError::Refused(MuxRefusal::Packet {
      track: 1,
      refusal: PacketRefusal::TimeWentBack { .. }
    }))
  ));
  assert!(matches!(
    writer.end_track(5),
    Err(WriteError::Refused(MuxRefusal::UnknownTrack {
      track: 5,
      tracks: 2
    }))
  ));
  assert_eq!(writer.written(), before);

  let last = muxer.end_track(1).expect("a last page");
  by_hand.extend_from_slice(last.header());
  by_hand.extend_from_slice(last.body());
  writer.end_track(1).expect("an end");
  drain(muxer.finish().expect("an end"), &mut by_hand);
  // What the sink has taken is every page handed out so far.
  let counted: u64 = (0..2)
    .map(|track| writer.muxer().counts(track).expect("a track").bytes)
    .sum();
  assert_eq!(writer.written(), counted);
  let sink = writer.finish().expect("an end");
  assert_eq!(sink, by_hand);
  let total: u64 = (0..2)
    .map(|track| muxer.counts(track).expect("a track").bytes)
    .sum();
  assert_eq!(total, sink.len() as u64);
  let streams = read_back(&sink);
  assert_eq!(streams[0].packets.len(), 2 + frames.len());
  assert_eq!(streams[1].packets.len(), 3 + audio.len());
  assert_eq!(
    muxer.counts(1).expect("a track").packets,
    3 + audio.len() as u64
  );
  assert_eq!(muxer.serial(1), Some(Serial::new(101)));
  assert_eq!(muxer.counts(2), None);
  assert_eq!(
    muxer.last_position(1).map(|position| position.get()),
    Some(audio.len() as u64 * 1024)
  );
}

/// **A sink that fails ends the output there**: the error is handed back,
/// and every later call is refused by name — at the table, in the
/// headers, in a packet's pages and at the end.
#[cfg(feature = "std")]
#[test]
#[cfg_attr(
  miri,
  ignore = "sums whole pages, which Miri interprets a byte at a time"
)]
fn a_sink_that_fails_ends_the_output_there() {
  let material = Material::new();
  let tracks = [Track::new(Serial::new(1), material.codec(Kind::Vorbis))];
  let sink = |room: usize| Failing {
    taken: Vec::new(),
    room,
  };
  // In the header pages: the table was good, the sink was not.
  assert!(matches!(
    Writer::open(sink(100), &tracks, Options::default()),
    Err(WriteError::Io(_))
  ));
  // A table that is refused reaches the sink with no byte.
  assert!(matches!(
    Writer::open(sink(0), &[], Options::default()),
    Err(WriteError::Open(MuxOpenError::NoTracks))
  ));

  let failed = |writer: &mut Writer<Failing>| {
    assert!(matches!(
      writer.write(0, Packet::new(b"\0", 1 << 40, 64)),
      Err(WriteError::Refused(MuxRefusal::Failed))
    ));
    assert!(matches!(
      writer.end_track(0),
      Err(WriteError::Refused(MuxRefusal::Failed))
    ));
  };
  let headers = {
    let mut out = Vec::new();
    opened(&material, &[Kind::Vorbis], Options::default(), &mut out);
    out.len()
  };

  // In a packet's pages.
  let big = synth::vorbis_packet(1, 3 * BODY_BYTES_MAX);
  let mut writer =
    Writer::open(sink(headers + 70_000), &tracks, Options::default()).expect("a table");
  writer
    .write(0, Packet::new(b"\0small", 0, 64))
    .expect("a packet");
  let error = writer
    .write(0, Packet::new(&big, 64, 64))
    .expect_err("a full sink");
  assert!(matches!(error, WriteError::Io(_)), "{error}");
  assert_eq!(error.to_string(), "the sink failed: the sink is full");
  failed(&mut writer);
  assert!(matches!(
    writer.finish(),
    Err(WriteError::Refused(MuxRefusal::Failed))
  ));

  // At a track's last page.
  let mut writer = Writer::open(sink(headers), &tracks, Options::default()).expect("a table");
  writer
    .write(0, Packet::new(b"\0held", 0, 64))
    .expect("a packet");
  assert!(matches!(writer.end_track(0), Err(WriteError::Io(_))));
  failed(&mut writer);

  // At the end.
  let mut writer = Writer::open(sink(headers), &tracks, Options::default()).expect("a table");
  writer
    .write(0, Packet::new(b"\0held", 0, 64))
    .expect("a packet");
  assert_eq!(writer.written(), headers as u64);
  assert!(matches!(writer.finish(), Err(WriteError::Io(_))));
}

/// A track's packets as a property makes them, and the position its
/// mapping's specification gives each.
struct Model {
  kind: Kind,
  /// The packets written: their bytes, and their position.
  written: Vec<(Vec<u8>, u64)>,
  /// Where the next packet begins, in ticks.
  next: i64,
  /// The frame count of the last key frame.
  key: u64,
}

impl Model {
  fn new(kind: Kind) -> Self {
    Self {
      kind,
      written: Vec::new(),
      next: match kind {
        Kind::Opus => -i64::from(PRE_SKIP),
        _ => 0,
      },
      key: 0,
    }
  }

  /// The next packet: its bytes, its time and its duration.
  fn packet(&mut self, len: usize, key: bool, long: bool, seed: u64) -> (Vec<u8>, i64, u64) {
    let pts = self.next;
    let first = self.written.is_empty();
    let (data, duration, position) = match self.kind {
      Kind::Opus => {
        // RFC 7845, section 4: the samples through the packet's end, the
        // pre-skip among them.
        let position = (pts + 960 + i64::from(PRE_SKIP)) as u64;
        // One frame holds 1275 bytes at most (RFC 6716, section 3.2.1).
        (synth::opus_packet(seed, len.min(1275)), 960, position)
      }
      Kind::Vorbis | Kind::Flac => {
        let duration = if long { 4096 } else { 576 };
        let data = if self.kind == Kind::Vorbis {
          synth::vorbis_packet(seed, len)
        } else {
          synth::flac_frame(seed, len)
        };
        (data, duration, pts as u64 + duration)
      }
      Kind::Theora => {
        // The Theora specification, A.2.3: the count of the frame's key
        // frame above the shift, the frames since it below.
        let count = pts as u64 + 1;
        let key = key || first || count - self.key == (1 << SHIFT) - 1;
        if key {
          self.key = count;
        }
        let position = self.key << SHIFT | (count - self.key);
        (synth::theora_frame(key, seed, len), 1, position)
      }
      Kind::Vp8 => {
        // The frames through this one above bit 32; a shown frame's three
        // at bit 30; the frames since the key frame at bit 3.
        let count = pts as u64 + 1;
        let key = key || first;
        if key {
          self.key = count;
        }
        let position = count << 32 | 3 << 30 | (count - self.key) << 3;
        (synth::vp8_frame(key, true, seed, len), 1, position)
      }
    };
    self.next += duration as i64;
    self.written.push((data.clone(), position));
    (data, pts, duration)
  }

  fn headers(&self) -> usize {
    match self.kind {
      Kind::Vorbis | Kind::Theora => 3,
      _ => 2,
    }
  }
}

fn kind() -> impl Strategy<Value = Kind> {
  prop::sample::select(KINDS.to_vec())
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(if cfg!(miri) { 2 } else { 64 }))]

  /// **Any tracks' packets, in any order, read back as written**: each
  /// track's headers and packets, by both readers, each page stating the
  /// position its mapping's specification gives the last packet it
  /// completes; a video track's key frames alone on their pages; every
  /// track ended; the counts what was written.
  #[test]
  #[cfg_attr(miri, ignore = "the lengths this draws take Miri hours")]
  fn any_tracks_packets_in_any_order_read_back_as_written(
    kinds in prop::collection::vec(kind(), 1..=5),
    steps in prop::collection::vec(
      (0usize..5, prop_oneof![8 => 1usize..=400, 1 => 60_000usize..=140_000], prop::bool::weighted(0.15), any::<bool>()),
      0..80,
    ),
    page_millis in prop_oneof![Just(0u64), Just(40), Just(1000)],
    page_bytes in prop_oneof![Just(usize::MAX), Just(1000usize)],
  ) {
    let material = Material::new();
    let options = Options::new()
      .with_page_duration(Duration::from_millis(page_millis))
      .with_page_bytes(page_bytes);
    let mut out = Vec::new();
    let mut muxer = opened(&material, &kinds, options, &mut out);
    let mut models: Vec<Model> = kinds.iter().map(|kind| Model::new(*kind)).collect();
    for (seed, (track, len, key, long)) in steps.into_iter().enumerate() {
      let track = track % kinds.len();
      let (data, pts, duration) = models[track].packet(len, key, long, seed as u64);
      write(&mut muxer, track, &data, pts, duration, &mut out);
    }
    drain(muxer.finish().expect("an end"), &mut out);

    let streams = read_back(&out);
    prop_assert_eq!(streams.len(), kinds.len());
    let mut bytes = 0;
    for (track, (stream, model)) in streams.iter().zip(&models).enumerate() {
      prop_assert_eq!(stream.serial, 100 + track as u32);
      prop_assert!(stream.ended);
      let headers = model.headers();
      prop_assert_eq!(stream.packets.len(), headers + model.written.len());
      let packets = &stream.packets[headers..];
      for (index, (packet, (data, _))) in packets.iter().zip(&model.written).enumerate() {
        prop_assert_eq!(&packet.data, data, "track {} packet {}", track, index);
        // A page states the position of the last packet it completes.
        let last_on_page = packets
          .iter()
          .zip(&model.written)
          .rfind(|(other, _)| other.last_page == packet.last_page)
          .map(|(_, (_, position))| *position);
        prop_assert_eq!(Some(packet.granule), last_on_page, "track {} packet {}", track, index);
        let key = match model.kind {
          Kind::Theora => data[0] & 0x40 == 0,
          Kind::Vp8 => data[0] & 1 == 0,
          _ => false,
        };
        if key {
          prop_assert!(packet.begins_page && packet.ends_page, "track {} key frame {}", track, index);
        }
        if packet.first_page != packet.last_page {
          prop_assert!(packet.begins_page, "track {} packet {}", track, index);
        }
      }
      // No header shares a page with a packet of data.
      if let Some(first) = packets.first() {
        prop_assert!(first.begins_page);
        prop_assert!(stream.packets[headers - 1].ends_page);
      }
      let counts = muxer.counts(track).expect("a track");
      prop_assert_eq!(counts.packets as usize, stream.packets.len());
      prop_assert_eq!(counts.pages as usize, stream.pages.len());
      bytes += counts.bytes;
    }
    prop_assert_eq!(bytes, out.len() as u64);
  }
}
