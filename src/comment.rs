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
//! A field of the caller's can define a chapter too. FFmpeg's reader
//! takes one as `ogm_chapter` does (`oggparsevorbis.c` 43–72): a name of
//! `CHAPTER` in any case, then a number of three characters at most, as
//! `sscanf("%03d")` reads it — so from -99 to 999 — and then either
//! nothing more, ten bytes in all, with a value `sscanf` reads all of
//! `%02d:%02d:%02d.%03d` from, which is the chapter's start, or `NAME`
//! in any case, which is its title, where the chapter is defined by then.
//! A field of either name that misses the rest — a start of another
//! value, a title before its chapter — is a field like any other. A
//! start defines the chapter afresh: it keeps no title before it. The
//! reader reads the comments of every stream of the file into one table
//! of chapters, one of each number, in the order of their header pages.
//!
//! So two definitions of one chapter — the comment's own and a field, two
//! fields, or, among the comments of a file, two streams' — are judged
//! by the chapter the reader ends with: each is kept where the reader
//! ends with what it states, the same start, and the same title where it
//! states one. A start field states none, and neither does a chapter of
//! the comment's own of no title: a title read after it titles the
//! chapter, as the reader reads it. A start a definition after a title
//! states drops that title, which it keeps no title before — so of two
//! streams, an earlier one's title and a later one's chapter of no title
//! are a title dropped. Where the reader drops what a definition states
//! — a start, or a title — the comment is refused by name
//! ([`CommentRefusal::ChapterConflict`]; a muxer judges every track's
//! comment together, `mux::MuxOpenError::ChapterConflict`).
//!
//! A value is written as it is stated, every byte: a NUL among them as
//! well, which the specification allows of UTF-8. FFmpeg's reader keeps
//! a value as a C string (`vorbis_parse_single_comment`,
//! `oggparsevorbis.c` 85–145), and reads a value — a chapter's title too
//! — up to its first NUL; the readers of the comment's own lengths read
//! it whole. A muxer reports a track whose comment holds one
//! (`mux::Uncarried::CommentNul`). The vendor string FFmpeg's reader
//! passes over.
//!
//! # What FFmpeg's reader keeps of a field
//!
//! FFmpeg's reader makes a stream's fields a dictionary, and keeps of a
//! field less than its bytes where ([`CommentLoss`]; a muxer reports each
//! by its place, `mux::Uncarried::CommentField`):
//!
//! - **its value is empty**: the reader passes it over — a chapter's
//!   title of no byte as well ([`CommentLoss::Empty`]);
//! - **its name is another field's**, in any case, or one the reader
//!   renames to the other's (`ALBUMARTIST` to `album_artist`,
//!   `TRACKNUMBER` to `track`, `DISCNUMBER` to `disc`, `DISCSUBTITLE` to
//!   `disc_subtitle`, `DESCRIPTION` to `comment`;
//!   `ff_vorbiscomment_metadata_conv`, `vorbiscomment.c` 34–42): it joins
//!   their values with `;` under one name, or lists them under one name,
//!   and keeps one of two the same (`ff_metadata_conv`, `metadata.c`) —
//!   the fields are no longer told apart ([`CommentLoss::Merged`]);
//! - **its value holds a `;`**, which the reader joins values with: the
//!   field reads as two would ([`CommentLoss::Semicolon`]);
//! - **it is a picture the reader does not read as written**: a
//!   `METADATA_BLOCK_PICTURE` field, in any case, is no field to the
//!   reader but a picture, the base64 of a FLAC picture block
//!   (`ff_flac_parse_picture`, `flac_picture.c`). It decodes the base64
//!   up to its first character that is none of the alphabet's, passing
//!   over a last one left of a group that makes no byte, and drops the
//!   picture where that character is other than `=` or a NUL — after a
//!   `=`, whatever follows it is passed over (`av_base64_decode`,
//!   `base64.c`). It drops a block with no MIME type it knows, or no
//!   data within the block, and passes over bytes after the data; it
//!   reads a type past 20 as 0, and a description up to a NUL
//!   ([`CommentLoss::Picture`]). Of a picture it keeps the type, the
//!   description, the width, the height and the data; the MIME type
//!   chooses its decoder, and the depth and the count of colours it has
//!   no place for, of any picture.
//!
//! A field the reader takes for a chapter's is read as the chapter, and
//! not as a field.
//!
//! A field the reader renames, and that meets no other field of the
//! name it gives it, is not reported: its value is kept whole, under the
//! reader's name. `TRACKNUMBER=3` alone is read as `track`, and a caller
//! that asks FFmpeg's reader for `TRACKNUMBER` finds none — so with
//! `ALBUMARTIST`, `DISCNUMBER`, `DISCSUBTITLE` and `DESCRIPTION`. The
//! rename is the reader's own, of every file, and loses nothing a
//! caller wrote; only a rename that meets another field is a loss
//! ([`CommentLoss::Merged`]).
//!
//! # Encoding
//!
//! [`Comment::encoded_len`] judges the whole comment and counts its
//! bytes; [`Comment::encode_into`] writes exactly those bytes into the
//! caller's buffer. Neither allocates.

/// The vendor string this crate states where the caller states none.
pub const VENDOR: &str = concat!("oggoat ", env!("CARGO_PKG_VERSION"));

