//! The page checksum: a 32-bit CRC over a page's header, its checksum
//! field read as zero, and its body.
//!
//! The generator polynomial is `0x04C11DB7`, the bits taken most
//! significant first, from a register of zero, the remainder written as it
//! is: no reflection, no initial value, no final inversion (RFC 3533,
//! section 6, field 7; libogg's `ogg_page_checksum_set`). Its check value —
//! the checksum of the nine bytes `123456789` — is `0x89A1897F`.
//!
//! # The roads
//!
//! | road | where | how |
//! |---|---|---|
//! | [`scalar`] | every target | eight tables, eight bytes a step |
//! | carry-less multiply, x86 and x86-64 | PCLMULQDQ and SSSE3 | four 128-bit lanes folded 64 bytes a step |
//! | carry-less multiply, AArch64 | PMULL (`aes`), little-endian | the same folding |
//!
//! [`update`] takes the carry-less road where the processor has it and the
//! run is long enough to pay for it (`FOLD_BYTES_MIN`), and the scalar
//! road otherwise. With `std` the processor is asked at run time; without
//! it, only a feature the build itself enables is used. Under Miri the
//! scalar road is the only one: the interpreter does not model every
//! instruction the others use.
//!
//! Each road answers the same register for the same bytes — the law
//! `every_road_answers_the_scalar_checksum` holds it over every length up
//! to several folds and every alignment of the run in memory — and the
//! benchmark `crc` measures what the carry-less road gains. One asking
//! of the processor ([`Road::taken`]) both names the road and chooses
//! it, and a test build counts the runs folded: where the processor has
//! the multiply, the laws hold that [`update`] folded the runs they
//! compared, so that a fold passed over fails them rather than leaving
//! them to hold of the tables alone.
//!
//! # The folding
//!
//! A run of bytes is a polynomial over GF(2), its first byte the highest
//! terms. Folding moves a 128-bit lane `A = hi·x⁶⁴ + lo` forward over `D`
//! bits without reducing it: `A·x^D ≡ hi·(x^(D+64) mod P) + lo·(x^D mod P)`
//! (mod `P`), two carry-less multiplies of 64 bits by 32, each product
//! within 128 bits. Four lanes are folded over 512 bits a step, joined
//! into one over 384, 256 and 128, and the last whole 16-byte blocks
//! folded in one at a time. What is left is 16 bytes congruent to
//! everything folded, and the checksum of those 16 bytes and of the run's
//! tail, taken on the scalar road, is the checksum of the run. The
//! register a run starts from enters as the scalar road has it: added to
//! the run's first four bytes. Every constant is computed at compile time
//! from the polynomial (`x_pow_mod`).
//!
//! # The `unsafe` here
//!
//! This module holds the crate's only `unsafe`: the call of a function
//! compiled for a processor feature, made after that feature is found, and
//! the unaligned load and store of 16 bytes through a pointer to an array
//! of exactly 16.

/// The generator polynomial, less its leading term `x³²`.
pub(crate) const POLYNOMIAL: u32 = 0x04C1_1DB7;

/// The shortest run the carry-less road is taken for: four lanes of 16
/// bytes. Below it the scalar road is at least as fast, and the folding
/// has nothing to fold.
pub(crate) const FOLD_BYTES_MIN: usize = 64;

/// The scalar road's tables: `TABLES[k][b]` is the register after the byte
/// `b` and `k` bytes of zeros.
static TABLES: [[u32; 256]; 8] = tables();

const fn tables() -> [[u32; 256]; 8] {
  let mut tables = [[0u32; 256]; 8];
  let mut byte = 0;
  while byte < 256 {
    let mut register = (byte as u32) << 24;
    let mut bit = 0;
    while bit < 8 {
      register = if register & 0x8000_0000 != 0 {
        (register << 1) ^ POLYNOMIAL
      } else {
        register << 1
      };
      bit += 1;
    }
    tables[0][byte] = register;
    byte += 1;
  }
  let mut table = 1;
  while table < 8 {
    let mut byte = 0;
    while byte < 256 {
      let before = tables[table - 1][byte];
      tables[table][byte] = (before << 8) ^ tables[0][(before >> 24) as usize];
      byte += 1;
    }
    table += 1;
  }
  tables
}

