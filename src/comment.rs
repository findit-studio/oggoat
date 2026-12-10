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
//! A field of the caller's that FFmpeg's reader takes for the start or
//! the title of a chapter the chapters number is refused by name
//! ([`CommentRefusal::ChapterField`]): the two would name one chapter,
//! and the reader keeps one of them. It takes a name for a chapter's as
//! `ogm_chapter` does (`oggparsevorbis.c` 43–72): `CHAPTER` in any case,
//! a number of three characters at most, and the name ten bytes at most
//! — the start — or ending in `NAME` — the title. A chapter field of a
//! number the chapters do not state is the caller's, and FFmpeg reads it
//! as a chapter beside them.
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
  /// A field's name is one FFmpeg's reader takes for the start or the
  /// title of a chapter the chapters state (see [the module](self), on
  /// chapters): the two would name one chapter.
  #[error("field {index}'s name is chapter {number}'s, which a chapter states")]
  ChapterField {
    /// The field's place in the list.
    index: usize,
    /// The chapter's number.
    number: u16,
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
    // The chapters are in order, each number once: a field's is looked
    // up among them.
    for (index, (name, _)) in self.fields.iter().enumerate() {
      if let Some(number) = chapter_of(name)
        && self
          .chapters
          .binary_search_by_key(&number, |chapter| i32::from(chapter.number))
          .is_ok()
      {
        return Err(CommentRefusal::ChapterField {
          index,
          number: number as u16,
        });
      }
    }
    length(count.get()?)?;
    len.get()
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

/// The number of the chapter FFmpeg's reader takes a field named `name`
/// for — its start, or its title — or `None` where it takes the field for
/// one of its own (`ogm_chapter`, `oggparsevorbis.c` 43–72 in FFmpeg
/// 9.0.1): `CHAPTER` in any case and nine bytes at least, then what
/// `sscanf("%03d")` reads — spaces passed over, a sign and digits, three
/// characters at most — and then a name of ten bytes at most, or one that
/// ends in `NAME` in any case.
fn chapter_of(name: &str) -> Option<i32> {
  let name = name.as_bytes();
  if name.len() < 9 || !name[..7].eq_ignore_ascii_case(b"CHAPTER") {
    return None;
  }
  let mut rest = &name[7..];
  while let [b' ', tail @ ..] = rest {
    rest = tail;
  }
  let width = &rest[..rest.len().min(3)];
  let (sign, digits) = match width {
    [b'-', digits @ ..] => (-1, digits),
    [b'+', digits @ ..] => (1, digits),
    digits => (1, digits),
  };
  let digits = &digits[..digits
    .iter()
    .take_while(|byte| byte.is_ascii_digit())
    .count()];
  if digits.is_empty() {
    return None;
  }
  let number = digits
    .iter()
    .fold(0i32, |number, digit| number * 10 + i32::from(digit - b'0'));
  (name.len() <= 10 || name[name.len() - 4..].eq_ignore_ascii_case(b"NAME"))
    .then_some(sign * number)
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

  /// **A field FFmpeg's reader takes for a stated chapter's is refused by
  /// name**: its start or its title, in any case, and by every name
  /// `ogm_chapter` reads a number from — of fewer digits, behind a space
  /// or a sign; a chapter field of another number, a further field of
  /// the chapter, and a name FFmpeg's reader takes for its own are the
  /// caller's.
  #[test]
  fn a_field_that_names_a_stated_chapter_is_refused() {
    let chapters = [Chapter::new(1, 0), Chapter::new(12, 5000)];
    let judge = |name: &str| {
      Comment::new()
        .with_fields(&[("TITLE", "t"), (name, "00:00:10.000")])
        .with_chapters(&chapters)
        .encoded_len()
        .map(|_| ())
    };
    for (name, number) in [
      ("CHAPTER001", 1),
      ("chapter001", 1),
      ("Chapter001Name", 1),
      ("CHAPTER001NAME", 1),
      ("CHAPTER1NAME", 1),
      ("CHAPTER01", 1),
      ("CHAPTER 01", 1),
      ("CHAPTER+01", 1),
      ("CHAPTER012", 12),
      ("CHAPTER12x", 12),
      ("CHAPTER012 the NAME", 12),
    ] {
      assert_eq!(
        judge(name),
        Err(CommentRefusal::ChapterField { index: 1, number }),
        "{name}"
      );
    }
    for name in [
      "CHAPTER002",
      "CHAPTER002NAME",
      "CHAPTER001URL",
      "CHAPTER-01",
      "CHAPTERS",
      "CHAPTER",
      "CHAPTERxx1",
      "CHAPTER0012",
    ] {
      assert_eq!(judge(name), Ok(()), "{name}");
    }
    // With no chapter stated, every field is the caller's.
    assert!(
      Comment::new()
        .with_fields(&[("CHAPTER001", "00:00:10.000")])
        .encoded_len()
        .is_ok()
    );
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
