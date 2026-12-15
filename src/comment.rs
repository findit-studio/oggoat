//! The Vorbis comment: a stream's metadata, and its chapters.
//!
//! Every mapping this crate writes carries the same comment structure in
//! its second header packet, behind a prefix of its own
//! ([`crate::mapping`]): a vendor string, then a list of fields, each
//! `NAME=value` (the Ogg Vorbis I specification, section 5; RFC 7845,
//! section 5.2). Lengths are 32 bits, least significant byte first; a name
//! is ASCII `0x20` to `0x7D` without `=`, compared without regard to case;
//! a value is UTF-8.
//!
//! # Chapters
//!
//! A chapter is two fields, by Xiph's chapter extension: `CHAPTERnnn`, its
//! start as `HH:MM:SS.mmm`, and `CHAPTERnnnNAME`, its title, `nnn` a
//! number from 000 to 999. They follow the comment's own fields, as
//! FFmpeg's writer lays them (`ff_vorbiscomment_write`, `vorbiscomment.c`
//! 62–125 in FFmpeg 9.0.1), and FFmpeg's reader makes each a chapter of
//! the file, its id the number (`ogm_chapter`, `oggparsevorbis.c` 43–72).
//!
//! # What a comment cannot say
//!
//! A [`Chapter`] holds what the two fields hold, and nothing else: a
//! number, a start to the millisecond below a hundred hours, a title. A
//! chapter's end, a finer start, or a nesting has no field, and so has no
//! place in the type: nothing a caller states here is dropped. A further
//! field of a chapter — `CHAPTERnnnURL` — is written as a field like any
//! other ([`Comment::with_fields`]).
//!
//! A value is written as it is stated, every byte, and the readers that
//! read it as a C string end it at its first NUL: libopusfile and
//! libvorbisfile hand out a vendor string so, with no length beside it,
//! and one of a NUL is refused by name ([`CommentRefusal::VendorNul`]).
//!
//! # A chapter and a picture are not fields
//!
//! FFmpeg's reader makes a chapter or a picture of a field of their
//! names, and hands out no tag for it. So neither is a field here:
//!
//! - **a chapter** is stated by [`Comment::with_chapters`]. The reader
//!   takes a field for a chapter's start (`ogm_chapter`,
//!   `oggparsevorbis.c` 43–72) of a name of `CHAPTER` in any case and a
//!   number of three characters at most, as `sscanf("%03d")` reads it,
//!   whose value begins as `sscanf("%02d:%02d:%02d.%03d")` reads it — and
//!   drops what follows those four numbers. Such a field is refused by
//!   name ([`CommentRefusal::ChapterField`]). One of another value is a
//!   tag to the reader, and is taken; so is `CHAPTERnnnNAME`, which the
//!   reader takes for a title only of a chapter defined by then: by the
//!   comment of a track read before this one, where a muxer refuses it
//!   the same;
//! - **a picture** is made of an image's bytes and stated by
//!   [`Comment::with_pictures`] ([`crate::picture`]). A field named
//!   `METADATA_BLOCK_PICTURE`, in any case, is refused by name
//!   ([`CommentRefusal::PictureField`]).
//!
//! The reader reads the comments of every stream of a file into one table
//! of chapters, one of each number, so a muxer refuses two tracks whose
//! chapters of one number are not the same
//! (`mux::MuxOpenError::ChapterConflict`).
//!
//! # What FFmpeg's reader keeps of a field
//!
//! FFmpeg's reader makes a stream's fields a dictionary, and hands back
//! other than was written of a field where ([`CommentLoss`]; a muxer
//! reports each by its place, `mux::Uncarried::CommentField`):
//!
//! - **its value is empty**: the reader passes it over — a chapter's
//!   title of no byte as well ([`CommentLoss::Empty`]);
//! - **its value holds a NUL**: the reader reads it up to that, a
//!   chapter's title as well (`vorbis_parse_single_comment`,
//!   `oggparsevorbis.c` 85–145); the readers of the comment's own lengths
//!   read it whole ([`CommentLoss::Nul`]);
//! - **it is one the reader renames**: `ALBUMARTIST` to `album_artist`,
//!   `TRACKNUMBER` to `track`, `DISCNUMBER` to `disc`, `DISCSUBTITLE` to
//!   `disc_subtitle`, `DESCRIPTION` to `comment`, in any case
//!   (`ff_vorbiscomment_metadata_conv`, `vorbiscomment.c` 34–42): its
//!   value is handed back under that name ([`CommentLoss::Renamed`]);
//! - **its name is another field's**, in any case, or the reader renames
//!   one to the other's: it joins their values with `;` under one name,
//!   or lists them under one name, and keeps one of two the same
//!   (`ff_metadata_conv`, `metadata.c`) — the fields are no longer told
//!   apart ([`CommentLoss::Merged`]);
//! - **its value holds a `;`**, which the reader joins values with: the
//!   field reads as two would ([`CommentLoss::Semicolon`]).
//!
//! # Encoding
//!
//! [`Comment::encoded_len`] judges the whole comment and counts its
//! bytes; [`Comment::encode_into`] writes exactly those bytes into the
//! caller's buffer. Neither allocates.

