//! A comment's picture: a FLAC picture block (RFC 9639, section 8.8) in
//! base64 (RFC 4648, section 4), the value of a `METADATA_BLOCK_PICTURE`
//! field.
//!
//! [`Picture::from_image`] is the one way to make one, and
//! [`Comment::with_pictures`] the one way to write one: the MIME type,
//! the width and the height, the depth and the count of colours are the
//! image's own, read from its header, so that a reader that reads them of
//! the image and one that reads them of the block read the same. A field
//! of the caller's named `METADATA_BLOCK_PICTURE` is refused by name
//! ([`CommentRefusal::PictureField`]).
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use oggoat::{comment::Comment, picture::Picture};
//!
//! // A GIF of 16 by 8 pixels: its logical screen, a palette of four
//! // colours, and its end.
//! let gif = b"GIF89a\x10\x00\x08\x00\x81\x00\x00\0\0\0\xFF\xFF\xFF\0\0\0\0\0\0;";
//! let cover = Picture::from_image(3, "the cover", gif)?;
//! assert_eq!((cover.width(), cover.height()), (16, 8));
//! let pictures = [cover];
//! let comment = Comment::new().with_pictures(&pictures);
//! # let _ = comment;
//! # Ok(())
//! # }
//! ```
//!
//! # What the readers hand an application of a picture
//!
//! **FFmpeg's reader** makes each picture a stream of its own, an attached
//! picture (`ff_flac_parse_picture`, `flac_picture.c` 32–150 in FFmpeg
//! 9.0.1): the data, the type by its name, the description, and the width
//! and the height — the block's, or, once an application has asked for its
//! streams' parameters (`avformat_find_stream_info`), what the picture's
//! decoder reads of the image's own header, where the build has one. The
//! two are one size here.
//!
//! **opusfile** (`opus_picture_tag_parse`, `info.c` 575–760 in opusfile
//! 0.12) hands out every field of the block, but of a JPEG, a PNG and a
//! GIF the width, the height, the depth and the count of colours the
//! image's header states: the block states those.
//!
//! **libvorbisfile and libFLAC** have no call that reads a picture of a
//! comment: an application reads the field's value, as written.
//!
//! [`Comment::with_pictures`]: crate::comment::Comment::with_pictures
//! [`CommentRefusal::PictureField`]: crate::comment::CommentRefusal::PictureField

use crate::mapping::takes_size;

/// The name of the field a picture is in, which the readers match in any
/// case.
pub(crate) const FIELD: &str = "METADATA_BLOCK_PICTURE";

/// The last picture type FFmpeg's reader names (`ff_id3v2_picture_types`):
/// 20, a publisher's logo. It reads a type past it as 0.
const KIND_MAX: u32 = 20;

/// The bytes of a block beside its MIME type, its description and its
/// data: the type, the two lengths, the width, the height, the depth, the
/// count of colours and the data's length.
const BLOCK_WORDS_BYTES: usize = 32;

/// The PNG signature (PNG, section 5.2).
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// A refusal of a picture. Nothing was made, or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PictureRefusal {
  /// The data is no image whose size this crate reads: a JPEG, a PNG, a
  /// GIF, a BMP, a TIFF or a still WebP, of a header laid out as its
  /// decoder reads it, and of a size FFmpeg takes
  /// (`av_image_check_size2`). A JPEG XL, an animated WebP, a WebP whose
  /// canvas is not its one image's size, a PNG of no colour type the
  /// format has and a TIFF of a palette it does not hold are none.
  #[error("the data is no image whose size this crate reads")]
  Image,
  /// A type past 20, which FFmpeg's reader reads as 0.
  #[error("picture type {kind} is past 20, which FFmpeg's reader reads as 0")]
  Kind {
    /// The type.
    kind: u32,
  },
  /// A picture of type 1, a file's icon, of other than a PNG of 32 by 32
  /// pixels, which RFC 9639 calls for and opusfile refuses.
  #[error("a picture of type 1 is a PNG of 32 by 32 pixels")]
  Icon,
  /// The description holds a NUL, where the readers end it.
  #[error("the description holds a NUL, where the readers end it")]
  Description,
}

/// A picture of a comment: an image, its type and its description, and
/// what the image's own header states of it ([the module](self)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture<'a> {
  kind: u32,
  mime: &'static str,
  description: &'a str,
  size: Size,
  data: &'a [u8],
}

impl<'a> Picture<'a> {
  /// The picture of the image `data`, of picture type `kind` (RFC 9639,
  /// section 8.8: 3 is the front cover) and the description given.
  ///
  /// The MIME type, the width and the height, the depth and the count of
  /// colours are read from the image's header: a JPEG's frame header, a
  /// PNG's `IHDR`, a GIF's logical screen descriptor, a BMP's information
  /// header, a TIFF's first directory, a still WebP's one image — and an
  /// extended WebP's canvas, which is that image's size. An image this
  /// crate reads no size of is refused by name
  /// ([`PictureRefusal::Image`]).
  pub fn from_image(
    kind: u32,
    description: &'a str,
    data: &'a [u8],
  ) -> Result<Self, PictureRefusal> {
    if kind > KIND_MAX {
      return Err(PictureRefusal::Kind { kind });
    }
    if description.as_bytes().contains(&0) {
      return Err(PictureRefusal::Description);
    }
    let (mime, size) = read(Image(data))
      .filter(|(_, size)| size.is_taken())
      .ok_or(PictureRefusal::Image)?;
    if kind == 1 && (mime != "image/png" || (size.width, size.height) != (32, 32)) {
      return Err(PictureRefusal::Icon);
    }
    Ok(Self {
      kind,
      mime,
      description,
      size,
      data,
    })
  }

