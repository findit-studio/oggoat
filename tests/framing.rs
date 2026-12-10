//! The laws of the framing ([`oggoat::page`]): what [`LogicalStream`]
//! writes, read back by a reader made of RFC 3533 alone
//! ([`support::pages`]) and by the `ogg` crate's, which must agree.

mod support;

use oggoat::page::{
  BODY_BYTES_MAX, BUFFER_BYTES_MIN, Counts, GranulePosition, HEADER_BYTES, LogicalStream,
  PAGE_BYTES_MAX, Page, PageBuffer, PageRefusal, Pages, Placement, SEGMENTS_MAX,
  SINGLE_PAGE_PACKET_BYTES_MAX, Serial,
};
use proptest::prelude::*;
use support::{NO_POSITION, RawStream, noise, read_with_ogg_crate};

const SERIAL: Serial = Serial::new(0x0660_A751);

/// A stream over a whole page's buffer, an array: a stream's buffer is
/// an array, a slice, or — with `alloc` — a boxed slice or a vector
/// ([`PageBuffer`]), and these laws hold of the framing without `alloc`
/// too.
type Stream = LogicalStream<[u8; BODY_BYTES_MAX]>;

fn position(value: u64) -> GranulePosition {
  GranulePosition::new(value).expect("a position")
}

/// Writes a page as a sink would: its header, then its body.
fn take(page: Page<'_>, out: &mut Vec<u8>) {
  assert_eq!(page.header().len(), HEADER_BYTES + page.segments().len());
  assert!(page.len() <= PAGE_BYTES_MAX);
  out.extend_from_slice(page.header());
  out.extend_from_slice(page.body());
}

/// Writes every page `pages` hands out, and answers how many they were.
fn drain<B: PageBuffer>(mut pages: Pages<'_, '_, B>, out: &mut Vec<u8>) -> usize {
  let mut count = 0;
  while let Some(page) = pages.next() {
    take(page, out);
    count += 1;
  }
  count
}

/// Lays `packet`, and answers the pages that left.
fn push<B: PageBuffer>(
  stream: &mut LogicalStream<B>,
  packet: &[u8],
  at: u64,
  placement: Placement,
  out: &mut Vec<u8>,
) -> usize {
  let pages = stream
    .push(packet, position(at), placement)
    .expect("a packet the framing takes");
  drain(pages, out)
}

/// Hands out the page held, and answers whether one was.
fn flush<B: PageBuffer>(stream: &mut LogicalStream<B>, out: &mut Vec<u8>) -> bool {
  match stream.flush().expect("a live stream") {
    Some(page) => {
      take(page, out);
      true
    }
    None => false,
  }
}

fn finish<B: PageBuffer>(stream: &mut LogicalStream<B>, out: &mut Vec<u8>) {
  take(stream.finish().expect("a live stream"), out);
}

/// A stream over `buffer`, its first packet laid.
fn opened_over<B: PageBuffer>(buffer: B, out: &mut Vec<u8>) -> LogicalStream<B> {
  let mut stream = LogicalStream::new(SERIAL, buffer).expect("a buffer");
  assert_eq!(push(&mut stream, b"first", 0, Placement::Shared, out), 0);
  stream
}

/// A stream over a whole page's buffer, its first packet laid.
fn opened(out: &mut Vec<u8>) -> Stream {
  opened_over([0; BODY_BYTES_MAX], out)
}

/// The one stream of `bytes`, by both readers.
fn read_back(bytes: &[u8]) -> RawStream {
  let mut streams = support::streams(&support::pages(bytes));
  assert_eq!(streams.len(), 1);
  let stream = streams.remove(0);
  let others = read_with_ogg_crate(bytes);
  assert_eq!(others.len(), 1);
  let (serial, packets) = &others[0];
  assert_eq!(*serial, stream.serial);
  assert_eq!(packets.len(), stream.packets.len());
  for (theirs, ours) in packets.iter().zip(&stream.packets) {
    assert_eq!(theirs.0, ours.data);
    assert_eq!(theirs.1, ours.granule);
  }
  stream
}

/// The lacing values RFC 3533 gives a packet of `len` bytes: 255 for each
/// full segment, and one below it, of zero where there is no remainder.
fn lacing(len: usize) -> Vec<u8> {
  let mut values = vec![255u8; len / 255];
  values.push((len % 255) as u8);
  values
}

/// **A packet is laced in segments of 255 and one shorter**, at every
/// length about a segment's and a page's bound, and reads back as
/// written. Every page but the one it completes on states no position.
#[test]
fn a_packet_is_laced_in_segments_of_255_and_one_shorter() {
  // Miri sums each page a byte at a time, three times over — the
  // writer's checksum and both readers': it is given a segment's bounds,
  // and the machine a page's.
  let lens: &[usize] = if cfg!(miri) {
    &[0, 1, 254, 255, 256, 510, 765]
  } else {
    &[
      0, 1, 254, 255, 256, 509, 510, 511, 64_769, 64_770, 65_023, 65_024, 65_025, 65_026, 65_279,
      65_280, 130_049, 130_050, 130_051, 200_000,
    ]
  };
  for &len in lens {
    let packet = noise(len, len as u64);
    let mut out = Vec::new();
    let mut stream = opened(&mut out);
    push(&mut stream, &packet, 7, Placement::Shared, &mut out);
    finish(&mut stream, &mut out);

    let read = read_back(&out);
    assert_eq!(read.data(), [&b"first"[..], &packet[..]], "{len} bytes");
    let laced: Vec<u8> = read.pages[1..]
      .iter()
      .flat_map(|page| page.segments.iter().copied())
      .collect();
    assert_eq!(laced, lacing(len), "{len} bytes");
    let (last, before) = read.pages[1..].split_last().expect("a page");
    assert_eq!(last.granule, 7);
    assert!(before.iter().all(|page| page.granule == NO_POSITION));
    assert!(read.ended);
    assert_eq!(
      stream.counts(),
      Counts {
        packets: 2,
        pages: read.pages.len() as u64,
        bytes: out.len() as u64
      }
    );
  }
}

