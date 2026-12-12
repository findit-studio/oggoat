//! A sink that seeks, keeps what it takes, and fails where a law tells it
//! to: the sinks of the laws on a finish that fails after its last page.

use std::io::{self, Seek, SeekFrom, Write};

/// Where a [`Faulty`] sink fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
  /// Nowhere.
  Never,
  /// At the first write into the bytes it holds: a patch's first byte.
  Patch,
  /// At each flush.
  Flush,
}

/// A sink that seeks and keeps its bytes, in a buffer of the room given
/// at its making, so that a write within that room asks no memory. One
/// that appends writes at its end wherever it was sent, as a file opened
/// to append does. Its errors are of a kind alone, which asks no memory
/// either.
#[derive(Debug)]
pub struct Faulty {
  bytes: Vec<u8>,
  at: usize,
  appends: bool,
  fault: Fault,
}

impl Faulty {
  /// A sink of `room` bytes, failing at `fault`.
  pub fn new(room: usize, fault: Fault) -> Self {
    Self {
      bytes: Vec::with_capacity(room),
      at: 0,
      appends: false,
      fault,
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
  fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
    if self.appends {
      self.at = self.bytes.len();
    }
    if self.fault == Fault::Patch && self.at < self.bytes.len() {
      return Err(io::ErrorKind::Other.into());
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
