//! The laws of the crate's memory: what it allocates is sized once, at
//! open; a packet allocates nothing, whatever its size; and an allocation
//! that fails is an error the caller sees.
//!
//! The laws watch the allocator itself: this file's global allocator
//! counts every call a thread makes, and fails the one a law names.

mod support;

use std::{
  alloc::{GlobalAlloc, Layout, System},
  cell::Cell,
};

use oggoat::{
  comment::Comment,
  mapping::{Packet, flac, opus, theora, vorbis, vp8},
  mux::{Codec, MuxOpenError, MuxReport, Muxer, Options, Pages, Sink, Track, Uncarried},
  page::{BODY_BYTES_MAX, GranulePosition, LogicalStream, Placement, Serial},
};
use support::synth;

thread_local! {
  /// The allocations this thread has made.
  static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
  /// The reallocations.
  static REALLOCATIONS: Cell<usize> = const { Cell::new(0) };
  /// The bytes asked for.
  static BYTES: Cell<usize> = const { Cell::new(0) };
  /// The bytes held now: asked for and not given back.
  static HELD: Cell<isize> = const { Cell::new(0) };
  /// The allocation to fail, counted from this thread's next.
  static FAIL_IN: Cell<usize> = const { Cell::new(usize::MAX) };
}

/// The system's allocator, counted, and failed on a law's word.
struct Watched;

// SAFETY: every call is the system allocator's, or a null answer, which
// the contract allows for an allocation that fails.
unsafe impl GlobalAlloc for Watched {
  unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
    let fail = FAIL_IN
      .try_with(|fail_in| {
        let left = fail_in.get();
        if left != usize::MAX {
          fail_in.set(if left == 0 { usize::MAX } else { left - 1 });
        }
        left == 0
      })
      .unwrap_or(false);
    if fail {
      return std::ptr::null_mut();
    }
    let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
    let _ = BYTES.try_with(|bytes| bytes.set(bytes.get() + layout.size()));
    let _ = HELD.try_with(|held| held.set(held.get() + layout.size() as isize));
    // SAFETY: the caller's contract, handed on.
    unsafe { System.alloc(layout) }
  }

  unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
    let _ = HELD.try_with(|held| held.set(held.get() - layout.size() as isize));
    // SAFETY: the caller's contract, handed on.
    unsafe { System.dealloc(pointer, layout) }
  }

  unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
    let _ = REALLOCATIONS.try_with(|count| count.set(count.get() + 1));
    let _ = HELD.try_with(|held| held.set(held.get() + size as isize - layout.size() as isize));
    // SAFETY: the caller's contract, handed on.
    unsafe { System.realloc(pointer, layout, size) }
  }
}

#[global_allocator]
static WATCHED: Watched = Watched;

/// What a thread's allocator has been asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
  allocations: usize,
  reallocations: usize,
  bytes: usize,
  held: isize,
}

fn asked() -> Asked {
  Asked {
    allocations: ALLOCATIONS.get(),
    reallocations: REALLOCATIONS.get(),
    bytes: BYTES.get(),
    held: HELD.get(),
  }
}

/// What `work` asked the allocator for.
fn watch<T>(work: impl FnOnce() -> T) -> (T, Asked) {
  let before = asked();
  let answer = work();
  let after = asked();
  (
    answer,
    Asked {
      allocations: after.allocations - before.allocations,
      reallocations: after.reallocations - before.reallocations,
      bytes: after.bytes - before.bytes,
      held: after.held - before.held,
    },
  )
}

/// Runs `work` with its allocation number `nth`, from zero, failed.
fn failing<T>(nth: usize, work: impl FnOnce() -> T) -> T {
  FAIL_IN.set(nth);
  let answer = work();
  FAIL_IN.set(usize::MAX);
  answer
}

const NOTHING: Asked = Asked {
  allocations: 0,
  reallocations: 0,
  bytes: 0,
  held: 0,
};

/// The header bytes a table borrows.
struct Material {
  opus: Vec<u8>,
  vorbis: [Vec<u8>; 2],
  flac: Vec<u8>,
  theora: [Vec<u8>; 2],
}

