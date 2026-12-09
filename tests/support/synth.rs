//! Headers and packets made by hand, each field from its specification:
//! what the multiplexer's laws write where no encoder is at hand.

/// An `OpusHead` of mapping family 0 (RFC 7845, section 5.1).
pub fn opus_head(channels: u8, pre_skip: u16) -> Vec<u8> {
  let mut head = b"OpusHead".to_vec();
  head.push(1);
  head.push(channels);
  head.extend_from_slice(&pre_skip.to_le_bytes());
  head.extend_from_slice(&48_000u32.to_le_bytes());
  head.extend_from_slice(&0i16.to_le_bytes());
  head.push(0);
  head
}

/// An Opus packet of one 20 ms CELT frame: 960 samples at 48 kHz (RFC
/// 6716, section 3.1: configuration 31, one frame).
pub fn opus_packet(seed: u64, len: usize) -> Vec<u8> {
  let mut packet = super::noise(len.max(1), seed);
  packet[0] = 0xF8;
  packet
}

/// The samples of the packet [`opus_packet`] makes.
pub const OPUS_PACKET_SAMPLES: u64 = 960;

/// A Vorbis identification header (the Vorbis I specification, 4.2.2).
pub fn vorbis_identification(channels: u8, sample_rate: u32) -> Vec<u8> {
  let mut header = b"\x01vorbis".to_vec();
  header.extend_from_slice(&0u32.to_le_bytes());
  header.push(channels);
  header.extend_from_slice(&sample_rate.to_le_bytes());
  header.extend_from_slice(&[0; 12]);
  header.push(0xB8);
  header.push(1);
  header
}

/// The opening of a Vorbis setup header, and `len` bytes of no meaning
/// after it: the writer reads no further.
pub fn vorbis_setup(len: usize) -> Vec<u8> {
  let mut header = b"\x05vorbis".to_vec();
  header.extend_from_slice(&super::noise(len, 5));
  header
}

/// The three packets as Xiph laces them into extradata.
pub fn xiph_laced(packets: [&[u8]; 3]) -> Vec<u8> {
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

/// A Vorbis audio packet: its first bit clear (the Vorbis I
/// specification, 4.3.1).
pub fn vorbis_packet(seed: u64, len: usize) -> Vec<u8> {
  let mut packet = super::noise(len.max(1), seed);
  packet[0] &= !1;
  packet
}

/// A FLAC frame's opening, and noise: the sync code and a stream of
/// blocks of one size (RFC 9639, section 9.1).
pub fn flac_frame(seed: u64, len: usize) -> Vec<u8> {
  let mut packet = super::noise(len.max(2), seed);
  packet[..2].copy_from_slice(&[0xFF, 0xF8]);
  packet
}

/// A FLAC STREAMINFO block's 34 bytes (RFC 9639, section 8.2).
pub fn flac_streaminfo(channels: u8, sample_rate: u32, bits: u8) -> Vec<u8> {
  let mut block = Vec::new();
  block.extend_from_slice(&4096u16.to_be_bytes());
  block.extend_from_slice(&4096u16.to_be_bytes());
  block.extend_from_slice(&[0; 6]);
  // 20 bits of sample rate, 3 of channels less one, 5 of bits less one,
  // 36 of samples, unknown.
  let packed =
    u64::from(sample_rate) << 44 | u64::from(channels - 1) << 41 | u64::from(bits - 1) << 36;
  block.extend_from_slice(&packed.to_be_bytes());
  block.extend_from_slice(&[0; 16]);
  assert_eq!(block.len(), 34);
  block
}

/// A Theora identification header of version 3.2.1 (the Theora
/// specification, 6.2).
pub fn theora_identification(
  width: u32,
  height: u32,
  frame_rate: (u32, u32),
  shift: u8,
) -> Vec<u8> {
  let mut header = b"\x80theora".to_vec();
  header.extend_from_slice(&[3, 2, 1]);
  header.extend_from_slice(&(width.div_ceil(16) as u16).to_be_bytes());
  header.extend_from_slice(&(height.div_ceil(16) as u16).to_be_bytes());
  header.extend_from_slice(&width.to_be_bytes()[1..]);
  header.extend_from_slice(&height.to_be_bytes()[1..]);
  header.extend_from_slice(&[0, 0]);
  header.extend_from_slice(&frame_rate.0.to_be_bytes());
  header.extend_from_slice(&frame_rate.1.to_be_bytes());
  header.extend_from_slice(&[0, 0, 1, 0, 0, 1]);
  header.push(0);
  header.extend_from_slice(&[0, 0, 0]);
  // Six bits of quality, five of the key frame shift, two of the pixel
  // format, three reserved.
  let packed = 32u16 << 10 | u16::from(shift) << 5;
  header.extend_from_slice(&packed.to_be_bytes());
  assert_eq!(header.len(), 42);
  header
}

/// The opening of a Theora setup header, and `len` bytes after it.
pub fn theora_setup(len: usize) -> Vec<u8> {
  let mut header = b"\x82theora".to_vec();
  header.extend_from_slice(&super::noise(len, 6));
  header
}

/// A Theora frame packet: its first bit clear, its second clear for a key
/// frame and set for one that is not (the Theora specification, 7.1).
pub fn theora_frame(key: bool, seed: u64, len: usize) -> Vec<u8> {
  let mut packet = super::noise(len.max(1), seed);
  packet[0] = packet[0] & 0x3F | if key { 0 } else { 0x40 };
  packet
}

/// A VP8 frame packet: the low bit of its first byte clear for a key
/// frame, the fifth set for a frame that is shown (RFC 6386, section
/// 9.1).
pub fn vp8_frame(key: bool, shown: bool, seed: u64, len: usize) -> Vec<u8> {
  let mut packet = super::noise(len.max(3), seed);
  packet[0] = packet[0] & !0x11 | u8::from(!key) | u8::from(shown) << 4;
  packet
}