/// **The first packet stands alone on the first page**, whatever is asked
/// of it and whatever follows — and one that cannot is refused by name:
/// a reader names the stream by that page.
#[test]
fn the_first_packet_stands_alone_on_the_first_page() {
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  // The second packet hands the first page out before it is laid.
  assert_eq!(
    push(&mut stream, b"second", 0, Placement::Shared, &mut out),
    1
  );
  assert_eq!(
    push(&mut stream, b"third", 0, Placement::Shared, &mut out),
    0
  );
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  assert_eq!(read.pages.len(), 2);
  assert_eq!(read.pages[0].segments, [5]);
  assert_eq!(read.pages[0].granule, 0);
  assert_eq!(read.pages[1].segments, [6, 5]);

  let mut fresh = LogicalStream::new(SERIAL, [0u8; BODY_BYTES_MAX]).expect("a buffer");
  // Refused before a byte of it is read.
  let too_large = vec![0u8; SINGLE_PAGE_PACKET_BYTES_MAX + 1];
  assert_eq!(
    fresh
      .push(&too_large, GranulePosition::ZERO, Placement::Shared)
      .map(|_| ()),
    Err(PageRefusal::FirstPacketTooLarge {
      bytes: SINGLE_PAGE_PACKET_BYTES_MAX + 1,
      most: SINGLE_PAGE_PACKET_BYTES_MAX,
    })
  );
  // The largest that fits is taken, and fills the page to its last
  // segment. (Not under Miri, which would sum that page a byte at a
  // time, three times over.)
  if !cfg!(miri) {
    let mut out = Vec::new();
    push(
      &mut fresh,
      &too_large[..SINGLE_PAGE_PACKET_BYTES_MAX],
      0,
      Placement::Shared,
      &mut out,
    );
    finish(&mut fresh, &mut out);
    let read = read_back(&out);
    assert_eq!(read.pages.len(), 1);
    assert_eq!(read.pages[0].segments.len(), SEGMENTS_MAX);
  }

  // Over a smaller buffer the first page holds what the buffer does.
  let mut small = LogicalStream::new(SERIAL, [0u8; 300]).expect("a buffer");
  assert_eq!(
    small
      .push(&too_large[..301], GranulePosition::ZERO, Placement::Shared)
      .map(|_| ()),
    Err(PageRefusal::FirstPacketTooLarge {
      bytes: 301,
      most: 300
    })
  );
}

/// **A packet that does not fit what is left of a page begins a fresh
/// one**, by the bytes left or by the segments left: a packet is
/// continued only where one page could not hold it.
#[test]
#[cfg_attr(
  miri,
  ignore = "sums whole pages, which Miri interprets a byte at a time"
)]
fn a_packet_that_does_not_fit_begins_a_fresh_page() {
  // By bytes: 40 000 laid, 30 000 offered.
  let (large, larger) = (noise(40_000, 1), noise(30_000, 2));
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  push(&mut stream, &large, 1, Placement::Shared, &mut out);
  assert_eq!(
    push(&mut stream, &larger, 2, Placement::Shared, &mut out),
    1
  );
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  assert_eq!(read.pages.len(), 3);
  assert!(read.pages.iter().all(|page| !page.is_continued()));
  assert_eq!(read.pages[1].granule, 1);
  assert_eq!(read.pages[2].granule, 2);

  // By segments: 200 packets of a segment each, then one of 56 segments,
  // which is one more than are left.
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  push(&mut stream, b"", 0, Placement::Closing, &mut out);
  for at in 1..=200u64 {
    push(&mut stream, &[at as u8], at, Placement::Shared, &mut out);
  }
  let spanning = noise(55 * 255, 3);
  assert_eq!(
    push(&mut stream, &spanning, 201, Placement::Shared, &mut out),
    1
  );
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  assert_eq!(read.pages[2].segments.len(), 200);
  assert_eq!(read.pages[3].segments.len(), 56);
  assert!(read.pages.iter().all(|page| !page.is_continued()));

  // One fewer segment fits, and shares the page.
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  push(&mut stream, b"", 0, Placement::Closing, &mut out);
  for at in 1..=200u64 {
    push(&mut stream, &[at as u8], at, Placement::Shared, &mut out);
  }
  assert_eq!(
    push(
      &mut stream,
      &spanning[..55 * 255 - 1],
      201,
      Placement::Shared,
      &mut out
    ),
    0
  );
  finish(&mut stream, &mut out);
  assert_eq!(read_segments(&out, 2), SEGMENTS_MAX);
}

fn read_segments(bytes: &[u8], page: usize) -> usize {
  read_back(bytes).pages[page].segments.len()
}

/// **A page is closed when its segment table is full**, and states the
/// position of its 255th packet; the next packet opens the page after it.
#[test]
fn a_page_closes_when_its_segment_table_is_full() {
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  push(&mut stream, b"", 0, Placement::Closing, &mut out);
  for at in 1..=300u64 {
    let left = push(&mut stream, &[at as u8], at, Placement::Shared, &mut out);
    // The full page leaves when the packet after it comes.
    assert_eq!(left, usize::from(at == 1 || at == 256), "packet {at}");
  }
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  assert_eq!(read.pages[2].segments.len(), SEGMENTS_MAX);
  assert_eq!(read.pages[2].granule, 255);
  assert_eq!(read.pages[3].segments.len(), 45);
  assert_eq!(read.pages[3].granule, 300);
}

