//! VP8 in Ogg (the Ogg VP8 mapping, as libogg's and FFmpeg's readers and
//! writers have it: `oggparsevp8.c`, and `ogg_build_vp8_headers`,
//! `oggenc.c` 416–465 in FFmpeg 9.0.1).
//!
//! # The headers
//!
//! Two, both this crate's own: VP8 hands a muxer no extradata. The first
//! packet is 26 bytes — `OVP80`, a packet type of one, the mapping's
//! version 1.0, the picture's width and height, its pixel aspect ratio
//! and the frame rate, most significant byte first — made of the stream's
//! parameters ([`Header::new`]) and written alone on the first page. The
//! second is `OVP80`, a packet type of two, a byte of `0x20`, and the
//! comment, ending its page.
//!
//! # The position
//!
//! Three counts in one field. Above bit 32, the frames through the
//! packet's end, at the stream's frame rate. At bit 30, two bits of
//! invisible frames: 3 on a frame that is shown, and on one that is not —
//! an alternate reference a decoder keeps and never shows — the invisible
//! frames before it since the last frame shown, 0, 1, 2 and 3, as FFmpeg's
//! writer counts a run (`ogg_write_packet_internal`, `oggenc.c` 739–748).
//! At bit 3, 27 bits of the frames since the last key frame, zero on a key
//! frame itself — so that a run's position, of one count above bit 32,
//! still climbs past a fourth frame's three. Whether a frame is a key
//! frame and whether it is shown are the packet's own word, its first
//! byte's bits 0 and 4 (RFC 6386, section 9.1).
//!
//! FFmpeg's writer counts the fifth frame of a run 0 again, below the
//! fourth's 3, and its position goes back. This writer keeps the count at
//! 3 from the fourth frame on, and the position climbs by the distance
//! from the key frame: no page ends on a run's second frame or later (see
//! [the page](self#the-page)), so no reader reads those counts, and each
//! frame of a run of any length is read at its time. And FFmpeg's writer
//! counts a stream that opens on an invisible frame from the header's
//! position, 1 at bit 30, where this writer counts it 0, as the first of
//! its run: its reader reads the page that ends on it — alone, as a key
//! frame lies — at a count of 1 a tick late.
//!
//! # A frame's time
//!
//! A frame that is **shown** ends where its times say, and lasts a tick
//! at least: one that states no duration is counted the one frame it is,
//! as libavformat counts it before FFmpeg's writer sees it
//! (`guess_pkt_duration`, `libavformat/mux.c` 605–633 in FFmpeg 9.0.1).
//! A duration of zero — what libavcodec's libvpx wrapper states of every
//! frame after an alternate reference, for a duration it does not know —
//! is refused by name ([`PacketRefusal::FrameLastsNothing`]): a caller
//! says it does not know ([`Packet::without_duration`]). It ends after
//! the frame shown before it ([`PacketRefusal::TimeWentBack`],
//! [`PacketRefusal::FrameRepeated`]).
//!
//! A frame that is **never shown** has no time of its own, and the one
//! it states is not read. Encoders do not agree on it: libvpx itself
//! states the time of the frame shown after it and a duration of zero;
//! libavcodec's wrapper states the same time and a duration of one, the
//! frame after it at the same time; a muxer that wants times to climb
//! moves it. What its position counts is fixed by what reads it: the
//! frames through the end of the frame shown **after** it, one past the
//! frame shown before it — FFmpeg's reader takes one from the count of a
//! page that ends on such a frame for that reason (`vp8_gptopts`,
//! `oggparsevp8.c`), and FFmpeg's writer, given libavcodec's packets,
//! writes that count. So an invisible frame is counted one past the last
//! frame shown, whatever it states, and the frame shown after it is held
//! to the frame shown before it and to nothing an invisible frame said.
//!
//! What the field cannot state is refused by name: a packet that is no
//! frame ([`PacketRefusal::Vp8NotAFrame`]), a stream that opens on a frame
//! that is not a key frame ([`PacketRefusal::StartsOnInterFrame`]), a
//! frame past the 32 bits the frames are counted in
//! ([`PacketRefusal::Vp8FrameCount`]) or the 27 the distance is
//! ([`PacketRefusal::KeyFrameDistance`]).
//!
//! # The page
//!
//! A key frame has its page to itself, a shown frame after a gap is laid
//! on the page of the frame before it, and the stream ends on a page of
//! no packet, as Theora's do, for the reasons Theora's do
//! ([`super::theora#the-page`]): FFmpeg's reader times a page's first
//! packet from the page before, its later ones back from the page's
//! position, and the last page forward.
//!
//! An invisible frame lies anywhere on a page, a run of them too. The
//! reader times a page back from its position by its frames that are
//! shown, an invisible frame taking no time (`vp8_packet`,
//! `oggparsevp8.c` 101–137), and takes a tick from the count of a page
//! that ends on a zero at bit 30, and from no other (`vp8_gptopts`,
//! `oggparsevp8.c` 79–99): it reads a page that ends on a run's first
//! frame at the end of the frame shown before it, and one that ended on
//! the second or a later one a tick later. So no page ends on those: the
//! frame after each ends on its page, which begins with the run from its
//! second frame, or with the last lacing value of that one where a page
//! does not hold them whole
//! ([`Placement::WithPrevious`](crate::page::Placement::WithPrevious)),
//! and ends on the frame shown after the run. A page holds 255 lacing
//! values and 65,025 bytes: a frame that does not fit that page beside
//! the run before it, invisible or shown, is refused by name
//! ([`PacketRefusal::Vp8RunPastPage`]) — no layout reads it at its time,
//! and the encoder shows a frame sooner.
//! No page of frames is the last, which the reader would time forward,
//! an invisible frame a frame long. So each frame is read at its time, a
//! run's frames and the frame shown after the run among them, wherever
//! the pages fall — as `vp8_runs_are_counted_as_ffmpegs_writer_counts_them`
//! and `video_is_read_at_the_times_offered` hold of libvpx's runs of one
//! and of runs of two to nine made from them.
//!
//! What no layout lets the reader read is refused by name. A key frame
//! inside a run — an invisible one after another invisible frame, or one
//! after a run's second frame or later — would end a page on a run's
//! second frame or later, before it or on it
//! ([`PacketRefusal::Vp8KeyInRun`]). A frame after a gap right after a
//! frame shown that ends on a run's page cannot have the frame before it
//! begin its page, and a frame after a gap right after a run of three
//! invisible frames or more has the third and those after it read at its
//! own time, past the gap (both [`PacketRefusal::Vp8GapAfterRun`]): a
//! frame shown at the tick after the last shown, and one a tick later,
//! take the gap.
//!
//! A track that ends on a run's second frame or later ends its last page
//! of frames on it: the run from its second frame leaves on a page of its
//! own, so that no frame shown is read late. The reader reads the first
//! frame of that page where the frame shown before the run ends, or where
//! that is zero a tick late, and every one after it a tick late, which is
//! reported where it is not what was offered
//! ([`Uncarried::InvisibleFrameTimes`](crate::mux::Uncarried::InvisibleFrameTimes)).
//!
//! One more frame cannot be read at its time: a frame shown after a gap,
//! right after a page whose position the reader takes for a time of zero
//! — that of a stream that opens on an invisible key frame at zero, or
//! whose first frame shown is presented before zero. The reader times
//! the page after it back from its own position, as it does the
//! stream's first, and the frame would be read a tick after the one
//! before it ([`PacketRefusal::GapAfterFirstFrame`]).
//!
//! Each refusal of a frame after a gap names the tick a frame shown is in
//! step at, after the frame shown before it, and leaves the timeline as
//! it was: every frame after the gap is refused the same until a frame is
//! written there. VP8 has no frame of no bytes
//! ([`PacketRefusal::Vp8NotAFrame`]) to repeat the one before, as Theora's
//! does: the encoder makes the frame at that tick, before the frame after
//! the gap. Where that frame is itself one a gap cannot follow — right
//! after a page read as zero, or after a run's second invisible frame or
//! later — the frame after the gap is refused once more, at the tick
//! after it, and a frame there takes the gap.
//!
//! And a frame after a gap ends on the page the frame before it ends on,
//! as Theora's does: one longer than that page holds beside it is refused
//! by name ([`PacketRefusal::GapFrameTooLarge`],
//! [`super::GAP_FRAME_BYTES_MAX`]), naming the tick before it, where a
//! frame the encoder makes takes the gap instead.