impl Material {
  fn new() -> Self {
    Self {
      // A pre-skip of zero: an Opus stream of no packet ends, reported.
      opus: synth::opus_head(2, 0),
      vorbis: [
        synth::vorbis_identification(2, 44_100),
        synth::vorbis_setup(3000),
      ],
      flac: synth::flac_streaminfo(2, 96_000, 24),
      theora: [
        synth::theora_identification(320, 240, (25, 1), 6),
        synth::theora_setup(3000),
      ],
    }
  }

  /// A track of each mapping.
  fn tracks(&self) -> [Track<'_>; 5] {
    let codecs = [
      Codec::Opus(opus::Head::parse(&self.opus).expect("an OpusHead")),
      Codec::Vorbis(vorbis::Headers::new(&self.vorbis[0], &self.vorbis[1]).expect("headers")),
      Codec::Flac(flac::StreamInfo::from_extradata(&self.flac).expect("STREAMINFO")),
      Codec::Theora(theora::Headers::new(&self.theora[0], &self.theora[1]).expect("headers")),
      Codec::Vp8(vp8::Header::new(320, 240, (25, 1)).expect("a header")),
    ];
    let mut serial = 0;
    codecs.map(|codec| {
      serial += 1;
      Track::new(Serial::new(serial), codec)
    })
  }
}

/// A sink that keeps no byte: what it is handed, counted.
fn drain(mut pages: Pages<'_, '_>, taken: &mut u64) {
  while let Some(page) = pages.next() {
    *taken += page.len() as u64;
  }
}

/// The number of the first FLAC frame of a [`Feed`]: the first that takes
/// two bytes, as those of the rounds after it do.
const FIRST_FRAME: u64 = 0x80;

/// The packets a track of each mapping takes, `rounds` of them, one of
/// each round past a page: their bytes are made before the law watches.
struct Feed {
  opus: Vec<u8>,
  vorbis: Vec<u8>,
  flac: Vec<u8>,
  theora: [Vec<u8>; 2],
  vp8: [Vec<u8>; 2],
}

impl Feed {
  fn new() -> Self {
    Self {
      opus: synth::opus_packet(1, 160),
      // A long block whose window names a long block before it: the
      // first lasts 1024, as FFmpeg's reader reads it.
      vorbis: synth::vorbis_packet(true, true, 2, 90),
      // A frame past two pages: its whole pages are not copied.
      flac: synth::flac_frame(4096, FIRST_FRAME, 3, 2 * BODY_BYTES_MAX + 4000),
      theora: [
        synth::theora_frame(true, 4, 9000),
        synth::theora_frame(false, 5, 700),
      ],
      vp8: [
        synth::vp8_frame(true, true, 6, 70_000),
        synth::vp8_frame(false, true, 7, 500),
      ],
    }
  }

  /// The FLAC frame of round `round`: the one frame, its number written
  /// over in place, and its header's checksum.
  fn frame(&mut self, round: i64) -> &[u8] {
    let number = FIRST_FRAME + round as u64;
    assert!((0x80..0x800).contains(&number), "a number of two bytes");
    self.flac[4] = 0xC0 | (number >> 6) as u8;
    self.flac[5] = 0x80 | (number & 0x3F) as u8;
    self.flac[6] = synth::flac_crc8(&self.flac[..6]);
    &self.flac
  }

  /// Writes round `round` of every track's packets.
  fn write(&mut self, muxer: &mut Muxer, round: i64, taken: &mut u64) {
    let key = usize::from(round % 30 != 0);
    self.frame(round);
    let packets = [
      Packet::new(&self.opus, round * 960, 960),
      Packet::new(&self.vorbis, round * 1024, 1024),
      Packet::new(&self.flac, round * 4096, 4096),
      Packet::new(&self.theora[key], round, 1),
      Packet::new(&self.vp8[key], round, 1),
    ];
    for (track, packet) in packets.into_iter().enumerate() {
      drain(muxer.write(track, packet).expect("a packet"), taken);
    }
  }
}

