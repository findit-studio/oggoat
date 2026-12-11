//! A comment's picture: the `METADATA_BLOCK_PICTURE` field, which holds a
//! FLAC picture block (RFC 9639, section 8.8) in base64 (RFC 4648,
//! section 4), and what the readers hand an application of it.
//!
//! # Making one every reader reads as its block states
//!
//! [`Picture::from_image`] makes the block of an image's own bytes: its
//! MIME type, its width and height, its depth and its count of colours
//! are read from the image's header as the readers read them, and a block
//! they would read otherwise is refused, by name ([`PictureRefusal`]).
//! [`Picture::encode_into`] writes the field's value into a buffer the
//! caller gives, of [`Picture::encoded_len`] bytes; nothing allocates.
//!
//! ```
//! # #[cfg(feature = "alloc")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use oggoat::{comment::Comment, picture::{FIELD, Picture}};
//!
//! // A GIF of 16 by 8 pixels: its logical screen, a palette of four
//! // colours, and its end.
//! let gif = b"GIF89a\x10\x00\x08\x00\x81\x00\x00\0\0\0\xFF\xFF\xFF\0\0\0\0\0\0;";
//! let picture = Picture::from_image(3, "the cover", gif)?;
//! assert_eq!((picture.width(), picture.height()), (16, 8));
//! assert_eq!((picture.depth(), picture.colours()), (24, 4));
//! let mut value = vec![0; picture.encoded_len()];
//! let value = picture.encode_into(&mut value)?;
//! let fields = [(FIELD, value)];
//! let comment = Comment::new().with_fields(&fields);
//! # let _ = comment;
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "alloc"))]
//! # fn main() {}
//! ```
//!
//! # What the readers hand an application of a picture
//!
//! A muxer reports a picture a reader does not hand out as its block
//! states, by its place and the reader's name
//! ([`CommentLoss::Picture`](crate::comment::CommentLoss::Picture),
//! [`CommentLoss::PictureDimensions`](crate::comment::CommentLoss::PictureDimensions)).
//!
//! **FFmpeg's reader** (`ff_flac_parse_picture`, `flac_picture.c` 32–150,
//! of FFmpeg 9.0.1) decodes the base64 as `av_base64_decode` does (see
//! [`crate::comment`]), and drops a block of no MIME type it knows
//! (`ff_id3v2_mime_tags`) or of no data within the block. Of a picture it
//! keeps it hands out the type, read as 0 past 20; the description, up
//! to a NUL; the data; and a width and a height, which are not the
//! block's alone. An application opens the file and then asks for its
//! streams' parameters (`avformat_find_stream_info`), as FFmpeg's own
//! programs do; that opens the picture's decoder and, where it has no
//! size yet, decodes the picture, and the width and the height handed out
//! are then what the decoder made of them:
//!
//! - a block's that `av_image_check_size2` refuses — a zero, or a size of
//!   more than 2³¹ bytes at 8 a pixel — are made 0 by 0, and the
//!   decoder's, where it decodes the picture;
//! - a JPEG's, a BMP's, a TIFF's and a WebP's are the image's own, as the
//!   decoder reads its header; a JPEG's height is doubled where the
//!   block's is past a third more than the image's (an interlaced frame,
//!   to `ff_mjpeg_decode_sof`);
//! - a GIF's and a PNG's are the block's — where FFmpeg was built with a
//!   PNG decoder, which needs zlib, a PNG's are the image's own.
//!
//! What FFmpeg hands out depends so on the decoders it was built with,
//! and the writer cannot tell which: it reports the width and the height
//! of every picture whose block does not state the image's own, as its
//! header states them — the size every build hands out where the block
//! states it. It reports so, too, a picture whose header it does not read
//! as the decoder would, which it cannot tell the size of: a header of
//! another layout than the decoders', a JPEG XL, or data that is no
//! image of its MIME type — twelve bytes of `image/jpeg`, of a block of 1
//! by 1, are reported, and FFmpeg 9.0.1 hands out 1 by 1. A block whose
//! size is the image's is not reported.
//!
//! **opusfile** (`opus_picture_tag_parse`, `info.c` 575–760, of opusfile
//! 0.12) reads a picture of the comment of the Opus stream it opens — the
//! file's first. It refuses a value whose length, up to a NUL, is not a
//! multiple of four; one of a `=` other than as the padding at its end;
//! a block whose width, height or depth is 0 where any of the four
//! numbers is not; one whose MIME type, description or data runs past
//! it; and a picture of type 1 other than a PNG of 32 by 32. Of a JPEG, a
//! PNG and a GIF — by their MIME types, or of none, by their bytes — it
//! hands out the width, the height, the depth and the count of colours
//! the image's header states, in place of the block's; of any other, the
//! block's. It hands out the type as a signed 32 bits, and the MIME type
//! and the description up to a NUL.
//!
//! **libvorbisfile and libFLAC** have no call that reads a picture of a
//! comment: an application reads the field's value, as written, and
//! nothing of it is reported.

#[cfg(feature = "alloc")]
use crate::Reader;

/// The name of the field a picture is in, which the readers match in any
/// case.
pub const FIELD: &str = "METADATA_BLOCK_PICTURE";

/// The last picture type FFmpeg's reader names (`ff_id3v2_picture_types`):
/// 20, a publisher's logo. It reads a type past it as 0.
pub const KIND_MAX: u32 = 20;

/// The bytes of a block beside its MIME type, its description and its
/// data: the type, the two lengths, the width, the height, the depth, the
/// count of colours and the data's length.
const BLOCK_WORDS_BYTES: usize = 32;

/// The PNG signature (PNG, section 5.2).
const PNG_SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";

/// A refusal of a picture. Nothing was made, or written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PictureRefusal {
  /// The data is no image whose header this crate reads as the readers
  /// do — a JPEG, a PNG, a GIF, a BMP, a TIFF or a WebP of a size
  /// `av_image_check_size2` takes — or a reader would read its block
  /// otherwise: a PNG of a colour type opusfile gives no depth, say.
  #[error("the data is no image whose size this crate reads as the readers do")]
  Image,
  /// A type past 20 ([`KIND_MAX`]), which FFmpeg's reader reads as 0.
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
  /// The field, its name and its value, is longer than a comment's
  /// lengths state in 32 bits.
  #[error("the picture's field is longer than 32 bits state")]
  TooLong,
  /// The buffer is shorter than the field's value.
  #[error("the value is {needed} bytes, the buffer {bytes}")]
  BufferTooSmall {
    /// The value's bytes.
    needed: usize,
    /// The buffer's bytes.
    bytes: usize,
  },
}

/// A picture block of an image: its type, MIME type, description, width,
/// height, depth, count of colours and data (RFC 9639, section 8.8), each
/// as every reader reads it ([the module](self)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture<'a> {
  kind: u32,
  mime: &'static str,
  description: &'a str,
  /// The width, the height, the depth and the count of colours.
  size: [u32; 4],
  data: &'a [u8],
}

