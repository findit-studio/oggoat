//! The I/O adapter: a [`Muxer`] over a [`std::io::Write`].
//!
//! [`Writer`] is all the I/O this crate performs, and it is thin: each
//! call asks the muxer for its pages and writes each page's header and
//! body to the sink. It holds no buffer of its own — a sink that wants
//! one is wrapped in a [`std::io::BufWriter`] by the caller.
//!
//! A write the sink fails ends the output there: the error is handed
//! back ([`WriteError::Io`]), the pages not yet written are lost with it,
//! and every later call is refused by name ([`MuxRefusal::Failed`]) — a
//! stream with a page missing is not one to go on writing. A refusal, of
//! the table or of a packet, reaches the sink with no byte
//! ([`WriteError::Open`], [`WriteError::Refused`]), and the writer is as
//! it was.

use std::io;

use crate::{
  mapping::Packet,
  mux::{MuxOpenError, MuxRefusal, Muxer, Options, Pages, Track},
  page::Page,
};

/// Why a [`Writer`] did not do what it was asked.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WriteError {
  /// The table was refused: no byte was written.
  #[error(transparent)]
  Open(#[from] MuxOpenError),
  /// The call was refused: no byte was written, and the writer is as it
  /// was.
  #[error(transparent)]
  Refused(#[from] MuxRefusal),
  /// The sink failed. The output ends where it did, and the writer takes
  /// nothing more.
  #[error("the sink failed: {0}")]
  Io(#[source] io::Error),
}

/// An Ogg writer: a [`Muxer`], and the sink its pages go to.
#[derive(Debug)]
pub struct Writer<W> {
  muxer: Muxer,
  sink: W,
  written: u64,
  failed: bool,
}

impl<W: io::Write> Writer<W> {
  /// Judges the table, opens a muxer over it, and writes every track's
  /// header pages to `sink`.
  pub fn open(sink: W, tracks: &[Track<'_>], options: Options) -> Result<Self, WriteError> {
    let mut writer = Self {
      muxer: Muxer::open(tracks, options)?,
      sink,
      written: 0,
      failed: false,
    };
    writer.drain(|muxer| muxer.headers())?;
    Ok(writer)
  }

  /// Lays `packet` in `track`, and writes the pages it finishes.
  pub fn write(&mut self, track: usize, packet: Packet<'_>) -> Result<(), WriteError> {
    self.drain(|muxer| muxer.write(track, packet))
  }

  /// Ends `track`, and writes its last page.
  pub fn end_track(&mut self, track: usize) -> Result<(), WriteError> {
    self.live()?;
    let page = self.muxer.end_track(track)?;
    let wrote = put(&mut self.sink, &mut self.written, &page);
    self.wrote(wrote)
  }

  /// Ends every track still open, writes their last pages, flushes the
  /// sink and hands it back.
  pub fn finish(mut self) -> Result<W, WriteError> {
    self.drain(|muxer| muxer.finish())?;
    let flushed = self.sink.flush();
    self.wrote(flushed)?;
    Ok(self.sink)
  }

  /// The muxer: what each track has laid and handed out
  /// ([`Muxer::counts`]).
  pub const fn muxer(&self) -> &Muxer {
    &self.muxer
  }

  /// The sink.
  pub const fn get_ref(&self) -> &W {
    &self.sink
  }

  /// The bytes the sink has taken: every page handed out so far, where no
  /// write failed.
  pub const fn written(&self) -> u64 {
    self.written
  }

  /// Writes the pages `call` answers.
  fn drain<'p>(
    &mut self,
    call: impl for<'m> FnOnce(&'m mut Muxer) -> Result<Pages<'m, 'p>, MuxRefusal>,
  ) -> Result<(), WriteError> {
    self.live()?;
    let mut pages = call(&mut self.muxer)?;
    while let Some(page) = pages.next() {
      if let Err(error) = put(&mut self.sink, &mut self.written, &page) {
        // The muxer fails too, for the pages left unread as they are
        // dropped: the writer's own flag does not lean on that.
        self.failed = true;
        return Err(WriteError::Io(error));
      }
    }
    drop(pages);
    // Every page was read, so the muxer has not failed for one unread:
    // this holds an end the muxer could not make to an error, and not to
    // a stream that stops short and says nothing.
    if self.muxer.is_failed() {
      self.failed = true;
      return Err(WriteError::Refused(MuxRefusal::Failed));
    }
    Ok(())
  }

  fn live(&self) -> Result<(), WriteError> {
    if self.failed {
      return Err(WriteError::Refused(MuxRefusal::Failed));
    }
    Ok(())
  }

  fn wrote(&mut self, wrote: io::Result<()>) -> Result<(), WriteError> {
    wrote.map_err(|error| {
      self.failed = true;
      WriteError::Io(error)
    })
  }
}

/// Writes a page: its header, then its body.
fn put<W: io::Write>(sink: &mut W, written: &mut u64, page: &Page<'_>) -> io::Result<()> {
  sink.write_all(page.header())?;
  sink.write_all(page.body())?;
  *written += page.len() as u64;
  Ok(())
}
