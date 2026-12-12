//! What the laws share: a reader of pages written from RFC 3533 alone,
//! which knows nothing of the crate it judges, and bytes to write.

#![allow(dead_code)]

pub mod cli;
pub mod sink;
pub mod synth;

use std::collections::BTreeMap;

/// The granule position field of a page on which no packet completes.
pub const NO_POSITION: u64 = u64::MAX;

/// The header flag of a page that begins inside a packet.
pub const CONTINUED: u8 = 0x01;
/// The header flag of a stream's first page.
pub const FIRST: u8 = 0x02;
/// The header flag of a stream's last page.
pub const LAST: u8 = 0x04;

/// The checksum of RFC 3533, section 6, field 7, from its definition:
/// polynomial `0x04C11DB7`, the register from zero, each byte's high bit
/// first, nothing inverted. A table of one byte's steps, made bit by bit —
/// none of the crate's code.
pub fn checksum(bytes: &[u8]) -> u32 {
  static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
  let table = TABLE.get_or_init(|| {
    let mut table = [0u32; 256];
    for (byte, entry) in table.iter_mut().enumerate() {
      let mut register = (byte as u32) << 24;
      for _ in 0..8 {
        register = if register & 0x8000_0000 != 0 {
          (register << 1) ^ 0x04C1_1DB7
        } else {
          register << 1
        };
      }
      *entry = register;
    }
    table
  });
  bytes.iter().fold(0u32, |register, &byte| {
    (register << 8) ^ table[usize::from((register >> 24) as u8 ^ byte)]
  })
}

/// A page, as its bytes state it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPage {
  /// Where the page begins in the physical stream.
  pub at: usize,
  pub flags: u8,
  pub granule: u64,
  pub serial: u32,
  pub sequence: u32,
  pub segments: Vec<u8>,
  pub body: Vec<u8>,
}

impl RawPage {
  pub fn is_continued(&self) -> bool {
    self.flags & CONTINUED != 0
  }

  pub fn is_first(&self) -> bool {
    self.flags & FIRST != 0
  }

  pub fn is_last(&self) -> bool {
    self.flags & LAST != 0
  }

  /// Whether the page ends inside a packet.
  pub fn ends_open(&self) -> bool {
    self.segments.last() == Some(&255)
  }

  /// The packets the page completes.
  pub fn completed(&self) -> usize {
    self.segments.iter().filter(|&&value| value < 255).count()
  }

  /// The page's bytes.
  pub fn len(&self) -> usize {
    27 + self.segments.len() + self.body.len()
  }
}

/// Reads `bytes` as pages back to back, and panics where they are not:
/// a capture pattern, a version of zero, flags RFC 3533 knows, a segment
/// table and the body it measures, the checksum of the whole page — and
/// nothing between two pages or after the last.
pub fn pages(bytes: &[u8]) -> Vec<RawPage> {
  let mut pages = Vec::new();
  let mut at = 0;
  while at < bytes.len() {
    let rest = &bytes[at..];
    assert!(rest.len() >= 27, "a page header cut short at {at}");
    assert_eq!(&rest[..4], b"OggS", "no capture pattern at {at}");
    assert_eq!(rest[4], 0, "stream structure version at {at}");
    let flags = rest[5];
    assert_eq!(flags & !7, 0, "unknown flags {flags:#04x} at {at}");
    let granule = u64::from_le_bytes(rest[6..14].try_into().unwrap());
    let serial = u32::from_le_bytes(rest[14..18].try_into().unwrap());
    let sequence = u32::from_le_bytes(rest[18..22].try_into().unwrap());
    let stated = u32::from_le_bytes(rest[22..26].try_into().unwrap());
    let count = usize::from(rest[26]);
    assert!(
      rest.len() >= 27 + count,
      "a segment table cut short at {at}"
    );
    let segments = rest[27..27 + count].to_vec();
    let body_len: usize = segments.iter().map(|&value| usize::from(value)).sum();
    let len = 27 + count + body_len;
    assert!(rest.len() >= len, "a page body cut short at {at}");
    let mut page = rest[..len].to_vec();
    page[22..26].fill(0);
    assert_eq!(stated, checksum(&page), "the checksum of the page at {at}");
    pages.push(RawPage {
      at,
      flags,
      granule,
      serial,
      sequence,
      segments,
      body: rest[27 + count..len].to_vec(),
    });
    at += len;
  }
  pages
}