  /// The MIME type: `image/jpeg`, `image/png`, `image/gif`, `image/bmp`,
  /// `image/tiff` or `image/webp`.
  pub const fn mime(&self) -> &'static str {
    self.mime
  }

  /// The width, in pixels.
  pub const fn width(&self) -> u32 {
    self.size.width
  }

  /// The height, in pixels.
  pub const fn height(&self) -> u32 {
    self.size.height
  }

  /// The bytes of the field's value: the block's, in base64 with padding,
  /// or the most a `usize` counts.
  pub(crate) const fn value_len(&self) -> usize {
    (BLOCK_WORDS_BYTES + self.mime.len())
      .saturating_add(self.description.len())
      .saturating_add(self.data.len())
      .div_ceil(3)
      .saturating_mul(4)
  }

  /// Writes the field's value into `out`, of [`Self::value_len`] bytes.
  pub(crate) fn encode(&self, out: &mut [u8]) {
    let Size {
      width,
      height,
      depth,
      colours,
    } = self.size;
    let head: [u8; 8] = words([self.kind, self.mime.len() as u32]);
    let description = (self.description.len() as u32).to_be_bytes();
    let tail: [u8; 20] = words([width, height, depth, colours, self.data.len() as u32]);
    encode_base64(
      &[
        &head,
        self.mime.as_bytes(),
        &description,
        self.description.as_bytes(),
        &tail,
        self.data,
      ],
      out,
    );
  }
}

/// Words, big-endian.
fn words<const N: usize, const BYTES: usize>(words: [u32; N]) -> [u8; BYTES] {
  let mut bytes = [0; BYTES];
  for (at, word) in words.iter().enumerate() {
    bytes[4 * at..4 * at + 4].copy_from_slice(&word.to_be_bytes());
  }
  bytes
}

/// The base64 alphabet (RFC 4648, section 4).
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Writes `parts`, one run of bytes, in base64 with padding, into `out`,
/// which is exactly as long as the text. The bytes of each part are taken
/// three at a time, but where a group spans two parts.
fn encode_base64(parts: &[&[u8]], out: &mut [u8]) {
  fn group(bytes: [u8; 3], into: &mut [u8; 4]) {
    let bits = u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2]);
    for (nth, char) in into.iter_mut().enumerate() {
      *char = ALPHABET[(bits >> (18 - 6 * nth) & 63) as usize];
    }
  }
  let mut carried = [0u8; 3];
  let mut held = 0;
  let mut chars = out.as_chunks_mut::<4>().0.iter_mut();
  for part in parts {
    let mut part = *part;
    if held > 0 {
      let take = (3 - held).min(part.len());
      carried[held..held + take].copy_from_slice(&part[..take]);
      held += take;
      part = &part[take..];
      if held < 3 {
        continue;
      }
      if let Some(into) = chars.next() {
        group(carried, into);
      }
    }
    let (threes, rest) = part.as_chunks::<3>();
    for (bytes, into) in threes.iter().zip(&mut chars) {
      group(*bytes, into);
    }
    carried[..rest.len()].copy_from_slice(rest);
    held = rest.len();
  }
  if held > 0
    && let Some(into) = chars.next()
  {
    carried[held..].fill(0);
    group(carried, into);
    into[held + 1..].fill(b'=');
  }
}

/// What an image's header states of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Size {
  width: u32,
  height: u32,
  depth: u32,
  colours: u32,
}

impl Size {
  const fn new((width, height): (u32, u32), depth: u32, colours: u32) -> Self {
    Self {
      width,
      height,
      depth,
      colours,
    }
  }

  /// Whether every reader takes the size: FFmpeg, which makes one it
  /// refuses 0 by 0 ([`takes_size`]), and opusfile, of a depth other than
  /// 0.
  const fn is_taken(&self) -> bool {
    takes_size(self.width, self.height) && self.depth != 0
  }
}

/// An image's bytes, read where they are there.
#[derive(Clone, Copy)]
struct Image<'a>(&'a [u8]);

impl Image<'_> {
  const fn len(&self) -> usize {
    self.0.len()
  }

  fn get(&self, at: usize) -> Option<u8> {
    self.0.get(at).copied()
  }

  /// The `N` bytes from `at`.
  fn array<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
    self.0.get(at..)?.first_chunk().copied()
  }

  fn be16(&self, at: usize) -> Option<u32> {
    self.array(at).map(u16::from_be_bytes).map(u32::from)
  }

  fn le16(&self, at: usize) -> Option<u32> {
    self.array(at).map(u16::from_le_bytes).map(u32::from)
  }

  fn be32(&self, at: usize) -> Option<u32> {
    self.array(at).map(u32::from_be_bytes)
  }

  fn le32(&self, at: usize) -> Option<u32> {
    self.array(at).map(u32::from_le_bytes)
  }

  /// 24 bits, least significant byte first.
  fn le24(&self, at: usize) -> Option<u32> {
    let [a, b, c] = self.array(at)?;
    Some(u32::from_le_bytes([a, b, c, 0]))
  }
}

/// The MIME type of `image`, by its first bytes, and its size, where this
/// crate reads its header as its decoder does.
fn read(image: Image<'_>) -> Option<(&'static str, Size)> {
  Some(match image.0 {
    [0xFF, 0xD8, 0xFF, ..] => ("image/jpeg", jpeg(image)?),
    [0x89, b'P', b'N', b'G', ..] => ("image/png", png(image)?),
    [b'G', b'I', b'F', b'8', ..] => ("image/gif", gif(image)?),
    [b'B', b'M', ..] => ("image/bmp", bmp(image)?),
    [b'I', b'I', 42, 0, ..] => ("image/tiff", tiff(image, true)?),
    [b'M', b'M', 0, 42, ..] => ("image/tiff", tiff(image, false)?),
    [b'R', b'I', b'F', b'F', ..] => ("image/webp", webp(image)?),
    _ => return None,
  })
}

