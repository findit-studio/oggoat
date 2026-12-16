//! The laws of the multiplexer ([`oggoat::mux`]) and of its adapter
//! ([`oggoat::io`]), over headers and packets made by hand
//! ([`support::synth`]): what it writes is read back by a reader made of
//! RFC 3533 alone and by the `ogg` crate's. The laws over an encoder's own
//! packets, read by FFmpeg and symphonia, are in `tests/readers.rs`.

mod support;

use std::time::Duration;

#[cfg(feature = "std")]
use oggoat::io::{Stage, WriteError, Writer};
use oggoat::{
  comment::{Chapter, Comment, CommentAt, CommentLoss, CommentRefusal, VENDOR},
  mapping::{EndRefusal, HeaderRefusal, Packet, PacketRefusal, flac, opus, theora, vorbis, vp8},
  mux::{Codec, MuxOpenError, MuxRefusal, Muxer, Options, Pages, Sink, Track, Uncarried},
  page::{BODY_BYTES_MAX, Serial},
  picture::Picture,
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
  write_packet(muxer, track, Packet::new(data, pts, duration), out)
}

/// [`write`], of a packet as it is: it adds no more entries to the report
/// than the muxer says one does.
fn write_packet(muxer: &mut Muxer, track: usize, packet: Packet<'_>, out: &mut Vec<u8>) -> usize {
  let before = muxer.report().uncarried().len();
  let pages = muxer
    .write(track, packet)
    .unwrap_or_else(|refusal| panic!("a packet the muxer takes: {refusal}"));
  let pages = drain(pages, out);
  let added = &muxer.report().uncarried()[before..];
  assert!(added.len() <= muxer.packet_entries_max(), "{added:?}");
  pages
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
/// order but a Theora track's first**, each holding its mapping's first
/// header packet alone — Theora's specification has a Theora stream's
/// first page open the group (Appendix A.3.2) — then each track's other
/// headers, in that order, on pages of their own; a reader reads each
/// track as the stream [`Muxer::reader_index`] names. Every header packet
/// is the one its mapping's specification writes, the comment the
/// track's own.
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
  let mut out = Vec::new();
  drain(muxer.headers().expect("header pages"), &mut out);

  let pages = support::pages(&out);
  let serials: Vec<u32> = pages.iter().map(|page| page.serial).collect();
  // Every first page, then every track's other headers: the Theora
  // track's first, the rest in the table's order, both times.
  assert_eq!(serials, [101, 100, 102, 103, 104, 101, 100, 102, 103, 104]);
  let read_as: Vec<Option<usize>> = (0..6).map(|track| muxer.reader_index(track)).collect();
  assert_eq!(read_as, [Some(1), Some(0), Some(2), Some(3), Some(4), None]);
  // Two Theora tracks come first in their order; VP8, which states no
  // such rule, keeps its place.
  let order = [
    Kind::Vp8,
    Kind::Opus,
    Kind::Theora,
    Kind::Vorbis,
    Kind::Theora,
  ];
  let tables: Vec<Track<'_>> = order
    .iter()
    .enumerate()
    .map(|(index, kind)| Track::new(Serial::new(200 + index as u32), material.codec(*kind)))
    .collect();
  let mut grouped = Muxer::open(&tables, Options::default()).expect("a table");
  let mut grouped_out = Vec::new();
  drain(grouped.headers().expect("header pages"), &mut grouped_out);
  let firsts: Vec<u32> = support::pages(&grouped_out)
    .iter()
    .filter(|page| page.is_first())
    .map(|page| page.serial)
    .collect();
  assert_eq!(firsts, [202, 204, 200, 201, 203]);
  let read_as: Vec<Option<usize>> = (0..5).map(|track| grouped.reader_index(track)).collect();
  assert_eq!(read_as, [Some(2), Some(3), Some(0), Some(4), Some(1)]);
  // Of every table of six tracks, each Theora or Opus, each track is read
  // as the stream whose first page is its place among the first pages.
  for pattern in 0u32..1 << 6 {
    let kinds: Vec<Kind> = (0..6)
      .map(|track| {
        if pattern >> track & 1 == 1 {
          Kind::Theora
        } else {
          Kind::Opus
        }
      })
      .collect();
    let table: Vec<Track<'_>> = kinds
      .iter()
      .enumerate()
      .map(|(index, kind)| Track::new(Serial::new(300 + index as u32), material.codec(*kind)))
      .collect();
    let mut muxer = Muxer::open(&table, Options::default()).expect("a table");
    let mut out = Vec::new();
    drain(muxer.headers().expect("header pages"), &mut out);
    let firsts: Vec<u32> = support::pages(&out)
      .iter()
      .filter(|page| page.is_first())
      .map(|page| page.serial)
      .collect();
    for track in 0..6 {
      let place = firsts
        .iter()
        .position(|&serial| serial == 300 + track as u32);
      assert_eq!(muxer.reader_index(track), place, "{kinds:?}, track {track}");
    }
    assert_eq!(muxer.reader_index(6), None);
  }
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
    &synth::vorbis_packet(true, true, 3, 40),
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
  write(
    &mut muxer,
    4,
    &synth::flac_frame(4096, 0, 5, 40),
    0,
    4096,
    &mut out,
  );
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
    // Its page is the stream's first of data, which FFmpeg's reader times
    // back from its position, and would time forward as the last: the
    // last is a page of no packet after it — but FLAC's, which the reader
    // times from zero whatever the page.
    if kind == Kind::Flac {
      assert_eq!(data.first_page, stream.pages.len() - 1, "{kind:?}");
    } else {
      assert_eq!(data.first_page, stream.pages.len() - 2, "{kind:?}");
      assert!(
        stream.pages[data.first_page + 1].segments.is_empty(),
        "{kind:?}"
      );
    }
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
  let long = "x".repeat(3 * BODY_BYTES_MAX + 7);
  // FFmpeg's reader keeps a Theora header's length in 16 bits: its
  // comment header is as long as that keeps.
  let empty = Comment::new()
    .with_fields(&[("LYRICS", "")])
    .encoded_len()
    .expect("a comment");
  let longest = "x".repeat(65_535 - theora::COMMENT_PREFIX.len() - empty);
  for kind in KINDS {
    let words = if kind == Kind::Theora {
      &longest
    } else {
      &long
    };
    let fields = [("LYRICS", words.as_str())];
    let comment = Comment::new().with_fields(&fields);
    let track = Track::new(Serial::new(7), material.codec(kind)).with_comment(comment);
    let mut muxer = Muxer::open(&[track], Options::default()).expect("a table");
    let mut out = Vec::new();
    drain(muxer.headers().expect("header pages"), &mut out);
    // A packet of data after the headers: a file of none is refused.
    let (data, pts, duration) = match kind {
      Kind::Opus => (synth::opus_packet(1, 40), -i64::from(PRE_SKIP), 960),
      Kind::Vorbis => (synth::vorbis_packet(true, true, 3, 40), 0, 1024),
      Kind::Flac => (synth::flac_frame(4096, 0, 5, 40), 0, 4096),
      Kind::Theora => (synth::theora_frame(true, 2, 40), 0, 1),
      Kind::Vp8 => (synth::vp8_frame(true, true, 4, 40), 0, 1),
    };
    write(&mut muxer, 0, &data, pts, duration, &mut out);
    drain(muxer.finish().expect("an end"), &mut out);
    let streams = read_back(&out);
    let expected = comment_bytes(VENDOR, &[format!("LYRICS={words}")]);
    let headers = material.headers(kind, &expected);
    assert_eq!(streams[0].data()[..headers.len()], headers, "{kind:?}");
    assert_eq!(streams[0].data()[headers.len()], data, "{kind:?}");
    let first_data_page = streams[0].packets[headers.len()].first_page;
    assert!(first_data_page >= 3, "{kind:?}");
    // Every header page of Theora (Appendix A.2.1), Vorbis (Appendix A.2)
    // and FLAC (RFC 9639, section 10.1) states zero. Opus has only those
    // a header packet ends on state zero (RFC 7845, section 4), and VP8,
    // of which its mapping says nothing, RFC 3533's rule: no position
    // where no packet ends (section 6).
    let unended = match kind {
      Kind::Theora | Kind::Vorbis | Kind::Flac => 0,
      Kind::Opus | Kind::Vp8 => u64::MAX,
    };
    let mut continued = 0;
    for page in &streams[0].pages[..first_data_page] {
      let expected = if page.completed() == 0 && !page.segments.is_empty() {
        continued += 1;
        unended
      } else {
        0
      };
      assert_eq!(page.granule, expected, "{kind:?} page {}", page.sequence);
    }
    assert!(continued > 0, "{kind:?}");
    // The packet of data begins a page: no header shares one with it.
    assert!(streams[0].packets[headers.len()].begins_page, "{kind:?}");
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
  // The first page of data is not the last: FFmpeg's reader times the
  // first back from its position, and the last forward from the page
  // before. The stream ends on a page of no packet after it.
  assert_eq!(
    on_pages(Options::new().with_page_duration(Duration::ZERO)),
    [120, 0]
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
/// in VP8, and the frame after it begins the next: a reader that seeks
/// lands on a page whose position names the frame it wants. The frame
/// after a gap in the times shares its page with the frame before it,
/// which opens that page: FFmpeg's reader times a page's first packet at
/// the position of the page before, and a packet after it back from the
/// page's own (`ogg_calc_pts`, `oggdec.c`). The stream ends on a page of
/// no packet.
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
    // The frame at 4 is left alone by the page split before the frame
    // at 5, which the frame after the gap joins.
    assert_eq!(
      alone,
      [true, false, false, true, true, false, false, false, false],
      "{kind:?}"
    );
    let begins: Vec<bool> = packets.iter().map(|packet| packet.begins_page).collect();
    assert_eq!(
      begins,
      [true, true, false, true, true, true, false, false, false],
      "{kind:?}"
    );
    assert_eq!(packets[5].last_page, packets[6].first_page, "{kind:?}");
    let last = streams[0].pages.last().expect("a page");
    assert!(last.is_last() && last.segments.is_empty(), "{kind:?}");
  }
}

/// The times FFmpeg's reader gives the frames of a VP8 stream that ends
/// on a page of no packet (`ogg_calc_pts`, `oggdec.c`; `vp8_packet` and
/// `vp8_gptopts`, `oggparsevp8.c`): a packet the first of its page to end
/// there takes the time the page before states — unless that is none or
/// zero, as before the first page of frames, when it and the packets of
/// its page after it are timed back from the page's own position, a
/// frame shown a tick each; a packet after another on its page is timed
/// back so too.
fn vp8_read_times(stream: &RawStream) -> Vec<i64> {
  let time = |granule: u64| (granule >> 32) as i64 - i64::from(granule >> 30 & 3 == 0);
  let shown = |data: &[u8]| i64::from(data[0] >> 4 & 1);
  let packets = &stream.packets[2..];
  let mut times = Vec::with_capacity(packets.len());
  let mut carried: Option<i64> = None;
  for (index, packet) in packets.iter().enumerate() {
    let page = packet.last_page;
    let time_read = match carried.take() {
      Some(time) if time != 0 => time,
      _ => {
        let rest: i64 = packets[index..]
          .iter()
          .take_while(|later| later.last_page == page)
          .map(|later| shown(&later.data))
          .sum();
        time(stream.pages[page].granule) - rest
      }
    };
    times.push(time_read);
    let page_end = packets
      .get(index + 1)
      .is_none_or(|next| next.last_page != page);
    if page_end {
      carried = Some(time(stream.pages[page].granule));
    }
  }
  times
}

/// **A run of invisible VP8 frames is read at its times, wherever it
/// falls**: one to nine invisible frames in a row — after frames shown,
/// after an invisible key frame that opens the stream, at the stream's
/// end, with a gap after them or none — counted 0, 1, 2 and 3 at bit 30
/// as FFmpeg's writer counts them, and 3 from then on, with whatever page
/// rule. FFmpeg's reader takes a tick from a page that ends on a count of
/// zero, and from no other (`vp8_gptopts`): no page ends on another but
/// the track's last, whose run leaves on a page of its own, and every
/// frame shown is read at its time by the reader's rule
/// ([`vp8_read_times`]). A key frame inside a run, a frame after a gap
/// right after a frame shown on a run's page, and a frame after a run's
/// second or later — shown or not — longer than its page holds beside the
/// run are refused by name.
#[test]
fn a_run_of_invisible_vp8_frames_is_read_at_its_times() {
  let material = Material::new();
  // Whether a frame is a key frame, whether it is shown, and the ticks
  // of a gap before it.
  let frames = [
    (true, false, 0),
    (false, true, 0),
    (false, true, 0),
    (false, false, 0),
    (false, false, 0),
    (false, true, 3),
    (false, true, 0),
    (true, true, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, true, 0),
    (false, true, 0),
    (false, true, 2),
    // A run of nine.
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, true, 0),
    (false, true, 0),
    // And the stream ends on a run of six.
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
    (false, false, 0),
  ];
  let sound = synth::opus_packet(7, 30);
  // A frame too long for a run's page, shown and not, as long as any
  // that is refused here: each refusal hands as much of it as it needs,
  // the first byte, which says what the frame is, among it. Made once:
  // Miri takes minutes over each 64 KB of noise.
  let longest = (255 - 2) * 255 + 254 + 1;
  let too_long = [true, false].map(|shown| synth::vp8_frame(false, shown, 98, longest));
  for (options, with_sound) in [
    (Options::default(), false),
    (Options::new().with_page_duration(Duration::ZERO), false),
    (
      Options::new().with_page_duration(Duration::from_millis(80)),
      false,
    ),
    (Options::new().with_page_bytes(120), false),
    (Options::new().with_page_bytes(1), false),
    // Sound three frames ahead hands out the video's pages by the stall
    // rule, whatever frame of a run is the last laid.
    (
      Options::new().with_page_duration(Duration::from_millis(80)),
      true,
    ),
    (
      Options::new().with_page_duration(Duration::from_millis(40)),
      true,
    ),
  ] {
    let mut out = Vec::new();
    let kinds: &[Kind] = if with_sound {
      &[Kind::Vp8, Kind::Opus]
    } else {
      &[Kind::Vp8]
    };
    let mut muxer = opened(&material, kinds, options, &mut out);
    let mut sound_at = 0;
    let mut at = 0;
    let mut times: Vec<(i64, bool)> = Vec::new();
    // The invisible frames since the last shown, and whether the last
    // frame shown ends on a run's page.
    let mut run = 0usize;
    let mut after_run = false;
    let refused = |muxer: &mut Muxer, key: bool, shown: bool, pts: i64| {
      let data = synth::vp8_frame(key, shown, 99, 50);
      muxer
        .write(0, Packet::new(&data, pts, u64::from(shown)))
        .map(|_| ())
        .expect_err("a refusal")
    };
    let named = |refusal| MuxRefusal::Packet { track: 0, refusal };
    for (index, (key, shown, gap)) in frames.into_iter().enumerate() {
      if run > 0 {
        assert_eq!(
          refused(&mut muxer, true, false, at),
          named(PacketRefusal::Vp8KeyInRun { pts: at }),
          "{options:?}, before frame {index}"
        );
      }
      if run > 1 {
        assert_eq!(
          refused(&mut muxer, true, true, at),
          named(PacketRefusal::Vp8KeyInRun { pts: at }),
          "{options:?}, before frame {index}"
        );
        // A frame after it ends on its page, with the run from its
        // second: the end of that one, a lacing value, and each after it
        // whole, one more. A frame longer, shown or not, is refused by
        // name (`a_run_of_invisible_vp8_frames_fills_its_page`).
        let most = (255 - run) * 255 + 254;
        for (shown, long) in [true, false].into_iter().zip(&too_long) {
          let long = &long[..most + 1];
          assert_eq!(
            muxer
              .write(0, Packet::new(long, at, u64::from(shown)))
              .map(|_| ())
              .expect_err("a frame too long"),
            named(PacketRefusal::Vp8RunPastPage {
              pts: at,
              bytes: most + 1,
              most
            }),
            "{options:?}, before frame {index}"
          );
        }
      }
      if after_run {
        // Of a frame after a gap itself, by that name.
        let pts = at + 2;
        assert_eq!(
          refused(&mut muxer, false, true, pts),
          named(match index.checked_sub(1).map(|last| frames[last].2) {
            Some(0) => PacketRefusal::Vp8GapAfterRun { pts, bridge: at },
            _ => PacketRefusal::GapAfterGap { pts, bridge: at },
          }),
          "{options:?}, before frame {index}"
        );
      }
      at += gap;
      let data = synth::vp8_frame(key, shown, index as u64, 50);
      write(&mut muxer, 0, &data, at, u64::from(shown), &mut out);
      times.push((at, shown));
      at += i64::from(shown);
      after_run = shown && run > 1;
      run = if shown { 0 } else { run + 1 };
      // A frame lasts 40 ms, two packets of sound.
      while with_sound && sound_at < (at + 3) * 1920 {
        let pts = sound_at - i64::from(PRE_SKIP);
        write(&mut muxer, 1, &sound, pts, 960, &mut out);
        sound_at += 960;
      }
    }
    drain(muxer.finish().expect("an end"), &mut out);

    let streams = read_back(&out);
    let stream = &streams[0];
    assert_eq!(stream.packets.len(), 2 + frames.len());
    // The track ends on a page of no packet, after a page of the last
    // run's frames from its second, which no frame shown shares.
    assert_eq!(stream.pages.last().map(|page| page.completed()), Some(0));
    let packets = &stream.packets[2..];
    let last = packets.len() - 1;
    assert!(
      packets
        .iter()
        .filter(|packet| packet.last_page == packets[last].last_page)
        .all(|packet| packet.data[0] & 0x10 == 0),
      "{options:?}"
    );
    let read = vp8_read_times(stream);
    for (index, (packet, &(at, shown))) in packets.iter().zip(&times).enumerate() {
      if shown {
        assert_eq!(read[index], at, "{options:?}, frame {index}");
      } else if packet.ends_page && index != last {
        // A page ends on the run's first frame alone, of a count of zero.
        assert_eq!(packet.granule >> 30 & 3, 0, "{options:?}, frame {index}");
      }
    }
  }
}