impl<'a> Picture<'a> {
  /// The block of the image `data`, of picture type `kind` (RFC 9639,
  /// section 8.8: 3 is the front cover) and the description given. The
  /// MIME type, the width and the height, the depth and the count of
  /// colours are read from the image's header: a JPEG's frame header, a
  /// PNG's `IHDR`, a GIF's logical screen descriptor, a BMP's information
  /// header, a TIFF's first directory, a WebP's `VP8 ` or `VP8L` frame.
  /// Of a JPEG, a PNG and a GIF the depth and the colours are opusfile's
  /// reading of the header; of the others, which it reads no size of, a
  /// BMP's bits a pixel and the colours of its palette, a TIFF's bits a
  /// pixel, a WebP's 24 bits, or 32 of one of an alpha channel.
  ///
  /// The block made is one FFmpeg's reader and opusfile read as it
  /// states: a block one of them would read otherwise is refused, by
  /// name, and nothing is made.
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
    let image = Window::new(data);
    let format = Format::of(&image).ok_or(PictureRefusal::Image)?;
    // A size `av_image_check_size2` refuses is FFmpeg's reader's to make 0
    // by 0: the block is judged below, as a muxer judges it.
    let (width, height) = ffmpeg_dimensions(format.codec(), &image).ok_or(PictureRefusal::Image)?;
    let [depth, colours] = format
      .depth_and_colours(&image)
      .ok_or(PictureRefusal::Image)?;
    let picture = Self {
      kind,
      mime: format.mime(),
      description,
      size: [width, height, depth, colours],
      data,
    };
    // The field's length, its name and `=` with its value, is a comment's
    // 32 bits.
    let stated = u32::try_from(description.len()).is_ok() && u32::try_from(data.len()).is_ok();
    let field = picture
      .block_len()
      .and_then(|block| block.div_ceil(3).checked_mul(4))
      .and_then(|value| value.checked_add(FIELD.len() + 1));
    if !stated || field.is_none_or(|field| u32::try_from(field).is_err()) {
      return Err(PictureRefusal::TooLong);
    }
    if kind == 1 && (format != Format::Png || (width, height) != (32, 32)) {
      return Err(PictureRefusal::Icon);
    }
    // Every reader reads the block as it states, as a muxer judges a
    // field's.
    let read = [ffmpeg_block(&picture), opusfile_block(&picture)];
    if read.iter().any(|read| !read.kept || !read.sized) {
      return Err(PictureRefusal::Image);
    }
    Ok(picture)
  }

  /// The picture type.
  pub const fn kind(&self) -> u32 {
    self.kind
  }

  /// The MIME type: `image/jpeg`, `image/png`, `image/gif`, `image/bmp`,
  /// `image/tiff` or `image/webp`.
  pub const fn mime(&self) -> &'static str {
    self.mime
  }

  /// The description.
  pub const fn description(&self) -> &'a str {
    self.description
  }

  /// The width, in pixels.
  pub const fn width(&self) -> u32 {
    self.size[0]
  }

  /// The height, in pixels.
  pub const fn height(&self) -> u32 {
    self.size[1]
  }

  /// The depth, in bits a pixel.
  pub const fn depth(&self) -> u32 {
    self.size[2]
  }

  /// The count of colours of an image of a palette, and 0 of another.
  pub const fn colours(&self) -> u32 {
    self.size[3]
  }

  /// The image.
  pub const fn data(&self) -> &'a [u8] {
    self.data
  }

  /// The bytes of the field's value: the block's, in base64 with padding.
  pub fn encoded_len(&self) -> usize {
    // Judged at `from_image`.
    self.block_len().map_or(0, |block| block.div_ceil(3) * 4)
  }

  /// Writes the field's value — the block, in base64 with padding — into
  /// the front of `out`, and answers it: [`Self::encoded_len`] bytes,
  /// each ASCII.
  pub fn encode_into<'o>(&self, out: &'o mut [u8]) -> Result<&'o str, PictureRefusal> {
    let needed = self.encoded_len();
    let bytes = out.len();
    let Some(out) = out.get_mut(..needed) else {
      return Err(PictureRefusal::BufferTooSmall { needed, bytes });
    };
    let [width, height, depth, colours] = self.size;
    let head: [u8; 8] = words([self.kind, self.mime.len() as u32]);
    // Lengths of 32 bits, judged at `from_image`.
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
    // Every byte is of the alphabet or a `=`.
    core::str::from_utf8(out).map_err(|_| PictureRefusal::Image)
  }

  /// The block's bytes, where a `usize` counts them.
  fn block_len(&self) -> Option<usize> {
    (BLOCK_WORDS_BYTES + self.mime.len())
      .checked_add(self.description.len())?
      .checked_add(self.data.len())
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

/// Bytes read one at a time: a slice's, or those of a block in base64 or
/// in fields, made where they are read.
pub(crate) trait Bytes {
  /// How many there are.
  fn size(&self) -> usize;
  /// The byte at `index`, below [`Self::size`].
  fn at(&self, index: usize) -> u8;
}

impl Bytes for [u8] {
  fn size(&self) -> usize {
    self.len()
  }

  fn at(&self, index: usize) -> u8 {
    self[index]
  }
}

/// The block a picture's fields make, a byte at a time.
impl Bytes for Picture<'_> {
  fn size(&self) -> usize {
    self.block_len().unwrap_or(0)
  }

  fn at(&self, index: usize) -> u8 {
    let byte = |word: u32, at: usize| word.to_be_bytes()[at % 4];
    let [width, height, depth, colours] = self.size;
    let mime = self.mime.as_bytes();
    let description = self.description.as_bytes();
    let mut index = index;
    if index < 8 {
      return byte([self.kind, mime.len() as u32][index / 4], index);
    }
    index -= 8;
    if index < mime.len() {
      return mime[index];
    }
    index -= mime.len();
    if index < 4 {
      return byte(description.len() as u32, index);
    }
    index -= 4;
    if index < description.len() {
      return description[index];
    }
    index -= description.len();
    if index < 20 {
      let words = [width, height, depth, colours, self.data.len() as u32];
      return byte(words[index / 4], index);
    }
    self.data[index - 20]
  }
}

/// A run of bytes within others.
#[derive(Clone, Copy)]
struct Window<'b, B: ?Sized> {
  bytes: &'b B,
  start: usize,
  len: usize,
}

impl<'b, B: Bytes + ?Sized> Window<'b, B> {
  /// All of `bytes`.
  fn new(bytes: &'b B) -> Self {
    Self {
      bytes,
      start: 0,
      len: bytes.size(),
    }
  }

  fn len(&self) -> usize {
    self.len
  }

  /// The `len` bytes from `at`, within these.
  fn window(&self, at: usize, len: usize) -> Self {
    debug_assert!(at.checked_add(len).is_some_and(|end| end <= self.len));
    Self {
      bytes: self.bytes,
      start: self.start + at,
      len,
    }
  }

  fn get(&self, at: usize) -> Option<u8> {
    (at < self.len).then(|| self.bytes.at(self.start + at))
  }

  /// The `N` bytes from `at`.
  fn array<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
    let end = at.checked_add(N)?;
    (end <= self.len).then(|| core::array::from_fn(|nth| self.bytes.at(self.start + at + nth)))
  }

  fn be16(&self, at: usize) -> Option<u32> {
    self
      .array(at)
      .map(|bytes| u32::from(u16::from_be_bytes(bytes)))
  }

  fn le16(&self, at: usize) -> Option<u32> {
    self
      .array(at)
      .map(|bytes| u32::from(u16::from_le_bytes(bytes)))
  }

  fn be32(&self, at: usize) -> Option<u32> {
    self.array(at).map(u32::from_be_bytes)
  }

  fn le32(&self, at: usize) -> Option<u32> {
    self.array(at).map(u32::from_le_bytes)
  }

  /// Whether the bytes begin with `magic`.
  fn starts_with(&self, magic: &[u8]) -> bool {
    magic.len() <= self.len
      && magic
        .iter()
        .enumerate()
        .all(|(at, &byte)| self.get(at) == Some(byte))
  }

  /// Whether the bytes are `other`'s, but for the case of ASCII letters.
  fn eq_ignore_ascii_case(&self, other: &[u8]) -> bool {
    self.len == other.len()
      && other.iter().enumerate().all(|(at, byte)| {
        self
          .get(at)
          .is_some_and(|own| own.eq_ignore_ascii_case(byte))
      })
  }

  /// Whether `byte` is among them.
  fn holds(&self, byte: u8) -> bool {
    (0..self.len).any(|at| self.get(at) == Some(byte))
  }
}

/// What a reader hands an application of a picture, against its block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Read {
  /// Whether it hands out the picture of the block's type, MIME type,
  /// description and data — false where it drops it.
  pub(crate) kept: bool,
  /// Whether it hands out the width and the height the block states —
  /// opusfile, and the depth and the count of colours. True of a picture
  /// it drops, of which it hands out nothing.
  pub(crate) sized: bool,
}

/// A picture a reader drops.
const DROPPED: Read = Read {
  kept: false,
  sized: true,
};

/// What FFmpeg's reader hands an application of a picture field's value
/// ([the module](self#what-the-readers-hand-an-application-of-a-picture)).
#[cfg(feature = "alloc")]
pub(crate) fn ffmpeg(value: &[u8]) -> Read {
  Base64::new(value).map_or(DROPPED, |block| ffmpeg_block(&block))
}

/// What opusfile hands an application of a picture field's value, of
/// the Opus stream it opens.
#[cfg(feature = "alloc")]
pub(crate) fn opusfile(value: &[u8]) -> Read {
  // A C string to opusfile.
  let value = value.split(|&byte| byte == 0).next().unwrap_or(value);
  Opus64::new(value).map_or(DROPPED, |block| opusfile_block(&block))
}

/// The reader each judgement is of, in the order a muxer reports them.
#[cfg(feature = "alloc")]
pub(crate) const READERS: [(Reader, Judge); 2] =
  [(Reader::Ffmpeg, ffmpeg), (Reader::Opusfile, opusfile)];

/// A reader's judgement of a picture field's value.
#[cfg(feature = "alloc")]
pub(crate) type Judge = fn(&[u8]) -> Read;