/// A packet, as a stream's pages hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPacket {
  pub data: Vec<u8>,
  /// The page of its stream it begins on, counted from zero.
  pub first_page: usize,
  /// The page it completes on.
  pub last_page: usize,
  /// Whether no other packet's bytes lie before it on its first page.
  pub begins_page: bool,
  /// Whether no other packet lies after it on its last page.
  pub ends_page: bool,
  /// The granule position of the page it completes on.
  pub granule: u64,
}

/// One logical stream of a physical one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawStream {
  pub serial: u32,
  pub pages: Vec<RawPage>,
  pub packets: Vec<RawPacket>,
  /// Whether its last page is marked so.
  pub ended: bool,
}

impl RawStream {
  pub fn data(&self) -> Vec<&[u8]> {
    self.packets.iter().map(|packet| &packet.data[..]).collect()
  }
}

/// Sorts a physical stream's pages into its logical streams, in the order
/// of their first pages, and holds each to what RFC 3533 rules of one:
///
/// - its pages are numbered from zero, by one;
/// - its first page, and no other, is marked first, and holds one whole
///   packet and nothing else;
/// - no page follows the one marked last;
/// - a page is marked continued exactly where the page before it ended
///   inside a packet;
/// - a page on which no packet completes states no position, save a page
///   of no segments, which may state one (section 4); a page on which one
///   does states a position, and positions do not go back;
/// - every first page lies before any page that is not one.
pub fn streams(pages: &[RawPage]) -> Vec<RawStream> {
  streams_where(pages, true)
}

/// [`streams`], of a stream whose positions may go back: FFmpeg's
/// writer's of a run of five invisible VP8 frames or more, which counts
/// the fifth 0 again at bit 30 (`oggenc.c` 739–748). Each position is
/// read as it is; the rest is held as [`streams`] holds it.
#[allow(dead_code)]
pub fn streams_going_back(pages: &[RawPage]) -> Vec<RawStream> {
  streams_where(pages, false)
}

/// [`streams`], positions held not to go back where `climbing`.
fn streams_where(pages: &[RawPage], climbing: bool) -> Vec<RawStream> {
  let mut order = Vec::new();
  let mut by_serial: BTreeMap<u32, Vec<RawPage>> = BTreeMap::new();
  let mut past_first_pages = false;
  for page in pages {
    if page.is_first() {
      assert!(
        !past_first_pages,
        "a first page at {} after a page that is not one",
        page.at
      );
    } else {
      past_first_pages = true;
    }
    let entry = by_serial.entry(page.serial).or_insert_with(|| {
      order.push(page.serial);
      Vec::new()
    });
    entry.push(page.clone());
  }
  order
    .into_iter()
    .map(|serial| stream(serial, by_serial.remove(&serial).unwrap(), climbing))
    .collect()
}

