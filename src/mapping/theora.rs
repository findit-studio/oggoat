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
//! # The clock
//!
//! The stream's clock is its frame rate, `FRN` frames every `FRD`
//! seconds, two unsigned 32-bit terms. FFmpeg's reader reads each term
//! as a signed one, and takes a term past 2³¹ − 1 for none: it reads the
//! stream at 25 frames a second (`theora_header`, `oggparsetheora.c`
//! 94–101 in FFmpeg 9.0.1). A rate of such a term is refused by name
//! ([`HeaderRefusal::FrameRateTooLarge`]).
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
//! A frame lasts a tick at least: one that states no duration is counted
//! the one frame it is, as libavformat counts it before FFmpeg's writer
//! sees it (`guess_pkt_duration`, `libavformat/mux.c` 605–633 in FFmpeg
//! 9.0.1); one that states a duration of zero is refused by name
//! ([`PacketRefusal::FrameLastsNothing`]) — FFmpeg's zero is a duration
//! not known, which a caller says as such ([`Packet::without_duration`]).
//! A duration other than a tick is no page's to state: FFmpeg's reader
//! reads every frame as a tick long, and the muxer reports it
//! ([`crate::mux::Uncarried::FrameDurations`]).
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
//! A page states the position of the last packet it completes, and
//! FFmpeg's reader times the others from it in two ways
//! (`ogg_read_packet`, `ogg.c`, and the mapping's `packet` and `gptopts`
//! in `oggparsetheora.c` and `oggparsevp8.c`, FFmpeg 9.0.1): a page's
//! **first** packet at the time the page before it ends — unless that is
//! zero, which it takes for no time — and every **later** one, and the
//! first where the page before states no time, back from the page's own
//! position, a tick a frame shown. A stream's **last** page it times
//! forward instead, a tick a frame, from the page before. So:
//!
//! - a **key frame** has its page to itself, as FFmpeg's writer gives it
//!   (`ogg_buffer_data`, `oggenc.c` 224–236), and the frame after it opens
//!   the next page; the stream's first frame is alone on the first;
//! - a frame shown **after a gap** — more than a tick after the frame
//!   shown before it — is read at its time where it does not open its
//!   page: it is laid on the page of the frame before it, that page closed
//!   before that frame, or before the last piece of one laid across pages
//!   ([`crate::page::Placement::WithPrevious`]). Where the frame before it
//!   is the stream's first, on a page the reader times back from its own
//!   position ([`PacketRefusal::GapAfterFirstFrame`]), or is itself after
//!   a gap, and must open its page ([`PacketRefusal::GapAfterGap`]), no
//!   layout of the two has the gap read, and the frame is refused by name,
//!   with the tick after the frame before it: a packet of no bytes there,
//!   which repeats that frame, is in step with it, and the frame is taken
//!   after it — until one is written, every frame after the gap is refused
//!   the same. So is a frame after a gap longer than the page holds beside
//!   the end of the frame before it, [`super::GAP_FRAME_BYTES_MAX`] bytes
//!   ([`PacketRefusal::GapFrameTooLarge`]), naming the tick before it —
//!   a packet of no bytes there, which repeats the frame before, takes the
//!   gap instead;
//! - the stream **ends on a page of no packet**, after the page of its
//!   last frame: no page of frames is the last, which the reader would
//!   time forward, and read a gap on a tick early (see [the
//!   muxer](crate::mux), on the end).

use super::{
  Before, HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, end_of, frame_placement,
  frame_rate, split_xiph, takes_size,
};
use crate::page::GranulePosition;

/// The comment header's prefix: its packet type, and the codec's name.
pub const COMMENT_PREFIX: &[u8; 7] = b"\x81theora";

/// The most bytes a header packet has: the 16 bits FFmpeg's reader keeps
/// a header's length in ([`HeaderRefusal::TheoraHeaderTooLong`]).
pub(crate) const HEADER_PACKET_BYTES_MAX: usize = 65_535;

/// The bytes of an identification header.
pub(crate) const IDENTIFICATION_BYTES: usize = 42;

