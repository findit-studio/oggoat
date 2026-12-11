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
//! # The channel mapping families
//!
//! A header's channel mapping family says how its channels map onto the
//! streams its packets hold (section 5.1.1): family 0, one stream of one
//! or two channels; family 1, up to eight in the order Vorbis gives them;
//! family 2, ambisonics, of (1 + n)² channels or two more, n up to 14
//! (RFC 8486, section 3.1); family 255, channels of no stated meaning. A
//! header of another of 2 to 254 a reader takes as one of 255 (section
//! 5.1.1). Each is written as handed over, and a header whose channels
//! its family does not allow is refused by name
//! ([`HeaderRefusal::OpusChannelMapping`]).
//!
//! opusfile opens families 0 and 1 alone: it refuses a file whose first
//! Opus stream is of another (`opus_head_parse`, `info.c` 53–86 in
//! opusfile 0.12) — `OP_EIMPL` of 255, `OP_EBADHEADER` of any else.
//! FFmpeg's reader reads every packet of each, and its decoder decodes
//! families 2 and 255 besides (`ff_opus_parse_extradata`,
//! `libavcodec/opus/parse.c` 334–404 in FFmpeg 9.0.1) and none other. A
//! muxer reports the file's first Opus track of a family opusfile does not
//! open ([`Uncarried::OpusFamily`](crate::mux::Uncarried::OpusFamily)).
//!
//! # The position
//!
//! A page's position counts samples at 48 kHz through the end of the last
//! packet it completes, the samples a player skips at the start among
//! them — the header's pre-skip (sections 4 and 4.2). So a packet's times
//! count 1/48000 of a second, whatever rate its encoder was fed
//! ([`TICK_RATE`]), from the first sample played: a packet presented at
//! `t` ticks begins at the position `t` and the pre-skip, and an
//! encoder's first packet, presented at the negative of the pre-skip,
//! begins at zero.
//!
//! The standard leaves a muxer no freedom over the positions: each grows
//! by the samples of the packets completed, which a packet's own first
//! bytes state, and by nothing else (section 4). So the [`Timeline`]
//! reads each packet's samples from the packet ([`packet_samples`]) and
//! holds the caller's times to them:
//!
//! - the **first** packet begins where its time says — at zero, or
//!   later: a stream cropped at its start, or joined late (section 4.5);
//! - a **later** packet begins where the one before it ended, and a time
//!   on either side of that is refused by name ([`PacketRefusal::Gap`],
//!   [`PacketRefusal::Overlap`]);
//! - a packet ends at its samples after it begins. One that states a
//!   duration states the samples it holds, or, the stream's **last**,
//!   fewer: it is cut short, its position the one its times state
//!   (section 4.4), and a packet after it is refused by name
//!   ([`PacketRefusal::AfterCut`]). More ticks than samples are refused
//!   by name ([`PacketRefusal::DurationDisagrees`]). A packet that
//!   states no duration lasts its samples.
//!
//! Times in another clock than 48 kHz show at the first packet that
//! states its duration: more ticks than samples
//! ([`PacketRefusal::DurationDisagrees`]), or fewer, of a packet that
//! does not begin at zero ([`PacketRefusal::OpusLateCut`]). Where no
//! duration is stated they show at the second, which does not begin
//! where the first ended.
//!
//! # Where a stream may end
//!
//! A player drops the pre-skip from the start of what it decodes, so a
//! stream holds that many samples at least: a reader must treat as
//! invalid a stream whose first page of audio is its last and states a
//! position below the pre-skip (section 4.5), and opusfile refuses one
//! that ends so on any page. Such an end is refused by name — a packet
//! cut short that would make it ([`PacketRefusal::OpusBelowPreSkip`]),
//! and the end of a stream that has not reached it
//! ([`Timeline::end`], [`EndRefusal::OpusBelowPreSkip`]).
//!
//! A stream of no packet holds no sample, and its end is refused where
//! its header states a pre-skip ([`EndRefusal::OpusEmpty`]): opusfile
//! refuses a file whose first Opus stream ends so (`opusfile.c` 851–858),
//! though it takes one whose pre-skip is zero, as a stream of no sample.
//! A muxer refuses that end for the file's first Opus stream alone, the
//! one opusfile reads (see [`EndRefusal::OpusEmpty`]).
//!
//! A reader takes a first page whose position is below the samples it
//! holds for a stream that begins at zero and is cut at its end (section
//! 4.5), so a stream that begins later cannot state a cut on that page:
//! its one packet cut short is refused by name
//! ([`PacketRefusal::OpusLateCut`]), and its last of several, cut short,
//! has its page to itself, the pages before it stating where the stream
//! began.

