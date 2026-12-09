//! The mappings: how each codec's packets lie in an Ogg stream.
//!
//! Ogg knows packets and positions, and nothing of what they mean
//! (RFC 3533, section 4). A mapping says the rest for one codec: the
//! header packets a stream opens with, which of them end their page, and
//! the granule position of each packet after them. This crate writes five
//! — [`opus`], [`vorbis`], [`flac`], [`theora`] and [`vp8`] — the five
//! FFmpeg's Ogg writer carries beside Speex (`ogg_init`, `oggenc.c`
//! 509–514 in FFmpeg 9.0.1), which the family has dropped.
//!
//! Each mapping is two types. Its **headers** are made of what an encoder
//! hands a muxer — FFmpeg's codec extradata, or for VP8, which has none,
//! the stream's own parameters — judged once, and refused by name where a
//! reader could not open the stream they describe ([`HeaderRefusal`]). Its
//! **timeline** is the granule position rule, a state that borrows
//! nothing: a packet and the timeline before it give the packet's position
//! and the timeline after it, or a refusal by name ([`PacketRefusal`]),
//! and nothing is changed until the caller keeps the new one.
//!
//! # What a packet states
//!
//! A packet states where it lies in time as an encoder states it
//! ([`Packet`]): its presentation time and its duration, in ticks of the
//! stream's own clock ([`TickRate`]) — 48 kHz for Opus, the sample rate
//! for Vorbis and FLAC, the frame rate for Theora and VP8. Whether a video
//! packet is a key frame is read from the packet, never taken on the
//! caller's word: the granule position says it to every reader, and a
//! position that says it of a frame that is not one breaks their seeking.
//!
//! # The rules, mapping by mapping
//!
//! | mapping | headers, and where they lie | a packet's position | its page |
//! |---|---|---|---|
//! | [`opus`] | `OpusHead` alone on the first page; `OpusTags` from the second, ending its page (RFC 7845, section 3) | the samples at 48 kHz through its end, the pre-skip among them: the position before it and the samples its own first byte states, the first packet's as stated, a last packet's cut short as stated (section 4) | shared |
//! | [`vorbis`] | the identification header alone on the first page; the comment and setup headers from the second, the setup ending its page (the Vorbis I specification, appendix A.2) | the samples through its end | shared |
//! | [`flac`] | `0x7F FLAC`, the mapping's version, the count of the headers after it, `fLaC` and the STREAMINFO block, alone on the first page; the comment block from the second, the last block, ending its page (RFC 9639, section 10.1) | the samples through its end | shared |
//! | [`theora`] | the identification header alone on the first page; the comment and setup headers from the second, the setup ending its page (the Theora specification, appendix A.2) | its key frame's count above the stream's shift, the frames since below it (appendix A.2.3) | a key frame, and a frame after a gap, alone |
//! | [`vp8`] | `OVP80` and the stream's dimensions and rates alone on the first page; the comment from the second, ending its page | the frames through its end above bit 32, a count of invisible frames at bit 30, the frames since the key frame at bit 3 | a key frame, and a frame after a gap, alone |
//!
//! The comment header is this crate's own in every mapping, made of the
//! caller's [`Comment`](crate::comment::Comment) behind the mapping's
//! prefix: the comment an encoder left in its extradata, Vorbis's and
//! Theora's, is not written, as FFmpeg's writer does not write it
//! (`ogg_init`, `oggenc.c` 582–604).

use crate::page::{GranulePosition, Placement};

pub mod flac;
pub mod opus;
pub mod theora;
pub mod vorbis;
pub mod vp8;

/// A packet as an encoder hands it over: its bytes, and where it lies in
/// time, in ticks of its stream's clock ([`TickRate`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
  data: &'a [u8],
  pts: i64,
  duration: u64,
}

impl<'a> Packet<'a> {
  /// The packet of `data`, presented at `pts` for `duration`, both in
  /// ticks of the stream's clock.
  pub const fn new(data: &'a [u8], pts: i64, duration: u64) -> Self {
    Self {
      data,
      pts,
      duration,
    }
  }