/// A JPEG's size, of its first frame header, as FFmpeg's decoder and
/// opusfile find it: from the start of the image, segments each of its
/// length — a table of quantisation or Huffman codes, of exactly its
/// tables; a restart interval; an application's or a comment — and then a
/// frame of a coding the decoder decodes (`ff_mjpeg_decode_frame`,
/// `mjpegdec.c` 2420–2620; `ff_mjpeg_decode_sof`, 310–460;
/// `op_extract_jpeg_params`, `info.c` 459–500). Of any other marker before
/// it, or a segment the decoder would read a part of, none.
fn jpeg(image: Image<'_>) -> Option<Size> {
  let mut at = 2;
  loop {
    if image.get(at)? != 0xFF {
      return None;
    }
    while image.get(at)? == 0xFF {
      at += 1;
    }
    let marker = image.get(at)?;
    at += 1;
    let length = image.be16(at)? as usize;
    if length < 2 || at + length > image.len() {
      return None;
    }
    let mut left = length - 2;
    let mut table = at + 2;
    match marker {
      // Baseline, extended, progressive and lossless frames, and JPEG-LS.
      0xC0..=0xC3 | 0xF7 => {
        if length < 8 {
          return None;
        }
        let (precision, components) = (image.get(at + 2)?, image.get(at + 7)?);
        return Some(Size::new(
          (image.be16(at + 5)?, image.be16(at + 3)?),
          u32::from(precision) * u32::from(components),
          0,
        ));
      }
      // Quantisation tables, each of 64 values of 8 or 16 bits.
      0xDB => {
        while left > 0 {
          let byte = image.get(table)?;
          let size = 1 + 64 * (1 + usize::from(byte >> 4));
          if byte >> 4 > 1 || byte & 15 >= 4 || left < size {
            return None;
          }
          left -= size;
          table += size;
        }
      }
      // Huffman tables, each of its codes' counts and its values.
      0xC4 => {
        while left > 0 {
          let byte = image.get(table)?;
          if left < 17 || byte >> 4 >= 2 || byte & 15 >= 4 {
            return None;
          }
          let codes = (1..=16).try_fold(0, |codes, nth| {
            Some(codes + usize::from(image.get(table + nth)?))
          })?;
          left -= 17;
          if left < codes || codes > 256 {
            return None;
          }
          left -= codes;
          table += 17 + codes;
        }
      }
      // The restart interval.
      0xDD if length == 4 => {}
      // An application's, and a comment, passed over whole.
      0xE0..=0xEF | 0xFE => {}
      _ => return None,
    }
    at += length;
  }
}

/// A PNG's size, of its first chunk, its `IHDR` (PNG, section 11.2.2;
/// `decode_ihdr`, `pngdec.c`), with the depth opusfile reads of its colour
/// type, and of a palette's the colours of its `PLTE`
/// (`op_extract_png_params`, `info.c` 502–553).
fn png(image: Image<'_>) -> Option<Size> {
  if image.array(0)? != *PNG_SIGNATURE || image.array(8)? != *b"\0\0\0\x0DIHDR" {
    return None;
  }
  // The header's chunk is there whole, its checksum with it.
  image.array::<25>(8)?;
  let size = (image.be32(16)?, image.be32(20)?);
  let sample = u32::from(image.get(24)?);
  let samples = match image.get(25)? {
    0 => 1,
    2 => 3,
    4 => 2,
    6 => 4,
    3 => {
      let mut at = 33;
      let colours = loop {
        let (Some(length), Some(name)) = (image.be32(at), image.array(at + 4)) else {
          break 0;
        };
        let end = at.checked_add(12)?.checked_add(length as usize)?;
        match &name {
          _ if end > image.len() => break 0,
          b"PLTE" => break length / 3,
          // A second header, which opusfile would read in place of the
          // first.
          b"IHDR" => return None,
          _ => at = end,
        }
      };
      return Some(Size::new(size, 24, colours));
    }
    _ => return None,
  };
  Some(Size::new(size, sample * samples, 0))
}

/// A GIF's size, its logical screen's, and the colours its palette's size
/// field states (GIF89a, section 18; `gif_read_header`, `gifdec.c`;
/// `op_extract_gif_params`, `info.c` 555–571).
fn gif(image: Image<'_>) -> Option<Size> {
  let magic = image.array(0)?;
  if (magic != *b"GIF87a" && magic != *b"GIF89a") || image.len() < 14 {
    return None;
  }
  let colours = 1 << ((image.get(10)? & 7) + 1);
  Some(Size::new((image.le16(6)?, image.le16(8)?), 24, colours))
}

/// A BMP's size as FFmpeg's decoder reads it (`bmp_decode_frame`, `bmp.c`
/// 31–135): of a core header of 12 bytes, or an information header of 40,
/// 56, 64, 108 or 124, the file's sizes as the decoder takes them; a
/// height below zero of an image stored top down. Its depth and the
/// colours of its palette beside.
fn bmp(image: Image<'_>) -> Option<Size> {
  let size = image.len() as u64;
  let file = u64::from(image.le32(2)?).min(size);
  let header = u64::from(image.le32(10)?);
  let information = image.le32(14)?;
  if u64::from(information) + 14 > header {
    return None;
  }
  let file = if file == 14 || file == u64::from(information) + 14 {
    size - 2
  } else {
    file
  };
  if file <= header {
    return None;
  }
  let (width, height, planes, depth) = match information {
    40 | 56 | 64 | 108 | 124 => (
      image.le32(18)? as i32,
      image.le32(22)? as i32,
      image.le16(26)?,
      image.le16(28)?,
    ),
    12 => (
      image.le16(18)? as i32,
      image.le16(20)? as i32,
      image.le16(22)?,
      image.le16(24)?,
    ),
    _ => return None,
  };
  if planes != 1 || width <= 0 || height == 0 || height == i32::MIN {
    return None;
  }
  let used = if information >= 40 {
    image.le32(46)?
  } else {
    0
  };
  let colours = match depth {
    1 | 4 | 8 if used != 0 => used,
    1 | 4 | 8 => 1 << depth,
    _ => 0,
  };
  let size = (width as u32, height.unsigned_abs());
  Some(Size::new(size, depth, colours))
}