/// **A muxer's memory is asked for once, at open, and sized there**: a
/// page buffer a track, one buffer for every header packet, the table,
/// and the report of what is not carried, at the most entries the table
/// could give rise to — each one allocation, none grown.
#[test]
fn a_muxers_memory_is_asked_for_once_at_open() {
  let material = Material::new();
  let tracks = material.tracks();
  let (muxer, asked) = watch(|| Muxer::open(&tracks, Options::default()).expect("a table"));
  assert_eq!(asked.allocations, tracks.len() + 3);
  assert_eq!(asked.reallocations, 0);
  // The page buffers, the header packets — the setup headers' 3000 bytes
  // twice, and what else the mappings open with — the table and the
  // report: some kilobytes of each track's state.
  let buffers = tracks.len() * BODY_BYTES_MAX;
  assert!(
    (buffers + 6000..buffers + 6000 + 6144).contains(&asked.bytes),
    "{} bytes",
    asked.bytes
  );
  assert_eq!(asked.held, asked.bytes as isize);
  // Dropped, it gives all of it back.
  let ((), dropped) = watch(|| drop(muxer));
  assert_eq!(dropped.held, -(asked.bytes as isize));
}

/// **Writing allocates nothing**: not the header pages, not a packet of
/// any size — one that shares a page, one that fills several — not the
/// end, and not an entry of the report learned on the way; and what the
/// muxer holds does not grow with the stream.
#[test]
#[cfg_attr(
  miri,
  ignore = "sums megabytes of pages, which Miri interprets a byte at a time"
)]
fn writing_allocates_nothing() {
  let material = Material::new();
  let tracks = material.tracks();
  let mut feed = Feed::new();
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  let mut taken = 0u64;

  let ((), headers) = watch(|| drain(muxer.headers().expect("header pages"), &mut taken));
  // The header packets' buffer is given back once they have left.
  assert_eq!((headers.allocations, headers.reallocations), (0, 0));
  assert!(headers.held < -6000, "{headers:?}");

  let rounds = 1900;
  let ((), written) = watch(|| {
    for round in 0..rounds {
      feed.write(&mut muxer, round, &mut taken);
    }
  });
  assert_eq!(written, NOTHING);

  // The tracks' packets, a round at a time, are not in the order of their
  // times: FLAC's frames run ahead of the others, whose pages are
  // reported late as they leave — within the room the report was opened
  // with, as are the two tracks that do not begin as an encoder's do. An
  // invisible frame's times are passed over, and reported so too.
  let mut late = vec![
    Uncarried::VorbisLateStart {
      track: 1,
      start: 1024,
    },
    Uncarried::FlacNumberedFrom {
      track: 2,
      coded: FIRST_FRAME * 4096,
    },
  ];
  late.extend([0, 1, 3, 4].map(|track| Uncarried::PagesLate { track }));
  assert_eq!(muxer.report().uncarried(), late);
  let hidden = synth::vp8_frame(false, false, 8, 300);
  let ((), reported) = watch(|| {
    drain(
      muxer
        .write(4, Packet::new(&hidden, rounds + 7, 1))
        .expect("an invisible frame"),
      &mut taken,
    );
  });
  assert_eq!(reported, NOTHING);
  let mut learned = late;
  learned.push(Uncarried::InvisibleFrameTimes { track: 4 });
  assert_eq!(muxer.report().uncarried(), learned);

  let ((), ended) = watch(|| {
    drain(muxer.end_track(0).expect("a last page"), &mut taken);
    drain(muxer.finish().expect("an end"), &mut taken);
  });
  assert_eq!(ended, NOTHING);

  // Every byte handed out was counted, and they are many times what the
  // muxer holds.
  let counted: u64 = (0..tracks.len())
    .map(|track| muxer.counts(track).expect("a track").bytes)
    .sum();
  assert_eq!(taken, counted);
  assert!(taken > 100 * (tracks.len() * BODY_BYTES_MAX) as u64);

  // The most a table reports: every track but one ended with no packet,
  // and that one a VP8 track whose frames state a duration no page
  // carries and an invisible frame's times.
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  let key = synth::vp8_frame(true, true, 9, 300);
  let ((), ended) = watch(|| {
    drain(muxer.headers().expect("header pages"), &mut taken);
    let refused = muxer.write(4, Packet::new(&hidden, 0, 1)).map(|_| ());
    assert!(refused.is_err());
    drain(
      muxer
        .write(4, Packet::new(&key, 0, 2))
        .expect("a key frame"),
      &mut taken,
    );
    drain(
      muxer
        .write(4, Packet::new(&hidden, 9, 1))
        .expect("an invisible frame"),
      &mut taken,
    );
    drain(muxer.finish().expect("an end"), &mut taken);
  });
  assert_eq!((ended.allocations, ended.reallocations), (0, 0));
  assert_eq!(
    muxer.report().uncarried(),
    [
      Uncarried::FrameDurations { track: 4 },
      Uncarried::InvisibleFrameTimes { track: 4 },
      Uncarried::NoPackets { track: 0 },
      Uncarried::NoPackets { track: 1 },
      Uncarried::NoPackets { track: 2 },
      Uncarried::NoPackets { track: 3 },
    ]
  );
}

