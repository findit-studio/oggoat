//! A sink that seeks, keeps what it takes, and fails from the call a law
//! names: the sink of the laws on a finish that fails.

use std::io::{self, Seek, SeekFrom, Write};

/// A call made of a [`Faulty`] sink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
  /// A write handed this many bytes.
  Write(usize),
  /// A seek, or the question where the sink stands: `Current(0)`.
  Seek(SeekFrom),
  Flush,
}

/// A sink that keeps its bytes and the calls made of it, each in a buffer
/// of the room given at its making, so that a call asks no memory, and a
/// write past that room panics: a writer that writes without end fails a
/// law, and does not hang it. Its errors are of a kind alone, which asks
/// no memory either.
#[derive(Debug)]
pub struct Faulty {
  bytes: Vec<u8>,
  /// Where the first of `bytes` lies: the sink holds nothing before it.
  base: u64,
  at: u64,
  calls: Vec<Call>,
  /// The call, counted from 0, that fails, and every one after it.
  fails_at: usize,
  /// The most bytes a write takes.
  at_most: usize,
  appends: bool,
}

impl Faulty {
  /// A sink of `room` bytes that takes every call.
  pub fn new(room: usize) -> Self {
    Self {
      bytes: Vec::with_capacity(room),
      base: 0,
      at: 0,
      calls: Vec::with_capacity(4096),
      fails_at: usize::MAX,
      at_most: usize::MAX,
      appends: false,
    }
  }

  /// The same sink, standing `base` bytes in, with no room before it: a
  /// byte written there fails a law.
  pub fn standing_at(self, base: u64) -> Self {
    Self {
      base,
      at: base,
      ..self
    }
  }

  /// The same sink, its call `call`, counted from 0, and every one after
  /// it refused.
  pub fn failing_at(self, call: usize) -> Self {
    Self {
      fails_at: call,
      ..self
    }
  }

  /// The same sink, each write taking at most `at_most` bytes of those it
  /// is handed, as `Write::write` may.
  pub fn trickling(self, at_most: usize) -> Self {
    Self { at_most, ..self }
  }

  /// The same sink, writing at its end wherever it was sent, as a file
  /// opened to append does.
  pub fn appending(self) -> Self {
    Self {
      appends: true,
      ..self
    }
  }

  /// The bytes it holds, from where it stood at its making.
  pub fn bytes(&self) -> &[u8] {
    &self.bytes
  }

  /// Where it stands.
  pub fn at(&self) -> u64 {
    self.at
  }

  /// The calls made of it.
  pub fn calls(&self) -> &[Call] {
    &self.calls
  }

  fn called(&mut self, call: Call) -> io::Result<()> {
    let nth = self.calls.len();
    assert!(nth < self.calls.capacity(), "a call past the sink's room");
    self.calls.push(call);
    if nth >= self.fails_at {
      return Err(io::ErrorKind::Other.into());
    }
    Ok(())
  }
}

impl Write for Faulty {
  fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
    self.called(Call::Write(bytes.len()))?;
    let bytes = &bytes[..bytes.len().min(self.at_most)];
    if self.appends {
      self.at = self.base + self.bytes.len() as u64;
    }
    let from = self.at.checked_sub(self.base).map(usize::try_from);
    let Some(Ok(from)) = from.filter(|_| self.at <= self.base + self.bytes.len() as u64) else {
      panic!("a write at {}, where the sink holds nothing", self.at);
    };
    let within = (self.bytes.len() - from).min(bytes.len());
    self.bytes[from..from + within].copy_from_slice(&bytes[..within]);
    assert!(
      self.bytes.len() + bytes.len() - within <= self.bytes.capacity(),
      "a write past the sink's room"
    );
    self.bytes.extend_from_slice(&bytes[within..]);
    self.at += bytes.len() as u64;
    Ok(bytes.len())
  }

  fn flush(&mut self) -> io::Result<()> {
    self.called(Call::Flush)
  }
}

impl Seek for Faulty {
  fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
    self.called(Call::Seek(to))?;
    let at = match to {
      SeekFrom::Start(at) => Some(at),
      SeekFrom::Current(by) => self.at.checked_add_signed(by),
      SeekFrom::End(by) => (self.base + self.bytes.len() as u64).checked_add_signed(by),
    };
    self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
    Ok(self.at)
  }
}
