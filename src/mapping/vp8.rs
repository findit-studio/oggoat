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
//! invisible frames: 3 on a frame that is shown, and 0 on one that is
//! not — an alternate reference a decoder keeps and never shows — on
//! every such frame, the second of a run of them too. FFmpeg's writer
//! counts a run there, 0, 1, 2 (`ogg_write_packet_internal`, `oggenc.c`
//! 739–748), but its reader takes a tick from the count of a page that
//! ends on a zero there, and from no other (`vp8_gptopts`,
//! `oggparsevp8.c` 79–99): a page that ended on the second of a run would
//! be read a tick late, and one that ends on any invisible frame written
//! here is read right. At bit 3, 27 bits of the frames since the last key
//! frame, zero on a key frame itself — so that a run of invisible frames,
//! of one count above bit 32 and one at bit 30, still climbs. Whether a
//! frame is a key frame and whether it is shown are the packet's own
//! word, its first byte's bits 0 and 4 (RFC 6386, section 9.1).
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
//! What the field cannot state is refused by name: an empty packet
//! ([`PacketRefusal::Vp8Empty`]), a stream that opens on a frame that is
//! not a key frame ([`PacketRefusal::StartsOnInterFrame`]), a frame past
//! the 32 bits the frames are counted in
//! ([`PacketRefusal::Vp8FrameCount`]) or the 27 the distance is
//! ([`PacketRefusal::KeyFrameDistance`]), and an invisible key frame
//! right after another invisible frame, whose position — the same frames,
//! the same zero at bit 30, and a distance of zero — would not climb
//! ([`PacketRefusal::Vp8InvisibleKeyInRun`]).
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
//! `oggparsevp8.c` 101–137), and takes a tick from the position of a page
//! that ends on one (see [the position](self#the-position)); no page of
//! frames is the last, which it would time forward, an invisible frame
//! a frame long. So each frame is read at its time, a run's frames and
//! the frame shown after the run among them, wherever the pages fall —
//! as `vp8_with_invisible_frames_reads_back_by_every_reader` and
//! `video_is_read_at_the_times_offered` hold of libvpx's runs of one and
//! of runs of two and three made from them.
//!
//! One more frame cannot be read at its time: a frame shown after a gap,
//! right after a page whose position the reader takes for a time of zero
//! — that of a stream that opens on an invisible key frame at zero, or
//! whose first frame shown is presented before zero. The reader times
//! the page after it back from its own position, as it does the
//! stream's first, and the frame would be read a tick after the one
//! before it ([`PacketRefusal::GapAfterFirstFrame`]). And a frame after a
//! gap ends on the page the frame before it ends on, as Theora's does:
//! one longer than that page holds beside it is refused by name
//! ([`PacketRefusal::GapFrameTooLarge`], [`super::GAP_FRAME_BYTES_MAX`]).

use super::{
  Before, HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, end_of, frame_placement,
};
use crate::page::GranulePosition;

/// The comment header's prefix: the mapping's signature, a packet type of
/// two, and the byte FFmpeg's reader holds it to.
pub const COMMENT_PREFIX: &[u8; 7] = b"OVP80\x02\x20";

/// The bytes of the mapping's first packet.
pub const FIRST_PACKET_BYTES: usize = 26;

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
  /// one).
  pub fn new(width: u16, height: u16, frame_rate: (u32, u32)) -> Result<Self, HeaderRefusal> {
    if width == 0 || height == 0 {
      return Err(HeaderRefusal::Vp8Dimensions { width, height });
    }
    let (numerator, denominator) = frame_rate;
    if numerator == 0 || denominator == 0 {
      return Err(HeaderRefusal::Vp8FrameRate {
        numerator,
        denominator,
      });
    }
    Ok(Self {
      width,
      height,
      aspect: (0, 1),
      frame_rate,
    })
  }

  /// The pixel aspect ratio, each term within 24 bits. A numerator of
  /// zero states none, as FFmpeg writes a stream whose ratio it does not
  /// know.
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
}