/// A TIFF's size, of its first directory, as FFmpeg's decoder reads it
/// (`decode_frame`, `tiff.c` 1950–2060; `tiff_decode_tag`, 1265–1330):
/// each side a value of a byte, 16 or 32 bits. Of a directory that names
/// itself a reduced image (`NewSubfileType`), or names others (`SubIFDs`),
/// which the decoder may read in its place, none. Its depth beside: the
/// bits of its samples (`BitsPerSample`). And of an image of a palette
/// (`PhotometricInterpretation` 3; TIFF 6.0, section 5) its colours: the
/// three numbers each takes in the map (`ColorMap`), without which such an
/// image is none.
fn tiff(image: Image<'_>, little: bool) -> Option<Size> {
  let u16_at = |at| {
    if little {
      image.le16(at)
    } else {
      image.be16(at)
    }
  };
  let u32_at = |at| {
    if little {
      image.le32(at)
    } else {
      image.be32(at)
    }
  };
  let directory = u32_at(4)? as usize;
  if directory.checked_add(14)? > image.len() {
    return None;
  }
  let entries = u16_at(directory)? as usize;
  let (mut width, mut height) = (None, None);
  let (mut depth, mut samples) = (None, 1);
  let (mut indexed, mut map) = (false, 0);
  for entry in (0..entries).map(|nth| directory + 2 + 12 * nth) {
    let (tag, kind, count) = (u16_at(entry)?, u16_at(entry + 2)?, u32_at(entry + 4)?);
    // A value of one byte, 16 or 32 bits, held in the entry.
    let value = match (count, kind) {
      (1, 1) => u32::from(image.get(entry + 8)?),
      (1, 3) => u16_at(entry + 8)?,
      (1, 4) => u32_at(entry + 8)?,
      _ => u32::MAX,
    };
    match tag {
      254 if value != 0 => return None,
      256 => width = Some(value),
      257 => height = Some(value),
      258 if kind == 3 => {
        let at = if count <= 2 {
          entry + 8
        } else {
          u32_at(entry + 8)? as usize
        };
        depth = Some((0..count as usize).try_fold(0u32, |depth, nth| {
          depth.checked_add(u16_at(at.checked_add(2 * nth)?)?)
        })?);
      }
      262 => indexed = value == 3,
      277 => samples = value,
      320 => map = count / 3,
      330 => return None,
      _ => {}
    }
  }
  let colours = match (indexed, map) {
    (false, _) => 0,
    (true, 0) => return None,
    (true, colours) => colours,
  };
  Some(Size::new(
    (width?, height?),
    depth.unwrap_or(samples),
    colours,
  ))
}

/// A still WebP's size: of its one image, a `VP8 ` key frame's (RFC 6386,
/// section 9.1) or a `VP8L` image's (RFC 9649, section 3.2), or of an
/// extended one (`VP8X`, section 2.7) its canvas's, which is that image's
/// size. FFmpeg's decoder reads the canvas, and then the image's in its
/// place (`webp_decode_frame`, `update_canvas_size`, `webp.c`): of an
/// animation, or of a canvas of another size, none.
fn webp(image: Image<'_>) -> Option<Size> {
  let riff = image.le32(4)? as usize;
  if image.array(8)? != *b"WEBP" || riff > image.len() - 8 {
    return None;
  }
  let extended = image.array(12)? == *b"VP8X";
  let mut canvas = None;
  let mut at = 12;
  if extended {
    let flags = image.get(20)?;
    // An animation.
    if image.le32(16)? != 10 || flags & 0x02 != 0 {
      return None;
    }
    canvas = Some((image.le24(24)? + 1, image.le24(27)? + 1, flags & 0x10 != 0));
    at = 30;
  }
  loop {
    let length = image.le32(at + 4)? as usize;
    let (width, height, alpha) = match &image.array(at)? {
      b"VP8 " if image.get(at + 8)? & 1 == 0 && image.array(at + 11)? == [0x9D, 0x01, 0x2A] => (
        image.le16(at + 14)? & 0x3FFF,
        image.le16(at + 16)? & 0x3FFF,
        false,
      ),
      b"VP8L" if image.get(at + 8)? == 0x2F => {
        let bits = image.le32(at + 9)?;
        (
          (bits & 0x3FFF) + 1,
          (bits >> 14 & 0x3FFF) + 1,
          bits >> 28 & 1 == 1,
        )
      }
      b"VP8 " | b"VP8L" => return None,
      // An extended WebP's other chunks: a profile, its alpha, EXIF, XMP.
      _ if extended => {
        at = at.checked_add(8 + (length & 1))?.checked_add(length)?;
        continue;
      }
      _ => return None,
    };
    let (canvas_width, canvas_height, canvas_alpha) = canvas.unwrap_or((width, height, alpha));
    if (canvas_width, canvas_height) != (width, height) {
      return None;
    }
    let depth = if alpha || canvas_alpha { 32 } else { 24 };
    return Some(Size::new((width, height), depth, 0));
  }
}

#[cfg(test)]
mod tests {
  use std::{vec, vec::Vec};

  use super::*;
  use crate::comment::tests::base64;

  /// A PNG of 1 by 1 pixel, of grey and alpha, 8 bits each: a depth of
  /// 16 to opusfile.
  const PNG_1X1: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0DIHDR\0\0\0\x01\0\0\0\x01\x08\x04\0\0\0\xB5\x1C\x0C\x02\0\0\0\x0BIDAT\x78\xDA\x63\xFC\xFF\x1F\0\x03\x03\x02\0\xEF\xA3\x29\x89\0\0\0\0IEND\xAE\x42\x60\x82";