/// **A report of every entry a table opens room for is written with no
/// allocation**: the review's table (`r6/evidence/cap`) of two Opus
/// streams, which fills the room `Muxer::open` reserves for its report
/// exactly — the second stream, which opusfile never opens
/// ([`Uncarried::NotFirstOfCodec`]), known at open; each stream's pages
/// late in turn, and each last packet cut to no sample, learned as they
/// are written. Pages of 20 ms; the first stream writes half its packets,
/// the second all of its, the first the rest. Nothing is asked of the
/// allocator from the header pages to the end, and the report holds the
/// five entries.
#[test]
fn a_report_that_fills_its_room_is_written_with_no_allocation() {
  let head = synth::opus_head(1, 312);
  let head = opus::Head::parse(&head).expect("an OpusHead");
  let tracks = [100, 101].map(|serial| Track::new(Serial::new(serial), Codec::Opus(head)));
  let options = Options::new().with_page_duration(std::time::Duration::from_millis(20));
  let mut muxer = Muxer::open(&tracks, options).expect("a table");
  assert_eq!(
    muxer.report().uncarried(),
    [Uncarried::NotFirstOfCodec { track: 1 }]
  );
  let packet = [0xF8, 0xFF, 0xFE];
  let mut taken = 0u64;
  let ((), written) = watch(|| {
    drain(muxer.headers().expect("header pages"), &mut taken);
    let mut write = |track: usize, index: i64, duration: u64| {
      let pages = muxer
        .write(track, Packet::new(&packet, index * 960 - 312, duration))
        .expect("a packet");
      drain(pages, &mut taken);
    };
    for index in 0..25 {
      write(0, index, 960);
    }
    for index in 0..50 {
      write(1, index, 960);
    }
    for index in 25..50 {
      write(0, index, 960);
    }
    write(0, 50, 0);
    write(1, 50, 0);
    drain(muxer.end_track(0).expect("an end"), &mut taken);
    drain(muxer.end_track(1).expect("an end"), &mut taken);
    drain(muxer.finish().expect("the end"), &mut taken);
  });
  assert_eq!((written.allocations, written.reallocations), (0, 0));
  assert_eq!(
    muxer.report().uncarried(),
    [
      Uncarried::NotFirstOfCodec { track: 1 },
      Uncarried::PagesLate { track: 1 },
      Uncarried::PagesLate { track: 0 },
      Uncarried::CutToNoSample { track: 0 },
      Uncarried::CutToNoSample { track: 1 },
    ]
  );
}