/// `xⁿ mod P`, the constant a fold over `n` bits multiplies by.
const fn x_pow_mod(n: u32) -> u64 {
  let mut register: u32 = 1;
  let mut step = 0;
  while step < n {
    register = if register & 0x8000_0000 != 0 {
      (register << 1) ^ POLYNOMIAL
    } else {
      register << 1
    };
    step += 1;
  }
  register as u64
}

/// The two constants of a fold over `bits`: for the lane's high half and
/// for its low half.
// Only the carry-less roads read them, and not every target has one.
#[allow(dead_code)]
const fn fold_constants(bits: u32) -> (u64, u64) {
  (x_pow_mod(bits + 64), x_pow_mod(bits))
}

#[allow(dead_code)]
const FOLD_512: (u64, u64) = fold_constants(512);
#[allow(dead_code)]
const FOLD_384: (u64, u64) = fold_constants(384);
#[allow(dead_code)]
const FOLD_256: (u64, u64) = fold_constants(256);
#[allow(dead_code)]
const FOLD_128: (u64, u64) = fold_constants(128);

/// The checksum register after `bytes`, from the register `crc`, on the
/// scalar road: the reference every other road is held to.
///
/// A page's checksum is the register after its header and body, from
/// zero.
pub fn scalar(mut crc: u32, bytes: &[u8]) -> u32 {
  let (steps, rest) = bytes.as_chunks::<8>();
  for step in steps {
    let high = crc ^ u32::from_be_bytes([step[0], step[1], step[2], step[3]]);
    let low = u32::from_be_bytes([step[4], step[5], step[6], step[7]]);
    crc = TABLES[7][(high >> 24) as usize]
      ^ TABLES[6][(high >> 16) as usize & 0xFF]
      ^ TABLES[5][(high >> 8) as usize & 0xFF]
      ^ TABLES[4][high as usize & 0xFF]
      ^ TABLES[3][(low >> 24) as usize]
      ^ TABLES[2][(low >> 16) as usize & 0xFF]
      ^ TABLES[1][(low >> 8) as usize & 0xFF]
      ^ TABLES[0][low as usize & 0xFF];
  }
  for &byte in rest {
    crc = (crc << 8) ^ TABLES[0][((crc >> 24) as u8 ^ byte) as usize];
  }
  crc
}

/// The checksum register after `bytes`, from the register `crc`, on the
/// fastest road this processor has (see [the module](self)).
///
/// Runs join: `update(update(0, a), b)` is the register after `a` and then
/// `b`, which is how a page's header and body are summed where they lie.
#[inline]
pub fn update(crc: u32, bytes: &[u8]) -> u32 {
  if bytes.len() >= FOLD_BYTES_MIN
    && let Some(folded) = folded(crc, bytes)
  {
    return folded;
  }
  scalar(crc, bytes)
}

/// Which road [`update`] takes for a run long enough to fold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Road {
  /// The tables.
  Scalar,
  /// PCLMULQDQ, on x86 and x86-64.
  Pclmulqdq,
  /// PMULL, on AArch64.
  Pmull,
}

impl Road {
  /// The road [`update`] takes on this processor for a run of
  /// `FOLD_BYTES_MIN` bytes or more.
  pub fn taken() -> Self {
    #[cfg(all(any(target_arch = "x86", target_arch = "x86_64"), not(miri)))]
    if x86::found() {
      return Self::Pclmulqdq;
    }
    #[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
    if aarch64::found() {
      return Self::Pmull;
    }
    Self::Scalar
  }
}