  /// The packet's bytes.
  pub const fn data(&self) -> &'a [u8] {
    self.data
  }

  /// The presentation time, in ticks.
  pub const fn pts(&self) -> i64 {
    self.pts
  }

  /// The duration, in ticks.
  pub const fn duration(&self) -> u64 {
    self.duration
  }

  /// Where the packet ends, in ticks: its presentation time and its
  /// duration, or `None` where 64 bits do not hold their sum.
  pub const fn end(&self) -> Option<i64> {
    if self.duration > i64::MAX as u64 {
      return None;
    }
    self.pts.checked_add(self.duration as i64)
  }
}

/// A stream's clock: the ticks in a second, as a fraction. A [`Packet`]'s
/// times count them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickRate {
  /// The ticks in `seconds` seconds.
  pub ticks: u32,
  /// The seconds `ticks` ticks take.
  pub seconds: u32,
}

impl TickRate {
  /// `ticks` ticks every `seconds` seconds.
  pub const fn new(ticks: u32, seconds: u32) -> Self {
    Self { ticks, seconds }
  }

  /// Whether the ticks from `start` to `end` last `nanos` nanoseconds or
  /// longer: whether a page that opens at one and ends at the other spans
  /// a page duration.
  pub const fn spans(&self, start: i64, end: i64, nanos: u128) -> bool {
    // (end − start) · seconds / ticks ≥ nanos / 10⁹, the rate positive:
    // the left is below 2⁶⁴ · 2³² · 2³⁰, and a `Duration`'s nanoseconds
    // below 2⁹⁴, so that each product is within 127 bits.
    let nanos = if nanos > i128::MAX as u128 >> 32 {
      i128::MAX >> 32
    } else {
      nanos as i128
    };
    (end as i128 - start as i128) * (self.seconds as i128) * 1_000_000_000
      >= nanos * (self.ticks as i128)
  }

  /// Whether `left` ticks of this clock end before `right` ticks of
  /// `other`'s.
  pub const fn precedes(&self, left: i64, other: &Self, right: i64) -> bool {
    // left · seconds / ticks < right · other.seconds / other.ticks, the
    // rates positive: each product is within 128 bits.
    (left as i128) * (self.seconds as i128) * (other.ticks as i128)
      < (right as i128) * (other.seconds as i128) * (self.ticks as i128)
  }
}

/// Where a mapping's rule puts a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
  /// The packet's granule position.
  pub position: GranulePosition,
  /// Where it may lie among its neighbours.
  pub placement: Placement,
  /// Where it ends, in ticks of the stream's clock.
  pub end: i64,
}