/// **A run of invisible VP8 frames fills its page, and a frame past it is
/// refused by name**: frames of 3,811 bytes — of the libvpx alternate
/// reference the review repeated, fifteen lacing values each — after a
/// key frame, as many as a page holds from the run's second: that one's
/// last lacing value and sixteen whole, eighteen frames. The nineteenth
/// is refused by name, saying what fits, and the muxer is as it was; a
/// frame shown after the run one byte longer than that is refused the
/// same, and one as long is taken, ending the page the run fills to its
/// 255th lacing value. Each frame shown is read at its time by the
/// reader's rule ([`vp8_read_times`]).
#[test]
fn a_run_of_invisible_vp8_frames_fills_its_page() {
  let material = Material::new();
  let mut out = Vec::new();
  let mut muxer = opened(&material, &[Kind::Vp8], Options::default(), &mut out);
  write(
    &mut muxer,
    0,
    &synth::vp8_frame(true, true, 0, 50),
    0,
    1,
    &mut out,
  );
  let hidden = synth::vp8_frame(false, false, 1, 3811);
  let mut run = 0;
  let refusal = loop {
    match muxer.write(0, Packet::new(&hidden, 1, 0)) {
      Ok(pages) => {
        drain(pages, &mut out);
        run += 1;
      }
      Err(refusal) => break refusal,
    }
  };
  let most = 13 * 255 + 254;
  let past = |bytes| MuxRefusal::Packet {
    track: 0,
    refusal: PacketRefusal::Vp8RunPastPage {
      pts: 1,
      bytes,
      most,
    },
  };
  assert_eq!((run, refusal), (18, past(3811)));
  assert!(refusal.to_string().contains("which no page may end on"));
  let long = synth::vp8_frame(false, true, 2, most + 1);
  assert_eq!(
    muxer.write(0, Packet::new(&long, 1, 1)).map(|_| ()),
    Err(past(most + 1))
  );
  let fits = synth::vp8_frame(false, true, 2, most);
  write(&mut muxer, 0, &fits, 1, 1, &mut out);
  write(
    &mut muxer,
    0,
    &synth::vp8_frame(false, true, 3, 50),
    2,
    1,
    &mut out,
  );
  drain(muxer.finish().expect("an end"), &mut out);

  let streams = read_back(&out);
  let stream = &streams[0];
  let packets = &stream.packets[2..];
  assert_eq!(packets.len(), 1 + 18 + 2);
  // The page the frame shown after the run ends: the run from its
  // second, full.
  let page = packets[19].last_page;
  assert_eq!(packets[2].first_page + 1, page);
  assert!(
    packets[2..=19]
      .iter()
      .all(|packet| packet.last_page == page)
  );
  assert_eq!(stream.pages[page].segments.len(), 255);
  // The page before carried the second's last lacing value to this one;
  // the run's first frame ends a page before, of a count of zero.
  assert!(packets[1].last_page < page);
  assert_eq!(
    stream.pages[packets[1].last_page].granule,
    packets[1].granule
  );
  assert_eq!(packets[1].granule >> 30 & 3, 0);
  assert_eq!(vp8_read_times(stream)[19], 1);
  assert_eq!(vp8_read_times(stream)[20], 2);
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
          refusal: PacketRefusal::Gap {
            expected: 960 - i64::from(PRE_SKIP),
            offered: 5000,
          }
        }
      );
      assert_eq!(
        refused(&mut muxer, 1, &synth::theora_frame(false, 1, 9), 0, 1),
        MuxRefusal::Packet {
          track: 1,
          refusal: PacketRefusal::FrameRepeated { pts: 0 }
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
    // Both packets lie on the track's first page of data, which is held
    // and handed out before its last page, of no packet.
    assert_eq!(
      drain(
        muxer.end_track(0).expect("the track's last pages"),
        &mut out
      ),
      2
    );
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
    if with_refusals {
      // A frame after a gap, longer than a page holds beside the frame
      // before it.
      assert_eq!(
        refused(&mut muxer, 1, &synth::theora_frame(false, 3, 64_770), 5, 1),
        MuxRefusal::Packet {
          track: 1,
          refusal: PacketRefusal::GapFrameTooLarge {
            pts: 5,
            bytes: 64_770,
            most: 64_769,
            bridge: 4
          }
        }
      );
    }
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
#[expect(
  clippy::forget_non_drop,
  reason = "the law's own point: the pages have no destructor for a forgetting to skip"
)]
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
  let packet = synth::opus_packet(1, 9);
  let at = -i64::from(PRE_SKIP);
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  write(&mut muxer, 0, &packet, at, 960, &mut out);
  drop(muxer.finish());
  failed(&mut muxer);
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  write(&mut muxer, 0, &packet, at, 960, &mut out);
  drop(muxer.end_track(0));
  failed(&mut muxer);

  // Forgotten, not dropped: no destructor runs, and the muxer has failed
  // all the same — it is failed while its pages are out, and mended by
  // the reading of the last.
  let mut muxer = Muxer::open(&[track], Options::default()).expect("a table");
  let mut pages = muxer.headers().expect("header pages");
  assert!(pages.next().is_some());
  std::mem::forget(pages);
  failed(&mut muxer);

  let small = synth::opus_packet(1, 9);
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  std::mem::forget(muxer.write(0, Packet::new(&small, -i64::from(PRE_SKIP), 960)));
  failed(&mut muxer);

  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  write(&mut muxer, 0, &small, -i64::from(PRE_SKIP), 960, &mut out);
  std::mem::forget(muxer.finish());
  failed(&mut muxer);

  // Read to the last, they leave the muxer as it was: a `None` asked for
  // twice is the same `None`.
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  let mut pages = muxer
    .write(0, Packet::new(&small, -i64::from(PRE_SKIP), 960))
    .expect("a packet");
  while pages.next().is_some() {}
  assert!(pages.next().is_none());
  std::mem::forget(pages);
  assert!(!muxer.is_failed());
  write(
    &mut muxer,
    0,
    &small,
    960 - i64::from(PRE_SKIP),
    960,
    &mut out,
  );

  // And a packet of three pages, forgotten with one read, and read to the
  // last: whole pages to sum, which Miri would a byte at a time.
  if !cfg!(miri) {
    let big = synth::opus_packet(1, 3 * BODY_BYTES_MAX);
    let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
    let mut pages = muxer
      .write(0, Packet::new(&big, -i64::from(PRE_SKIP), 960))
      .expect("a packet of three pages");
    assert!(pages.next().is_some());
    std::mem::forget(pages);
    failed(&mut muxer);

    let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
    let mut pages = muxer
      .write(0, Packet::new(&big, -i64::from(PRE_SKIP), 960))
      .expect("a packet of three pages");
    while pages.next().is_some() {}
    assert!(pages.next().is_none());
    std::mem::forget(pages);
    assert!(!muxer.is_failed());
    write(
      &mut muxer,
      0,
      &big,
      960 - i64::from(PRE_SKIP),
      960,
      &mut out,
    );
  }
}

/// The Opus streams of `bytes`, each held to RFC 7845's rules of the
/// position ([`support::opus_rules`]): where each begins and ends.
fn opus_spans(bytes: &[u8]) -> Vec<Result<(u64, u64), String>> {
  read_back(bytes)
    .iter()
    .filter(|stream| stream.packets[0].data.starts_with(b"OpusHead"))
    .map(support::opus_rules)
    .collect()
}

