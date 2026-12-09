//! FLAC in Ogg (RFC 9639, section 10.1).
//!
//! # The headers
//!
//! Two. The first packet is the mapping's own, of 51 bytes: `0x7F FLAC`,
//! the mapping's version 1.0, the count of the header packets after it,
//! the `fLaC` signature, and the STREAMINFO block behind its block header
//! ([`StreamInfo::first_packet`]). It stands alone on the stream's first
//! page, which is so always 79 bytes. The second is the comment as a
//! metadata block of type 4, marked the last block, ending its page, so
//! that the first frame begins a fresh one. An encoder hands over the
//! STREAMINFO block as its extradata ([`StreamInfo::from_extradata`]).
//!
//! # The position
//!
//! The samples through a packet's end, at the stream's sample rate, each
//! packet one frame ([`Timeline`]). A packet that does not open with a
//! frame's sync code is refused by name
//! ([`PacketRefusal::FlacNotAFrame`]) — the packet of no bytes FFmpeg's
//! encoder ends with among them, which carries a STREAMINFO to rewrite
//! and no frame. Past the sync code a frame's header is not read: the
//! times are the caller's word, held only to going forward.

use super::{HeaderRefusal, Packet, PacketRefusal, Placed, TickRate, position};
use crate::page::Placement;

/// The bytes of a STREAMINFO block.
pub const STREAMINFO_BYTES: usize = 34;

/// The bytes of the mapping's first packet.
pub const FIRST_PACKET_BYTES: usize = 51;

/// The bytes of the block header a comment packet opens with.
pub const COMMENT_PREFIX_BYTES: usize = 4;

/// The most bytes a comment block holds: its length is 24 bits.
pub const COMMENT_BYTES_MAX: usize = 0x00FF_FFFF;

/// The block header of a comment of `bytes` bytes, the stream's last
/// metadata block: type 4, its flag set, and the length, most significant
/// byte first.
pub const fn comment_prefix(bytes: usize) -> Result<[u8; COMMENT_PREFIX_BYTES], HeaderRefusal> {
  if bytes > COMMENT_BYTES_MAX {
    return Err(HeaderRefusal::FlacCommentTooLong { bytes });
  }
  Ok([0x84, (bytes >> 16) as u8, (bytes >> 8) as u8, bytes as u8])
}

/// A stream's STREAMINFO block, judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamInfo {
  block: [u8; STREAMINFO_BYTES],
}

impl StreamInfo {
  /// The STREAMINFO block an encoder handed over: its 34 bytes bare, as
  /// FFmpeg's encoder hands them, or behind `fLaC` and the block's
  /// header, as Matroska stores them. Refused by name where it is neither
  /// or states no sample rate.
  pub fn from_extradata(extradata: &[u8]) -> Result<Self, HeaderRefusal> {
    let block = match extradata {
      // Matroska keeps the stream's other blocks behind this one.
      [b'f', b'L', b'a', b'C', kind, 0, 0, 34, stored @ ..] if kind & 0x7F == 0 => {
        stored.get(..STREAMINFO_BYTES)
      }
      bare => Some(bare),
    };
    let block: [u8; STREAMINFO_BYTES] = block
      .and_then(|block| block.try_into().ok())
      .ok_or(HeaderRefusal::FlacStreamInfo)?;
    let info = Self { block };
    if info.sample_rate() == 0 {
      return Err(HeaderRefusal::FlacStreamInfo);
    }
    Ok(info)
  }

  /// The sample rate: 20 bits from the block's tenth byte.
  pub const fn sample_rate(&self) -> u32 {
    (self.block[10] as u32) << 12 | (self.block[11] as u32) << 4 | (self.block[12] as u32) >> 4
  }

  /// The channels: three bits, less one.
  pub const fn channels(&self) -> u8 {
    ((self.block[12] >> 1) & 7) + 1
  }

  /// The stream's clock: its sample rate.
  pub const fn tick_rate(&self) -> TickRate {
    TickRate::new(self.sample_rate(), 1)
  }

  /// The mapping's first packet, which states that `headers` header
  /// packets follow it.
  pub fn first_packet(&self, headers: u16) -> [u8; FIRST_PACKET_BYTES] {
    let mut packet = [0; FIRST_PACKET_BYTES];
    packet[..5].copy_from_slice(b"\x7FFLAC");
    packet[5] = 1;
    packet[6] = 0;
    packet[7..9].copy_from_slice(&headers.to_be_bytes());
    packet[9..13].copy_from_slice(b"fLaC");
    // The STREAMINFO block's header: type 0, not the last, 34 bytes.
    packet[13..17].copy_from_slice(&[0, 0, 0, STREAMINFO_BYTES as u8]);
    packet[17..].copy_from_slice(&self.block);
    packet
  }

  /// The timeline of the stream this block opens.
  pub const fn timeline(&self) -> Timeline {
    Timeline { last: None }
  }
}