/// **A whole page of a packet is the packet's own bytes**: where a page's
/// worth is still to lay at the start of a page, the page's body is a
/// slice of the packet, not a copy — over a buffer of any size.
#[test]
#[cfg_attr(
  miri,
  ignore = "sums whole pages, which Miri interprets a byte at a time"
)]
fn a_whole_page_of_a_packet_is_the_packets_own_bytes() {
  let packet = noise(3 * BODY_BYTES_MAX + 100, 9);
  for buffer in [BUFFER_BYTES_MIN, 1000, BODY_BYTES_MAX] {
    let mut out = Vec::new();
    let mut bytes = vec![0; buffer];
    let mut stream = opened_over(&mut bytes[..], &mut out);
    let mut pages = stream
      .push(&packet, position(1), Placement::Shared)
      .expect("a packet");
    // The page held before it: the first packet's.
    let held = pages.next().expect("the first page");
    assert_eq!(held.body(), b"first");
    take(held, &mut out);
    for index in 0..3 {
      let page = pages.next().expect("a page of the packet");
      assert_eq!(page.body().len(), BODY_BYTES_MAX);
      assert!(
        std::ptr::eq(
          page.body().as_ptr(),
          packet[index * BODY_BYTES_MAX..].as_ptr()
        ),
        "page {index} over a buffer of {buffer}"
      );
      assert_eq!(page.is_continued(), index > 0);
      assert_eq!(page.granule_position(), None);
      take(page, &mut out);
    }
    // The last 100 bytes are laid in the buffer, and held.
    assert!(pages.next().is_none());
    drop(pages);
    finish(&mut stream, &mut out);
    let read = read_back(&out);
    assert_eq!(read.data(), [&b"first"[..], &packet[..]]);
    assert_eq!(read.pages[4].body.len(), 100);
  }
}

/// **The last page is the page of the last packet**: a closed page is
/// held until the stream has something after it, so that the mark of the
/// end lands on it — and a stream that ends with nothing held ends on a
/// page of no segments, which states its last position (RFC 3533,
/// section 4).
#[test]
fn the_last_page_is_the_page_of_the_last_packet() {
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  push(&mut stream, b"a", 10, Placement::Closing, &mut out);
  push(&mut stream, b"b", 20, Placement::Closing, &mut out);
  assert!(!stream.is_ended());
  finish(&mut stream, &mut out);
  assert!(stream.is_ended());
  let read = read_back(&out);
  let last = read.pages.last().expect("a page");
  assert!(last.is_last());
  assert_eq!((last.body.as_slice(), last.granule), (&b"b"[..], 20));
  let theirs = read_with_ogg_crate(&out);
  assert_eq!(
    theirs[0]
      .1
      .iter()
      .map(|packet| packet.2)
      .collect::<Vec<_>>(),
    [false, false, true]
  );

  // Flushed, then ended: nothing is held.
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  push(&mut stream, b"a", 10, Placement::Shared, &mut out);
  assert!(flush(&mut stream, &mut out));
  assert!(!flush(&mut stream, &mut out));
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  let last = read.pages.last().expect("a page");
  assert!(last.is_last());
  assert!(last.segments.is_empty() && last.body.is_empty());
  assert_eq!(last.granule, 10);
  assert_eq!(last.len(), HEADER_BYTES);

  // A stream of its first packet alone ends on that packet's page.
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  assert_eq!(read.pages.len(), 1);
  assert_eq!(read.pages[0].flags, support::FIRST | support::LAST);
}

/// **A refused packet changes nothing**: a position that goes back is
/// refused by name, and the stream goes on to write, byte for byte, what
/// it would have had the packet never been offered.
#[test]
fn a_refused_packet_changes_nothing() {
  let write = |offer_refused: bool| {
    let mut out = Vec::new();
    let mut stream = opened(&mut out);
    push(&mut stream, b"ten", 10, Placement::Shared, &mut out);
    if offer_refused {
      let before = (
        stream.counts(),
        stream.last_position(),
        stream.at_page_start(),
      );
      assert_eq!(
        stream
          .push(b"nine", position(9), Placement::Alone)
          .map(|_| ()),
        Err(PageRefusal::PositionWentBack {
          last: position(10),
          offered: position(9),
        })
      );
      assert_eq!(
        before,
        (
          stream.counts(),
          stream.last_position(),
          stream.at_page_start()
        )
      );
    }
    // The same position again is no step back.
    push(&mut stream, b"ten again", 10, Placement::Shared, &mut out);
    finish(&mut stream, &mut out);
    out
  };
  assert_eq!(write(true), write(false));
  assert_eq!(GranulePosition::new(i64::MAX as u64 + 1), None);
  assert_eq!(
    GranulePosition::new(i64::MAX as u64),
    Some(GranulePosition::MAX)
  );
}