fn stream(serial: u32, pages: Vec<RawPage>, climbing: bool) -> RawStream {
  /// A packet whose last segment has not come.
  struct Open {
    data: Vec<u8>,
    first_page: usize,
    begins_page: bool,
  }
  let mut packets: Vec<RawPacket> = Vec::new();
  let mut open: Option<Open> = None;
  let mut last_granule = 0u64;
  for (index, page) in pages.iter().enumerate() {
    let at = page.at;
    assert_eq!(
      page.sequence as usize, index,
      "{serial:#x}: sequence at {at}"
    );
    assert_eq!(
      page.is_first(),
      index == 0,
      "{serial:#x}: first mark at {at}"
    );
    if index > 0 {
      assert!(
        !pages[index - 1].is_last(),
        "{serial:#x}: a page at {at} after the last"
      );
    }
    assert_eq!(
      page.is_continued(),
      open.is_some(),
      "{serial:#x}: continued mark at {at}"
    );
    if page.completed() == 0 && !page.segments.is_empty() {
      // No position (RFC 3533, section 6), or zero on a header page of a
      // mapping that has every header page state it: Theora's, Vorbis's
      // and FLAC's.
      assert!(
        page.granule == NO_POSITION || (page.granule == 0 && last_granule == 0),
        "{serial:#x}: a position on a page at {at} that completes no packet"
      );
    } else {
      assert!(
        page.granule <= i64::MAX as u64,
        "{serial:#x}: no position on a page at {at} that completes a packet"
      );
      assert!(
        !climbing || page.granule >= last_granule,
        "{serial:#x}: the position went back at {at}"
      );
      last_granule = page.granule;
    }
    let mut body = &page.body[..];
    for (segment, &value) in page.segments.iter().enumerate() {
      let (bytes, rest) = body.split_at(usize::from(value));
      body = rest;
      let packet = open.get_or_insert_with(|| Open {
        data: Vec::new(),
        first_page: index,
        begins_page: segment == 0,
      });
      packet.data.extend_from_slice(bytes);
      if value < 255 {
        let packet = open.take().unwrap();
        packets.push(RawPacket {
          data: packet.data,
          first_page: packet.first_page,
          last_page: index,
          begins_page: packet.begins_page,
          ends_page: segment + 1 == page.segments.len(),
          granule: page.granule,
        });
      }
    }
    assert!(body.is_empty());
  }
  assert!(
    open.is_none(),
    "{serial:#x}: the stream ends inside a packet"
  );
  let first = &pages[0];
  assert_eq!(
    (first.completed(), first.ends_open()),
    (1, false),
    "{serial:#x}: the first page holds one whole packet"
  );
  RawStream {
    serial,
    ended: pages.last().is_some_and(RawPage::is_last),
    pages,
    packets,
  }
}

/// The samples at 48 kHz an Opus packet holds, by RFC 6716 (section 3.1):
/// the frame size its configuration states, by the frames its code and
/// its second byte state. Written from the RFC here, apart from the
/// crate's own reading, which it checks.
pub fn opus_samples(packet: &[u8]) -> u64 {
  let toc = packet[0];
  let frame = match toc >> 3 {
    config @ 0..=11 => [480, 960, 1920, 2880][usize::from(config % 4)],
    config @ 12..=15 => [480, 960][usize::from(config % 2)],
    config => [120, 240, 480, 960][usize::from(config % 4)],
  };
  let frames = match toc & 3 {
    0 => 1,
    1 | 2 => 2,
    _ => u64::from(packet[1] & 0x3F),
  };
  frame * frames
}