/// The most chapters a comment numbers: 000 to 999.
pub const CHAPTERS_MAX: usize = 1000;

/// The first start a chapter cannot state: a hundred hours, in
/// milliseconds. Its hours are two digits.
pub const CHAPTER_START_END_MS: u64 = 100 * 60 * 60 * 1000;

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
  /// The comment defines a chapter twice, and FFmpeg's reader, which
  /// keeps one chapter of a number, ends with what one definition states
  /// and not the other: another start, or another title (see [the
  /// module](self), on chapters).
  #[error("chapter {number} as {at} defines it is not as {kept} does, which FFmpeg's reader keeps")]
  ChapterConflict {
    /// The chapter's number, as FFmpeg's reader reads it: -99 to 999.
    number: i16,
    /// The definition the reader does not keep.
    at: CommentAt,
    /// The definition it keeps, where the other's start or title is not.
    kept: CommentAt,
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

/// What FFmpeg's reader does not keep of a field as it is written (see
/// [the module](self#what-ffmpegs-reader-keeps-of-a-field)). The field is
/// written whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommentLoss {
  /// The value is empty, and the reader passes the field over: a field's,
  /// or a chapter's title.
  Empty,
  /// The reader reads the field under one name with the field at `with`
  /// — the same name in another case, or one it renames to the other's —
  /// and joins their values, or lists them under that name: the two are
  /// no longer told apart.
  Merged {
    /// The first other field of that name, by its place in the list.
    with: usize,
  },
  /// The value holds a `;`, which the reader joins merged values with:
  /// the field reads as two would.
  Semicolon,
  /// A `METADATA_BLOCK_PICTURE` FFmpeg's reader drops, or reads another
  /// type or a shorter description of. One the reader reads as its block
  /// states it is not reported, whatever bytes follow the block's data
  /// or the base64's padding: the reader passes them over, as it does
  /// the last character of base64 left of a group.
  Picture,
}

/// A comment: the vendor string, the fields, and the chapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Comment<'a> {
  vendor: &'a str,
  fields: &'a [(&'a str, &'a str)],
  chapters: &'a [Chapter<'a>],
}

impl Default for Comment<'_> {
  fn default() -> Self {
    Self::new()
  }
}

