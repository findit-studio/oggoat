//! Theora in Ogg (the Theora specification, appendix A.2).
//!
//! # The headers
//!
//! Three, handed over in one buffer as Vorbis's are
//! ([`Headers::from_extradata`]): the identification header, a comment
//! header and the setup header. The identification header is written
//! alone on the stream's first page; the comment header — `\x81theora`
//! and this crate's comment, with no framing bit, in the place of the
//! encoder's — and the setup header follow from the second page, the
//! setup ending its page.
//!
//! # The position
//!
//! A position is two counts in one field, split at the shift the
//! identification header states (`KFGSHIFT`): above it, the count of
//! frames through the last key frame; below it, the frames since
//! (appendix A.2.3). The stream's clock is its frame rate, and a frame
//! that ends at `t` ticks is the `t`-th frame — from a stream of version
//! 3.2.1 on; before it the counts are of the frame's start, as FFmpeg's
//! writer has them (`ogg_write_packet_internal`, `oggenc.c` 721–732 in
//! FFmpeg 9.0.1).
//!
//! A frame lasts a tick at least: one that states no duration, or a
//! duration of zero, is counted the one frame it is, as libavformat
//! counts it before FFmpeg's writer sees it (`guess_pkt_duration`,
//! `libavformat/mux.c` 605–633 in FFmpeg 9.0.1).
//!
//! Whether a frame is a key frame is the packet's own word: its second
//! bit clear, of a packet that holds a frame at all (section 7.1). A
//! packet of no bytes repeats the frame before it, and is no key frame.
//! What the field cannot state is refused by name: a stream that opens on
//! a frame that is not a key frame ([`PacketRefusal::StartsOnInterFrame`]),
//! a frame further from its key frame than the shift counts
//! ([`PacketRefusal::KeyFrameDistance`]), a frame that ends where the one
//! before it did ([`PacketRefusal::FrameRepeated`]).
//!
//! # The page
//!
//! A key frame has its page to itself, and so has a frame that ends more
//! than a tick after the one before it: a page states the position of
//! its last packet alone, and a reader finds a key frame, or the time
//! after a gap, by a page that states it (`ogg_buffer_data`, `oggenc.c`
//! 224–236).

use super::{
  HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, end_of, position_of, split_xiph,
};
use crate::page::{GranulePosition, Placement};

/// The comment header's prefix: its packet type, and the codec's name.
pub const COMMENT_PREFIX: &[u8; 7] = b"\x81theora";

/// The most bytes a header packet has: the 16 bits FFmpeg's reader keeps
/// a header's length in ([`HeaderRefusal::TheoraHeaderTooLong`]).
pub const HEADER_PACKET_BYTES_MAX: usize = 65_535;

/// The bytes of an identification header.
const IDENTIFICATION_BYTES: usize = 42;

/// A stream's identification and setup headers, judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Headers<'a> {
  identification: &'a [u8],
  setup: &'a [u8],
  /// The encoder's own comment header, where the extradata held one.
  encoder_comment: Option<&'a [u8]>,
}

impl<'a> Headers<'a> {
  /// The headers in an encoder's extradata, as FFmpeg's hand them: three
  /// packets in Xiph's lacing, or behind 16-bit lengths. The comment
  /// header among them is the encoder's own, and is not written — the
  /// track's comment is, in its place: it is kept where it can be read
  /// ([`Self::encoder_comment`]).
  pub fn from_extradata(extradata: &'a [u8]) -> Result<Self, HeaderRefusal> {
    let [identification, comment, setup] =
      split_xiph(extradata, IDENTIFICATION_BYTES).ok_or(HeaderRefusal::XiphHeaders)?;
    let mut headers = Self::new(identification, setup)?;
    headers.encoder_comment = Some(comment);
    Ok(headers)
  }