/// **Pages left unread fail the stream**: a packet's pages dropped before
/// the last leave it half laid, and every later call is refused by name.
/// A packet whose pages were never asked for was never laid.
#[test]
#[expect(
  clippy::forget_non_drop,
  reason = "the law's own point: the pages have no destructor for a forgetting to skip"
)]
fn pages_left_unread_fail_the_stream() {
  // Over a buffer of one segment, three segments are three pages.
  let packet = noise(3 * BUFFER_BYTES_MIN, 4);
  let mut out = Vec::new();
  let mut stream = opened_over([0u8; BUFFER_BYTES_MIN], &mut out);
  let mut pages = stream
    .push(&packet, position(1), Placement::Shared)
    .expect("a packet");
  assert!(pages.next().is_some());
  drop(pages);
  assert_eq!(
    stream
      .push(b"x", position(2), Placement::Shared)
      .map(|_| ()),
    Err(PageRefusal::Failed)
  );
  assert_eq!(stream.flush().map(|_| ()), Err(PageRefusal::Failed));
  assert_eq!(stream.finish().map(|_| ()), Err(PageRefusal::Failed));
  assert!(!stream.is_ended());

  let mut stream = opened(&mut out);
  drop(stream.push(b"unread", position(1), Placement::Shared));
  assert_eq!(stream.finish().map(|_| ()), Err(PageRefusal::Failed));

  // Forgotten, where no destructor runs, they fail it all the same: the
  // stream is failed from the moment a packet is taken, and mended by
  // the reading of its last page.
  let mut stream = opened_over([0u8; BUFFER_BYTES_MIN], &mut out);
  let mut pages = stream
    .push(&packet, position(1), Placement::Shared)
    .expect("a packet");
  assert!(pages.next().is_some());
  std::mem::forget(pages);
  assert_eq!(
    stream
      .push(b"x", position(2), Placement::Shared)
      .map(|_| ()),
    Err(PageRefusal::Failed)
  );
  assert_eq!(stream.flush().map(|_| ()), Err(PageRefusal::Failed));
  assert_eq!(stream.finish().map(|_| ()), Err(PageRefusal::Failed));
  let mut stream = opened(&mut out);
  std::mem::forget(stream.push(b"unread", position(1), Placement::Shared));
  assert_eq!(stream.finish().map(|_| ()), Err(PageRefusal::Failed));
  // Read to the last and then forgotten, they leave it live.
  let mut stream = opened_over([0u8; BUFFER_BYTES_MIN], &mut out);
  let mut pages = stream
    .push(&packet, position(1), Placement::Shared)
    .expect("a packet");
  while pages.next().is_some() {}
  assert!(pages.next().is_none());
  std::mem::forget(pages);
  push(&mut stream, b"x", 2, Placement::Shared, &mut out);
  finish(&mut stream, &mut out);

  // Read to the end, a packet's pages leave the stream live, and ended it
  // takes nothing.
  let mut stream = opened(&mut out);
  push(&mut stream, b"read", 1, Placement::Shared, &mut out);
  finish(&mut stream, &mut out);
  assert_eq!(
    stream
      .push(b"x", position(2), Placement::Shared)
      .map(|_| ()),
    Err(PageRefusal::Ended)
  );
  assert_eq!(stream.flush().map(|_| ()), Err(PageRefusal::Ended));
  assert_eq!(stream.finish().map(|_| ()), Err(PageRefusal::Ended));
}

/// **Every kind of page buffer lays the same pages**: an array, a mutable
/// slice, a boxed slice and a vector of the same length, each its bytes
/// in one place — the only buffers the stream takes ([`PageBuffer`]: a
/// type of the caller's own, whose two views of its bytes could differ,
/// does not compile, as its documentation shows).
#[test]
fn every_kind_of_page_buffer_lays_the_same_pages() {
  const BYTES: usize = 1000;
  fn laid<B: PageBuffer>(buffer: B) -> Vec<u8> {
    let mut stream = LogicalStream::new(SERIAL, buffer).expect("a buffer");
    let mut out = Vec::new();
    for (index, len) in [5usize, 700, 2000, 254, 0].into_iter().enumerate() {
      let packet = noise(len, index as u64);
      let pages = stream
        .push(&packet, position(index as u64), Placement::Shared)
        .expect("a packet");
      drain(pages, &mut out);
    }
    take(stream.finish().expect("an end"), &mut out);
    out
  }
  let array = laid([0u8; BYTES]);
  let mut slice = [0u8; BYTES];
  assert_eq!(laid(&mut slice[..]), array);
  #[cfg(feature = "alloc")]
  {
    assert_eq!(laid(vec![0u8; BYTES].into_boxed_slice()), array);
    assert_eq!(laid(vec![0u8; BYTES]), array);
  }
  assert_eq!(read_back(&array).packets.len(), 5);
}

/// **A smaller buffer makes smaller pages, and the same stream**: the
/// packets read back as written over a buffer of one segment, and a
/// buffer that cannot hold one is refused by name.
#[test]
fn a_smaller_buffer_makes_smaller_pages() {
  assert_eq!(
    LogicalStream::new(SERIAL, [0u8; BUFFER_BYTES_MIN - 1]).map(|_| ()),
    Err(PageRefusal::BufferTooSmall {
      bytes: BUFFER_BYTES_MIN - 1
    })
  );
  // An array is a buffer: nothing here allocates.
  let mut stream = LogicalStream::new(SERIAL, [0u8; BUFFER_BYTES_MIN]).expect("a buffer");
  let packets: Vec<Vec<u8>> = [5usize, 100, 100, 100, 254, 255, 256, 700, 0, 3]
    .into_iter()
    .enumerate()
    .map(|(index, len)| noise(len, index as u64))
    .collect();
  let mut out = Vec::new();
  for (index, packet) in packets.iter().enumerate() {
    let pages = stream
      .push(packet, position(index as u64), Placement::Shared)
      .expect("a packet");
    drain(pages, &mut out);
  }
  take(stream.finish().expect("an end"), &mut out);
  let read = read_back(&out);
  assert_eq!(read.packets.len(), packets.len());
  for (read, written) in read.packets.iter().zip(&packets) {
    assert_eq!(&read.data, written);
  }
  assert!(
    read
      .pages
      .iter()
      .all(|page| page.body.len() <= BUFFER_BYTES_MIN)
  );
  // 100 + 100 share a page; the third 100 does not fit it.
  assert_eq!(read.pages[1].segments, [100, 100]);
  assert_eq!(read.pages[2].segments, [100]);
}

/// **A packet's placement is kept**: one that closes its page is the last
/// on it, one that stands alone shares its pages with no other, and the
/// rest share theirs.
#[test]
fn a_packets_placement_is_kept() {
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  let placements = [
    Placement::Shared,
    Placement::Shared,
    Placement::Closing,
    Placement::Shared,
    Placement::Alone,
    Placement::Shared,
    Placement::Shared,
  ];
  for (index, placement) in placements.into_iter().enumerate() {
    push(
      &mut stream,
      &[index as u8; 3],
      index as u64,
      placement,
      &mut out,
    );
  }
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  let on_pages: Vec<usize> = read.pages.iter().map(|page| page.segments.len()).collect();
  // The first packet; three through the closing one; one before the one
  // alone; that one; two after it.
  assert_eq!(on_pages, [1, 3, 1, 1, 2]);
}

