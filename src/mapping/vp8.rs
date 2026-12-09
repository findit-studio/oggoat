//! VP8 in Ogg (the Ogg VP8 mapping, as libogg's and FFmpeg's readers and
//! writers have it: `oggparsevp8.c`, and `ogg_build_vp8_headers`,
//! `oggenc.c` 415–462 in FFmpeg 9.0.1).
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
//! packet's end, at the stream's frame rate. At bit 30, two bits that
//! count invisible frames: 3 on a frame that is shown, and on an
//! invisible one — an alternate reference a decoder keeps and never
//! shows — a count from 0 that starts over after a shown frame, and
//! counts three at most. At bit 3,
//! 27 bits of the frames since the last key frame, zero on a key frame
//! itself. Whether a frame is a key frame and whether it is shown are the
//! packet's own word, its first byte's bits 0 and 4 (RFC 6386, section
//! 9.1).
//!
//! What the field cannot state is refused by name: an empty packet
//! ([`PacketRefusal::Vp8Empty`]), a stream that opens on a frame that is
//! not a key frame ([`PacketRefusal::StartsOnInterFrame`]), a fourth
//! invisible frame in a row, which FFmpeg's writer marks as one shown
//! ([`PacketRefusal::Vp8InvisibleRun`]), a frame past
//! the 32 bits the frames are counted in
//! ([`PacketRefusal::Vp8FrameCount`]) or the 27 the distance is
//! ([`PacketRefusal::KeyFrameDistance`]).
//!
//! # The page
//!
//! A key frame has its page to itself, and so has a frame that ends more
//! than a tick after the one before it, as Theora's do
//! ([`super::theora`]).

use super::{HeaderRefusal, Packet, PacketRefusal, Placed, TickRate};
use crate::page::{GranulePosition, Placement};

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
    Timeline { last: None }
  }
}

/// The position rule: see [the module](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
  /// The last frame's position.
  last: Option<u64>,
}

impl Timeline {
  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let &[first, ..] = packet.data() else {
      return Err(PacketRefusal::Vp8Empty);
    };
    let key = first & 1 == 0;
    let shown = first & 0x10 != 0;
    let end = packet.end().ok_or(PacketRefusal::Unrepresentable {
      pts: packet.pts(),
      duration: packet.duration(),
    })?;
    let Ok(frames) = u32::try_from(end) else {
      return Err(if end < 0 {
        PacketRefusal::Unrepresentable {
          pts: packet.pts(),
          duration: packet.duration(),
        }
      } else {
        PacketRefusal::Vp8FrameCount { end }
      });
    };
    let frames = u64::from(frames);
    let (invisible, distance, alone) = match self.last {
      None if !key => return Err(PacketRefusal::StartsOnInterFrame),
      None => (if shown { 3 } else { 0 }, 0, true),
      Some(last) => {
        let before = last >> 32;
        if frames < before {
          return Err(PacketRefusal::TimeWentBack {
            last: before as i64,
            offered: end,
          });
        }
        let invisible = match last >> 30 & 3 {
          _ if shown => 3,
          // The frame before was shown: the count starts over.
          3 => 0,
          // A fourth in a row would read as a frame shown.
          2 => return Err(PacketRefusal::Vp8InvisibleRun),
          count => count + 1,
        };
        let distance = if key {
          0
        } else {
          (last >> 3 & DISTANCE_MAX) + 1
        };
        if distance > DISTANCE_MAX {
          return Err(PacketRefusal::KeyFrameDistance {
            frames: distance,
            most: DISTANCE_MAX,
          });
        }
        (invisible, distance, key || frames > before + 1)
      }
    };
    let position = frames << 32 | invisible << 30 | distance << 3;
    if self.last.is_some_and(|last| position <= last) {
      return Err(PacketRefusal::FrameRepeated { end });
    }
    // The frames are within 32 bits, so the field's sign bit is clear
    // below 2³¹ of them, and past it no reader's signed field holds it.
    let position = GranulePosition::new(position).ok_or(PacketRefusal::Vp8FrameCount { end })?;
    Ok((
      Self {
        last: Some(position.get()),
      },
      Placed {
        position,
        placement: if alone {
          Placement::Alone
        } else {
          Placement::Shared
        },
        end,
      },
    ))
  }
}