/// The least width of a picture: FFmpeg's decoder opens no narrower one.
const PICTURE_WIDTH_MIN: u32 = 18;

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
    if identification.len() != IDENTIFICATION_BYTES
      || &identification[..7] != b"\x80theora"
      || identification[7..9] != [3, 2]
    {
      return Err(HeaderRefusal::TheoraIdentification);
    }
    // A field's bytes, most significant first.
    let field = |at: core::ops::Range<usize>| {
      identification[at]
        .iter()
        .fold(0, |value, &byte| value << 8 | u32::from(byte))
    };
    let frame = [16 * field(10..12), 16 * field(12..14)];
    let picture = [field(14..17), field(17..20)];
    let offset = [field(20..21), field(21..22)];
    let (frames, seconds) = (field(22..26), field(26..30));
    let last = identification[IDENTIFICATION_BYTES - 1];
    let read = takes_size(frame[0], frame[1])
      // A picture within its frame, in its last block each way.
      && (0..2).all(|side| {
        offset[side] + picture[side] <= frame[side] && picture[side] + 16 > frame[side]
      })
      && picture[0] >= PICTURE_WIDTH_MIN
      && frames != 0
      && seconds != 0
      // Two bits of the pixel format, of which 1 is reserved, and three
      // reserved bits.
      && last >> 3 & 3 != 1
      && last & 7 == 0;
    if !read {
      return Err(HeaderRefusal::TheoraIdentification);
    }
    frame_rate(frames, seconds)?;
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
pub(crate) const fn is_key_frame(packet: &[u8]) -> Option<bool> {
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
  /// The last frame's presentation time and count, and what the next
  /// one's page needs of it.
  last: Option<(i64, u64, Before)>,
}