  /// A JPEG marker segment.
  fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let length = (payload.len() + 2) as u16;
    [&[0xFF, marker][..], &length.to_be_bytes(), payload].concat()
  }

  /// The segments of a JPEG of FFmpeg's before its frame: JFIF's, a
  /// comment, a quantisation table and a Huffman table.
  fn jpeg_tables() -> Vec<u8> {
    [
      segment(0xE0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0"),
      segment(0xFE, b"Lavc"),
      segment(0xDB, &[1; 65]),
      segment(
        0xC4,
        &[0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5],
      ),
    ]
    .concat()
  }

  /// A JPEG: its start, `before`, a frame of `marker` of three components
  /// of 8 bits, a scan, and its end.
  fn jpeg(marker: u8, (width, height): (u16, u16), before: &[u8]) -> Vec<u8> {
    let [h1, h0] = height.to_be_bytes();
    let [w1, w0] = width.to_be_bytes();
    let frame = [8, h1, h0, w1, w0, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1];
    [
      &[0xFF, 0xD8][..],
      before,
      &segment(marker, &frame),
      &segment(0xDA, &[1, 1, 0, 0, 63, 0]),
      &[0x12, 0x34, 0xFF, 0xD9],
    ]
    .concat()
  }

  /// A PNG of its `IHDR` — preceded by a `tEXt` where `text` — a palette
  /// of `palette` colours where one is given, and its end. The checksums
  /// are not the chunks', which no reader of the size checks.
  fn png(size: (u32, u32), colour: u8, bits: u8, palette: Option<usize>, text: bool) -> Vec<u8> {
    let chunk = |name: &[u8], data: &[u8]| {
      [&(data.len() as u32).to_be_bytes()[..], name, data, &[0; 4]].concat()
    };
    let header = [
      &size.0.to_be_bytes()[..],
      &size.1.to_be_bytes(),
      &[bits, colour, 0, 0, 0],
    ]
    .concat();
    let mut out = PNG_SIGNATURE.to_vec();
    if text {
      out.extend(chunk(b"tEXt", b"a\0b"));
    }
    out.extend(chunk(b"IHDR", &header));
    if let Some(colours) = palette {
      out.extend(chunk(b"PLTE", &vec![0; 3 * colours]));
    }
    out.extend(chunk(b"IDAT", &[]));
    out.extend(chunk(b"IEND", &[]));
    out
  }

  /// A GIF of a logical screen of `size`, the flags given, and its
  /// global palette where they state one.
  fn gif((width, height): (u16, u16), flags: u8) -> Vec<u8> {
    let palette = if flags & 0x80 != 0 {
      3 << ((flags & 7) + 1)
    } else {
      0
    };
    [
      &b"GIF89a"[..],
      &width.to_le_bytes(),
      &height.to_le_bytes(),
      &[flags, 0, 0],
      &vec![0; palette],
      b";",
    ]
    .concat()
  }

  /// A BMP of an information header of `information` bytes — 40, or the
  /// core header's 12 — and 16 bytes of pixels.
  fn bmp(information: u32, (width, height): (i32, i32), depth: u16, used: u32) -> Vec<u8> {
    let header = 14 + information;
    let mut out = [
      &b"BM"[..],
      &(header + 16).to_le_bytes(),
      &[0; 4],
      &header.to_le_bytes(),
      &information.to_le_bytes(),
    ]
    .concat();
    if information == 12 {
      out.extend((width as u16).to_le_bytes());
      out.extend((height as u16).to_le_bytes());
      out.extend(1u16.to_le_bytes());
      out.extend(depth.to_le_bytes());
    } else {
      out.extend(width.to_le_bytes());
      out.extend(height.to_le_bytes());
      out.extend(1u16.to_le_bytes());
      out.extend(depth.to_le_bytes());
      out.extend([0; 16]);
      out.extend(used.to_le_bytes());
      out.extend([0; 4]);
      out.resize(header as usize, 0);
    }
    out.extend([0; 16]);
    out
  }

  /// A TIFF of one directory of `entries` — each a tag, a type, a count
  /// and the 32 bits that hold a value or an offset — and `after` past
  /// it, at byte `14 + 12 * entries`.
  fn tiff(little: bool, entries: &[(u16, u16, u32, u32)], after: &[u8]) -> Vec<u8> {
    let u16 = |value: u16| {
      if little {
        value.to_le_bytes()
      } else {
        value.to_be_bytes()
      }
    };
    let u32 = |value: u32| {
      if little {
        value.to_le_bytes()
      } else {
        value.to_be_bytes()
      }
    };
    let mut out = [&if little { *b"II" } else { *b"MM" }[..], &u16(42), &u32(8)].concat();
    out.extend(u16(entries.len() as u16));
    for &(tag, kind, count, value) in entries {
      out.extend(u16(tag));
      out.extend(u16(kind));
      out.extend(u32(count));
      if kind == 3 && count == 1 {
        out.extend(u16(value as u16));
        out.extend([0; 2]);
      } else {
        out.extend(u32(value));
      }
    }
    out.extend([0; 4]);
    out.extend(after);
    out.extend([0; 16]);
    out
  }

  /// The entries of a TIFF of FFmpeg's of `size`: not a reduced image,
  /// its width and height in 32 bits, three samples of 8 bits — their
  /// bits after the directory — and the samples' count.
  fn tiff_entries((width, height): (u32, u32)) -> [(u16, u16, u32, u32); 5] {
    [
      (254, 4, 1, 0),
      (256, 4, 1, width),
      (257, 4, 1, height),
      (258, 3, 3, 14 + 12 * 5),
      (277, 3, 1, 3),
    ]
  }

  /// A WebP of one frame: a `VP8L` image of `size`, of alpha or not, or a
  /// `VP8 ` key frame.
  fn webp(lossless: bool, (width, height): (u32, u32), alpha: bool) -> Vec<u8> {
    let frame = if lossless {
      let bits = (width - 1) | (height - 1) << 14 | u32::from(alpha) << 28;
      [
        &b"VP8L"[..],
        &13u32.to_le_bytes(),
        &[0x2F],
        &bits.to_le_bytes(),
        &[0; 8],
      ]
      .concat()
    } else {
      [
        &b"VP8 "[..],
        &18u32.to_le_bytes(),
        &[0x10, 0x02, 0x00, 0x9D, 0x01, 0x2A],
        &(width as u16).to_le_bytes(),
        &(height as u16).to_le_bytes(),
        &[0; 8],
      ]
      .concat()
    };
    let riff = (4 + frame.len()) as u32;
    [&b"RIFF"[..], &riff.to_le_bytes(), b"WEBP", &frame].concat()
  }
  /// An extended WebP: its canvas's header, of `flags`, then `chunks`.
  fn extended((width, height): (u32, u32), flags: u8, chunks: &[&[u8]]) -> Vec<u8> {
    let canvas = [
      &b"VP8X\x0A\0\0\0"[..],
      &[flags, 0, 0, 0],
      &(width - 1).to_le_bytes()[..3],
      &(height - 1).to_le_bytes()[..3],
    ]
    .concat();
    let body = [&canvas[..], &chunks.concat()].concat();
    let riff = (4 + body.len()) as u32;
    [&b"RIFF"[..], &riff.to_le_bytes(), b"WEBP", &body].concat()
  }

  /// The width, the height, the depth and the count of colours read of
  /// `image`.
  fn size(image: &[u8]) -> Option<[u32; 4]> {
    read(Image(image)).map(|(_, size)| [size.width, size.height, size.depth, size.colours])
  }

  /// **An image's size is read as its decoder reads it, and an image
  /// whose header is laid out otherwise is told apart**: a JPEG's first
  /// frame after segments each of its length — tables of exactly their
  /// bytes, an application's, a comment, a thumbnail within one — and
  /// none where a marker before it is another, or a table leaves a byte
  /// the decoder would search for a marker; a PNG's first chunk, and a
  /// palette's colours wherever its chunk lies; a GIF's screen; a BMP's
  /// two headers, top down too; a TIFF's first directory, in either order
  /// of bytes, with the colours of a palette's map, but one of a reduced
  /// image or of others, or of a palette and no map; a WebP's one
  /// image, and an extended WebP's canvas where it is that image's size —
  /// after a profile or before metadata — but an animation's, a canvas of
  /// another size, or one of no image; and no JPEG XL's.
  #[test]
  fn an_images_size_is_read_as_its_decoder_reads_it() {
    let tables = jpeg_tables();
    for marker in [0xC0, 0xC1, 0xC2, 0xC3, 0xF7] {
      let image = jpeg(marker, (16, 8), &tables);
      assert_eq!(size(&image), Some([16, 8, 24, 0]), "{marker:#X}");
    }
    let thumbnail = jpeg(0xC0, (1, 1), &[]);
    let exif = segment(0xE1, &[&b"Exif\0\0"[..], &thumbnail].concat());
    for (case, before) in [
      ("a thumbnail", [&exif[..], &tables].concat()),
      ("fill bytes", [&[0xFF, 0xFF][..], &tables].concat()),
    ] {
      let image = jpeg(0xC0, (16, 8), &before);
      assert_eq!(size(&image), Some([16, 8, 24, 0]), "{case}");
    }
    for (case, before) in [
      (
        "a frame the decoder does not decode",
        segment(0xC5, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]),
      ),
      ("a scan", segment(0xDA, &[0; 6])),
      ("a quantisation table and a byte", segment(0xDB, &[1; 66])),
      ("a quantisation table short", segment(0xDB, &[1; 64])),
      (
        "a quantisation table of 16 bits short",
        segment(0xDB, &[0x10; 65]),
      ),
      ("a Huffman table and a byte", segment(0xC4, &[0; 18])),
      ("a restart interval of three bytes", segment(0xDD, &[0; 3])),
      ("a marker of none of these", segment(0xF0, &[0; 4])),
    ] {
      let image = jpeg(0xC0, (16, 8), &[&before[..], &tables].concat());
      assert_eq!(size(&image), None, "{case}");
    }
    // Bytes between segments, and a frame too short.
    let image = jpeg(0xC0, (16, 8), &[&tables[..], &[0x00]].concat());
    assert_eq!(size(&image), None);
    let short = [&[0xFF, 0xD8][..], &segment(0xC0, &[8, 0, 8, 0, 16])].concat();
    assert_eq!(size(&short), None);

    assert_eq!(size(PNG_1X1), Some([1, 1, 16, 0]));
    // A chunk before the header: FFmpeg's decoder reads it, and this crate
    // reads no size of it.
    assert_eq!(size(&png((3, 2), 2, 8, None, true)), None);
    let palette = png((3, 2), 3, 8, Some(5), false);
    assert_eq!(size(&palette), Some([3, 2, 24, 5]));
    // A chunk between the header and the palette; the palette cut short,
    // which opusfile does not read; and another header before it.
    let end = 8 + 25;
    let between = |chunk: &[u8]| [&palette[..end], chunk, &palette[end..]].concat();
    let gamma = [&4u32.to_be_bytes()[..], b"gAMA", &[0; 4 + 4]].concat();
    assert_eq!(size(&between(&gamma)), Some([3, 2, 24, 5]));
    assert_eq!(size(&palette[..end + 8 + 15 + 3]), Some([3, 2, 24, 0]));
    assert_eq!(size(&between(&palette[8..end])), None);
    for (colour, bits, depth) in [(0, 16, 16), (2, 8, 24), (4, 8, 16), (6, 8, 32), (6, 16, 64)] {
      let image = png((3, 2), colour, bits, None, false);
      assert_eq!(size(&image), Some([3, 2, depth, 0]));
    }
    // Of a colour type of none of these, opusfile reads no depth.
    assert_eq!(size(&png((3, 2), 5, 8, None, false)), None);

    let image = gif((16, 8), 0x81);
    assert_eq!(size(&image), Some([16, 8, 24, 4]));
    assert_eq!(size(&image[..13]), None);

    for (case, image, read) in [
      (
        "an information header",
        bmp(40, (16, 8), 24, 0),
        Some([16, 8, 24, 0]),
      ),
      ("top down", bmp(40, (16, -8), 24, 0), Some([16, 8, 24, 0])),
      (
        "a core header",
        bmp(12, (16, 8), 4, 0),
        Some([16, 8, 4, 16]),
      ),
      ("a palette", bmp(40, (16, 8), 8, 0), Some([16, 8, 8, 256])),
      (
        "a palette of 7",
        bmp(40, (16, 8), 8, 7),
        Some([16, 8, 8, 7]),
      ),
      ("a header of 52 bytes", bmp(52, (16, 8), 24, 0), None),
      ("no width", bmp(40, (0, 8), 24, 0), None),
      ("a width below zero", bmp(40, (-16, 8), 24, 0), None),
      ("no height", bmp(40, (16, 0), 24, 0), None),
    ] {
      assert_eq!(size(&image), read, "{case}");
    }

    let bits = [8u16, 8, 8].map(u16::to_le_bytes).concat();
    let image = tiff(true, &tiff_entries((16, 8)), &bits);
    assert_eq!(size(&image), Some([16, 8, 24, 0]));
    let bits = [8u16, 8, 8].map(u16::to_be_bytes).concat();
    let image = tiff(false, &tiff_entries((16, 8)), &bits);
    assert_eq!(size(&image), Some([16, 8, 24, 0]));
    let short = [(256, 3, 1, 16), (257, 1, 1, 8)];
    assert_eq!(size(&tiff(true, &short, &[])), Some([16, 8, 1, 0]));
    // Of a palette of 256 colours, and of 16; a map beside an image of
    // grey, which is of no palette; and a palette with no map, or an empty
    // one.
    for (photometric, map, read) in [
      (3, Some(768), Some([16, 8, 8, 256])),
      (3, Some(48), Some([16, 8, 8, 16])),
      (1, Some(768), Some([16, 8, 8, 0])),
      (3, None, None),
      (3, Some(0), None),
    ] {
      let mut entries = vec![
        (256, 4, 1, 16),
        (257, 4, 1, 8),
        (258, 3, 1, 8),
        (262, 3, 1, photometric),
        (277, 3, 1, 1),
      ];
      entries.extend(map.map(|numbers| (320, 3, numbers, 14 + 12 * 6)));
      for little in [true, false] {
        assert_eq!(
          size(&tiff(little, &entries, &[0; 1536])),
          read,
          "{photometric} {map:?}"
        );
      }
    }
    let mut reduced = tiff_entries((16, 8));
    reduced[0].3 = 1;
    for (case, entries) in [
      ("a reduced image", &reduced[..]),
      (
        "others named",
        &[(256, 4, 1, 16), (257, 4, 1, 8), (330, 4, 1, 0)][..],
      ),
      ("no height", &[(256, 4, 1, 16)][..]),
    ] {
      assert_eq!(size(&tiff(true, entries, &[])), None, "{case}");
    }

    for (lossless, alpha, depth) in [(true, false, 24), (true, true, 32), (false, false, 24)] {
      let image = webp(lossless, (16, 8), alpha);
      assert_eq!(size(&image), Some([16, 8, depth, 0]));
      // The same image on a canvas of its size: after a profile of an odd
      // length, which a byte fills, and before metadata.
      let frame = &image[12..];
      let chunks: [&[u8]; 3] = [b"ICCP\x03\0\0\0abc\0", frame, b"XMP \x02\0\0\0<>"];
      assert_eq!(
        size(&extended((16, 8), 0x24, &chunks)),
        Some([16, 8, depth, 0])
      );
      assert_eq!(
        size(&extended((16, 8), 0x10, &[frame])),
        Some([16, 8, 32, 0])
      );
      for (case, image) in [
        ("an animation", extended((16, 8), 0x02, &[frame])),
        ("a wider canvas", extended((17, 8), 0, &[frame])),
        ("a lower canvas", extended((16, 7), 0, &[frame])),
        ("no image", extended((16, 8), 0, &[b"XMP \x02\0\0\0<>"])),
        (
          "a frame of no key",
          extended((16, 8), 0, &[b"VP8 \x0A\0\0\0\x11\0\0\0\0\0\0\0\0\0"]),
        ),
      ] {
        assert_eq!(size(&image), None, "{case}");
      }
    }
    // A VP8 frame of its scale bits set: its size is the low 14 bits of
    // each field, as the decoder reads it (REVIEW-7, 62).
    let mut scaled = webp(false, (16, 8), false);
    scaled[27] |= 0x40;
    scaled[29] |= 0x80;
    assert_eq!(size(&scaled), Some([16, 8, 24, 0]));
    let mut long = webp(true, (16, 8), false);
    long[4] += 1;
    assert_eq!(size(&long), None);

    assert_eq!(size(b"\xFF\x0A\xFA\x7F"), None);
  }

  /// **The sizes every reader takes, and no other**: neither side 0, each
  /// within 31 bits, and their bytes at 8 a pixel, 128 more each way,
  /// below 2³¹ − 1 — a row's bytes among them, on their own: of
  /// 2³¹ − 128 by 2³⁰ − 128, a row's are 2³⁴ and the product 2⁶⁴, which
  /// no 64 bits hold (REVIEW-7, 62) — and a depth other than 0.
  #[test]
  fn the_sizes_every_reader_takes_are_told() {
    for (size, taken) in [
      ((16, 8), true),
      ((640, 480), true),
      ((0, 8), false),
      ((16, 0), false),
      ((46_340, 46_340), false),
      ((16_384, 16_384), false),
      ((1, 2_080_767), true),
      ((1, 2_080_768), false),
      ((2_080_767, 1), true),
      ((2_080_768, 1), false),
      ((i32::MAX as u32, 1), false),
      ((1 << 31, 1), false),
      ((u32::MAX, u32::MAX), false),
      ((2_147_483_520, 1_073_741_696), false),
    ] {
      assert_eq!(Size::new(size, 24, 0).is_taken(), taken, "{size:?}");
      assert!(!Size::new(size, 0, 0).is_taken(), "{size:?}");
    }
  }

  /// **A picture made of an image is the block of its bytes, and an image
  /// this crate reads no size of is refused, by name**: of a JPEG, a
  /// JPEG-LS frame, a PNG — of a palette and of 48 bits too — a GIF, a
  /// BMP of each header, a TIFF, and one of a palette, a WebP of each
  /// frame and one of a canvas, the MIME
  /// type, the size, the depth and the colours are the image's, and the
  /// value is the block's base64, whatever part a group of three spans. A
  /// type past 20, a description of a NUL, a file's icon other than a PNG
  /// of 32 by 32, and data that is no image this crate reads the size of,
  /// are refused. `tests/readers.rs` holds the readers to the blocks.
  #[test]
  fn a_picture_made_of_an_image_is_the_block_of_its_bytes() {
    let bits = [8u16, 8, 8].map(u16::to_le_bytes).concat();
    let still = webp(false, (16, 8), false);
    let palette = [
      (256, 4, 1, 16),
      (257, 4, 1, 8),
      (258, 3, 1, 8),
      (262, 3, 1, 3),
      (320, 3, 768, 14 + 12 * 5),
    ];
    let images: [(Vec<u8>, &str, [u32; 4]); 14] = [
      (
        jpeg(0xC0, (16, 8), &jpeg_tables()),
        "image/jpeg",
        [16, 8, 24, 0],
      ),
      (
        jpeg(0xF7, (16, 8), &jpeg_tables()),
        "image/jpeg",
        [16, 8, 24, 0],
      ),
      (PNG_1X1.to_vec(), "image/png", [1, 1, 16, 0]),
      (
        png((3, 2), 3, 8, Some(5), false),
        "image/png",
        [3, 2, 24, 5],
      ),
      (png((3, 2), 2, 16, None, false), "image/png", [3, 2, 48, 0]),
      (gif((16, 8), 0x81), "image/gif", [16, 8, 24, 4]),
      (bmp(40, (16, -8), 24, 0), "image/bmp", [16, 8, 24, 0]),
      (bmp(40, (16, 8), 8, 0), "image/bmp", [16, 8, 8, 256]),
      (bmp(12, (16, 8), 4, 0), "image/bmp", [16, 8, 4, 16]),
      (
        tiff(true, &tiff_entries((16, 8)), &bits),
        "image/tiff",
        [16, 8, 24, 0],
      ),
      (
        tiff(true, &palette, &[0; 1536]),
        "image/tiff",
        [16, 8, 8, 256],
      ),
      (webp(true, (16, 8), true), "image/webp", [16, 8, 32, 0]),
      (
        extended((16, 8), 0, &[&still[12..]]),
        "image/webp",
        [16, 8, 24, 0],
      ),
      (still, "image/webp", [16, 8, 24, 0]),
    ];
    for (image, mime, size) in &images {
      for description in ["", "a", "ab", "abc"] {
        let picture = Picture::from_image(3, description, image).expect(mime);
        assert_eq!((picture.kind, picture.mime), (3, *mime));
        assert_eq!(picture.description, description);
        assert_eq!(picture.data, &image[..]);
        assert_eq!(
          [
            picture.size.width,
            picture.size.height,
            picture.size.depth,
            picture.size.colours
          ],
          *size,
          "{mime}"
        );
        let mut value = vec![0; picture.value_len()];
        picture.encode(&mut value);
        let mut block = 3u32.to_be_bytes().to_vec();
        for text in [mime.as_bytes(), description.as_bytes()] {
          block.extend((text.len() as u32).to_be_bytes());
          block.extend(text);
        }
        for word in size.iter().copied().chain([image.len() as u32]) {
          block.extend(word.to_be_bytes());
        }
        block.extend(image);
        assert_eq!(value, base64(&block).as_bytes(), "{mime} {description:?}");
      }
    }
    assert!(Picture::from_image(1, "", &png((32, 32), 6, 8, None, false)).is_ok());
    let jpeg = jpeg(0xC0, (32, 32), &jpeg_tables());
    assert!(Picture::from_image(20, "", &jpeg).is_ok());
    for (case, refused, refusal) in [
      (
        "a type past 20",
        Picture::from_image(21, "", &jpeg),
        PictureRefusal::Kind { kind: 21 },
      ),
      (
        "a description of a NUL",
        Picture::from_image(3, "a\0b", &jpeg),
        PictureRefusal::Description,
      ),
      (
        "an icon of 1 by 1",
        Picture::from_image(1, "", PNG_1X1),
        PictureRefusal::Icon,
      ),
      (
        "an icon of a JPEG, of an icon's size",
        Picture::from_image(1, "", &jpeg),
        PictureRefusal::Icon,
      ),
      (
        "no image",
        Picture::from_image(3, "", b"\xFF\xD8\xFF\xE0jpegdata"),
        PictureRefusal::Image,
      ),
      (
        "no data",
        Picture::from_image(3, "", b""),
        PictureRefusal::Image,
      ),
      (
        "a GIF of a size FFmpeg's reader makes 0 by 0",
        Picture::from_image(3, "", &gif((65_535, 65_535), 0x81)),
        PictureRefusal::Image,
      ),
      (
        "a TIFF of no depth",
        Picture::from_image(
          3,
          "",
          &tiff(
            true,
            &[(256, 4, 1, 16), (257, 4, 1, 8), (258, 3, 0, 0)],
            &[],
          ),
        ),
        PictureRefusal::Image,
      ),
      (
        "an animated WebP",
        Picture::from_image(3, "", &extended((16, 8), 0x02, &[])),
        PictureRefusal::Image,
      ),
    ] {
      assert_eq!(refused, Err(refusal), "{case}");
    }
  }
}