/// A refusal of a stream's headers: a reader could not open the stream
/// they describe. Nothing was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum HeaderRefusal {
  /// Opus: the extradata is shorter than an `OpusHead`, or than the
  /// channel mapping table its family and channel count need (RFC 7845,
  /// section 5.1).
  #[error("the OpusHead is {bytes} bytes, and needs {needed}")]
  OpusHeadTooShort {
    /// The extradata's bytes.
    bytes: usize,
    /// The bytes its own fields need.
    needed: usize,
  },
  /// Opus: the extradata does not open with `OpusHead`.
  #[error("the Opus extradata does not open with `OpusHead`")]
  OpusHeadSignature,
  /// Opus: the header's version is not one a reader of version 1 takes:
  /// its high four bits are not zero (RFC 7845, section 5.1, field 2).
  #[error("OpusHead version {version} is not compatible with version 1")]
  OpusHeadVersion {
    /// The version byte.
    version: u8,
  },
  /// Opus: no channel; more than two under mapping family 0, or more than
  /// eight under family 1; no stream, more coupled streams than streams,
  /// or more than 255 of the two; or a channel mapped to a stream the
  /// table does not have.
  #[error("the OpusHead's channel mapping is not one RFC 7845 allows")]
  OpusChannelMapping,
  /// Vorbis or Theora: the extradata is not three packets as Xiph laces
  /// them — a count of two, the first two lengths, the packets — nor
  /// three behind 16-bit lengths.
  #[error("the extradata does not hold three header packets")]
  XiphHeaders,
  /// Vorbis: the first packet is not an identification header — 30 bytes
  /// opening `\x01vorbis`, version 0, a channel, a sample rate, its
  /// framing bit set.
  #[error("the Vorbis identification header is not one a reader opens")]
  VorbisIdentification,
  /// Vorbis: the third packet does not open `\x05vorbis`.
  #[error("the Vorbis setup header does not open `\\x05vorbis`")]
  VorbisSetup,
  /// FLAC: the extradata is not a STREAMINFO block of 34 bytes, bare or
  /// behind `fLaC` and its block header, or states no sample rate.
  #[error("the FLAC extradata is not a STREAMINFO block")]
  FlacStreamInfo,
  /// FLAC: the comment is past the 24 bits a metadata block's length has.
  #[error("a FLAC comment block of {bytes} bytes is past its 24-bit length")]
  FlacCommentTooLong {
    /// The comment's bytes.
    bytes: usize,
  },
  /// Theora: the first packet is not an identification header — 42 bytes
  /// opening `\x80theora`, version 3.2, a frame rate.
  #[error("the Theora identification header is not one a reader opens")]
  TheoraIdentification,
  /// Theora: the third packet does not open `\x82theora`.
  #[error("the Theora setup header does not open `\\x82theora`")]
  TheoraSetup,
  /// VP8: a width or a height of zero.
  #[error("a VP8 stream of {width}x{height} has no picture")]
  Vp8Dimensions {
    /// The width.
    width: u16,
    /// The height.
    height: u16,
  },
  /// VP8: a frame rate of a zero numerator or denominator.
  #[error("a VP8 frame rate of {numerator}/{denominator} counts no frame")]
  Vp8FrameRate {
    /// The numerator.
    numerator: u32,
    /// The denominator.
    denominator: u32,
  },
  /// VP8: an aspect ratio past the 24 bits each of its terms has.
  #[error("a VP8 aspect ratio of {numerator}:{denominator} is past its 24-bit fields")]
  Vp8AspectRatio {
    /// The numerator.
    numerator: u32,
    /// The denominator.
    denominator: u32,
  },
}

/// A refusal of a packet by its mapping's rule: the stream's positions
/// could not state it. The timeline is as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PacketRefusal {
  /// The packet's end is not a position: its presentation time and
  /// duration pass 64 bits, or end before the stream's zero, or past the
  /// greatest position the field states.
  #[error("a packet at {pts} for {duration} ticks ends at no granule position")]
  Unrepresentable {
    /// The presentation time.
    pts: i64,
    /// The duration.
    duration: u64,
  },
  /// The packet is counted before the one before it: each where it ends
  /// — or, in a Theora stream before version 3.2.1, where it is
  /// presented, which is what such a stream's positions count.
  #[error("a packet is counted at {offered} ticks, before the last one's {last}")]
  TimeWentBack {
    /// Where the last packet was counted.
    last: i64,
    /// Where this one is.
    offered: i64,
  },
  /// Opus: the packet is empty, states a count of no frame or of more
  /// than its bytes could hold, or runs past 120 ms (RFC 6716, section
  /// 3.2; RFC 7845, section 3).
  #[error("the Opus packet's first bytes state no duration a decoder takes")]
  OpusPacket,
  /// Opus: the packet ends later than the samples it holds allow. A page's
  /// position grows by the samples of the packets it completes, and by
  /// nothing else (RFC 7845, section 4): a gap in the times has no
  /// position, and is the caller's to fill, or to close by restating the
  /// times.
  #[error("an Opus packet ends at position {offered}: the samples it holds end at {expected}")]
  OpusGap {
    /// The position the packet's samples end at.
    expected: u64,
    /// The position its times state.
    offered: u64,
  },
  /// Opus: a packet after one that ended before its samples did. Only a
  /// stream's last packet is cut short (RFC 7845, section 4.4).
  #[error("an Opus packet follows one cut short, which only the last may be")]
  OpusAfterCut,
  /// Vorbis: the packet is empty, or its first bit says it is a header:
  /// a decoder passes over it, and its samples are none (the Vorbis I
  /// specification, 4.3.1).
  #[error("the Vorbis packet is not an audio packet")]
  VorbisNotAudio,
  /// FLAC: the packet does not open with a frame's sync code, `0xFFF8` or
  /// `0xFFF9` (RFC 9639, section 9.1): each packet after the headers is
  /// one frame (section 10.1). The packet of no bytes FFmpeg's encoder
  /// ends with, which carries its last STREAMINFO beside it, is refused
  /// so: a stream that is not seekable has no place to put it.
  #[error("the FLAC packet does not open with a frame's sync code")]
  FlacNotAFrame,
  /// Theora: the packet's first bit says it is a header.
  #[error("the Theora packet is a header, not a frame")]
  TheoraNotAFrame,
  /// Theora or VP8: the stream's first frame is not a key frame, so that
  /// no position says where its key frame is.
  #[error("the stream's first frame is not a key frame")]
  StartsOnInterFrame,
  /// Theora or VP8: the frame is further from its key frame than the
  /// position's field counts — Theora's of the shift its header states,
  /// VP8's of 27 bits.
  #[error("a frame {frames} frames past its key frame: the position counts {most}")]
  KeyFrameDistance {
    /// The frames since the key frame.
    frames: u64,
    /// The most the field counts.
    most: u64,
  },
  /// Theora or VP8: the frame ends where the one before it did: a
  /// position names one frame.
  #[error("a frame ends at {end} ticks, where the one before it did")]
  FrameRepeated {
    /// Where both end.
    end: i64,
  },
  /// VP8: the packet is empty: its first byte says whether it is a key
  /// frame and whether it is shown.
  #[error("the VP8 packet is empty")]
  Vp8Empty,
  /// VP8: a fourth invisible frame in a row. The position counts them in
  /// two bits, whose last value says a frame is shown.
  #[error("a fourth invisible VP8 frame in a row: the position counts three")]
  Vp8InvisibleRun,
  /// VP8: the frame ends past the 32 bits the position counts frames in.
  #[error("a VP8 frame ends at {end} ticks, past the position's 32 bits")]
  Vp8FrameCount {
    /// Where the frame ends.
    end: i64,
  },
}

