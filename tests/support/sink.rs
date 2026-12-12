//! A sink that seeks, keeps what it takes, and fails where a law tells it
//! to: the sinks of the laws on a finish that fails after its last page.
//! It takes a write into the bytes it holds as a law tells it to, as well:
//! whole, or a few bytes at a time ([`Faulty::trickling`]), or after the
//! write is interrupted ([`Faulty::interrupting`]).

use std::io::{self, Seek, SeekFrom, Write};

/// Where a [`Faulty`] sink fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
  /// Nowhere.
  Never,
  /// Into the bytes it holds. Of the writes there, counted from 0, the
  /// one numbered `write` takes `takes` bytes of those it is handed — and
  /// is refused, of none — and every later one is refused. The writer's
  /// patches are those writes: a patch's first byte, then its other 78,
  /// each taken whole by a sink that does not trickle where it is taken
  /// at all — so the first patch is writes 0 and 1, and the second writes
  /// 2 and 3.
  Inside {
    /// The write that fails, counted from 0.
    write: u8,
    /// The bytes of it taken before it fails.
    takes: u8,
  },
  /// Into the bytes it holds: of the writes there, counted from 0, the
  /// one numbered `write` takes no byte and says so (`Ok(0)`), and every
  /// later one is refused.
  Stalls {
    /// The write that takes no byte, counted from 0.
    write: u8,
  },
  /// At each flush.
  Flush,
  /// At a seek to its end from its start: the writer's seek back to the
  /// stream's end, after the patches.
  SeekEnd,
}

/// A sink that seeks and keeps its bytes, in a buffer of the room given
/// at its making, so that a write within that room asks no memory, and a
/// write past it panics: a writer that writes without end fails a law,
/// and does not hang it. It is small — its faults counted in bytes — so
/// that an error that holds it is no larger than a `Result` is let be.
/// One that appends writes at its end wherever it was sent, as a file
/// opened to append does. Its errors are of a kind alone, which asks no
/// memory either.
#[derive(Debug)]
pub struct Faulty {
  bytes: Vec<u8>,
  at: usize,
  appends: bool,
  fault: Fault,
  /// The most bytes a write into the bytes it holds takes, or 0 of no
  /// bound.
  at_most: u8,
  interrupts: bool,
  inside: u8,
  interrupted: bool,
}

impl Faulty {
  /// A sink of `room` bytes, failing at `fault`.
  pub fn new(room: usize, fault: Fault) -> Self {
    Self {
      bytes: Vec::with_capacity(room),
      at: 0,
      appends: false,
      fault,
      at_most: 0,
      interrupts: false,
      inside: 0,
      interrupted: false,
    }
  }

  /// A sink of `room` bytes that writes at its end, failing at `fault`.
  pub fn appending(room: usize, fault: Fault) -> Self {
    Self {
      appends: true,
      ..Self::new(room, fault)
    }
  }

  /// The same sink, each write into the bytes it holds taking at most
  /// `at_most` of those it is handed, as `Write::write` may: a write cut
  /// short, which the writer makes again for the rest.
  pub fn trickling(self, at_most: u8) -> Self {
    assert_ne!(at_most, 0, "a write that takes a byte");
    Self { at_most, ..self }
  }

  /// The same sink, each write into the bytes it holds interrupted
  /// ([`io::ErrorKind::Interrupted`]) before it is taken or refused, when
  /// it is made again. An interrupted write is not counted among those of
  /// a [`Fault`].
  pub fn interrupting(self) -> Self {
    Self {
      interrupts: true,
      ..self
    }
  }

  /// The bytes it holds.
  pub fn bytes(&self) -> &[u8] {
    &self.bytes
  }
}

impl Write for Faulty {
  fn write(&mut self, mut bytes: &[u8]) -> io::Result<usize> {
    if self.appends {
      self.at = self.bytes.len();
    }
    if self.at < self.bytes.len() {
      if self.interrupts && !self.interrupted {
        self.interrupted = true;
        return Err(io::ErrorKind::Interrupted.into());
      }
      self.interrupted = false;
      let this = self.inside;
      self.inside = self.inside.saturating_add(1);
      match self.fault {
        Fault::Inside { write, takes } if this > write || (this == write && takes == 0) => {
          return Err(io::ErrorKind::Other.into());
        }
        Fault::Inside { write, takes } if this == write => {
          bytes = &bytes[..usize::from(takes).min(bytes.len())];
        }
        Fault::Stalls { write } if this > write => return Err(io::ErrorKind::Other.into()),
        Fault::Stalls { write } if this == write => return Ok(0),
        _ => {}
      }
      if self.at_most != 0 {
        bytes = &bytes[..usize::from(self.at_most).min(bytes.len())];
      }
    }
    assert!(self.at <= self.bytes.len(), "a write past the sink's end");
    let within = (self.bytes.len() - self.at).min(bytes.len());
    self.bytes[self.at..self.at + within].copy_from_slice(&bytes[..within]);
    assert!(
      self.bytes.len() + bytes.len() - within <= self.bytes.capacity(),
      "a write past the sink's room"
    );
    self.bytes.extend_from_slice(&bytes[within..]);
    self.at += bytes.len();
    Ok(bytes.len())
  }

  fn flush(&mut self) -> io::Result<()> {
    if self.fault == Fault::Flush {
      return Err(io::ErrorKind::Other.into());
    }
    Ok(())
  }
}

impl Seek for Faulty {
  fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
    if self.fault == Fault::SeekEnd && to == SeekFrom::Start(self.bytes.len() as u64) {
      return Err(io::ErrorKind::Other.into());
    }
    let at = match to {
      SeekFrom::Start(at) => Some(at),
      SeekFrom::Current(by) => (self.at as u64).checked_add_signed(by),
      SeekFrom::End(by) => (self.bytes.len() as u64).checked_add_signed(by),
    };
    self.at = at
      .and_then(|at| usize::try_from(at).ok())
      .ok_or(io::ErrorKind::InvalidInput)?;
    Ok(self.at as u64)
  }
}