/// **A packet placed with the one before it shares that one's page**: the
/// page held is ended before the packet before it — or, where that one
/// was placed with the packets before it, before the first of them —
/// which begins the next page beside it: whole where they fit a page, or
/// else by its last lacing value, the page before ending inside it; and
/// above the placement and the target that would have closed the page
/// after it. Where nothing is held to join, or they cannot share a page,
/// it is refused by name and nothing is written.
#[test]
fn a_packet_placed_with_the_one_before_shares_its_page() {
  let mut out = Vec::new();
  let mut stream = LogicalStream::new(SERIAL, [0u8; BODY_BYTES_MAX])
    .expect("a buffer")
    .with_page_target(1);
  // The first packet has its page to itself.
  push(&mut stream, b"first", 0, Placement::Shared, &mut out);
  assert_eq!(
    stream
      .push(b"x", position(1), Placement::WithPrevious)
      .map(|_| ()),
    Err(PageRefusal::NoPacketToJoin)
  );
  // A target of a byte closes every page after its packet, and a packet
  // alone closes its own; the packet after it joins it all the same.
  push(&mut stream, b"a", 1, Placement::Alone, &mut out);
  push(&mut stream, b"b", 2, Placement::WithPrevious, &mut out);
  push(&mut stream, b"c", 3, Placement::Shared, &mut out);
  assert!(flush(&mut stream, &mut out));
  assert_eq!(
    stream
      .push(b"x", position(4), Placement::WithPrevious)
      .map(|_| ()),
    Err(PageRefusal::NoPacketToJoin)
  );
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  assert_eq!(read.data(), [&b"first"[..], b"a", b"b", b"c"]);
  let segments: Vec<usize> = read.pages.iter().map(|page| page.segments.len()).collect();
  assert_eq!(segments, [1, 2, 1, 0]);

  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  // Two packets share a page; the second is carried to the next with
  // the packet that joins it, and the page before states the first.
  push(&mut stream, b"d", 10, Placement::Opening, &mut out);
  push(&mut stream, b"e", 11, Placement::Shared, &mut out);
  assert_eq!(
    push(&mut stream, b"f", 12, Placement::WithPrevious, &mut out),
    1
  );
  // One placed with "f" joins "e" too, which begins the page.
  assert_eq!(
    push(&mut stream, b"x", 12, Placement::WithPrevious, &mut out),
    0
  );
  // One that does not fit beside the whole of the packet before it
  // takes that one's last lacing value with it, and the page before
  // ends inside that packet.
  let long = noise(254 * 255 + 7, 1);
  push(&mut stream, &long, 13, Placement::Shared, &mut out);
  // One that does not fit beside that lacing value is refused: it would
  // need every lacing value of the page.
  let too_long = noise(254 * 255, 3);
  let before = out.len();
  assert_eq!(
    stream
      .push(&too_long, position(14), Placement::WithPrevious)
      .map(|_| ()),
    Err(PageRefusal::JoinTooLarge {
      bytes: 254 * 255,
      most: 253 * 255 + 254
    })
  );
  assert_eq!(out.len(), before);
  let joining = noise(200 * 255, 2);
  assert_eq!(
    push(&mut stream, &joining, 14, Placement::WithPrevious, &mut out),
    1
  );
  // A run of three: the two before the last fit a page whole; the last
  // fits beside the end of the first alone, which the page before ends
  // inside; and one more does not fit even so.
  let g = noise(100 * 255 + 7, 4);
  let h = noise(100 * 255, 5);
  let i = noise(60 * 255, 6);
  assert_eq!(push(&mut stream, &g, 15, Placement::Shared, &mut out), 1);
  assert_eq!(
    push(&mut stream, &h, 16, Placement::WithPrevious, &mut out),
    0
  );
  assert_eq!(
    push(&mut stream, &i, 17, Placement::WithPrevious, &mut out),
    1
  );
  let before = out.len();
  assert_eq!(
    stream
      .push(&noise(200 * 255, 7), position(18), Placement::WithPrevious)
      .map(|_| ()),
    Err(PageRefusal::JoinTooLarge {
      bytes: 200 * 255,
      // Of 255 lacing values, the end of "g" takes one, "h" 101 and "i"
      // 61.
      most: (255 - 163 - 1) * 255 + 254
    })
  );
  assert_eq!(out.len(), before);
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  assert_eq!(
    read.data(),
    [
      &b"first"[..],
      b"d",
      b"e",
      b"f",
      b"x",
      &long,
      &joining,
      &g,
      &h,
      &i
    ]
  );
  let segments: Vec<usize> = read.pages.iter().map(|page| page.segments.len()).collect();
  let granules: Vec<u64> = read.pages.iter().map(|page| page.granule).collect();
  // The first page; "d", the page split before "e"; "e", "f" and "x";
  // the long packet but its last lacing value, which no packet ends on;
  // that value and the packet that joined it; "g" but its last lacing
  // value; that value, "h" and "i", the last page.
  assert_eq!(segments, [1, 1, 3, 254, 1 + 201, 100, 1 + 101 + 61]);
  assert_eq!(granules, [0, 10, 12, NO_POSITION, 14, NO_POSITION, 17]);
  assert!(read.pages[4].is_continued());
  assert!(read.pages[6].is_continued() && read.pages[6].is_last());
  assert_eq!(
    (read.packets[5].first_page, read.packets[5].last_page),
    (3, 4)
  );
  assert_eq!(read.packets[6].first_page, 4);
  assert_eq!(
    (read.packets[7].first_page, read.packets[7].last_page),
    (5, 6)
  );
  assert_eq!(read.packets[9].last_page, 6);
}