use crate::picture::{self, Picture};

/// The vendor string this crate states where the caller states none.
pub const VENDOR: &str = concat!("oggoat ", env!("CARGO_PKG_VERSION"));

/// The most chapters a comment numbers: 000 to 999.
pub(crate) const CHAPTERS_MAX: usize = 1000;

/// The first start a chapter cannot state: a hundred hours, in
/// milliseconds. Its hours are two digits.
pub(crate) const CHAPTER_START_END_MS: u64 = 100 * 60 * 60 * 1000;

/// The bytes of a chapter's start field: `CHAPTERnnn=HH:MM:SS.mmm`.
const CHAPTER_START_BYTES: usize = 10 + 1 + 12;

/// A chapter: its number, where it starts, and its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chapter<'a> {
  number: u16,
  start_ms: u64,
  title: Option<&'a str>,
}

impl<'a> Chapter<'a> {
  /// The chapter numbered `number`, starting `start_ms` milliseconds into
  /// the stream. A number past 999 or a start of a hundred hours or more
  /// is refused when the comment is judged ([`CommentRefusal`]).
  pub const fn new(number: u16, start_ms: u64) -> Self {
    Self {
      number,
      start_ms,
      title: None,
    }
  }

  /// The chapter's title, written as `CHAPTERnnnNAME`.
  #[must_use]
  pub const fn with_title(mut self, title: &'a str) -> Self {
    self.title = Some(title);
    self
  }

  /// The chapter's number.
  pub const fn number(&self) -> u16 {
    self.number
  }

  /// The chapter's start, in milliseconds.
  pub const fn start_ms(&self) -> u64 {
    self.start_ms
  }

  /// The chapter's title.
  pub const fn title(&self) -> Option<&'a str> {
    self.title
  }
}

/// A refusal of a comment. Nothing was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CommentRefusal {
  /// A field's name is empty, or holds a byte outside ASCII `0x20` to
  /// `0x7D`, or an `=`: a reader would cut the name elsewhere.
  #[error("field {index}'s name is empty or holds a byte a name cannot")]
  FieldName {
    /// The field's place in the list.
    index: usize,
  },
  /// The vendor string holds a NUL: opusfile and libvorbisfile hand it
  /// out as a C string with no length beside it, which ends there.
  #[error("the vendor string holds a NUL, where the readers end it")]
  VendorNul,
  /// FFmpeg's reader makes a chapter of the field, and hands out no tag:
  /// its name is a chapter's and its value begins as a chapter's start
  /// does — whatever follows it dropped — or its name is the title's of a
  /// chapter the comment of a track read before this one defines. A
  /// chapter is stated by [`Comment::with_chapters`] (see [the
  /// module](self#a-chapter-and-a-picture-are-not-fields)).
  #[error("field {index} is a chapter to FFmpeg's reader: state it with `Comment::with_chapters`")]
  ChapterField {
    /// The field's place in the list.
    index: usize,
  },
  /// The field is named `METADATA_BLOCK_PICTURE`, in any case: a picture
  /// is made of an image's bytes ([`Picture::from_image`]) and stated by
  /// [`Comment::with_pictures`].
  #[error("field {index} is a picture's: state it with `Comment::with_pictures`")]
  PictureField {
    /// The field's place in the list.
    index: usize,
  },
  /// A length 32 bits cannot state: the vendor string's, a field's, or
  /// the count of the fields.
  #[error("the comment holds a length 32 bits cannot state")]
  TooLong,
  /// A chapter's number is past 999.
  #[error("chapter number {number} is past 999")]
  ChapterNumber {
    /// The number.
    number: u16,
  },
  /// A chapter's number is not above the one before it: the fields name a
  /// chapter by its number, so each is stated once, in order.
  #[error("chapter {index}'s number {number} is not above the one before it")]
  ChapterOrder {
    /// The chapter's place in the list.
    index: usize,
    /// Its number.
    number: u16,
  },
  /// A chapter starts a hundred hours in or later: the field's hours are
  /// two digits.
  #[error("chapter {number} starts {start_ms} ms in, past what `HH:MM:SS.mmm` states")]
  ChapterStart {
    /// The chapter's number.
    number: u16,
    /// Its start, in milliseconds.
    start_ms: u64,
  },
  /// The buffer is shorter than the comment.
  #[error("the comment is {needed} bytes, the buffer {bytes}")]
  BufferTooSmall {
    /// The comment's bytes.
    needed: usize,
    /// The buffer's bytes.
    bytes: usize,
  },
}

/// A place in a comment: one of its fields, or one of its chapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentAt {
  /// The field at this place in [`Comment::fields`].
  Field(usize),
  /// The chapter at this place in [`Comment::chapters`]: its start, or
  /// its title.
  Chapter(usize),
}

