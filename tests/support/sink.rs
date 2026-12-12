//! A sink that seeks, keeps what it takes, and fails where a law tells it
//! to: the sinks of the laws on a finish that fails after its last page.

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
  /// each taken whole by this sink where it is taken at all — so the
  /// first patch is writes 0 and 1, and the second writes 2 and 3.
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
  /// Into the bytes it holds: each write there is interrupted
  /// ([`io::ErrorKind::Interrupted`]) before it is taken, when it is made
  /// again.
  Interrupts,
  /// At each flush.
  Flush,
  /// At a seek to its end from its start: the writer's seek back to the
  /// stream's end, after the patches.
  SeekEnd,
}

/// A sink that seeks and keeps its bytes, in a buffer of the room given
/// at its making, so that a write within that room asks no memory. It is
/// small — its faults counted in bytes — so that an error that holds it
/// is no larger than a `Result` is let be. One
/// that appends writes at its end wherever it was sent, as a file opened
/// to append does. Its errors are of a kind alone, which asks no memory
/// either.
#[derive(Debug)]
pub struct Faulty {
  bytes: Vec<u8>,
  at: usize,
  appends: bool,
  fault: Fault,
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
      if self.fault == Fault::Interrupts && !self.interrupted {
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