use super::{
  EndRefusal, HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, end_of, follows, position_of,
};
use crate::page::{GranulePosition, Placement, SINGLE_PAGE_PACKET_BYTES_MAX};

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
    let fields = if family == 0 {
      HEAD_BYTES
    } else {
      HEAD_BYTES + 2 + channels
    };
    if family == 0 {
      if channels > 2 {
        return Err(HeaderRefusal::OpusChannelMapping);
      }
    } else {
      let needed = fields;
      if extradata.len() < needed {
        return Err(HeaderRefusal::OpusHeadTooShort {
          bytes: extradata.len(),
          needed,
        });
      }
      let (streams, coupled) = (usize::from(extradata[19]), usize::from(extradata[20]));
      let mapped = streams + coupled;
      if (family == 1 && channels > 8)
        || (family == 2 && !is_ambisonic(channels))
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
    // Room after the fields is a later minor version's, and only its
    // (section 5.1): a header of version 0 or 1 is its fields exactly.
    if version <= 1 && extradata.len() > fields {
      return Err(HeaderRefusal::OpusHeadTooLong {
        version,
        bytes: extradata.len(),
        fields,
      });
    }
    // And a later version's room ends where the first page does: the
    // header completes on it, alone (sections 3 and 5.1).
    if extradata.len() > SINGLE_PAGE_PACKET_BYTES_MAX {
      return Err(HeaderRefusal::OpusHeadPastFirstPage {
        bytes: extradata.len(),
        most: SINGLE_PAGE_PACKET_BYTES_MAX,
      });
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

  /// The channel mapping family (see [the module](self#the-channel-mapping-families)).
  pub const fn mapping_family(&self) -> u8 {
    self.bytes[18]
  }

  /// Whether opusfile opens a stream of this header's channel mapping
  /// family: 0 or 1 (see [the module](self#the-channel-mapping-families)).
  pub const fn opusfile_opens(&self) -> bool {
    self.mapping_family() <= 1
  }

  /// The pre-skip: the samples at 48 kHz a player drops at the start.
  pub const fn pre_skip(&self) -> u16 {
    u16::from_le_bytes([self.bytes[10], self.bytes[11]])
  }

  /// The timeline of the stream this header opens.
  pub const fn timeline(&self) -> Timeline {
    Timeline {
      pre_skip: self.pre_skip(),
      span: None,
      cut: None,
    }
  }
}

/// Whether `channels` is a count family 2 allows: (1 + n)² or two more,
/// n from 0 to 14 (RFC 8486, section 3.1).
const fn is_ambisonic(channels: usize) -> bool {
  let mut order = 1;
  while order <= 15 {
    let square = order * order;
    if channels == square || channels == square + 2 {
      return true;
    }
    order += 1;
  }
  false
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
  /// The positions the stream's first packet began at and its last ended
  /// at.
  span: Option<(u64, u64)>,
  /// The last packet, where it was cut short: the ticks it stated, and
  /// the samples it held.
  cut: Option<(u64, u64)>,
}

impl Timeline {
  /// The time a page's position states, in ticks: where the last packet
  /// it completes ends, the pre-skip off.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) fn ticks_through(&self, position: u64) -> i64 {
    i64::try_from(position)
      .unwrap_or(i64::MAX)
      .saturating_sub(i64::from(self.pre_skip))
  }

  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let samples = u64::from(packet_samples(packet.data()).ok_or(PacketRefusal::OpusPacket)?);
    if let Some((stated, samples)) = self.cut {
      return Err(PacketRefusal::AfterCut { stated, samples });
    }
    let duration = match packet.duration() {
      None => samples,
      Some(stated) if stated > samples => {
        return Err(PacketRefusal::DurationDisagrees { stated, samples });
      }
      Some(stated) => stated,
    };
    let unrepresentable = PacketRefusal::Unrepresentable {
      pts: packet.pts(),
      duration,
    };
    let pre_skip = u64::from(self.pre_skip);
    let begin = position_of(packet.pts(), pre_skip).ok_or(unrepresentable)?;
    let cut = duration < samples;
    let start = match self.span {
      None => {
        // A first page that states less than it holds is read as a stream
        // from zero, cut at its end: one that begins later has no way to
        // say that its one packet is cut.
        if cut && begin.get() != 0 {
          return Err(PacketRefusal::OpusLateCut {
            begin: begin.get(),
            stated: duration,
            samples,
          });
        }
        begin.get()
      }
      Some((start, last)) => {
        // A position is within 63 bits: less the pre-skip, it is the
        // tick its packet ended at.
        follows(last as i64 - i64::from(self.pre_skip), packet.pts())?;
        start
      }
    };
    // A position is within 63 bits, and a packet's samples within 13.
    let end = begin.get() + duration;
    let position = GranulePosition::new(end).ok_or(unrepresentable)?;
    if cut && end - start < pre_skip {
      return Err(PacketRefusal::OpusBelowPreSkip {
        samples: end - start,
        pre_skip: self.pre_skip,
      });
    }
    Ok((
      Self {
        span: Some((start, end)),
        cut: cut.then_some((duration, samples)),
        ..*self
      },
      Placed {
        position,
        // The pages before a cut state where a stream that began late
        // began: the cut is not read into them.
        placement: if cut && start != 0 {
          Placement::Alone
        } else {
          Placement::Shared
        },
        start: packet.pts(),
        end: end_of(packet.pts(), duration).ok_or(unrepresentable)?,
        ends: cut,
      },
    ))
  }

  /// Whether the stream may end where it stands: it holds its pre-skip
  /// of samples at least (see [the module](self)).
  pub const fn end(&self) -> Result<(), EndRefusal> {
    match self.span {
      Some((start, last)) if last - start < self.pre_skip as u64 => {
        Err(EndRefusal::OpusBelowPreSkip {
          samples: last - start,
          pre_skip: self.pre_skip,
        })
      }
      None if self.pre_skip > 0 => Err(EndRefusal::OpusEmpty {
        pre_skip: self.pre_skip,
      }),
      _ => Ok(()),
    }
  }
}