#[cfg(all(test, feature = "alloc"))]
mod tests {
  use super::*;

  /// A shown key frame, a shown inter frame, and an invisible one.
  const KEY: &[u8] = &[0x10, 0, 0];
  const INTER: &[u8] = &[0x11, 0, 0];
  const HIDDEN: &[u8] = &[0x01, 0, 0];

  fn timeline() -> Timeline {
    Header::new(320, 240, (30, 1)).expect("a header").timeline()
  }

  /// **The first packet states the stream's parameters**, each where
  /// FFmpeg's reader takes it (`vp8_header`, `oggparsevp8.c` 54–62).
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
  /// (`ogg_write_packet_internal`, `oggenc.c` 714–726): a key frame alone
  /// on its page at a distance of zero, an invisible frame counted from
  /// zero at the time of the frame shown after it.
  #[test]
  fn a_position_is_the_frames_the_invisible_count_and_the_distance() {
    let mut timeline = timeline();
    // The packet and its time; then the frames, the invisible count and
    // the distance its position states, and where it lies.
    type Frame = (&'static [u8], i64, u64, u64, u64, Placement);
    let frames: [Frame; 6] = [
      (KEY, 0, 1, 3, 0, Placement::Alone),
      (INTER, 1, 2, 3, 1, Placement::Shared),
      (HIDDEN, 2, 3, 0, 2, Placement::Shared),
      (INTER, 2, 3, 3, 3, Placement::Shared),
      (KEY, 3, 4, 3, 0, Placement::Alone),
      (INTER, 9, 10, 3, 1, Placement::Alone),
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
      timeline = next;
    }
  }

  /// **Invisible frames in a row count up to three, and a fourth is
  /// refused by name**: the two bits' last value says a frame is shown.
  /// A shown frame starts the count over.
  #[test]
  fn invisible_frames_count_up_to_three() {
    let (mut timeline, _) = timeline().place(&Packet::new(KEY, 0, 1)).expect("a key");
    for round in 0..2 {
      for expected in [0u64, 1, 2] {
        let (next, placed) = timeline
          .place(&Packet::new(HIDDEN, 1 + round, 1))
          .expect("an invisible frame");
        assert_eq!(placed.position.get() >> 30 & 3, expected);
        timeline = next;
      }
      assert_eq!(
        timeline.place(&Packet::new(HIDDEN, 1 + round, 1)),
        Err(PacketRefusal::Vp8InvisibleRun)
      );
      timeline = timeline
        .place(&Packet::new(INTER, 1 + round, 1))
        .expect("a shown frame")
        .0;
    }
  }

  /// **What the field cannot state is refused by name**: an empty packet,
  /// a stream opening on a frame that is not a key frame, a frame that
  /// ends before the stream's zero, before the last one or past 32 bits,
  /// and a shown frame that ends where the shown frame before it did.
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
      fresh.place(&Packet::new(KEY, 1 << 32, 0)),
      Err(PacketRefusal::Vp8FrameCount { end: 1 << 32 })
    );
    let (timeline, _) = fresh.place(&Packet::new(KEY, 4, 1)).expect("a key");
    assert_eq!(
      timeline.place(&Packet::new(INTER, 3, 1)),
      Err(PacketRefusal::TimeWentBack {
        last: 5,
        offered: 4
      })
    );
    // A second shown frame at one time: the distance moves the position
    // forward, so it is written, as FFmpeg writes it.
    assert!(timeline.place(&Packet::new(INTER, 4, 1)).is_ok());
    // A key frame at the same time is a position that does not move.
    assert_eq!(
      timeline.place(&Packet::new(KEY, 4, 1)),
      Err(PacketRefusal::FrameRepeated { end: 5 })
    );
  }
}
