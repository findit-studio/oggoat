//! The laws of a caller's clock: packets timed in a source's rational
//! timebase — FFmpeg's `AVRational`, mediaio's `mediaio::time::Timebase`
//! (the `mediatime` crate) — written in a mapping's clock ([`TickRate`])
//! through [`bridged`], the conversion a mediaio adapter makes with
//! mediaio's own rescaling and nothing of this crate's. The framing and
//! the mappings take ticks of their stream's clock alone (see
//! [`Packet`]); the conversion is the caller's, and these laws hold that
//! mediaio's present API makes it exactly.
//!
//! The bridge rescales each end of a packet on its own — its start, and
//! its start and duration — and states the difference as its duration,
//! so that packets that meet in the source meet in the mapping's clock
//! under any rounding; leaves a duration unknown where the source has
//! none; and checks every step, naming the time it cannot count.

mod support;

use core::num::NonZeroI32;

use mediatime::{Rounding, Timebase};
use oggoat::{
  mapping::{Packet, PacketRefusal, TickRate},
  mux::{Codec, MuxRefusal, Muxer, Options, Pages, Track, Uncarried},
  page::Serial,
};
use support::synth;

/// A clock of `ticks` ticks every `seconds` seconds.
fn clock(ticks: u32, seconds: u32) -> TickRate {
  TickRate { ticks, seconds }
}

/// What the bridge cannot count in the mapping's clock, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unbridged {
  /// The mapping's clock is not a timebase of 32-bit signed fields.
  Clock,
  /// The time, in the source's ticks, is past an `i64` in the mapping's
  /// clock, or its end past an `i64` in the source's.
  Past { pts: i64 },
  /// The time falls between two of the mapping's ticks, and the rounding
  /// asked for was none.
  Between { pts: i64 },
}

/// The timebase of a mapping's clock: `ticks` ticks every `seconds`
/// seconds, a tick `seconds / ticks` of a second — its terms reduced, as
/// FFmpeg reduces them: a header may state them past 31 bits.
fn timebase(rate: TickRate) -> Result<Timebase, Unbridged> {
  let (mut a, mut b) = (rate.ticks, rate.seconds);
  while b != 0 {
    (a, b) = (b, a % b);
  }
  let divisor = a.max(1);
  let seconds = i32::try_from(rate.seconds / divisor).map_err(|_| Unbridged::Clock)?;
  let ticks = i32::try_from(rate.ticks / divisor).map_err(|_| Unbridged::Clock)?;
  Timebase::try_new(seconds, NonZeroI32::new(ticks).ok_or(Unbridged::Clock)?)
    .ok_or(Unbridged::Clock)
}

/// The packet of `data`, presented at `pts` for `duration` ticks of the
/// source's timebase `from` — or for a duration unknown — in ticks of the
/// mapping's clock `to`, each end rounded as `rounding` says.
fn bridged(
  data: &[u8],
  pts: i64,
  duration: Option<u64>,
  from: Timebase,
  to: TickRate,
  rounding: Rounding,
) -> Result<Packet<'_>, Unbridged> {
  let to = timebase(to)?;
  let count = |at: i64| match from.checked_rescale_with(at, to, rounding) {
    Some(ticks) => Ok(ticks),
    None if from.checked_rescale(at, to).is_some() => Err(Unbridged::Between { pts: at }),
    None => Err(Unbridged::Past { pts: at }),
  };
  let start = count(pts)?;
  let Some(duration) = duration else {
    return Ok(Packet::without_duration(data, start));
  };
  let end = i64::try_from(duration)
    .ok()
    .and_then(|duration| pts.checked_add(duration))
    .ok_or(Unbridged::Past { pts })?;
  // A rescale keeps the order of what it counts: the end is not before
  // the start, under any rounding.
  let end = count(end)?;
  Ok(Packet::new(data, start, end.abs_diff(start)))
}