  /// The identification header and the setup header, each a packet.
  pub fn new(identification: &'a [u8], setup: &'a [u8]) -> Result<Self, HeaderRefusal> {
    let opens = identification.len() == IDENTIFICATION_BYTES
      && &identification[..7] == b"\x80theora"
      // Version 3.2, and a frame rate of two terms.
      && identification[7..9] == [3, 2]
      && identification[22..26] != [0; 4]
      && identification[26..30] != [0; 4];
    if !opens {
      return Err(HeaderRefusal::TheoraIdentification);
    }
    if !setup.starts_with(b"\x82theora") {
      return Err(HeaderRefusal::TheoraSetup);
    }
    if setup.len() > HEADER_PACKET_BYTES_MAX {
      return Err(HeaderRefusal::TheoraHeaderTooLong { bytes: setup.len() });
    }
    Ok(Self {
      identification,
      setup,
      encoder_comment: None,
    })
  }

  /// The identification header packet.
  pub const fn identification(&self) -> &'a [u8] {
    self.identification
  }

  /// The setup header packet.
  pub const fn setup(&self) -> &'a [u8] {
    self.setup
  }

  /// The comment header packet the extradata held: the encoder's own,
  /// which no page of the stream holds. `None` of headers given apart
  /// ([`Self::new`]).
  pub const fn encoder_comment(&self) -> Option<&'a [u8]> {
    self.encoder_comment
  }

  /// The stream's clock: its frame rate, `FRN` frames every `FRD`
  /// seconds.
  pub const fn tick_rate(&self) -> TickRate {
    let id = self.identification;
    TickRate::new(
      u32::from_be_bytes([id[22], id[23], id[24], id[25]]),
      u32::from_be_bytes([id[26], id[27], id[28], id[29]]),
    )
  }

  /// The shift: the bits of a position that count the frames since a key
  /// frame.
  pub const fn key_frame_shift(&self) -> u8 {
    (self.identification[40] & 3) << 3 | self.identification[41] >> 5
  }

  /// Whether a position counts a frame at its end: a stream of version
  /// 3.2.1 or later.
  pub const fn counts_frame_ends(&self) -> bool {
    self.identification[9] >= 1
  }

  /// The timeline of the stream these headers open.
  pub const fn timeline(&self) -> Timeline {
    Timeline {
      shift: self.key_frame_shift(),
      ends: self.counts_frame_ends(),
      key: None,
      last: None,
    }
  }
}

/// Whether a data packet holds a key frame, by its own first byte: `None`
/// where that byte says it is a header.
pub const fn is_key_frame(packet: &[u8]) -> Option<bool> {
  match packet {
    // A packet of no bytes repeats the frame before it.
    [] => Some(false),
    [first, ..] if *first & 0x80 != 0 => None,
    [first, ..] => Some(*first & 0x40 == 0),
  }
}

/// The position rule: see [the module](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
  shift: u8,
  /// Whether a position counts a frame at its end.
  ends: bool,
  /// The count of the last key frame.
  key: Option<u64>,
  /// The count of the last frame.
  last: Option<u64>,
}