/// **An Opus stream holds its pre-skip of samples, or does not end**
/// (RFC 7845, section 4.5): a last packet cut short of it is refused by
/// name, and so is the end of a stream of whole packets that has not
/// reached it — the track stays open, and a packet more mends it. What
/// is written is held to the RFC's rules by a reader of its own.
#[test]
fn an_opus_stream_holds_its_pre_skip_or_does_not_end() {
  const LONG: u16 = 3840;
  let head = synth::opus_head(2, LONG);
  let track = Track::new(
    Serial::new(1),
    Codec::Opus(opus::Head::parse(&head).expect("an OpusHead")),
  );
  let open = |out: &mut Vec<u8>| {
    let mut muxer = Muxer::open(&[track], Options::default()).expect("a table");
    drain(muxer.headers().expect("header pages"), out);
    muxer
  };
  let packet = synth::opus_packet(3, 40);
  let at = |index: i64| index * 960 - i64::from(LONG);
  let below = |samples: u64| MuxRefusal::Packet {
    track: 0,
    refusal: PacketRefusal::OpusBelowPreSkip {
      samples,
      pre_skip: LONG,
    },
  };
  let short = |samples: u64| MuxRefusal::TrackEnd {
    track: 0,
    refusal: EndRefusal::OpusBelowPreSkip {
      samples,
      pre_skip: LONG,
    },
  };

  // The first packet, cut below the pre-skip: the stream's first page of
  // audio would be its last, and state less than the pre-skip.
  let mut out = Vec::new();
  let mut muxer = open(&mut out);
  for stated in [0, 1, 100, 959] {
    assert_eq!(
      muxer
        .write(0, Packet::new(&packet, at(0), stated))
        .map(|_| ()),
      Err(below(stated))
    );
  }
  // A later packet, cut below it.
  for index in 0..3 {
    write(&mut muxer, 0, &packet, at(index), 960, &mut out);
  }
  assert_eq!(
    muxer.write(0, Packet::new(&packet, at(3), 959)).map(|_| ()),
    Err(below(3 * 960 + 959))
  );
  // Whole packets that have not reached it: the end is refused, by a
  // track and by the stream, and the track is as it was.
  assert_eq!(muxer.end_track(0).map(|_| ()), Err(short(3 * 960)));
  assert_eq!(muxer.finish().map(|_| ()), Err(short(3 * 960)));
  assert_eq!(muxer.is_ended(0), Some(false));
  assert!(!muxer.is_failed() && !muxer.is_finished());
  assert_eq!(
    short(3 * 960).to_string(),
    "track 0's end: an Opus stream of 2880 samples is shorter than its pre-skip of 3840"
  );
  // A fourth packet reaches it, whole or cut to the sample.
  write(&mut muxer, 0, &packet, at(3), 960, &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(opus_spans(&out), [Ok((0, u64::from(LONG)))]);

  // A stream that never asked for an end it could not have reads back
  // byte for byte the same: the refusals wrote nothing.
  let mut plain = Vec::new();
  let mut muxer = open(&mut plain);
  for index in 0..4 {
    write(&mut muxer, 0, &packet, at(index), 960, &mut plain);
  }
  drain(muxer.finish().expect("an end"), &mut plain);
  assert_eq!(out, plain);

  // Libopus's pre-skip, and a first packet cut to it and to one below.
  let material = Material::new();
  let mut out = Vec::new();
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  let first = -i64::from(PRE_SKIP);
  assert_eq!(
    muxer
      .write(0, Packet::new(&packet, first, u64::from(PRE_SKIP) - 1))
      .map(|_| ()),
    Err(MuxRefusal::Packet {
      track: 0,
      refusal: PacketRefusal::OpusBelowPreSkip {
        samples: u64::from(PRE_SKIP) - 1,
        pre_skip: PRE_SKIP
      }
    })
  );
  write(&mut muxer, 0, &packet, first, u64::from(PRE_SKIP), &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(opus_spans(&out), [Ok((0, u64::from(PRE_SKIP)))]);
  // The page holds 960 samples and states 312: a reader takes the stream
  // to begin at zero, and to play nothing.
  let stream = &read_back(&out)[0];
  let last = stream.pages.last().expect("a page");
  assert!(last.is_last());
  assert_eq!(last.granule, u64::from(PRE_SKIP));

  // The reader of the rules refuses what the muxer would have written:
  // the same stream with its last page's position below the pre-skip.
  let mut broken = out.clone();
  let at = last.at;
  broken[at + 6..at + 14].copy_from_slice(&(u64::from(PRE_SKIP) - 1).to_le_bytes());
  broken[at + 22..at + 26].fill(0);
  let sum = support::checksum(&broken[at..at + last.len()]);
  broken[at + 22..at + 26].copy_from_slice(&sum.to_le_bytes());
  let refused = opus_spans(&broken);
  assert!(
    matches!(&refused[..], [Err(why)] if why.contains("below the pre-skip")),
    "{refused:?}"
  );
}

/// **A track's end that is refused ends no track**: where one of several
/// may not end, the stream's end is refused by name with nothing written
/// and nothing ended, and is taken once the track may.
#[test]
fn an_end_that_is_refused_ends_no_track() {
  let material = Material::new();
  let packet = synth::opus_packet(3, 40);
  // An Opus track short of its pre-skip beside a video track.
  let head = synth::opus_head(2, 3840);
  let tracks = [
    Track::new(Serial::new(100), material.codec(Kind::Theora)),
    Track::new(
      Serial::new(101),
      Codec::Opus(opus::Head::parse(&head).expect("an OpusHead")),
    ),
  ];
  let run = |refused: bool| {
    let mut out = Vec::new();
    let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
    drain(muxer.headers().expect("header pages"), &mut out);
    write(
      &mut muxer,
      0,
      &synth::theora_frame(true, 0, 50),
      0,
      1,
      &mut out,
    );
    write(&mut muxer, 1, &packet, -3840, 960, &mut out);
    if refused {
      let counts = (muxer.counts(0), muxer.counts(1));
      let end = MuxRefusal::TrackEnd {
        track: 1,
        refusal: EndRefusal::OpusBelowPreSkip {
          samples: 960,
          pre_skip: 3840,
        },
      };
      assert_eq!(muxer.finish().map(|_| ()), Err(end));
      assert_eq!(muxer.end_track(1).map(|_| ()), Err(end));
      assert_eq!(
        (muxer.is_ended(0), muxer.is_ended(1)),
        (Some(false), Some(false))
      );
      assert_eq!((muxer.counts(0), muxer.counts(1)), counts);
      assert!(muxer.report().is_empty());
    }
    for index in 1..4 {
      write(&mut muxer, 1, &packet, index * 960 - 3840, 960, &mut out);
    }
    drain(muxer.finish().expect("an end"), &mut out);
    out
  };
  let (with, without) = (run(true), run(false));
  assert_eq!(with, without);
  assert_eq!(opus_spans(&with), [Ok((0, 3840))]);
  assert!(read_back(&with).iter().all(|stream| stream.ended));
}

/// **A cut in a stream that began late has its page to itself**: the
/// page before it states where the stream began, and a reader that takes
/// a short first page for a stream from zero (RFC 7845, section 4.5)
/// never meets one. A late stream of one packet, cut, has no such page,
/// and is refused by name.
#[test]
fn a_cut_in_an_opus_stream_that_began_late_has_its_page_to_itself() {
  let material = Material::new();
  let packet = synth::opus_packet(3, 40);
  // A stream joined 1000 samples in: its first packet begins at the
  // position 1000.
  let late = 1000 - i64::from(PRE_SKIP);
  let mut out = Vec::new();
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  assert_eq!(
    muxer.write(0, Packet::new(&packet, late, 500)).map(|_| ()),
    Err(MuxRefusal::Packet {
      track: 0,
      refusal: PacketRefusal::OpusLateCut {
        begin: 1000,
        stated: 500,
        samples: 960
      }
    })
  );
  for index in 0..3 {
    write(&mut muxer, 0, &packet, late + index * 960, 960, &mut out);
  }
  write(&mut muxer, 0, &packet, late + 3 * 960, 500, &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(opus_spans(&out), [Ok((1000, 1000 + 3 * 960 + 500))]);
  let stream = &read_back(&out)[0];
  let audio: Vec<(u64, bool, usize)> = stream.pages[2..]
    .iter()
    .map(|page| (page.granule, page.is_last(), page.completed()))
    .collect();
  assert_eq!(
    audio,
    [(1000 + 3 * 960, false, 3), (1000 + 3 * 960 + 500, true, 1)]
  );

  // A stream from zero states its cut on the page of the packets before
  // it: the reader's rule for that page is the one it was written by.
  let mut out = Vec::new();
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  let first = -i64::from(PRE_SKIP);
  write(&mut muxer, 0, &packet, first, 960, &mut out);
  write(&mut muxer, 0, &packet, first + 960, 500, &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(opus_spans(&out), [Ok((0, 960 + 500))]);
  let stream = &read_back(&out)[0];
  assert_eq!(stream.pages.len(), 3);
  assert_eq!(stream.pages[2].completed(), 2);
}

/// **What is not carried is reported** ([`Muxer::report`]): what a
/// table's headers hold that no page will, and what FFmpeg's reader
/// loses of a comment's field or a chapter's title, from the moment it is
/// opened and in its order; then what is learned while writing, once each
/// — the times of an invisible frame read at others, a frame shown that
/// states a duration other than a tick (and not an invisible frame that
/// does: no time of its own is written), a track that ends with no
/// packet. A refusal reports nothing, and a stream that carries
/// everything reports nothing.
#[test]
fn what_is_not_carried_is_reported() {
  let material = Material::new();
  // The extradata of FFmpeg's Vorbis and Theora encoders: the three
  // headers in Xiph's lacing, the encoder's own comment among them.
  let encoder_comment = [
    &b"\x03vorbis"[..],
    &comment_bytes("an encoder", &[]),
    b"\x01",
  ]
  .concat();
  let vorbis = synth::xiph_laced([&material.vorbis[0], &encoder_comment, &material.vorbis[1]]);
  let theora_comment = [&b"\x81theora"[..], &comment_bytes("another", &[])].concat();
  let theora = synth::xiph_laced([&material.theora[0], &theora_comment, &material.theora[1]]);
  // Matroska's FLAC private data: the stream's marker, STREAMINFO, and a
  // padding block of 40 bytes behind it, the last.
  let mut flac = b"fLaC\x00\x00\x00\x22".to_vec();
  flac.extend_from_slice(&material.flac);
  flac.extend_from_slice(&[0x81, 0, 0, 40]);
  flac.extend_from_slice(&[0; 40]);

  let nul_field = [("TITLE", "a\0b")];
  let nul_title = [Chapter::new(1, 0).with_title("c\0d")];
  let tracks = [
    Track::new(
      Serial::new(1),
      Codec::Theora(theora::Headers::from_extradata(&theora).expect("Theora extradata")),
    ),
    Track::new(Serial::new(2), material.codec(Kind::Opus))
      .with_comment(Comment::new().with_fields(&nul_field)),
    Track::new(
      Serial::new(3),
      Codec::Vorbis(vorbis::Headers::from_extradata(&vorbis).expect("Vorbis extradata")),
    ),
    Track::new(
      Serial::new(4),
      Codec::Flac(flac::StreamInfo::from_extradata(&flac).expect("FLAC extradata")),
    ),
    Track::new(Serial::new(5), material.codec(Kind::Vp8))
      .with_comment(Comment::new().with_chapters(&nul_title)),
    Track::new(Serial::new(6), material.codec(Kind::Vp8)),
  ];
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  let known = [
    Uncarried::EncoderComment {
      track: 0,
      bytes: theora_comment.len(),
    },
    Uncarried::CommentField {
      track: 1,
      at: CommentAt::Field(0),
      loss: CommentLoss::Nul,
    },
    Uncarried::EncoderComment {
      track: 2,
      bytes: encoder_comment.len(),
    },
    Uncarried::FlacBlocks {
      track: 3,
      bytes: 4 + 40,
    },
    Uncarried::CommentField {
      track: 4,
      at: CommentAt::Chapter(0),
      loss: CommentLoss::Nul,
    },
  ];
  assert_eq!(muxer.report().uncarried(), known);
  assert!(!muxer.report().is_empty());
  let mut out = Vec::new();
  drain(muxer.headers().expect("header pages"), &mut out);
  // No page holds the encoders' comments or the padding block.
  let streams = read_back(&out);
  assert_eq!(
    streams[0].packets[1].data,
    [&b"\x81theora"[..], &comment_bytes(VENDOR, &[])].concat()
  );
  assert_eq!(
    streams[2].packets[1].data,
    [&b"\x03vorbis"[..], &comment_bytes(VENDOR, &[]), b"\x01"].concat()
  );
  assert_eq!(streams[3].packets.len(), 2);
  assert!(!out.windows(10).any(|bytes| bytes == b"an encoder"));

  // A shown key frame, then an invisible frame that states the time of
  // a frame eight on, as libvpx's alternate reference does: counted
  // with the frame shown after it, its own times passed over.
  let shown = |index: u64| synth::vp8_frame(index == 0, true, index, 60);
  let hidden = synth::vp8_frame(false, false, 9, 60);
  write(&mut muxer, 4, &shown(0), 0, 1, &mut out);
  assert_eq!(muxer.report().uncarried(), known);
  // A refusal reports nothing: an invisible frame cannot open a stream
  // on an inter frame.
  assert!(muxer.write(5, Packet::new(&hidden, 0, 1)).is_err());
  assert_eq!(muxer.report().uncarried(), known);
  write(&mut muxer, 4, &hidden, 8, 2, &mut out);
  let mut learned = known.to_vec();
  learned.push(Uncarried::InvisibleFrameTimes { track: 4 });
  assert_eq!(muxer.report().uncarried(), learned);
  write(&mut muxer, 4, &shown(1), 1, 1, &mut out);
  write(&mut muxer, 4, &hidden, 16, 0, &mut out);
  write(&mut muxer, 4, &shown(2), 2, 1, &mut out);
  // Once a track; and an invisible frame's duration is no duration lost.
  assert_eq!(muxer.report().uncarried(), learned);
  write(&mut muxer, 4, &shown(3), 3, 2, &mut out);
  learned.push(Uncarried::FrameDurations { track: 4 });
  assert_eq!(muxer.report().uncarried(), learned);
  write(&mut muxer, 4, &shown(4), 5, 3, &mut out);
  assert_eq!(muxer.report().uncarried(), learned);

  // A track that ends with no packet: by its own end, and by the
  // stream's. The file's first Opus stream is not one of them: opusfile
  // refuses the file where it holds no packet.
  drain(muxer.end_track(2).expect("an end"), &mut out);
  learned.push(Uncarried::NoPackets { track: 2 });
  assert_eq!(muxer.report().uncarried(), learned);
  write(
    &mut muxer,
    0,
    &synth::theora_frame(true, 0, 30),
    0,
    1,
    &mut out,
  );
  write(
    &mut muxer,
    1,
    &synth::opus_packet(1, 40),
    -i64::from(PRE_SKIP),
    960,
    &mut out,
  );
  drain(muxer.finish().expect("an end"), &mut out);
  learned.extend([
    Uncarried::NoPackets { track: 3 },
    Uncarried::NoPackets { track: 5 },
  ]);
  assert_eq!(muxer.report().uncarried(), learned);
  read_back(&out);
  let report = muxer.into_report();
  assert_eq!(report.uncarried(), learned);

  // A stream that holds all it was handed reports nothing.
  let mut out = Vec::new();
  let mut muxer = opened(&material, &KINDS, Options::default(), &mut out);
  assert!(muxer.report().is_empty());
  let mut model: Vec<Model> = KINDS.iter().map(|kind| Model::new(*kind)).collect();
  for (track, model) in model.iter_mut().enumerate() {
    for seed in 0..3 {
      let (data, pts, duration) = model.packet(40, seed == 0, false, seed);
      write(&mut muxer, track, &data, pts, duration, &mut out);
    }
  }
  drain(muxer.finish().expect("an end"), &mut out);
  assert!(muxer.report().is_empty());
  assert_eq!(muxer.report(), &oggoat::mux::MuxReport::default());
}

/// **A FLAC MD5 beside no total is reported, and a block restated
/// states what it is given**: a STREAMINFO block that states the MD5 of
/// the samples and no number of them — which no encoder hands over — is
/// reported at open ([`Uncarried::FlacMd5WithoutTotal`]), and written as
/// handed over, the MD5 on the first page. Restated with no MD5
/// ([`flac::StreamInfo::with_total_samples`]), it is zeroed, and nothing
/// is reported; restated with the samples written and their MD5, both
/// are on the page, the frames to the total are taken and the end with
/// them, and nothing is reported. A total a sample short of the frames
/// refuses the frame that ends past it, at that frame.
#[test]
fn a_flac_md5_beside_no_total_is_reported_and_a_block_restated_states_what_it_is_given() {
  let material = Material::new();
  let info = flac::StreamInfo::from_extradata(&material.flac).expect("STREAMINFO");
  assert_eq!((info.total_samples(), info.md5()), (0, [0; 16]));
  let md5: [u8; 16] = core::array::from_fn(|at| 0x51 + at as u8);
  let mut stated = material.flac.clone();
  stated[18..].copy_from_slice(&md5);
  let stale = flac::StreamInfo::from_extradata(&stated).expect("STREAMINFO");
  // The first page's STREAMINFO, behind the mapping's 17 bytes.
  let opened = |info: flac::StreamInfo| {
    let tracks = [Track::new(Serial::new(1), Codec::Flac(info))];
    let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
    let mut out = Vec::new();
    drain(muxer.headers().expect("header pages"), &mut out);
    let block = read_back(&out)[0].packets[0].data[17..].to_vec();
    (muxer, block, out)
  };

  let (muxer, block, _) = opened(stale);
  assert_eq!(
    muxer.report().uncarried(),
    [Uncarried::FlacMd5WithoutTotal { track: 0 }]
  );
  assert_eq!(block, stated);
  let (muxer, block, _) = opened(stale.with_total_samples(0, None).expect("a total"));
  assert_eq!(muxer.report().uncarried(), []);
  assert_eq!(block, material.flac);

  let frame = |number| synth::flac_frame(4096, number, 5 + number, 40);
  let known = stale.with_total_samples(8192, Some(md5)).expect("a total");
  let (mut muxer, block, mut out) = opened(known);
  assert_eq!(muxer.report().uncarried(), []);
  assert_eq!(&block[13..18], [0x70, 0, 0, 0x20, 0]);
  assert_eq!(block[18..], md5);
  write(&mut muxer, 0, &frame(0), 0, 4096, &mut out);
  write(&mut muxer, 0, &frame(1), 4096, 4096, &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(muxer.report().uncarried(), []);
  assert_eq!(read_back(&out)[0].packets.len(), 4);

  // A sample short: the frame that ends past it is refused at that frame.
  let (mut muxer, _, mut out) = opened(info.with_total_samples(8191, None).expect("a total"));
  write(&mut muxer, 0, &frame(0), 0, 4096, &mut out);
  assert_eq!(
    muxer
      .write(0, Packet::new(&frame(1), 4096, 4096))
      .map(|_| ()),
    Err(MuxRefusal::Packet {
      track: 0,
      refusal: PacketRefusal::FlacPastTotal {
        end: 8192,
        total: 8191
      }
    })
  );
}

/// Two FLAC tracks of `blocks`, serial numbers 1 and 2, over `sink`, the
/// first written `frames[0]` frames of 4096 samples and the second
/// `frames[1]`, a frame of each in turn: the bytes handed out, the
/// patches once finished — each its track, its offset and its bytes —
/// and the report.
type Flacs = (Vec<u8>, Vec<(usize, u64, Vec<u8>)>, Vec<Uncarried>);
fn two_flacs(sink: Sink, blocks: [flac::StreamInfo; 2], frames: [u32; 2]) -> Flacs {
  let tracks = [
    Track::new(Serial::new(1), Codec::Flac(blocks[0])),
    Track::new(Serial::new(2), Codec::Flac(blocks[1])),
  ];
  let mut muxer = Muxer::open(&tracks, Options::default().with_sink(sink)).expect("a table");
  let mut out = Vec::new();
  drain(muxer.headers().expect("header pages"), &mut out);
  for number in 0..frames[0].max(frames[1]) {
    for (track, count) in frames.iter().enumerate() {
      if number < *count {
        let frame = synth::flac_frame(4096, number.into(), 5 + u64::from(number), 40);
        let pts = i64::from(number) * 4096;
        write(&mut muxer, track, &frame, pts, 4096, &mut out);
      }
    }
    // Nothing is owed before the end.
    assert_eq!(muxer.patches().count(), 0);
  }
  drain(muxer.finish().expect("an end"), &mut out);
  let patches = muxer
    .patches()
    .map(|patch| (patch.track(), patch.offset(), patch.bytes().to_vec()))
    .collect();
  (out, patches, muxer.report().uncarried().to_vec())
}

/// **Over a sink that seeks, a FLAC track's first page is restated at its
/// end, of the samples written** ([`Sink::Seekable`],
/// [`Muxer::patches`]). The muxer over a sink that cannot seek is the
/// oracle: two FLAC tracks written over one that seeks are written byte
/// for byte as over one that cannot of their blocks restated to no total
/// and no MD5; and with the patches written over them, byte for byte as
/// of the blocks the patches state — each track's first page whole, its
/// checksum and its place, the second track's 79 bytes in:
///
/// - of a block of 12 288 samples and an MD5 and three frames, the block
///   as handed over; of a block of none and two frames, 8192 samples,
///   which no MD5 is dropped from: nothing reported;
/// - of the same blocks and two frames and four, 8192 samples and no
///   MD5, what the block stated reported ([`Uncarried::FlacRestated`]), and
///   16 384 samples; and of four frames and none, 16 384 samples past the
///   block's, reported, and no total of none;
/// - of a block of 2³² + 12 288 samples and an MD5 and three frames, and a
///   block of no total and an MD5 and none: written at open of no total —
///   none of the total's high bits left — and restated to 12 288 samples
///   and no MD5, and to no MD5, each reported; and so is a block of a
///   total and no MD5.
///
/// Over a sink that cannot seek nothing is owed, and the stream is held
/// to its block: of three frames, written as before; of two, refused at
/// its end by name. A muxer whose finish was let go owes nothing.
#[test]
fn over_a_sink_that_seeks_a_flac_tracks_first_page_is_restated_at_its_end() {
  let material = Material::new();
  let info = flac::StreamInfo::from_extradata(&material.flac).expect("STREAMINFO");
  let md5: [u8; 16] = core::array::from_fn(|at| 0x51 + at as u8);
  let handed = info
    .with_total_samples(3 * 4096, Some(md5))
    .expect("a total");
  let none = info.with_total_samples(0, None).expect("a total");
  assert_eq!(none, info);
  let samples = |total: u64| info.with_total_samples(total, None).expect("a total");
  let restated = |track, stated, written| Uncarried::FlacRestated {
    track,
    stated,
    written,
  };
  let patched = |(mut out, patches, _): Flacs| {
    for (_, offset, bytes) in patches {
      let at = usize::try_from(offset).expect("an offset");
      out[at..at + bytes.len()].copy_from_slice(&bytes);
    }
    out
  };
  let cases = [
    ([3, 2], [handed, samples(8192)], &[][..]),
    (
      [2, 4],
      [samples(8192), samples(16_384)],
      &[restated(0, 3 * 4096, 2 * 4096)][..],
    ),
    (
      [4, 0],
      [samples(16_384), none],
      &[
        Uncarried::NoPackets { track: 1 },
        restated(0, 3 * 4096, 4 * 4096),
      ][..],
    ),
  ];
  for (frames, blocks, report) in cases {
    let seeks = two_flacs(Sink::Seekable, [handed, none], frames);
    let unknown = two_flacs(Sink::Unseekable, [none, none], frames);
    assert_eq!(seeks.0, unknown.0, "{frames:?}: as written");
    assert_eq!(seeks.2, report, "{frames:?}");
    let places: Vec<_> = seeks
      .1
      .iter()
      .map(|(track, offset, bytes)| (*track, *offset, bytes.len()))
      .collect();
    assert_eq!(places, [(0, 0, 79), (1, 79, 79)], "{frames:?}");
    let oracle = two_flacs(Sink::Unseekable, blocks, frames);
    assert_eq!(oracle.1, [], "{frames:?}");
    assert_eq!(patched(seeks), oracle.0, "{frames:?}: patched");
  }

  // A total of 2³² or more, and a track of no frame that states an MD5.
  let large = info
    .with_total_samples((1 << 32) + 3 * 4096, Some(md5))
    .expect("a total");
  let empty = info.with_total_samples(0, Some(md5)).expect("a total");
  let seeks = two_flacs(Sink::Seekable, [large, empty], [3, 0]);
  let unknown = two_flacs(Sink::Unseekable, [none, none], [3, 0]);
  assert_eq!(seeks.0, unknown.0, "as written");
  assert_eq!(
    seeks.2,
    [
      Uncarried::NoPackets { track: 1 },
      restated(1, 0, 0),
      restated(0, (1 << 32) + 3 * 4096, 3 * 4096),
    ]
  );
  let oracle = two_flacs(Sink::Unseekable, [samples(3 * 4096), none], [3, 0]);
  assert_eq!(patched(seeks), oracle.0, "patched");

  // A total and no MD5: kept where the stream holds it, reported where it
  // does not.
  let total = two_flacs(Sink::Seekable, [samples(8192), samples(8192)], [2, 1]);
  assert_eq!(total.2, [restated(1, 8192, 4096)]);

  // Over a sink that cannot seek, the block holds the stream to it.
  let tracks = [Track::new(Serial::new(1), Codec::Flac(handed))];
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  let mut out = Vec::new();
  drain(muxer.headers().expect("header pages"), &mut out);
  for number in 0..2 {
    let frame = synth::flac_frame(4096, number, 5 + number, 40);
    write(&mut muxer, 0, &frame, number as i64 * 4096, 4096, &mut out);
  }
  assert_eq!(
    muxer.finish().map(|_| ()),
    Err(MuxRefusal::TrackEnd {
      track: 0,
      refusal: EndRefusal::FlacShortOfTotal {
        written: 8192,
        total: 12_288
      }
    })
  );

  // A finish let go of owes nothing: the file is cut, its first page
  // stating no total.
  let tracks = [Track::new(Serial::new(1), Codec::Flac(handed))];
  let options = Options::default().with_sink(Sink::Seekable);
  let mut muxer = Muxer::open(&tracks, options).expect("a table");
  drain(muxer.headers().expect("header pages"), &mut out);
  let frame = synth::flac_frame(4096, 0, 5, 40);
  write(&mut muxer, 0, &frame, 0, 4096, &mut out);
  drop(muxer.finish().expect("an end"));
  assert!(muxer.is_failed());
  assert_eq!(muxer.patches().count(), 0);
}

/// Writes `frames[0]` frames of 4096 samples to a writer's first track and
/// `frames[1]` to its second, a frame of each in turn.
#[cfg(feature = "std")]
fn fill<W: std::io::Write>(writer: &mut Writer<W>, frames: [u32; 2]) {
  for number in 0..frames[0].max(frames[1]) {
    for (track, count) in frames.iter().enumerate() {
      if number < *count {
        let frame = synth::flac_frame(4096, number.into(), 5 + u64::from(number), 40);
        let pts = i64::from(number) * 4096;
        writer
          .write(track, Packet::new(&frame, pts, 4096))
          .expect("a frame");
      }
    }
  }
}

/// The blocks of two FLAC tracks: one of 3 × 4096 samples and an MD5, and
/// one of neither.
#[cfg(feature = "std")]
fn two_blocks() -> [flac::StreamInfo; 2] {
  let info = flac::StreamInfo::from_extradata(&Material::new().flac).expect("STREAMINFO");
  let handed = info
    .with_total_samples(3 * 4096, Some([0x51; 16]))
    .expect("a total");
  [handed, info]
}

/// **A writer over a file writes the patches where its stream began**
/// (`Writer::open_seekable`): over a sink that stands five bytes in, the
/// stream follows them, and each FLAC track's first page is written
/// again at five bytes and its offset; the sink is left at the stream's
/// end, and holds the oracle's bytes — the muxer over a sink that cannot
/// seek, of the blocks restated. So it does of a file that stands at 2³² +
/// 100, whose patches lie past 32 bits: each first page restated there,
/// the file's low bytes as they were, and the file left at its end; and of
/// a sink that stands as far in and holds no byte before, which fails a
/// law on one written there. `Writer::open` writes as over a sink that
/// cannot seek, whatever the options say.
///
/// Before this law a writer that narrowed a patch's place to 32 bits
/// passed every other.
#[test]
#[cfg(feature = "std")]
#[cfg_attr(miri, ignore = "writes files")]
fn a_writer_over_a_file_writes_the_patches_where_its_stream_began() {
  use std::io::{Seek, SeekFrom};

  use support::sink::Faulty;
  let [handed, info] = two_blocks();
  let tracks = [
    Track::new(Serial::new(1), Codec::Flac(handed)),
    Track::new(Serial::new(2), Codec::Flac(info)),
  ];
  let samples = |total: u64| info.with_total_samples(total, None).expect("a total");
  for (frames, blocks) in [
    ([3, 2], [handed, samples(8192)]),
    ([2, 1], [samples(8192), samples(4096)]),
  ] {
    let oracle = two_flacs(Sink::Unseekable, blocks, frames).0;
    let mut sink = std::io::Cursor::new(b"junk!".to_vec());
    sink.seek(SeekFrom::End(0)).expect("a seek");
    let mut writer = Writer::open_seekable(sink, &tracks, Options::default()).expect("a table");
    fill(&mut writer, frames);
    let (sink, _) = writer.finish().expect("an end");
    assert_eq!(sink.position(), 5 + oracle.len() as u64, "{frames:?}");
    assert_eq!(sink.get_ref()[..5], *b"junk!");
    assert_eq!(sink.get_ref()[5..], oracle, "{frames:?}");

    let far = (1 << 32) + 100;
    let sink = Faulty::new(1 << 16).standing_at(far);
    let mut writer = Writer::open_seekable(sink, &tracks, Options::default()).expect("a table");
    fill(&mut writer, frames);
    let (sink, _) = writer.finish().expect("an end");
    assert_eq!(sink.at(), far + oracle.len() as u64, "{frames:?}");
    assert_eq!(sink.bytes(), oracle, "{frames:?}");

    // The same of a file, which keeps the bytes it was never written as a
    // hole: on Unix, where a file system that holds it takes a few pages.
    #[cfg(unix)]
    {
      use std::io::{Read, Write};
      let mut file = tempfile::tempfile().expect("a file");
      file.write_all(&[0xEE; 200]).expect("the low bytes");
      file.seek(SeekFrom::Start(far)).expect("a seek");
      let mut writer = Writer::open_seekable(file, &tracks, Options::default()).expect("a table");
      fill(&mut writer, frames);
      let (mut file, _) = writer.finish().expect("an end");
      let end = file.stream_position().expect("a position");
      assert_eq!(end, far + oracle.len() as u64, "{frames:?}");
      let mut read = |at, len| {
        let mut bytes = vec![0; len];
        file.seek(SeekFrom::Start(at)).expect("a seek");
        file.read_exact(&mut bytes).expect("the bytes");
        bytes
      };
      assert_eq!(read(0, 200), [0xEE; 200]);
      assert_eq!(read(far, oracle.len()), oracle, "{frames:?}");
      assert_eq!(file.metadata().expect("its length").len(), end);
    }
  }

  // `Writer::open` writes as over a sink that cannot seek.
  let options = Options::default().with_sink(Sink::Seekable);
  let mut writer = Writer::open(Vec::new(), &tracks, options).expect("a table");
  fill(&mut writer, [3, 2]);
  let (written, _) = writer.finish().expect("an end");
  assert_eq!(
    written,
    two_flacs(Sink::Unseekable, [handed, info], [3, 2]).0
  );
}

/// A sink whose position another handle moves to its fifth byte once a
/// patch is written: before the sink is asked where it stands.
#[cfg(feature = "std")]
#[derive(Debug)]
struct MovedBack(std::io::Cursor<Vec<u8>>);

#[cfg(feature = "std")]
impl std::io::Write for MovedBack {
  fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
    self.0.write(bytes)
  }

  fn flush(&mut self) -> std::io::Result<()> {
    Ok(())
  }
}

#[cfg(feature = "std")]
impl std::io::Seek for MovedBack {
  fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
    if self.0.position() == 79 {
      self.0.set_position(5);
    }
    self.0.seek(to)
  }
}

/// **A file opened to append is an error, at the first patch**: it takes
/// the stream, and then the first patch after it, where the writer asks
/// once and finds it ([`WriteError::Moved`], [`Stage::AfterPatch`]). The
/// error carries the report of the stream the writer meant to write, and
/// the sink: the stream as written at open and that patch after it. Of a
/// file — on Unix, where POSIX has a file opened so write at its end,
/// wherever it was sent — and of a sink that writes so. And so is a sink
/// found short of the patch's end, its position moved back.
#[test]
#[cfg(feature = "std")]
#[cfg_attr(miri, ignore = "writes files")]
fn a_file_opened_to_append_is_an_error_at_the_first_patch() {
  use support::sink::Faulty;
  let [handed, info] = two_blocks();
  let tracks = [
    Track::new(Serial::new(1), Codec::Flac(handed)),
    Track::new(Serial::new(2), Codec::Flac(info)),
  ];
  let mut writer =
    Writer::open_seekable(Faulty::new(1 << 16), &tracks, Options::default()).expect("a table");
  fill(&mut writer, [2, 2]);
  let (sink, report) = writer.finish().expect("an end");
  let first_page = sink.bytes()[..79].to_vec();
  let unpatched = two_flacs(Sink::Unseekable, [info, info], [2, 2]).0;
  let end = unpatched.len() as u64;
  let judge = |error: &WriteError, stage, theirs: &oggoat::mux::MuxReport, bytes: &[u8]| {
    assert!(
      matches!(error, WriteError::Moved { expected: 79, found } if *found == end + 79),
      "{error}"
    );
    assert_eq!(stage, Stage::AfterPatch { patch: 1, of: 2 });
    assert_eq!(theirs, &report);
    assert_eq!(bytes, [&unpatched[..], &first_page].concat());
  };

  let sink = Faulty::new(1 << 16).appending();
  let mut writer = Writer::open_seekable(sink, &tracks, Options::default()).expect("a table");
  fill(&mut writer, [2, 2]);
  let error = writer.finish().expect_err("a sink that appends");
  judge(&error.error, error.stage, &error.report, error.sink.bytes());

  let sink = MovedBack(std::io::Cursor::new(Vec::new()));
  let mut writer = Writer::open_seekable(sink, &tracks, Options::default()).expect("a table");
  fill(&mut writer, [2, 2]);
  let error = writer.finish().expect_err("a sink moved back");
  assert!(
    matches!(
      error.error,
      WriteError::Moved {
        expected: 79,
        found: 5
      }
    ),
    "{error}"
  );
  assert_eq!(error.stage, Stage::AfterPatch { patch: 1, of: 2 });
  assert_eq!(error.report, report);

  #[cfg(unix)]
  {
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("append.ogg");
    let file = std::fs::OpenOptions::new()
      .append(true)
      .create(true)
      .open(&path)
      .expect("a file");
    let mut writer = Writer::open_seekable(file, &tracks, Options::default()).expect("a table");
    fill(&mut writer, [2, 2]);
    let error = writer.finish().expect_err("a file that appends");
    let bytes = std::fs::read(&path).expect("the file");
    judge(&error.error, error.stage, &error.report, &bytes);
  }
}

/// The review's stream whose last pages lie late (REVIEW-7, 63, rep3):
/// two Opus tracks of `head`, serial numbers 100 and 101, and a FLAC track
/// of a block that states 3 × 4096 samples and an MD5, serial number 102.
#[cfg(feature = "std")]
fn late_tracks(head: &[u8]) -> [Track<'_>; 3] {
  let head = opus::Head::parse(head).expect("an OpusHead");
  let info = flac::StreamInfo::from_extradata(&Material::new().flac).expect("STREAMINFO");
  let handed = info
    .with_total_samples(3 * 4096, Some([0x51; 16]))
    .expect("a total");
  [
    Track::new(Serial::new(100), Codec::Opus(head)),
    Track::new(Serial::new(101), Codec::Opus(head)),
    Track::new(Serial::new(102), Codec::Flac(handed)),
  ]
}

/// The pages of the review's stream: 20 ms.
#[cfg(feature = "std")]
fn late_options() -> Options {
  Options::default().with_page_duration(Duration::from_millis(20))
}

/// The packets of the review's stream ([`late_tracks`]): each Opus track
/// 50 packets of 960 samples from −312 and one cut to no sample, then the
/// FLAC track one frame of 4096 — which `finish` ends, short of its block.
#[cfg(feature = "std")]
fn write_late<W: std::io::Write>(writer: &mut Writer<W>) {
  let packet = [0xF8, 0xFF, 0xFE];
  for track in 0..2 {
    for index in 0..50 {
      writer
        .write(track, Packet::new(&packet, index * 960 - 312, 960))
        .expect("a packet");
    }
    writer
      .write(track, Packet::new(&packet, 50 * 960 - 312, 0))
      .expect("a packet cut to no sample");
  }
  let frame = synth::flac_frame(4096, 0, 5, 40);
  writer
    .write(2, Packet::new(&frame, 0, 4096))
    .expect("a frame");
}

/// **A finish that fails, at whatever call of its sink, names the stage
/// and the patch, and hands back the report and the sink**
/// ([`oggoat::io::FinishError`]): of a stream whose FLAC track owes a patch
/// after pages of two others, of one whose two FLAC tracks each owe one,
/// and of one that owes none, over a sink that takes each write whole and
/// over one that takes 30 bytes of each, every call the finish makes is
/// refused in turn. Each is [`WriteError::Io`] at its [`Stage`]: the last
/// pages; before a patch, at it, or after it, each by its number; the
/// seek back; the flush. After it nothing more is asked of the sink, and
/// the report is the one of the same stream at a good end, the entries
/// learned at the finish among them.
///
/// And the calls are these and no others: after the last page, for each
/// patch a seek to its place, its 79 bytes, and one question where the
/// sink stands; a seek to the stream's end; a flush.
#[test]
#[cfg(feature = "std")]
#[cfg_attr(miri, ignore = "writes a stream a hundred times")]
fn a_finish_that_fails_names_the_stage_and_hands_back_the_report_and_the_sink() {
  use std::io::SeekFrom;

  use oggoat::{io::FinishError, mux::MuxReport};
  use support::sink::{Call, Faulty};

  const ROOM: usize = 1 << 16;
  /// The streams: what a finish answers, and the calls made before it.
  type Finished = (Result<(Faulty, MuxReport), Box<FinishError<Faulty>>>, usize);
  fn finished(writer: Writer<Faulty>) -> Finished {
    let before = writer.get_ref().calls().len();
    (writer.finish().map_err(Box::new), before)
  }
  fn late(sink: Faulty) -> Finished {
    let head = synth::opus_head(1, 312);
    let mut writer =
      Writer::open_seekable(sink, &late_tracks(&head), late_options()).expect("a table");
    write_late(&mut writer);
    finished(writer)
  }
  fn two(sink: Faulty) -> Finished {
    let tracks = [1, 2].map(|serial| Track::new(Serial::new(serial), Codec::Flac(two_blocks()[0])));
    let mut writer = Writer::open_seekable(sink, &tracks, Options::default()).expect("a table");
    fill(&mut writer, [2, 2]);
    finished(writer)
  }
  fn none(sink: Faulty) -> Finished {
    let material = Material::new();
    let tracks = [Track::new(Serial::new(1), material.codec(Kind::Vp8))];
    let mut writer = Writer::open_seekable(sink, &tracks, Options::default()).expect("a table");
    let frame = synth::vp8_frame(true, true, 0, 50);
    writer.write(0, Packet::new(&frame, 0, 1)).expect("a frame");
    finished(writer)
  }
  /// Where the first page of the stream of `serial` begins.
  fn first_page(bytes: &[u8], serial: u32) -> u64 {
    (0..bytes.len() - 27)
      .find(|&at| {
        bytes[at..at + 4] == *b"OggS"
          && bytes[at + 5] & support::FIRST != 0
          && bytes[at + 14..at + 18] == serial.to_le_bytes()
      })
      .expect("the first page") as u64
  }

  let restated = |track, written| Uncarried::FlacRestated {
    track,
    stated: 3 * 4096,
    written,
  };
  for (stream, serials, learned) in [
    (
      late as fn(Faulty) -> Finished,
      &[102][..],
      &[restated(2, 4096), Uncarried::PagesLate { track: 2 }][..],
    ),
    (two, &[1, 2], &[restated(0, 8192), restated(1, 8192)]),
    (none, &[], &[]),
  ] {
    for at_most in [usize::MAX, 30] {
      let sink = || Faulty::new(ROOM).trickling(at_most);
      let (good, before) = stream(sink());
      let (good, report) = good.expect("an end");
      assert!(report.uncarried().ends_with(learned), "{report:?}");

      // The calls the finish makes, by the module's account of it.
      let calls = &good.calls()[before..];
      let pages = calls
        .iter()
        .take_while(|call| matches!(call, Call::Write(_)))
        .count();
      assert_ne!(pages, 0);
      let mut expected = vec![Stage::Pages; pages];
      let mut asked = calls[..pages].to_vec();
      let of = serials.len();
      for (patch, &serial) in (1..).zip(serials) {
        let place = first_page(good.bytes(), serial);
        asked.push(Call::Seek(SeekFrom::Start(place)));
        expected.push(Stage::BeforePatch { patch, of });
        let mut left = 79;
        while left > 0 {
          asked.push(Call::Write(left));
          expected.push(Stage::Patch { patch, of });
          left -= left.min(at_most);
        }
        asked.push(Call::Seek(SeekFrom::Current(0)));
        expected.push(Stage::AfterPatch { patch, of });
      }
      if of > 0 {
        let end = good.bytes().len() as u64;
        asked.push(Call::Seek(SeekFrom::Start(end)));
        expected.push(Stage::SeekBack);
      }
      asked.push(Call::Flush);
      expected.push(Stage::Flush);
      assert_eq!(calls, asked);

      // Each of them refused in turn.
      for (nth, stage) in (before..).zip(expected) {
        let error = stream(sink().failing_at(nth))
          .0
          .expect_err("a refused call");
        assert!(
          matches!(&error.error, WriteError::Io(error) if error.kind() == std::io::ErrorKind::Other),
          "{error}"
        );
        assert_eq!(error.stage, stage, "call {nth}");
        assert_eq!(error.report, report, "call {nth}");
        assert_eq!(error.sink.calls(), &good.calls()[..=nth]);
      }
    }
  }
}

/// **A track a library reader never opens is reported**: opusfile and
/// libvorbisfile open the file's first stream of their codec alone
/// ([`Uncarried::NotFirstOfCodec`]), so each Opus track after the first
/// and each Vorbis track after the first is reported — a Theora track
/// ahead of them all, and FLAC tracks, which libFLAC opens by their serial
/// numbers, among them, change nothing. A family opusfile does not open is
/// of the first Opus track alone ([`Uncarried::OpusFamily`]): a later
/// track of family 2 is one it never opens, and not one of a family it
/// refuses. A table of one track of each codec reports nothing.
#[test]
fn a_track_a_library_reader_never_opens_is_reported() {
  let material = Material::new();
  let family = |family: u8| {
    let mut head = synth::opus_head(4, PRE_SKIP);
    head[18] = family;
    head.extend_from_slice(&[4, 0, 0, 1, 2, 3]);
    head
  };
  let (zero, two) = (synth::opus_head(2, PRE_SKIP), family(2));
  fn opus(head: &[u8]) -> Codec<'_> {
    Codec::Opus(opus::Head::parse(head).expect("an OpusHead"))
  }
  let report = |codecs: &[Codec<'_>]| {
    let tracks: Vec<Track<'_>> = codecs
      .iter()
      .enumerate()
      .map(|(at, &codec)| Track::new(Serial::new(at as u32 + 1), codec))
      .collect();
    let muxer = Muxer::open(&tracks, Options::default()).expect("a table");
    muxer.report().uncarried().to_vec()
  };
  let never = |track| Uncarried::NotFirstOfCodec { track };
  assert_eq!(
    report(&[
      opus(&zero),
      material.codec(Kind::Vorbis),
      opus(&two),
      material.codec(Kind::Flac),
      material.codec(Kind::Theora),
      material.codec(Kind::Vorbis),
      material.codec(Kind::Flac),
      opus(&zero),
    ]),
    [never(2), never(5), never(7)]
  );
  assert_eq!(
    report(&[opus(&two), opus(&zero)]),
    [
      Uncarried::OpusFamily {
        track: 0,
        family: 2
      },
      never(1)
    ]
  );
  assert_eq!(report(&KINDS.map(|kind| material.codec(kind))), []);
}

/// **A file with nothing to play is refused, and so is an empty first
/// Opus stream that states a pre-skip; any other empty track is
/// reported**: the end that would leave no track with a packet is
/// refused by name, by the track's end and by the file's; the end of the
/// file's first Opus stream — the one opusfile reads, after any Theora
/// stream — with no packet and a pre-skip is refused by name, as opusfile
/// refuses the file; each refusal leaves the muxer open, and a packet
/// mends it. An Opus stream after the first, one whose pre-skip is zero,
/// and a track of another codec end with no packet, are reported, and the
/// file's other packets read back as written.
#[test]
fn a_file_with_nothing_to_play_and_an_empty_first_opus_stream_are_refused() {
  let material = Material::new();
  let empty = MuxRefusal::TrackEnd {
    track: 1,
    refusal: EndRefusal::OpusEmpty { pre_skip: PRE_SKIP },
  };
  let packet = synth::opus_packet(1, 40);

  // No packet anywhere: the last end is refused, before the Opus rule.
  let mut out = Vec::new();
  let mut muxer = opened(
    &material,
    &[Kind::Vorbis, Kind::Opus],
    Options::default(),
    &mut out,
  );
  let known = muxer.report().uncarried().to_vec();
  drain(muxer.end_track(0).expect("an end"), &mut out);
  assert_eq!(
    muxer.end_track(1).map(|_| ()),
    Err(MuxRefusal::NothingWritten)
  );
  assert_eq!(muxer.finish().map(|_| ()), Err(MuxRefusal::NothingWritten));
  assert!(!muxer.is_failed() && !muxer.is_finished());
  write(&mut muxer, 1, &packet, -i64::from(PRE_SKIP), 960, &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  let mut learned = known.clone();
  learned.push(Uncarried::NoPackets { track: 0 });
  assert_eq!(muxer.report().uncarried(), learned);
  let streams = read_back(&out);
  assert_eq!(streams[1].packets[2].data, packet);

  // The first Opus stream, after a Theora stream, with no packet: its
  // end refused, the second's taken.
  let mut out = Vec::new();
  let kinds = [Kind::Theora, Kind::Opus, Kind::Opus];
  let mut muxer = opened(&material, &kinds, Options::default(), &mut out);
  write(&mut muxer, 2, &packet, -i64::from(PRE_SKIP), 960, &mut out);
  assert_eq!(muxer.end_track(1).map(|_| ()), Err(empty));
  assert_eq!(muxer.finish().map(|_| ()), Err(empty));
  assert!(!muxer.is_failed() && !muxer.is_finished());
  // The second Opus stream is one opusfile never opens.
  let never = Uncarried::NotFirstOfCodec { track: 2 };
  assert_eq!(muxer.report().uncarried(), [never]);
  write(&mut muxer, 1, &packet, -i64::from(PRE_SKIP), 960, &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(
    muxer.report().uncarried(),
    [never, Uncarried::NoPackets { track: 0 }]
  );
  // The second Opus stream with no packet ends, reported.
  let mut out = Vec::new();
  let mut muxer = opened(&material, &kinds, Options::default(), &mut out);
  write(&mut muxer, 1, &packet, -i64::from(PRE_SKIP), 960, &mut out);
  drain(muxer.end_track(2).expect("an end"), &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(
    muxer.report().uncarried(),
    [
      never,
      Uncarried::NoPackets { track: 2 },
      Uncarried::NoPackets { track: 0 }
    ]
  );
  let streams = read_back(&out);
  assert!(streams.iter().all(|stream| stream.ended));
  assert_eq!(streams[1].packets[2].data, packet);
  assert_eq!(streams[2].packets.len(), 2);

  // The first Opus stream with no packet and a pre-skip of zero: a
  // stream of no sample, which opusfile takes — ended, reported.
  let head = synth::opus_head(2, 0);
  let tracks = [
    Track::new(
      Serial::new(1),
      Codec::Opus(opus::Head::parse(&head).expect("an OpusHead")),
    ),
    Track::new(Serial::new(2), material.codec(Kind::Opus)),
  ];
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  let mut out = Vec::new();
  drain(muxer.headers().expect("header pages"), &mut out);
  write(&mut muxer, 1, &packet, -i64::from(PRE_SKIP), 960, &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(
    muxer.report().uncarried(),
    [
      Uncarried::NotFirstOfCodec { track: 1 },
      Uncarried::NoPackets { track: 0 }
    ]
  );
  read_back(&out);
}

/// **The end comes track by track, in the order of their last packets**:
/// a track of no packet first, on a page of no segments. A page that ends
/// a track is the page of its last packet — but where that page is the
/// track's first of data, which FFmpeg's reader times back from its
/// position and would time forward as a last page, and in a video track,
/// whose last page FFmpeg's reader times forward a frame at a time: there
/// the page is handed out, and the track ends on a page of no packet.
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
      &synth::vorbis_packet(true, true, 8, 20),
      index * 1024,
      1024,
      &mut out,
    );
  }
  let before = support::pages(&out).len();
  assert_eq!(drain(muxer.finish().expect("an end"), &mut out), 7);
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
      (101, false, 2, 1920),
      (101, true, 0, 1920),
      (102, false, 2, 2048),
      (102, true, 0, 2048),
      // The last frame is two past its key frame, the first.
      (100, false, 2, 1 << SHIFT | 2),
      (100, true, 0, 1 << SHIFT | 2),
    ]
  );
  read_back(&out);
}

/// **The chapters of every track are judged together, as FFmpeg's reader
/// keeps one of a number for the file**: two tracks that state a chapter
/// otherwise — another start, another title, or one of them none — are
/// refused by name, in the order the reader reads the comments, a Theora
/// track's first; the same chapter in both, and chapters of other
/// numbers, are taken. A field that titles a chapter of a track read
/// before its own is no tag to the reader, and is refused by name, where
/// the same field of the track read first is one, and is taken. And what
/// the reader loses of each comment's fields is reported by its place, in
/// the table's order.
#[test]
fn chapters_are_judged_across_the_table_and_what_a_field_loses_is_reported() {
  let material = Material::new();
  let track = |serial, kind, comment| {
    Track::new(Serial::new(serial), material.codec(kind)).with_comment(comment)
  };
  let open = |tracks: &[Track<'_>]| Muxer::open(tracks, Options::default());
  let first = [Chapter::new(1, 0).with_title("first")];
  let second = [Chapter::new(1, 5).with_title("first")];
  let retitled = [Chapter::new(1, 0).with_title("second")];
  let untitled = [Chapter::new(1, 0)];
  // The chapters of the other track beside it, the numbers on either side.
  let other = [
    Chapter::new(0, 5).with_title("second"),
    Chapter::new(2, 5).with_title("second"),
  ];
  let chapters = |chapters| Comment::new().with_chapters(chapters);
  let conflict = |first, track| {
    Err(MuxOpenError::ChapterConflict {
      number: 1,
      first,
      track,
    })
  };
  for later in [&second, &retitled, &untitled] {
    for (a, b) in [(&first, later), (later, &first)] {
      assert_eq!(
        open(&[
          track(1, Kind::Opus, chapters(a)),
          track(2, Kind::Opus, chapters(&other)),
          track(3, Kind::Opus, chapters(b)),
        ])
        .map(|_| ()),
        conflict(0, 2),
        "{later:?}"
      );
    }
  }
  // A Theora track's comment is read first, wherever it is in the table.
  assert_eq!(
    open(&[
      track(1, Kind::Opus, chapters(&first)),
      track(2, Kind::Theora, chapters(&second)),
    ])
    .map(|_| ()),
    conflict(1, 0)
  );
  // The same chapter twice, and other numbers, are taken.
  for later in [&first[..], &other] {
    let tables = [
      track(1, Kind::Opus, chapters(&first)),
      track(2, Kind::Vorbis, chapters(later)),
    ];
    assert_eq!(open(&tables).expect("a table").report().uncarried(), []);
  }

  // A field that titles a chapter of a comment read before its own; one
  // of another number, and one read before it, are tags.
  let fields = [("ARTIST", "a"), ("chapter001name", "premier")];
  let field = Comment::new().with_fields(&fields);
  let refused = |track| {
    Err(MuxOpenError::Comment {
      track,
      refusal: CommentRefusal::ChapterField { index: 1 },
    })
  };
  for (tracks, answer) in [
    (
      [(Kind::Opus, chapters(&first)), (Kind::Vorbis, field)],
      refused(1),
    ),
    (
      [(Kind::Opus, field), (Kind::Theora, chapters(&first))],
      refused(0),
    ),
    (
      [(Kind::Opus, field), (Kind::Vorbis, chapters(&first))],
      Ok(()),
    ),
    (
      [(Kind::Opus, chapters(&other)), (Kind::Vorbis, field)],
      Ok(()),
    ),
    (
      [
        (Kind::Opus, Comment::new()),
        (Kind::Vorbis, field.with_chapters(&first)),
      ],
      Ok(()),
    ),
  ] {
    let [(a, b), (c, d)] = tracks;
    let opened = open(&[track(1, a, b), track(2, c, d)]);
    assert_eq!(opened.map(|_| ()), answer, "{tracks:?}");
  }

  // What a field loses, by its place.
  let five = [Chapter::new(5, 0).with_title("fi;ve")];
  let fields = [
    ("TITLE", "a"),
    ("title", "b"),
    ("EMPTY", ""),
    ("CHAPTER005NAME", "fi;ve"),
    ("DESCRIPTION", "words"),
  ];
  let titled = [Chapter::new(6, 0).with_title("")];
  let muxer = open(&[
    track(
      2,
      Kind::Vorbis,
      Comment::new().with_fields(&fields).with_chapters(&titled),
    ),
    track(1, Kind::Opus, chapters(&five)),
  ])
  .expect("a table");
  let lost = |track, at, loss| Uncarried::CommentField { track, at, loss };
  let told = [
    lost(0, CommentAt::Field(0), CommentLoss::Merged { with: 1 }),
    lost(0, CommentAt::Field(1), CommentLoss::Merged { with: 0 }),
    lost(0, CommentAt::Field(2), CommentLoss::Empty),
    lost(0, CommentAt::Field(3), CommentLoss::Semicolon),
    lost(
      0,
      CommentAt::Field(4),
      CommentLoss::Renamed { name: "comment" },
    ),
    lost(0, CommentAt::Chapter(0), CommentLoss::Empty),
  ];
  assert_eq!(muxer.report().uncarried(), told);
}

/// **A packet past 2³⁰ bytes is refused by its track's framing**, the
/// track named, before a page of it leaves, and the track takes another in
/// its place ([`oggoat::page::PageRefusal::PacketTooLong`]).
#[test]
#[cfg(target_pointer_width = "64")]
#[cfg_attr(miri, ignore = "asks for a gibibyte")]
fn a_packet_past_the_most_bytes_is_refused_by_its_track() {
  let material = Material::new();
  let mut out = Vec::new();
  let mut muxer = opened(&material, &[Kind::Opus], Options::default(), &mut out);
  // Zeros the system has not laid yet, behind a packet's first byte.
  let mut long = vec![0u8; (1 << 30) + 1];
  let packet = synth::opus_packet(3, 40);
  long[0] = packet[0];
  let pts = -i64::from(PRE_SKIP);
  assert_eq!(
    muxer.write(0, Packet::new(&long, pts, 960)).map(|_| ()),
    Err(MuxRefusal::Page {
      track: 0,
      refusal: oggoat::page::PageRefusal::PacketTooLong {
        bytes: (1 << 30) + 1
      }
    })
  );
  write(&mut muxer, 0, &packet, pts, 960, &mut out);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(read_back(&out)[0].packets.len(), 3);
}

/// **A table of more streams than FFmpeg's reader makes of a file is
/// refused by name**: a thousand tracks and pictures together open — of
/// 998 tracks and two pictures on one of them, and on two of them, and of
/// one track and 999 pictures — and one more, of a track or of a picture,
/// is refused ([`MuxOpenError::TooManyStreams`]).
#[test]
#[cfg_attr(miri, ignore = "opens a thousand tracks of a page buffer each")]
fn a_table_of_more_than_a_thousand_streams_is_refused() {
  let material = Material::new();
  // A GIF of 1 by 1, and no frame in it.
  let image = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
  let picture = Picture::from_image(3, "", image).expect("a picture");
  let pictures = [picture; 1000];
  let open = |tracks: usize, on: &[(usize, usize)]| {
    let mut table: Vec<_> = (0..tracks)
      .map(|track| Track::new(Serial::new(track as u32), material.codec(Kind::Vp8)))
      .collect();
    for &(track, count) in on {
      let comment = Comment::new().with_pictures(&pictures[..count]);
      table[track] = table[track].with_comment(comment);
    }
    Muxer::open(&table, Options::default()).map(|_| ())
  };
  let refused = |streams| {
    Err(MuxOpenError::TooManyStreams {
      streams,
      most: 1000,
    })
  };
  assert_eq!(open(1000, &[]), Ok(()));
  assert_eq!(open(1001, &[]), refused(1001));
  assert_eq!(open(998, &[(997, 2)]), Ok(()));
  assert_eq!(open(998, &[(0, 1), (997, 1)]), Ok(()));
  assert_eq!(open(998, &[(0, 2), (997, 1)]), refused(1001));
  assert_eq!(open(1, &[(0, 999)]), Ok(()));
  assert_eq!(open(1, &[(0, 1000)]), refused(1001));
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
    // The same comment is one Opus's header states. Sixty-four of the
    // field are past the 2³⁰ bytes a packet has, and so are a comment as
    // long as one and the other headers.
    assert_eq!(open(&[opus.with_comment(comment)]), Ok(()));
    let most = 1 << 30;
    let mut fields = vec![fields[0]; 64];
    let of = |fields: &[(&str, &str)]| {
      let comment = Comment::new().with_fields(fields);
      (
        comment.encoded_len(),
        open(&[vorbis, opus.with_comment(comment)]),
      )
    };
    let (refused, table) = of(&fields);
    let Err(refusal @ CommentRefusal::TooLong { bytes }) = refused else {
      panic!("{refused:?}");
    };
    assert!(bytes > most, "{bytes}");
    assert_eq!(table, Err(MuxOpenError::Comment { track: 1, refusal }));
    fields[63].1 = &long[..long.len() - (bytes - most)];
    let (len, table) = of(&fields);
    assert_eq!(len, Ok(most));
    let headers = most + oggoat::mapping::opus::TAGS_PREFIX.len() + 19;
    assert_eq!(
      table,
      Err(MuxOpenError::Header {
        track: 1,
        refusal: HeaderRefusal::TooLong { bytes: headers }
      })
    );
  }
  // FFmpeg's reader keeps a Theora header's length in 16 bits: a comment
  // header of 65 535 bytes opens, and one more is refused by name.
  let theora = Track::new(Serial::new(8), material.codec(Kind::Theora));
  let empty = Comment::new()
    .with_fields(&[("C", "")])
    .encoded_len()
    .expect("a comment");
  for (bytes, opens) in [(65_535, true), (65_536, false)] {
    let value = "c".repeat(bytes - oggoat::mapping::theora::COMMENT_PREFIX.len() - empty);
    let fields = [("C", value.as_str())];
    let opened = open(&[
      opus,
      theora.with_comment(Comment::new().with_fields(&fields)),
    ]);
    if opens {
      assert_eq!(opened, Ok(()));
    } else {
      assert_eq!(
        opened,
        Err(MuxOpenError::Header {
          track: 1,
          refusal: HeaderRefusal::TheoraHeaderTooLong { bytes }
        })
      );
    }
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
#[derive(Debug)]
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
    .map(|index| synth::vorbis_packet(true, true, 100 + index, 90))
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
      refusal: PacketRefusal::Overlap { .. }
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

  drain(muxer.end_track(1).expect("a last page"), &mut by_hand);
  writer.end_track(1).expect("an end");
  drain(muxer.finish().expect("an end"), &mut by_hand);
  // What the sink has taken is every page handed out so far.
  let counted: u64 = (0..2)
    .map(|track| writer.muxer().counts(track).expect("a track").bytes)
    .sum();
  assert_eq!(writer.written(), counted);
  let (sink, _) = writer.finish().expect("an end");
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
  // In the header pages: the table was good, the sink was not — and the
  // sink comes back, holding what it took.
  let error = Writer::open(sink(100), &tracks, Options::default()).expect_err("a full sink");
  assert!(matches!(error.error, WriteError::Io(_)), "{error}");
  assert_eq!(error.to_string(), "the sink failed: the sink is full");
  assert_eq!((error.sink.taken.len(), error.sink.room), (100, 0));
  // `?` carries the error alone where the sink is not wanted.
  assert!(matches!(WriteError::from(error), WriteError::Io(_)));
  // A table that is refused reaches the sink with no byte, and the sink
  // comes back as it went in.
  let error = Writer::open(sink(7), &[], Options::default()).expect_err("no table");
  assert!(matches!(
    error.error,
    WriteError::Open(MuxOpenError::NoTracks)
  ));
  assert_eq!((error.sink.taken.len(), error.sink.room), (0, 7));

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
  let big = synth::vorbis_packet(false, false, 1, 3 * BODY_BYTES_MAX);
  let mut writer =
    Writer::open(sink(headers + 70_000), &tracks, Options::default()).expect("a table");
  writer
    .write(0, Packet::new(b"\0small", 0, 64))
    .expect("a packet");
  let error = writer
    .write(0, Packet::new(&big, 64, 128))
    .expect_err("a full sink");
  assert!(matches!(error, WriteError::Io(_)), "{error}");
  assert_eq!(error.to_string(), "the sink failed: the sink is full");
  failed(&mut writer);
  assert!(writer.muxer().is_failed());
  // The end is refused, and the sink comes back with the refusal: what
  // it holds is what it took before it failed.
  let error = writer.finish().expect_err("a failed writer");
  assert!(matches!(
    (&error.error, error.stage),
    (WriteError::Refused(MuxRefusal::Failed), Stage::Pages)
  ));
  assert_eq!(
    error.to_string(),
    "the stream is not delivered: at the last pages: the muxer failed: pages were left unread"
  );
  assert_eq!(error.sink.taken.len(), headers + 70_000);
  assert_eq!(error.sink.taken[..4], *b"OggS");

  // At a track's last page.
  let mut writer = Writer::open(sink(headers), &tracks, Options::default()).expect("a table");
  writer
    .write(0, Packet::new(b"\0held", 0, 64))
    .expect("a packet");
  assert!(matches!(writer.end_track(0), Err(WriteError::Io(_))));
  failed(&mut writer);
  // A writer whose write failed is still the caller's, and its sink with
  // it: nothing is ended, nothing is flushed.
  assert_eq!(writer.written(), headers as u64);
  assert_eq!(writer.into_sink().taken.len(), headers);

  // At the end.
  let mut writer = Writer::open(sink(headers), &tracks, Options::default()).expect("a table");
  writer
    .write(0, Packet::new(b"\0held", 0, 64))
    .expect("a packet");
  assert_eq!(writer.written(), headers as u64);
  let error = writer.finish().expect_err("a full sink");
  assert!(matches!(
    (&error.error, error.stage),
    (WriteError::Io(_), Stage::Pages)
  ));
  // `?` carries the error alone where the rest is not wanted.
  let carried: Result<(), WriteError> = (|| Err(error)?)();
  assert!(matches!(carried, Err(WriteError::Io(_))));

  // A writer that has not failed gives its sink up too, at any moment.
  let writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
  assert!(!writer.muxer().is_failed());
  assert_eq!(writer.into_sink().len(), headers);
}

/// A sink that takes every byte and counts its flushes, each of which
/// fails where `fails` says.
#[cfg(feature = "std")]
#[derive(Debug, Default)]
struct Flushing {
  taken: Vec<u8>,
  flushes: usize,
  fails: bool,
}

#[cfg(feature = "std")]
impl std::io::Write for Flushing {
  fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
    self.taken.extend_from_slice(bytes);
    Ok(bytes.len())
  }

  fn flush(&mut self) -> std::io::Result<()> {
    self.flushes += 1;
    if self.fails {
      return Err(std::io::Error::other("the flush failed"));
    }
    Ok(())
  }
}

/// **The end flushes the sink, and a flush that fails is the end's
/// error**: a good end flushes the sink once, after the last page, and
/// hands it back; a flush that fails is [`WriteError::Io`] with the sink,
/// every page in it — the caller is not told of a good end its sink did
/// not take — and the report of the good end. A sink in a `BufWriter`
/// takes its last bytes at that flush.
#[cfg(feature = "std")]
#[test]
fn the_end_flushes_the_sink_and_a_flush_that_fails_is_its_error() {
  let material = Material::new();
  let tracks = [Track::new(Serial::new(1), material.codec(Kind::Vorbis))];
  // Short blocks: the first lasts 128, as FFmpeg's reader reads it.
  let packets: Vec<(Vec<u8>, i64, u64)> = [(-128, 128), (0, 128), (128, 128)]
    .into_iter()
    .enumerate()
    .map(|(seed, (pts, duration))| {
      (
        synth::vorbis_packet(false, false, seed as u64, 40),
        pts,
        duration,
      )
    })
    .collect();
  fn begun<W: std::io::Write>(
    sink: W,
    tracks: &[Track<'_>],
    packets: &[(Vec<u8>, i64, u64)],
  ) -> Writer<W> {
    let mut writer = Writer::open(sink, tracks, Options::default()).expect("a table");
    for (data, pts, duration) in packets {
      writer
        .write(0, Packet::new(data, *pts, *duration))
        .expect("a packet");
    }
    writer
  }
  let (whole, _) = begun(Vec::new(), &tracks, &packets)
    .finish()
    .expect("an end");
  assert!(read_back(&whole)[0].ended);

  let flushing = |fails| {
    let sink = Flushing {
      fails,
      ..Flushing::default()
    };
    let writer = begun(sink, &tracks, &packets);
    // The pages went in; the end has not come.
    assert_eq!(writer.get_ref().flushes, 0);
    writer
  };
  let (sink, report) = flushing(false).finish().expect("an end");
  assert_eq!((sink.taken, sink.flushes), (whole.clone(), 1));
  assert!(report.is_empty());

  let error = flushing(true).finish().expect_err("a flush that fails");
  assert!(matches!(error.error, WriteError::Io(_)), "{error}");
  assert_eq!((error.stage, &error.report), (Stage::Flush, &report));
  assert_eq!(
    error.to_string(),
    "the stream is not delivered: at the flush: the sink failed: the flush failed"
  );
  assert_eq!((error.sink.taken, error.sink.flushes), (whole, 1));
}

/// **The adapter hands back the sink, and the report with it**: at a
/// good end, what the output does not hold; at an end that is refused,
/// the sink as it stands, with the refusal's name — and an end asked of
/// a track first leaves the writer whole, to be mended.
#[cfg(feature = "std")]
#[test]
fn the_adapter_hands_back_the_sink_and_the_report() {
  let material = Material::new();
  let head = synth::opus_head(2, 3840);
  let tracks = [
    Track::new(Serial::new(1), material.codec(Kind::Vp8)),
    Track::new(
      Serial::new(2),
      Codec::Opus(opus::Head::parse(&head).expect("an OpusHead")),
    ),
    Track::new(Serial::new(3), material.codec(Kind::Flac)),
  ];
  let packet = synth::opus_packet(3, 40);
  let short = MuxRefusal::TrackEnd {
    track: 1,
    refusal: EndRefusal::OpusBelowPreSkip {
      samples: 960,
      pre_skip: 3840,
    },
  };
  let begun = || {
    let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
    assert!(writer.report().is_empty());
    writer
      .write(0, Packet::new(&synth::vp8_frame(true, true, 0, 50), 0, 1))
      .expect("a key frame");
    writer
      .write(0, Packet::new(&synth::vp8_frame(false, false, 1, 50), 5, 1))
      .expect("an invisible frame");
    writer
      .write(0, Packet::new(&synth::vp8_frame(false, true, 2, 50), 1, 1))
      .expect("a frame");
    writer
      .write(1, Packet::without_duration(&packet, -3840))
      .expect("a packet");
    writer
  };

  // The end is refused: the sink comes back, holding the pages written
  // and no last page.
  let writer = begun();
  let written = writer.written();
  let error = writer.finish().expect_err("a short stream");
  assert!(
    matches!(error.error, WriteError::Refused(refusal) if refusal == short),
    "{error}"
  );
  assert_eq!(
    error.to_string(),
    "the stream is not delivered: at the last pages: track 1's end: an Opus stream of 960 samples is shorter than its pre-skip of 3840"
  );
  assert_eq!(error.stage, Stage::Pages);
  // The entries known by then: no track was ended.
  assert_eq!(
    error.report.uncarried(),
    [Uncarried::InvisibleFrameTimes { track: 0 }]
  );
  let sink = error.sink;
  assert_eq!(sink.len() as u64, written);
  assert!(support::pages(&sink).iter().all(|page| !page.is_last()));

  // Asked of the track first, the refusal leaves the writer whole.
  let mut writer = begun();
  assert!(matches!(
    writer.end_track(1),
    Err(WriteError::Refused(refusal)) if refusal == short
  ));
  assert_eq!(writer.written(), written);
  assert!(!writer.muxer().is_failed());
  for index in 1..4 {
    writer
      .write(1, Packet::without_duration(&packet, index * 960 - 3840))
      .expect("a packet");
  }
  writer.end_track(1).expect("an end");
  assert_eq!(
    writer.report().uncarried(),
    [Uncarried::InvisibleFrameTimes { track: 0 }]
  );
  let (sink, report) = writer.finish().expect("an end");
  assert_eq!(
    report.uncarried(),
    [
      Uncarried::InvisibleFrameTimes { track: 0 },
      Uncarried::NoPackets { track: 2 }
    ]
  );
  let streams = read_back(&sink);
  assert!(streams.iter().all(|stream| stream.ended));
  assert_eq!(opus_spans(&sink), [Ok((0, 3840))]);
  // The invisible frame is counted with the frame shown after it — two
  // frames through its end, and not the six its own time would have
  // counted — and shares a page with it; the track ends on a page of no
  // packet, which states the last position.
  let positions: Vec<u64> = streams[0].pages[2..]
    .iter()
    .map(|page| page.granule)
    .collect();
  assert_eq!(
    positions,
    [
      1 << 32 | 3 << 30,
      2 << 32 | 3 << 30 | 2 << 3,
      2 << 32 | 3 << 30 | 2 << 3
    ]
  );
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
  /// Whether the last Vorbis packet was of the long block.
  long: bool,
  /// The VP8 packets since the last key frame.
  distance: u64,
  /// The invisible VP8 frames since the last frame shown.
  run: u64,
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
      long: false,
      distance: 0,
      run: 0,
    }
  }

  /// The next packet: its bytes, its time and its duration. `long` asks
  /// for a Vorbis packet of the long block, and for a VP8 frame that is
  /// not shown.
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
      Kind::Vorbis => {
        // The Vorbis I specification, 4.3.8: a quarter of the packet's
        // block and of the block before it. The first gives no sample,
        // and is presented before the zero as FFmpeg's encoders present
        // it: for a quarter of its block and of the block taken to lie
        // before it — the first mode's, the short one, which is also
        // what a long block's window says here.
        // A short block right after a long one that ends at zero is
        // refused: FFmpeg's reader would read it short.
        let long = long || (self.written.len() == 1 && self.long);
        let duration = synth::vorbis_samples(self.long, long);
        if first {
          self.next = -(duration as i64);
        }
        let after_long = core::mem::replace(&mut self.long, long);
        let position = (self.next + duration as i64) as u64;
        (
          synth::vorbis_packet(after_long, long, seed, len),
          duration,
          position,
        )
      }
      Kind::Flac => {
        // RFC 9639, section 9.1.1: the block size the frame's header
        // states, by a code, in a byte or in two.
        let duration = [4096, 576, 44, 1000][seed as usize % 4];
        (
          synth::flac_block(duration as u32, pts as u64, seed, len),
          duration,
          pts as u64 + duration,
        )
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
        // FFmpeg's writer (`ogg_write_packet_internal`, `oggenc.c`): the
        // frames through this one above bit 32; a shown frame's three at
        // bit 30, an invisible one's the invisible frames before it since
        // the last shown, 0 to 3 — this writer's held at 3 from a run's
        // fourth on, where FFmpeg's counts the fifth 0 again; the packets
        // since the key frame at bit 3. An invisible frame is counted with
        // the frame shown after it (`vp8_gptopts`, `oggparsevp8.c`), and
        // takes no time: here it states the times libavcodec gives it, the
        // next frame's. No key frame comes inside a run, which is refused.
        let key = (key && self.run < 2) || first;
        let hidden = long && !key && self.run < 9;
        // A frame after a run's second or later joins that one's page,
        // with the run from its second: of at most nine such frames, of
        // 28 lacing values each, a page holds them all.
        let len = if self.run >= 2 { len.min(7_000) } else { len };
        self.distance = if key { 0 } else { self.distance + 1 };
        let count = pts as u64 + 1;
        let invisible = if hidden { self.run.min(3) } else { 3 };
        self.run = if hidden { self.run + 1 } else { 0 };
        let position = count << 32 | invisible << 30 | self.distance << 3;
        if hidden {
          self
            .written
            .push((synth::vp8_frame(false, false, seed, len), position));
          let (data, _) = self.written.last().expect("the frame");
          return (data.clone(), pts, 1);
        }
        (synth::vp8_frame(key, true, seed, len), 1, position)
      }
    };
    let pts = self.next;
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
  /// completes — whether the packet stated its duration or stated none; a
  /// video track's key frames alone on their pages, VP8 frames that are
  /// not shown in runs among them; every track ended; the counts what was
  /// written; and no call with more entries for the report than the muxer
  /// says one has.
  #[test]
  #[cfg_attr(miri, ignore = "the lengths this draws take Miri hours")]
  fn any_tracks_packets_in_any_order_read_back_as_written(
    kinds in prop::collection::vec(kind(), 1..=5),
    steps in prop::collection::vec(
      (0usize..5, prop_oneof![8 => 1usize..=400, 1 => 60_000usize..=140_000], prop::bool::weighted(0.15), any::<bool>(), any::<bool>()),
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
    for (seed, (track, len, key, long, stated)) in steps.into_iter().enumerate() {
      let track = track % kinds.len();
      let (data, pts, duration) = models[track].packet(len, key, long, seed as u64);
      let packet = if stated {
        Packet::new(&data, pts, duration)
      } else {
        Packet::without_duration(&data, pts)
      };
      write_packet(&mut muxer, track, packet, &mut out);
    }
    // A file of no packet at all would play nothing: it is refused, and
    // the muxer stays open.
    if models.iter().all(|model| model.written.is_empty()) {
      prop_assert_eq!(muxer.finish().map(|_| ()), Err(MuxRefusal::NothingWritten));
      prop_assert!(!muxer.is_finished() && !muxer.is_failed());
      return Ok(());
    }
    // Nor would opusfile play a file whose first Opus stream holds no
    // packet and states a pre-skip: its end is refused, and a packet
    // mends it.
    if let Some(track) = kinds.iter().position(|kind| *kind == Kind::Opus)
      && models[track].written.is_empty()
    {
      prop_assert_eq!(
        muxer.finish().map(|_| ()),
        Err(MuxRefusal::TrackEnd {
          track,
          refusal: EndRefusal::OpusEmpty { pre_skip: PRE_SKIP },
        })
      );
      prop_assert!(!muxer.is_finished() && !muxer.is_failed());
      let (data, pts, duration) = models[track].packet(40, false, false, 0);
      write(&mut muxer, track, &data, pts, duration, &mut out);
    }
    let before = muxer.report().uncarried().len();
    drain(muxer.finish().expect("an end"), &mut out);
    let added = &muxer.report().uncarried()[before..];
    prop_assert!(added.len() <= muxer.finish_entries_max(), "{:?}", added);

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
        // A packet is continued only where a page could not hold it, or
        // where the packet after it joins its end: here, a VP8 run's
        // invisible frame of a count past zero, whose page the frame
        // after it ends on.
        let joined = model.kind == Kind::Vp8
          && data[0] & 0x10 == 0
          && model.written[index].1 >> 30 & 3 != 0
          && index + 1 < model.written.len();
        if joined {
          prop_assert_eq!(packets[index + 1].last_page, packet.last_page, "track {} packet {}", track, index);
        } else if packet.first_page != packet.last_page {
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

/// The tracks — by serial number — of the pages of `bytes` that lie a
/// span of `hold` ticks or more after a page whose time is later: of
/// every page that states a position but a header page's, each at the
/// time its position states, in ticks of 48 kHz — the Opus tracks'
/// clock, the pre-skip off — or of a VP8 track's frames at 25 per second,
/// counted at 48 kHz.
fn late_serials(bytes: &[u8], vp8: &[u32], hold: i64) -> Vec<u32> {
  let mut late = Vec::new();
  let mut latest: Option<i64> = None;
  for page in support::pages(bytes) {
    if page.granule == 0 || page.granule == u64::MAX {
      continue;
    }
    let time = if vp8.contains(&page.serial) {
      (page.granule >> 32) as i64 * 48_000 / 25
    } else {
      page.granule as i64 - i64::from(PRE_SKIP)
    };
    if latest.is_some_and(|latest| latest - time >= hold) {
      if !late.contains(&page.serial) {
        late.push(page.serial);
      }
    } else if latest.is_none_or(|latest| time > latest) {
      latest = Some(time);
    }
  }
  late.sort_unstable();
  late
}

/// The tracks — by serial number, from 100 — that `report` says have
/// pages late ([`Uncarried::PagesLate`]).
fn reported_late(report: &[Uncarried]) -> Vec<u32> {
  let mut late: Vec<u32> = report
    .iter()
    .filter_map(|entry| match entry {
      Uncarried::PagesLate { track } => Some(100 + *track as u32),
      _ => None,
    })
    .collect();
  late.sort_unstable();
  late
}

/// **Pages lie in the order of their times, as far as a page's span,
/// and a track's that do not are reported**: thirty Opus tracks written
/// in the order of their packets' times, each stopping at its own time
/// and the first after a second — and VP8 with Opus, the video stopping
/// early — each track ended when its packets end, or none before the
/// file is. Where each is ended so, no page lies a page's span or more
/// — a second by default, or the duration set — after a page whose time
/// is later, the last page of no packet among them, and nothing is
/// reported. Where none is, a track's last pages wait for the file's end
/// ([`Uncarried::PagesLate`]) — the video's last frame, and the last
/// pages of the tracks that stop first — and in every case the report
/// names every track a page of which lies so late, and no other.
///
/// Before this law a track that stopped held its last page to the end of
/// the file: thirty tracks of Opus put a page ending at a second after
/// pages ending at nineteen. And then the last pages of the tracks not
/// ended lay up to nineteen seconds late, and nothing said so.
#[test]
#[cfg_attr(miri, ignore = "writes thousands of pages")]
fn pages_lie_in_the_order_of_their_times_and_pages_late_are_reported() {
  let material = Material::new();
  let packet = synth::opus_packet(1, 30);
  for page_millis in [1000u64, 0, 200] {
    let options = Options::new().with_page_duration(Duration::from_millis(page_millis));
    let hold = match page_millis {
      0 => 48_000,
      millis => millis as i64 * 48,
    };
    for ended in [true, false] {
      let context = format!("{page_millis} ms, ended {ended}");
      // Thirty tracks of 20 ms packets, track `n` stopping after `n + 1`
      // seconds' worth.
      let kinds = [Kind::Opus; 30];
      let mut out = Vec::new();
      let mut muxer = opened(&material, &kinds, options, &mut out);
      for index in 0..30 * 50 {
        for track in 0..kinds.len() {
          let last = (track as i64 + 1) * 50 - 1;
          if index <= last {
            let pts = index * 960 - i64::from(PRE_SKIP);
            write(&mut muxer, track, &packet, pts, 960, &mut out);
          }
          if ended && index == last {
            drain(muxer.end_track(track).expect("an end"), &mut out);
          }
        }
      }
      drain(muxer.finish().expect("an end"), &mut out);
      read_back(&out);
      let late = late_serials(&out, &[], hold);
      assert_eq!(late, reported_late(muxer.report().uncarried()), "{context}");
      if ended || page_millis > 0 {
        assert_eq!(late.is_empty(), ended, "{context}: {late:?}");
      }

      // VP8 with Opus: the frames stop after a second, the sound goes on
      // for five.
      let mut out = Vec::new();
      let mut muxer = opened(
        &material,
        &[Kind::Vp8, Kind::Opus, Kind::Opus],
        options,
        &mut out,
      );
      for index in 0..250i64 {
        if index % 2 == 0 && index < 50 {
          let frame = synth::vp8_frame(index == 0, true, index as u64, 60);
          write(&mut muxer, 0, &frame, index / 2, 1, &mut out);
          if ended && index == 48 {
            drain(muxer.end_track(0).expect("an end"), &mut out);
          }
        }
        for track in 1..3 {
          let pts = index * 960 - i64::from(PRE_SKIP);
          write(&mut muxer, track, &packet, pts, 960, &mut out);
        }
      }
      drain(muxer.finish().expect("an end"), &mut out);
      read_back(&out);
      let late = late_serials(&out, &[100], hold);
      assert_eq!(late, reported_late(muxer.report().uncarried()), "{context}");
      // With no span set, the sound's pages wait to be full, and the
      // video's last is not late beside them.
      if ended || page_millis > 0 {
        assert_eq!(
          late,
          if ended { vec![] } else { vec![100] },
          "{context}: the video's last frame waits for its end"
        );
      }
    }
  }
}

/// A sink that unwinds at its `nth` write — having taken one byte of it
/// first, where `partly` — or at its flush, where `nth` is past every
/// write.
#[cfg(feature = "std")]
#[derive(Debug)]
struct Unwinding {
  taken: Vec<u8>,
  nth: usize,
  partly: bool,
}

#[cfg(feature = "std")]
impl std::io::Write for Unwinding {
  fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
    if self.nth == 0 {
      panic!("the sink unwinds");
    }
    self.nth -= 1;
    if self.nth == 0 && self.partly {
      self.taken.push(bytes[0]);
      return Ok(1);
    }
    self.taken.extend_from_slice(bytes);
    Ok(bytes.len())
  }

  fn flush(&mut self) -> std::io::Result<()> {
    if self.nth > 1000 {
      panic!("the sink unwinds at its flush");
    }
    Ok(())
  }
}

/// **A sink that unwinds leaves the writer failed**: caught, a panic in
/// the sink while a packet's pages or a track's end are written — at a
/// page's header, between its header and its body, or after taking one
/// byte of a page — leaves the output cut there, and every later call of
/// the writer is refused by name ([`MuxRefusal::Failed`]): no end is made
/// of a stream cut short. A panic in the flush of the file's end leaves
/// no writer to call, and no `Ok`.
#[cfg(feature = "std")]
#[test]
fn a_sink_that_unwinds_leaves_the_writer_failed() {
  use std::panic::{AssertUnwindSafe, catch_unwind};
  let material = Material::new();
  let tracks = [
    Track::new(Serial::new(1), material.codec(Kind::Opus)),
    Track::new(Serial::new(2), material.codec(Kind::Opus)),
  ];
  let packet = synth::opus_packet(1, 30);
  let at = -i64::from(PRE_SKIP);
  // The header pages are eight writes of the sink: a header and a body
  // each of the two pages of each track. The first packet of each is held
  // on its first page of data; a track's end hands that page out with a
  // page of no packet after it, four writes.
  for (call, nth, partly) in [
    ("a packet", 8, false),
    ("a packet's page, between its header and its body", 9, false),
    ("a packet's page, a byte into its header", 9, true),
    ("a track's end", 8, false),
    ("a track's end, a byte into its body", 10, true),
    ("a second track's end", 12, false),
  ] {
    let mut writer = Writer::open(
      Unwinding {
        taken: Vec::new(),
        nth,
        partly,
      },
      &tracks,
      Options::default(),
    )
    .expect("a table");
    writer
      .write(0, Packet::new(&packet, at, 960))
      .expect("a packet");
    writer
      .write(1, Packet::new(&packet, at, 960))
      .expect("a packet");
    let unwound = catch_unwind(AssertUnwindSafe(|| match call {
      _ if call.starts_with("a packet") => {
        let big = synth::opus_packet(2, 1200);
        for index in 1..100 {
          writer
            .write(0, Packet::new(&big, at + index * 960, 960))
            .expect("a packet");
        }
      }
      _ if call.starts_with("a track's end") => writer.end_track(0).expect("an end"),
      _ => {
        writer.end_track(1).expect("an end");
        writer.end_track(0).expect("an end");
      }
    }));
    assert!(unwound.is_err(), "{call}: the sink unwound");
    assert!(writer.muxer().is_failed(), "{call}");
    assert!(
      matches!(
        writer.write(1, Packet::new(&packet, at + 960, 960)),
        Err(WriteError::Refused(MuxRefusal::Failed))
      ),
      "{call}"
    );
    assert!(
      matches!(
        writer.end_track(1),
        Err(WriteError::Refused(MuxRefusal::Failed))
      ),
      "{call}"
    );
    let error = writer.finish().expect_err("a writer failed");
    assert!(
      matches!(error.error, WriteError::Refused(MuxRefusal::Failed)),
      "{call}: {error}"
    );
  }
  // At the flush of the file's end, every page in: the writer is spent,
  // and no `Ok` is made.
  let mut writer = Writer::open(
    Unwinding {
      taken: Vec::new(),
      nth: usize::MAX,
      partly: false,
    },
    &tracks,
    Options::default(),
  )
  .expect("a table");
  for track in 0..2 {
    writer
      .write(track, Packet::new(&packet, at, 960))
      .expect("a packet");
  }
  let finished = catch_unwind(AssertUnwindSafe(|| writer.finish().is_ok()));
  assert!(finished.is_err(), "the flush unwound");
}

/// **A gap past a page's span after a stall is taken**: VP8 and Theora
/// with Opus, written in the order of their times, the video stopping —
/// past a page's span, so the sound hands out the page the video held,
/// all but its last frame — and going on after it: at the fiftieth
/// frame, or right after the packet of sound that hands the page out —
/// which it does, the page holding two frames or more;
/// and then stopping for good while the sound goes on. With pages of a
/// second and of 200 ms. Every frame is taken, and read back at its
/// time, and the video still ends on a page of no packet after its last
/// frame's.
///
/// Before this law the frame after the gap was refused as having no
/// packet to share its page with
/// ([`oggoat::page::PageRefusal::NoPacketToJoin`]), and every frame
/// after it: the frame before the gap was carried to the next page,
/// where the framing did not look for it.
#[test]
fn a_gap_past_a_pages_span_after_a_stall_is_taken() {
  let material = Material::new();
  let packet = synth::opus_packet(1, 30);
  let sound_nanos = |index: i64| index * 20_000_000 - i64::from(PRE_SKIP) * 1_000_000 / 48;
  let video_pages = |out: &[u8]| {
    support::pages(out)
      .iter()
      .filter(|page| page.serial == 100)
      .count()
  };
  for video in [Kind::Vp8, Kind::Theora] {
    // A frame every 40 ms at 25 per second; for Theora, at its 30000/1001
    // per second.
    let frame_nanos = |frame: i64| match video {
      Kind::Vp8 => frame * 40_000_000,
      _ => frame * 1001 * 1_000_000_000 / 30_000,
    };
    for page_millis in [1000u64, 200] {
      for right_after in [false, true] {
        let context = format!("{video:?}, {page_millis} ms, right after {right_after}");
        let options = Options::new().with_page_duration(Duration::from_millis(page_millis));
        let mut out = Vec::new();
        let mut muxer = opened(&material, &[video, Kind::Opus], options, &mut out);
        let mut index = 0;
        let mut frames = Vec::new();
        let sound = |muxer: &mut Muxer, out: &mut Vec<u8>, index: &mut i64| {
          let pts = *index * 960 - i64::from(PRE_SKIP);
          write(muxer, 1, &packet, pts, 960, out);
          *index += 1;
        };
        let mut picture = |muxer: &mut Muxer, out: &mut Vec<u8>, frame: i64, key: bool| {
          let data = match video {
            Kind::Vp8 => synth::vp8_frame(key, true, frame as u64, 60),
            _ => synth::theora_frame(key, frame as u64, 60),
          };
          let written = muxer
            .write(0, Packet::new(&data, frame, 1))
            .map(|pages| drain(pages, out));
          assert!(
            written.is_ok(),
            "{context}: frame {frame}: {:?}",
            written.err()
          );
          frames.push(frame);
        };
        for frame in 0..21 {
          while sound_nanos(index) < frame_nanos(frame) {
            sound(&mut muxer, &mut out, &mut index);
          }
          picture(&mut muxer, &mut out, frame, frame == 0);
        }
        let after_gap = if right_after {
          let held = video_pages(&out);
          while video_pages(&out) == held {
            sound(&mut muxer, &mut out, &mut index);
            assert!(index < 500, "{context}: the sound hands the page out");
          }
          (21..)
            .find(|&frame| frame_nanos(frame) >= sound_nanos(index - 1))
            .expect("a frame")
        } else {
          50
        };
        for frame in after_gap..after_gap + 20 {
          while frame > after_gap && sound_nanos(index) < frame_nanos(frame) {
            sound(&mut muxer, &mut out, &mut index);
          }
          picture(&mut muxer, &mut out, frame, frame == after_gap + 5);
        }
        for _ in 0..100 {
          sound(&mut muxer, &mut out, &mut index);
        }
        drain(muxer.finish().expect("an end"), &mut out);
        let streams = read_back(&out);
        let stream = &streams[0];
        let headers = if video == Kind::Vp8 { 2 } else { 3 };
        assert_eq!(stream.packets.len() - headers, frames.len(), "{context}");
        if video == Kind::Vp8 {
          assert_eq!(vp8_read_times(stream), frames, "{context}");
        }
        let last = stream.packets.last().expect("a frame");
        assert!(
          last.ends_page && last.last_page == stream.pages.len() - 2,
          "{context}: the last frame leaves before the last page"
        );
        assert!(stream.pages[stream.pages.len() - 1].segments.is_empty());
      }
    }
  }
}

/// **A page of video is handed out once the frame before its last is a
/// span old, and its last frame begins the next page**: VP8 and Theora
/// with Opus, pages of 200 ms and of a second; four frames, and then the
/// sound alone, a packet at a time. The page the video holds — its
/// second frame to its fourth — is handed out, all but the fourth, with
/// the first packet of sound that begins a page's span or more after the
/// third frame began, and not before; then frames up to a page's span
/// late are written at once. The fourth frame begins the next page,
/// which holds the frames of a page's span from it: no more, no fewer.
#[test]
fn a_page_of_video_is_handed_out_once_the_frame_before_its_last_is_a_span_old() {
  let material = Material::new();
  let packet = synth::opus_packet(1, 30);
  let sound_nanos = |index: i64| index * 20_000_000 - i64::from(PRE_SKIP) * 1_000_000 / 48;
  for video in [Kind::Vp8, Kind::Theora] {
    // A frame's length in seconds: 1/25, or 1001/30000.
    let (num, den) = match video {
      Kind::Vp8 => (1, 25),
      _ => (1001, 30_000),
    };
    let frame_nanos = |frame: i64| frame * num * 1_000_000_000 / den;
    for page_millis in [200i64, 1000] {
      let context = format!("{video:?}, {page_millis} ms");
      let page_nanos = page_millis * 1_000_000;
      let options = Options::new().with_page_duration(Duration::from_millis(page_millis as u64));
      let mut out = Vec::new();
      let mut muxer = opened(&material, &[video, Kind::Opus], options, &mut out);
      let picture = |muxer: &mut Muxer, out: &mut Vec<u8>, frame: i64| {
        let data = match video {
          Kind::Vp8 => synth::vp8_frame(frame == 0, true, frame as u64, 60),
          _ => synth::theora_frame(frame == 0, frame as u64, 60),
        };
        write(muxer, 0, &data, frame, 1, out);
      };
      for frame in 0..4 {
        picture(&mut muxer, &mut out, frame);
      }
      let due = (0..)
        .find(|&index| sound_nanos(index) >= frame_nanos(2) + page_nanos)
        .expect("a packet");
      for index in 0..=due {
        let from = out.len();
        write(
          &mut muxer,
          1,
          &packet,
          index * 960 - i64::from(PRE_SKIP),
          960,
          &mut out,
        );
        let video_left = support::pages(&out[from..])
          .iter()
          .any(|page| page.serial == 100);
        assert_eq!(
          video_left,
          index == due,
          "{context}: packet of sound {index}"
        );
      }
      // The frames of a page's span from the fourth, and two more.
      let spanned = (1..)
        .find(|&frames| frames * num * 1_000_000_000 >= page_nanos * den)
        .expect("a count");
      for frame in 4..4 + spanned + 1 {
        picture(&mut muxer, &mut out, frame);
      }
      drain(muxer.finish().expect("an end"), &mut out);
      let streams = read_back(&out);
      let frames = &streams[0].packets[if video == Kind::Vp8 { 2 } else { 3 }..];
      let page = frames[3].last_page;
      assert!(frames[3].begins_page, "{context}");
      assert_eq!(frames[2].last_page, page - 1, "{context}");
      assert_eq!(
        frames
          .iter()
          .filter(|frame| frame.last_page == page)
          .count() as i64,
        spanned,
        "{context}: the frames of the page the fourth begins"
      );
    }
  }
}

/// **A page held leaves with the first packet a span after it, to the
/// nanosecond**: the review's cases (`s4_stall.py`), where the span is
/// met exactly. Two Opus streams, pages of 20 ms and of 40 ms: the first
/// falls quiet after one packet or more, and the page it holds leaves
/// with the other's packet that begins exactly a page's span after the
/// first's last packet ended — and not with the one before it. VP8 at
/// 25 frames a second beside Opus, pages of 200 ms: four frames, then the
/// sound alone; the page the video holds leaves with the packet of sound
/// that begins exactly a span after the third frame began, at 280 ms,
/// and not with the one at 260.
#[test]
fn a_page_held_leaves_with_the_packet_a_span_after_it_to_the_nanosecond() {
  let material = Material::new();
  let packet = synth::opus_packet(1, 30);
  let sound = |muxer: &mut Muxer, out: &mut Vec<u8>, track, index: i64| {
    write(muxer, track, &packet, index * 960, 960, out);
  };
  // Whether pages of the first track, serial 100, are among `pages`.
  let first_left = |pages: &[u8]| support::pages(pages).iter().any(|page| page.serial == 100);
  for (span_millis, quiet_after) in [(20i64, 1i64), (20, 2), (40, 1), (40, 3)] {
    let context = format!("{span_millis} ms, quiet after {quiet_after}");
    let options = Options::new().with_page_duration(Duration::from_millis(span_millis as u64));
    let mut out = Vec::new();
    let mut muxer = opened(&material, &[Kind::Opus, Kind::Opus], options, &mut out);
    // The other's packet that begins a span after the first's last ends.
    let due = quiet_after + span_millis / 20;
    for index in 0..=due {
      if index < quiet_after {
        sound(&mut muxer, &mut out, 0, index);
      }
      let from = out.len();
      sound(&mut muxer, &mut out, 1, index);
      if index >= quiet_after {
        assert_eq!(
          first_left(&out[from..]),
          index == due,
          "{context}: packet {index}"
        );
      }
    }
    drain(muxer.finish().expect("an end"), &mut out);
    read_back(&out);
  }

  let options = Options::new().with_page_duration(Duration::from_millis(200));
  let mut out = Vec::new();
  let mut muxer = opened(&material, &[Kind::Vp8, Kind::Opus], options, &mut out);
  for frame in 0..4 {
    let data = synth::vp8_frame(frame == 0, true, frame as u64, 60);
    write(&mut muxer, 0, &data, frame, 1, &mut out);
  }
  // The third frame begins at 80 ms: a span on is the fifteenth packet
  // of sound's start.
  for index in 0..=14 {
    let from = out.len();
    sound(&mut muxer, &mut out, 1, index);
    assert_eq!(first_left(&out[from..]), index == 14, "VP8: packet {index}");
  }
  drain(muxer.finish().expect("an end"), &mut out);
  read_back(&out);
}

/// **A stall after a frame after a gap leaves its page whole**: VP8 and
/// Theora with Opus, pages of 200 ms and of a second. Three frames, the
/// third sharing the second's page; the sound up to a frame after a gap
/// short of a span from the second, and that frame, which ends on the
/// third's page: the page held ends before the third, which begins the
/// next with it, and leaves. Then the sound alone, three spans of it, and
/// nothing more of the video leaves: the page a stall would hand out
/// holds only the frames that end on one page with the last. That page
/// spans from the third frame, so the frame after the gap's next ends
/// it, and the frame after that begins a page. Every frame of VP8 is
/// read at its time.
#[test]
fn a_stall_after_a_frame_after_a_gap_leaves_its_page_whole() {
  let material = Material::new();
  let packet = synth::opus_packet(1, 30);
  let sound_nanos = |index: i64| index * 20_000_000 - i64::from(PRE_SKIP) * 1_000_000 / 48;
  for video in [Kind::Vp8, Kind::Theora] {
    // A frame's length in seconds: 1/25, or 1001/30000.
    let (num, den) = match video {
      Kind::Vp8 => (1, 25),
      _ => (1001, 30_000),
    };
    let frame_nanos = |frame: i64| frame * num * 1_000_000_000 / den;
    for page_millis in [200i64, 1000] {
      let context = format!("{video:?}, {page_millis} ms");
      let page_nanos = page_millis * 1_000_000;
      let options = Options::new().with_page_duration(Duration::from_millis(page_millis as u64));
      let mut out = Vec::new();
      let mut muxer = opened(&material, &[video, Kind::Opus], options, &mut out);
      // Whether the call left a page of video.
      let picture = |muxer: &mut Muxer, out: &mut Vec<u8>, frame: i64| {
        let data = match video {
          Kind::Vp8 => synth::vp8_frame(frame == 0, true, frame as u64, 60),
          _ => synth::theora_frame(frame == 0, frame as u64, 60),
        };
        let from = out.len();
        write(muxer, 0, &data, frame, 1, out);
        support::pages(&out[from..])
          .iter()
          .any(|page| page.serial == 100)
      };
      let sound = |muxer: &mut Muxer, out: &mut Vec<u8>, index: i64| {
        let from = out.len();
        write(
          muxer,
          1,
          &packet,
          index * 960 - i64::from(PRE_SKIP),
          960,
          out,
        );
        support::pages(&out[from..])
          .iter()
          .any(|page| page.serial == 100)
      };
      let mut times = Vec::new();
      for frame in 0..3 {
        picture(&mut muxer, &mut out, frame);
        times.push(frame);
      }
      // The frame after the gap: the last no sound before it has the
      // second frame a span old.
      let after_gap = (4..)
        .take_while(|&frame| frame_nanos(frame) <= frame_nanos(1) + page_nanos)
        .last()
        .expect("a frame after a gap");
      let mut index = 0;
      while sound_nanos(index) < frame_nanos(after_gap) {
        assert!(
          !sound(&mut muxer, &mut out, index),
          "{context}: packet of sound {index}"
        );
        index += 1;
      }
      assert!(
        picture(&mut muxer, &mut out, after_gap),
        "{context}: the page before the third"
      );
      times.push(after_gap);
      while sound_nanos(index) < frame_nanos(after_gap) + 3 * page_nanos {
        assert!(
          !sound(&mut muxer, &mut out, index),
          "{context}: packet of sound {index}"
        );
        index += 1;
      }
      for frame in after_gap + 1..after_gap + 4 {
        picture(&mut muxer, &mut out, frame);
        times.push(frame);
      }
      drain(muxer.finish().expect("an end"), &mut out);
      let streams = read_back(&out);
      let stream = &streams[0];
      let frames = &stream.packets[if video == Kind::Vp8 { 2 } else { 3 }..];
      let page = frames[2].first_page;
      assert!(frames[2].begins_page, "{context}");
      assert_eq!(frames[1].last_page, page - 1, "{context}");
      let on_page: Vec<usize> = (0..frames.len())
        .filter(|&nth| frames[nth].last_page == page)
        .collect();
      assert_eq!(
        on_page,
        [2, 3, 4],
        "{context}: the frames the third's page holds"
      );
      assert!(frames[5].begins_page, "{context}");
      if video == Kind::Vp8 {
        assert_eq!(vp8_read_times(stream), times, "{context}");
      }
    }
  }
}

/// **A frame after a gap is as long as a page holds beside the frame
/// before it**: of VP8 and of Theora, a frame of 64 769 bytes after a gap
/// ([`oggoat::mapping::GAP_FRAME_BYTES_MAX`]) is taken, and ends on the
/// page the frame before it ends on, where FFmpeg's reader times it back
/// from that page's position; one of 64 770 is refused by name, and a
/// frame at the tick before it — of Theora, a packet of no bytes, which
/// repeats the frame before — takes the gap, and the long frame then
/// follows it. Every frame of VP8 is read at its time.
#[test]
fn a_frame_after_a_gap_is_as_long_as_a_page_holds_beside_the_one_before() {
  let material = Material::new();
  for video in [Kind::Vp8, Kind::Theora] {
    let frame = |key: bool, seed: u64, len: usize| match video {
      Kind::Vp8 => synth::vp8_frame(key, true, seed, len),
      _ => synth::theora_frame(key, seed, len),
    };
    for len in [oggoat::mapping::GAP_FRAME_BYTES_MAX, 64_770] {
      let context = format!("{video:?}, {len} bytes");
      let mut out = Vec::new();
      let mut muxer = opened(&material, &[video], Options::default(), &mut out);
      let mut times = Vec::new();
      for pts in 0..3 {
        write(
          &mut muxer,
          0,
          &frame(pts == 0, pts as u64, 200),
          pts,
          1,
          &mut out,
        );
        times.push(pts);
      }
      let long = frame(false, 9, len);
      if len > oggoat::mapping::GAP_FRAME_BYTES_MAX {
        let refusal = muxer.write(0, Packet::new(&long, 6, 1)).map(|_| ());
        assert_eq!(
          refusal,
          Err(MuxRefusal::Packet {
            track: 0,
            refusal: PacketRefusal::GapFrameTooLarge {
              pts: 6,
              bytes: 64_770,
              most: 64_769,
              bridge: 5
            }
          }),
          "{context}"
        );
        let Err(MuxRefusal::Packet {
          refusal: PacketRefusal::GapFrameTooLarge { bridge, .. },
          ..
        }) = refusal
        else {
          unreachable!()
        };
        // The tick the refusal names, which its text names too.
        assert!(
          refusal
            .unwrap_err()
            .to_string()
            .contains("a frame at 5 ticks, which takes the gap, is to be written first"),
          "{context}"
        );
        let repeat = match video {
          Kind::Vp8 => frame(false, 8, 20),
          _ => Vec::new(),
        };
        write(&mut muxer, 0, &repeat, bridge, 1, &mut out);
        times.push(bridge);
      }
      write(&mut muxer, 0, &long, 6, 1, &mut out);
      times.push(6);
      drain(muxer.finish().expect("an end"), &mut out);
      let streams = read_back(&out);
      let stream = &streams[0];
      let frames = &stream.packets[if video == Kind::Vp8 { 2 } else { 3 }..];
      assert_eq!(frames.len(), times.len(), "{context}");
      assert_eq!(frames[frames.len() - 1].data, long, "{context}");
      // The frame after the gap ends on the page of the frame before it.
      let gap = frames.len()
        - if len > oggoat::mapping::GAP_FRAME_BYTES_MAX {
          2
        } else {
          1
        };
      assert_eq!(
        frames[gap].last_page,
        frames[gap - 1].last_page,
        "{context}"
      );
      if video == Kind::Vp8 {
        assert_eq!(vp8_read_times(stream), times, "{context}");
      }
    }
  }
}

/// **A packet cut to no sample is reported, and one cut to one is not**:
/// of Opus and of Vorbis, two packets, the last cut to a duration of
/// zero — taken, its page stating the end of the packet before it, and
/// reported ([`Uncarried::CutToNoSample`]) — or to one, taken with
/// nothing reported.
#[test]
fn a_packet_cut_to_no_sample_is_reported() {
  let material = Material::new();
  for kind in [Kind::Opus, Kind::Vorbis] {
    for cut in [0u64, 1] {
      let mut out = Vec::new();
      let mut muxer = opened(&material, &[kind], Options::default(), &mut out);
      let (first, second, length) = match kind {
        Kind::Opus => (
          (synth::opus_packet(1, 40), -i64::from(PRE_SKIP)),
          synth::opus_packet(2, 40),
          960,
        ),
        // Short blocks of 256 samples: a packet's 128.
        _ => (
          (synth::vorbis_packet(false, false, 1, 40), -128),
          synth::vorbis_packet(false, false, 2, 40),
          128,
        ),
      };
      write(&mut muxer, 0, &first.0, first.1, length, &mut out);
      let at = first.1 + length as i64;
      write(&mut muxer, 0, &second, at, cut, &mut out);
      assert_eq!(
        muxer.report().uncarried(),
        if cut == 0 {
          &[Uncarried::CutToNoSample { track: 0 }][..]
        } else {
          &[]
        },
        "{kind:?}, cut to {cut}"
      );
      drain(muxer.finish().expect("an end"), &mut out);
      let pages = support::pages(&out);
      let last = pages.last().expect("a page");
      let end = at
        + cut as i64
        + if kind == Kind::Opus {
          i64::from(PRE_SKIP)
        } else {
          0
        };
      assert_eq!(last.granule, end as u64, "{kind:?}, cut to {cut}");
    }
  }
}

/// **A page late by a span to the part of a nanosecond is reported, and
/// one late by less is not**: a VP8 key frame at zero in a track of 30
/// frames a second, and one in a track of 60, each track ended right
/// after it. The second track's last pages state 1/60 s and leave after
/// the first's, which state 1/30 s: 16 666 666⅔ ns before them. Pages of
/// 16 666 666 ns are a span or less, and reported late
/// ([`Uncarried::PagesLate`]); of 16 666 667 ns or 16 666 668 ns they
/// are not.
///
/// Before this law the times were each rounded to a nanosecond, and a
/// span of 16 666 667 ns reported.
#[test]
fn a_page_late_by_part_of_a_nanosecond_less_than_a_span_is_not_reported() {
  let tracks = [30, 60].map(|rate| {
    Track::new(
      Serial::new(rate),
      Codec::Vp8(vp8::Header::new(320, 240, (rate, 1)).expect("a VP8 header")),
    )
  });
  for (nanos, late) in [(16_666_666, true), (16_666_667, false), (16_666_668, false)] {
    let options = Options::new().with_page_duration(Duration::from_nanos(nanos));
    let mut muxer = Muxer::open(&tracks, options).expect("a table");
    let mut out = Vec::new();
    drain(muxer.headers().expect("header pages"), &mut out);
    let key = synth::vp8_frame(true, true, 0, 40);
    for track in 0..2 {
      write(&mut muxer, track, &key, 0, 1, &mut out);
      drain(muxer.end_track(track).expect("an end"), &mut out);
    }
    assert_eq!(
      muxer.report().uncarried(),
      if late {
        &[Uncarried::PagesLate { track: 1 }][..]
      } else {
        &[]
      },
      "{nanos} ns"
    );
    drain(muxer.finish().expect("an end"), &mut out);
    let streams = read_back(&out);
    assert!(streams.iter().all(|stream| stream.ended), "{nanos} ns");
  }
}

/// **A page a span late is reported, and one a tick less is not**: two
/// VP8 tracks at 25 frames a second, pages of 200 ms — five frames. The
/// first holds its key frame, which ends at the first tick, or that and
/// the frame after, which ends at the second; the other writes seven
/// frames, the last of which hands out its page of five, which ends at
/// the sixth tick. The first track's last pages, at its end, lie five
/// ticks — a page's span — before that page, and are reported late
/// ([`Uncarried::PagesLate`]); or four, and are not.
#[test]
fn a_page_a_span_late_is_reported_and_one_a_tick_less_is_not() {
  let material = Material::new();
  let options = Options::new().with_page_duration(Duration::from_millis(200));
  for frames in [1u64, 2] {
    let mut out = Vec::new();
    let mut muxer = opened(&material, &[Kind::Vp8, Kind::Vp8], options, &mut out);
    for frame in 0..frames {
      let data = synth::vp8_frame(frame == 0, true, frame, 40);
      write(&mut muxer, 0, &data, frame as i64, 1, &mut out);
    }
    for frame in 0..7 {
      let data = synth::vp8_frame(frame == 0, true, frame, 40);
      write(&mut muxer, 1, &data, frame as i64, 1, &mut out);
    }
    drain(muxer.end_track(0).expect("an end"), &mut out);
    let late = frames == 1;
    assert_eq!(
      muxer.report().uncarried(),
      if late {
        &[Uncarried::PagesLate { track: 0 }][..]
      } else {
        &[]
      },
      "{frames} frames"
    );
    drain(muxer.finish().expect("an end"), &mut out);
    read_back(&out);
    assert_eq!(
      late_serials(&out, &[100, 101], 5 * 1920),
      if late { vec![100] } else { vec![] }
    );
  }
}

/// A muxer over a table of `codecs`, serial numbers from 100, over `sink`
/// and of pages of `page`, its header pages written; and how many entries
/// the table itself has in the report.
fn counted_from(codecs: &[Codec<'_>], sink: Sink, page: Duration) -> (Muxer, usize) {
  let tracks: Vec<Track<'_>> = codecs
    .iter()
    .enumerate()
    .map(|(index, codec)| Track::new(Serial::new(100 + index as u32), *codec))
    .collect();
  let options = Options::new().with_sink(sink).with_page_duration(page);
  let mut muxer = Muxer::open(&tracks, options).expect("a table");
  drain(muxer.headers().expect("header pages"), &mut Vec::new());
  let known = muxer.report().uncarried().len();
  (muxer, known)
}

/// An Opus packet that opens with `code`: 0xE8 is of 5 ms, 0xF8 of 20 and
/// 0x19 of 120 (RFC 6716, section 3.1).
fn opus_of(code: u8) -> Vec<u8> {
  let mut packet = synth::opus_packet(1, 41);
  packet[0] = code;
  packet
}

/// A packet as the laws of the entries a call adds hand it over: its bytes,
/// its time and its duration.
type Offer = (Vec<u8>, i64, u64);

/// **A packet adds as many entries to the report as the muxer says one
/// may, and no more** (REVIEW-FINAL-5, 304): in a table of one track, of
/// two and of seven, one packet of each codec adds every entry a packet
/// has of its own — an Opus packet cut to no sample; a Theora frame of two
/// ticks; a VP8 frame of three, shown after a run whose third frame states
/// the time it would have were no frame shown after it; a first Vorbis
/// packet of another duration than it is read at, after which the sound
/// begins late; a first FLAC frame numbered from 1000 — and with them that
/// every other track is late: each holds a page of the first milliseconds,
/// written after this one's pages of later times, and this call hands them
/// out. Of seven tracks that is six entries and the packet's own two.
///
/// That is what [`Muxer::packet_entries_max`] says, before the packet and
/// after it — and one more than a Vorbis or a FLAC track's first packet
/// adds beside others: it is another track whose pages are ahead there,
/// and those are not late.
#[test]
fn a_packet_adds_as_many_entries_as_the_muxer_says() {
  let material = Material::new();
  let early = synth::opus_head(2, 1200);
  let opus = |head| Codec::Opus(opus::Head::parse(head).expect("an OpusHead"));
  let vp8 = |key, shown, pts, duration| (synth::vp8_frame(key, shown, 1, 60), pts, duration);
  let theora = |key, pts, duration| (synth::theora_frame(key, 1, 60), pts, duration);
  // The packets before it, the packet, and the entries of its own.
  let cases: [(Kind, Vec<Offer>, Offer, usize); 5] = [
    (
      Kind::Opus,
      vec![(opus_of(0xF8), -312, 960), (opus_of(0xF8), 648, 960)],
      (opus_of(0xF8), 1608, 0),
      1,
    ),
    (
      Kind::Theora,
      vec![theora(true, 0, 1), theora(false, 1, 1)],
      theora(false, 2, 2),
      1,
    ),
    (
      Kind::Vp8,
      vec![
        vp8(true, true, 0, 1),
        vp8(false, false, 1, 1),
        vp8(false, false, 1, 1),
        vp8(false, false, 2, 1),
      ],
      vp8(false, true, 1, 3),
      2,
    ),
    (
      Kind::Vorbis,
      vec![],
      (synth::vorbis_packet(false, true, 1, 60), 1323, 500),
      2,
    ),
    (
      Kind::Flac,
      vec![],
      (synth::flac_block(4096, 1000, 1, 60), 0, 4096),
      1,
    ),
  ];
  for (kind, before, (data, pts, duration), own) in cases {
    // A FLAC track begins at zero, and the others' packets end a page's
    // span before it: theirs begin 25 ms before zero.
    let (head, start) = match kind {
      Kind::Flac => (&early, -1200),
      _ => (&material.opus, -312),
    };
    for tracks in [1, 2, 7] {
      let context = format!("{kind:?} among {tracks}");
      let at = tracks / 2;
      let mut codecs = vec![opus(head); tracks];
      codecs[at] = material.codec(kind);
      let (mut muxer, known) = counted_from(&codecs, Sink::Unseekable, Duration::from_millis(10));
      let most = muxer.packet_entries_max();
      assert_eq!(most, tracks - 1 + own, "{context}");

      let mut out = Vec::new();
      for (data, pts, duration) in &before {
        write(&mut muxer, at, data, *pts, *duration, &mut out);
      }
      let first = before.is_empty() && tracks > 1;
      if first {
        for pts in [start, start + 5760] {
          write(&mut muxer, 0, &opus_of(0x19), pts, 5760, &mut out);
        }
      }
      for track in (usize::from(first)..tracks).filter(|&track| track != at) {
        write(&mut muxer, track, &opus_of(0xE8), start, 240, &mut out);
      }
      assert_eq!(muxer.report().uncarried()[known..], [], "{context}");
      write(&mut muxer, at, &data, pts, duration, &mut out);
      let added = &muxer.report().uncarried()[known..];
      assert_eq!(
        added.len(),
        most - usize::from(first),
        "{context}: {added:?}"
      );
      let late = added
        .iter()
        .filter(|entry| matches!(entry, Uncarried::PagesLate { .. }));
      assert_eq!(late.count() + own, added.len(), "{context}: {added:?}");
      assert_eq!(muxer.packet_entries_max(), most, "{context}");
    }
  }
}

/// **A track's end, and the file's, add as many entries to the report as
/// the muxer says they may, and no more** (REVIEW-FINAL-5, 304):
///
/// - the end of a track of each codec, alone and beside one that has gone
///   on 120 ms, says that its last pages are late, where there is another,
///   and of Vorbis that it has one packet, of VP8 that the third frame of
///   the run it ends on is read a tick late: as many entries as
///   [`Muxer::end_entries_max`] says;
/// - the file's end in its place adds the same, which is as many as
///   [`Muxer::finish_entries_max`] says of one track and of two; and of
///   the Vorbis and the VP8 track beside the other, four;
/// - of two VP8 tracks both have late pages at the end: one of frames of
///   three seconds ends on two invisible frames, the first of which leaves
///   behind the other's page, and the second, three seconds on, before the
///   other's last. The other ends on a run of three, and says so. That is
///   three, as many as the muxer says: the first has no more to say.
///
/// A FLAC track over a sink that seeks adds one fewer than is said here:
/// that its samples are past what its block counts
/// (`a_recording_of_more_samples_than_a_streaminfo_counts_is_reported`).
#[test]
fn an_end_adds_as_many_entries_as_the_muxer_says() {
  let mut material = Material::new();
  // A block of 77 samples.
  material.flac[17] = 77;
  let hidden = || (synth::vp8_frame(false, false, 2, 60), 1, 1);
  // What its end adds at most of its own, and what of that not here.
  let cases: [(Kind, Sink, Vec<Offer>, usize, usize); 6] = [
    (
      Kind::Opus,
      Sink::Unseekable,
      vec![(opus_of(0xF8), -312, 960)],
      0,
      0,
    ),
    (
      Kind::Vorbis,
      Sink::Unseekable,
      vec![(synth::vorbis_packet(false, true, 1, 60), -576, 576)],
      1,
      0,
    ),
    (
      Kind::Theora,
      Sink::Unseekable,
      vec![(synth::theora_frame(true, 1, 60), 0, 1)],
      0,
      0,
    ),
    (
      Kind::Vp8,
      Sink::Unseekable,
      vec![
        (synth::vp8_frame(true, true, 1, 60), 0, 1),
        hidden(),
        hidden(),
        hidden(),
      ],
      1,
      0,
    ),
    (
      Kind::Flac,
      Sink::Unseekable,
      vec![(synth::flac_block(77, 0, 1, 60), 0, 77)],
      0,
      0,
    ),
    (
      Kind::Flac,
      Sink::Seekable,
      vec![(synth::flac_block(4096, 0, 1, 60), 0, 4096)],
      2,
      1,
    ),
  ];
  for (kind, sink, packets, own, unseen) in cases {
    for (others, finished) in [(0, false), (0, true), (1, false), (1, true)] {
      let context = format!("{kind:?} beside {others}, {sink:?}, finished {finished}");
      let codecs = [kind, Kind::Opus].map(|kind| material.codec(kind));
      let (mut muxer, known) = counted_from(&codecs[..=others], sink, Duration::from_millis(10));
      let mut out = Vec::new();
      for (data, pts, duration) in &packets {
        write(&mut muxer, 0, data, *pts, *duration, &mut out);
      }
      for nth in 0..2 * others as i64 {
        let pts = -312 + nth * 5760;
        write(&mut muxer, 1, &opus_of(0x19), pts, 5760, &mut out);
      }
      assert_eq!(muxer.report().uncarried().len(), known, "{context}");
      assert_eq!(muxer.end_entries_max(), others + own, "{context}");
      assert_eq!(muxer.finish_entries_max(), others + own, "{context}");
      let pages = if finished {
        muxer.finish()
      } else {
        muxer.end_track(0)
      };
      drain(pages.expect("an end"), &mut out);
      let added = &muxer.report().uncarried()[known..];
      assert_eq!(added.len(), others + own - unseen, "{context}: {added:?}");
    }
  }

  let codecs = [Kind::Vorbis, Kind::Vp8, Kind::Opus].map(|kind| material.codec(kind));
  let (mut muxer, known) = counted_from(&codecs, Sink::Unseekable, Duration::from_millis(10));
  let mut out = Vec::new();
  let vorbis = synth::vorbis_packet(false, true, 1, 60);
  write(&mut muxer, 0, &vorbis, -576, 576, &mut out);
  for (nth, pts) in [0, 1, 1, 1].into_iter().enumerate() {
    let frame = synth::vp8_frame(nth == 0, nth == 0, 1, 60);
    write(&mut muxer, 1, &frame, pts, 1, &mut out);
  }
  for nth in 0..2 {
    let pts = -312 + nth * 5760;
    write(&mut muxer, 2, &opus_of(0x19), pts, 5760, &mut out);
  }
  assert_eq!(muxer.report().uncarried()[known..], []);
  assert_eq!(muxer.finish_entries_max(), 4);
  drain(muxer.finish().expect("an end"), &mut out);
  assert_eq!(muxer.report().uncarried().len(), known + 4);

  let codecs =
    [(1, 1), (1, 3)].map(|rate| Codec::Vp8(vp8::Header::new(320, 240, rate).expect("a header")));
  let (mut muxer, known) = counted_from(&codecs, Sink::Unseekable, Duration::ZERO);
  let mut out = Vec::new();
  let mut offer = |track, key, shown, at| {
    let frame = synth::vp8_frame(key, shown, 1, 60);
    write(&mut muxer, track, &frame, at, 1, &mut out);
  };
  offer(1, true, true, 0);
  offer(1, false, false, 1);
  offer(0, true, false, 4);
  offer(0, false, false, 4);
  offer(0, false, false, 4);
  offer(1, false, false, 1);
  assert_eq!(muxer.report().uncarried()[known..], []);
  assert_eq!(muxer.finish_entries_max(), 3);
  drain(muxer.finish().expect("an end"), &mut out);
  let late = |track| Uncarried::PagesLate { track };
  let times = Uncarried::InvisibleFrameTimes { track: 0 };
  assert_eq!(
    muxer.report().uncarried()[known..],
    [late(1), late(0), times]
  );
}