fn drain(mut pages: Pages<'_, '_>, out: &mut Vec<u8>) {
  while let Some(page) = pages.next() {
    out.extend_from_slice(page.header());
    out.extend_from_slice(page.body());
  }
}

/// A file of one track of `codec`, its packets written as `packets`
/// answers them, refused or not: the bytes and the report, or the first
/// refusal with the packet's index.
fn written<'a>(
  codec: Codec<'a>,
  packets: impl IntoIterator<Item = Packet<'a>>,
) -> Result<(Vec<u8>, Vec<Uncarried>), (usize, MuxRefusal)> {
  let tracks = [Track::new(Serial::new(7), codec)];
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  let mut out = Vec::new();
  drain(muxer.headers().expect("header pages"), &mut out);
  for (index, packet) in packets.into_iter().enumerate() {
    drain(
      muxer.write(0, packet).map_err(|refusal| (index, refusal))?,
      &mut out,
    );
  }
  drain(
    muxer.finish().map_err(|refusal| (usize::MAX, refusal))?,
    &mut out,
  );
  Ok((out, muxer.report().uncarried().to_vec()))
}

/// The pre-skip of the Opus stream here: libopus's.
const PRE_SKIP: u16 = 312;
/// The samples of its last packet, cut short.
const CUT: u64 = 600;
/// Its packets.
const PACKETS: usize = 12;

/// **Opus timed in any clock that counts its samples reads back as
/// written in 48 kHz**: libopus's packets — the first presented at the
/// negative of the pre-skip, the last cut short — timed in clocks of
/// other rates and of other fractions for the same rate, each bridged
/// with no rounding at all: the file is the one written from 48 kHz
/// times, byte for byte, whether each packet states its duration or
/// states none (the last, cut short, states it).
#[test]
fn opus_in_any_clock_that_counts_its_samples_reads_back_as_written() {
  let head = synth::opus_head(2, PRE_SKIP);
  let codec = || Codec::Opus(oggoat::mapping::opus::Head::parse(&head).expect("an OpusHead"));
  let rate = codec().tick_rate();
  let data: Vec<Vec<u8>> = (0..PACKETS)
    .map(|index| synth::opus_packet(index as u64, 50))
    .collect();
  // Each packet's start and duration at 48 kHz.
  let times: Vec<(i64, u64)> = (0..PACKETS)
    .map(|index| {
      let start = 960 * index as i64 - i64::from(PRE_SKIP);
      (start, if index + 1 == PACKETS { CUT } else { 960 })
    })
    .collect();
  let direct = written(
    codec(),
    data
      .iter()
      .zip(&times)
      .map(|(data, &(pts, duration))| Packet::new(data, pts, duration)),
  )
  .expect("the stream at 48 kHz");

  // A clock of `ticks` ticks every `seconds` seconds counts the 48 kHz
  // times in it — 24 kHz, as libopus states its times when fed 24 kHz,
  // halves them.
  for (seconds, ticks) in [
    (1, 24_000),
    (1, 8_000),
    (1, 192_000),
    (7, 336_000),
    (1001, 48_048_000),
  ] {
    let from = Timebase::new(seconds, NonZeroI32::new(ticks).expect("ticks"));
    let source = |at: i64| at * i64::from(ticks) / (48_000 * i64::from(seconds));
    for stated in [true, false] {
      let packets: Vec<Packet<'_>> = data
        .iter()
        .zip(&times)
        .enumerate()
        .map(|(index, (data, &(pts, duration)))| {
          let last = index + 1 == PACKETS;
          let duration = (stated || last).then(|| source(pts + duration as i64) - source(pts));
          bridged(
            data,
            source(pts),
            duration.map(|d| d as u64),
            from,
            rate,
            Rounding::Exact,
          )
          .expect("a time the mapping's clock counts")
        })
        .collect();
      assert_eq!(
        written(codec(), packets),
        Ok(direct.clone()),
        "{seconds}/{ticks}, durations stated: {stated}"
      );
    }
  }
}