/// The runs folded since the program began, by every thread: the
/// dispatch's own trace, which only a fold adds to. The laws read it to
/// hold that [`update`] takes the road [`Road::taken`] names — so that a
/// fold compiled in and found, but passed over, fails them.
#[cfg(test)]
static FOLDS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// The register after `bytes` by carry-less folding, on the road
/// [`Road::taken`] names — the one asking of the processor, so that the
/// road named is the road run — or `None` where that is the scalar road.
/// `bytes` holds `FOLD_BYTES_MIN` or more.
#[inline]
#[allow(unreachable_code, unused_variables, unsafe_code)]
fn folded(crc: u32, bytes: &[u8]) -> Option<u32> {
  let lane = match Road::taken() {
    // SAFETY: the road is taken where `x86::found` answered that this
    // processor has PCLMULQDQ, SSSE3 and SSE2, the features `fold` is
    // compiled for.
    #[cfg(all(any(target_arch = "x86", target_arch = "x86_64"), not(miri)))]
    Road::Pclmulqdq => unsafe { x86::fold(crc, bytes) },
    // SAFETY: the road is taken where `aarch64::found` answered that this
    // processor has NEON and PMULL (`aes`), the features `fold` is
    // compiled for.
    #[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
    Road::Pmull => unsafe { aarch64::fold(crc, bytes) },
    _ => return None,
  };
  #[cfg(test)]
  FOLDS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
  #[cfg(test)]
  let lane = marked(lane, bytes);
  Some(finish(lane, bytes))
}

/// The run a law has marked, by where it lies: its fold's lane is spoiled
/// by a bit, so that the law sees what `update` answers is what the fold
/// left — not a scalar sum taken beside it. A run is told apart by its
/// address, which no other thread's live run shares, so a law marking its
/// own touches no other.
#[cfg(test)]
static MARKED: core::sync::atomic::AtomicPtr<u8> =
  core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// `lane`, with its first bit turned where `bytes` is the marked run.
#[cfg(test)]
#[allow(dead_code)]
fn marked(mut lane: [u8; 16], bytes: &[u8]) -> [u8; 16] {
  if core::ptr::eq(
    MARKED.load(core::sync::atomic::Ordering::Relaxed),
    bytes.as_ptr(),
  ) {
    lane[0] ^= 1;
  }
  lane
}

/// The register after a folded run: the 16 bytes the folding left, which
/// stand for every whole 16-byte block of `bytes`, and then the tail past
/// those blocks, both on the scalar road.
#[inline]
#[allow(dead_code)]
fn finish(lane: [u8; 16], bytes: &[u8]) -> u32 {
  let tail = &bytes[bytes.len() & !15..];
  scalar(scalar(0, &lane), tail)
}

/// Carry-less folding by PCLMULQDQ.
#[cfg(all(any(target_arch = "x86", target_arch = "x86_64"), not(miri)))]
#[allow(unsafe_code)]
mod x86 {
  #[cfg(target_arch = "x86")]
  use core::arch::x86::*;
  #[cfg(target_arch = "x86_64")]
  use core::arch::x86_64::*;

  use super::{FOLD_128, FOLD_256, FOLD_384, FOLD_512};

  /// Whether this processor has what [`fold`] is compiled for.
  #[inline]
  pub(super) fn found() -> bool {
    #[cfg(feature = "std")]
    {
      std::is_x86_feature_detected!("pclmulqdq")
        && std::is_x86_feature_detected!("ssse3")
        && std::is_x86_feature_detected!("sse2")
    }
    #[cfg(not(feature = "std"))]
    {
      cfg!(all(
        target_feature = "pclmulqdq",
        target_feature = "ssse3",
        target_feature = "sse2"
      ))
    }
  }

  /// A fold's two constants in one register: the high half's above the
  /// low half's.
  #[inline]
  #[target_feature(enable = "sse2")]
  fn constants((high, low): (u64, u64)) -> __m128i {
    _mm_set_epi64x(high as i64, low as i64)
  }

