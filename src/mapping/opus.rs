//! Opus in Ogg (RFC 7845).
//!
//! # The headers
//!
//! Two. The identification header, `OpusHead`, is what an encoder hands
//! over as its extradata ([`Head::parse`]), written as it is and alone on
//! the stream's first page. The comment header is `OpusTags` and the
//! comment, with no framing bit, from the second page, ending its page
//! (section 3). Both pages state a position of zero (section 4).
//!
//! # The position
//!
//! A page's position counts samples at 48 kHz through the end of the last
//! packet it completes, the samples a player skips at the start among
//! them — the header's pre-skip (sections 4 and 4.2). So a packet that
//! ends at `t` ticks of the stream's clock, which is 48 kHz and starts at
//! the first sample played, ends at the position `t` and the pre-skip:
//! an encoder's first packet, presented at the negative of the pre-skip,
//! ends at the samples it holds.
//!
//! The standard leaves a muxer no freedom over the positions after the
//! first: each grows by the samples of the packets completed, which a
//! packet's own first bytes state, and by nothing else (section 4). So
//! the [`Timeline`] reads each packet's duration from the packet
//! ([`packet_samples`]) and holds the caller's times to it:
//!
//! - the **first** packet ends where its times say, at the samples it
//!   holds or later (section 4.5: a stream cropped at its start, or
//!   joined late);
//! - a **later** packet ends at the position before it and its samples;
//!   times that end later than that are a gap, refused by name
//!   ([`PacketRefusal::OpusGap`]);
//! - a packet whose times end **earlier** than its samples do is one cut
//!   short: its position is the one its times state, and the stream ends
//!   with it (section 4.4) — a packet after it is refused by name
//!   ([`PacketRefusal::OpusAfterCut`]).

use super::{HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, position};
use crate::page::Placement;

/// The comment header's prefix.
pub const TAGS_PREFIX: &[u8; 8] = b"OpusTags";

/// The stream's clock: 48 kHz, whatever rate the encoder was fed
/// (RFC 7845, section 4).
pub const TICK_RATE: TickRate = TickRate::new(48_000, 1);

/// The most samples a packet holds: 120 ms (RFC 6716, section 3.2.5).
pub const PACKET_SAMPLES_MAX: u32 = 5760;

/// The bytes of an `OpusHead` of mapping family 0.
const HEAD_BYTES: usize = 19;

/// An identification header: an encoder's extradata, judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head<'a> {
  bytes: &'a [u8],
}

impl<'a> Head<'a> {
  /// The `OpusHead` an encoder handed over, as FFmpeg's hand it: the
  /// packet itself. Refused by name where a reader of RFC 7845 would not
  /// open the stream (section 5.1).
  pub fn parse(extradata: &'a [u8]) -> Result<Self, HeaderRefusal> {
    if extradata.len() < HEAD_BYTES {
      return Err(HeaderRefusal::OpusHeadTooShort {
        bytes: extradata.len(),
        needed: HEAD_BYTES,
      });
    }
    if &extradata[..8] != b"OpusHead" {
      return Err(HeaderRefusal::OpusHeadSignature);
    }
    let version = extradata[8];
    if version >> 4 != 0 {
      return Err(HeaderRefusal::OpusHeadVersion { version });
    }
    let channels = usize::from(extradata[9]);
    let family = extradata[18];
    if channels == 0 {
      return Err(HeaderRefusal::OpusChannelMapping);
    }
    if family == 0 {
      if channels > 2 {
        return Err(HeaderRefusal::OpusChannelMapping);
      }
    } else {
      let needed = HEAD_BYTES + 2 + channels;
      if extradata.len() < needed {
        return Err(HeaderRefusal::OpusHeadTooShort {
          bytes: extradata.len(),
          needed,
        });
      }
      let (streams, coupled) = (usize::from(extradata[19]), usize::from(extradata[20]));
      let mapped = streams + coupled;
      if (family == 1 && channels > 8)
        || streams == 0
        || coupled > streams
        || mapped > 255
        || extradata[21..needed]
          .iter()
          .any(|&index| index != 255 && usize::from(index) >= mapped)
      {
        return Err(HeaderRefusal::OpusChannelMapping);
      }
    }
    Ok(Self { bytes: extradata })
  }