impl Timeline {
  /// The time a page's position states, in ticks, as FFmpeg's reader
  /// takes it (`vp8_gptopts`): the frames it counts, a tick off where its
  /// invisible count is zero — through the end of the last frame shown.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) const fn ticks_through(&self, position: u64) -> i64 {
    (position >> 32) as i64 - (position >> 30 & 3 == 0) as i64
  }

  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let &[first, ..] = packet.data() else {
      return Err(PacketRefusal::Vp8Empty);
    };
    let key = first & 1 == 0;
    let shown = first & 0x10 != 0;
    if self.last.is_none() && !key {
      return Err(PacketRefusal::StartsOnInterFrame);
    }
    let pts = packet.pts();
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
    // Three on a frame shown, and zero on every invisible one: the
    // reader takes a tick from the count of a page that ends on a frame
    // of zero, and from no other (`vp8_gptopts`).
    let invisible = if shown { 3 } else { 0 };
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
    let position = u64::from(frames) << 32 | invisible << 30 | distance << 3;
    // A position climbs: a frame shown is counted past the last one
    // shown, an invisible frame one past it, a frame shown after it with
    // three where the invisible one has zero, and a second invisible
    // frame a frame further from its key frame — unless it is a key
    // frame itself, at a distance of zero.
    if self.last.is_some_and(|(last, _)| position <= last) {
      return Err(PacketRefusal::Vp8InvisibleKeyInRun { pts });
    }
    // The frames are within 32 bits, so the field's sign bit is clear
    // below 2³¹ of them, and past it no reader's signed field holds it.
    let position = GranulePosition::new(position).ok_or(PacketRefusal::Vp8FrameCount {
      end: i64::from(frames),
    })?;
    let placement = frame_placement(
      self.last.map(|(_, before)| before),
      key,
      gap,
      pts,
      packet.data().len(),
    )?;
    Ok((
      Self {
        last: Some((
          position.get(),
          Before {
            // FFmpeg's reader times the first packet of a page from the
            // page before — unless that page states a time of zero, which
            // it takes for none, and times the page back from its own
            // position, as it does the stream's first.
            first: self.last.is_none_or(|(last, _)| reads_zero(last)),
            gap,
            key,
          },
        )),
        shown: if shown { Some(pts) } else { self.shown },
        through: if shown {
          frames
        } else {
          // One past the frames through the last frame shown.
          frames - 1
        },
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
    assert_eq!(
      Header::new(320, 240, (30, 0)),
      Err(HeaderRefusal::Vp8FrameRate {
        numerator: 30,
        denominator: 0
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

  /// **A run of invisible frames is counted at zero each, and the frame
  /// shown after it at its own time**: after frames shown, after an
  /// invisible key frame that opens the stream, after one in its middle,
  /// a run of one, two or three — whatever times each states — is counted
  /// one past the last frame shown with a run count of zero, which
  /// FFmpeg's reader takes a tick from wherever a page ends on one
  /// (`vp8_gptopts`), and the frame shown after the run is counted at its
  /// own time. An invisible key frame in the run's middle is refused by
  /// name: its position would not climb.
  #[test]
  fn a_run_of_invisible_frames_is_counted_at_zero_each() {
    const HIDDEN_KEY: &[u8] = &[0x00, 0, 0];
    // The frames a run follows, and the frames shown among them.
    let leads: [(&[&[u8]], u64); 3] = [
      (&[KEY, INTER], 2),
      (&[HIDDEN_KEY], 0),
      (&[KEY, INTER, HIDDEN_KEY], 2),
    ];
    for (lead, shown) in leads {
      for run in 1..=3 {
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
        for nth in 0..run {
          for packet in [
            Packet::new(HIDDEN, at, 1),
            Packet::new(HIDDEN, at, 0),
            Packet::without_duration(HIDDEN, at + 7),
          ] {
            let (_, placed) = timeline
              .place(&packet)
              .unwrap_or_else(|refusal| panic!("after {lead:?}, {nth}: {refusal}"));
            assert_eq!(placed.position.get() >> 30, (shown + 1) << 2);
          }
          timeline = timeline
            .place(&Packet::new(HIDDEN, at, 0))
            .expect("an invisible frame")
            .0;
          assert_eq!(
            timeline.place(&Packet::new(HIDDEN_KEY, at, 0)),
            Err(PacketRefusal::Vp8InvisibleKeyInRun { pts: at })
          );
        }
        let (_, placed) = timeline
          .place(&Packet::new(INTER, at, 1))
          .expect("the frame shown after the run");
        assert_eq!(placed.position.get() >> 30, (shown + 1) << 2 | 3);
        assert_eq!((placed.start, placed.end), (at, at + 1));
      }
    }
  }

  /// **What the field cannot state is refused by name**: an empty packet,
  /// a stream opening on a frame that is not a key frame, a frame that
  /// ends before the stream's zero or past 32 bits, and a shown frame
  /// that ends before the frame shown before it, or where it did.
  #[test]
  fn what_the_field_cannot_state_is_refused() {
    let fresh = timeline();
    assert_eq!(
      fresh.place(&Packet::new(&[], 0, 1)),
      Err(PacketRefusal::Vp8Empty)
    );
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
      Err(PacketRefusal::GapAfterFirstFrame { pts: 7 })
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
        Err(PacketRefusal::GapAfterFirstFrame { pts: 4 })
      );
      let (timeline, _) = timeline.place(&Packet::new(INTER, 1, 1)).expect("the next");
      let (_, placed) = timeline.place(&Packet::new(INTER, 4, 1)).expect("a gap");
      assert_eq!(placed.placement, Placement::WithPrevious);
    }
  }
}