use super::{
  Before, HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, end_of, frame_placement,
  frame_rate, takes_size,
};
use crate::page::GranulePosition;

/// The comment header's prefix: the mapping's signature, a packet type of
/// two, and the byte FFmpeg's reader holds it to.
pub const COMMENT_PREFIX: &[u8; 7] = b"OVP80\x02\x20";

/// The bytes of the mapping's first packet.
pub(crate) const FIRST_PACKET_BYTES: usize = 26;

/// The most frames a position counts since a key frame: 27 bits.
const DISTANCE_MAX: u64 = (1 << 27) - 1;

/// The most a term of the aspect ratio states: 24 bits.
const ASPECT_MAX: u32 = (1 << 24) - 1;

/// A stream's parameters, judged: what its first packet states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
  width: u16,
  height: u16,
  aspect: (u32, u32),
  frame_rate: (u32, u32),
}

impl Header {
  /// A stream of `width` by `height` pixels at `frame_rate` — frames
  /// every seconds — its pixel aspect ratio not stated: `0:1`, as FFmpeg
  /// writes one it does not know ([`Self::with_aspect_ratio`] states
  /// one). A size FFmpeg does not take is refused by name
  /// ([`HeaderRefusal::Vp8Dimensions`]), and so is a frame rate of a term
  /// past the signed 32 bits its reader keeps
  /// ([`HeaderRefusal::FrameRateTooLarge`]).
  pub fn new(width: u16, height: u16, frame_rate: (u32, u32)) -> Result<Self, HeaderRefusal> {
    if !takes_size(u32::from(width), u32::from(height)) {
      return Err(HeaderRefusal::Vp8Dimensions { width, height });
    }
    let (numerator, denominator) = frame_rate;
    if numerator == 0 || denominator == 0 {
      return Err(HeaderRefusal::Vp8FrameRate {
        numerator,
        denominator,
      });
    }
    self::frame_rate(numerator, denominator)?;
    Ok(Self {
      width,
      height,
      aspect: (0, 1),
      frame_rate,
    })
  }

  /// The pixel aspect ratio, each term within 24 bits. A numerator of
  /// zero states none, as FFmpeg writes a stream whose ratio it does not
  /// know; another numerator over a denominator of zero states none too,
  /// and is refused ([`HeaderRefusal::Vp8AspectOverZero`]).
  pub fn with_aspect_ratio(
    mut self,
    numerator: u32,
    denominator: u32,
  ) -> Result<Self, HeaderRefusal> {
    if numerator > ASPECT_MAX || denominator > ASPECT_MAX {
      return Err(HeaderRefusal::Vp8AspectRatio {
        numerator,
        denominator,
      });
    }
    if numerator != 0 && denominator == 0 {
      return Err(HeaderRefusal::Vp8AspectOverZero { numerator });
    }
    self.aspect = (numerator, denominator);
    Ok(self)
  }