/// The decoders FFmpeg's reader gives a picture, by its MIME type
/// (`ff_id3v2_mime_tags`, `id3v2.c` 136–148), or a PNG's by its
/// signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codec {
  Gif,
  Mjpeg,
  Jpegxl,
  Png,
  Tiff,
  Bmp,
  Webp,
}

/// The MIME types FFmpeg's reader takes a picture of, compared up to a
/// NUL, and the decoder each names (`ff_id3v2_mime_tags`, `id3v2.c`
/// 136–148).
const MIME_TYPES: [(&[u8], Codec); 10] = [
  (b"image/gif", Codec::Gif),
  (b"image/jpeg", Codec::Mjpeg),
  (b"image/jpg", Codec::Mjpeg),
  (b"image/jxl", Codec::Jpegxl),
  (b"image/png", Codec::Png),
  (b"image/tiff", Codec::Tiff),
  (b"image/bmp", Codec::Bmp),
  (b"image/webp", Codec::Webp),
  (b"JPG", Codec::Mjpeg),
  (b"PNG", Codec::Png),
];

/// What FFmpeg's reader hands out of a block (`ff_flac_parse_picture`,
/// `flac_picture.c` 32–150): a type it names (20 at most), a MIME type it
/// knows, a description of no NUL, and data of a byte at least within the
/// block, after which it passes over what is left; and the width and the
/// height of the image's own header, within `av_image_check_size2`'s
/// bounds.
fn ffmpeg_block<B: Bytes + ?Sized>(block: &B) -> Read {
  let block = Window::new(block);
  let read = || -> Option<Read> {
    let kind = block.be32(0)?;
    let mime = block.be32(4)? as usize;
    let mime_end = 8usize.checked_add(mime)?;
    let description = block.be32(mime_end)? as usize;
    let description_end = (mime_end + 4).checked_add(description)?;
    let width = block.be32(description_end)?;
    let height = block.be32(description_end + 4)?;
    let data = block.be32(description_end + 16)? as usize;
    let data_start = description_end + 20;
    let data_end = data_start.checked_add(data)?;
    if !(1..64).contains(&mime) || data == 0 || data_end > block.len() {
      return None;
    }
    let mime_read = block.window(8, mime);
    let mime_read = mime_read.window(
      0,
      (0..mime)
        .find(|&at| mime_read.get(at) == Some(0))
        .unwrap_or(mime),
    );
    let &(_, codec) = MIME_TYPES
      .iter()
      .find(|(known, _)| mime_read.len() == known.len() && mime_read.starts_with(known))?;
    let image = block.window(data_start, data);
    let codec = if image.starts_with(&PNG_SIGNATURE) {
      Codec::Png
    } else {
      codec
    };
    Some(Read {
      kept: kind <= KIND_MAX && !block.window(mime_end + 4, description).holds(0),
      sized: size_checked(width, height)
        && ffmpeg_dimensions(codec, &image) == Some((width, height)),
    })
  };
  read().unwrap_or(DROPPED)
}

/// Whether `av_image_check_size2` takes a width and a height (`imgutils.c`
/// 289–311, of no pixel format): neither 0, each within 31 bits, and the
/// picture's bytes, at 8 a pixel and 128 pixels more each way, within
/// them. `avcodec_open2` makes a size it refuses 0 by 0.
fn size_checked(width: u32, height: u32) -> bool {
  let limit = i32::MAX as u64;
  let stride = 8 * u64::from(width) + 8 * 128;
  width != 0
    && height != 0
    && u64::from(width) <= limit
    && u64::from(height) <= limit
    && stride < limit
    && stride * (u64::from(height) + 128) < limit
}

/// The width and the height FFmpeg's decoder of `codec` sets of `image`,
/// as it reads its header, where this crate reads it as the decoder does.
fn ffmpeg_dimensions<B: Bytes + ?Sized>(codec: Codec, image: &Window<'_, B>) -> Option<(u32, u32)> {
  match codec {
    Codec::Mjpeg => jpeg_frame(image).map(|frame| (frame.width, frame.height)),
    Codec::Png => png_header(image),
    Codec::Gif => gif_screen(image),
    Codec::Bmp => bmp_header(image).map(|bmp| (bmp.width, bmp.height)),
    Codec::Tiff => tiff_directory(image).map(|tiff| (tiff.width, tiff.height)),
    Codec::Webp => webp_frame(image).map(|webp| (webp.width, webp.height)),
    // A JPEG XL's size is coded in its own bits: one this crate does not
    // read.
    Codec::Jpegxl => None,
  }
}

/// A JPEG's frame header.
struct JpegFrame {
  width: u32,
  height: u32,
  precision: u8,
  components: u8,
}

/// A JPEG's first frame header, as FFmpeg's decoder finds it: from the
/// start of the image, segments each of its length — a table of
/// quantisation or Huffman codes, of exactly its tables; a restart
/// interval; an application's or a comment — and then a frame of a coding
/// the decoder decodes (`ff_mjpeg_decode_frame`, `mjpegdec.c` 2420–2620;
/// `ff_mjpeg_decode_sof`, 310–460). Of any other marker before it, or a
/// segment the decoder would read a part of, none.
fn jpeg_frame<B: Bytes + ?Sized>(image: &Window<'_, B>) -> Option<JpegFrame> {
  if !image.starts_with(&[0xFF, 0xD8]) {
    return None;
  }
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
        return Some(JpegFrame {
          precision: image.get(at + 2)?,
          height: image.be16(at + 3)?,
          width: image.be16(at + 5)?,
          components: image.get(at + 7)?,
        });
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

/// A PNG's width and height, of its first chunk, its `IHDR` (PNG, section
/// 11.2.2; `decode_ihdr`, `pngdec.c`).
fn png_header<B: Bytes + ?Sized>(image: &Window<'_, B>) -> Option<(u32, u32)> {
  (image.starts_with(&PNG_SIGNATURE)
    && image.be32(8)? == 13
    && image.array(12)? == *b"IHDR"
    && image.len() >= 8 + 12 + 13)
    .then_some((image.be32(16)?, image.be32(20)?))
}

/// A GIF's logical screen's width and height (GIF89a, section 18;
/// `gif_read_header`, `gifdec.c`).
fn gif_screen<B: Bytes + ?Sized>(image: &Window<'_, B>) -> Option<(u32, u32)> {
  ((image.starts_with(b"GIF87a") || image.starts_with(b"GIF89a")) && image.len() >= 13)
    .then_some((image.le16(6)?, image.le16(8)?))
}

/// A BMP's information header.
struct BmpHeader {
  width: u32,
  height: u32,
  depth: u32,
  colours: u32,
}

/// A BMP's width and height as FFmpeg's decoder reads them
/// (`bmp_decode_frame`, `bmp.c` 31–135): of a core header of 12 bytes,
/// or an information header of 40, 56, 64, 108 or 124, the file's sizes
/// as the decoder takes them; a height below zero of an image stored top
/// down. Its depth and the colours of its palette beside.
fn bmp_header<B: Bytes + ?Sized>(image: &Window<'_, B>) -> Option<BmpHeader> {
  if !image.starts_with(b"BM") || image.len() < 14 {
    return None;
  }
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
  Some(BmpHeader {
    width: width as u32,
    height: height.unsigned_abs(),
    depth,
    colours,
  })
}

/// A TIFF's first directory.
struct TiffDirectory {
  width: u32,
  height: u32,
  depth: u32,
}

/// A TIFF's width and height, of its first directory, as FFmpeg's decoder
/// reads them (`decode_frame`, `tiff.c` 1950–2060; `tiff_decode_tag`,
/// 1265–1330): each a value of a byte, 16 or 32 bits within 31 bits. Of
/// a directory that names itself a reduced image (`NewSubfileType`), or
/// names others (`SubIFDs`), which the decoder may read in its place,
/// none. Its depth beside: the bits of its samples (`BitsPerSample`).
fn tiff_directory<B: Bytes + ?Sized>(image: &Window<'_, B>) -> Option<TiffDirectory> {
  let little = match image.array(0)? {
    [b'I', b'I'] => true,
    [b'M', b'M'] => false,
    _ => return None,
  };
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
  if u16_at(2)? != 42 {
    return None;
  }
  let directory = u32_at(4)? as usize;
  if directory.checked_add(14)? > image.len() {
    return None;
  }
  let entries = u16_at(directory)? as usize;
  let (mut width, mut height) = (None, None);
  let (mut depth, mut samples) = (None, 1);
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
      277 => samples = value,
      330 => return None,
      _ => {}
    }
  }
  let (width, height) = (width?, height?);
  (width <= i32::MAX as u32 && height <= i32::MAX as u32).then_some(TiffDirectory {
    width,
    height,
    depth: depth.unwrap_or(samples),
  })
}