impl Timeline {
  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let key = is_key_frame(packet.data()).ok_or(PacketRefusal::TheoraNotAFrame)?;
    // A frame lasts a tick at least: one that states no duration, or one
    // of zero, is the one frame it is.
    let duration = packet.duration().unwrap_or(1).max(1);
    let unrepresentable = PacketRefusal::Unrepresentable {
      pts: packet.pts(),
      duration,
    };
    let end = end_of(packet.pts(), duration).ok_or(unrepresentable)?;
    let ended = position_of(end, 0).ok_or(unrepresentable)?;
    let count = if self.ends {
      ended.get()
    } else {
      u64::try_from(packet.pts()).map_err(|_| unrepresentable)?
    };
    if let Some(last) = self.last {
      if count == last {
        return Err(PacketRefusal::FrameRepeated { end });
      }
      if count < last {
        // Each count is a position's or a presentation time's, and so
        // within 63 bits: neither is made of a sum that could pass them.
        return Err(PacketRefusal::TimeWentBack {
          last: last as i64,
          offered: count as i64,
        });
      }
    }
    let from = if key {
      count
    } else {
      self.key.ok_or(PacketRefusal::StartsOnInterFrame)?
    };
    let since = count - from;
    let most = (1u64 << self.shift) - 1;
    if since > most {
      return Err(PacketRefusal::KeyFrameDistance {
        frames: since,
        most,
      });
    }
    // The key frame's count has the bits above the shift, less the sign.
    if from > GranulePosition::MAX.get() >> self.shift {
      return Err(unrepresentable);
    }
    let position = GranulePosition::new(from << self.shift | since).ok_or(unrepresentable)?;
    let alone = key || self.last.is_none_or(|last| count > last + 1);
    Ok((
      Self {
        key: Some(from),
        last: Some(count),
        ..*self
      },
      Placed {
        position,
        placement: if alone {
          Placement::Alone
        } else {
          Placement::Shared
        },
        start: packet.pts(),
        end,
      },
    ))
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// An identification header of version 3.2.`revision`, `rate` frames a
  /// second, the key frame shift `shift`.
  pub(crate) fn identification(revision: u8, rate: (u32, u32), shift: u8) -> Vec<u8> {
    let mut header = vec![0; IDENTIFICATION_BYTES];
    header[..7].copy_from_slice(b"\x80theora");
    header[7..10].copy_from_slice(&[3, 2, revision]);
    header[22..26].copy_from_slice(&rate.0.to_be_bytes());
    header[26..30].copy_from_slice(&rate.1.to_be_bytes());
    header[40] = shift >> 3;
    header[41] = shift << 5;
    header
  }

  const KEY: &[u8] = &[0x00, 1, 2];
  const INTER: &[u8] = &[0x40, 1, 2];

  fn timeline(revision: u8, shift: u8) -> Timeline {
    let header = identification(revision, (30, 1), shift);
    Headers::new(&header, b"\x82theora")
      .expect("headers")
      .timeline()
  }

  /// **The identification header states the clock and the shift**, each
  /// where the format packs it.
  #[test]
  fn the_identification_header_states_the_clock_and_the_shift() {
    for shift in [0u8, 1, 6, 31] {
      let header = identification(1, (30_000, 1001), shift);
      let headers = Headers::new(&header, b"\x82theora").expect("headers");
      assert_eq!(headers.key_frame_shift(), shift);
      assert_eq!(headers.tick_rate(), TickRate::new(30_000, 1001));
      assert!(headers.counts_frame_ends());
    }
    let old = identification(0, (25, 1), 6);
    assert!(
      !Headers::new(&old, b"\x82theora")
        .expect("headers")
        .counts_frame_ends()
    );
  }

  /// **The encoder's comment header is not written, and is not lost**:
  /// extradata's three packets give the two that are written and the one
  /// that is not, where a caller can read it.
  #[test]
  fn the_extradata_keeps_the_encoders_comment_header() {
    let first = identification(1, (25, 1), 6);
    let setup = b"\x82theora and the tables";
    let mut extradata = vec![2, 42, 9];
    extradata.extend_from_slice(&first);
    extradata.extend_from_slice(b"\x81theora--");
    extradata.extend_from_slice(setup);
    let headers = Headers::from_extradata(&extradata).expect("three headers");
    assert_eq!(headers.identification(), first);
    assert_eq!(headers.setup(), setup);
    assert_eq!(headers.encoder_comment(), Some(&b"\x81theora--"[..]));
    assert_eq!(
      Headers::new(&first, setup).map(|apart| apart.encoder_comment()),
      Ok(None)
    );
  }