/// Holds an Ogg Opus stream to RFC 7845's rules of the granule position
/// (section 4), as a reader holds it: a check of the stream's own bytes,
/// and of nothing the writer said.
///
/// - The header pages state a position of zero (section 4).
/// - The first page of audio that completes a packet states its samples
///   at least, unless it is the last page (section 4.5); where it is the
///   last, it states the pre-skip at least — the rule a reader MUST hold
///   a stream to, and the one opusfile answers `OP_EBADTIMESTAMP` for.
/// - Every page after it states the position before it and the samples of
///   the packets it completes — the last page that, or less by no more
///   than its last packet's samples (sections 4 and 4.4).
/// - The stream holds its pre-skip of samples, from where it begins:
///   opusfile refuses a link shorter than its pre-skip on any page.
///
/// Answers the position the stream begins at and the one it ends at.
pub fn opus_rules(stream: &RawStream) -> Result<(u64, u64), String> {
  let [head, tags, audio @ ..] = &stream.packets[..] else {
    return Err("fewer than two header packets".to_owned());
  };
  if !head.data.starts_with(b"OpusHead") || !tags.data.starts_with(b"OpusTags") {
    return Err("the headers are not an OpusHead and an OpusTags".to_owned());
  }
  let pre_skip = u64::from(u16::from_le_bytes([head.data[10], head.data[11]]));
  let header_pages = tags.last_page + 1;
  for page in &stream.pages[..header_pages] {
    if page.granule != 0 && page.granule != NO_POSITION {
      return Err(format!(
        "a header page states the position {}",
        page.granule
      ));
    }
  }
  // The pages of audio that complete a packet: their position, whether
  // each is the stream's last, and the samples of the packets completed.
  let mut pages: Vec<(u64, bool, Vec<u64>)> = Vec::new();
  for (index, page) in stream.pages.iter().enumerate().skip(header_pages) {
    let samples: Vec<u64> = audio
      .iter()
      .filter(|packet| packet.last_page == index)
      .map(|packet| opus_samples(&packet.data))
      .collect();
    if samples.is_empty() {
      // A page of no segments ends the stream at its last position.
      if let Some((last, ..)) = pages.last()
        && page.granule != NO_POSITION
        && page.granule != *last
      {
        return Err(format!(
          "page {index} completes no packet and states {}, after {last}",
          page.granule
        ));
      }
      continue;
    }
    pages.push((page.granule, page.is_last(), samples));
  }
  let Some((first, first_is_last, first_samples)) = pages.first() else {
    return Ok((0, 0));
  };
  let held: u64 = first_samples.iter().sum();
  let start = if *first_is_last {
    if *first < pre_skip {
      return Err(format!(
        "the first page of audio is the last, and states {first}, below the pre-skip of {pre_skip}"
      ));
    }
    // Below its samples, a stream from zero, cut at its end.
    first.saturating_sub(held)
  } else if *first < held {
    return Err(format!(
      "the first page of audio states {first}, and holds {held} samples"
    ));
  } else {
    first - held
  };
  let mut last = *first;
  for (position, is_last, samples) in &pages[1..] {
    let whole = last + samples.iter().sum::<u64>();
    let least = if *is_last {
      whole - samples.last().expect("a packet")
    } else {
      whole
    };
    if !(least..=whole).contains(position) {
      return Err(format!(
        "a page states {position}: the one before it states {last}, and its packets end at {whole}"
      ));
    }
    last = *position;
  }
  if last - start < pre_skip {
    return Err(format!(
      "the stream holds {} samples, fewer than its pre-skip of {pre_skip}",
      last - start
    ));
  }
  Ok((start, last))
}

/// `len` bytes no two calls of different `seed` share, and no run of
/// which repeats: so that a byte laid in the wrong place is seen.
pub fn noise(len: usize, seed: u64) -> Vec<u8> {
  let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
  (0..len)
    .map(|_| {
      state ^= state << 13;
      state ^= state >> 7;
      state ^= state << 17;
      (state >> 32) as u8
    })
    .collect()
}

/// A packet as the `ogg` crate's reader hands it over: its bytes, the
/// position of the page it completes on, and whether it is marked its
/// stream's last.
pub type OggCratePacket = (Vec<u8>, u64, bool);

/// The packets the `ogg` crate's reader finds in `bytes`, stream by
/// stream in the order of their first pages: each packet's bytes, the
/// position of the page it completes on, and whether it is marked its
/// stream's last. The reader checks every page's checksum.
pub fn read_with_ogg_crate(bytes: &[u8]) -> Vec<(u32, Vec<OggCratePacket>)> {
  let mut reader = ogg::PacketReader::new(std::io::Cursor::new(bytes));
  let mut streams: Vec<(u32, Vec<OggCratePacket>)> = Vec::new();
  while let Some(packet) = reader
    .read_packet()
    .expect("a stream the `ogg` crate reads")
  {
    let serial = packet.stream_serial();
    let entry = match streams.iter().position(|(known, _)| *known == serial) {
      Some(index) => index,
      None => {
        streams.push((serial, Vec::new()));
        streams.len() - 1
      }
    };
    let (position, last) = (packet.absgp_page(), packet.last_in_stream());
    streams[entry].1.push((packet.data, position, last));
  }
  streams
}