impl core::fmt::Display for CommentAt {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      Self::Field(index) => write!(f, "field {index}"),
      Self::Chapter(index) => write!(f, "chapter {index} of the list"),
    }
  }
}

/// What FFmpeg's reader hands back of a field other than was written (see
/// [the module](self#what-ffmpegs-reader-keeps-of-a-field)). The field is
/// written whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommentLoss {
  /// The value is empty, and the reader passes the field over: a field's,
  /// or a chapter's title.
  Empty,
  /// The value holds a NUL, and the reader reads it up to its first: a
  /// field's, or a chapter's title.
  Nul,
  /// The reader hands the value back under another name.
  Renamed {
    /// The name the reader gives the field.
    name: &'static str,
  },
  /// The reader reads the field under one name with the field at `with`
  /// — the same name in another case, or one it renames to the other's —
  /// and joins their values, or lists them under that name, once where
  /// they are the same: the two are no longer told apart.
  Merged {
    /// The first other field of that name, by its place in the list.
    with: usize,
  },
  /// The value holds a `;`, which the reader joins merged values with:
  /// the field reads as two would.
  Semicolon,
}

/// A comment: the vendor string, the fields, the pictures, and the
/// chapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Comment<'a> {
  vendor: &'a str,
  fields: &'a [(&'a str, &'a str)],
  pictures: &'a [Picture<'a>],
  chapters: &'a [Chapter<'a>],
}

impl Default for Comment<'_> {
  fn default() -> Self {
    Self::new()
  }
}

impl<'a> Comment<'a> {
  /// A comment of no field, no picture and no chapter, its vendor string
  /// this crate's ([`VENDOR`]).
  pub const fn new() -> Self {
    Self {
      vendor: VENDOR,
      fields: &[],
      pictures: &[],
      chapters: &[],
    }
  }

  /// The vendor string: the name of what made the stream.
  #[must_use]
  pub const fn with_vendor(mut self, vendor: &'a str) -> Self {
    self.vendor = vendor;
    self
  }

  /// The fields, each a name and a value, written in this order.
  #[must_use]
  pub const fn with_fields(mut self, fields: &'a [(&'a str, &'a str)]) -> Self {
    self.fields = fields;
    self
  }