/// **A time the mapping's clock cannot count is named, by the bridge or
/// by the mapping**: a pre-skip of 6.5 ms in a clock of milliseconds
/// falls between two ticks, and the bridge that rounds nothing names it;
/// rounded to the nearest, it is 7 ms, before the stream's start, and the
/// mapping refuses it by name. A time past an `i64` at 48 kHz, an end
/// past an `i64` in the source's clock, and a mapping's clock that is no
/// timebase of 32-bit fields are each named.
#[test]
fn a_time_the_clock_cannot_count_is_named() {
  let head = synth::opus_head(2, PRE_SKIP);
  let codec = Codec::Opus(oggoat::mapping::opus::Head::parse(&head).expect("an OpusHead"));
  let rate = codec.tick_rate();
  let data = synth::opus_packet(1, 50);
  let millis = Timebase::new(1, NonZeroI32::new(1000).expect("ticks"));
  // −6.5 ms: libopus's −312 samples, which the source rounded as FFmpeg
  // rounds (to the nearest, halfway away from zero).
  let early = -7;
  assert_eq!(
    bridged(&data, early, Some(20), millis, rate, Rounding::Exact).map(|_| ()),
    Ok(()),
    "−7 ms is −336 samples, exactly"
  );
  let half = Timebase::new(1, NonZeroI32::new(2000).expect("ticks"));
  assert_eq!(
    bridged(&data, -13, Some(40), half, clock(1000, 1), Rounding::Exact).map(|_| ()),
    Err(Unbridged::Between { pts: -13 })
  );
  let packet = bridged(&data, early, Some(20), millis, rate, Rounding::Nearest).expect("a packet");
  assert_eq!(
    written(codec, [packet]).map(|_| ()),
    Err((
      0,
      MuxRefusal::Packet {
        track: 0,
        refusal: PacketRefusal::Unrepresentable {
          pts: -336,
          duration: 960
        }
      }
    ))
  );

  // Past an `i64` at 48 kHz: the start, and an end that is past one in
  // the source's own clock.
  // 48 samples a millisecond.
  let far = i64::MAX / 48 + 1;
  assert_eq!(
    bridged(&data, far, Some(20), millis, rate, Rounding::Nearest).map(|_| ()),
    Err(Unbridged::Past { pts: far })
  );
  assert_eq!(
    bridged(
      &data,
      i64::MAX - 5,
      Some(20),
      millis,
      clock(1000, 1),
      Rounding::Nearest
    )
    .map(|_| ()),
    Err(Unbridged::Past { pts: i64::MAX - 5 })
  );
  assert_eq!(
    bridged(
      &data,
      0,
      None,
      millis,
      clock(u32::MAX, 1),
      Rounding::Nearest
    )
    .map(|_| ()),
    Err(Unbridged::Clock)
  );
  // A clock stated past 31 bits that reduces within them is bridged.
  assert_eq!(
    bridged(
      &data,
      1000,
      Some(1000),
      millis,
      clock(3_000_000_000, 100_000_000),
      Rounding::Nearest
    )
    .map(|packet| (packet.pts(), packet.duration())),
    Ok((30, Some(30)))
  );
}

