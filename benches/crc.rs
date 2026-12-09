//! What the carry-less road of the page checksum gains over the tables.
//!
//! Each size is a run a page really sums: a header of 27 bytes and a few
//! lacing values, a header of 255 of them, a page of a typical audio body,
//! and the largest page there is. `update` takes whatever road this
//! processor has ([`oggoat::crc::Road::taken`], printed first); `scalar`
//! is the tables on every processor.

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use oggoat::crc;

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

fn checksum(c: &mut Criterion) {
  eprintln!("the road `update` takes here: {:?}", crc::Road::taken());
  let mut group = c.benchmark_group("crc");
  for len in [28usize, 63, 64, 282, 1024, 4096, 65_025, 65_307] {
    let bytes = noise(len);
    group.throughput(Throughput::Bytes(len as u64));
    group.bench_with_input(BenchmarkId::new("scalar", len), &bytes, |b, bytes| {
      b.iter(|| crc::scalar(black_box(0), black_box(bytes)))
    });
    group.bench_with_input(BenchmarkId::new("update", len), &bytes, |b, bytes| {
      b.iter(|| crc::update(black_box(0), black_box(bytes)))
    });
  }
  group.finish();
}

criterion_group!(benches, checksum);

#[cfg(not(miri))]
criterion_main!(benches);

// Miri runs every target as a test, and a benchmark measures nothing there.
#[cfg(miri)]
fn main() {}