  /// The pictures, written in this order, after the fields.
  #[must_use]
  pub const fn with_pictures(mut self, pictures: &'a [Picture<'a>]) -> Self {
    self.pictures = pictures;
    self
  }

  /// The chapters, in ascending order of their numbers, written last.
  #[must_use]
  pub const fn with_chapters(mut self, chapters: &'a [Chapter<'a>]) -> Self {
    self.chapters = chapters;
    self
  }

  /// The vendor string.
  pub const fn vendor(&self) -> &'a str {
    self.vendor
  }

  /// The fields.
  pub const fn fields(&self) -> &'a [(&'a str, &'a str)] {
    self.fields
  }

  /// The pictures.
  pub const fn pictures(&self) -> &'a [Picture<'a>] {
    self.pictures
  }

  /// The chapters.
  pub const fn chapters(&self) -> &'a [Chapter<'a>] {
    self.chapters
  }

  /// Judges the comment, and answers the bytes its encoding takes.
  pub fn encoded_len(&self) -> Result<usize, CommentRefusal> {
    if self.vendor.contains('\0') {
      return Err(CommentRefusal::VendorNul);
    }
    let mut len = Sum(8);
    len.add(length(self.vendor.len())?);
    let mut count = Sum(0);
    for (index, (name, value)) in self.fields.iter().enumerate() {
      if name.is_empty()
        || !name
          .bytes()
          .all(|byte| (0x20..=0x7D).contains(&byte) && byte != b'=')
      {
        return Err(CommentRefusal::FieldName { index });
      }
      if name.eq_ignore_ascii_case(picture::FIELD) {
        return Err(CommentRefusal::PictureField { index });
      }
      if matches!(chapter_field(name), Some((_, Part::Start))) && starts_a_chapter(as_read(value)) {
        return Err(CommentRefusal::ChapterField { index });
      }
      let mut field = Sum(name.len());
      field.add(1);
      field.add(value.len());
      len.add(4);
      len.add(length(field.get()?)?);
      count.add(1);
    }
    for picture in self.pictures {
      // Held to 32 bits where it was made.
      len.add(4 + picture::FIELD.len() + 1);
      len.add(picture.value_len());
      count.add(1);
    }
    let mut above = None;
    for (index, chapter) in self.chapters.iter().enumerate() {
      let number = chapter.number;
      if usize::from(number) >= CHAPTERS_MAX {
        return Err(CommentRefusal::ChapterNumber { number });
      }
      if above.is_some_and(|above| number <= above) {
        return Err(CommentRefusal::ChapterOrder { index, number });
      }
      above = Some(number);
      if chapter.start_ms >= CHAPTER_START_END_MS {
        return Err(CommentRefusal::ChapterStart {
          number,
          start_ms: chapter.start_ms,
        });
      }
      len.add(4 + CHAPTER_START_BYTES);
      count.add(1);
      if let Some(title) = chapter.title {
        let mut field = Sum(10 + 4 + 1);
        field.add(title.len());
        len.add(4);
        len.add(length(field.get()?)?);
        count.add(1);
      }
    }
    length(count.get()?)?;
    len.get()
  }

  /// The first field that titles a chapter `defined` says a comment read
  /// before this one defines, by its place.
  #[cfg(feature = "alloc")]
  pub(crate) fn titles(&self, defined: impl Fn(usize) -> bool) -> Option<usize> {
    self.fields.iter().position(|(name, value)| {
      !value.is_empty()
        && matches!(chapter_field(name), Some((number, Part::Title))
          if usize::try_from(number).is_ok_and(&defined))
    })
  }

  /// Every place of the comment FFmpeg's reader hands back other than it
  /// is written, and what it loses there (see [the
  /// module](self#what-ffmpegs-reader-keeps-of-a-field)): a field's, in
  /// the order of the fields, then a chapter title's. Of a comment judged
  /// ([`Self::encoded_len`]), whose every field is one to the reader.
  ///
  /// The fields are compared with each other, as the reader's dictionary
  /// compares them as it reads them: the work grows with the square of
  /// their count, as the reader's does.
  #[cfg(feature = "alloc")]
  pub(crate) fn losses(&self, mut each: impl FnMut(CommentAt, CommentLoss)) {
    for (index, &(name, value)) in self.fields.iter().enumerate() {
      let at = CommentAt::Field(index);
      if value.is_empty() {
        each(at, CommentLoss::Empty);
        continue;
      }
      if value.contains('\0') {
        each(at, CommentLoss::Nul);
      }
      if as_read(value).contains(&b';') {
        each(at, CommentLoss::Semicolon);
      }
      let renamed = renamed(name);
      if let Some(name) = renamed {
        each(at, CommentLoss::Renamed { name });
      }
      let name = renamed.unwrap_or(name);
      let same = |&(other, (named, value)): &(usize, &(&str, &str))| {
        other != index
          && !value.is_empty()
          && self::renamed(named)
            .unwrap_or(named)
            .eq_ignore_ascii_case(name)
      };
      if let Some((with, _)) = self.fields.iter().enumerate().find(same) {
        each(at, CommentLoss::Merged { with });
      }
    }
    for (index, chapter) in self.chapters.iter().enumerate() {
      let at = CommentAt::Chapter(index);
      match chapter.title {
        Some("") => each(at, CommentLoss::Empty),
        Some(title) if title.contains('\0') => each(at, CommentLoss::Nul),
        _ => {}
      }
    }
  }

  /// Writes the comment into the front of `out`, and answers the bytes
  /// written: [`Self::encoded_len`]'s.
  pub fn encode_into(&self, out: &mut [u8]) -> Result<usize, CommentRefusal> {
    let needed = self.encoded_len()?;
    let bytes = out.len();
    let Some(out) = out.get_mut(..needed) else {
      return Err(CommentRefusal::BufferTooSmall { needed, bytes });
    };
    let mut out = Out { bytes: out, at: 0 };
    out.length(self.vendor.len());
    out.put(self.vendor.as_bytes());
    let titles = self
      .chapters
      .iter()
      .filter(|chapter| chapter.title.is_some())
      .count();
    out.length(self.fields.len() + self.pictures.len() + self.chapters.len() + titles);
    for (name, value) in self.fields {
      out.length(name.len() + 1 + value.len());
      out.put(name.as_bytes());
      out.put(b"=");
      out.put(value.as_bytes());
    }
    for picture in self.pictures {
      let value = picture.value_len();
      out.length(picture::FIELD.len() + 1 + value);
      out.put(picture::FIELD.as_bytes());
      out.put(b"=");
      let from = out.at;
      out.at += value;
      picture.encode(&mut out.bytes[from..out.at]);
    }
    for chapter in self.chapters {
      let name = chapter_name(chapter.number);
      out.length(CHAPTER_START_BYTES);
      out.put(&name);
      out.put(b"=");
      out.put(&chapter_start(chapter.start_ms));
      if let Some(title) = chapter.title {
        out.length(10 + 4 + 1 + title.len());
        out.put(&name);
        out.put(b"NAME=");
        out.put(title.as_bytes());
      }
    }
    debug_assert_eq!(out.at, needed);
    Ok(needed)
  }
}

/// A sum of lengths that names its overflow.
struct Sum(usize);

impl Sum {
  fn add(&mut self, bytes: usize) {
    self.0 = self.0.saturating_add(bytes);
  }

  /// The sum, or the refusal of one `usize` could not hold: a saturated
  /// sum is past every length a buffer has.
  fn get(&self) -> Result<usize, CommentRefusal> {
    if self.0 == usize::MAX {
      Err(CommentRefusal::TooLong)
    } else {
      Ok(self.0)
    }
  }
}