  /// The stream's clock: its frame rate.
  pub const fn tick_rate(&self) -> TickRate {
    TickRate::new(self.frame_rate.0, self.frame_rate.1)
  }

  /// The mapping's first packet.
  pub fn first_packet(&self) -> [u8; FIRST_PACKET_BYTES] {
    let mut packet = [0; FIRST_PACKET_BYTES];
    packet[..5].copy_from_slice(b"OVP80");
    // The packet's type, and the mapping's version, 1.0.
    packet[5..8].copy_from_slice(&[1, 1, 0]);
    packet[8..10].copy_from_slice(&self.width.to_be_bytes());
    packet[10..12].copy_from_slice(&self.height.to_be_bytes());
    packet[12..15].copy_from_slice(&self.aspect.0.to_be_bytes()[1..]);
    packet[15..18].copy_from_slice(&self.aspect.1.to_be_bytes()[1..]);
    packet[18..22].copy_from_slice(&self.frame_rate.0.to_be_bytes());
    packet[22..26].copy_from_slice(&self.frame_rate.1.to_be_bytes());
    packet
  }

  /// The timeline of the stream this header opens.
  pub const fn timeline(&self) -> Timeline {
    Timeline {
      last: None,
      shown: None,
      through: 0,
      run: 0,
    }
  }
}

/// The position rule: see [the module](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
  /// The last frame's position, and what the next packet's page needs of
  /// it.
  last: Option<(u64, Before)>,
  /// The last frame shown: its presentation time.
  shown: Option<i64>,
  /// The frames through the end of the last frame shown — or, before
  /// one, through the time the invisible frame the stream opens on
  /// states: that of the frame shown after it.
  through: u32,
  /// The invisible frames since the last frame shown, or since the
  /// stream's start.
  run: u8,
}

impl Timeline {
  /// The time a page's position states, in ticks, as FFmpeg's reader
  /// takes it (`vp8_gptopts`): the frames it counts, a tick off where its
  /// invisible count is zero — through the end of the last frame shown.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) const fn ticks_through(&self, position: u64) -> i64 {
    (position >> 32) as i64 - (position >> 30 & 3 == 0) as i64
  }

  /// Whether the last frame is one no page may end on: an invisible
  /// frame its run's second or later (see [the page](self#the-page)).
  #[cfg(any(feature = "alloc", test))]
  pub(crate) const fn ends_unended(&self) -> bool {
    matches!(self.last, Some((_, before)) if before.unended)
  }

  /// Whether FFmpeg's reader reads the last frame, an invisible one, a
  /// tick late where the track ends on it or on a later frame of its run:
  /// the run's third or later, or its second where the run begins at zero
  /// (see [the page](self#the-page)).
  #[cfg(feature = "alloc")]
  pub(crate) const fn reads_late(&self) -> bool {
    self.run > if self.through == 0 { 1 } else { 2 }
  }

  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    // The low bit, three of the version, one that says the frame is shown.
    let &[first, _, _, ..] = packet.data() else {
      return Err(PacketRefusal::Vp8NotAFrame);
    };
    if first >> 1 & 7 > 3 {
      return Err(PacketRefusal::Vp8NotAFrame);
    }
    let key = first & 1 == 0;
    let shown = first & 0x10 != 0;
    if self.last.is_none() && !key {
      return Err(PacketRefusal::StartsOnInterFrame);
    }
    let pts = packet.pts();
    // The run is read as one frame or more, and counted to three: where
    // it stops at 255, a page holds no more of it, from its second frame,
    // than 255 lacing values.
    let run = if shown { 0 } else { self.run.saturating_add(1) };
    // An invisible key frame its run's second or later has its page to
    // itself, and that page would end on it.
    if key && run > 1 {
      return Err(PacketRefusal::Vp8KeyInRun { pts });
    }
    let duration = match packet.duration() {
      None => 1,
      Some(0) if shown => return Err(PacketRefusal::FrameLastsNothing { pts }),
      Some(duration) => duration,
    };
    let unrepresentable = PacketRefusal::Unrepresentable { pts, duration };
    // The frames a count of 32 bits states, of a tick that may lie
    // before the stream's zero or past them.
    let counted = |ticks: i64| {
      u32::try_from(ticks).map_err(|_| {
        if ticks < 0 {
          unrepresentable
        } else {
          PacketRefusal::Vp8FrameCount { end: ticks }
        }
      })
    };
    let (frames, start, end, gap) = if shown {
      // Counted where it is presented: FFmpeg's reader times each frame
      // shown as one tick, whatever its duration.
      let frames = counted(pts.saturating_add(1))?;
      let mut gap = false;
      if self.last.is_some() {
        if frames <= self.through {
          return Err(match self.shown {
            Some(_) if frames == self.through => PacketRefusal::FrameRepeated { pts },
            Some(last) => PacketRefusal::TimeWentBack { last, offered: pts },
            None => PacketRefusal::TimeWentBack {
              last: i64::from(self.through),
              offered: pts,
            },
          });
        }
        gap = frames > self.through + 1;
      }
      (
        frames,
        pts,
        end_of(pts, duration).ok_or(unrepresentable)?,
        gap,
      )
    } else {
      // Never shown: counted with the frame shown after it, one past the
      // last one shown, and of no time of its own.
      let through = match self.last {
        Some(_) => self.through,
        // A stream that opens on an invisible key frame is counted from
        // the time it states, which an encoder makes the time of the frame
        // shown after it: the reader times the stream's first page back
        // from its position, to that time.
        None => counted(pts)?,
      };
      (
        counted(i64::from(through) + 1)?,
        i64::from(through),
        i64::from(through),
        false,
      )
    };
    // Three on a frame shown, and on an invisible one the invisible
    // frames before it since the last shown, as FFmpeg's writer counts
    // them, and three past three, where it wraps. The reader takes a tick
    // from the count of a page that ends on a frame of zero, and from no
    // other (`vp8_gptopts`): no page ends on an invisible frame of another
    // count, and the frame after it ends on its page.
    let invisible = if shown { 3 } else { u64::from(run - 1).min(3) };
    let unended = !shown && invisible != 0;
    let distance = match self.last {
      Some((last, _)) if !key => (last >> 3 & DISTANCE_MAX) + 1,
      _ => 0,
    };
    if distance > DISTANCE_MAX {
      return Err(PacketRefusal::KeyFrameDistance {
        frames: distance,
        most: DISTANCE_MAX,
      });
    }
    // A position climbs, by its frames, its count at bit 30, or else its
    // distance from the key frame: past a frame shown by the frames; past
    // an invisible frame, of the same frames where no gap lies between,
    // by the count — three on a frame shown — or, after a run's fourth,
    // of three too, by the distance, a key frame there being refused.
    let position = u64::from(frames) << 32 | invisible << 30 | distance << 3;
    // The frames are within 32 bits, so the field's sign bit is clear
    // below 2³¹ of them, and past it no reader's signed field holds it.
    let position = GranulePosition::new(position).ok_or(PacketRefusal::Vp8FrameCount {
      end: i64::from(frames),
    })?;
    let before = self.last.map(|(_, before)| before);
    // The frame at the tick after the last shown is counted one past it,
    // in step: no gap.
    let bridge = i64::from(self.through);
    // The reader would read the third invisible frame of a run, and those
    // after it, where the frame after the gap is presented.
    if gap && self.run > 2 {
      return Err(PacketRefusal::Vp8GapAfterRun { pts, bridge });
    }
    let placement = frame_placement(before, key, gap, pts, bridge, packet.data().len())?;
    let joins = before.is_some_and(|before| before.unended);
    Ok((
      Self {
        last: Some((
          position.get(),
          Before {
            // FFmpeg's reader times the first packet of a page from the
            // page before — unless that page states a time of zero, which
            // it takes for none, and times the page back from its own
            // position, as it does the stream's first. No page ends
            // before a frame that ends on the page of the one before it,
            // and none is read so: that one is a run's, of a count and of
            // frames past zero. A frame after a gap after a run of two
            // ends on the page of the second, and after a longer one is
            // refused, as after the frame shown after either
            // (`Vp8GapAfterRun`).
            first: self.last.is_none_or(|(last, _)| reads_zero(last)),
            gap,
            key,
            unended,
            after_run: shown && joins,
          },
        )),
        shown: if shown { Some(pts) } else { self.shown },
        through: if shown {
          frames
        } else {
          // One past the frames through the last frame shown.
          frames - 1
        },
        run,
      },
      Placed {
        position,
        placement,
        start,
        end,
        ends: false,
      },
    ))
  }
}