/// A WebP's frame.
struct WebpFrame {
  width: u32,
  height: u32,
  alpha: bool,
}

/// A simple WebP's width and height, of its one frame — a `VP8 ` key
/// frame's (RFC 6386, section 9.1) or a `VP8L` image's (RFC 9649, section
/// 3.2) — as FFmpeg's decoder reads them (`webp_decode_frame`, `webp.c`).
/// Of an extended WebP (`VP8X`), of a canvas and frames, none.
fn webp_frame<B: Bytes + ?Sized>(image: &Window<'_, B>) -> Option<WebpFrame> {
  let riff = image.le32(4)? as usize;
  if !image.starts_with(b"RIFF") || image.array(8)? != *b"WEBP" || riff > image.len() - 8 {
    return None;
  }
  match &image.array(12)? {
    b"VP8 " if image.get(20)? & 1 == 0 && image.array(23)? == [0x9D, 0x01, 0x2A] => {
      Some(WebpFrame {
        width: image.le16(26)? & 0x3FFF,
        height: image.le16(28)? & 0x3FFF,
        alpha: false,
      })
    }
    b"VP8L" if image.get(20)? == 0x2F => {
      let bits = image.le32(21)?;
      Some(WebpFrame {
        width: (bits & 0x3FFF) + 1,
        height: (bits >> 14 & 0x3FFF) + 1,
        alpha: bits >> 28 & 1 == 1,
      })
    }
    _ => None,
  }
}

/// The images [`Picture::from_image`] makes a block of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
  Jpeg,
  Png,
  Gif,
  Bmp,
  Tiff,
  Webp,
}

impl Format {
  /// The format of `image`, by its first bytes.
  fn of<B: Bytes + ?Sized>(image: &Window<'_, B>) -> Option<Self> {
    if image.starts_with(&[0xFF, 0xD8, 0xFF]) {
      Some(Self::Jpeg)
    } else if image.starts_with(&PNG_SIGNATURE) {
      Some(Self::Png)
    } else if image.starts_with(b"GIF87a") || image.starts_with(b"GIF89a") {
      Some(Self::Gif)
    } else if image.starts_with(b"BM") {
      Some(Self::Bmp)
    } else if image.starts_with(b"II*\0") || image.starts_with(b"MM\0*") {
      Some(Self::Tiff)
    } else if image.starts_with(b"RIFF") && image.array(8) == Some(*b"WEBP") {
      Some(Self::Webp)
    } else {
      None
    }
  }

  const fn mime(self) -> &'static str {
    match self {
      Self::Jpeg => "image/jpeg",
      Self::Png => "image/png",
      Self::Gif => "image/gif",
      Self::Bmp => "image/bmp",
      Self::Tiff => "image/tiff",
      Self::Webp => "image/webp",
    }
  }

  /// The decoder FFmpeg's reader gives the format's MIME type.
  const fn codec(self) -> Codec {
    match self {
      Self::Jpeg => Codec::Mjpeg,
      Self::Png => Codec::Png,
      Self::Gif => Codec::Gif,
      Self::Bmp => Codec::Bmp,
      Self::Tiff => Codec::Tiff,
      Self::Webp => Codec::Webp,
    }
  }

  /// The depth and the count of colours a block of `image` states.
  fn depth_and_colours<B: Bytes + ?Sized>(self, image: &Window<'_, B>) -> Option<[u32; 2]> {
    match self {
      Self::Jpeg | Self::Png | Self::Gif => match opusfile_extract(self, image) {
        Some([_, _, depth, colours]) => Some([depth, colours]),
        // A frame opusfile does not find, of which it hands out the
        // block's.
        None if self == Self::Jpeg => jpeg_frame(image)
          .map(|frame| [u32::from(frame.precision) * u32::from(frame.components), 0]),
        None => None,
      },
      Self::Bmp => bmp_header(image).map(|bmp| [bmp.depth, bmp.colours]),
      Self::Tiff => tiff_directory(image).map(|tiff| [tiff.depth, 0]),
      Self::Webp => webp_frame(image).map(|webp| [if webp.alpha { 32 } else { 24 }, 0]),
    }
  }
}

/// What opusfile hands out of a block (`opus_picture_tag_parse_impl`,
/// `info.c` 575–735): it refuses a MIME type, a description or data past
/// the block, a width, a height or a depth of 0 beside a number that is
/// not, and a picture of type 1 other than a PNG of 32 by 32; of a JPEG,
/// a PNG or a GIF it finds, it hands out the image's width, height, depth
/// and colours in place of the block's.
fn opusfile_block<B: Bytes + ?Sized>(block: &B) -> Read {
  let block = Window::new(block);
  let read = || -> Option<Read> {
    let size = block.len();
    // `opus_picture_tag_parse` refuses a block shorter.
    if size < BLOCK_WORDS_BYTES {
      return None;
    }
    let kind = block.be32(0)?;
    let mime = block.be32(4)? as usize;
    if mime > size - BLOCK_WORDS_BYTES {
      return None;
    }
    let description = block.be32(8 + mime)? as usize;
    if description > size - mime - BLOCK_WORDS_BYTES {
      return None;
    }
    let at = 12 + mime + description;
    let stated = [
      block.be32(at)?,
      block.be32(at + 4)?,
      block.be32(at + 8)?,
      block.be32(at + 12)?,
    ];
    let [width, height, depth, _] = stated;
    if (width == 0 || height == 0 || depth == 0) && stated != [0; 4] {
      return None;
    }
    let data = block.be32(at + 16)? as usize;
    let data_start = at + 20;
    if data > size - data_start {
      return None;
    }
    let mime = block.window(8, mime);
    let image = block.window(data_start, data);
    let mut handed = stated;
    if mime.starts_with(b"-->") && mime.len() == 3 {
      // A URL.
      if kind == 1 && (width, height) != (0, 0) && (width, height) != (32, 32) {
        return None;
      }
    } else {
      let format = opusfile_format(&mime, &image);
      if let Some(extracted) = format.and_then(|format| opusfile_extract(format, &image)) {
        handed = extracted;
      }
      if kind == 1 && (format != Some(Format::Png) || handed[..2] != [32, 32]) {
        return None;
      }
    }
    Some(Read {
      kept: kind <= i32::MAX as u32
        && !mime.holds(0)
        && !block.window(12 + mime.len(), description).holds(0),
      sized: handed == stated,
    })
  };
  read().unwrap_or(DROPPED)
}

/// The format opusfile finds of a picture: a JPEG, a PNG or a GIF of its
/// MIME type, in any case, whose bytes begin as the format's do; or, of
/// no MIME type or `image/`, of whichever its bytes begin as.
fn opusfile_format<B: Bytes + ?Sized>(
  mime: &Window<'_, B>,
  image: &Window<'_, B>,
) -> Option<Format> {
  let is = |format: Format| match format {
    Format::Jpeg => image.starts_with(&[0xFF, 0xD8, 0xFF]),
    Format::Png => image.starts_with(&PNG_SIGNATURE),
    _ => image.starts_with(b"GIF87a") || image.starts_with(b"GIF89a"),
  };
  let named = [Format::Jpeg, Format::Png, Format::Gif]
    .into_iter()
    .find(|format| mime.eq_ignore_ascii_case(format.mime().as_bytes()));
  match named {
    Some(format) => is(format).then_some(format),
    None if mime.len() == 0 || mime.eq_ignore_ascii_case(b"image/") => {
      [Format::Jpeg, Format::Png, Format::Gif]
        .into_iter()
        .find(|&format| is(format))
    }
    None => None,
  }
}

