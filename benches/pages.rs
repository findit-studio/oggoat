//! What the writer costs a byte of payload: the framing over a caller's
//! buffer, and the multiplexer over it.
//!
//! Each size is a packet a codec really hands over: an Opus packet of
//! 20 ms, a frame of video that shares a page, one that fills a third of
//! one, and one of several pages — whose whole pages are the packet's own
//! bytes, summed and never copied. The sink reads each page's header and
//! body and keeps neither, so that what is measured is the writer: the
//! lacing, the copy into the page buffer where there is one, and the
//! checksum, on whatever road this processor has
//! ([`oggoat::crc::Road::taken`], printed first).

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use oggoat::{
  crc,
  mapping::{Packet, opus},
  mux::{Codec, Muxer, Options, Track},
  page::{BODY_BYTES_MAX, GranulePosition, LogicalStream, Placement, Serial},
};

/// The payload a measurement lays, about.
const PAYLOAD_BYTES: usize = 4 << 20;

fn noise(len: usize) -> Vec<u8> {
  let mut state = 0x9E37_79B9_7F4A_7C15u64;
  (0..len)
    .map(|_| {
      state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
      (state >> 56) as u8
    })
    .collect()
}

fn framing(c: &mut Criterion) {
  eprintln!("the road the checksum takes here: {:?}", crc::Road::taken());
  let mut group = c.benchmark_group("framing");
  for len in [160usize, 1400, 20_000, 300_000] {
    let packet = noise(len);
    let packets = PAYLOAD_BYTES / len;
    let mut buffer = vec![0u8; BODY_BYTES_MAX];
    group.throughput(Throughput::Bytes((len * packets) as u64));
    group.bench_with_input(
      BenchmarkId::new("logical_stream", len),
      &packet,
      |b, packet| {
        b.iter(|| {
          let mut stream = LogicalStream::new(Serial::new(1), &mut buffer[..]).expect("a buffer");
          let mut taken = 0usize;
          for index in 0..=packets as u64 {
            // The first packet is a header's, alone on its page.
            let data = if index == 0 {
              &packet[..19]
            } else {
              &packet[..]
            };
            let position = GranulePosition::new(index * 960).expect("a position");
            let mut pages = stream
              .push(data, position, Placement::Shared)
              .expect("a packet");
            while let Some(page) = pages.next() {
              taken += black_box(page.header()).len() + black_box(page.body()).len();
            }
          }
          taken + stream.finish().expect("an end").len()
        })
      },
    );
  }
  group.finish();
}

fn muxer(c: &mut Criterion) {
  let mut head = b"OpusHead\x01\x02".to_vec();
  head.extend_from_slice(&312u16.to_le_bytes());
  head.extend_from_slice(&48_000u32.to_le_bytes());
  head.extend_from_slice(&[0, 0, 0]);
  let mut packet = noise(160);
  // One CELT frame of 20 ms.
  packet[0] = 0xF8;
  let packets = PAYLOAD_BYTES / packet.len();

  let mut group = c.benchmark_group("muxer");
  group.throughput(Throughput::Bytes((packet.len() * packets) as u64));
  group.bench_function("opus_20ms", |b| {
    b.iter(|| {
      let track = Track::new(
        Serial::new(1),
        Codec::Opus(opus::Head::parse(&head).expect("an OpusHead")),
      );
      let mut muxer = Muxer::open(&[track], Options::default()).expect("a table");
      let mut taken = 0usize;
      let mut pages = muxer.headers().expect("header pages");
      while let Some(page) = pages.next() {
        taken += page.len();
      }
      drop(pages);
      for index in 0..packets as i64 {
        let mut pages = muxer
          .write(0, Packet::new(&packet, index * 960 - 312, 960))
          .expect("a packet");
        while let Some(page) = pages.next() {
          taken += black_box(page.header()).len() + black_box(page.body()).len();
        }
      }
      let mut pages = muxer.finish().expect("an end");
      while let Some(page) = pages.next() {
        taken += page.len();
      }
      taken
    })
  });
  group.finish();
}

criterion_group!(benches, framing, muxer);

#[cfg(not(miri))]
criterion_main!(benches);

// Miri runs every target as a test, and a benchmark measures nothing there.
#[cfg(miri)]
fn main() {}