  /// The header packet.
  pub const fn packet(&self) -> &'a [u8] {
    self.bytes
  }

  /// The channels.
  pub const fn channels(&self) -> u8 {
    self.bytes[9]
  }

  /// The pre-skip: the samples at 48 kHz a player drops at the start.
  pub const fn pre_skip(&self) -> u16 {
    u16::from_le_bytes([self.bytes[10], self.bytes[11]])
  }

  /// The timeline of the stream this header opens.
  pub const fn timeline(&self) -> Timeline {
    Timeline {
      pre_skip: self.pre_skip(),
      last: None,
      cut: false,
    }
  }
}

/// The samples at 48 kHz a packet holds, as its first bytes state them:
/// the frame size of its configuration, by the count of its frames
/// (RFC 6716, section 3.1 and 3.2). `None` of a packet no decoder takes:
/// an empty one, one whose count byte is missing or zero, one past 120 ms.
///
/// An Ogg packet of several Opus streams opens with the first stream's
/// packet, which every other matches in duration (RFC 7845, section 3).
pub const fn packet_samples(packet: &[u8]) -> Option<u32> {
  let [toc, ..] = *packet else {
    return None;
  };
  let config = toc >> 3;
  let frame = match config {
    // SILK: 10, 20, 40 and 60 ms.
    0..=11 => [480, 960, 1920, 2880][(config & 3) as usize],
    // Hybrid: 10 and 20 ms.
    12..=15 => [480, 960][(config & 1) as usize],
    // CELT: 2.5, 5, 10 and 20 ms.
    _ => [120, 240, 480, 960][(config & 3) as usize],
  };
  let frames = match toc & 3 {
    0 => 1,
    1 | 2 => 2,
    _ => match packet {
      [_, count, ..] => (*count & 0x3F) as u32,
      _ => return None,
    },
  };
  let samples = frame * frames;
  if frames == 0 || samples > PACKET_SAMPLES_MAX {
    None
  } else {
    Some(samples)
  }
}

/// The position rule: see [the module](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
  pre_skip: u16,
  /// The position the last packet ended at.
  last: Option<u64>,
  /// Whether the last packet was cut short.
  cut: bool,
}

impl Timeline {
  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let samples = u64::from(packet_samples(packet.data()).ok_or(PacketRefusal::OpusPacket)?);
    if self.cut {
      return Err(PacketRefusal::OpusAfterCut);
    }
    let (stated, end) = position(packet, u64::from(self.pre_skip))?;
    let mut next = *self;
    match self.last {
      // The first packet ends where its times say; before its own
      // samples do, it is a stream of one packet, cut short.
      None => next.cut = stated.get() < samples,
      Some(last) => {
        // The sum is within 64 bits: a position is within 63.
        let expected = last + samples;
        if stated.get() > expected {
          return Err(PacketRefusal::OpusGap {
            expected,
            offered: stated.get(),
          });
        }
        if stated.get() < last {
          return Err(PacketRefusal::TimeWentBack {
            last: end + (last - stated.get()) as i64,
            offered: end,
          });
        }
        next.cut = stated.get() < expected;
      }
    }
    next.last = Some(stated.get());
    Ok((
      next,
      Placed {
        position: stated,
        placement: Placement::Shared,
        end,
      },
    ))
  }
}