/// `len`, where 32 bits state it.
fn length(len: usize) -> Result<usize, CommentRefusal> {
  if u32::try_from(len).is_ok() {
    Ok(len)
  } else {
    Err(CommentRefusal::TooLong)
  }
}

/// A buffer of exactly the comment's bytes, filled from the front.
struct Out<'a> {
  bytes: &'a mut [u8],
  at: usize,
}

impl Out<'_> {
  fn put(&mut self, bytes: &[u8]) {
    self.bytes[self.at..self.at + bytes.len()].copy_from_slice(bytes);
    self.at += bytes.len();
  }

  /// A length [`Comment::encoded_len`] held to 32 bits.
  fn length(&mut self, len: usize) {
    self.put(&(len as u32).to_le_bytes());
  }
}

/// `CHAPTERnnn`.
fn chapter_name(number: u16) -> [u8; 10] {
  let mut name = *b"CHAPTER000";
  name[7] = b'0' + (number / 100 % 10) as u8;
  name[8] = b'0' + (number / 10 % 10) as u8;
  name[9] = b'0' + (number % 10) as u8;
  name
}

/// What a field defines of a chapter, as FFmpeg's reader reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
  /// Its start: the field `CHAPTERnnn`.
  Start,
  /// Its title: the field `CHAPTERnnnNAME`.
  Title,
}

/// What a field named `name` defines of a chapter to FFmpeg's reader, and
/// the chapter's number, or `None` where it is no chapter's
/// (`ogm_chapter`, `oggparsevorbis.c` 43–72 in FFmpeg 9.0.1): `CHAPTER` in
/// any case and nine bytes at least, then what `sscanf("%03d")` reads —
/// spaces passed over, a sign and digits, three characters at most — and
/// then a name of ten bytes at most, a start, or one that ends in `NAME`
/// in any case, a title.
fn chapter_field(name: &str) -> Option<(i16, Part)> {
  let name = name.as_bytes();
  if name.len() < 9 || !name[..7].eq_ignore_ascii_case(b"CHAPTER") {
    return None;
  }
  let number = Scan(&name[7..]).number(3)?;
  let part = if name.len() <= 10 {
    Part::Start
  } else if name[name.len() - 4..].eq_ignore_ascii_case(b"NAME") {
    Part::Title
  } else {
    return None;
  };
  // Three characters: -99 to 999.
  Some((number as i16, part))
}

/// Whether FFmpeg's reader reads a chapter's start of the value of a
/// field of a start's name: where `sscanf("%02d:%02d:%02d.%03d")` reads
/// all four numbers, whatever follows them (`ogm_chapter`,
/// `oggparsevorbis.c` 52–57).
fn starts_a_chapter(value: &[u8]) -> bool {
  let mut scan = Scan(value);
  for (width, then) in [(2, b':'), (2, b':'), (2, b'.')] {
    if scan.number(width).is_none() {
      return false;
    }
    match scan.0 {
      [first, rest @ ..] if *first == then => scan.0 = rest,
      _ => return false,
    }
  }
  scan.number(3).is_some()
}

/// Bytes read as `sscanf` reads them.
struct Scan<'a>(&'a [u8]);

impl Scan<'_> {
  /// What `%0<width>d` reads: white space passed over, and then a sign
  /// and digits, `width` characters at most, a digit at least.
  fn number(&mut self, width: usize) -> Option<i64> {
    while let [b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r', rest @ ..] = self.0 {
      self.0 = rest;
    }
    let field = &self.0[..self.0.len().min(width)];
    let (sign, digits) = match field {
      [b'-', digits @ ..] => (-1, digits),
      [b'+', digits @ ..] => (1, digits),
      digits => (1, digits),
    };
    let count = digits
      .iter()
      .take_while(|byte| byte.is_ascii_digit())
      .count();
    if count == 0 {
      return None;
    }
    let number = digits[..count]
      .iter()
      .fold(0i64, |number, digit| number * 10 + i64::from(digit - b'0'));
    self.0 = &self.0[field.len() - digits.len() + count..];
    Some(sign * number)
  }
}

/// A value as FFmpeg's reader keeps it: up to its first NUL.
fn as_read(value: &str) -> &[u8] {
  let bytes = value.as_bytes();
  bytes
    .iter()
    .position(|&byte| byte == 0)
    .map_or(bytes, |nul| &bytes[..nul])
}

/// The name FFmpeg's reader gives a field named `name` in place of its
/// own, where it gives it one (`ff_vorbiscomment_metadata_conv`,
/// `vorbiscomment.c` 34–42).
#[cfg(feature = "alloc")]
fn renamed(name: &str) -> Option<&'static str> {
  const RENAMED: [(&str, &str); 5] = [
    ("ALBUMARTIST", "album_artist"),
    ("TRACKNUMBER", "track"),
    ("DISCNUMBER", "disc"),
    ("DISCSUBTITLE", "disc_subtitle"),
    ("DESCRIPTION", "comment"),
  ];
  RENAMED
    .iter()
    .find(|(native, _)| name.eq_ignore_ascii_case(native))
    .map(|(_, generic)| *generic)
}

