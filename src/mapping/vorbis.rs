//! Vorbis in Ogg (the Vorbis I specification, appendix A.2).
//!
//! # The headers
//!
//! Three. An encoder hands them over in one buffer, laced as Xiph laces
//! them ([`Headers::from_extradata`]): the identification header, a
//! comment header and the setup header. The identification header is
//! written alone on the stream's first page; the comment header —
//! `\x03vorbis`, this crate's comment and a framing bit, in the place of
//! the encoder's — and the setup header follow from the second page, the
//! setup ending its page, so that the first audio packet begins a fresh
//! one.
//!
//! # The position
//!
//! The samples through a packet's end, at the stream's sample rate: its
//! presentation time and its duration, as the encoder states them
//! ([`Timeline`]). A packet that is not an audio packet — empty, or its
//! first bit a header's — is refused by name
//! ([`PacketRefusal::VorbisNotAudio`]): a decoder passes over it, so its
//! samples are none. An audio packet's own block sizes are not read — they
//! lie behind the setup header's mode table — so the times are the
//! caller's word, held only to going forward.

use super::{HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, position, split_xiph};
use crate::page::Placement;

/// The comment header's prefix: its packet type, and the codec's name.
pub const COMMENT_PREFIX: &[u8; 7] = b"\x03vorbis";

/// The bytes of an identification header.
const IDENTIFICATION_BYTES: usize = 30;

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
      && &identification[..7] == b"\x01vorbis"
      // The version, the channels, the sample rate, and the framing bit.
      && identification[7..11] == [0; 4]
      && identification[11] != 0
      && identification[12..16] != [0; 4]
      && identification[29] & 1 == 1;
    if !opens {
      return Err(HeaderRefusal::VorbisIdentification);
    }
    if !setup.starts_with(b"\x05vorbis") {
      return Err(HeaderRefusal::VorbisSetup);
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

  /// The channels.
  pub const fn channels(&self) -> u8 {
    self.identification[11]
  }

  /// The sample rate, which is the stream's clock.
  pub const fn sample_rate(&self) -> u32 {
    u32::from_le_bytes([
      self.identification[12],
      self.identification[13],
      self.identification[14],
      self.identification[15],
    ])
  }

  /// The stream's clock: its sample rate.
  pub const fn tick_rate(&self) -> TickRate {
    TickRate::new(self.sample_rate(), 1)
  }

  /// The timeline of the stream these headers open.
  pub const fn timeline(&self) -> Timeline {
    Timeline { last: None }
  }
}

/// Whether a packet is an audio packet: one of a byte at least, its
/// first bit clear (the Vorbis I specification, 4.3.1).
pub const fn is_audio(packet: &[u8]) -> bool {
  matches!(packet, [first, ..] if *first & 1 == 0)
}

/// The position rule: the samples through a packet's end, going forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
  /// Where the last packet ended, in ticks.
  last: Option<i64>,
}

impl Timeline {
  /// Where `packet` lies, and the timeline after it.
  pub fn place(&self, packet: &Packet<'_>) -> Result<(Self, Placed), PacketRefusal> {
    if !is_audio(packet.data()) {
      return Err(PacketRefusal::VorbisNotAudio);
    }
    let (position, end) = position(packet, 0)?;
    if let Some(last) = self.last
      && end < last
    {
      return Err(PacketRefusal::TimeWentBack { last, offered: end });
    }
    Ok((
      Self { last: Some(end) },
      Placed {
        position,
        placement: Placement::Shared,
        end,
      },
    ))
  }
}

