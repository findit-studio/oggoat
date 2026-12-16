//! Headers and packets made by hand, each field from its specification:
//! what the multiplexer's laws write where no encoder is at hand.

/// An `OpusHead` of mapping family 0 (RFC 7845, section 5.1), its
/// output gain −5.5 dB: no field is zero for a writer to leave so.
pub fn opus_head(channels: u8, pre_skip: u16) -> Vec<u8> {
  let mut head = b"OpusHead".to_vec();
  head.push(1);
  head.push(channels);
  head.extend_from_slice(&pre_skip.to_le_bytes());
  head.extend_from_slice(&48_000u32.to_le_bytes());
  head.extend_from_slice(&(-1408i16).to_le_bytes());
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

/// A writer of bits, from each byte's least significant up, as Vorbis
/// packs its headers (the Vorbis I specification, 2.1.4).
struct Bits {
  bytes: Vec<u8>,
  bits: u64,
}

impl Bits {
  /// The low `count` bits of `value`, as many at a step as the open byte
  /// takes: Miri walks every step.
  fn put(&mut self, mut value: u64, count: u32) -> &mut Self {
    let mut left = count;
    while left > 0 {
      let used = (self.bits % 8) as u32;
      if used == 0 {
        self.bytes.push(0);
      }
      let take = left.min(8 - used);
      let low = (value & ((1 << take) - 1)) as u8;
      *self.bytes.last_mut().expect("a byte") |= low << used;
      value >>= take;
      left -= take;
      self.bits += u64::from(take);
    }
    self
  }
}

/// The sizes of the short block and the long of the streams
/// [`vorbis_identification`] opens, and the modes [`vorbis_setup`] states:
/// the first of the short block, the second of the long.
pub const VORBIS_BLOCKS: [u64; 2] = [256, 2048];

/// A Vorbis setup header a decoder reads through (the Vorbis I
/// specification, 4.2.4), of `len` bytes or a few more: one codebook,
/// whose codeword lengths are `len` bytes of noise; one time placeholder;
/// one floor, of type 1 and no partition; one residue; one mapping; and
/// two modes, the first of the short block and the second of the long.
pub fn vorbis_setup(len: usize) -> Vec<u8> {
  vorbis_setup_of(len, 16, &[false, true])
}

/// The same of a residue in partitions of `partition` values, and of a mode
/// for each of `modes`, of the long block or the short.
pub fn vorbis_setup_of(len: usize, partition: u64, modes: &[bool]) -> Vec<u8> {
  let mut out = Bits {
    bytes: b"\x05vorbis".to_vec(),
    bits: 7 * 8,
  };
  // One codebook: its pattern, one dimension, its entries, neither
  // ordered nor sparse, five bits of length an entry, no lookup table.
  let entries = (len * 8 / 5).max(1) as u64;
  out
    .put(0, 8)
    .put(0x56_43_42, 24)
    .put(1, 16)
    .put(entries, 24);
  out.put(0, 1).put(0, 1);
  // The lengths are noise, so they are laid a byte at a step, and the
  // bits of the last entry that are short of one after them.
  let lengths = entries * 5;
  for &byte in &super::noise((lengths / 8) as usize, 5) {
    out.put(u64::from(byte), 8);
  }
  out.put(0x15, (lengths % 8) as u32);
  out.put(0, 4);
  // One time placeholder, of zero.
  out.put(0, 6).put(0, 16);
  // One floor of type 1: no partition, a multiplier, a range.
  out.put(0, 6).put(1, 16).put(0, 5).put(1, 2).put(7, 4);
  // One residue of type 0: its begin, end and partition size, one
  // classification, a class book, a cascade of no pass.
  out.put(0, 6).put(0, 16);
  out.put(0, 24).put(32, 24).put(partition - 1, 24);
  out.put(0, 6).put(0, 8);
  out.put(0, 3).put(0, 1);
  // One mapping of type 0: one submap, no coupling, its reserved bits,
  // a time placeholder, the floor and the residue.
  out.put(0, 6).put(0, 16).put(0, 1).put(0, 1).put(0, 2);
  out.put(0, 8).put(0, 8).put(0, 8);
  // The modes: the block flag, the window and the transform, each zero,
  // and the mapping. Then the framing bit.
  out.put(modes.len() as u64 - 1, 6);
  for &long in modes {
    out.put(u64::from(long), 1).put(0, 16).put(0, 16).put(0, 8);
  }
  out.put(1, 1);
  out.bytes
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

/// A Vorbis audio packet of the long block or the short, `long`, after one
/// of the long block or the short, `after_long`: its first bit clear, the
/// next the mode, of the two [`vorbis_setup`] states, and the one after
/// it, which says of a long block whether the block before it was long
/// (the Vorbis I specification, 4.3.1).
pub fn vorbis_packet(after_long: bool, long: bool, seed: u64, len: usize) -> Vec<u8> {
  let mut packet = super::noise(len.max(1), seed);
  packet[0] = packet[0] & !7 | u8::from(long) << 1 | u8::from(after_long) << 2;
  packet
}

/// The samples a Vorbis packet gives after the one before it: a quarter
/// of each one's block (the Vorbis I specification, 4.3.8).
pub fn vorbis_samples(previous_long: bool, long: bool) -> u64 {
  VORBIS_BLOCKS[usize::from(previous_long)] / 4 + VORBIS_BLOCKS[usize::from(long)] / 4
}

/// The checksum a FLAC frame's header ends with: eight bits, of the
/// polynomial x⁸ + x² + x + 1, from zero (RFC 9639, section 9.1.8).
pub fn flac_crc8(bytes: &[u8]) -> u8 {
  bytes.iter().fold(0, |sum, &byte| {
    (0..8).fold(sum ^ byte, |sum, _| {
      if sum & 0x80 != 0 {
        sum << 1 ^ 0x07
      } else {
        sum << 1
      }
    })
  })
}

/// A FLAC frame of a stream of blocks of one size: its header, and noise
/// up to `len` bytes where the header is shorter. A block of `samples`
/// samples — by its code where it has one, else in the byte or the two
/// after the frame's number `number` — its sample rate and its bit depth
/// left to the STREAMINFO, two channels, the header's checksum behind
/// them (RFC 9639, section 9.1).
pub fn flac_frame(samples: u32, number: u64, seed: u64, len: usize) -> Vec<u8> {
  flac_coded(0xF8, samples, number, seed, len)
}

/// The same of a stream whose blocks vary in size, which codes the number
/// of its first sample, `first` (RFC 9639, section 9.1.5).
pub fn flac_block(samples: u32, first: u64, seed: u64, len: usize) -> Vec<u8> {
  flac_coded(0xF9, samples, first, seed, len)
}

/// A FLAC frame a decoder takes whole: `samples` samples of silence of a
/// stream of blocks of one size, of `channels` channels of `bits` bits, in
/// one constant subframe each, and the frame's checksum (RFC 9639,
/// sections 9.2 and 9.3).
pub fn flac_silence(samples: u32, number: u64, channels: u8, bits: u8) -> Vec<u8> {
  flac_silent(0xF8, samples, number, channels, bits)
}

/// The same of a stream whose blocks vary in size, which codes the number
/// of its first sample, `first`.
pub fn flac_silent_block(samples: u32, first: u64, channels: u8, bits: u8) -> Vec<u8> {
  flac_silent(0xF9, samples, first, channels, bits)
}

fn flac_silent(blocking: u8, samples: u32, number: u64, channels: u8, bits: u8) -> Vec<u8> {
  let mut frame = flac_coded(blocking, samples, number, 0, 0);
  frame.truncate(frame.len() - 2);
  frame[3] = (channels - 1) << 4;
  frame.push(flac_crc8(&frame));
  // A constant subframe: a byte of zero, and one sample.
  let subframes = usize::from(channels) * (8 + usize::from(bits));
  frame.resize(frame.len() + subframes.div_ceil(8), 0);
  let sum = frame.iter().fold(0u16, |sum, &byte| {
    (0..8).fold(sum ^ u16::from(byte) << 8, |sum, _| {
      sum << 1 ^ if sum & 0x8000 != 0 { 0x8005 } else { 0 }
    })
  });
  frame.extend(sum.to_be_bytes());
  frame
}

/// A number as a FLAC frame's header codes it: as UTF-8 coded a character
/// when its sequences ran to seven bytes, for up to 36 bits (RFC 9639,
/// section 9.1.5).
pub fn flac_number(number: u64) -> Vec<u8> {
  if number < 0x80 {
    return vec![number as u8];
  }
  // A sequence of `len` bytes holds 6 bits in each after its first, and 7
  // less `len` in that.
  let len = (2..8)
    .find(|len| number >> (5 * len + 1) == 0)
    .expect("a number of 36 bits");
  let lead = 0xFF_u8.checked_shl(8 - len).unwrap_or(0) | (number >> (6 * (len - 1))) as u8;
  let rest = (0..len - 1).rev();
  core::iter::once(lead)
    .chain(rest.map(|at| 0x80 | (number >> (6 * at)) as u8 & 0x3F))
    .collect()
}

fn flac_coded(blocking: u8, samples: u32, number: u64, seed: u64, len: usize) -> Vec<u8> {
  let code = match samples {
    192 => 1,
    576 | 1152 | 2304 | 4608 => 2 + (samples / 576).trailing_zeros() as u8,
    256..=32_768 if samples.is_power_of_two() => 8 + (samples / 256).trailing_zeros() as u8,
    1..=255 => 6,
    _ => 7,
  };
  let mut frame = vec![0xFF, blocking, code << 4, 0x10];
  frame.extend_from_slice(&flac_number(number));
  match code {
    6 => frame.push((samples - 1) as u8),
    7 => frame.extend_from_slice(&((samples - 1) as u16).to_be_bytes()),
    _ => {}
  }
  frame.push(flac_crc8(&frame));
  // A subframe of the samples themselves, by its type.
  frame.push(2);
  let header = frame.len();
  frame.extend_from_slice(&super::noise(len.saturating_sub(header), seed));
  frame
}

/// A FLAC STREAMINFO block's 34 bytes (RFC 9639, section 8.2), as an
/// encoder hands it over before it has seen the samples: their number
/// and their MD5 not known, both zero.
pub fn flac_streaminfo(channels: u8, sample_rate: u32, bits: u8) -> Vec<u8> {
  let mut block = Vec::new();
  block.extend_from_slice(&4096u16.to_be_bytes());
  block.extend_from_slice(&4096u16.to_be_bytes());
  // The least and the most bytes of a frame, 24 bits each: set, as an
  // encoder that knew them sets them, so that a writer that cleared the
  // block shows.
  block.extend_from_slice(&[0x00, 0x00, 0x2A, 0x01, 0x23, 0x45]);
  // 20 bits of sample rate, 3 of channels less one, 5 of bits less one,
  // 36 of samples, unknown.
  let packed =
    u64::from(sample_rate) << 44 | u64::from(channels - 1) << 41 | u64::from(bits - 1) << 36;
  block.extend_from_slice(&packed.to_be_bytes());
  // The MD5 of the samples (section 8.2): not known. A block that
  // states one beside no number of them is reported
  // (`Uncarried::FlacMd5WithoutTotal`).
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
  packet[0] = packet[0] & !0x19 | u8::from(!key) | u8::from(shown) << 4;
  packet
}

/// Base64, padded.
pub fn base64(bytes: &[u8]) -> String {
  const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut text = String::new();
  for group in bytes.chunks(3) {
    let bits = group.iter().enumerate().fold(0u32, |bits, (nth, &byte)| {
      bits | u32::from(byte) << (16 - 8 * nth)
    });
    for nth in 0..4 {
      text.push(if nth <= group.len() {
        char::from(ALPHABET[(bits >> (18 - 6 * nth) & 63) as usize])
      } else {
        '='
      });
    }
  }
  text
}

/// A FLAC picture block: its type, MIME type, description, width,
/// height, depth and count of colours, and data.
pub fn sized_block(
  kind: u32,
  mime: &[u8],
  description: &[u8],
  size: [u32; 4],
  data: &[u8],
) -> Vec<u8> {
  let mut block = kind.to_be_bytes().to_vec();
  for text in [mime, description] {
    block.extend_from_slice(&(text.len() as u32).to_be_bytes());
    block.extend_from_slice(text);
  }
  for word in size.into_iter().chain([data.len() as u32]) {
    block.extend_from_slice(&word.to_be_bytes());
  }
  block.extend_from_slice(data);
  block
}