#[cfg(all(test, feature = "alloc"))]
mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// An `OpusHead` of `channels` channels under mapping family `family`,
  /// its table one stream a channel.
  fn head(channels: u8, family: u8, pre_skip: u16) -> Vec<u8> {
    let mut head = vec![0; HEAD_BYTES];
    head[..8].copy_from_slice(b"OpusHead");
    head[8] = 1;
    head[9] = channels;
    head[10..12].copy_from_slice(&pre_skip.to_le_bytes());
    head[12..16].copy_from_slice(&48_000u32.to_le_bytes());
    head[18] = family;
    if family != 0 {
      head.push(channels);
      head.push(0);
      head.extend(0..channels);
    }
    head
  }

  /// A packet of one 20 ms CELT frame: 960 samples.
  const FRAME_20: &[u8] = &[0xF8, 0xFF, 0xFE];

  /// **A packet's first bytes state its samples**: the frame size of each
  /// of the 32 configurations, by one frame, two, or the count its second
  /// byte states.
  #[test]
  fn a_packets_first_bytes_state_its_samples() {
    let sizes = [
      480, 960, 1920, 2880, 480, 960, 1920, 2880, 480, 960, 1920, 2880, 480, 960, 480, 960, 120,
      240, 480, 960, 120, 240, 480, 960, 120, 240, 480, 960, 120, 240, 480, 960,
    ];
    for (config, &size) in sizes.iter().enumerate() {
      let toc = (config as u8) << 3;
      assert_eq!(packet_samples(&[toc]), Some(size), "config {config}");
      for code in [1, 2] {
        let expected = (size * 2 <= PACKET_SAMPLES_MAX).then_some(size * 2);
        assert_eq!(packet_samples(&[toc | code]), expected, "config {config}");
      }
      for count in [1u8, 2, 6, 48, 49] {
        let samples = size * u32::from(count);
        let expected = (samples <= PACKET_SAMPLES_MAX).then_some(samples);
        // The count's two high bits are the padding and VBR flags.
        assert_eq!(
          packet_samples(&[toc | 3, count | 0xC0]),
          expected,
          "{config} {count}"
        );
      }
      assert_eq!(packet_samples(&[toc | 3, 0]), None);
      assert_eq!(packet_samples(&[toc | 3]), None);
    }
    assert_eq!(packet_samples(&[]), None);
  }

  /// **An `OpusHead` a reader would not open is refused by name**: a
  /// short one, another signature, a version past 15, no channel, three
  /// channels with no table, and a table that maps a channel nowhere.
  #[test]
  fn a_head_a_reader_would_not_open_is_refused() {
    assert_eq!(
      Head::parse(&head(2, 0, 312)[..18]),
      Err(HeaderRefusal::OpusHeadTooShort {
        bytes: 18,
        needed: 19
      })
    );
    let mut other = head(2, 0, 312);
    other[0] = b'o';
    assert_eq!(Head::parse(&other), Err(HeaderRefusal::OpusHeadSignature));
    let mut versioned = head(2, 0, 312);
    versioned[8] = 0x10;
    assert_eq!(
      Head::parse(&versioned),
      Err(HeaderRefusal::OpusHeadVersion { version: 0x10 })
    );
    versioned[8] = 0x0F;
    assert!(Head::parse(&versioned).is_ok());
    assert_eq!(
      Head::parse(&head(0, 0, 0)),
      Err(HeaderRefusal::OpusChannelMapping)
    );
    assert_eq!(
      Head::parse(&head(3, 0, 0)),
      Err(HeaderRefusal::OpusChannelMapping)
    );
    let six = head(6, 1, 0);
    assert!(Head::parse(&six).is_ok());
    assert_eq!(
      Head::parse(&six[..six.len() - 1]),
      Err(HeaderRefusal::OpusHeadTooShort {
        bytes: 26,
        needed: 27
      })
    );
    let mut nowhere = six.clone();
    nowhere[21] = 6;
    assert_eq!(
      Head::parse(&nowhere),
      Err(HeaderRefusal::OpusChannelMapping)
    );
    nowhere[21] = 255;
    assert!(Head::parse(&nowhere).is_ok());
    assert_eq!(
      Head::parse(&head(9, 1, 0)),
      Err(HeaderRefusal::OpusChannelMapping)
    );
    assert!(Head::parse(&head(9, 255, 0)).is_ok());
  }

  /// **An encoder's packets end at the samples they hold**: the first
  /// presented at the negative of the pre-skip, each after it where the
  /// last ended, every position the count of samples decoded.
  #[test]
  fn an_encoders_packets_end_at_the_samples_they_hold() {
    let bytes = head(2, 0, 312);
    let mut timeline = Head::parse(&bytes).expect("a head").timeline();
    for index in 0..5i64 {
      let packet = Packet::new(FRAME_20, -312 + 960 * index, 960);
      let (next, placed) = timeline.place(&packet).expect("in step");
      assert_eq!(placed.position.get(), 960 * (index as u64 + 1));
      assert_eq!(placed.end, 648 + 960 * index);
      assert_eq!(placed.placement, Placement::Shared);
      timeline = next;
    }
  }

  /// **The first packet may end later than its samples, and a later one
  /// may not**: a stream joined late states its first position as it is
  /// (RFC 7845, section 4.5), and a gap after it is refused by name, the
  /// timeline as it was.
  #[test]
  fn a_gap_is_refused_after_the_first_packet_alone() {
    let bytes = head(1, 0, 0);
    let timeline = Head::parse(&bytes).expect("a head").timeline();
    let (timeline, placed) = timeline
      .place(&Packet::new(FRAME_20, 48_000, 960))
      .expect("a late start");
    assert_eq!(placed.position.get(), 48_960);
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, 48_961, 960)),
      Err(PacketRefusal::OpusGap {
        expected: 49_920,
        offered: 49_921
      })
    );
    assert!(timeline.place(&Packet::new(FRAME_20, 48_960, 960)).is_ok());
  }

  /// **Only the last packet is cut short**: a packet whose times end
  /// before its samples do takes the position they state, and the packet
  /// after it is refused by name (RFC 7845, section 4.4).
  #[test]
  fn only_the_last_packet_is_cut_short() {
    let bytes = head(1, 0, 312);
    let timeline = Head::parse(&bytes).expect("a head").timeline();
    let (timeline, _) = timeline
      .place(&Packet::new(FRAME_20, -312, 960))
      .expect("the first");
    let (cut, placed) = timeline
      .place(&Packet::new(FRAME_20, 648, 100))
      .expect("the last, cut");
    assert_eq!(placed.position.get(), 960 + 100);
    assert_eq!(
      cut.place(&Packet::new(FRAME_20, 748, 960)),
      Err(PacketRefusal::OpusAfterCut)
    );
    // Cut to nothing, it ends where the one before it did.
    let (_, placed) = timeline
      .place(&Packet::new(FRAME_20, 648, 0))
      .expect("the last, cut whole");
    assert_eq!(placed.position.get(), 960);
    // A stream of one packet is cut the same way.
    let alone = Head::parse(&bytes).expect("a head").timeline();
    let (alone, placed) = alone
      .place(&Packet::new(FRAME_20, -312, 512))
      .expect("the only one");
    assert_eq!(placed.position.get(), 512);
    assert_eq!(
      alone.place(&Packet::new(FRAME_20, 200, 960)),
      Err(PacketRefusal::OpusAfterCut)
    );
  }

  /// **Times no position states are refused by name**: a packet that ends
  /// before the stream's zero, one that ends before the last, and one
  /// whose own bytes state no duration.
  #[test]
  fn times_no_position_states_are_refused() {
    let bytes = head(1, 0, 312);
    let timeline = Head::parse(&bytes).expect("a head").timeline();
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, -2000, 960)),
      Err(PacketRefusal::Unrepresentable {
        pts: -2000,
        duration: 960
      })
    );
    assert_eq!(
      timeline.place(&Packet::new(&[], 0, 960)),
      Err(PacketRefusal::OpusPacket)
    );
    let (timeline, _) = timeline
      .place(&Packet::new(FRAME_20, -312, 960))
      .expect("the first");
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, -312, 959)),
      Err(PacketRefusal::TimeWentBack {
        last: 648,
        offered: 647
      })
    );
  }
}