/// **A Vorbis track's report of every entry is written with no
/// allocation**: two Vorbis streams in pages of 20 ms, each of a first
/// packet that lasts other than libavformat reads it and ends past zero,
/// of a packet that states a later start than its blocks give it — and
/// another, which adds nothing — of pages late in turn, and of a last
/// packet cut to no sample. The late start is the first stream's alone,
/// which libvorbisfile reads; it fills the room `Muxer::open` reserves for
/// it. Nothing is asked of the allocator from the header pages to the end.
#[test]
fn a_vorbis_tracks_report_of_every_entry_is_written_with_no_allocation() {
  let identification = synth::vorbis_identification(2, 44_100);
  let setup = synth::vorbis_setup(0);
  let headers = vorbis::Headers::new(&identification, &setup).expect("headers");
  let tracks = [1, 2].map(|serial| Track::new(Serial::new(serial), Codec::Vorbis(headers)));
  let options = Options::new().with_page_duration(std::time::Duration::from_millis(20));
  let mut muxer = Muxer::open(&tracks, options).expect("a table");
  let packet = synth::vorbis_packet(false, false, 1, 90);
  let mut taken = 0u64;
  let ((), written) = watch(|| {
    drain(muxer.headers().expect("header pages"), &mut taken);
    // Short blocks, of 128 samples each: the first packet states 100 ticks
    // and ends at 100.
    let mut write = |track: usize, pts: i64, duration: u64| {
      let pages = muxer
        .write(track, Packet::new(&packet, pts, duration))
        .expect("a packet");
      drain(pages, &mut taken);
    };
    for (track, packets) in [(0, 0..50), (1, 0..100), (0, 50..100)] {
      for nth in packets {
        match nth {
          0 => write(track, 0, 100),
          // Two late starts, of which the first is reported.
          7 | 9 => write(track, 128 * nth, 100),
          _ => write(track, 128 * nth - 28, 128),
        }
      }
    }
    write(0, 128 * 100 - 28, 0);
    write(1, 128 * 100 - 28, 0);
    drain(muxer.finish().expect("the end"), &mut taken);
  });
  assert_eq!((written.allocations, written.reallocations), (0, 0));
  assert_eq!(
    muxer.report().uncarried(),
    [
      Uncarried::NotFirstOfCodec { track: 1 },
      Uncarried::VorbisFirstDuration { track: 0 },
      Uncarried::VorbisLateStart {
        track: 0,
        start: 100,
      },
      Uncarried::VorbisPacketStarts { track: 0 },
      Uncarried::VorbisFirstDuration { track: 1 },
      Uncarried::VorbisPacketStarts { track: 1 },
      Uncarried::PagesLate { track: 1 },
      Uncarried::PagesLate { track: 0 },
      Uncarried::CutToNoSample { track: 0 },
      Uncarried::CutToNoSample { track: 1 },
    ]
  );
}

