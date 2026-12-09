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
//!
//! # The sink is the caller's, whatever happens
//!
//! A writer takes its sink by value and never keeps it from the caller:
//!
//! - the calls that take the sink or the writer by value hand the sink
//!   back in their error ([`Writer::open`], [`Writer::finish`],
//!   [`Writer::finish_into_sink`]: [`SinkError::into_sink`]);
//! - a writer whose [`Writer::write`] or [`Writer::end_track`] failed is
//!   still the caller's, and gives its sink up ([`Writer::into_sink`]) —
//!   as does a writer at any other moment.
//!
//! Since the writer holds no buffer, the sink handed back holds exactly
//! the bytes it took ([`Writer::written`] counts the pages that went in
//! whole): after a failure that is a stream cut short, which the caller
//! may remove, truncate, or report with the sink's own means.
//!
//! A sink that panics is a sink that failed: the writer is marked failed
//! before each call into the sink, and the mark is lifted only when the
//! sink returns, so that a panic caught by the caller leaves the writer
//! refusing every later call by name ([`MuxRefusal::Failed`]) — no later
//! call ends, or certifies, a stream the panic cut.
//!
//! # Finishing, and a caller's own errors
//!
//! [`Writer::finish_into_sink`] hands back the sink and the report, as
//! mediaio's muxers answer a finish with theirs: it is the one a caller
//! that keeps the report calls, since the report is whole only once every
//! track has ended — a track that ends with no packet is learned at the
//! end ([`crate::mux::Uncarried::NoPackets`]). [`Writer::finish`] is the
//! same, the report let go. Both take the writer by value, as mediaio's
//! finish does, and a refused end is the writer's last call:
//! [`Writer::end_track`] judges a track's end and leaves the writer the
//! caller's, so that a stream a refusal names is mended first.
//!
//! Each call answers its own error, so a caller that turns them into its
//! own keeps which call failed — the open, a packet, a track's end, the
//! finish — as mediaio keeps a fault's stage. A caller that needs the
//! sink takes it out of a [`SinkError`] ([`SinkError::into_parts`])
//! before it lets the error become a [`WriteError`], which holds no sink.

use std::{fmt, io};

use crate::{
  mapping::Packet,
  mux::{MuxOpenError, MuxRefusal, MuxReport, Muxer, Options, Pages, Track},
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

/// A failure of a call that had taken the sink by value, with the sink:
/// the error says why, and the sink is the caller's again
/// ([the module](self)).
pub struct SinkError<W> {
  error: WriteError,
  sink: W,
}

impl<W> SinkError<W> {
  /// Why the call failed.
  pub const fn error(&self) -> &WriteError {
    &self.error
  }

  /// The sink, as the call left it.
  pub const fn sink(&self) -> &W {
    &self.sink
  }

  /// The error, the sink let go.
  pub fn into_error(self) -> WriteError {
    self.error
  }

  /// The sink, handed back.
  pub fn into_sink(self) -> W {
    self.sink
  }

  /// The error and the sink.
  pub fn into_parts(self) -> (WriteError, W) {
    (self.error, self.sink)
  }
}

// By hand, so that a sink that cannot be printed is no bar to
// `Result::unwrap` and `expect`.
impl<W> fmt::Debug for SinkError<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("SinkError")
      .field("error", &self.error)
      .finish_non_exhaustive()
  }
}

impl<W> fmt::Display for SinkError<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.error.fmt(f)
  }
}

impl<W> std::error::Error for SinkError<W> {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    std::error::Error::source(&self.error)
  }
}