  /// **Headers a reader would not open are refused by name**: an
  /// identification header of another length, another signature or version, a frame rate of
  /// a zero term, and a setup header of another type.
  #[test]
  fn headers_a_reader_would_not_open_are_refused() {
    let good = identification(1, (25, 1), 6);
    let setup = b"\x82theora";
    assert!(Headers::new(&good, setup).is_ok());
    let spoil = |at: usize, byte: u8| {
      let mut header = good.clone();
      header[at] = byte;
      Headers::new(&header, setup).map(|_| ())
    };
    for (at, byte) in [(0, 0x81), (3, b'x'), (7, 4), (8, 1), (25, 0), (29, 0)] {
      assert_eq!(
        spoil(at, byte),
        Err(HeaderRefusal::TheoraIdentification),
        "{at}"
      );
    }
    assert_eq!(
      Headers::new(&good[..41], setup),
      Err(HeaderRefusal::TheoraIdentification)
    );
    assert_eq!(
      Headers::new(&good, b"\x81theora"),
      Err(HeaderRefusal::TheoraSetup)
    );
    assert_eq!(
      Headers::from_extradata(&[2, 200, 1]),
      Err(HeaderRefusal::XiphHeaders)
    );
    // Behind 16-bit lengths, as FFmpeg's encoder hands them: whole, the
    // three; with bytes after the third, refused, not cut short of them.
    let mut wide = Vec::new();
    for packet in [&good[..], b"\x81theora", setup] {
      wide.extend_from_slice(&(packet.len() as u16).to_be_bytes());
      wide.extend_from_slice(packet);
    }
    assert!(Headers::from_extradata(&wide).is_ok());
    wide.extend_from_slice(b"eleven byte");
    assert_eq!(
      Headers::from_extradata(&wide),
      Err(HeaderRefusal::XiphHeaders)
    );
  }

  /// **A position is the key frame's count above the shift and the
  /// frames since below it**, a key frame alone on its page and the
  /// frames after it sharing theirs.
  #[test]
  fn a_position_splits_at_the_shift() {
    let mut timeline = timeline(1, 6);
    let frames = [
      (KEY, 1 << 6, Placement::Alone),
      (INTER, 1 << 6 | 1, Placement::Shared),
      (&[][..], 1 << 6 | 2, Placement::Shared),
      (KEY, 4 << 6, Placement::Alone),
      (INTER, 4 << 6 | 1, Placement::Shared),
    ];
    for (index, (data, position, placement)) in frames.into_iter().enumerate() {
      let (next, placed) = timeline
        .place(&Packet::new(data, index as i64, 1))
        .expect("a frame in order");
      assert_eq!(placed.position.get(), position, "frame {index}");
      assert_eq!(placed.placement, placement, "frame {index}");
      assert_eq!(placed.end, index as i64 + 1);
      timeline = next;
    }
  }

  /// **Before version 3.2.1 a position counts a frame at its start**: the
  /// first frame is frame zero.
  #[test]
  fn an_old_stream_counts_a_frame_at_its_start() {
    let timeline = timeline(0, 6);
    let (timeline, placed) = timeline.place(&Packet::new(KEY, 0, 1)).expect("the first");
    assert_eq!(placed.position.get(), 0);
    let (_, placed) = timeline
      .place(&Packet::new(INTER, 1, 1))
      .expect("the second");
    assert_eq!(placed.position.get(), 1);
  }

  /// **A frame lasts a tick, whatever it states**: one that states no
  /// duration, and one that states a duration of no ticks, are each the
  /// one frame they are, placed as a frame that states a tick is — where
  /// a position counts a frame at its end, and where at its start.
  #[test]
  fn a_frame_that_states_no_tick_is_one_frame() {
    for revision in [0, 1] {
      let mut stated = timeline(revision, 6);
      let mut unstated = timeline(revision, 6);
      let mut zero = timeline(revision, 6);
      for (index, data) in [KEY, INTER, INTER, KEY, INTER].into_iter().enumerate() {
        let pts = index as i64;
        let (next, whole) = stated
          .place(&Packet::new(data, pts, 1))
          .expect("a frame of a tick");
        stated = next;
        let (next, placed) = unstated
          .place(&Packet::without_duration(data, pts))
          .expect("a frame that states no duration");
        unstated = next;
        assert_eq!(placed, whole, "3.2.{revision}, frame {index}: no duration");
        let (next, placed) = zero
          .place(&Packet::new(data, pts, 0))
          .expect("a frame of no ticks");
        zero = next;
        assert_eq!(placed, whole, "3.2.{revision}, frame {index}: no ticks");
      }
    }
  }