/// **The most a packet placed with the one before it is told is what
/// the buffer holds** where the buffer, not the lacing values, is the
/// bound: its bytes less the last lacing value carried — and that much
/// is taken.
#[test]
fn a_join_too_large_for_the_buffer_is_told_what_the_buffer_holds() {
  let mut out = Vec::new();
  let mut bytes = vec![0; 1000];
  let mut stream = opened_over(&mut bytes[..], &mut out);
  // Two lacing values: 255 bytes, then 45.
  let a = noise(300, 1);
  assert_eq!(push(&mut stream, &a, 1, Placement::Shared, &mut out), 1);
  // Too long to fit beside the whole of "a", so it takes the 45 with
  // it, and 955 of the buffer are left beside them.
  let before = out.len();
  assert_eq!(
    stream
      .push(&noise(956, 2), position(2), Placement::WithPrevious)
      .map(|_| ()),
    Err(PageRefusal::JoinTooLarge {
      bytes: 956,
      most: 955
    })
  );
  assert_eq!(out.len(), before);
  let b = noise(955, 3);
  assert_eq!(
    push(&mut stream, &b, 2, Placement::WithPrevious, &mut out),
    1
  );
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  assert_eq!(read.data(), [&b"first"[..], &a[..], &b[..]]);
  let segments: Vec<usize> = read.pages.iter().map(|page| page.segments.len()).collect();
  let sizes: Vec<usize> = read.pages.iter().map(|page| page.body.len()).collect();
  assert_eq!(segments, [1, 1, 1 + 4]);
  assert_eq!(sizes, [5, 255, 1000]);
}

/// **A page target closes a page after the packet that reaches it**, and
/// never inside one.
#[test]
fn a_page_target_closes_the_page_after_the_packet_that_reaches_it() {
  let mut stream = LogicalStream::new(SERIAL, [0u8; BODY_BYTES_MAX])
    .expect("a buffer")
    .with_page_target(1000);
  let mut out = Vec::new();
  push(&mut stream, b"first", 0, Placement::Shared, &mut out);
  for at in 1..=10u64 {
    push(
      &mut stream,
      &noise(400, at),
      at,
      Placement::Shared,
      &mut out,
    );
  }
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  let bodies: Vec<usize> = read.pages.iter().map(|page| page.body.len()).collect();
  assert_eq!(bodies, [5, 1200, 1200, 1200, 400]);
  assert!(read.pages.iter().all(|page| !page.is_continued()));
}

/// **A flush hands out the open page as it is**, and the packet after it
/// begins a fresh one; with nothing held it hands out nothing.
#[test]
fn a_flush_hands_out_the_open_page() {
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  assert!(stream.at_page_start());
  assert!(flush(&mut stream, &mut out));
  assert!(!flush(&mut stream, &mut out));
  push(&mut stream, b"a", 1, Placement::Shared, &mut out);
  assert!(!stream.at_page_start());
  push(&mut stream, b"b", 2, Placement::Shared, &mut out);
  assert!(flush(&mut stream, &mut out));
  assert!(stream.at_page_start());
  assert_eq!(push(&mut stream, b"c", 3, Placement::Shared, &mut out), 0);
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  let on_pages: Vec<usize> = read.pages.iter().map(|page| page.segments.len()).collect();
  assert_eq!(on_pages, [1, 2, 1]);
  assert_eq!(read.pages[1].granule, 2);
  assert!(read.pages[2].is_last() && !read.pages[1].is_last());
}

/// **A page no packet ends on states what it is set to**: no position by
/// default (RFC 3533, section 6), zero once set so — as a mapping whose
/// every header page states zero has a long header's pages state — and no
/// position again once set back, the pages a packet ends on stating its
/// own throughout.
#[test]
fn a_page_no_packet_ends_on_states_what_it_is_set_to() {
  let mut out = Vec::new();
  let mut stream = opened(&mut out);
  let long = noise(2 * BODY_BYTES_MAX + 9, 5);
  stream.set_unended_position(Some(GranulePosition::ZERO));
  push(&mut stream, &long, 0, Placement::Closing, &mut out);
  stream.set_unended_position(None);
  push(&mut stream, &long, 7, Placement::Closing, &mut out);
  finish(&mut stream, &mut out);
  let read = read_back(&out);
  let granules: Vec<u64> = read.pages.iter().map(|page| page.granule).collect();
  assert_eq!(
    granules,
    [0, 0, 0, 0, NO_POSITION, NO_POSITION, 7],
    "{:?}",
    read
      .pages
      .iter()
      .map(|page| page.completed())
      .collect::<Vec<_>>()
  );
}

/// What a property does to a stream.
#[derive(Debug, Clone)]
enum Op {
  /// Lays a packet of `len` bytes, `step` past the last position.
  Push {
    len: usize,
    step: u64,
    placement: Placement,
  },
  /// Hands out the page held.
  Flush,
  /// Offers a packet whose position goes back.
  GoBack,
}

/// Packet lengths, most of them about the bounds a segment and a page
/// set.
fn packet_len() -> impl Strategy<Value = usize> {
  prop_oneof![
    6 => 0usize..=600,
    3 => (0usize..=5, 0usize..=2).prop_map(|(segments, about)| (segments * 255 + about).saturating_sub(1)),
    1 => (0usize..=2, 0usize..=2).prop_map(|(pages, about)| (pages * BODY_BYTES_MAX + about).saturating_sub(1)),
    1 => 60_000usize..=70_000,
    1 => 0usize..=150_000,
  ]
}

fn placement() -> impl Strategy<Value = Placement> {
  prop_oneof![
    6 => Just(Placement::Shared),
    1 => Just(Placement::Closing),
    1 => Just(Placement::Alone),
    1 => Just(Placement::Opening),
    2 => Just(Placement::WithPrevious),
  ]
}