#[cfg(all(test, feature = "alloc"))]
pub(crate) mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// An identification header of `channels` channels at `rate` Hz.
  pub(crate) fn identification(channels: u8, rate: u32) -> Vec<u8> {
    let mut header = vec![0; IDENTIFICATION_BYTES];
    header[..7].copy_from_slice(b"\x01vorbis");
    header[11] = channels;
    header[12..16].copy_from_slice(&rate.to_le_bytes());
    header[28] = 0xB8;
    header[29] = 1;
    header
  }

  /// **The extradata's first and third packets are the stream's
  /// headers**, and its second, the encoder's comment, is left behind.
  #[test]
  fn the_extradata_gives_the_identification_and_setup_headers() {
    let first = identification(2, 44_100);
    let setup = b"\x05vorbis and the codebooks";
    let mut extradata = vec![2, 30, 9];
    extradata.extend_from_slice(&first);
    extradata.extend_from_slice(b"\x03vorbis--");
    extradata.extend_from_slice(setup);
    let headers = Headers::from_extradata(&extradata).expect("three headers");
    assert_eq!(headers.identification(), first);
    assert_eq!(headers.setup(), setup);
    // The encoder's comment header is not written, and is not lost.
    assert_eq!(headers.encoder_comment(), Some(&b"\x03vorbis--"[..]));
    assert_eq!(
      Headers::new(&first, setup).map(|apart| apart.encoder_comment()),
      Ok(None)
    );
    assert_eq!(headers.channels(), 2);
    assert_eq!(headers.sample_rate(), 44_100);
    assert_eq!(headers.tick_rate(), TickRate::new(44_100, 1));
  }

  /// **Headers a reader would not open are refused by name**: extradata
  /// that is not three packets, an identification header of another
  /// length, signature or version, of no channel, of no rate or of no
  /// framing bit, and a setup header of another type.
  #[test]
  fn headers_a_reader_would_not_open_are_refused() {
    let setup = b"\x05vorbis";
    assert_eq!(
      Headers::from_extradata(&[1, 2, 3]),
      Err(HeaderRefusal::XiphHeaders)
    );
    let good = identification(1, 8000);
    assert!(Headers::new(&good, setup).is_ok());
    let spoil = |at: usize, byte: u8| {
      let mut header = good.clone();
      header[at] = byte;
      Headers::new(&header, setup).map(|_| ())
    };
    for (at, byte) in [(0, 3), (6, b'z'), (7, 1), (11, 0), (29, 0)] {
      assert_eq!(
        spoil(at, byte),
        Err(HeaderRefusal::VorbisIdentification),
        "{at}"
      );
    }
    assert_eq!(
      Headers::new(&identification(1, 0), setup),
      Err(HeaderRefusal::VorbisIdentification)
    );
    assert_eq!(
      Headers::new(&good[..29], setup),
      Err(HeaderRefusal::VorbisIdentification)
    );
    assert_eq!(
      Headers::new(&good, b"\x03vorbis"),
      Err(HeaderRefusal::VorbisSetup)
    );
  }

  /// **A packet's position is the samples through its end**, and a packet
  /// that ends before the last, or before the stream's zero, is refused
  /// by name.
  #[test]
  fn a_position_is_the_samples_through_the_packets_end() {
    let header = identification(2, 48_000);
    let timeline = Headers::new(&header, b"\x05vorbis")
      .expect("headers")
      .timeline();
    let (timeline, placed) = timeline
      .place(&Packet::new(&[0], -128, 128))
      .expect("the first");
    assert_eq!((placed.position.get(), placed.end), (0, 0));
    let (timeline, placed) = timeline
      .place(&Packet::new(&[0], 0, 576))
      .expect("the second");
    assert_eq!(placed.position.get(), 576);
    assert_eq!(placed.placement, Placement::Shared);
    assert_eq!(
      timeline.place(&Packet::new(&[0], 0, 575)),
      Err(PacketRefusal::TimeWentBack {
        last: 576,
        offered: 575
      })
    );
    assert_eq!(
      timeline.place(&Packet::new(&[0], -3, 2)),
      Err(PacketRefusal::Unrepresentable {
        pts: -3,
        duration: 2
      })
    );
    // An equal end is a packet of no sample, which the first one is.
    assert!(timeline.place(&Packet::new(&[0], 576, 0)).is_ok());
  }

  /// **A packet a decoder passes over is refused by name**: one of no
  /// bytes, and a header among the audio.
  #[test]
  fn a_packet_that_is_not_audio_is_refused() {
    let timeline = Headers::new(&identification(2, 44_100), b"\x05vorbis")
      .expect("headers")
      .timeline();
    for packet in [&[][..], &[1], b"\x05vorbis"] {
      assert_eq!(
        timeline.place(&Packet::new(packet, 0, 64)),
        Err(PacketRefusal::VorbisNotAudio)
      );
    }
    assert!(is_audio(&[0xFE]) && !is_audio(&[0xFF]));
  }
}