/// The position of a packet that ends at `end` ticks from a zero `offset`
/// ticks before the stream's own.
pub(crate) fn position(
  packet: &Packet<'_>,
  offset: u64,
) -> Result<(GranulePosition, i64), PacketRefusal> {
  let refused = PacketRefusal::Unrepresentable {
    pts: packet.pts,
    duration: packet.duration,
  };
  let end = packet.end().ok_or(refused)?;
  let position = i128::from(end) + i128::from(offset);
  u64::try_from(position)
    .ok()
    .and_then(GranulePosition::new)
    .map(|position| (position, end))
    .ok_or(refused)
}

/// The three packets Xiph's lacing holds in one buffer, as FFmpeg's
/// encoders hand over Vorbis's and Theora's headers
/// (`avpriv_split_xiph_headers`, `libavcodec/xiph.c` 26–65 in
/// FFmpeg 9.0.1): a byte of two, the first two lengths, each the sum of
/// bytes of 255 and one below it, then the packets back to back — or,
/// where the first two bytes are `first` as a 16-bit length, each packet
/// behind its 16-bit length, most significant byte first.
pub(crate) fn split_xiph(extradata: &[u8], first: usize) -> Option<[&[u8]; 3]> {
  if extradata.len() >= 6 && usize::from(u16::from_be_bytes([extradata[0], extradata[1]])) == first
  {
    let mut rest = extradata;
    let mut packets = [&[][..]; 3];
    for packet in &mut packets {
      let (len, tail) = rest.split_first_chunk::<2>()?;
      let len = usize::from(u16::from_be_bytes(*len));
      (*packet, rest) = tail.split_at_checked(len)?;
    }
    return Some(packets);
  }
  let (&count, mut rest) = extradata.split_first()?;
  if count != 2 {
    return None;
  }
  let mut lens = [0usize; 2];
  for len in &mut lens {
    loop {
      let (&byte, tail) = rest.split_first()?;
      rest = tail;
      *len = len.checked_add(usize::from(byte))?;
      if byte != 255 {
        break;
      }
    }
  }
  let (first, rest) = rest.split_at_checked(lens[0])?;
  let (second, third) = rest.split_at_checked(lens[1])?;
  Some([first, second, third])
}