/// Whether a packet opens as a frame does: 15 bits of sync code, and the
/// bit that says whether its blocks are of one size (RFC 9639, section
/// 9.1).
pub const fn is_frame(packet: &[u8]) -> bool {
  matches!(packet, [0xFF, 0xF8 | 0xF9, ..])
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
    if !is_frame(packet.data()) {
      return Err(PacketRefusal::FlacNotAFrame);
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

  /// A STREAMINFO block of `channels` channels at `rate` Hz, 16 bits.
  pub(crate) fn streaminfo(channels: u8, rate: u32) -> [u8; STREAMINFO_BYTES] {
    let mut block = [0; STREAMINFO_BYTES];
    block[..4].copy_from_slice(&[0x10, 0x00, 0x10, 0x00]);
    block[10] = (rate >> 12) as u8;
    block[11] = (rate >> 4) as u8;
    block[12] = ((rate & 0xF) as u8) << 4 | (channels - 1) << 1;
    block[13] = 0xF0;
    block
  }

  /// **The extradata is the STREAMINFO block, bare or as Matroska stores
  /// it**, and its fields read as the format packs them.
  #[test]
  fn the_extradata_is_the_streaminfo_block() {
    let block = streaminfo(2, 44_100);
    let bare = StreamInfo::from_extradata(&block).expect("a bare block");
    assert_eq!(bare.sample_rate(), 44_100);
    assert_eq!(bare.channels(), 2);
    assert_eq!(bare.tick_rate(), TickRate::new(44_100, 1));
    for kind in [0x00, 0x80] {
      let mut stored: Vec<u8> = vec![b'f', b'L', b'a', b'C', kind, 0, 0, 34];
      stored.extend_from_slice(&block);
      // Matroska keeps the blocks after it too.
      stored.extend_from_slice(&[0x84, 0, 0, 0]);
      assert_eq!(StreamInfo::from_extradata(&stored), Ok(bare));
    }
    assert_eq!(
      StreamInfo::from_extradata(&streaminfo(8, 655_350)).map(|i| i.channels()),
      Ok(8)
    );
  }

  /// **Extradata that is no STREAMINFO block is refused by name**: of
  /// another length, bare; cut short behind its signature; or of no
  /// sample rate.
  #[test]
  fn extradata_that_is_no_streaminfo_block_is_refused() {
    let block = streaminfo(2, 44_100);
    for bytes in [&block[..33], &[0u8; 35][..], &[][..]] {
      assert_eq!(
        StreamInfo::from_extradata(bytes),
        Err(HeaderRefusal::FlacStreamInfo)
      );
    }
    let mut stored: Vec<u8> = vec![b'f', b'L', b'a', b'C', 0, 0, 0, 34];
    stored.extend_from_slice(&block[..30]);
    assert_eq!(
      StreamInfo::from_extradata(&stored),
      Err(HeaderRefusal::FlacStreamInfo)
    );
    assert_eq!(
      StreamInfo::from_extradata(&streaminfo(2, 0)),
      Err(HeaderRefusal::FlacStreamInfo)
    );
  }

  /// **The first packet is the mapping's 51 bytes**: the signature, the
  /// version, the count of headers, `fLaC`, and the block behind its
  /// header (RFC 9639, table 24).
  #[test]
  fn the_first_packet_is_the_mappings_51_bytes() {
    let block = streaminfo(1, 48_000);
    let packet = StreamInfo::from_extradata(&block)
      .expect("a block")
      .first_packet(1);
    assert_eq!(packet[..9], [0x7F, b'F', b'L', b'A', b'C', 1, 0, 0, 1]);
    assert_eq!(&packet[9..13], b"fLaC");
    assert_eq!(packet[13..17], [0, 0, 0, 34]);
    assert_eq!(packet[17..], block);
  }

  /// **A comment block's header states its type, that it is the last,
  /// and its length in 24 bits**, past which it is refused by name.
  #[test]
  fn a_comment_blocks_header_states_its_length() {
    assert_eq!(comment_prefix(0), Ok([0x84, 0, 0, 0]));
    assert_eq!(comment_prefix(0x01_02_03), Ok([0x84, 1, 2, 3]));
    assert_eq!(
      comment_prefix(COMMENT_BYTES_MAX),
      Ok([0x84, 0xFF, 0xFF, 0xFF])
    );
    assert_eq!(
      comment_prefix(COMMENT_BYTES_MAX + 1),
      Err(HeaderRefusal::FlacCommentTooLong {
        bytes: COMMENT_BYTES_MAX + 1
      })
    );
  }

  /// **A frame's position is the samples through its end.**
  #[test]
  fn a_position_is_the_samples_through_the_frames_end() {
    let timeline = StreamInfo::from_extradata(&streaminfo(2, 44_100))
      .expect("a block")
      .timeline();
    let (timeline, placed) = timeline
      .place(&Packet::new(&[0xFF, 0xF8], 0, 4608))
      .expect("the first");
    assert_eq!((placed.position.get(), placed.end), (4608, 4608));
    assert_eq!(
      timeline.place(&Packet::new(&[0xFF, 0xF8], 0, 4607)),
      Err(PacketRefusal::TimeWentBack {
        last: 4608,
        offered: 4607
      })
    );
  }

  /// **A packet that is not a frame is refused by name**: one of no
  /// bytes, as FFmpeg's encoder ends with, a metadata block, a sync code
  /// with its reserved bit set.
  #[test]
  fn a_packet_that_is_not_a_frame_is_refused() {
    let timeline = StreamInfo::from_extradata(&streaminfo(2, 44_100))
      .expect("a block")
      .timeline();
    for packet in [&[][..], &[0xFF], b"fLaC", &[0xFF, 0xFA, 0], &[0xFE, 0xF8]] {
      assert_eq!(
        timeline.place(&Packet::new(packet, 0, 4096)),
        Err(PacketRefusal::FlacNotAFrame),
        "{packet:?}"
      );
    }
    assert!(is_frame(&[0xFF, 0xF9]) && is_frame(&[0xFF, 0xF8, 0xC9]));
  }
}