impl<'a> Comment<'a> {
  /// A comment of no field and no chapter, its vendor string this
  /// crate's ([`VENDOR`]).
  pub const fn new() -> Self {
    Self {
      vendor: VENDOR,
      fields: &[],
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

  /// The chapters, in ascending order of their numbers.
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

  /// The chapters.
  pub const fn chapters(&self) -> &'a [Chapter<'a>] {
    self.chapters
  }

  /// Whether a value — a field's, or a chapter's title — holds a NUL,
  /// which FFmpeg's reader reads a value up to (see [the
  /// module](self#what-a-comment-cannot-say)).
  #[cfg(feature = "alloc")]
  pub(crate) fn holds_nul(&self) -> bool {
    self.fields.iter().any(|(_, value)| value.contains('\0'))
      || self
        .chapters
        .iter()
        .any(|chapter| chapter.title.is_some_and(|title| title.contains('\0')))
  }

  /// Judges the comment, and answers the bytes its encoding takes.
  pub fn encoded_len(&self) -> Result<usize, CommentRefusal> {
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
      let mut field = Sum(name.len());
      field.add(1);
      field.add(value.len());
      len.add(4);
      len.add(length(field.get()?)?);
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
    // The chapters are in order, each number once: the definitions of
    // each are judged as the reader takes them.
    if let Some(conflict) = conflict(core::iter::once((0, self))) {
      return Err(CommentRefusal::ChapterConflict {
        number: conflict.number,
        at: conflict.at.1,
        kept: conflict.kept.1,
      });
    }
    length(count.get()?)?;
    len.get()
  }

  /// Every definition of a chapter the comment makes, in the order
  /// FFmpeg's reader takes them — of chapter `only` alone, where it is
  /// stated — each with the chapter's number and its place. Of a comment
  /// whose chapters are in order ([`Self::encoded_len`]).
  fn definitions(&self, only: Option<i16>, mut each: impl FnMut(i16, CommentAt, Definition<'a>)) {
    for (index, &(name, value)) in self.fields.iter().enumerate() {
      // A field of no value the reader passes over.
      if value.is_empty() {
        continue;
      }
      let Some((number, part)) = chapter_field(name) else {
        continue;
      };
      if only.is_some_and(|only| only != number) {
        continue;
      }
      let value = as_read(value);
      let definition = match part {
        Part::Start => match timestamp(value) {
          Some(ms) => Definition::Start(ms),
          None => continue,
        },
        Part::Title => Definition::Title(value),
      };
      each(number, CommentAt::Field(index), definition);
    }
    let chapters = match only {
      None => 0..self.chapters.len(),
      Some(only) => u16::try_from(only)
        .ok()
        .and_then(|only| {
          self
            .chapters
            .binary_search_by_key(&only, |chapter| chapter.number)
            .ok()
        })
        .map_or(0..0, |index| index..index + 1),
    };
    for index in chapters {
      let chapter = &self.chapters[index];
      // A title of no byte is a field of no value, which the reader
      // passes over.
      let title = chapter.title.filter(|title| !title.is_empty()).map(as_read);
      // Below 1000, and a hundred hours.
      each(
        chapter.number as i16,
        CommentAt::Chapter(index),
        Definition::Chapter(chapter.start_ms as i64, title),
      );
    }
  }

  /// Whether the comment defines chapter `number` — a start of it, which
  /// a title field after it names.
  #[cfg(feature = "alloc")]
  fn defines(&self, number: i16) -> bool {
    let mut defines = false;
    self.definitions(Some(number), |_, _, definition| {
      defines |= !matches!(definition, Definition::Title(_));
    });
    defines
  }

  /// Whether FFmpeg's reader keeps field `index` as a field of the
  /// stream: a field of a value, not a picture, and not one it takes for
  /// a chapter's start or title — a title where a comment of `earlier`,
  /// which it reads before this one, or a field before it here defines
  /// the chapter.
  #[cfg(feature = "alloc")]
  fn keeps_field<'t>(
    &self,
    index: usize,
    mut earlier: impl Iterator<Item = &'t Comment<'a>>,
  ) -> bool
  where
    'a: 't,
  {
    let (name, value) = self.fields[index];
    if value.is_empty() || name.eq_ignore_ascii_case(PICTURE) {
      return false;
    }
    match chapter_field(name) {
      None => true,
      Some((_, Part::Start)) => timestamp(as_read(value)).is_none(),
      Some((number, Part::Title)) => {
        let before = Comment {
          fields: &self.fields[..index],
          chapters: &[],
          ..*self
        };
        !(before.defines(number) || earlier.any(|comment| comment.defines(number)))
      }
    }
  }

  /// Every place of the comment FFmpeg's reader does not keep as it is
  /// written, and what it loses there (see [the
  /// module](self#what-ffmpegs-reader-keeps-of-a-field)): a field's, in
  /// the order of the fields, then a chapter title's. `earlier` are the
  /// comments the reader reads before this one, whose chapters a title
  /// field here can name. Of a comment judged ([`Self::encoded_len`]).
  ///
  /// The fields are compared with each other, as the reader's dictionary
  /// compares them as it reads them: the work grows with the square of
  /// their count, as the reader's does.
  #[cfg(feature = "alloc")]
  pub(crate) fn losses<'t>(
    &self,
    earlier: impl Iterator<Item = &'t Comment<'a>> + Clone,
    mut each: impl FnMut(CommentAt, CommentLoss),
  ) where
    'a: 't,
  {
    for (index, &(name, value)) in self.fields.iter().enumerate() {
      let at = CommentAt::Field(index);
      if value.is_empty() {
        each(at, CommentLoss::Empty);
      } else if name.eq_ignore_ascii_case(PICTURE) {
        if !picture_reads(value.as_bytes()) {
          each(at, CommentLoss::Picture);
        }
      } else if self.keeps_field(index, earlier.clone()) {
        if as_read(value).contains(&b';') {
          each(at, CommentLoss::Semicolon);
        }
        let name = reader_name(name);
        if let Some(with) = (0..self.fields.len()).find(|&other| {
          other != index
            && reader_name(self.fields[other].0).eq_ignore_ascii_case(name)
            && self.keeps_field(other, earlier.clone())
        }) {
          each(at, CommentLoss::Merged { with });
        }
      }
    }
    for (index, chapter) in self.chapters.iter().enumerate() {
      if chapter.title == Some("") {
        each(CommentAt::Chapter(index), CommentLoss::Empty);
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
    out.length(self.fields.len() + self.chapters.len() + titles);
    for (name, value) in self.fields {
      out.length(name.len() + 1 + value.len());
      out.put(name.as_bytes());
      out.put(b"=");
      out.put(value.as_bytes());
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

/// A definition of a chapter, as FFmpeg's reader takes it from a comment.
#[derive(Debug, Clone, Copy)]
enum Definition<'a> {
  /// A field of its start: the chapter begins this many milliseconds in,
  /// and has no title.
  Start(i64),
  /// A field of its title, as read: it titles the chapter where it is
  /// defined by then.
  Title(&'a [u8]),
  /// A chapter of the comment's own: its start, and its title as read,
  /// where it states one — a title of no byte it does not. Of no title,
  /// it states only its start, as a start field does.
  Chapter(i64, Option<&'a [u8]>),
}

/// Two definitions of a chapter the reader does not both keep, each by
/// the place of its comment in a table and its place in the comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Conflict {
  /// The chapter's number.
  pub(crate) number: i16,
  /// The definition the reader does not keep.
  pub(crate) at: (usize, CommentAt),
  /// The definition it keeps, where the other's start or title is not.
  pub(crate) kept: (usize, CommentAt),
}

/// The first chapter of `table` — comments, in the order FFmpeg's reader
/// reads them, each with its place — two definitions of which the reader
/// does not both keep, by its number; or `None`, where it keeps what
/// every definition states. Of comments judged ([`Comment::encoded_len`]).
///
/// The reader keeps a chapter of each number: the last start of it
/// defines it, and the last title after that start titles it. A start of
/// another time, or a title other than the one it ends with — the
/// comment's own chapter's, or a field's after a start — is not kept;
/// a definition that states no title — a start field, a chapter of the
/// comment's own of no title — is kept whatever title the chapter ends
/// with. A chapter defined once is kept as it is, so only a number
/// defined twice is looked into.
pub(crate) fn conflict<'t, 'a: 't>(
  table: impl Iterator<Item = (usize, &'t Comment<'a>)> + Clone,
) -> Option<Conflict> {
  let (mut once, mut twice) = (Numbers::default(), Numbers::default());
  for (_, comment) in table.clone() {
    comment.definitions(None, |number, _, _| {
      if !once.insert(number) {
        twice.insert(number);
      }
    });
  }
  twice
    .iter()
    .find_map(|number| conflict_of(table.clone(), number))
}

/// What the reader keeps of a chapter: its start, and its title, each
/// with the place of its definition.
#[derive(Clone, Copy)]
struct Kept<'a> {
  start_ms: i64,
  start: (usize, CommentAt),
  title: Option<(&'a [u8], (usize, CommentAt))>,
}

impl Kept<'_> {
  /// The definition the reader keeps the title of, or its lack.
  fn titled(&self) -> (usize, CommentAt) {
    self.title.map_or(self.start, |(_, at)| at)
  }
}

/// The first definition of chapter `number` over `table` the reader does
/// not keep ([`conflict`]).
fn conflict_of<'t, 'a: 't>(
  table: impl Iterator<Item = (usize, &'t Comment<'a>)> + Clone,
  number: i16,
) -> Option<Conflict> {
  let mut kept: Option<Kept<'a>> = None;
  for (place, comment) in table.clone() {
    comment.definitions(Some(number), |_, at, definition| {
      let at = (place, at);
      match definition {
        Definition::Start(start_ms) => {
          kept = Some(Kept {
            start_ms,
            start: at,
            title: None,
          });
        }
        Definition::Chapter(start_ms, title) => {
          kept = Some(Kept {
            start_ms,
            start: at,
            title: title.map(|title| (title, at)),
          });
        }
        Definition::Title(title) => {
          if let Some(kept) = &mut kept {
            kept.title = Some((title, at));
          }
        }
      }
    });
  }
  // Titles of a chapter never defined are fields of their own.
  let kept = kept?;
  let title = kept.title.map(|(title, _)| title);
  let (mut defined, mut lost) = (false, None);
  for (place, comment) in table {
    comment.definitions(Some(number), |_, at, definition| {
      let other = match definition {
        _ if lost.is_some() => None,
        Definition::Start(start_ms) => {
          defined = true;
          (start_ms != kept.start_ms).then_some(kept.start)
        }
        Definition::Chapter(start_ms, own) => {
          defined = true;
          if start_ms != kept.start_ms {
            Some(kept.start)
          } else {
            // A chapter of no title states only its start.
            own
              .is_some_and(|own| Some(own) != title)
              .then(|| kept.titled())
          }
        }
        // A title before any start is a field of its own.
        Definition::Title(own) => (defined && Some(own) != title).then(|| kept.titled()),
      };
      if let Some(other) = other {
        lost = Some(Conflict {
          number,
          at: (place, at),
          kept: other,
        });
      }
    });
    if lost.is_some() {
      break;
    }
  }
  lost
}

/// A set of the numbers `sscanf("%03d")` reads: -99 to 999.
#[derive(Default)]
struct Numbers([u64; 18]);

impl Numbers {
  /// The least number.
  const LEAST: i16 = -99;
  /// The numbers.
  const COUNT: usize = 1099;

  /// Adds `number`, and answers whether it was not there.
  fn insert(&mut self, number: i16) -> bool {
    let at = (number - Self::LEAST) as usize;
    let (word, bit) = (at / 64, 1u64 << (at % 64));
    let new = self.0[word] & bit == 0;
    self.0[word] |= bit;
    new
  }

  /// The numbers, from the least.
  fn iter(&self) -> impl Iterator<Item = i16> + '_ {
    (0..Self::COUNT)
      .filter(|at| self.0[at / 64] >> (at % 64) & 1 == 1)
      .map(|at| at as i16 + Self::LEAST)
  }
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

/// The start FFmpeg's reader reads of a chapter's start field, in
/// milliseconds: where `sscanf("%02d:%02d:%02d.%03d")` reads all four,
/// their sum (`ogm_chapter`, `oggparsevorbis.c` 52–57).
fn timestamp(value: &[u8]) -> Option<i64> {
  let mut scan = Scan(value);
  let hours = scan.number(2)?;
  scan.literal(b':')?;
  let minutes = scan.number(2)?;
  scan.literal(b':')?;
  let seconds = scan.number(2)?;
  scan.literal(b'.')?;
  let millis = scan.number(3)?;
  Some(millis + 1000 * (seconds + 60 * (minutes + 60 * hours)))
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

  /// What a character of the format other than a conversion reads: that
  /// character, next.
  fn literal(&mut self, byte: u8) -> Option<()> {
    let [first, rest @ ..] = self.0 else {
      return None;
    };
    (*first == byte).then(|| self.0 = rest)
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

/// The name FFmpeg's reader gives a field, compared without regard to
/// case: its own for a few (`ff_vorbiscomment_metadata_conv`,
/// `vorbiscomment.c` 34–42), and the field's otherwise.
#[cfg(feature = "alloc")]
fn reader_name(name: &str) -> &str {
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
    .map_or(name, |(_, generic)| generic)
}

/// The name of the field FFmpeg's reader takes a picture from, in any
/// case.
#[cfg(feature = "alloc")]
const PICTURE: &str = "METADATA_BLOCK_PICTURE";

/// The MIME types FFmpeg's reader takes a picture of (`ff_id3v2_mime_tags`,
/// `id3v2.c` 136–148).
#[cfg(feature = "alloc")]
const PICTURE_TYPES: [&[u8]; 10] = [
  b"image/gif",
  b"image/jpeg",
  b"image/jpg",
  b"image/jxl",
  b"image/png",
  b"image/tiff",
  b"image/bmp",
  b"image/webp",
  b"JPG",
  b"PNG",
];

/// Whether FFmpeg's reader reads a picture field's value as it is
/// written (`vorbis_parse_single_comment`, `oggparsevorbis.c` 113–131;
/// `av_base64_decode`, `base64.c`; `ff_flac_parse_picture`,
/// `flac_picture.c` 32–150): base64 the reader decodes ([`Base64`]), of
/// a FLAC picture block — a type it names (20 at most), a MIME type it
/// knows, a description of no NUL, a width and a height a signed 32 bits
/// state, the depth and the colours, and data of a byte at least within
/// the block, after which the reader passes over what is left.
#[cfg(feature = "alloc")]
fn picture_reads(value: &[u8]) -> bool {
  let Some(block) = Base64::new(value) else {
    return false;
  };
  let word = |at: usize| -> Option<usize> {
    let end = at.checked_add(4)?;
    (end <= block.len()).then(|| {
      u32::from_be_bytes([
        block.byte(at),
        block.byte(at + 1),
        block.byte(at + 2),
        block.byte(at + 3),
      ]) as usize
    })
  };
  let reads = || -> Option<bool> {
    let kind = word(0)?;
    let mime = word(4)?;
    let mime_end = 8usize.checked_add(mime)?;
    let description = word(mime_end)?;
    let description_end = (mime_end + 4).checked_add(description)?;
    let width = word(description_end)?;
    let height = word(description_end + 4)?;
    let data = word(description_end + 16)?;
    let data_end = (description_end + 20).checked_add(data)?;
    let mime_read = (8..mime_end)
      .map(|at| block.byte(at))
      .take_while(|&byte| byte != 0);
    Some(
      kind <= 20
        && (1..64).contains(&mime)
        && PICTURE_TYPES
          .iter()
          .any(|known| known.iter().copied().eq(mime_read.clone()))
        && (mime_end + 4..description_end).all(|at| block.byte(at) != 0)
        && width <= i32::MAX as usize
        && height <= i32::MAX as usize
        && data > 0
        && data_end <= block.len(),
    )
  };
  reads() == Some(true)
}

/// Base64 text, as FFmpeg's `av_base64_decode` reads it: the characters
/// of the alphabet up to the first that is not, a last one left of a
/// group of four making no byte.
#[cfg(feature = "alloc")]
struct Base64<'a>(&'a [u8]);

#[cfg(feature = "alloc")]
impl<'a> Base64<'a> {
  /// The text of `value` the reader decodes, where it takes what it
  /// decodes: the first character after it is a `=` or a NUL, which ends
  /// the reader's string, or there is none. The reader refuses the value
  /// where it is any other (`base64.c` 74–138, `map2`).
  fn new(value: &'a [u8]) -> Option<Self> {
    let text = value
      .iter()
      .take_while(|&&byte| sextet(byte).is_some())
      .count();
    matches!(value.get(text), None | Some(b'=' | 0)).then(|| Self(&value[..text]))
  }

  /// The bytes it decodes to.
  fn len(&self) -> usize {
    self.0.len() / 4 * 3 + [0, 0, 1, 2][self.0.len() % 4]
  }

  /// The decoded byte at `at`, below [`Self::len`].
  fn byte(&self, at: usize) -> u8 {
    let group = &self.0[at / 3 * 4..];
    let sextet = |nth: usize| {
      group
        .get(nth)
        .and_then(|&byte| sextet(byte))
        .map_or(0, u32::from)
    };
    let bits = sextet(0) << 18 | sextet(1) << 12 | sextet(2) << 6 | sextet(3);
    (bits >> (16 - 8 * (at % 3))) as u8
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
mod tests {
  use std::{string::String, vec, vec::Vec};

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
  /// field in its order, and after them each chapter's start and title
  /// under its own number.
  #[test]
  fn a_comment_reads_back_field_by_field() {
    let chapters = [
      Chapter::new(0, 0).with_title("Opening"),
      Chapter::new(1, 61_001),
      Chapter::new(999, 359_999_999).with_title("終わり"),
    ];
    let comment = Comment::new()
      .with_vendor("a vendor")
      .with_fields(&[("TITLE", "A title"), ("artist", ""), ("X Y|}", "é=é")])
      .with_chapters(&chapters);
    let (vendor, fields) = read(&encode(&comment));
    assert_eq!(vendor, "a vendor");
    assert_eq!(
      fields,
      [
        "TITLE=A title",
        "artist=",
        "X Y|}=é=é",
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

  /// **A chapter defined twice otherwise is refused by name, as FFmpeg's
  /// reader would drop one definition**: a field of a stated chapter's
  /// start, by every name `ogm_chapter` reads a number from — of fewer
  /// digits, behind a space or a sign — at another time; two fields of
  /// one start, or of one title after it; a title a later start leaves
  /// the chapter without; a negative number as well. A definition the
  /// reader keeps beside the other — the same start, a title before its
  /// chapter is defined, a start of a value `sscanf` does not read, a
  /// field of no value, a name of eleven bytes — is the caller's.
  #[test]
  fn a_chapter_defined_twice_otherwise_is_refused() {
    let chapters = [
      Chapter::new(1, 0),
      Chapter::new(12, 5000).with_title("twelve"),
    ];
    let judge = |fields: &[(&str, &str)]| {
      Comment::new()
        .with_fields(fields)
        .with_chapters(&chapters)
        .encoded_len()
        .map(|_| ())
    };
    let conflict = |number, at, kept| {
      Err(CommentRefusal::ChapterConflict {
        number,
        at: CommentAt::Field(at),
        kept,
      })
    };
    for (name, number, kept) in [
      ("CHAPTER001", 1, 0),
      ("chapter001", 1, 0),
      ("CHAPTER01", 1, 0),
      ("CHAPTER 01", 1, 0),
      ("CHAPTER+01", 1, 0),
      ("CHAPTER012", 12, 1),
      ("CHAPTER12x", 12, 1),
    ] {
      assert_eq!(
        judge(&[("TITLE", "t"), (name, "00:00:10.000")]),
        conflict(number, 1, CommentAt::Chapter(kept)),
        "{name}"
      );
    }
    // The same start: the stated chapter is read as it is stated.
    assert_eq!(judge(&[("CHAPTER001", "00:00:00.000")]), Ok(()));
    assert_eq!(judge(&[("chapter12", "00:00:05.000")]), Ok(()));
    // A start `sscanf` does not read in full, and a title before its
    // chapter is defined, are fields; so is a field of no value.
    for (name, value) in [
      ("CHAPTER001", "not a timestamp"),
      ("CHAPTER012", "not a timestamp"),
      ("CHAPTER012", "00:00:10"),
      ("CHAPTER001", "00:00:10"),
      ("CHAPTER001", "100:00:00.000"),
      ("CHAPTER001NAME", "00:00:10.000"),
      ("Chapter1Name", "a title"),
      ("CHAPTER012 the NAME", "a title"),
      ("CHAPTER001", ""),
      ("CHAPTER002", "00:00:10.000"),
      ("CHAPTER001URL", "00:00:10.000"),
      ("CHAPTER-01", "00:00:10.000"),
      ("CHAPTER1", "00:00:10.000"),
      ("CHAPTERS", "00:00:10.000"),
      ("CHAPTERxx1", "00:00:10.000"),
      // Eleven bytes: no start, as `ogm_chapter` takes one of ten at
      // most, and no title, which ends in `NAME` — a field.
      ("CHAPTER0010", "00:00:05.000"),
    ] {
      assert_eq!(judge(&[(name, value)]), Ok(()), "{name}={value}");
    }
    // Fields alone: a start and its title are one chapter; a second
    // start, or a second title, is another definition.
    let start = ("CHAPTER002", "00:00:01.000");
    assert_eq!(judge(&[start, ("CHAPTER002NAME", "two")]), Ok(()));
    assert_eq!(
      judge(&[start, ("CHAPTER002NAME", "two"), ("chapter002name", "deux")]),
      conflict(2, 1, CommentAt::Field(2))
    );
    assert_eq!(
      judge(&[start, ("CHAPTER002", "00:00:02.000")]),
      conflict(2, 0, CommentAt::Field(1))
    );
    assert_eq!(
      judge(&[start, ("CHAPTER002NAME", "two"), start]),
      conflict(2, 1, CommentAt::Field(2))
    );
    // A title the stated chapter's start leaves it without.
    assert_eq!(
      judge(&[("CHAPTER001", "00:00:00.000"), ("CHAPTER001NAME", "one")]),
      conflict(1, 1, CommentAt::Chapter(0))
    );
    // A title of its own after a start of the stated time.
    assert_eq!(
      judge(&[("CHAPTER012", "00:00:05.000"), ("CHAPTER012NAME", "twelve")]),
      Ok(())
    );
    assert_eq!(
      judge(&[("CHAPTER012", "00:00:05.000"), ("CHAPTER012NAME", "douze")]),
      conflict(12, 1, CommentAt::Chapter(1))
    );
    // A number `sscanf` reads below zero.
    assert_eq!(
      judge(&[
        ("CHAPTER-01", "00:00:01.000"),
        ("CHAPTER-1", "00:00:02.000")
      ]),
      conflict(-1, 0, CommentAt::Field(1))
    );
    // With no chapter stated, the fields are judged alike.
    assert!(
      Comment::new()
        .with_fields(&[("CHAPTER001", "00:00:10.000")])
        .encoded_len()
        .is_ok()
    );
  }

  /// **A start is read as `sscanf("%02d:%02d:%02d.%03d")` reads it**:
  /// two digits at most an hour, a minute, a second, three a millisecond,
  /// each behind white space and a sign; what follows the four is passed
  /// over; three of them are not a start.
  #[test]
  fn a_start_is_read_as_sscanf_reads_it() {
    for (value, start) in [
      ("00:00:10.000", Some(10_000)),
      ("99:59:59.999", Some(359_999_999)),
      ("0:0:1.5", Some(1005)),
      (" 1: 2: 3. 4", Some(3_723_004)),
      ("+1:+2:+3.+4", Some(3_723_004)),
      ("-1:00:00.000", Some(-3_600_000)),
      ("00:00:01.000 and more", Some(1000)),
      ("00:00:01.0001", Some(1000)),
      ("99:99:99.999", Some(362_439_999)),
      ("123:00:00.000", None),
      ("00:00:10", None),
      ("00 :00:10.000", None),
      ("00:00:10.", None),
      ("-:00:10.000", None),
      ("", None),
    ] {
      assert_eq!(timestamp(value.as_bytes()), start, "{value}");
    }
  }

  /// Base64, padded.
  #[cfg(feature = "alloc")]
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

  /// A FLAC picture block: its type, MIME type, description, width and
  /// height, and data.
  #[cfg(feature = "alloc")]
  pub(crate) fn picture(
    kind: u32,
    mime: &[u8],
    description: &[u8],
    (width, height): (u32, u32),
    data: &[u8],
  ) -> Vec<u8> {
    let mut block = Vec::new();
    for (length, bytes) in [(mime.len(), mime), (description.len(), description)] {
      if block.is_empty() {
        block.extend_from_slice(&kind.to_be_bytes());
      }
      block.extend_from_slice(&(length as u32).to_be_bytes());
      block.extend_from_slice(bytes);
    }
    for word in [width, height, 24, 0, data.len() as u32] {
      block.extend_from_slice(&word.to_be_bytes());
    }
    block.extend_from_slice(data);
    block
  }

  /// **What FFmpeg's reader does not keep of a field is told, each by its
  /// place**: an empty value — a chapter's title too — a name another
  /// field's in another case, or one the reader renames to it (each of
  /// the five the reader renames), a value of
  /// a `;`, a picture it does not read as written. A field it keeps as
  /// written is not told of, nor is one it takes for a chapter's: a
  /// start, or a title after the start of its chapter — in this comment,
  /// or in one read before it.
  #[test]
  #[cfg(feature = "alloc")]
  fn what_ffmpegs_reader_does_not_keep_of_a_field_is_told() {
    let png = base64(&picture(3, b"image/png", b"", (1, 1), b"\x89PNG"));
    let fields = [
      ("TITLE", "a"),
      ("title", "b"),
      ("EMPTY", ""),
      ("ARTIST", "a;b"),
      ("ALBUMARTIST", "x"),
      ("album_artist", "y"),
      ("METADATA_BLOCK_PICTURE", "invalid"),
      ("metadata_block_picture", png.as_str()),
      ("CHAPTER001", "00:00:01.000"),
      ("CHAPTER001NAME", "one;"),
      ("CHAPTER005NAME", "five;"),
      ("CHAPTER001NAME_NOT", "kept"),
      ("DESCRIPTION", "d"),
      ("Comment", "c"),
      ("a value", "past\0a;NUL"),
    ];
    let chapters = [
      Chapter::new(3, 0).with_title(""),
      Chapter::new(4, 0).with_title("four"),
    ];
    let comment = Comment::new().with_fields(&fields).with_chapters(&chapters);
    assert!(comment.encoded_len().is_ok());
    let losses = |earlier: &[Comment<'_>]| {
      let mut losses = Vec::new();
      comment.losses(earlier.iter(), |at, loss| losses.push((at, loss)));
      losses
    };
    let field = CommentAt::Field;
    let mut told = vec![
      (field(0), CommentLoss::Merged { with: 1 }),
      (field(1), CommentLoss::Merged { with: 0 }),
      (field(2), CommentLoss::Empty),
      (field(3), CommentLoss::Semicolon),
      (field(4), CommentLoss::Merged { with: 5 }),
      (field(5), CommentLoss::Merged { with: 4 }),
      (field(6), CommentLoss::Picture),
      // Chapter 5 is not defined by then: the title is a field.
      (field(10), CommentLoss::Semicolon),
      (field(12), CommentLoss::Merged { with: 13 }),
      (field(13), CommentLoss::Merged { with: 12 }),
      (CommentAt::Chapter(0), CommentLoss::Empty),
    ];
    assert_eq!(losses(&[]), told);
    // Where a comment read before it defines chapter 5, the title is the
    // chapter's.
    let five = [Chapter::new(5, 0)];
    let earlier = [Comment::new().with_chapters(&five)];
    told.remove(7);
    assert_eq!(losses(&earlier), told);
    // A comment of nothing the reader drops tells of nothing.
    let zero = [Chapter::new(0, 0).with_title("zero")];
    let kept = Comment::new()
      .with_fields(&[("TITLE", "a"), ("ARTIST", "b"), ("DATE", "2026")])
      .with_chapters(&zero);
    let mut told = Vec::new();
    kept.losses([].iter(), |at, loss| told.push((at, loss)));
    assert_eq!(told, []);
    // Each name the reader renames (`ff_vorbiscomment_metadata_conv`,
    // listed here as FFmpeg lists them) beside the name it renames it to:
    // merged, both ways.
    for pair in [
      [("ALBUMARTIST", "a"), ("album_artist", "b")],
      [("TRACKNUMBER", "a"), ("track", "b")],
      [("DISCNUMBER", "a"), ("disc", "b")],
      [("DISCSUBTITLE", "a"), ("disc_subtitle", "b")],
      [("DESCRIPTION", "a"), ("comment", "b")],
    ] {
      let mut told = Vec::new();
      Comment::new()
        .with_fields(&pair)
        .losses([].iter(), |at, loss| told.push((at, loss)));
      assert_eq!(
        told,
        [
          (field(0), CommentLoss::Merged { with: 1 }),
          (field(1), CommentLoss::Merged { with: 0 }),
        ],
        "{pair:?}"
      );
    }
  }

  /// **A picture is reported only where FFmpeg's reader reads other than
  /// its block**: base64 the reader decodes — up to a `=`, whatever
  /// follows it, a NUL or the end, a last character left of a group
  /// passed over — of a block of a type it names, a MIME type of the ten
  /// it knows (`ff_id3v2_mime_tags`, listed here as FFmpeg lists them), a
  /// description of no NUL, a width and a height of 31 bits, and data
  /// within the block, whatever follows the data. Each departure from a
  /// block it reads is told apart, and so is base64 it refuses.
  #[test]
  #[cfg(feature = "alloc")]
  fn a_picture_is_reported_only_where_ffmpegs_reader_reads_other_than_its_block() {
    use std::format;

    let block = |kind, mime: &[u8], description: &[u8], size, data: &[u8]| {
      picture(kind, mime, description, size, data)
    };
    let reads = |block: &[u8]| picture_reads(base64(block).as_bytes());
    let good = block(3, b"image/png", b"front", (1, 1), b"data");
    assert!(reads(&good));
    for mime in [
      "image/gif",
      "image/jpeg",
      "image/jpg",
      "image/jxl",
      "image/png",
      "image/tiff",
      "image/bmp",
      "image/webp",
      "JPG",
      "PNG",
    ] {
      assert!(
        reads(&block(0, mime.as_bytes(), b"", (1, 1), b"d")),
        "{mime}"
      );
    }
    assert!(reads(&block(20, b"image/jpeg", b"", (1, 1), b"d")));
    // FFmpeg compares a MIME type up to a NUL.
    assert!(reads(&block(3, b"image/png\0x", b"", (1, 1), b"d")));
    assert!(reads(&block(
      3,
      b"image/png",
      b"",
      (i32::MAX as u32, 1),
      b"d"
    )));
    // Bytes after the data, which the reader passes over.
    assert!(reads(&[&good[..], b"trail"].concat()));
    // Unpadded base64; padding past it, and anything after a `=`; a NUL,
    // which ends the reader's string.
    let text = base64(&good);
    assert!(text.ends_with('='));
    let bare = text.trim_end_matches('=');
    for text in [
      bare.into(),
      format!("{text}=="),
      format!("{text}xyz"),
      format!("{text}=garbage"),
      format!("{bare}=*"),
      format!("{bare}\0*"),
    ] {
      assert!(picture_reads(text.as_bytes()), "{text:?}");
    }
    for (case, block) in [
      ("type", block(21, b"image/png", b"", (1, 1), b"d")),
      ("mime", block(3, b"image/PNG", b"", (1, 1), b"d")),
      ("no mime", block(3, b"", b"", (1, 1), b"d")),
      ("long mime", block(3, &[b'a'; 64], b"", (1, 1), b"d")),
      ("description", block(3, b"image/png", b"a\0b", (1, 1), b"d")),
      ("width", block(3, b"image/png", b"", (1 << 31, 1), b"d")),
      ("height", block(3, b"image/png", b"", (1, 1 << 31), b"d")),
      ("no data", block(3, b"image/png", b"", (1, 1), b"")),
      ("short of the data", good[..good.len() - 1].to_vec()),
      ("short", good[..20].to_vec()),
    ] {
      assert!(!reads(&block), "{case}");
    }
    // The reader refuses base64 that stops at a character of none of the
    // alphabet's other than `=` and a NUL: a space, a line's end, a
    // character of the URL-safe alphabet.
    let half = bare.len() / 2;
    for text in [
      String::new(),
      format!(" {text}"),
      format!("{bare}*"),
      format!("{bare}\n"),
      format!("{}\n{}", &bare[..half], &bare[half..]),
      format!("{}-{}", &bare[..half], &bare[half..]),
    ] {
      assert!(!picture_reads(text.as_bytes()), "{text:?}");
    }
    // A character left over that makes no byte, which the reader passes
    // over: of a block of three bytes a group, base64 of no padding.
    let whole = block(3, b"image/png", b"front", (1, 1), b"data!");
    let text = base64(&whole);
    assert_eq!(whole.len() % 3, 0);
    assert!(picture_reads(text.as_bytes()));
    assert!(picture_reads(format!("{text}A").as_bytes()));
    assert!(picture_reads(format!("{text}A=").as_bytes()));
    // Two make a byte, which the block reads as more after its data.
    assert!(picture_reads(format!("{text}AA").as_bytes()));
    // Its last group cut to a character, which the reader passes over:
    // it decodes a group short, and short of the data.
    assert!(!picture_reads(&text.as_bytes()[..text.len() - 3]));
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