/// `HH:MM:SS.mmm`, of a start below a hundred hours.
fn chapter_start(start_ms: u64) -> [u8; 12] {
  let two = |value: u64| [b'0' + (value / 10 % 10) as u8, b'0' + (value % 10) as u8];
  let seconds = start_ms / 1000;
  let [h1, h0] = two(seconds / 3600);
  let [m1, m0] = two(seconds / 60 % 60);
  let [s1, s0] = two(seconds % 60);
  let millis = start_ms % 1000;
  [
    h1,
    h0,
    b':',
    m1,
    m0,
    b':',
    s1,
    s0,
    b'.',
    b'0' + (millis / 100) as u8,
    b'0' + (millis / 10 % 10) as u8,
    b'0' + (millis % 10) as u8,
  ]
}

#[cfg(test)]
pub(crate) mod tests {
  use std::{format, string::String, vec, vec::Vec};

  use super::*;

  /// What a reader makes of an encoded comment: the vendor string and
  /// the fields, each as it was written.
  fn read(mut bytes: &[u8]) -> (String, Vec<String>) {
    let mut take = |len: usize| {
      let (head, tail) = bytes.split_at(len);
      bytes = tail;
      head.to_vec()
    };
    let length = |take: &mut dyn FnMut(usize) -> Vec<u8>| {
      u32::from_le_bytes(take(4).try_into().expect("four bytes")) as usize
    };
    let vendor_len = length(&mut take);
    let vendor = String::from_utf8(take(vendor_len)).expect("utf-8");
    let count = length(&mut take);
    let fields = (0..count)
      .map(|_| {
        let len = length(&mut take);
        String::from_utf8(take(len)).expect("utf-8")
      })
      .collect();
    assert!(bytes.is_empty(), "bytes past the comment");
    (vendor, fields)
  }

  fn encode(comment: &Comment<'_>) -> Vec<u8> {
    let mut out = vec![0xAA; comment.encoded_len().expect("a comment this crate writes")];
    let written = comment.encode_into(&mut out).expect("room for it");
    assert_eq!(written, out.len());
    out
  }

  /// **A comment reads back as it was stated**: the vendor string, each
  /// field in its order, after them each picture's block in base64, and
  /// then each chapter's start and title under its own number.
  #[test]
  fn a_comment_reads_back_field_by_field() {
    let chapters = [
      Chapter::new(0, 0).with_title("Opening"),
      Chapter::new(1, 61_001),
      Chapter::new(999, 359_999_999).with_title("終わり"),
    ];
    let gif = b"GIF89a\x10\x00\x08\x00\x01\x00\x00;";
    let pictures = [
      Picture::from_image(3, "cover", gif).expect("a picture"),
      Picture::from_image(0, "", gif).expect("a picture"),
    ];
    let comment = Comment::new()
      .with_vendor("a vendor")
      .with_fields(&[("TITLE", "A title"), ("artist", ""), ("X Y|}", "é=é")])
      .with_pictures(&pictures)
      .with_chapters(&chapters);
    let blocks = pictures.map(|picture| {
      let mut value = vec![0; picture.value_len()];
      picture.encode(&mut value);
      format!(
        "METADATA_BLOCK_PICTURE={}",
        String::from_utf8(value).expect("base64")
      )
    });
    let (vendor, fields) = read(&encode(&comment));
    assert_eq!(vendor, "a vendor");
    assert_eq!(
      fields,
      [
        "TITLE=A title",
        "artist=",
        "X Y|}=é=é",
        &blocks[0],
        &blocks[1],
        "CHAPTER000=00:00:00.000",
        "CHAPTER000NAME=Opening",
        "CHAPTER001=00:01:01.001",
        "CHAPTER999=99:59:59.999",
        "CHAPTER999NAME=終わり",
      ]
    );
  }

  /// **A comment of nothing states the vendor and no field.**
  #[test]
  fn an_empty_comment_states_the_vendor_alone() {
    let (vendor, fields) = read(&encode(&Comment::new()));
    assert_eq!(vendor, VENDOR);
    assert!(fields.is_empty());
    assert_eq!(Comment::new().encoded_len(), Ok(8 + VENDOR.len()));
  }

  /// **A name a reader would cut elsewhere is refused by name**: an empty
  /// one, one holding `=`, a control byte, `~`, which is past `0x7D`, or a byte
  /// past ASCII.
  #[test]
  fn a_field_name_a_reader_would_misread_is_refused() {
    for name in ["", "A=B", "TAB\t", "TILDE~", "É"] {
      let fields = [("FINE", "v"), (name, "v")];
      let comment = Comment::new().with_fields(&fields);
      assert_eq!(
        comment.encoded_len(),
        Err(CommentRefusal::FieldName { index: 1 }),
        "{name:?}"
      );
      assert_eq!(
        comment.encode_into(&mut [0; 64]),
        Err(CommentRefusal::FieldName { index: 1 })
      );
    }
  }