  /// 16 bytes of the run as a lane: the first byte the highest terms.
  #[inline]
  #[target_feature(enable = "sse2,ssse3")]
  fn load(block: &[u8; 16]) -> __m128i {
    let reversed = _mm_set_epi8(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
    // SAFETY: `block` is 16 readable bytes, and the load is unaligned.
    let bytes = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
    _mm_shuffle_epi8(bytes, reversed)
  }

  /// `lane` moved forward over a fold's distance.
  #[inline]
  #[target_feature(enable = "sse2,pclmulqdq")]
  fn forward(lane: __m128i, by: __m128i) -> __m128i {
    _mm_xor_si128(
      _mm_clmulepi64_si128(lane, by, 0x11),
      _mm_clmulepi64_si128(lane, by, 0x00),
    )
  }

  /// The 16 bytes congruent to every whole 16-byte block of `bytes`, the
  /// register `crc` before them. `bytes` holds 64 or more.
  #[target_feature(enable = "sse2,ssse3,pclmulqdq")]
  pub(super) fn fold(crc: u32, bytes: &[u8]) -> [u8; 16] {
    let (blocks, _) = bytes.as_chunks::<16>();
    let (first, mut rest) = blocks.split_at(4);
    // The register enters above the run's first four bytes.
    let mut lanes = [
      _mm_xor_si128(load(&first[0]), _mm_set_epi32(crc as i32, 0, 0, 0)),
      load(&first[1]),
      load(&first[2]),
      load(&first[3]),
    ];
    let by = constants(FOLD_512);
    while let Some((step, after)) = rest.split_first_chunk::<4>() {
      lanes[0] = _mm_xor_si128(forward(lanes[0], by), load(&step[0]));
      lanes[1] = _mm_xor_si128(forward(lanes[1], by), load(&step[1]));
      lanes[2] = _mm_xor_si128(forward(lanes[2], by), load(&step[2]));
      lanes[3] = _mm_xor_si128(forward(lanes[3], by), load(&step[3]));
      rest = after;
    }
    let mut lane = _mm_xor_si128(
      _mm_xor_si128(
        forward(lanes[0], constants(FOLD_384)),
        forward(lanes[1], constants(FOLD_256)),
      ),
      _mm_xor_si128(forward(lanes[2], constants(FOLD_128)), lanes[3]),
    );
    let by = constants(FOLD_128);
    for block in rest {
      lane = _mm_xor_si128(forward(lane, by), load(block));
    }
    let reversed = _mm_set_epi8(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
    let mut out = [0u8; 16];
    // SAFETY: `out` is 16 writable bytes, and the store is unaligned.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), _mm_shuffle_epi8(lane, reversed)) };
    out
  }
}

/// Carry-less folding by PMULL.
#[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
#[allow(unsafe_code)]
mod aarch64 {
  use core::arch::aarch64::*;

  use super::{FOLD_128, FOLD_256, FOLD_384, FOLD_512};

  /// Whether this processor has what [`fold`] is compiled for.
  #[inline]
  pub(super) fn found() -> bool {
    #[cfg(feature = "std")]
    {
      std::arch::is_aarch64_feature_detected!("aes")
        && std::arch::is_aarch64_feature_detected!("neon")
    }
    #[cfg(not(feature = "std"))]
    {
      cfg!(all(target_feature = "aes", target_feature = "neon"))
    }
  }

  /// A fold's two constants in one register: the high half's above the
  /// low half's.
  #[inline]
  #[target_feature(enable = "neon")]
  fn constants((high, low): (u64, u64)) -> poly64x2_t {
    vreinterpretq_p64_u64(vcombine_u64(vcreate_u64(low), vcreate_u64(high)))
  }

  /// 16 bytes end for end: each half's bytes reversed, and the halves
  /// exchanged.
  #[inline]
  #[target_feature(enable = "neon")]
  fn reversed(bytes: uint8x16_t) -> uint8x16_t {
    let halves = vrev64q_u8(bytes);
    vextq_u8::<8>(halves, halves)
  }

  /// 16 bytes of the run as a lane: the first byte the highest terms.
  #[inline]
  #[target_feature(enable = "neon")]
  fn load(block: &[u8; 16]) -> uint8x16_t {
    // SAFETY: `block` is 16 readable bytes, and the load is unaligned.
    reversed(unsafe { vld1q_u8(block.as_ptr()) })
  }

  /// `lane` moved forward over a fold's distance. The lane stays in its
  /// vector register: both multiplies read their halves from it where
  /// they lie.
  #[inline]
  #[target_feature(enable = "neon,aes")]
  fn forward(lane: uint8x16_t, by: poly64x2_t) -> uint8x16_t {
    let lane = vreinterpretq_p64_u8(lane);
    let high = vmull_high_p64(lane, by);
    let low = vmull_p64(vgetq_lane_p64::<0>(lane), vgetq_lane_p64::<0>(by));
    veorq_u8(vreinterpretq_u8_p128(high), vreinterpretq_u8_p128(low))
  }

  /// The 16 bytes congruent to every whole 16-byte block of `bytes`, the
  /// register `crc` before them. `bytes` holds 64 or more.
  #[target_feature(enable = "neon,aes")]
  pub(super) fn fold(crc: u32, bytes: &[u8]) -> [u8; 16] {
    let (blocks, _) = bytes.as_chunks::<16>();
    let (first, mut rest) = blocks.split_at(4);
    // The register enters above the run's first four bytes: the lane's
    // highest 32 terms.
    let register = vreinterpretq_u8_u32(vsetq_lane_u32::<3>(crc, vdupq_n_u32(0)));
    let mut lanes = [
      veorq_u8(load(&first[0]), register),
      load(&first[1]),
      load(&first[2]),
      load(&first[3]),
    ];
    let by = constants(FOLD_512);
    while let Some((step, after)) = rest.split_first_chunk::<4>() {
      lanes[0] = veorq_u8(forward(lanes[0], by), load(&step[0]));
      lanes[1] = veorq_u8(forward(lanes[1], by), load(&step[1]));
      lanes[2] = veorq_u8(forward(lanes[2], by), load(&step[2]));
      lanes[3] = veorq_u8(forward(lanes[3], by), load(&step[3]));
      rest = after;
    }
    let mut lane = veorq_u8(
      veorq_u8(
        forward(lanes[0], constants(FOLD_384)),
        forward(lanes[1], constants(FOLD_256)),
      ),
      veorq_u8(forward(lanes[2], constants(FOLD_128)), lanes[3]),
    );
    let by = constants(FOLD_128);
    for block in rest {
      lane = veorq_u8(forward(lane, by), load(block));
    }
    let mut out = [0u8; 16];
    // SAFETY: `out` is 16 writable bytes, and the store is unaligned.
    unsafe { vst1q_u8(out.as_mut_ptr(), reversed(lane)) };
    out
  }
}

#[cfg(test)]
mod tests {
  use std::{vec, vec::Vec};

  use super::*;

  /// The register after `bytes`, a bit at a time: the definition, which
  /// the tables are held to.
  fn bitwise(mut crc: u32, bytes: &[u8]) -> u32 {
    for &byte in bytes {
      crc ^= u32::from(byte) << 24;
      for _ in 0..8 {
        crc = if crc & 0x8000_0000 != 0 {
          (crc << 1) ^ POLYNOMIAL
        } else {
          crc << 1
        };
      }
    }
    crc
  }

  /// Bytes no polynomial arithmetic favours: a multiplicative congruential
  /// stream, the same on every run.
  fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
      .map(|_| {
        state = state
          .wrapping_mul(6_364_136_223_846_793_005)
          .wrapping_add(1_442_695_040_888_963_407);
        (state >> 56) as u8
      })
      .collect()
  }

  /// **The checksum is the one RFC 3533 names**: the polynomial
  /// `0x04C11DB7`, most significant bit first, from zero, the remainder as
  /// it is — `0x89A1897F` over `123456789`, and zero over nothing.
  #[test]
  fn the_check_value_is_the_unreflected_polynomials() {
    assert_eq!(scalar(0, b"123456789"), 0x89A1_897F);
    assert_eq!(update(0, b"123456789"), 0x89A1_897F);
    assert_eq!(scalar(0, b""), 0);
    assert_eq!(update(0x1234_5678, b""), 0x1234_5678);
  }

  /// **The tables answer the definition**: every length up to several
  /// steps of eight, from zero and from a register of no particular
  /// value.
  #[test]
  fn the_tables_answer_the_definition() {
    // Miri interprets the definition a bit at a time: there, four steps
    // of eight and their remainders.
    let bytes = noise(if cfg!(miri) { 40 } else { 300 }, 1);
    for len in 0..bytes.len() {
      for crc in [0, 0xFFFF_FFFF, 0x89A1_897F] {
        assert_eq!(
          scalar(crc, &bytes[..len]),
          bitwise(crc, &bytes[..len]),
          "{len}"
        );
      }
    }
  }

  /// **Every road answers the scalar checksum**: every length from
  /// nothing up past several folds of 64 bytes and a page's largest, at
  /// every alignment of the run in memory, from zero and from a register
  /// of no particular value. On a processor with no carry-less multiply,
  /// and under Miri, the roads are one, and the law holds of it — which
  /// is why Miri is given two alignments and the lengths about the first
  /// fold alone: there is no second road there for the rest to tell apart.
  #[test]
  fn every_road_answers_the_scalar_checksum() {
    let (lens, aligns) = if cfg!(miri) { (80, 2) } else { (1100, 16) };
    let bytes = noise(lens + 16, 2);
    let before = folds();
    for align in 0..aligns {
      for len in 0..=lens {
        let run = &bytes[align..align + len];
        for crc in [0, 0xDEAD_BEEF] {
          assert_eq!(
            update(crc, run),
            scalar(crc, run),
            "length {len} at {align}"
          );
        }
      }
    }
    if !cfg!(miri) {
      let bytes = noise(65_307 + 16, 3);
      for align in 0..16 {
        for len in [4096, 65_024, 65_025, 65_052, 65_307] {
          let run = &bytes[align..align + len];
          assert_eq!(update(0, run), scalar(0, run), "length {len} at {align}");
        }
      }
    }
    // The runs compared were folded, where the processor folds: each of
    // `FOLD_BYTES_MIN` bytes or more, twice an alignment.
    let long = 2 * aligns * (lens + 1 - FOLD_BYTES_MIN.min(lens + 1));
    held_folded(before, long);
  }

  /// The runs folded so far, by every thread.
  fn folds() -> usize {
    FOLDS.load(core::sync::atomic::Ordering::Relaxed)
  }

  /// That `update` folded `runs` runs at least since the trace read
  /// `before`, where this processor folds; and that nothing has folded,
  /// where it does not. Other threads only add to the trace.
  fn held_folded(before: usize, runs: usize) {
    if the_processors_road() == Road::Scalar {
      assert_eq!(folds(), 0, "a fold where the processor has none");
    } else {
      assert!(
        folds() - before >= runs,
        "{} runs folded of {runs}: the road named is {:?}, and update did not take it",
        folds() - before,
        Road::taken()
      );
    }
  }

  /// **`update` takes the fold where the processor has the multiply**: a
  /// run of `FOLD_BYTES_MIN` bytes or more is folded — the dispatch's
  /// trace grows — and answers the scalar checksum; a shorter one takes
  /// the tables. On a processor without the multiply, and under Miri,
  /// nothing folds.
  #[test]
  fn update_takes_the_fold_where_the_processor_has_it() {
    let bytes = noise(FOLD_BYTES_MIN + 37, 6);
    for len in [FOLD_BYTES_MIN, FOLD_BYTES_MIN + 37] {
      let before = folds();
      assert_eq!(update(7, &bytes[..len]), scalar(7, &bytes[..len]));
      held_folded(before, 1);
    }
    if the_processors_road() == Road::Scalar {
      update(0, &bytes[..FOLD_BYTES_MIN - 1]);
      assert_eq!(folds(), 0);
    }
  }

  /// **What `update` answers is what the fold left**: a run whose fold is
  /// spoiled by one bit is answered wrong, where the processor folds — so
  /// a fold run and then passed over for the tables fails this law, which
  /// the laws of agreement cannot see. A CRC tells every one-bit change,
  /// so the spoiled answer differs. Where nothing folds, nothing is
  /// spoiled.
  #[test]
  fn what_update_answers_is_what_the_fold_left() {
    use core::sync::atomic::Ordering::Relaxed;
    let run = noise(3 * FOLD_BYTES_MIN + 5, 7);
    let honest = scalar(0, &run);
    MARKED.store(run.as_ptr().cast_mut(), Relaxed);
    let answered = update(0, &run);
    MARKED.store(core::ptr::null_mut(), Relaxed);
    if the_processors_road() == Road::Scalar {
      assert_eq!(answered, honest);
    } else {
      assert_ne!(answered, honest, "the fold's lane was not the one answered");
    }
    assert_eq!(update(0, &run), honest);
  }

  /// **Every road answers the definition at every length a page has**:
  /// from nothing to a page's most — 65 307 bytes, its header and its
  /// body — at every alignment of the run in memory. The definition is
  /// carried a byte at a time from each length to the next, so the law
  /// costs the roads' own summing and nothing else: two thousand million
  /// bytes an alignment, which a build without optimisation, and Miri,
  /// are spared. CI runs it with `--release` on each processor it has
  /// (`.github/workflows/ci.yml`: `bench`, `i686`).
  #[test]
  #[cfg_attr(
    any(miri, debug_assertions),
    ignore = "sums two thousand million bytes an alignment: run with `--release`"
  )]
  fn every_road_answers_the_definition_at_every_length_of_a_page() {
    const PAGE: usize = 65_307;
    let bytes = noise(PAGE + 15, 5);
    for align in 0..16 {
      let run = &bytes[align..align + PAGE];
      let mut expected = 0;
      for len in 0..=PAGE {
        assert_eq!(update(0, &run[..len]), expected, "length {len} at {align}");
        // The tables' road too, which the fold's does not take: at two
        // alignments, since it reads a byte at a time.
        if align < 2 {
          assert_eq!(scalar(0, &run[..len]), expected, "length {len} at {align}");
        }
        if len < PAGE {
          expected = bitwise(expected, &run[len..=len]);
        }
      }
    }
  }

  /// **Runs join on every road**: the register after two runs is the
  /// register after their bytes in one, wherever the cut falls — the way a
  /// page's header and body are summed.
  #[test]
  fn runs_join_wherever_they_are_cut() {
    let len = if cfg!(miri) { 80 } else { 700 };
    let bytes = noise(len, 4);
    let whole = scalar(0, &bytes);
    for cut in 0..=len {
      let (head, tail) = bytes.split_at(cut);
      assert_eq!(update(update(0, head), tail), whole, "cut at {cut}");
    }
  }

  /// **The folding's constants are powers of `x` modulo the polynomial**:
  /// `x³²` reduces to the polynomial's low terms, and a power below 32 is
  /// itself.
  #[test]
  fn the_fold_constants_are_powers_of_x() {
    assert_eq!(x_pow_mod(0), 1);
    assert_eq!(x_pow_mod(31), 0x8000_0000);
    assert_eq!(x_pow_mod(32), u64::from(POLYNOMIAL));
    // xⁿ mod P is the register after a one and n − 32 bits of zeros, which
    // the definition computes a byte at a time.
    for bytes in 0..40usize {
      let mut run = vec![0u8; bytes + 4];
      run[3] = 1;
      let expected = bitwise(0, &run);
      assert_eq!(
        x_pow_mod(32 + 8 * bytes as u32),
        u64::from(expected),
        "{bytes}"
      );
    }
  }

  /// **The road taken is the fold, wherever the processor has the
  /// multiply**: asked of the processor here, apart from the module's own
  /// asking, so that a fold compiled out, or never found, fails this law —
  /// and does not leave the law of the roads to hold of the tables alone.
  #[test]
  fn the_road_taken_is_the_fold_where_the_processor_has_it() {
    assert_eq!(Road::taken(), the_processors_road());
  }

  /// The road this processor has: asked at run time with `std`, and of
  /// the build's target features without, as the module itself must.
  #[allow(unreachable_code)]
  fn the_processors_road() -> Road {
    // Miri interprets no vendor intrinsic.
    if cfg!(miri) {
      return Road::Scalar;
    }
    #[cfg(all(feature = "std", any(target_arch = "x86", target_arch = "x86_64")))]
    return if std::is_x86_feature_detected!("pclmulqdq") && std::is_x86_feature_detected!("ssse3") {
      Road::Pclmulqdq
    } else {
      Road::Scalar
    };
    #[cfg(all(feature = "std", target_arch = "aarch64", target_endian = "little"))]
    return if std::arch::is_aarch64_feature_detected!("aes") {
      Road::Pmull
    } else {
      Road::Scalar
    };
    if cfg!(all(
      any(target_arch = "x86", target_arch = "x86_64"),
      target_feature = "pclmulqdq",
      target_feature = "ssse3"
    )) {
      Road::Pclmulqdq
    } else if cfg!(all(
      target_arch = "aarch64",
      target_endian = "little",
      target_feature = "aes",
      target_feature = "neon"
    )) {
      Road::Pmull
    } else {
      Road::Scalar
    }
  }
}