  /// **A frame after a gap has its page to itself**, so that a page
  /// states its time.
  #[test]
  fn a_frame_after_a_gap_lies_alone() {
    let timeline = timeline(1, 6);
    let (timeline, _) = timeline.place(&Packet::new(KEY, 0, 1)).expect("the first");
    let (timeline, placed) = timeline
      .place(&Packet::new(INTER, 5, 1))
      .expect("after a gap");
    assert_eq!(placed.position.get(), 1 << 6 | 5);
    assert_eq!(placed.placement, Placement::Alone);
    let (_, placed) = timeline.place(&Packet::new(INTER, 6, 1)).expect("in step");
    assert_eq!(placed.placement, Placement::Shared);
  }

  /// **What the field cannot state is refused by name**: a header among
  /// the frames, a stream opening on a frame that is not a key frame, a
  /// frame past the shift's count, a frame that ends where the last did
  /// or before it — each leaving the timeline as it was.
  #[test]
  fn what_the_field_cannot_state_is_refused() {
    let fresh = timeline(1, 2);
    assert_eq!(
      fresh.place(&Packet::new(&[0x80], 0, 1)),
      Err(PacketRefusal::TheoraNotAFrame)
    );
    assert_eq!(
      fresh.place(&Packet::new(INTER, 0, 1)),
      Err(PacketRefusal::StartsOnInterFrame)
    );
    assert_eq!(
      fresh.place(&Packet::new(&[], 0, 1)),
      Err(PacketRefusal::StartsOnInterFrame)
    );
    let mut timeline = fresh;
    for index in 0..4 {
      let data = if index == 0 { KEY } else { INTER };
      timeline = timeline
        .place(&Packet::new(data, index, 1))
        .expect("within the shift")
        .0;
    }
    assert_eq!(
      timeline.place(&Packet::new(INTER, 4, 1)),
      Err(PacketRefusal::KeyFrameDistance { frames: 4, most: 3 })
    );
    assert_eq!(
      timeline.place(&Packet::new(INTER, 3, 1)),
      Err(PacketRefusal::FrameRepeated { end: 4 })
    );
    assert_eq!(
      timeline.place(&Packet::new(INTER, 1, 1)),
      Err(PacketRefusal::TimeWentBack {
        last: 4,
        offered: 2
      })
    );
    assert!(timeline.place(&Packet::new(KEY, 4, 1)).is_ok());
  }

  /// **A refusal at the far end of the clock is a refusal, not an
  /// overflow**: a frame counted before the last one is named with the
  /// two counts, whatever its own time and duration sum to — in a stream
  /// that counts a frame at its start, where a frame's end may lie 2⁶³
  /// ticks past its count, and in one that counts it at its end.
  #[test]
  fn a_refusal_at_the_far_end_of_the_clock_does_not_overflow() {
    let far = (1i64 << 57) - 1;
    let (old, _) = timeline(0, 6)
      .place(&Packet::new(KEY, far, 1))
      .expect("the first");
    assert_eq!(
      old.place(&Packet::new(INTER, 0, i64::MAX as u64)),
      Err(PacketRefusal::TimeWentBack {
        last: far,
        offered: 0
      })
    );
    assert_eq!(
      old.place(&Packet::new(INTER, i64::MAX, 1)),
      Err(PacketRefusal::Unrepresentable {
        pts: i64::MAX,
        duration: 1
      })
    );
    let (new, _) = timeline(1, 6)
      .place(&Packet::new(KEY, far - 1, 1))
      .expect("the first");
    assert_eq!(
      new.place(&Packet::new(INTER, i64::MIN, i64::MAX as u64)),
      Err(PacketRefusal::Unrepresentable {
        pts: i64::MIN,
        duration: i64::MAX as u64
      })
    );
    assert_eq!(
      new.place(&Packet::new(INTER, 0, 1)),
      Err(PacketRefusal::TimeWentBack {
        last: far,
        offered: 1
      })
    );
  }
}