/// **FLAC tracks restated over a sink that seeks fill their report's room
/// with no allocation** ([`Sink::Seekable`]): two tracks, each of a block
/// of an MD5 and more samples than written and of frames numbered from
/// three, in pages of 20 ms. The first writes half its frames, the second
/// all of its, the first the rest, so that each track's pages lie late in
/// turn; each track ends short of its block, which is restated. Nothing is
/// asked of the allocator from the header pages to the patches. The room
/// `Muxer::open` reserves holds four entries a track, two more than over a
/// sink that does not seek, by the bytes it asks for: the fourth is of a
/// stream of more samples than a block counts, which a law of
/// `tests/readers.rs` writes.
#[test]
fn flac_tracks_restated_over_a_sink_that_seeks_fill_their_room_with_no_allocation() {
  let block = synth::flac_streaminfo(2, 96_000, 24);
  let handed = flac::StreamInfo::from_extradata(&block)
    .expect("STREAMINFO")
    .with_total_samples(48 * 4096, Some([0x51; 16]))
    .expect("a total");
  let tracks = [1, 2].map(|serial| Track::new(Serial::new(serial), Codec::Flac(handed)));
  let options = Options::new().with_page_duration(std::time::Duration::from_millis(20));
  let (_, unseekable) = watch(|| Muxer::open(&tracks, options).expect("a table"));
  let options = options.with_sink(Sink::Seekable);
  let (mut muxer, seekable) = watch(|| Muxer::open(&tracks, options).expect("a table"));
  assert_eq!(
    seekable.bytes - unseekable.bytes,
    tracks.len() * 2 * size_of::<Uncarried>()
  );
  assert_eq!(muxer.report().uncarried(), []);
  let frames: Vec<Vec<u8>> = (0..24)
    .map(|number| synth::flac_frame(4096, 3 + number, 5, 40))
    .collect();
  let mut taken = 0u64;
  let (patches, written) = watch(|| {
    drain(muxer.headers().expect("header pages"), &mut taken);
    let mut write = |track: usize, number: usize| {
      let pts = number as i64 * 4096;
      let pages = muxer
        .write(track, Packet::new(&frames[number], pts, 4096))
        .expect("a frame");
      drain(pages, &mut taken);
    };
    for number in 0..12 {
      write(0, number);
    }
    for number in 0..24 {
      write(1, number);
    }
    for number in 12..24 {
      write(0, number);
    }
    drain(muxer.end_track(0).expect("an end"), &mut taken);
    drain(muxer.end_track(1).expect("an end"), &mut taken);
    drain(muxer.finish().expect("the end"), &mut taken);
    let mut patches = [(0, 0); 2];
    for (patch, place) in muxer.patches().zip(&mut patches) {
      *place = (patch.offset(), patch.bytes().len());
    }
    patches
  });
  assert_eq!((written.allocations, written.reallocations), (0, 0));
  assert_eq!(patches, [(0, 79), (79, 79)]);
  let numbered_from = |track| Uncarried::FlacNumberedFrom {
    track,
    coded: 3 * 4096,
  };
  let restated = |track| Uncarried::FlacRestated {
    track,
    stated: 48 * 4096,
    written: 24 * 4096,
  };
  assert_eq!(
    muxer.report().uncarried(),
    [
      numbered_from(0),
      numbered_from(1),
      Uncarried::PagesLate { track: 1 },
      Uncarried::PagesLate { track: 0 },
      restated(0),
      restated(1),
    ]
  );
}

/// **An allocation that fails is an error the caller sees**: whichever of
/// a muxer's allocations fails, open answers by name, holds nothing, and
/// the process goes on — no panic, no abort.
#[test]
fn an_allocation_that_fails_is_an_error_the_caller_sees() {
  let material = Material::new();
  let tracks = material.tracks();
  let (_, asked) = watch(|| Muxer::open(&tracks, Options::default()).map(|_| ()));
  assert_eq!(asked.allocations, tracks.len() + 3);
  // Miri zeroes a page buffer a byte at a time: there, the first of the
  // page buffers stands for the rest, which the same line asks for.
  let failed_in_turn = if cfg!(miri) { 4 } else { asked.allocations };
  let mut refused = Vec::with_capacity(failed_in_turn);
  for nth in 0..failed_in_turn {
    let (answer, failed) =
      watch(|| failing(nth, || Muxer::open(&tracks, Options::default()).map(|_| ())));
    assert_eq!(failed.held, 0, "allocation {nth}: nothing is held");
    refused.push(answer);
  }
  // The header packets' buffer, the table, the report, then each track's
  // page buffer.
  assert!(
    matches!(refused[0], Err(MuxOpenError::OutOfMemory { bytes }) if (6000..10_000).contains(&bytes)),
    "{:?}",
    refused[0]
  );
  for answer in &refused[1..3] {
    assert!(
      matches!(answer, Err(MuxOpenError::OutOfMemory { bytes }) if *bytes < 4096),
      "{answer:?}"
    );
  }
  for answer in &refused[3..] {
    assert_eq!(
      *answer,
      Err(MuxOpenError::OutOfMemory {
        bytes: BODY_BYTES_MAX
      })
    );
  }
  // One past the last, nothing fails.
  let answer = failing(asked.allocations, || {
    Muxer::open(&tracks, Options::default()).map(|_| ())
  });
  FAIL_IN.set(usize::MAX);
  assert_eq!(answer, Ok(()));

  // A comment of any size is one more allocation of its size, or the
  // refusal of it.
  let long_bytes = if cfg!(miri) { 1 << 12 } else { 1 << 20 };
  let long = "x".repeat(long_bytes);
  let fields = [("LYRICS", long.as_str())];
  let track = [tracks[0].with_comment(Comment::new().with_fields(&fields))];
  let answer = failing(0, || Muxer::open(&track, Options::default()).map(|_| ()));
  assert!(
    matches!(answer, Err(MuxOpenError::OutOfMemory { bytes }) if bytes > long_bytes),
    "{answer:?}"
  );
}