  /// **A chapter the fields cannot state is refused by name**: a number
  /// past 999, a number not above the one before it, a start of a hundred
  /// hours.
  #[test]
  fn a_chapter_the_fields_cannot_state_is_refused() {
    let judge = |chapters: &[Chapter<'_>]| Comment::new().with_chapters(chapters).encoded_len();
    assert_eq!(
      judge(&[Chapter::new(1000, 0)]),
      Err(CommentRefusal::ChapterNumber { number: 1000 })
    );
    assert_eq!(
      judge(&[Chapter::new(2, 0), Chapter::new(2, 5)]),
      Err(CommentRefusal::ChapterOrder {
        index: 1,
        number: 2
      })
    );
    assert_eq!(
      judge(&[Chapter::new(2, 0), Chapter::new(1, 5)]),
      Err(CommentRefusal::ChapterOrder {
        index: 1,
        number: 1
      })
    );
    assert_eq!(
      judge(&[Chapter::new(7, CHAPTER_START_END_MS)]),
      Err(CommentRefusal::ChapterStart {
        number: 7,
        start_ms: CHAPTER_START_END_MS
      })
    );
    assert!(judge(&[Chapter::new(7, CHAPTER_START_END_MS - 1)]).is_ok());
  }

  /// **A field a reader makes other than a tag of is refused by name**: a
  /// vendor string of a NUL; a picture's field, in any case; and a
  /// chapter's start, by every name `ogm_chapter` reads a number from — of
  /// fewer digits, behind a space or a sign — whatever follows the time,
  /// or a NUL. A field that stays a tag is the caller's: a start's name of
  /// another value, or of none; a title's, of no chapter read before; a
  /// name of eleven bytes, or of no number; a picture's name and more.
  #[test]
  fn a_field_a_reader_makes_no_tag_of_is_refused() {
    let judge = |name: &str, value: &str| {
      Comment::new()
        .with_fields(&[("FINE", "v"), (name, value)])
        .encoded_len()
        .map(|_| ())
    };
    assert_eq!(
      Comment::new().with_vendor("A\0B").encoded_len(),
      Err(CommentRefusal::VendorNul)
    );
    assert!(Comment::new().with_vendor("AB").encoded_len().is_ok());
    for name in ["METADATA_BLOCK_PICTURE", "metadata_block_Picture"] {
      for value in ["", "AAAA"] {
        assert_eq!(
          judge(name, value),
          Err(CommentRefusal::PictureField { index: 1 }),
          "{name}"
        );
      }
    }
    assert!(judge("METADATA_BLOCK_PICTURES", "AAAA").is_ok());
    for (name, value) in [
      ("CHAPTER001", "00:00:00.123"),
      ("CHAPTER001", "00:00:00.123 uncut take"),
      ("CHAPTER001", "00:00:00.123\0"),
      ("chapter001", "1:2:3.4"),
      ("CHAPTER01", "00:00:00.123"),
      ("CHAPTER 1", "00:00:00.123"),
      ("CHAPTER-1x", "00:00:00.123"),
      ("CHAPTER1AB", "00:00:00.123"),
    ] {
      assert_eq!(
        judge(name, value),
        Err(CommentRefusal::ChapterField { index: 1 }),
        "{name}={value}"
      );
    }
    for (name, value) in [
      ("CHAPTER001", "not a timestamp"),
      ("CHAPTER001", "00:00:00"),
      ("CHAPTER001", "\x0000:00:00.123"),
      ("CHAPTER001", ""),
      ("CHAPTER1", "00:00:00.123"),
      ("CHAPTER0001", "00:00:00.123"),
      ("CHAPTERxyz", "00:00:00.123"),
      ("CHAPTER001NAME", "a title"),
      ("CHAPTER001URL", "http://a/b"),
      ("CHAPTERS01", "00:00:00.123"),
    ] {
      assert!(judge(name, value).is_ok(), "{name}={value}");
    }
  }

  /// **A field that titles a chapter read before is found by its place**:
  /// of a name `ogm_chapter` reads the chapter's number from and that ends
  /// in `NAME`, in any case, of a value; not of another number, of none
  /// below zero, nor of a start's name.
  #[test]
  #[cfg(feature = "alloc")]
  fn a_field_that_titles_a_chapter_read_before_is_found() {
    let titles = |name: &str, value: &str| {
      Comment::new()
        .with_fields(&[("FINE", "v"), (name, value)])
        .titles(|number| number == 7)
    };
    for name in [
      "CHAPTER007NAME",
      "chapter007name",
      "CHAPTER7NAME",
      "CHAPTER007 x NAME",
    ] {
      assert_eq!(titles(name, "a title"), Some(1), "{name}");
    }
    for (name, value) in [
      ("CHAPTER007NAME", ""),
      ("CHAPTER008NAME", "a title"),
      ("CHAPTER-07NAME", "a title"),
      ("CHAPTER007", "a title"),
      ("CHAPTER007NAMES", "a title"),
    ] {
      assert_eq!(titles(name, value), None, "{name}={value}");
    }
  }

  /// **A start is read as `sscanf("%02d:%02d:%02d.%03d")` reads it**:
  /// two digits at most an hour, a minute, a second, three a millisecond,
  /// each behind white space and a sign; what follows the four is passed
  /// over; three of them are not a start.
  #[test]
  fn a_start_is_read_as_sscanf_reads_it() {
    for (value, reads) in [
      ("00:00:10.000", true),
      ("99:59:59.999", true),
      ("0:0:1.5", true),
      (" 1: 2: 3. 4", true),
      ("+1:+2:+3.+4", true),
      ("-1:00:00.000", true),
      ("00:00:01.000 and more", true),
      ("00:00:01.0001", true),
      ("99:99:99.999", true),
      ("123:00:00.000", false),
      ("00:00:10", false),
      ("00 :00:10.000", false),
      ("00:00:10.", false),
      ("-:00:10.000", false),
      ("", false),
    ] {
      assert_eq!(starts_a_chapter(value.as_bytes()), reads, "{value}");
    }
  }

  /// Base64, padded.
  pub(crate) fn base64(bytes: &[u8]) -> String {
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

  /// **What FFmpeg's reader hands back of a field other than was written
  /// is told, each by its place**: an empty value, a value of a NUL — a
  /// chapter's title as well, of both — a value of a `;` the reader reads,
  /// one of the five names the reader renames, in any case, and the name
  /// it gives; a name another field's in another case, or one the reader
  /// renames to it. A field it hands back as written is not told of.
  #[test]
  #[cfg(feature = "alloc")]
  fn what_ffmpegs_reader_hands_back_otherwise_is_told() {
    let losses = |comment: Comment<'_>| {
      comment.encoded_len().expect("a comment this crate writes");
      let mut told = Vec::new();
      comment.losses(|at, loss| told.push((at, loss)));
      told
    };
    let fields = [
      ("TITLE", "a"),
      ("COPYRIGHT", "kept"),
      ("title", "b"),
      ("EMPTY", ""),
      ("empty", "c"),
      ("ARTIST", "x;y"),
      ("ALBUM", "a\0;b"),
      ("TrackNumber", "3"),
      ("TRACK", "4"),
      ("CHAPTER001", "not a timestamp"),
      ("CHAPTER001NAME", "a title"),
    ];
    let chapters = [
      Chapter::new(1, 0).with_title("kept"),
      Chapter::new(2, 1).with_title(""),
      Chapter::new(3, 2).with_title("a\0b"),
      Chapter::new(4, 3).with_title("a;b"),
      Chapter::new(5, 4),
    ];
    let field = CommentAt::Field;
    assert_eq!(
      losses(Comment::new().with_fields(&fields).with_chapters(&chapters)),
      [
        (field(0), CommentLoss::Merged { with: 2 }),
        (field(2), CommentLoss::Merged { with: 0 }),
        (field(3), CommentLoss::Empty),
        (field(5), CommentLoss::Semicolon),
        (field(6), CommentLoss::Nul),
        (field(7), CommentLoss::Renamed { name: "track" }),
        (field(7), CommentLoss::Merged { with: 8 }),
        (field(8), CommentLoss::Merged { with: 7 }),
        (CommentAt::Chapter(1), CommentLoss::Empty),
        (CommentAt::Chapter(2), CommentLoss::Nul),
      ]
    );
    for (name, given) in [
      ("ALBUMARTIST", "album_artist"),
      ("tracknumber", "track"),
      ("DiscNumber", "disc"),
      ("DISCSUBTITLE", "disc_subtitle"),
      ("DESCRIPTION", "comment"),
    ] {
      assert_eq!(
        losses(Comment::new().with_fields(&[(name, "v")])),
        [(field(0), CommentLoss::Renamed { name: given })]
      );
      assert_eq!(losses(Comment::new().with_fields(&[(given, "v")])), []);
    }
  }

  /// **A buffer shorter than the comment is refused, and not written**.
  #[test]
  fn a_short_buffer_is_refused_untouched() {
    let comment = Comment::new().with_fields(&[("A", "b")]);
    let needed = comment.encoded_len().expect("a comment this crate writes");
    let mut out = vec![0x55; needed - 1];
    assert_eq!(
      comment.encode_into(&mut out),
      Err(CommentRefusal::BufferTooSmall {
        needed,
        bytes: needed - 1
      })
    );
    assert!(out.iter().all(|&byte| byte == 0x55));
    // A longer buffer is written at its front alone.
    let mut out = vec![0x55; needed + 3];
    assert_eq!(comment.encode_into(&mut out), Ok(needed));
    assert_eq!(&out[needed..], [0x55; 3]);
  }
}