#[cfg(test)]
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
  /// channels with no table, a table that maps a channel nowhere, and one
  /// of version 0 or 1 longer than its fields.
  #[test]
  fn a_head_a_reader_would_not_open_is_refused() {
    // A byte past the fields, at version 1 — family 0's 19, family 1's
    // 21 and its table — is refused; at a later minor version it is
    // room the specification leaves, and is taken.
    for (channels, family, fields) in [(2u8, 0u8, 19usize), (6, 1, 27)] {
      for version in [0u8, 1] {
        let mut padded = head(channels, family, 312);
        padded[8] = version;
        assert!(Head::parse(&padded).is_ok());
        padded.push(0);
        assert_eq!(
          Head::parse(&padded),
          Err(HeaderRefusal::OpusHeadTooLong {
            version,
            bytes: fields + 1,
            fields
          })
        );
      }
      let mut later = head(channels, family, 312);
      later[8] = 2;
      later.extend_from_slice(&[0; 40]);
      assert_eq!(
        Head::parse(&later).map(|head| head.packet().len()),
        Ok(fields + 40)
      );
      // Room as far as the first page ends a packet, and not a byte past.
      later.resize(SINGLE_PAGE_PACKET_BYTES_MAX, 0);
      assert!(Head::parse(&later).is_ok());
      later.push(0);
      assert_eq!(
        Head::parse(&later),
        Err(HeaderRefusal::OpusHeadPastFirstPage {
          bytes: 65_025,
          most: 65_024
        })
      );
    }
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
    // Family 2 is of (1 + n)² channels or two more, n up to 14: 1, 3, 4,
    // 6, 9 and 227 are, 2, 5, 7 and 228 are not.
    for (channels, allowed) in [
      (1, true),
      (2, false),
      (3, true),
      (4, true),
      (5, false),
      (6, true),
      (7, false),
      (9, true),
      (227, true),
      (228, false),
    ] {
      assert_eq!(
        Head::parse(&head(channels, 2, 0)).is_ok(),
        allowed,
        "{channels} channels"
      );
    }
    // opusfile opens families 0 and 1 alone.
    for (family, opens) in [(0, true), (1, true), (2, false), (3, false), (255, false)] {
      let bytes = head(1, family, 0);
      let parsed = Head::parse(&bytes).expect("a header");
      assert_eq!(parsed.mapping_family(), family);
      assert_eq!(parsed.opusfile_opens(), opens, "family {family}");
    }
  }

  /// **An encoder's packets end at the samples they hold**: the first
  /// presented at the negative of the pre-skip, each after it where the
  /// last ended, every position the count of samples decoded — with the
  /// durations stated, and with none.
  #[test]
  fn an_encoders_packets_end_at_the_samples_they_hold() {
    let bytes = head(2, 0, 312);
    for stated in [true, false] {
      let mut timeline = Head::parse(&bytes).expect("a head").timeline();
      for index in 0..5i64 {
        let pts = -312 + 960 * index;
        let packet = if stated {
          Packet::new(FRAME_20, pts, 960)
        } else {
          Packet::without_duration(FRAME_20, pts)
        };
        let (next, placed) = timeline.place(&packet).expect("in step");
        assert_eq!(placed.position.get(), 960 * (index as u64 + 1));
        assert_eq!((placed.start, placed.end), (pts, pts + 960));
        assert_eq!(timeline.ticks_through(placed.position.get()), placed.end);
        assert_eq!(placed.placement, Placement::Shared);
        timeline = next;
      }
      assert_eq!(timeline.end(), Ok(()));
    }
  }

  /// **The first packet may begin late, and a later one begins where the
  /// last ended**: a stream joined late states its first position as it
  /// is (RFC 7845, section 4.5), and a time on either side of the last
  /// end is refused by name, the timeline as it was.
  #[test]
  fn a_packet_begins_where_the_last_ended() {
    let bytes = head(1, 0, 0);
    let timeline = Head::parse(&bytes).expect("a head").timeline();
    let (timeline, placed) = timeline
      .place(&Packet::new(FRAME_20, 48_000, 960))
      .expect("a late start");
    assert_eq!(placed.position.get(), 48_960);
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, 48_961, 960)),
      Err(PacketRefusal::Gap {
        expected: 48_960,
        offered: 48_961
      })
    );
    assert_eq!(
      timeline.place(&Packet::without_duration(FRAME_20, 48_959)),
      Err(PacketRefusal::Overlap {
        expected: 48_960,
        offered: 48_959
      })
    );
    assert!(timeline.place(&Packet::new(FRAME_20, 48_960, 960)).is_ok());
    // The times count from the first sample played: the pre-skip lies
    // before them.
    let bytes = head(1, 0, 312);
    let timeline = Head::parse(&bytes).expect("a head").timeline();
    let (timeline, _) = timeline
      .place(&Packet::new(FRAME_20, -312, 960))
      .expect("the first");
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, 647, 961)),
      Err(PacketRefusal::DurationDisagrees {
        stated: 961,
        samples: 960
      })
    );
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, 647, 960)),
      Err(PacketRefusal::Overlap {
        expected: 648,
        offered: 647
      })
    );
  }

  /// **Only the last packet is cut short**: a packet that states fewer
  /// ticks than its samples takes the position its times state, and the
  /// packet after it is refused by name with what the cut one stated
  /// (RFC 7845, section 4.4).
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
    assert_eq!((placed.start, placed.end), (648, 748));
    // The stream began at zero, so the cut shares its page.
    assert_eq!(placed.placement, Placement::Shared);
    assert_eq!(cut.end(), Ok(()));
    assert_eq!(
      cut.place(&Packet::new(FRAME_20, 748, 960)),
      Err(PacketRefusal::AfterCut {
        stated: 100,
        samples: 960
      })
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
      Err(PacketRefusal::AfterCut {
        stated: 512,
        samples: 960
      })
    );
  }

  /// **A stream does not end below its pre-skip** (RFC 7845, section
  /// 4.5): a first packet cut below it is refused by name, and so is a
  /// later one, and the end of a stream of whole packets that has not
  /// reached it, or of no packet — at the pre-skip exactly each is
  /// taken, and a stream of no packet whose pre-skip is zero ends as it
  /// is.
  #[test]
  fn a_stream_does_not_end_below_its_pre_skip() {
    let bytes = head(1, 0, 312);
    let fresh = Head::parse(&bytes).expect("a head").timeline();
    assert_eq!(fresh.end(), Err(EndRefusal::OpusEmpty { pre_skip: 312 }));
    assert_eq!(
      fresh.place(&Packet::new(FRAME_20, -312, 100)),
      Err(PacketRefusal::OpusBelowPreSkip {
        samples: 100,
        pre_skip: 312
      })
    );
    assert_eq!(
      fresh.place(&Packet::new(FRAME_20, -312, 311)),
      Err(PacketRefusal::OpusBelowPreSkip {
        samples: 311,
        pre_skip: 312
      })
    );
    let (at, placed) = fresh
      .place(&Packet::new(FRAME_20, -312, 312))
      .expect("cut at the pre-skip");
    assert_eq!(placed.position.get(), 312);
    assert_eq!(at.end(), Ok(()));

    // Whole packets, and a pre-skip that spans four of them.
    let bytes = head(1, 0, 3840);
    let mut timeline = Head::parse(&bytes).expect("a head").timeline();
    // No packet: more to skip than the stream holds, but for a pre-skip
    // of zero.
    assert_eq!(
      timeline.end(),
      Err(EndRefusal::OpusEmpty { pre_skip: 3840 })
    );
    let none = head(1, 0, 0);
    assert_eq!(Head::parse(&none).expect("a head").timeline().end(), Ok(()));
    for index in 0..3i64 {
      timeline = timeline
        .place(&Packet::new(FRAME_20, -3840 + 960 * index, 960))
        .expect("a whole packet")
        .0;
      assert_eq!(
        timeline.end(),
        Err(EndRefusal::OpusBelowPreSkip {
          samples: 960 * (index as u64 + 1),
          pre_skip: 3840
        })
      );
    }
    // A fourth cut short of it, and a fourth that reaches it.
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, -960, 959)),
      Err(PacketRefusal::OpusBelowPreSkip {
        samples: 3839,
        pre_skip: 3840
      })
    );
    let (timeline, _) = timeline
      .place(&Packet::new(FRAME_20, -960, 960))
      .expect("the fourth");
    assert_eq!(timeline.end(), Ok(()));

    // A stream that begins late holds its pre-skip from where it begins.
    let late = Head::parse(&bytes).expect("a head").timeline();
    let (late, _) = late
      .place(&Packet::new(FRAME_20, 48_000, 960))
      .expect("a late start");
    assert_eq!(
      late.end(),
      Err(EndRefusal::OpusBelowPreSkip {
        samples: 960,
        pre_skip: 3840
      })
    );
  }

  /// **Times in another clock are refused at the first packet**: an
  /// encoder fed 24 kHz states 480 ticks of a packet of 960 samples, and
  /// its pre-skip in its own ticks — a first packet that is short and
  /// does not begin at zero, which no stream's is. Stated in 48 kHz, the
  /// same packets are taken.
  #[test]
  fn times_in_another_clock_are_refused_at_the_first_packet() {
    let bytes = head(1, 0, 312);
    let timeline = Head::parse(&bytes).expect("a head").timeline();
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, -156, 480)),
      Err(PacketRefusal::OpusLateCut {
        begin: 156,
        stated: 480,
        samples: 960
      })
    );
    // An encoder fed 96 kHz states more ticks than samples.
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, -624, 1920)),
      Err(PacketRefusal::DurationDisagrees {
        stated: 1920,
        samples: 960
      })
    );
    let (timeline, _) = timeline
      .place(&Packet::new(FRAME_20, -156 * 2, 480 * 2))
      .expect("converted");
    assert!(
      timeline
        .place(&Packet::new(FRAME_20, 324 * 2, 480 * 2))
        .is_ok()
    );
  }

  /// **A cut in a stream that began late has its page to itself**: the
  /// pages before it state where the stream began (RFC 7845, section
  /// 4.5), and a first page that held the cut would be read as a stream
  /// from zero. A stream of one packet, late and cut, has no such page,
  /// and is refused by name.
  #[test]
  fn a_cut_in_a_stream_that_began_late_lies_alone() {
    let bytes = head(1, 0, 312);
    let fresh = Head::parse(&bytes).expect("a head").timeline();
    assert_eq!(
      fresh.place(&Packet::new(FRAME_20, 0, 500)),
      Err(PacketRefusal::OpusLateCut {
        begin: 312,
        stated: 500,
        samples: 960
      })
    );
    let (timeline, placed) = fresh
      .place(&Packet::new(FRAME_20, 0, 960))
      .expect("a late start");
    assert_eq!(placed.position.get(), 312 + 960);
    assert_eq!(placed.placement, Placement::Shared);
    let (_, placed) = timeline
      .place(&Packet::new(FRAME_20, 960, 500))
      .expect("the last, cut");
    assert_eq!(placed.position.get(), 312 + 960 + 500);
    assert_eq!(placed.placement, Placement::Alone);
  }

  /// **Times no position states are refused by name**: a packet that
  /// begins before the stream's zero, one past the field's last position,
  /// and one whose own bytes state no duration.
  #[test]
  fn times_no_position_states_are_refused() {
    let bytes = head(1, 0, 312);
    let timeline = Head::parse(&bytes).expect("a head").timeline();
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, -313, 960)),
      Err(PacketRefusal::Unrepresentable {
        pts: -313,
        duration: 960
      })
    );
    assert_eq!(
      timeline.place(&Packet::without_duration(FRAME_20, i64::MIN)),
      Err(PacketRefusal::Unrepresentable {
        pts: i64::MIN,
        duration: 960
      })
    );
    // The last position the field states, and one sample past it.
    let last = i64::MAX - 312 - 960;
    assert_eq!(
      timeline
        .place(&Packet::new(FRAME_20, last, 960))
        .map(|(_, placed)| placed.position.get()),
      Ok(i64::MAX as u64)
    );
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, last + 1, 960)),
      Err(PacketRefusal::Unrepresentable {
        pts: last + 1,
        duration: 960
      })
    );
    assert_eq!(
      timeline.place(&Packet::new(FRAME_20, i64::MAX, 960)),
      Err(PacketRefusal::Unrepresentable {
        pts: i64::MAX,
        duration: 960
      })
    );
    assert_eq!(
      timeline.place(&Packet::new(&[], 0, 960)),
      Err(PacketRefusal::OpusPacket)
    );
  }
}