/// **A copy of the report is asked for, and may be refused**: the report
/// is not `Clone`, whose copy aborts the process where its allocation
/// fails; its copy asks once, for its entries, and an allocation that
/// fails is an error the caller sees, with nothing held.
#[test]
fn a_copy_of_the_report_is_asked_for_and_may_be_refused() {
  let material = Material::new();
  let tracks = material.tracks();
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  let mut taken = 0;
  drain(muxer.headers().expect("header pages"), &mut taken);
  // Every track but the first ends with no packet.
  let packet = synth::opus_packet(1, 160);
  drain(
    muxer
      .write(0, Packet::new(&packet, 0, 960))
      .expect("a packet"),
    &mut taken,
  );
  drain(muxer.finish().expect("an end"), &mut taken);
  let report = muxer.report();
  assert_eq!(report.uncarried().len(), tracks.len() - 1);

  let (copy, asked) = watch(|| report.try_clone());
  assert_eq!(copy.as_ref(), Ok(report));
  assert_eq!((asked.allocations, asked.reallocations), (1, 0));
  assert_eq!(asked.bytes, (tracks.len() - 1) * size_of::<Uncarried>());
  drop(copy);

  let (refused, asked) = watch(|| failing(0, || report.try_clone()));
  assert!(refused.is_err());
  assert_eq!((asked.allocations, asked.held), (0, 0));

  // An empty report is copied with no allocation at all.
  let empty = MuxReport::default();
  let (copy, asked) = watch(|| failing(0, || empty.try_clone()));
  assert_eq!(copy, Ok(MuxReport::default()));
  assert_eq!(asked, NOTHING);
}

/// **The framing allocates nothing at all**: a stream over a caller's
/// array, its packets and its end.
#[test]
#[cfg_attr(
  miri,
  ignore = "sums megabytes of pages, which Miri interprets a byte at a time"
)]
fn the_framing_allocates_nothing() {
  const ROUNDS: u64 = 50;
  let packets = [
    synth::opus_packet(1, 200),
    synth::opus_packet(2, 70_000),
    synth::opus_packet(3, 0),
  ];
  let (taken, asked) = watch(|| {
    let mut taken = 0usize;
    let mut stream = LogicalStream::new(Serial::new(9), [0u8; 4096]).expect("a buffer");
    for round in 0..ROUNDS {
      for packet in &packets {
        let position = GranulePosition::new(round).expect("a position");
        let mut pages = stream
          .push(packet, position, Placement::Shared)
          .expect("a packet");
        while let Some(page) = pages.next() {
          taken += page.len();
        }
      }
    }
    taken + stream.finish().expect("an end").len()
  });
  assert_eq!(asked, NOTHING);
  assert!(taken > ROUNDS as usize * 70_000);
}