/// The width, the height, the depth and the count of colours opusfile
/// reads of an image of `format` it found, where it reads them
/// (`op_extract_jpeg_params`, `op_extract_png_params`,
/// `op_extract_gif_params`, `info.c` 459–571).
fn opusfile_extract<B: Bytes + ?Sized>(format: Format, image: &Window<'_, B>) -> Option<[u32; 4]> {
  let size = image.len();
  match format {
    Format::Jpeg => {
      if !image.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
      }
      let mut at = 2;
      loop {
        while image.get(at).is_some_and(|byte| byte != 0xFF) {
          at += 1;
        }
        while image.get(at) == Some(0xFF) {
          at += 1;
        }
        let marker = image.get(at)?;
        at += 1;
        if at >= size || (0xD8..=0xDA).contains(&marker) {
          return None;
        }
        if (0xD0..=0xD7).contains(&marker) {
          continue;
        }
        let length = image.be16(at)? as usize;
        if length < 2 || size - at < length {
          return None;
        }
        if marker == 0xC0 || (marker > 0xC0 && marker < 0xD0 && marker & 3 != 0) {
          if length < 8 {
            return None;
          }
          return Some([
            image.be16(at + 5)?,
            image.be16(at + 3)?,
            u32::from(image.get(at + 2)?) * u32::from(image.get(at + 7)?),
            0,
          ]);
        }
        at += length;
      }
    }
    Format::Png => {
      if !image.starts_with(&PNG_SIGNATURE) {
        return None;
      }
      let mut read = [0u32; 4];
      let mut palette = None;
      let mut at = 8;
      while size - at >= 12 {
        let chunk = image.be32(at)? as usize;
        if chunk > size - (at + 12) {
          break;
        }
        let name = image.array(at + 4)?;
        if chunk == 13 && name == *b"IHDR" {
          read[0] = image.be32(at + 8)?;
          read[1] = image.be32(at + 12)?;
          let colour = image.get(at + 17)?;
          if colour == 3 {
            read[2] = 24;
            palette = Some(true);
          } else {
            let sample = u32::from(image.get(at + 16)?);
            match colour {
              0 => read[2] = sample,
              2 => read[2] = sample * 3,
              4 => read[2] = sample * 2,
              6 => read[2] = sample * 4,
              _ => {}
            }
            read[3] = 0;
            palette = Some(false);
            break;
          }
        } else if palette == Some(true) && name == *b"PLTE" {
          read[3] = (chunk / 3) as u32;
          break;
        }
        at += 12 + chunk;
      }
      palette.map(|_| read)
    }
    Format::Gif => {
      if size < 14 || !(image.starts_with(b"GIF87a") || image.starts_with(b"GIF89a")) {
        return None;
      }
      Some([
        image.le16(6)?,
        image.le16(8)?,
        24,
        1 << ((image.get(10)? & 7) + 1),
      ])
    }
    Format::Bmp | Format::Tiff | Format::Webp => None,
  }
}

/// Base64 text, as FFmpeg's `av_base64_decode` reads it: the characters
/// of the alphabet up to the first that is not, a last one left of a
/// group of four making no byte.
#[cfg(feature = "alloc")]
pub(crate) struct Base64<'a>(&'a [u8]);

#[cfg(feature = "alloc")]
impl<'a> Base64<'a> {
  /// The text of `value` the reader decodes, where it takes what it
  /// decodes: the first character after it is a `=` or a NUL, which ends
  /// the reader's string, or there is none. The reader refuses the value
  /// where it is any other (`base64.c` 74–138, `map2`).
  pub(crate) fn new(value: &'a [u8]) -> Option<Self> {
    let text = value
      .iter()
      .take_while(|&&byte| sextet(byte).is_some())
      .count();
    matches!(value.get(text), None | Some(b'=' | 0)).then(|| Self(&value[..text]))
  }
}

#[cfg(feature = "alloc")]
impl Bytes for Base64<'_> {
  /// The bytes it decodes to.
  fn size(&self) -> usize {
    self.0.len() / 4 * 3 + [0, 0, 1, 2][self.0.len() % 4]
  }

  fn at(&self, index: usize) -> u8 {
    let group = &self.0[index / 3 * 4..];
    let sextet = |nth: usize| {
      group
        .get(nth)
        .and_then(|&byte| sextet(byte))
        .map_or(0, u32::from)
    };
    let bits = sextet(0) << 18 | sextet(1) << 12 | sextet(2) << 6 | sextet(3);
    (bits >> (16 - 8 * (index % 3))) as u8
  }
}

/// Base64 text, as `opus_picture_tag_parse` reads it (`info.c` 590–616,
/// 741–757): of a length a multiple of four, of three bytes a group but
/// one for each `=` of the last two characters, and of 32 bytes at
/// least; each character of the alphabet, or a `=` past those bytes.
#[cfg(feature = "alloc")]
struct Opus64<'a> {
  text: &'a [u8],
  bytes: usize,
}

#[cfg(feature = "alloc")]
impl<'a> Opus64<'a> {
  fn new(text: &'a [u8]) -> Option<Self> {
    let length = text.len();
    let bytes = length / 4 * 3;
    if !length.is_multiple_of(4) || bytes < BLOCK_WORDS_BYTES {
      return None;
    }
    let bytes =
      bytes - usize::from(text[length - 1] == b'=') - usize::from(text[length - 2] == b'=');
    let decodes = |(at, &char): (usize, &u8)| {
      sextet(char).is_some() || (char == b'=' && 3 * (at / 4) + at % 4 > bytes)
    };
    (bytes >= BLOCK_WORDS_BYTES && text.iter().enumerate().all(decodes))
      .then_some(Self { text, bytes })
  }
}

#[cfg(feature = "alloc")]
impl Bytes for Opus64<'_> {
  fn size(&self) -> usize {
    self.bytes
  }

  fn at(&self, index: usize) -> u8 {
    Base64(self.text).at(index)
  }
}