fn op() -> impl Strategy<Value = Op> {
  prop_oneof![
    12 => (packet_len(), prop_oneof![Just(0u64), 1u64..=5000], placement())
      .prop_map(|(len, step, placement)| Op::Push { len, step, placement }),
    1 => Just(Op::Flush),
    1 => Just(Op::GoBack),
  ]
}

/// A packet a property wrote.
struct Written {
  data: Vec<u8>,
  position: u64,
  placement: Placement,
  /// Whether the page before it was flushed.
  after_flush: bool,
}

/// The first of the packets the packet after `written` would join, placed
/// with the one before it: the last packet, and those before it placed
/// so, back to the first not placed so.
fn run_start(written: &[Written]) -> usize {
  (1..written.len())
    .rev()
    .find(|&index| written[index].placement != Placement::WithPrevious)
    .unwrap_or(0)
}

/// The refusal a packet of `len` bytes placed with the one before it —
/// the last of `written` — meets, if any: none is held to join where
/// that one is the stream's first or a flush handed it out, or the
/// packet does not fit a page beside the packets it joins, the first of
/// them reduced to its last lacing value.
fn join_refusal(
  written: &[Written],
  flushed: bool,
  len: usize,
  capacity: usize,
) -> Option<PageRefusal> {
  if written.len() == 1 || flushed {
    return Some(PageRefusal::NoPacketToJoin);
  }
  let start = run_start(written);
  let mut segments = 1;
  let mut bytes = written[start].data.len() % 255;
  for packet in &written[start + 1..] {
    segments += packet.data.len() / 255 + 1;
    bytes += packet.data.len();
  }
  let fits = len / 255 < SEGMENTS_MAX - segments && len <= capacity - bytes;
  let free = SEGMENTS_MAX - segments;
  let most = if free == 0 { 0 } else { (free - 1) * 255 + 254 };
  (!fits).then(|| PageRefusal::JoinTooLarge {
    bytes: len,
    most: most.min(capacity - bytes),
  })
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(if cfg!(miri) { 2 } else { 96 }))]

  /// **Whatever is written reads back as written**: any packets, placed
  /// any way, over any buffer and page target, flushed anywhere, with
  /// refused packets among them — the bytes, the order, and each page's
  /// position, by both readers; and the pages keep every rule of the
  /// module: no packet continued that a page could hold, placements
  /// kept, the target kept, the counts true, the end marked. A packet
  /// placed with the one before it shares a page with that one's end —
  /// and with the packets that one was placed with, back to the first
  /// not placed so, which begins the page — above every other rule;
  /// where it cannot, it is refused by name and nothing is written.
  #[test]
  #[cfg_attr(miri, ignore = "the lengths this draws take Miri hours")]
  fn whatever_is_written_reads_back_as_written(
    first in 0usize..=300,
    ops in prop::collection::vec(op(), 0..40),
    buffer in prop_oneof![Just(255usize), Just(256), Just(1000), Just(4096), Just(65_024), Just(65_025), Just(70_000)],
    target in prop_oneof![Just(usize::MAX), Just(1usize), Just(300), Just(5000)],
  ) {
    let first = first.min(buffer);
    let mut bytes = vec![0; buffer];
    let mut stream = LogicalStream::new(SERIAL, &mut bytes[..])
      .expect("a buffer")
      .with_page_target(target);
    let mut out = Vec::new();
    let mut written = vec![Written {
      data: noise(first, 0),
      position: 0,
      placement: Placement::Alone,
      after_flush: false,
    }];
    push(&mut stream, &written[0].data, 0, Placement::Shared, &mut out);
    let mut last = 0u64;
    let mut flushed = false;
    for (index, op) in ops.into_iter().enumerate() {
      match op {
        Op::Push { len, step, placement } => {
          let at = last + step;
          let data = noise(len, index as u64 + 1);
          if placement == Placement::WithPrevious {
            let capacity = buffer.min(BODY_BYTES_MAX);
            if let Some(refusal) = join_refusal(&written, flushed, len, capacity) {
              let before = out.len();
              prop_assert_eq!(stream.push(&data, position(at), placement).map(|_| ()), Err(refusal));
              prop_assert_eq!(out.len(), before);
              continue;
            }
          }
          last = at;
          push(&mut stream, &data, last, placement, &mut out);
          written.push(Written { data, position: last, placement, after_flush: flushed });
          flushed = false;
        }
        Op::Flush => {
          flush(&mut stream, &mut out);
          flushed = true;
        }
        Op::GoBack => {
          if last > 0 {
            let before = out.len();
            prop_assert_eq!(
              stream.push(b"back", position(last - 1), Placement::Alone).map(|_| ()),
              Err(PageRefusal::PositionWentBack { last: position(last), offered: position(last - 1) })
            );
            prop_assert_eq!(out.len(), before);
          }
        }
      }
    }
    finish(&mut stream, &mut out);

    let read = read_back(&out);
    prop_assert!(read.ended);
    prop_assert_eq!(read.packets.len(), written.len());
    prop_assert_eq!(
      stream.counts(),
      Counts { packets: written.len() as u64, pages: read.pages.len() as u64, bytes: out.len() as u64 }
    );
    let capacity = buffer.min(BODY_BYTES_MAX);
    for page in &read.pages {
      let direct = page.body.len() == BODY_BYTES_MAX && page.completed() == 0;
      prop_assert!(page.body.len() <= capacity || direct, "a page of {} over {}", page.body.len(), capacity);
    }
    for (index, (read_packet, packet)) in read.packets.iter().zip(&written).enumerate() {
      prop_assert_eq!(&read_packet.data, &packet.data, "packet {}", index);
      // A page states the position of the last packet it completes.
      let last_on_page = read
        .packets
        .iter()
        .zip(&written)
        .rfind(|(other, _)| other.last_page == read_packet.last_page)
        .map(|(_, written)| written.position);
      prop_assert_eq!(Some(read_packet.granule), last_on_page, "packet {}", index);
      // The packet after this one is placed with it, above its own
      // placement.
      let joined = written.get(index + 1).is_some_and(|next| next.placement == Placement::WithPrevious);
      // A packet is continued only where a page could not hold it, or
      // where the packet after it joins its end.
      if read_packet.first_page != read_packet.last_page && !joined {
        prop_assert!(read_packet.begins_page, "packet {} continued from a shared page", index);
      }
      match packet.placement {
        Placement::Shared => {}
        Placement::Closing => prop_assert!(read_packet.ends_page || joined, "packet {}", index),
        Placement::Alone => {
          prop_assert!(read_packet.begins_page && (read_packet.ends_page || joined), "packet {}", index);
        }
        Placement::Opening => prop_assert!(read_packet.begins_page, "packet {}", index),
        Placement::WithPrevious => {
          // Every packet it joins ends on its page, and the first of them
          // begins that page or is carried into it.
          let start = run_start(&written[..index]);
          for joined in &read.packets[start..index] {
            prop_assert_eq!(joined.last_page, read_packet.first_page, "packet {}", index);
          }
          prop_assert_eq!(read_packet.first_page, read_packet.last_page, "packet {}", index);
          let first = &read.packets[start];
          prop_assert!(first.first_page != first.last_page || first.begins_page, "packet {}", index);
        }
      }
      if packet.after_flush {
        prop_assert!(read_packet.begins_page, "packet {} after a flush", index);
      }
    }
    // The target: no packet lies after one that brought its page to it,
    // but one placed with the packet before it.
    let joined_pages: Vec<usize> = read
      .packets
      .iter()
      .zip(&written)
      .filter(|(_, packet)| packet.placement == Placement::WithPrevious)
      .map(|(packet, _)| packet.first_page)
      .collect();
    for (number, page) in read.pages.iter().enumerate() {
      if joined_pages.contains(&number) {
        continue;
      }
      let mut body = 0usize;
      for (segment, &value) in page.segments.iter().enumerate() {
        body += usize::from(value);
        if value < 255 && segment + 1 < page.segments.len() {
          prop_assert!(body < target, "a packet after {} bytes, the target {}", body, target);
        }
      }
    }
  }

  /// **Streams interleaved read back each as written**: several logical
  /// streams' pages, in whatever order their packets came, are one
  /// physical stream both readers sort back into each stream's packets,
  /// positions and end.
  #[test]
  #[cfg_attr(miri, ignore = "the lengths this draws take Miri hours")]
  fn streams_interleaved_read_back_each_as_written(
    count in 2usize..=4,
    ops in prop::collection::vec((0usize..4, packet_len(), placement()), 0..40),
    ends in prop::collection::vec(0usize..4, 0..4),
  ) {
    let mut streams: Vec<Stream> = (0..count)
      .map(|index| LogicalStream::new(Serial::new(1000 + index as u32), [0u8; BODY_BYTES_MAX]).expect("a buffer"))
      .collect();
    let mut written: Vec<Vec<(Vec<u8>, u64)>> = vec![Vec::new(); count];
    let mut out = Vec::new();
    // Every stream's first page, before any other page.
    for (index, stream) in streams.iter_mut().enumerate() {
      let data = noise(20 + index, index as u64);
      push(stream, &data, 0, Placement::Shared, &mut out);
      flush(stream, &mut out);
      written[index].push((data, 0));
    }
    for (seed, (index, len, placement)) in ops.into_iter().enumerate() {
      let index = index % count;
      if streams[index].is_ended() {
        continue;
      }
      let at = written[index].len() as u64 * 100;
      let data = noise(len, 100 + seed as u64);
      match streams[index].push(&data, position(at), placement) {
        Ok(pages) => {
          drain(pages, &mut out);
        }
        // Where the packet before it was the first, or it is too long to
        // share a page with the packets it joins.
        Err(PageRefusal::NoPacketToJoin | PageRefusal::JoinTooLarge { .. }) => continue,
        Err(refusal) => panic!("{refusal}"),
      }
      written[index].push((data, at));
      // Some streams end before the others.
      if ends.contains(&index) && written[index].len() == 4 {
        finish(&mut streams[index], &mut out);
      }
    }
    for stream in &mut streams {
      if !stream.is_ended() {
        finish(stream, &mut out);
      }
    }

    let read = support::streams(&support::pages(&out));
    let theirs = read_with_ogg_crate(&out);
    prop_assert_eq!(read.len(), count);
    prop_assert_eq!(theirs.len(), count);
    for (index, stream) in read.iter().enumerate() {
      prop_assert_eq!(stream.serial, 1000 + index as u32);
      prop_assert!(stream.ended);
      prop_assert_eq!(stream.packets.len(), written[index].len());
      prop_assert_eq!(theirs[index].0, stream.serial);
      prop_assert_eq!(theirs[index].1.len(), written[index].len());
      for ((packet, theirs), (data, _)) in stream.packets.iter().zip(&theirs[index].1).zip(&written[index]) {
        prop_assert_eq!(&packet.data, data);
        prop_assert_eq!(&theirs.0, data);
        prop_assert_eq!(theirs.1, packet.granule);
      }
      // A page's position is that of the last packet it completes.
      for (number, page) in stream.pages.iter().enumerate() {
        let last = stream
          .packets
          .iter()
          .zip(&written[index])
          .rfind(|(packet, _)| packet.last_page == number);
        if let Some((_, (_, at))) = last {
          prop_assert_eq!(page.granule, *at);
        }
      }
      prop_assert_eq!(streams[index].counts().bytes, stream.pages.iter().map(|page| page.len() as u64).sum::<u64>());
    }
  }
}