/// The error alone, for a caller that has no use for the sink: so that
/// `?` carries a [`SinkError`] where a [`WriteError`] is returned.
impl<W> From<SinkError<W>> for WriteError {
  fn from(error: SinkError<W>) -> Self {
    error.error
  }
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
  ///
  /// The table's order is the order of the streams in the output, and
  /// the caller's to get right ([`Muxer::open`]). Where the table is
  /// refused, or the sink fails, the sink comes back with the error
  /// ([`SinkError`]).
  pub fn open(sink: W, tracks: &[Track<'_>], options: Options) -> Result<Self, SinkError<W>> {
    let muxer = match Muxer::open(tracks, options) {
      Ok(muxer) => muxer,
      Err(error) => {
        return Err(SinkError {
          error: error.into(),
          sink,
        });
      }
    };
    let mut writer = Self {
      muxer,
      sink,
      written: 0,
      failed: false,
    };
    match writer.drain(|muxer| muxer.headers()) {
      Ok(()) => Ok(writer),
      Err(error) => Err(SinkError {
        error,
        sink: writer.sink,
      }),
    }
  }

  /// Lays `packet` in `track`, and writes the pages it finishes.
  pub fn write(&mut self, track: usize, packet: Packet<'_>) -> Result<(), WriteError> {
    self.drain(|muxer| muxer.write(track, packet))
  }

  /// Ends `track`, and writes its last pages ([`Muxer::end_track`]).
  ///
  /// An end the track's mapping rules out is refused by name, with no
  /// byte written and the track open ([`Muxer::end_track`]): a caller
  /// that would mend a stream [`Self::finish`] refuses ends its tracks
  /// here first, where the writer is not given up.
  pub fn end_track(&mut self, track: usize) -> Result<(), WriteError> {
    self.drain(|muxer| muxer.end_track(track))
  }

  /// Ends every track still open, writes their last pages, flushes the
  /// sink and hands it back.
  ///
  /// Where a track's end is refused ([`Muxer::finish`]), or the sink
  /// fails, the sink comes back with the error ([`SinkError`]) — and the
  /// writer is gone: [`Self::end_track`] judges an end without giving it
  /// up.
  pub fn finish(self) -> Result<W, SinkError<W>> {
    self.finish_into_sink().map(|(sink, _)| sink)
  }

  /// [`Self::finish`], and the report with the sink: what the output
  /// does not hold of what the writer was handed, whole now that every
  /// track has ended ([`MuxReport`]).
  pub fn finish_into_sink(mut self) -> Result<(W, MuxReport), SinkError<W>> {
    let finished = self.drain(|muxer| muxer.finish()).and_then(|()| {
      self.failed = true;
      let flushed = self.sink.flush();
      self.wrote(flushed)
    });
    match finished {
      Ok(()) => Ok((self.sink, self.muxer.into_report())),
      Err(error) => Err(SinkError {
        error,
        sink: self.sink,
      }),
    }
  }
}

impl<W> Writer<W> {
  /// The sink, handed back as it is, the writer given up: at any moment,
  /// and after any failure. Nothing is ended and nothing is flushed — the
  /// sink holds the pages written so far ([`Self::written`]), and a
  /// stream that [`Self::finish`] did not end has no last page.
  pub fn into_sink(self) -> W {
    self.sink
  }

  /// The muxer: what each track has laid and handed out
  /// ([`Muxer::counts`]).
  pub const fn muxer(&self) -> &Muxer {
    &self.muxer
  }

  /// What the output does not hold of what the writer was handed, as far
  /// as it is known now ([`Muxer::report`]).
  pub fn report(&self) -> &MuxReport {
    self.muxer.report()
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

  /// Whether a write failed, and the writer takes nothing more.
  pub const fn is_failed(&self) -> bool {
    self.failed
  }
}

impl<W: io::Write> Writer<W> {
  /// Writes the pages `call` answers.
  fn drain<'p>(
    &mut self,
    call: impl for<'m> FnOnce(&'m mut Muxer) -> Result<Pages<'m, 'p>, MuxRefusal>,
  ) -> Result<(), WriteError> {
    self.live()?;
    let mut pages = call(&mut self.muxer)?;
    // Failed until the last page is in the sink: a sink that fails, or
    // that unwinds and is caught, leaves the writer failed, and the
    // stream it holds cut there — the muxer too, for its pages unread,
    // and the writer's own flag does not lean on that.
    self.failed = true;
    while let Some(page) = pages.next() {
      put(&mut self.sink, &mut self.written, &page).map_err(WriteError::Io)?;
    }
    // Every page was read, so the muxer has not failed for one unread:
    // this holds an end the muxer could not make to an error, and not to
    // a stream that stops short and says nothing.
    if self.muxer.is_failed() {
      return Err(WriteError::Refused(MuxRefusal::Failed));
    }
    self.failed = false;
    Ok(())
  }

  fn live(&self) -> Result<(), WriteError> {
    if self.failed {
      return Err(WriteError::Refused(MuxRefusal::Failed));
    }
    Ok(())
  }

  /// The sink's answer: a failure leaves the writer failed, as it was
  /// while the sink was called.
  fn wrote(&mut self, wrote: io::Result<()>) -> Result<(), WriteError> {
    wrote.map_err(WriteError::Io)?;
    self.failed = false;
    Ok(())
  }
}

/// Writes a page: its header, then its body.
fn put<W: io::Write>(sink: &mut W, written: &mut u64, page: &Page<'_>) -> io::Result<()> {
  sink.write_all(page.header())?;
  sink.write_all(page.body())?;
  *written += page.len() as u64;
  Ok(())
}