impl Timeline {
  /// The time a page's position states, in ticks: where the last frame
  /// it completes ends — the frames it counts, past the key frame and
  /// since it, each a tick, where a position counts a frame at its end.
  #[cfg(any(feature = "alloc", test))]
  pub(crate) fn ticks_through(&self, position: u64) -> i64 {
    let count = (position >> self.shift).saturating_add(position & ((1 << self.shift) - 1));
    i64::try_from(count)
      .unwrap_or(i64::MAX)
      .saturating_add(i64::from(!self.ends))
  }

  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    let key = is_key_frame(packet.data()).ok_or(PacketRefusal::TheoraNotAFrame)?;
    let pts = packet.pts();
    // A frame lasts a tick, or as long as it says; one that says no
    // time is refused, and one that does not know lasts a tick.
    let duration = match packet.duration() {
      None => 1,
      Some(0) => return Err(PacketRefusal::FrameLastsNothing { pts }),
      Some(duration) => duration,
    };
    let unrepresentable = PacketRefusal::Unrepresentable { pts, duration };
    let end = end_of(pts, duration).ok_or(unrepresentable)?;
    // The frame is counted where it is presented: FFmpeg's reader times
    // each packet as a frame of one tick, whatever its duration.
    let at = u64::try_from(pts).map_err(|_| unrepresentable)?;
    let count = if self.ends { at + 1 } else { at };
    let mut gap = false;
    if let Some((last, last_count, _)) = self.last {
      if count == last_count {
        return Err(PacketRefusal::FrameRepeated { pts });
      }
      if count < last_count {
        return Err(PacketRefusal::TimeWentBack { last, offered: pts });
      }
      gap = count > last_count + 1;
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
    // A frame a tick after the last is in step with it: no gap. The last
    // ends past its start, so the tick after it is a time.
    let bridge = self.last.map_or(pts, |(last, _, _)| last + 1);
    let placement = frame_placement(
      self.last.map(|(_, _, before)| before),
      key,
      gap,
      pts,
      bridge,
      packet.data().len(),
    )?;
    Ok((
      Self {
        key: Some(from),
        last: Some((
          pts,
          count,
          Before {
            first: self.last.is_none(),
            gap,
            key,
            unended: false,
            after_run: false,
          },
        )),
        ..*self
      },
      Placed {
        position,
        placement,
        start: pts,
        end,
        ends: false,
      },
    ))
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use std::{vec, vec::Vec};

  use super::*;
  use crate::page::Placement;

  /// An identification header of version 3.2.`revision`, `rate` frames a
  /// second, the key frame shift `shift`.
  pub(crate) fn identification(revision: u8, rate: (u32, u32), shift: u8) -> Vec<u8> {
    let mut header = vec![0; IDENTIFICATION_BYTES];
    header[..7].copy_from_slice(b"\x80theora");
    header[7..10].copy_from_slice(&[3, 2, revision]);
    // A frame of 10 by 8 blocks of 16 pixels, and a picture of all of it.
    (header[11], header[13]) = (10, 8);
    (header[16], header[19]) = (160, 128);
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

  /// **A frame rate past FFmpeg's terms is refused by name**, one that
  /// reduces within them too.
  #[test]
  fn a_frame_rate_past_ffmpegs_terms_is_refused() {
    let most = i32::MAX as u32;
    for (rate, taken) in [
      ((most, most), true),
      ((3_000_000_000, 100_000_000), false),
      ((1, most + 1), false),
    ] {
      let (numerator, denominator) = rate;
      assert_eq!(
        Headers::new(&identification(1, rate, 6), b"\x82theora").map(|headers| headers.tick_rate()),
        if taken {
          Ok(TickRate::new(numerator, denominator))
        } else {
          Err(HeaderRefusal::FrameRateTooLarge {
            numerator,
            denominator,
          })
        }
      );
    }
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
  /// identification header of another length, signature or version, a
  /// frame rate of a zero term, a frame of no size or of one FFmpeg does
  /// not take, a picture of no size or past its frame, the reserved pixel
  /// format or a reserved bit, and a setup header of another type.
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
    // A picture in its frame of 160 by 128, at an offset: the least and
    // the most there is room for, and a pixel less and more each way.
    let within = |width: u8, height: u8| {
      let mut header = good.clone();
      (header[16], header[19]) = (width, height);
      (header[20], header[21]) = (3, 5);
      Headers::new(&header, setup).map(|_| ())
    };
    for (width, height) in [(145, 113), (157, 123)] {
      assert_eq!(within(width, height), Ok(()));
    }
    for (width, height) in [(144, 113), (145, 112), (158, 123), (157, 124)] {
      assert_eq!(
        within(width, height),
        Err(HeaderRefusal::TheoraIdentification)
      );
    }
    // Pictures of 18 pixels across, and of 17.
    for (width, taken) in [(18, true), (17, false)] {
      let mut header = good.clone();
      (header[11], header[16]) = (2, width);
      assert_eq!(Headers::new(&header, setup).is_ok(), taken);
    }
    // A frame of 65 408 pixels by 3 952, and by 16 more: 2³¹ bytes as
    // FFmpeg counts them.
    for (blocks, taken) in [(247u16, true), (248, false)] {
      let mut header = good.clone();
      header[10..12].copy_from_slice(&4088u16.to_be_bytes());
      header[12..14].copy_from_slice(&blocks.to_be_bytes());
      header[14..17].copy_from_slice(&65_408u32.to_be_bytes()[1..]);
      header[17..20].copy_from_slice(&(u32::from(blocks) * 16).to_be_bytes()[1..]);
      assert_eq!(Headers::new(&header, setup).is_ok(), taken);
    }
    // The pixel formats, and a reserved bit.
    let last = good[IDENTIFICATION_BYTES - 1];
    for (bits, taken) in [
      (0, true),
      (1 << 3, false),
      (2 << 3, true),
      (3 << 3, true),
      (1, false),
    ] {
      assert_eq!(
        spoil(IDENTIFICATION_BYTES - 1, last & 0xE0 | bits).is_ok(),
        taken
      );
    }
    // The last three: a rate of a zero term, and a frame of no height.
    for (at, byte) in [
      (0, 0x81),
      (3, b'x'),
      (7, 4),
      (8, 1),
      (25, 0),
      (29, 0),
      (13, 0),
    ] {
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
    // A setup header FFmpeg's reader keeps behind its 16-bit length, and
    // one a byte longer, which it would keep as none.
    let mut long = b"\x82theora".to_vec();
    long.resize(HEADER_PACKET_BYTES_MAX, 0);
    assert!(Headers::new(&good, &long).is_ok());
    long.push(0);
    assert_eq!(
      Headers::new(&good, &long),
      Err(HeaderRefusal::TheoraHeaderTooLong { bytes: 65_536 })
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
  /// frames since below it**, a key frame alone on its page, the frame
  /// after it opening the next, and the frames after that sharing it.
  #[test]
  fn a_position_splits_at_the_shift() {
    let mut timeline = timeline(1, 6);
    let frames = [
      (KEY, 1 << 6, Placement::Alone),
      (INTER, 1 << 6 | 1, Placement::Opening),
      (&[][..], 1 << 6 | 2, Placement::Shared),
      (KEY, 4 << 6, Placement::Alone),
      (INTER, 4 << 6 | 1, Placement::Opening),
    ];
    for (index, (data, position, placement)) in frames.into_iter().enumerate() {
      let (next, placed) = timeline
        .place(&Packet::new(data, index as i64, 1))
        .expect("a frame in order");
      assert_eq!(placed.position.get(), position, "frame {index}");
      assert_eq!(placed.placement, placement, "frame {index}");
      assert_eq!(placed.end, index as i64 + 1);
      assert_eq!(timeline.ticks_through(position), placed.end);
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
    assert_eq!(timeline.ticks_through(0), placed.end);
    let (timeline, placed) = timeline
      .place(&Packet::new(INTER, 1, 1))
      .expect("the second");
    assert_eq!(placed.position.get(), 1);
    assert_eq!(timeline.ticks_through(1), placed.end);
  }

  /// **A frame is counted where it is presented**: one that states no
  /// duration is placed as one that states a tick, and so is one that
  /// states more, which only ends later; one that states no ticks is
  /// refused by name — where a position counts a frame at its end, and
  /// where at its start.
  #[test]
  fn a_frame_is_counted_where_it_is_presented() {
    for revision in [0, 1] {
      let mut stated = timeline(revision, 6);
      let mut unstated = timeline(revision, 6);
      let mut longer = timeline(revision, 6);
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
        let (next, placed) = longer
          .place(&Packet::new(data, pts, 3))
          .expect("a frame of three ticks");
        longer = next;
        assert_eq!(
          (placed.position, placed.placement, placed.end),
          (whole.position, whole.placement, pts + 3),
          "3.2.{revision}, frame {index}: three ticks"
        );
        assert_eq!(
          stated.place(&Packet::new(data, pts + 1, 0)),
          Err(PacketRefusal::FrameLastsNothing { pts: pts + 1 })
        );
      }
    }
  }

  /// **A frame after a gap shares a page with the packet before it**,
  /// which opens that page, so that FFmpeg's reader times it back from
  /// the page's position; the frames after it in step share it too, and
  /// a key frame after a gap has the frame after it open the next. Where
  /// the frame before is the stream's first, or itself after a gap, no
  /// page does, and the frame is refused by name; so is a frame after a
  /// gap longer than the page holds beside the end of the one before,
  /// whose gap a packet of no bytes at the tick before it takes. A
  /// refusal of the first two names the tick after the frame before it,
  /// and every frame after the gap is refused the same until a packet of
  /// no bytes there, which repeats that frame, has the frame taken.
  #[test]
  fn a_frame_after_a_gap_shares_a_page_with_the_frame_before_it() {
    let place =
      |timeline: Timeline, data: &[u8], pts: i64| timeline.place(&Packet::new(data, pts, 1));
    let (first, _) = place(timeline(1, 6), KEY, 0).expect("the first");
    // A key frame after the gap no less: the stream is not begun again.
    for (data, pts) in [(INTER, 5), (INTER, 6), (KEY, 7), (INTER, 8)] {
      assert_eq!(
        place(first, data, pts),
        Err(PacketRefusal::GapAfterFirstFrame { pts, bridge: 1 })
      );
    }
    let (bridged, _) = place(first, &[], 1).expect("a repeated frame");
    let (_, placed) = place(bridged, INTER, 5).expect("after the gap it names");
    assert_eq!(placed.position.get(), 1 << 6 | 5);
    assert_eq!(placed.placement, Placement::WithPrevious);
    let (timeline, _) = place(first, INTER, 1).expect("in step");
    let (timeline, placed) = place(timeline, INTER, 5).expect("after a gap");
    assert_eq!(placed.position.get(), 1 << 6 | 5);
    assert_eq!(placed.placement, Placement::WithPrevious);
    for pts in 9..12 {
      assert_eq!(
        place(timeline, INTER, pts),
        Err(PacketRefusal::GapAfterGap { pts, bridge: 6 })
      );
    }
    let (bridged, _) = place(timeline, &[], 6).expect("a repeated frame");
    let (_, placed) = place(bridged, INTER, 9).expect("after the gap it names");
    assert_eq!(
      (placed.position.get(), placed.placement),
      (1 << 6 | 9, Placement::WithPrevious)
    );
    let (timeline, placed) = place(timeline, INTER, 6).expect("in step");
    assert_eq!(placed.placement, Placement::Shared);
    let (timeline, placed) = place(timeline, KEY, 9).expect("a key frame after a gap");
    assert_eq!(
      (placed.position.get(), placed.placement),
      (10 << 6, Placement::WithPrevious)
    );
    let (timeline, placed) = place(timeline, INTER, 10).expect("in step");
    assert_eq!(placed.placement, Placement::Opening);
    // A frame after a gap as long as the page holds beside the frame
    // before it, and one a byte longer.
    let mut large = INTER.to_vec();
    large.resize(super::super::GAP_FRAME_BYTES_MAX, 0);
    let (_, placed) = place(timeline, &large, 13).expect("a frame as long as it may be");
    assert_eq!(placed.placement, Placement::WithPrevious);
    large.push(0);
    assert_eq!(
      place(timeline, &large, 13),
      Err(PacketRefusal::GapFrameTooLarge {
        pts: 13,
        bytes: 64_770,
        most: 64_769,
        bridge: 12
      })
    );
    // A packet of no bytes at the tick the refusal names takes the gap.
    let (timeline, placed) = place(timeline, &[], 12).expect("a repeated frame");
    assert_eq!(placed.placement, Placement::WithPrevious);
    let (_, placed) = place(timeline, &large, 13).expect("in step");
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
      Err(PacketRefusal::FrameRepeated { pts: 3 })
    );
    assert_eq!(
      timeline.place(&Packet::new(INTER, 1, 1)),
      Err(PacketRefusal::TimeWentBack {
        last: 3,
        offered: 1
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
        last: far - 1,
        offered: 0
      })
    );
  }
}