/// Whether FFmpeg's reader takes the page that ends on a frame of
/// `position` for a time of zero: the frames it counts, less one where
/// its run of invisible frames is zero (`vp8_gptopts`).
const fn reads_zero(position: u64) -> bool {
  position >> 32 == (position >> 30 & 3 == 0) as u64
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::page::Placement;

  /// A shown key frame, a shown inter frame, and an invisible one.
  const KEY: &[u8] = &[0x10, 0, 0];
  const INTER: &[u8] = &[0x11, 0, 0];
  const HIDDEN: &[u8] = &[0x01, 0, 0];

  /// Places a frame shown at `pts` as a caller does that, refused after a
  /// gap, writes a frame shown first at the tick the refusal names —
  /// holding that each frame after it is refused the same until one is,
  /// and that two such frames at most are written — and the ticks it
  /// wrote at.
  fn bridged(mut timeline: Timeline, pts: i64) -> (Timeline, Placed, [Option<i64>; 2]) {
    let mut bridges = [None; 2];
    for written in 0.. {
      let refusal = match timeline.place(&Packet::new(INTER, pts, 1)) {
        Ok((timeline, placed)) => return (timeline, placed, bridges),
        Err(refusal) => refusal,
      };
      assert!(written < bridges.len(), "a frame at {pts}: {refusal}");
      let (bridge, named): (i64, fn(i64, i64) -> PacketRefusal) = match refusal {
        PacketRefusal::GapAfterFirstFrame { bridge, .. } => (bridge, |pts, bridge| {
          PacketRefusal::GapAfterFirstFrame { pts, bridge }
        }),
        PacketRefusal::GapAfterGap { bridge, .. } => (bridge, |pts, bridge| {
          PacketRefusal::GapAfterGap { pts, bridge }
        }),
        PacketRefusal::Vp8GapAfterRun { bridge, .. } => (bridge, |pts, bridge| {
          PacketRefusal::Vp8GapAfterRun { pts, bridge }
        }),
        other => panic!("a frame at {pts}: {other}"),
      };
      for later in pts..pts + 4 {
        assert_eq!(
          timeline.place(&Packet::new(INTER, later, 1)),
          Err(named(later, bridge))
        );
      }
      // A key frame after the gap no less, where one may be shown.
      if timeline.run == 0 {
        assert_eq!(
          timeline.place(&Packet::new(KEY, pts + 4, 1)),
          Err(named(pts + 4, bridge))
        );
      }
      timeline = timeline
        .place(&Packet::new(INTER, bridge, 1))
        .expect("a frame in step")
        .0;
      bridges[written] = Some(bridge);
    }
    unreachable!("a frame at {pts} refused past every count")
  }

  fn timeline() -> Timeline {
    Header::new(320, 240, (30, 1)).expect("a header").timeline()
  }

  /// **The first packet states the stream's parameters**, each where
  /// FFmpeg's reader takes it (`vp8_header`, `oggparsevp8.c` 54–61).
  #[test]
  fn the_first_packet_states_the_parameters() {
    let header = Header::new(0x0102, 0x0304, (30_000, 1001))
      .and_then(|header| header.with_aspect_ratio(0x05_06_07, 0x08_09_0A))
      .expect("a header");
    #[rustfmt::skip]
    let expected = [
      b'O', b'V', b'P', b'8', b'0', 1, 1, 0,
      1, 2, 3, 4,
      5, 6, 7, 8, 9, 10,
      0, 0, 0x75, 0x30, 0, 0, 0x03, 0xE9,
    ];
    assert_eq!(header.first_packet(), expected);
    assert_eq!(header.tick_rate(), TickRate::new(30_000, 1001));
  }

  /// **Parameters the packet cannot state are refused by name**: no
  /// picture, no frame rate, an aspect ratio past 24 bits.
  #[test]
  fn parameters_the_packet_cannot_state_are_refused() {
    assert_eq!(
      Header::new(0, 240, (30, 1)),
      Err(HeaderRefusal::Vp8Dimensions {
        width: 0,
        height: 240
      })
    );
    // 16 383 pixels each way, the most a VP8 frame states, are past what
    // FFmpeg takes.
    for (width, height, taken) in [
      (16_383, 15_872, true),
      (65_535, 1, true),
      (1, 65_535, true),
      (16_383, 16_383, false),
      (65_535, 65_535, false),
    ] {
      let refused = HeaderRefusal::Vp8Dimensions { width, height };
      assert_eq!(
        Header::new(width, height, (30, 1)).err(),
        (!taken).then_some(refused)
      );
    }
    assert_eq!(
      Header::new(320, 240, (30, 0)),
      Err(HeaderRefusal::Vp8FrameRate {
        numerator: 30,
        denominator: 0
      })
    );
    assert_eq!(
      Header::new(320, 240, (3_000_000_000, 100_000_000)),
      Err(HeaderRefusal::FrameRateTooLarge {
        numerator: 3_000_000_000,
        denominator: 100_000_000
      })
    );
    let header = Header::new(320, 240, (30, 1)).expect("a header");
    assert_eq!(
      header.with_aspect_ratio(1 << 24, 1),
      Err(HeaderRefusal::Vp8AspectRatio {
        numerator: 1 << 24,
        denominator: 1
      })
    );
    assert!(header.with_aspect_ratio(ASPECT_MAX, ASPECT_MAX).is_ok());
    // A numerator over nothing states no ratio; nothing over nothing
    // states none, as a numerator of zero does.
    assert_eq!(
      header.with_aspect_ratio(2, 0),
      Err(HeaderRefusal::Vp8AspectOverZero { numerator: 2 })
    );
    assert!(header.with_aspect_ratio(0, 0).is_ok());
    assert!(header.with_aspect_ratio(0, 1).is_ok());
    assert!(header.with_aspect_ratio(4, 3).is_ok());
  }

  /// **A position is the frames, the invisible count and the distance**,
  /// as FFmpeg's writer makes it of the same packets
  /// (`ogg_write_packet_internal`, `oggenc.c` 738–748): a key frame alone
  /// on its page at a distance of zero, the frame after it opening the
  /// next, an invisible frame counted at zero with the frame shown after
  /// it, and a frame after a gap sharing a page with the frame before.
  #[test]
  fn a_position_is_the_frames_the_invisible_count_and_the_distance() {
    let mut timeline = timeline();
    // The packet and its time; then the frames, the invisible count and
    // the distance its position states, and where it lies.
    type Frame = (&'static [u8], i64, u64, u64, u64, Placement);
    let frames: [Frame; 6] = [
      (KEY, 0, 1, 3, 0, Placement::Alone),
      (INTER, 1, 2, 3, 1, Placement::Opening),
      (HIDDEN, 2, 3, 0, 2, Placement::Shared),
      (INTER, 2, 3, 3, 3, Placement::Shared),
      (KEY, 3, 4, 3, 0, Placement::Alone),
      (INTER, 9, 10, 3, 1, Placement::WithPrevious),
    ];
    for (index, (data, pts, frames, invisible, distance, placement)) in
      frames.into_iter().enumerate()
    {
      let (next, placed) = timeline
        .place(&Packet::new(data, pts, 1))
        .expect("a frame in order");
      assert_eq!(
        placed.position.get(),
        frames << 32 | invisible << 30 | distance << 3,
        "frame {index}"
      );
      assert_eq!(placed.placement, placement, "frame {index}");
      // The time it states is where the last frame shown ends.
      assert_eq!(
        timeline.ticks_through(placed.position.get()),
        if data == HIDDEN { pts } else { pts + 1 },
        "frame {index}"
      );
      timeline = next;
    }
  }

  /// The positions of an alternate reference group — a key frame, an
  /// invisible frame, three frames shown, an invisible frame, a frame
  /// shown — as FFmpeg's writer states them of libavcodec's packets:
  /// each invisible frame counted with the frame shown after it.
  const GROUP: [(&[u8], u64, u64, u64); 7] = [
    (KEY, 1, 3, 0),
    (HIDDEN, 2, 0, 1),
    (INTER, 2, 3, 2),
    (INTER, 3, 3, 3),
    (INTER, 4, 3, 4),
    (HIDDEN, 5, 0, 5),
    (INTER, 5, 3, 6),
  ];

  /// **An invisible frame is counted with the frame shown after it,
  /// whatever time it states**: the times of libavcodec's libvpx wrapper
  /// — the invisible frame at the next frame's time for one tick, every
  /// frame after it for none, which a caller hands over as a duration
  /// not known, FFmpeg's zero meaning that — those of libvpx itself,
  /// those a muxer that wants times to climb has moved, and none at all,
  /// give one stream. A frame shown that states a duration of zero is
  /// refused by name.
  #[test]
  fn an_invisible_frame_is_counted_with_the_frame_shown_after_it() {
    // Each packet's presentation time and duration, by who states them.
    type Times = [(i64, Option<u64>); 7];
    let libavcodec: Times = [
      (0, Some(1)),
      (1, Some(1)),
      (1, None),
      (2, None),
      (3, None),
      (4, Some(0)),
      (4, None),
    ];
    let libvpx: Times = [
      (0, Some(1)),
      (1, Some(0)),
      (1, Some(1)),
      (2, Some(1)),
      (3, Some(1)),
      (4, Some(0)),
      (4, Some(1)),
    ];
    // The invisible frames' times are not read at all.
    let wild: Times = [
      (0, None),
      (-7, Some(0)),
      (1, None),
      (2, None),
      (3, None),
      (i64::MAX, Some(u64::MAX)),
      (4, None),
    ];
    for (name, times) in [
      ("libavcodec", libavcodec),
      ("libvpx", libvpx),
      ("wild", wild),
    ] {
      let mut timeline = timeline();
      for (index, ((data, frames, invisible, distance), (pts, duration))) in
        GROUP.into_iter().zip(times).enumerate()
      {
        let packet = match duration {
          Some(duration) => Packet::new(data, pts, duration),
          None => Packet::without_duration(data, pts),
        };
        let (next, placed) = timeline
          .place(&packet)
          .unwrap_or_else(|refusal| panic!("{name}, packet {index}: {refusal}"));
        assert_eq!(
          placed.position.get(),
          frames << 32 | invisible << 30 | distance << 3,
          "{name}, packet {index}"
        );
        // A frame never shown takes no time: it begins and ends where the
        // frame shown before it ended.
        let shown = data[0] & 0x10 != 0;
        let end = if shown { frames } else { frames - 1 } as i64;
        assert_eq!(
          (placed.start, placed.end),
          (if shown { end - 1 } else { end }, end),
          "{name}, packet {index}"
        );
        // The key frame alone, and the packet after it opening a page.
        assert_eq!(
          placed.placement,
          match index {
            0 => Placement::Alone,
            1 => Placement::Opening,
            _ => Placement::Shared,
          },
          "{name}, packet {index}"
        );
        if shown {
          assert_eq!(
            timeline.place(&Packet::new(data, pts, 0)),
            Err(PacketRefusal::FrameLastsNothing { pts }),
            "{name}, packet {index}"
          );
        }
        timeline = next;
      }
    }
    // A muxer that wants times to climb moves every packet past the one
    // before it: the frames shown are counted where it put them, and the
    // invisible ones still with the frame shown next.
    let mut timeline = self::timeline();
    let moved = [(1, 3), (2, 0), (3, 3), (4, 3), (5, 3), (6, 0), (7, 3)];
    for (index, ((data, ..), (frames, invisible))) in GROUP.into_iter().zip(moved).enumerate() {
      let (next, placed) = timeline
        .place(&Packet::new(data, index as i64, 1))
        .expect("in order");
      assert_eq!(placed.position.get() >> 30, frames << 2 | invisible);
      timeline = next;
    }
  }

  /// **A stream may open on a key frame that is never shown**: it is
  /// counted with the frame shown after it, from the time it states.
  #[test]
  fn a_stream_may_open_on_an_invisible_key_frame() {
    const HIDDEN_KEY: &[u8] = &[0x00, 0, 0];
    let (timeline, placed) = timeline()
      .place(&Packet::new(HIDDEN_KEY, 5, 0))
      .expect("an invisible key frame");
    assert_eq!(placed.position.get(), 6 << 32);
    assert_eq!((placed.start, placed.end), (5, 5));
    assert_eq!(placed.placement, Placement::Alone);
    let (_, placed) = timeline
      .place(&Packet::new(INTER, 5, 1))
      .expect("the frame shown after it");
    assert_eq!(placed.position.get(), 6 << 32 | 3 << 30 | 1 << 3);
    assert_eq!(placed.placement, Placement::Opening);
  }

  /// **A run of invisible frames is counted as FFmpeg's writer counts it,
  /// and no page ends inside it where its reader would read it late**:
  /// after frames shown, after an invisible key frame that opens the
  /// stream, and after one that opens a run, a run of one to nine —
  /// whatever times each states — is counted one past the last frame
  /// shown, 0, 1, 2 and 3 at bit 30 (`oggenc.c` 744–745) and 3 from then
  /// on, where FFmpeg's writer wraps to 0, each position above the one
  /// before it; and the frame shown after it at its own time. FFmpeg's
  /// reader takes a tick from a page that ends on a count of zero, and
  /// from no other (`vp8_gptopts`): every frame after a run's second or
  /// later ends on its page. A key frame there — or an invisible one
  /// after any invisible frame — is refused by name, as is a frame after
  /// a gap right after a frame shown that ends on a run's page.
  #[test]
  fn a_run_of_invisible_frames_is_counted_as_ffmpegs_writer_counts_it() {
    const HIDDEN_KEY: &[u8] = &[0x00, 0, 0];
    // The frames a run follows, the frames shown among them, and the
    // run's frames among them.
    let leads: [(&[&[u8]], u64, u64); 3] = [
      (&[KEY, INTER], 2, 0),
      (&[HIDDEN_KEY], 0, 1),
      (&[KEY, INTER, HIDDEN_KEY], 2, 1),
    ];
    for (lead, shown, opened) in leads {
      for run in opened.max(1)..=9 {
        let at = shown as i64;
        let mut timeline = timeline();
        let mut pts = 0;
        for data in lead {
          timeline = timeline
            .place(&Packet::new(data, pts, 1))
            .expect("a frame in order")
            .0;
          pts += i64::from(data[0] >> 4 & 1);
        }
        assert_eq!(pts, at);
        let mut below = 0;
        for nth in opened..run {
          // The run's frame after `nth` of it, and the place the one
          // before it leaves it.
          let placement = match nth {
            0 => Placement::Shared,
            // After the invisible key frame.
            1 if opened == 1 => Placement::Opening,
            1 => Placement::Shared,
            _ => Placement::WithPrevious,
          };
          for packet in [
            Packet::new(HIDDEN, at, 1),
            Packet::new(HIDDEN, at, 0),
            Packet::without_duration(HIDDEN, at + 7),
          ] {
            let (_, placed) = timeline
              .place(&packet)
              .unwrap_or_else(|refusal| panic!("after {lead:?}, {nth}: {refusal}"));
            assert_eq!(placed.position.get() >> 30, (shown + 1) << 2 | nth.min(3));
            assert!(placed.position.get() > below, "after {lead:?}, {nth}");
            assert_eq!(placed.placement, placement, "after {lead:?}, {nth}");
            // The time FFmpeg's reader takes of a page that ends on it:
            // the end of the frame shown before it — or, where no page
            // ends on it, the end of the frame shown after it.
            assert_eq!(
              timeline.ticks_through(placed.position.get()),
              at + i64::from(nth != 0)
            );
          }
          let placed;
          (timeline, placed) = timeline
            .place(&Packet::new(HIDDEN, at, 0))
            .expect("an invisible frame");
          below = placed.position.get();
          assert_eq!(timeline.ends_unended(), nth != 0);
          assert_eq!(
            timeline.place(&Packet::new(HIDDEN_KEY, at, 0)),
            Err(PacketRefusal::Vp8KeyInRun { pts: at })
          );
          // A key frame shown has its page to itself: after the run's
          // first, which a page may end on, and not after the others.
          let key = timeline.place(&Packet::new(KEY, at, 1));
          if nth == 0 {
            assert_eq!(
              key.map(|(_, placed)| placed.placement),
              Ok(Placement::Alone)
            );
          } else {
            assert_eq!(key, Err(PacketRefusal::Vp8KeyInRun { pts: at }));
          }
        }
        // The frame shown after the run, on the page of the run's last
        // where that one is its second or later; and a frame after a gap
        // after it is refused there, as it cannot begin its page.
        let (after, placed) = timeline
          .place(&Packet::new(INTER, at, 1))
          .expect("the frame shown after the run");
        assert_eq!(placed.position.get() >> 30, (shown + 1) << 2 | 3);
        assert!(placed.position.get() > below);
        assert_eq!((placed.start, placed.end), (at, at + 1));
        let joins = run > 1;
        assert_eq!(placed.placement == Placement::WithPrevious, joins);
        // The stream's invisible key frame at zero ends a page FFmpeg's
        // reader takes for a time of zero, and a frame after a gap after
        // the frame that begins the page after it is refused (see
        // `what_the_field_cannot_state_is_refused`) — but after one that
        // ends on the page of the frame before it, of which no page ends
        // before.
        let zero = |frames: u64| opened == 1 && shown == 0 && run <= frames;
        // Refused, a frame at the tick each refusal names, written first,
        // has it taken: of a frame there after a page read as zero, or
        // shown after a run's second frame or later, at the second.
        let (_, placed, bridges) = bridged(after, at + 5);
        assert_eq!(placed.placement, Placement::WithPrevious);
        assert_eq!(
          bridges,
          if joins || zero(1) {
            [Some(at + 1), None]
          } else {
            [None; 2]
          }
        );
        let (_, placed, bridges) = bridged(timeline, at + 5);
        assert_eq!(placed.placement, Placement::WithPrevious);
        assert_eq!(
          bridges,
          if zero(2) || run > 2 {
            [Some(at), Some(at + 1)]
          } else {
            [None; 2]
          }
        );
        let gap = after.place(&Packet::new(INTER, at + 5, 1));
        if joins {
          assert_eq!(
            gap,
            Err(PacketRefusal::Vp8GapAfterRun {
              pts: at + 5,
              bridge: at + 1
            })
          );
        } else if zero(1) {
          assert_eq!(
            gap,
            Err(PacketRefusal::GapAfterFirstFrame {
              pts: at + 5,
              bridge: at + 1
            })
          );
        } else {
          assert_eq!(
            gap.map(|(_, placed)| placed.placement),
            Ok(Placement::WithPrevious)
          );
        }
        // A frame after a gap right after a run of two ends on the page
        // of the second, which is read where the last frame shown ends.
        // The third of a longer run would be read past the gap.
        let gap = timeline.place(&Packet::new(INTER, at + 5, 1));
        if run > 2 {
          assert_eq!(
            gap,
            Err(PacketRefusal::Vp8GapAfterRun {
              pts: at + 5,
              bridge: at
            })
          );
        } else if zero(2) {
          assert_eq!(
            gap,
            Err(PacketRefusal::GapAfterFirstFrame {
              pts: at + 5,
              bridge: at
            })
          );
        } else {
          assert_eq!(
            gap.map(|(_, placed)| placed.placement),
            Ok(Placement::WithPrevious)
          );
        }
      }
    }
  }

  /// **What the field cannot state is refused by name**: a packet of no
  /// frame's tag — of two bytes, or of a version past 3 — a stream opening
  /// on a frame that is not a key frame, a frame that ends before the
  /// stream's zero or past 32 bits, and a shown frame that ends before the
  /// frame shown before it, or where it did.
  #[test]
  fn what_the_field_cannot_state_is_refused() {
    let fresh = timeline();
    for packet in [&[][..], &[0x10, 0], &[0x18, 0, 0], &[0x1E, 0, 0]] {
      assert_eq!(
        fresh.place(&Packet::new(packet, 0, 1)),
        Err(PacketRefusal::Vp8NotAFrame)
      );
    }
    assert!(fresh.place(&Packet::new(&[0x16, 0, 0], 0, 1)).is_ok());
    assert_eq!(
      fresh.place(&Packet::new(INTER, 0, 1)),
      Err(PacketRefusal::StartsOnInterFrame)
    );
    assert_eq!(
      fresh.place(&Packet::new(KEY, -2, 1)),
      Err(PacketRefusal::Unrepresentable {
        pts: -2,
        duration: 1
      })
    );
    assert_eq!(
      fresh.place(&Packet::new(KEY, (1 << 32) - 1, 1)),
      Err(PacketRefusal::Vp8FrameCount { end: 1 << 32 })
    );
    assert_eq!(
      fresh.place(&Packet::new(KEY, i64::MAX, 1)),
      Err(PacketRefusal::Vp8FrameCount { end: i64::MAX })
    );
    assert_eq!(
      fresh.place(&Packet::new(KEY, 0, u64::MAX)),
      Err(PacketRefusal::Unrepresentable {
        pts: 0,
        duration: u64::MAX
      })
    );
    // The last count a reader's signed field holds, and one past it.
    assert!(fresh.place(&Packet::new(KEY, (1 << 31) - 2, 1)).is_ok());
    assert_eq!(
      fresh.place(&Packet::new(KEY, (1 << 31) - 1, 1)),
      Err(PacketRefusal::Vp8FrameCount { end: 1 << 31 })
    );
    let (timeline, _) = fresh.place(&Packet::new(KEY, 4, 1)).expect("a key");
    assert_eq!(
      timeline.place(&Packet::new(INTER, 3, 1)),
      Err(PacketRefusal::TimeWentBack {
        last: 4,
        offered: 3
      })
    );
    // A second shown frame at one time is one frame counted twice,
    // whatever it is.
    for data in [INTER, KEY] {
      assert_eq!(
        timeline.place(&Packet::new(data, 4, 1)),
        Err(PacketRefusal::FrameRepeated { pts: 4 })
      );
    }
    // An invisible frame at that time is no frame of the count's, and
    // the frame shown after it is the next.
    let (timeline, _) = timeline
      .place(&Packet::new(HIDDEN, 4, 1))
      .expect("an invisible frame");
    assert_eq!(
      timeline.place(&Packet::without_duration(INTER, 4)),
      Err(PacketRefusal::FrameRepeated { pts: 4 })
    );
    assert!(timeline.place(&Packet::without_duration(INTER, 5)).is_ok());
    // A stream that opens on an invisible key frame is counted from the
    // time it states: the frame shown after it is held there.
    let (opened, _) = fresh
      .place(&Packet::new(&[0x00, 0, 0], 6, 0))
      .expect("an invisible key frame");
    assert_eq!(
      opened.place(&Packet::new(INTER, 5, 1)),
      Err(PacketRefusal::TimeWentBack {
        last: 6,
        offered: 5
      })
    );
    assert_eq!(
      opened.place(&Packet::new(INTER, 7, 1)),
      Err(PacketRefusal::GapAfterFirstFrame { pts: 7, bridge: 6 })
    );
    let (_, placed) = opened
      .place(&Packet::new(INTER, 6, 1))
      .expect("the frame shown after it");
    assert_eq!(placed.position.get() >> 30, 7 << 2 | 3);
    // A page FFmpeg's reader takes for a time of zero — a frame shown at
    // -1, or an invisible one the stream opens on at zero — has the page
    // after it timed back from its own position: a gap right after its
    // first frame is refused, as one after the stream's first is.
    for lead in [
      [(KEY, -1), (INTER, 0)],
      [(&[0x00, 0, 0][..], 0), (INTER, 0)],
    ] {
      let mut timeline = self::timeline();
      for (data, pts) in lead {
        timeline = timeline
          .place(&Packet::new(data, pts, 1))
          .expect("in order")
          .0;
      }
      assert_eq!(
        timeline.place(&Packet::new(INTER, 4, 1)),
        Err(PacketRefusal::GapAfterFirstFrame { pts: 4, bridge: 1 })
      );
      let (_, placed, bridges) = bridged(timeline, 4);
      assert_eq!(
        (placed.placement, bridges),
        (Placement::WithPrevious, [Some(1), None])
      );
    }
    // A frame shown at -1 opens a stream on a page read as zero: a frame
    // after a gap after it is refused twice — after it, and after the
    // frame at the tick it names — and taken after the frame at the next.
    let (timeline, _) = self::timeline()
      .place(&Packet::new(KEY, -1, 1))
      .expect("the first");
    let (_, placed, bridges) = bridged(timeline, 4);
    assert_eq!(
      (placed.placement, bridges),
      (Placement::WithPrevious, [Some(0), Some(1)])
    );
    // A frame after a gap right after another is taken after a frame at
    // the tick after that one.
    let mut timeline = self::timeline();
    for (data, pts) in [(KEY, 0), (INTER, 1), (INTER, 5)] {
      timeline = timeline
        .place(&Packet::new(data, pts, 1))
        .expect("in order")
        .0;
    }
    assert_eq!(
      timeline.place(&Packet::new(INTER, 9, 1)),
      Err(PacketRefusal::GapAfterGap { pts: 9, bridge: 6 })
    );
    let (_, placed, bridges) = bridged(timeline, 9);
    assert_eq!(
      (placed.placement, bridges),
      (Placement::WithPrevious, [Some(6), None])
    );
  }
}