/// **Video timed in a finer clock lands on its frames**: VP8 frames at
/// 30000/1001 a second, timed in 1/90000 — MPEG's clock, which counts
/// them exactly — and in milliseconds rounded to the nearest, as
/// Matroska times them, bridged to the frame clock with each end rounded
/// to the nearest: every frame lands on its own tick and lasts one, the
/// report says nothing of durations, and the file is the one written
/// from the frames' counts, byte for byte — whether each frame states
/// its duration or states none.
#[test]
fn video_timed_in_a_finer_clock_lands_on_its_frames() {
  let header = || oggoat::mapping::vp8::Header::new(160, 120, (30_000, 1001)).expect("a header");
  let rate = Codec::Vp8(header()).tick_rate();
  let frames: Vec<Vec<u8>> = (0..90u64)
    .map(|index| synth::vp8_frame(index % 30 == 0, true, index, 40))
    .collect();
  let direct = written(
    Codec::Vp8(header()),
    frames
      .iter()
      .enumerate()
      .map(|(index, data)| Packet::new(data, index as i64, 1)),
  )
  .expect("the frames counted");
  assert!(direct.1.is_empty());
  // The instant of frame `index`, in a clock of `ticks` a second, rounded
  // to the nearest.
  let at = |index: i64, ticks: i64| (2 * index * 1001 * ticks + 30_000) / 60_000;
  for ticks in [90_000, 1000] {
    let from = Timebase::new(1, NonZeroI32::new(ticks as i32).expect("ticks"));
    for stated in [true, false] {
      let packets: Vec<Packet<'_>> = frames
        .iter()
        .enumerate()
        .map(|(index, data)| {
          let index = index as i64;
          let (start, end) = (at(index, ticks), at(index + 1, ticks));
          let duration = stated.then(|| (end - start) as u64);
          bridged(data, start, duration, from, rate, Rounding::Nearest).expect("a frame")
        })
        .collect();
      for (index, packet) in packets.iter().enumerate() {
        assert_eq!(packet.pts(), index as i64, "1/{ticks}");
        assert_eq!(packet.duration(), stated.then_some(1));
      }
      assert_eq!(
        written(Codec::Vp8(header()), packets),
        Ok(direct.clone()),
        "1/{ticks}"
      );
    }
  }
}

proptest::proptest! {
  #![proptest_config(proptest::prelude::ProptestConfig::with_cases(if cfg!(miri) { 4 } else { 256 }))]

  /// **Packets that meet in the source meet after the bridge, under any
  /// rounding**: packets of any durations, end to end in any source
  /// clock, bridged to any mapping's clock with each end rounded to the
  /// nearest, down or up, each begin where the one before ends — what a
  /// mapping of sound holds them to ([`PacketRefusal::Gap`],
  /// [`PacketRefusal::Overlap`]) — and each end lies within a tick of
  /// its instant, on the side the rounding names. Rounding each duration
  /// on its own would carry each packet's error into the next.
  #[test]
  fn packets_that_meet_in_the_source_meet_after_the_bridge(
    (seconds, ticks) in (1i32..=1001, 1i32..=192_000),
    (to_ticks, to_seconds) in (1u32..=192_000, 1u32..=1001),
    start in -1_000_000i64..1_000_000,
    durations in proptest::collection::vec(1u64..=50_000, 1..40),
    rounding in proptest::sample::select(vec![Rounding::Nearest, Rounding::Floor, Rounding::Ceil]),
  ) {
    let from = Timebase::new(seconds, NonZeroI32::new(ticks).expect("ticks"));
    let to = clock(to_ticks, to_seconds);
    let mut at = start;
    let mut next = None;
    for duration in durations {
      let packet = bridged(&[], at, Some(duration), from, to, rounding).expect("a packet");
      if let Some(next) = next {
        proptest::prop_assert_eq!(packet.pts(), next);
      }
      let end = packet.pts() + packet.duration().expect("a duration") as i64;
      // The end's instant against the tick it was counted at: end · from
      // beside ticks · to, as fractions of a second, cross-multiplied.
      at += duration as i64;
      let exact = i128::from(at) * i128::from(seconds) * i128::from(to_ticks);
      let counted = i128::from(end) * i128::from(to_seconds) * i128::from(ticks);
      let tick = i128::from(to_seconds) * i128::from(ticks);
      proptest::prop_assert!((exact - counted).abs() <= tick);
      match rounding {
        Rounding::Floor => proptest::prop_assert!(counted <= exact),
        Rounding::Ceil => proptest::prop_assert!(counted >= exact),
        _ => proptest::prop_assert!(2 * (exact - counted).abs() <= tick),
      }
      next = Some(end);
    }
  }
}