/// The six bits a base64 character stands for.
#[cfg(feature = "alloc")]
fn sextet(byte: u8) -> Option<u8> {
  match byte {
    b'A'..=b'Z' => Some(byte - b'A'),
    b'a'..=b'z' => Some(byte - b'a' + 26),
    b'0'..=b'9' => Some(byte - b'0' + 52),
    b'+' => Some(62),
    b'/' => Some(63),
    _ => None,
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// A PNG of 1 by 1 pixel, of grey and alpha, 8 bits each: a depth of
  /// 16 to opusfile.
  pub(crate) const PNG_1X1: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0DIHDR\0\0\0\x01\0\0\0\x01\x08\x04\0\0\0\xB5\x1C\x0C\x02\0\0\0\x0BIDAT\x78\xDA\x63\xFC\xFF\x1F\0\x03\x03\x02\0\xEF\xA3\x29\x89\0\0\0\0IEND\xAE\x42\x60\x82";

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

  fn ffmpeg_size(codec: Codec, image: &[u8]) -> Option<(u32, u32)> {
    ffmpeg_dimensions(codec, &Window::new(image))
  }

  fn opusfile_size(format: Format, image: &[u8]) -> Option<[u32; 4]> {
    opusfile_extract(format, &Window::new(image))
  }

  /// **An image's size is read as its decoder reads it, and an image
  /// whose header is laid out otherwise is told apart**: a JPEG's first
  /// frame after segments each of its length — tables of exactly their
  /// bytes, an application's, a comment, a thumbnail within one — and
  /// none where a marker before it is another, or a table leaves a byte
  /// the decoder would search for a marker; a PNG's first chunk; a GIF's
  /// screen; a BMP's two headers, top down too; a TIFF's first directory,
  /// in either order of bytes, but one of a reduced image or of others;
  /// a WebP's one frame, but an extended WebP's; and no JPEG XL's.
  /// opusfile's own reading of a JPEG, a PNG and a GIF beside.
  #[test]
  fn an_images_size_is_read_as_its_decoder_reads_it() {
    let tables = jpeg_tables();
    let image = jpeg(0xC0, (16, 8), &tables);
    assert_eq!(ffmpeg_size(Codec::Mjpeg, &image), Some((16, 8)));
    assert_eq!(opusfile_size(Format::Jpeg, &image), Some([16, 8, 24, 0]));
    for marker in [0xC1, 0xC2, 0xC3, 0xF7] {
      assert_eq!(
        ffmpeg_size(Codec::Mjpeg, &jpeg(marker, (5, 7), &tables)),
        Some((5, 7))
      );
    }
    // A thumbnail within an application's segment is passed over, by
    // both.
    let thumbnail = jpeg(0xC0, (1, 1), &[]);
    let exif = segment(0xE1, &[&b"Exif\0\0"[..], &thumbnail].concat());
    let image = jpeg(0xC0, (16, 8), &[&exif[..], &tables].concat());
    assert_eq!(ffmpeg_size(Codec::Mjpeg, &image), Some((16, 8)));
    assert_eq!(opusfile_size(Format::Jpeg, &image), Some([16, 8, 24, 0]));
    // Fill bytes before a marker.
    let image = jpeg(0xC0, (16, 8), &[&[0xFF, 0xFF][..], &tables].concat());
    assert_eq!(ffmpeg_size(Codec::Mjpeg, &image), Some((16, 8)));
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
      assert_eq!(ffmpeg_size(Codec::Mjpeg, &image), None, "{case}");
    }
    // Bytes between segments, and a frame too short.
    let image = jpeg(0xC0, (16, 8), &[&tables[..], &[0x00]].concat());
    assert_eq!(ffmpeg_size(Codec::Mjpeg, &image), None);
    let short = [&[0xFF, 0xD8][..], &segment(0xC0, &[8, 0, 8, 0, 16])].concat();
    assert_eq!(ffmpeg_size(Codec::Mjpeg, &short), None);
    assert_eq!(opusfile_size(Format::Jpeg, &short), None);

    assert_eq!(ffmpeg_size(Codec::Png, PNG_1X1), Some((1, 1)));
    assert_eq!(opusfile_size(Format::Png, PNG_1X1), Some([1, 1, 16, 0]));
    // A chunk before the header: FFmpeg's decoder reads it, and this
    // crate does not tell its size; opusfile finds the header after it.
    let texted = png((3, 2), 2, 8, None, true);
    assert_eq!(ffmpeg_size(Codec::Png, &texted), None);
    assert_eq!(opusfile_size(Format::Png, &texted), Some([3, 2, 24, 0]));
    let palette = png((3, 2), 3, 8, Some(5), false);
    assert_eq!(ffmpeg_size(Codec::Png, &palette), Some((3, 2)));
    assert_eq!(opusfile_size(Format::Png, &palette), Some([3, 2, 24, 5]));
    for (colour, bits, depth) in [(0, 16, 16), (4, 8, 16), (6, 8, 32), (6, 16, 64)] {
      let image = png((3, 2), colour, bits, None, false);
      assert_eq!(opusfile_size(Format::Png, &image), Some([3, 2, depth, 0]));
    }
    // Of a colour type of none of these, opusfile reads no depth.
    let image = png((3, 2), 5, 8, None, false);
    assert_eq!(opusfile_size(Format::Png, &image), Some([3, 2, 0, 0]));

    let image = gif((16, 8), 0x81);
    assert_eq!(ffmpeg_size(Codec::Gif, &image), Some((16, 8)));
    assert_eq!(opusfile_size(Format::Gif, &image), Some([16, 8, 24, 4]));
    assert_eq!(ffmpeg_size(Codec::Gif, &image[..12]), None);
    assert_eq!(ffmpeg_size(Codec::Gif, &image[..13]), Some((16, 8)));
    assert_eq!(opusfile_size(Format::Gif, &image[..13]), None);

    assert_eq!(
      ffmpeg_size(Codec::Bmp, &bmp(40, (16, 8), 24, 0)),
      Some((16, 8))
    );
    assert_eq!(
      ffmpeg_size(Codec::Bmp, &bmp(40, (16, -8), 24, 0)),
      Some((16, 8))
    );
    assert_eq!(
      ffmpeg_size(Codec::Bmp, &bmp(12, (16, 8), 24, 0)),
      Some((16, 8))
    );
    for (case, image) in [
      ("a header of 52 bytes", bmp(52, (16, 8), 24, 0)),
      ("no width", bmp(40, (0, 8), 24, 0)),
      ("a width below zero", bmp(40, (-16, 8), 24, 0)),
      ("no height", bmp(40, (16, 0), 24, 0)),
    ] {
      assert_eq!(ffmpeg_size(Codec::Bmp, &image), None, "{case}");
    }

    let bits = [8u16, 8, 8].map(u16::to_le_bytes).concat();
    let image = tiff(true, &tiff_entries((16, 8)), &bits);
    assert_eq!(ffmpeg_size(Codec::Tiff, &image), Some((16, 8)));
    let directory = tiff_directory(&Window::new(&image[..])).expect("a directory");
    assert_eq!(directory.depth, 24);
    let bits = [8u16, 8, 8].map(u16::to_be_bytes).concat();
    let image = tiff(false, &tiff_entries((16, 8)), &bits);
    assert_eq!(ffmpeg_size(Codec::Tiff, &image), Some((16, 8)));
    let short = [(256, 3, 1, 16), (257, 1, 1, 8)];
    assert_eq!(
      ffmpeg_size(Codec::Tiff, &tiff(true, &short, &[])),
      Some((16, 8))
    );
    let mut reduced = tiff_entries((16, 8));
    reduced[0].3 = 1;
    let mut wide = tiff_entries((16, 8));
    wide[1].3 = 1 << 31;
    let mut counted = tiff_entries((16, 8));
    counted[1].2 = 2;
    for (case, entries) in [
      ("a reduced image", &reduced[..]),
      (
        "others named",
        &[(256, 4, 1, 16), (257, 4, 1, 8), (330, 4, 1, 0)][..],
      ),
      ("a width past 31 bits", &wide[..]),
      ("a width of two values", &counted[..]),
      ("no height", &[(256, 4, 1, 16)][..]),
    ] {
      assert_eq!(
        ffmpeg_size(Codec::Tiff, &tiff(true, entries, &[])),
        None,
        "{case}"
      );
    }

    assert_eq!(
      ffmpeg_size(Codec::Webp, &webp(true, (16, 8), false)),
      Some((16, 8))
    );
    assert_eq!(
      ffmpeg_size(Codec::Webp, &webp(false, (16, 8), false)),
      Some((16, 8))
    );
    // A VP8 frame of its scale bits set: its size is the low 14 bits of
    // each field, as the decoder reads it (REVIEW-7, 62).
    let mut scaled = webp(false, (16, 8), false);
    scaled[27] |= 0x40;
    scaled[29] |= 0x80;
    assert_eq!(ffmpeg_size(Codec::Webp, &scaled), Some((16, 8)));
    let mut extended = webp(true, (16, 8), false);
    extended[12..16].copy_from_slice(b"VP8X");
    assert_eq!(ffmpeg_size(Codec::Webp, &extended), None);
    let mut long = webp(true, (16, 8), false);
    long[4] += 1;
    assert_eq!(ffmpeg_size(Codec::Webp, &long), None);

    assert_eq!(ffmpeg_size(Codec::Jpegxl, b"\xFF\x0A\xFA\x7F"), None);
  }

  /// **The sizes `av_image_check_size2` takes, and no other**: neither 0,
  /// each within 31 bits, and their bytes at 8 a pixel, 128 more each
  /// way, below 2³¹ − 1 — a row's bytes among them, on their own: of
  /// 2³¹ − 128 by 2³⁰ − 128, a row's are 2³⁴ and the product 2⁶⁴, which
  /// no 64 bits hold (REVIEW-7, 62).
  #[test]
  fn the_sizes_ffmpeg_takes_are_told() {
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
      assert_eq!(size_checked(size.0, size.1), taken, "{size:?}");
    }
  }

  /// **FFmpeg's reader's size of a picture is the block's only where the
  /// block states the image's own, of a size it takes**: of each format
  /// it decodes, the image's size reads as stated, and another does not;
  /// a PNG's signature names its decoder, whatever the MIME type; a JPEG
  /// XL's, and data that is no image of its MIME type, do not read as
  /// stated, whatever the block states.
  #[test]
  #[cfg(feature = "alloc")]
  fn ffmpegs_size_of_a_picture_is_judged_against_its_image() {
    use crate::comment::tests::{base64, picture};
    let read = |mime: &[u8], size, data: &[u8]| {
      ffmpeg(base64(&picture(3, mime, b"", size, data)).as_bytes())
    };
    let bits = [8u16, 8, 8].map(u16::to_le_bytes).concat();
    // The MIME type, the image, and its size.
    type Image = (&'static [u8], Vec<u8>, (u32, u32));
    let images: [Image; 7] = [
      (b"image/jpeg", jpeg(0xC0, (16, 8), &jpeg_tables()), (16, 8)),
      (b"image/png", PNG_1X1.to_vec(), (1, 1)),
      (b"image/gif", gif((16, 8), 0x81), (16, 8)),
      (b"image/bmp", bmp(40, (16, 8), 24, 0), (16, 8)),
      (
        b"image/tiff",
        tiff(true, &tiff_entries((16, 8)), &bits),
        (16, 8),
      ),
      (b"image/webp", webp(true, (16, 8), true), (16, 8)),
      (b"JPG", jpeg(0xC0, (16, 8), &jpeg_tables()), (16, 8)),
    ];
    for (mime, image, size) in &images {
      assert_eq!(
        read(mime, *size, image),
        Read {
          kept: true,
          sized: true
        }
      );
      for other in [(0, 0), (640, 480), (0, 8), (1, 1), (size.0, size.1 + 1)] {
        if other == *size {
          continue;
        }
        assert_eq!(
          read(mime, other, image),
          Read {
            kept: true,
            sized: false
          },
          "{other:?}"
        );
      }
    }
    assert_eq!(
      read(b"image/webp", (1, 1), PNG_1X1),
      Read {
        kept: true,
        sized: true
      }
    );
    assert_eq!(
      read(b"image/jxl", (1, 1), b"\xFF\x0A\xFA\x7F"),
      Read {
        kept: true,
        sized: false
      }
    );
    assert_eq!(
      read(b"image/jpeg", (1, 1), b"\xFF\xD8\xFF\xE0jpegdata"),
      Read {
        kept: true,
        sized: false
      }
    );
    assert_eq!(
      read(b"image/gif", (16, 8), &bmp(40, (16, 8), 24, 0)),
      Read {
        kept: true,
        sized: false
      }
    );
  }

  /// **opusfile reads a picture as `opus_picture_tag_parse` does**: the
  /// review's table of an Opus track's pictures — a PNG of a padded
  /// value, the value with letters after its padding, with a `=` and
  /// letters after it, five bytes after the data, the value unpadded, a
  /// NUL and letters after the padding, a JPEG of the block's size, of
  /// none stated, of another, a PNG of no size and a depth, a file's icon
  /// of a PNG of 1 by 1, a PNG of `image/webp` — and what else it refuses
  /// or reads otherwise: of a URL, of a MIME type or description of a
  /// NUL, of a type past 31 bits, of lengths past the block, of a `=`
  /// within, of a value short of 32 bytes. Each as the table has it, and
  /// a block of the image's own size and depth read as stated. And the
  /// second review's (REVIEW-7, 62), each beside its control: a last
  /// group of one character and three `=`, refused, where FFmpeg's reader
  /// reads the block whole; a JPEG of the MIME type `image/`, in either
  /// case, whose size opusfile reads of the image; a file's icon of a URL
  /// of no size, read as stated; a JPEG whose scan comes before its frame
  /// header, of the block's size.
  #[test]
  #[cfg(feature = "alloc")]
  fn opusfile_reads_a_picture_as_opus_picture_tag_parse_does() {
    use std::{format, string::String};

    use crate::comment::tests::base64;
    let block = |kind: u32, mime: &[u8], description: &[u8], size: [u32; 4], data: &[u8]| {
      let mut block = kind.to_be_bytes().to_vec();
      for text in [mime, description] {
        block.extend((text.len() as u32).to_be_bytes());
        block.extend(text);
      }
      for word in size.into_iter().chain([data.len() as u32]) {
        block.extend(word.to_be_bytes());
      }
      block.extend(data);
      block
    };
    let png = |size: [u32; 4]| block(3, b"image/png", b"cover", size, PNG_1X1);
    const REFUSED: Read = DROPPED;
    const STATED: Read = Read {
      kept: true,
      sized: true,
    };
    const RESIZED: Read = Read {
      kept: true,
      sized: false,
    };
    const OTHERWISE: Read = Read {
      kept: false,
      sized: true,
    };
    // A block whose base64 ends in `==`.
    let mut description = String::from("cove");
    let padded = loop {
      let block = block(
        3,
        b"image/png",
        description.as_bytes(),
        [1, 1, 24, 0],
        PNG_1X1,
      );
      if block.len() % 3 == 1 {
        break base64(&block);
      }
      description.push('.');
    };
    assert!(padded.ends_with("=="));
    // A block whose base64 is of whole groups, which a character after
    // them leaves no multiple of four long.
    let mut description = String::from("cover");
    let grouped = loop {
      let block = block(
        3,
        b"image/png",
        description.as_bytes(),
        [1, 1, 16, 0],
        PNG_1X1,
      );
      if block.len().is_multiple_of(3) {
        break base64(&block);
      }
      description.push('.');
    };
    // A block and a byte after its data, whose base64 ends in `AA==`.
    let mut description = String::from("cover");
    let trailed = loop {
      let block = [
        &block(
          3,
          b"image/png",
          description.as_bytes(),
          [1, 1, 16, 0],
          PNG_1X1,
        )[..],
        &[0],
      ]
      .concat();
      if block.len() % 3 == 1 {
        break base64(&block);
      }
      description.push('.');
    };
    assert!(trailed.ends_with("AA=="));
    let jpeg = jpeg(0xC0, (16, 8), &jpeg_tables());
    let jpeg_block = |size| block(3, b"image/jpeg", b"cover", size, &jpeg);
    let icon = png_of(32, 32);
    let rows: [(&str, String, Read); 16] = [
      ("a PNG, padded", base64(&png([1, 1, 24, 0])), RESIZED),
      ("padding, then xyz", format!("{padded}xyz"), REFUSED),
      (
        "padding, then =garbage",
        format!("{padded}=garbage"),
        REFUSED,
      ),
      (
        "5 bytes after the data",
        base64(&[&png([1, 1, 24, 0])[..], b"trail"].concat()),
        RESIZED,
      ),
      ("no padding", padded.trim_end_matches('=').into(), REFUSED),
      (
        "padding, then a NUL and xyz",
        format!("{padded}\0xyz"),
        RESIZED,
      ),
      (
        "a JPEG of 16 by 8 stated so",
        base64(&jpeg_block([16, 8, 24, 0])),
        STATED,
      ),
      (
        "a JPEG of 16 by 8 stated 0 by 0",
        base64(&jpeg_block([0, 0, 0, 0])),
        RESIZED,
      ),
      (
        "a JPEG of 16 by 8 stated 640 by 480",
        base64(&jpeg_block([640, 480, 24, 0])),
        RESIZED,
      ),
      (
        "a PNG of no size and a depth",
        base64(&png([0, 0, 24, 0])),
        REFUSED,
      ),
      (
        "an icon of a PNG of 1 by 1",
        base64(&block(1, b"image/png", b"cover", [1, 1, 24, 0], PNG_1X1)),
        REFUSED,
      ),
      (
        "a PNG of image/webp",
        base64(&block(3, b"image/webp", b"cover", [1, 1, 24, 0], PNG_1X1)),
        STATED,
      ),
      ("whole groups", grouped.clone(), STATED),
      (
        "whole groups, then a character",
        format!("{grouped}A"),
        REFUSED,
      ),
      ("a byte after the data, padded", trailed.clone(), STATED),
      (
        "a byte after the data, its last group a character and ===",
        format!("{}===", &trailed[..trailed.len() - 3]),
        REFUSED,
      ),
    ];
    for (row, value, read) in &rows {
      assert_eq!(opusfile(value.as_bytes()), *read, "{row}");
    }
    // FFmpeg's reader reads what opusfile refuses for its length, or for
    // a `=` short of the end.
    for row in [1, 13, 15] {
      let (name, value, _) = &rows[row];
      assert!(
        ffmpeg(value.as_bytes()).kept,
        "{name}: FFmpeg's reader reads it"
      );
    }
    // A JPEG whose scan comes before its frame header, of 16 by 8:
    // opusfile stops at the scan.
    let scan_first = [
      &[0xFF, 0xD8][..],
      &segment(0xDA, &[1, 1, 0, 0, 0x3F, 0]),
      &[0, 1, 2],
      &segment(0xC0, &[8, 0, 8, 0, 16, 1, 1, 0x11, 0]),
      &[0xFF, 0xD9],
    ]
    .concat();
    let others: [(&str, Vec<u8>, Read); 23] = [
      ("a PNG of its depth", png([1, 1, 16, 0]), STATED),
      (
        "an icon of a PNG of 32 by 32",
        block(1, b"image/png", b"", [32, 32, 32, 0], &icon),
        STATED,
      ),
      (
        "an icon of a PNG of none stated",
        block(1, b"image/png", b"", [0; 4], &icon),
        RESIZED,
      ),
      (
        "an icon of a URL",
        block(1, b"-->", b"", [16, 16, 24, 0], b"http://a/b"),
        REFUSED,
      ),
      (
        "an icon of a URL of no size",
        block(1, b"-->", b"", [0; 4], b"http://a/b"),
        STATED,
      ),
      (
        "an icon of a URL of 32 by 32",
        block(1, b"-->", b"", [32, 32, 24, 0], b"http://a/b"),
        STATED,
      ),
      (
        "a URL",
        block(3, b"-->", b"", [16, 8, 24, 0], b"http://a/b"),
        STATED,
      ),
      (
        "a JPEG of a MIME type in capitals",
        block(3, b"IMAGE/JPEG", b"", [16, 8, 24, 0], &jpeg),
        STATED,
      ),
      (
        "a JPEG of no MIME type",
        block(3, b"", b"", [0; 4], &jpeg),
        RESIZED,
      ),
      (
        "a JPEG of image/",
        block(3, b"image/", b"", [16, 8, 24, 0], &jpeg),
        STATED,
      ),
      (
        "a JPEG of image/ stated 640 by 480",
        block(3, b"image/", b"", [640, 480, 24, 0], &jpeg),
        RESIZED,
      ),
      (
        "a JPEG of IMAGE/ stated 640 by 480",
        block(3, b"IMAGE/", b"", [640, 480, 24, 0], &jpeg),
        RESIZED,
      ),
      (
        "a JPEG of image/png",
        block(3, b"image/png", b"", [1, 1, 8, 0], &jpeg),
        STATED,
      ),
      (
        "a GIF of its palette",
        block(3, b"image/gif", b"", [16, 8, 24, 4], &gif((16, 8), 0x81)),
        STATED,
      ),
      (
        "a MIME type of a NUL",
        block(3, b"image/png\0", b"", [1, 1, 16, 0], PNG_1X1),
        OTHERWISE,
      ),
      (
        "a description of a NUL",
        block(3, b"image/png", b"a\0b", [1, 1, 16, 0], PNG_1X1),
        OTHERWISE,
      ),
      (
        "a type past 31 bits",
        block(1 << 31, b"image/png", b"", [1, 1, 16, 0], PNG_1X1),
        OTHERWISE,
      ),
      (
        "a colour count alone",
        block(3, b"image/webp", b"", [0, 0, 0, 1], PNG_1X1),
        REFUSED,
      ),
      (
        "data past the block",
        block(3, b"image/png", b"", [1, 1, 16, 0], PNG_1X1)[..90].to_vec(),
        REFUSED,
      ),
      (
        "no data",
        block(3, b"image/png", b"", [1, 1, 16, 0], b""),
        STATED,
      ),
      (
        "a JPEG of its scan first, stated 640 by 480",
        block(3, b"image/jpeg", b"", [640, 480, 24, 0], &scan_first),
        STATED,
      ),
      (
        "a JPEG of its scan first, stated 0 by 0",
        block(3, b"image/jpeg", b"", [0; 4], &scan_first),
        STATED,
      ),
      (
        "a JPEG of its frame header first, stated 640 by 480",
        block(3, b"image/jpeg", b"", [640, 480, 24, 0], &jpeg),
        RESIZED,
      ),
    ];
    for (row, block, read) in &others {
      assert_eq!(opusfile(base64(block).as_bytes()), *read, "{row}");
    }
    // Lengths past the block.
    let mut mime = png([1, 1, 16, 0]);
    let mime_past = (mime.len() - 32 + 1) as u32;
    mime[4..8].copy_from_slice(&mime_past.to_be_bytes());
    assert_eq!(opusfile(base64(&mime).as_bytes()), REFUSED);
    let mut description = png([1, 1, 16, 0]);
    let description_past = (description.len() - 9 - 32 + 1) as u32;
    description[17..21].copy_from_slice(&description_past.to_be_bytes());
    assert_eq!(opusfile(base64(&description).as_bytes()), REFUSED);
    // A `=` within, and a value of 31 bytes.
    let text = base64(&png([1, 1, 16, 0]));
    let within = format!("{}={}", &text[..8], &text[9..]);
    assert_eq!(opusfile(within.as_bytes()), REFUSED);
    let short = base64(&png([1, 1, 16, 0])[..31]);
    assert_eq!(short.len() % 4, 0);
    assert_eq!(opusfile(short.as_bytes()), REFUSED);
  }

  /// A PNG of `width` by `height`, of red, green, blue and alpha of 8
  /// bits each (colour type 6): a depth of 32 to opusfile.
  #[cfg(feature = "alloc")]
  fn png_of(width: u32, height: u32) -> Vec<u8> {
    png((width, height), 6, 8, None, false)
  }

  /// **A picture made of an image is read by every reader as its block
  /// states, and an image no reader would is refused, by name**: of a
  /// JPEG, a JPEG-LS frame, whose depth opusfile does not read and hands
  /// out of the block (REVIEW-7, 62: the depth is the block's, on disk,
  /// all the same), a PNG — of a palette too — a GIF, a BMP of each
  /// header, a TIFF and a WebP of each frame, the MIME type, the size, the
  /// depth and the colours are the image's, its value is the block's base64, whatever
  /// part a group of three spans, and FFmpeg's reader and opusfile read
  /// it as stated. A type past 20, a description of a NUL, a file's icon
  /// other than a PNG of 32 by 32, and data that is no image this crate
  /// reads the size of as the readers do, are refused; a buffer short of
  /// the value is refused, untouched.
  #[test]
  #[cfg(feature = "alloc")]
  fn a_picture_made_of_an_image_is_read_as_its_block_states() {
    use crate::comment::tests::base64;
    let bits = [8u16, 8, 8].map(u16::to_le_bytes).concat();
    let images: [(Vec<u8>, &str, [u32; 4]); 11] = [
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
      (gif((16, 8), 0x81), "image/gif", [16, 8, 24, 4]),
      (bmp(40, (16, -8), 24, 0), "image/bmp", [16, 8, 24, 0]),
      (bmp(40, (16, 8), 8, 0), "image/bmp", [16, 8, 8, 256]),
      (bmp(12, (16, 8), 4, 0), "image/bmp", [16, 8, 4, 16]),
      (
        tiff(true, &tiff_entries((16, 8)), &bits),
        "image/tiff",
        [16, 8, 24, 0],
      ),
      (webp(true, (16, 8), true), "image/webp", [16, 8, 32, 0]),
      (webp(false, (16, 8), false), "image/webp", [16, 8, 24, 0]),
    ];
    for (image, mime, size) in &images {
      for description in ["", "a", "ab", "abc"] {
        let picture = Picture::from_image(3, description, image).expect(mime);
        assert_eq!(picture.mime(), *mime);
        assert_eq!(
          [
            picture.width(),
            picture.height(),
            picture.depth(),
            picture.colours()
          ],
          *size,
          "{mime}"
        );
        let mut out = vec![0x55; picture.encoded_len() + 2];
        let value = picture.encode_into(&mut out).expect("a value");
        let mut block = 3u32.to_be_bytes().to_vec();
        for text in [mime.as_bytes(), description.as_bytes()] {
          block.extend((text.len() as u32).to_be_bytes());
          block.extend(text);
        }
        for word in size.iter().copied().chain([image.len() as u32]) {
          block.extend(word.to_be_bytes());
        }
        block.extend(image);
        assert_eq!(value, base64(&block), "{mime} {description:?}");
        let stated = Read {
          kept: true,
          sized: true,
        };
        assert_eq!(ffmpeg(value.as_bytes()), stated, "{mime}");
        assert_eq!(opusfile(value.as_bytes()), stated, "{mime}");
        assert_eq!(out[out.len() - 2..], [0x55; 2]);
      }
    }
    let icon = png_of(32, 32);
    assert!(Picture::from_image(1, "", &icon).is_ok());
    let jpeg = jpeg(0xC0, (16, 8), &jpeg_tables());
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
        "an icon of a JPEG",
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
        "a JPEG XL",
        Picture::from_image(3, "", b"\xFF\x0A\xFA\x7F"),
        PictureRefusal::Image,
      ),
      (
        "a PNG of no depth to opusfile",
        Picture::from_image(3, "", &png((3, 2), 5, 8, None, false)),
        PictureRefusal::Image,
      ),
      (
        "a GIF of its screen alone",
        Picture::from_image(3, "", &gif((16, 8), 0)[..13]),
        PictureRefusal::Image,
      ),
      (
        "a GIF of a size FFmpeg's reader makes 0 by 0",
        Picture::from_image(3, "", &gif((65_535, 65_535), 0x81)),
        PictureRefusal::Image,
      ),
      (
        "a BMP of no width",
        Picture::from_image(3, "", &bmp(40, (0, 8), 24, 0)),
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
        "a WebP of a canvas",
        Picture::from_image(3, "", &[&b"RIFF\x0C\0\0\0WEBPVP8X"[..], &[0; 8]].concat()),
        PictureRefusal::Image,
      ),
    ] {
      assert_eq!(refused, Err(refusal), "{case}");
    }
    let picture = Picture::from_image(3, "cover", &jpeg).expect("a picture");
    let needed = picture.encoded_len();
    let mut out = vec![0x55; needed - 1];
    assert_eq!(
      picture.encode_into(&mut out),
      Err(PictureRefusal::BufferTooSmall {
        needed,
        bytes: needed - 1
      })
    );
    assert!(out.iter().all(|&byte| byte == 0x55));
  }
}