/// **The adapter adds no allocation of its own**: over a sink that makes
/// none, a packet written allocates nothing.
#[cfg(feature = "std")]
#[test]
#[cfg_attr(
  miri,
  ignore = "sums megabytes of pages, which Miri interprets a byte at a time"
)]
fn the_adapter_adds_no_allocation() {
  use oggoat::io::Writer;

  /// A sink that counts.
  #[derive(Debug)]
  struct Count(u64);
  impl std::io::Write for Count {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
      self.0 += bytes.len() as u64;
      Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
      Ok(())
    }
  }
  let material = Material::new();
  let tracks = material.tracks();
  let mut feed = Feed::new();
  let (writer, opened) = watch(|| Writer::open(Count(0), &tracks, Options::default()));
  let mut writer = writer.expect("a table");
  assert_eq!(
    (opened.allocations, opened.reallocations),
    (tracks.len() + 3, 0)
  );
  let rounds = 200;
  let (sink, asked) = watch(|| {
    for round in 0..rounds {
      writer
        .write(0, Packet::new(&feed.opus, round * 960, 960))
        .expect("a packet");
      writer
        .write(2, Packet::new(feed.frame(round), round * 4096, 4096))
        .expect("a frame");
    }
    let written = writer.written();
    let (sink, _) = writer.finish().expect("an end");
    assert!(sink.0 > written);
    sink
  });
  assert_eq!((asked.allocations, asked.reallocations), (0, 0));
  assert!(sink.0 > rounds as u64 * 2 * BODY_BYTES_MAX as u64);
}

/// **A finish that fails, at whatever call of its sink, asks for no
/// memory** ([`oggoat::io::FinishError`]): two FLAC tracks over a sink
/// that seeks and keeps its bytes in the room it was made with
/// ([`support::sink::Faulty`]), each track's block of more samples than
/// are written, so that each owes a patch and reports its block restated.
/// Every call the finish makes is refused in turn, and over a sink that
/// writes at its end the first patch is found there. From the first frame
/// to the error nothing is asked of the allocator: the report handed back
/// is the muxer's own, moved, its entries in the room reserved at open.
#[cfg(feature = "std")]
#[test]
#[cfg_attr(miri, ignore = "writes a stream a dozen times")]
fn a_finish_that_fails_asks_for_no_memory() {
  use oggoat::io::{FinishError, WriteError, Writer};
  use support::sink::Faulty;

  const ROOM: usize = 1 << 16;
  let block = synth::flac_streaminfo(2, 96_000, 24);
  let handed = flac::StreamInfo::from_extradata(&block)
    .expect("STREAMINFO")
    .with_total_samples(48 * 4096, Some([0x51; 16]))
    .expect("a total");
  let tracks = [1, 2].map(|serial| Track::new(Serial::new(serial), Codec::Flac(handed)));
  let frames: Vec<Vec<u8>> = (0..4)
    .map(|number| synth::flac_frame(4096, number, 5, 40))
    .collect();
  // The calls made before the finish, and what the frames and the finish
  // answer and ask.
  type Finished = (usize, Result<(Faulty, MuxReport), FinishError<Faulty>>);
  let finished = |sink: Faulty| -> (Finished, Asked) {
    let mut writer = Writer::open_seekable(sink, &tracks, Options::new()).expect("a table");
    watch(|| {
      for (number, frame) in frames.iter().enumerate() {
        for track in 0..tracks.len() {
          writer
            .write(track, Packet::new(frame, number as i64 * 4096, 4096))
            .expect("a frame");
        }
      }
      (writer.get_ref().calls().len(), writer.finish())
    })
  };
  let ((before, good), asked) = finished(Faulty::new(ROOM));
  let (good, report) = good.expect("an end");
  assert_eq!((asked.allocations, asked.reallocations), (0, 0));
  assert_eq!(report.uncarried().len(), 2);
  // Two pages, a patch of three calls for each track, the seek back, the
  // flush: each refused.
  assert!(good.calls().len() >= before + 10, "{:?}", good.calls());
  for nth in before..good.calls().len() {
    let ((_, ended), asked) = finished(Faulty::new(ROOM).failing_at(nth));
    let error = ended.expect_err("a sink that fails");
    assert_eq!(
      (asked.allocations, asked.reallocations),
      (0, 0),
      "call {nth}: {error}"
    );
    assert!(matches!(error.error, WriteError::Io(_)), "{error}");
    assert_eq!(error.report, report, "call {nth}");
  }
  let ((_, ended), asked) = finished(Faulty::new(ROOM).appending());
  let error = ended.expect_err("a sink that appends");
  assert_eq!((asked.allocations, asked.reallocations), (0, 0));
  assert!(matches!(error.error, WriteError::Moved { .. }), "{error}");
  assert_eq!(error.report, report);
}