#[cfg(all(test, feature = "alloc"))]
mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// Three packets as Xiph laces them.
  fn laced(packets: [&[u8]; 3]) -> Vec<u8> {
    let mut out = vec![2];
    for packet in &packets[..2] {
      let mut len = packet.len();
      while len >= 255 {
        out.push(255);
        len -= 255;
      }
      out.push(len as u8);
    }
    for packet in packets {
      out.extend_from_slice(packet);
    }
    out
  }

  /// **Xiph's lacing splits into the three packets it was made of**: at
  /// lengths below, at and above a lacing byte's 255, and a multiple of
  /// it — and the 16-bit form the same.
  #[test]
  fn xiph_lacing_splits_into_its_three_packets() {
    let bytes: Vec<u8> = (0..2000u32).map(|i| (i * 7) as u8).collect();
    for first in [1usize, 30, 254, 255, 256, 510, 511] {
      for second in [0usize, 1, 255, 600] {
        let packets = [
          &bytes[..first],
          &bytes[first..first + second],
          &bytes[900..1000],
        ];
        assert_eq!(
          split_xiph(&laced(packets), 30),
          Some(packets),
          "{first} {second}"
        );
      }
    }
    let packets = [&bytes[..30], &bytes[30..40], &bytes[40..300]];
    let mut wide = Vec::new();
    for packet in packets {
      wide.extend_from_slice(&(packet.len() as u16).to_be_bytes());
      wide.extend_from_slice(packet);
    }
    assert_eq!(split_xiph(&wide, 30), Some(packets));
  }

  /// **Lacing that does not hold its packets is refused**: an empty
  /// buffer, a count other than two, a length that never ends, packets
  /// shorter than their lengths.
  #[test]
  fn lacing_that_does_not_hold_its_packets_is_refused() {
    assert_eq!(split_xiph(&[], 30), None);
    assert_eq!(split_xiph(&[3, 1, 1, 0, 0, 0], 30), None);
    assert_eq!(split_xiph(&[2, 255, 255], 30), None);
    assert_eq!(split_xiph(&[2, 4, 4, 0, 0, 0], 30), None);
    // The first two packets' bytes exactly, and a third of none.
    assert_eq!(
      split_xiph(&[2, 1, 1, 7, 8], 30),
      Some([&[7][..], &[8][..], &[][..]])
    );
  }

  /// **A packet ends where its time and duration sum**, and nowhere where
  /// 64 bits do not hold the sum.
  #[test]
  fn a_packet_ends_where_its_time_and_duration_sum() {
    assert_eq!(Packet::new(&[], -312, 960).end(), Some(648));
    assert_eq!(Packet::new(&[], i64::MAX, 1).end(), None);
    assert_eq!(Packet::new(&[], 0, u64::MAX).end(), None);
    let offered = Packet::new(&[], -10, 4);
    assert_eq!(
      position(&offered, 5),
      Err(PacketRefusal::Unrepresentable {
        pts: -10,
        duration: 4
      })
    );
    assert_eq!(
      position(&offered, 6).map(|(position, end)| (position.get(), end)),
      Ok((0, -6))
    );
  }

  /// **Two clocks compare by the instant their ticks name.**
  #[test]
  fn clocks_compare_by_the_instant() {
    let audio = TickRate::new(48_000, 1);
    let video = TickRate::new(30_000, 1001);
    // One frame of 29.97 fps ends at 1601.6 samples of 48 kHz.
    assert!(audio.precedes(1601, &video, 1));
    assert!(!audio.precedes(1602, &video, 1));
    assert!(video.precedes(1, &audio, 1602));
    // A second is 48 000 samples, and thirty frames of 29.97 fps, not
    // twenty-nine.
    assert!(audio.spans(-10, 47_990, 1_000_000_000));
    assert!(!audio.spans(-10, 47_989, 1_000_000_000));
    assert!(video.spans(0, 30, 1_000_000_000));
    assert!(!video.spans(0, 29, 1_000_000_000));
    assert!(!audio.spans(i64::MIN, i64::MAX, u128::MAX));
    assert!(audio.spans(i64::MIN, i64::MAX, 1 << 60));
  }
}
