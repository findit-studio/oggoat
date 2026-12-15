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
//! stream with a page missing is not one to go on writing. A sink that
//! panics is a sink that failed: where the caller catches it, the writer
//! refuses every later call the same. A refusal, of the table or of a
//! packet, reaches the sink with no byte ([`WriteError::Open`],
//! [`WriteError::Refused`]), and the writer is as it was.
//!
//! The sink is the caller's, whatever happens: a call that took it by
//! value hands it back in its error ([`OpenError`], [`FinishError`]), and
//! a writer gives it up at any moment ([`Writer::into_sink`]).
//!
//! # A stream's end
//!
//! [`Writer::finish`] ends every track still open, writes their last
//! pages, flushes the sink, and hands back the sink and the report, which
//! is whole only then ([`MuxReport`]).
//!
//! | opened by | over | a FLAC track's first page | cut off before `finish` |
//! |---|---|---|---|
//! | [`Writer::open`] | any sink: a pipe, a socket, a file | the block as handed over; a stream of other samples refused | states the total and MD5 handed over |
//! | [`Writer::open_seekable`] | a sink that seeks: a file | no total and no MD5, and at `finish` the block of the samples written | states no total and no MD5 |
//!
//! Over a sink that seeks, after the last page, each FLAC track's first
//! page is written again of what the track holds ([`Muxer::patches`]): the
//! writer seeks to its place — where the sink stood at open, plus
//! [`Patch::offset`](crate::mux::Patch::offset) — writes it whole, and
//! asks once whether the sink stands at its end. After the last of them
//! it seeks back to the stream's end, and flushes.
//!
//! **From open to finish, nothing but the writer moves the sink's
//! position.** A handle that shares it — `File::try_clone`, `dup` — and is
//! written or sought through while the writer runs breaks that, and the
//! stream with it: the writer may notice ([`WriteError::Moved`]), and does
//! not promise to. Nor does it look for another handle's writes to the
//! same file.
//!
//! **A file opened to append is an error** (`OpenOptions::append`). It
//! seeks wherever it is sent and writes at its end: a patch lands after
//! the stream, and the writer finds the sink there
//! ([`WriteError::Moved`]). Open such a sink with [`Writer::open`], which
//! writes to it and never back.
//!
//! # A finish that fails
//!
//! **Every error from [`Writer::finish`] means that the stream is not
//! delivered.** It is a [`FinishError`]: the error, the stage it came at
//! ([`Stage`]), the sink, and the report. The report is of the stream the
//! writer meant to write — whole, but where a track's end was refused, or
//! an earlier call had failed — and never of what the sink holds: a sink
//! may have kept what it took, as a [`std::io::BufWriter`] does until it
//! flushes or seeks, and no error tells how much of it landed. What is on
//! the sink is the caller's to discard.
//!
//! A refused end is the writer's last call, since `finish` takes it by
//! value: [`Writer::end_track`] judges a track's end and leaves the writer
//! the caller's, so that a stream a refusal names is mended first.

use std::{
  fmt,
  io::{self, Seek, SeekFrom},
};

use crate::{
  mapping::Packet,
  mux::{MuxOpenError, MuxRefusal, MuxReport, Muxer, Options, Pages, Sink, Track},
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
  /// The sink did not stand at a patch's end once it was written
  /// ([`Writer::finish`]): it writes elsewhere than it is sent, as a file
  /// opened to append does, or its position was moved by another handle
  /// ([the module](self#a-streams-end)).
  #[error("the sink stood at byte {found}, where a patch ends at {expected}")]
  Moved {
    /// Where the patch ends, from the sink's first byte.
    expected: u64,
    /// Where the sink stood.
    found: u64,
  },
}

/// A writer that was not opened ([`Writer::open`],
/// [`Writer::open_seekable`]): the table was refused, or the sink failed.
#[non_exhaustive]
pub struct OpenError<W> {
  /// Why.
  pub error: WriteError,
  /// The sink, as the call left it.
  pub sink: W,
}

/// A stream that [`Writer::finish`] did not deliver ([the
/// module](self#a-finish-that-fails)).
#[non_exhaustive]
pub struct FinishError<W> {
  /// Why.
  pub error: WriteError,
  /// What the finish was at.
  pub stage: Stage,
  /// The report of the stream the writer meant to write: it says nothing
  /// of what the sink holds.
  pub report: MuxReport,
  /// The sink, as the finish left it.
  pub sink: W,
}

/// What a finish was at when it failed, in the order it goes
/// ([the module](self#a-streams-end)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Stage {
  /// Ending the tracks, and writing their last pages.
  Pages,
  /// Seeking to a patch's place: nothing of it is written.
  BeforePatch {
    /// The patch, counted from one.
    patch: usize,
    /// The patches the stream owes.
    of: usize,
  },
  /// Writing a patch: the sink took some of it, all of it, or none.
  Patch {
    /// The patch, counted from one.
    patch: usize,
    /// The patches the stream owes.
    of: usize,
  },
  /// Asking where the sink stands after a patch: it took all of it.
  AfterPatch {
    /// The patch, counted from one.
    patch: usize,
    /// The patches the stream owes.
    of: usize,
  },
  /// Seeking back to the stream's end, after the last patch.
  SeekBack,
  /// Flushing the sink.
  Flush,
}

impl fmt::Display for Stage {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Pages => f.write_str("at the last pages"),
      Self::BeforePatch { patch, of } => write!(f, "before patch {patch} of {of}"),
      Self::Patch { patch, of } => write!(f, "at patch {patch} of {of}"),
      Self::AfterPatch { patch, of } => write!(f, "after patch {patch} of {of}"),
      Self::SeekBack => f.write_str("at the seek back to the stream's end"),
      Self::Flush => f.write_str("at the flush"),
    }
  }
}

// By hand, so that a sink that cannot be printed is no bar to
// `Result::unwrap` and `expect`.
impl<W> fmt::Debug for OpenError<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("OpenError")
      .field("error", &self.error)
      .finish_non_exhaustive()
  }
}

impl<W> fmt::Debug for FinishError<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("FinishError")
      .field("error", &self.error)
      .field("stage", &self.stage)
      .field("report", &self.report)
      .finish_non_exhaustive()
  }
}

impl<W> fmt::Display for OpenError<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.error.fmt(f)
  }
}

impl<W> fmt::Display for FinishError<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "the stream is not delivered: {}: {}",
      self.stage, self.error
    )
  }
}

impl<W> std::error::Error for OpenError<W> {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    self.error.source()
  }
}

impl<W> std::error::Error for FinishError<W> {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    self.error.source()
  }
}

/// The error alone, for a caller that has no use for the sink: so that
/// `?` carries an [`OpenError`] where a [`WriteError`] is returned.
impl<W> From<OpenError<W>> for WriteError {
  fn from(error: OpenError<W>) -> Self {
    error.error
  }
}

/// The error alone, for a caller that has no use for the sink, the stage
/// or the report.
impl<W> From<FinishError<W>> for WriteError {
  fn from(error: FinishError<W>) -> Self {
    error.error
  }
}

/// How a sink that seeks is sent back.
type SeekFn<W> = fn(&mut W, SeekFrom) -> io::Result<u64>;

/// An Ogg writer: a [`Muxer`], and the sink its pages go to.
pub struct Writer<W> {
  muxer: Muxer,
  sink: W,
  written: u64,
  /// Of a writer opened over a sink that seeks
  /// ([`Writer::open_seekable`]), how it does, and where it stood at open.
  seek: Option<(SeekFn<W>, u64)>,
}

// By hand: a function pointer prints as its address.
impl<W: fmt::Debug> fmt::Debug for Writer<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Writer")
      .field("muxer", &self.muxer)
      .field("sink", &self.sink)
      .field("written", &self.written)
      .field("start", &self.seek.map(|(_, start)| start))
      .finish()
  }
}

impl<W: io::Write + Seek> Writer<W> {
  /// [`Self::open`] over a sink that seeks, from where it stands: a FLAC
  /// track's first page is written of its block restated to no total and
  /// no MD5, and [`Self::finish`] writes it again of what the track holds
  /// ([`Sink::Seekable`], whatever `options` say of the sink) — the
  /// block as handed over, where the track holds the samples it states.
  ///
  /// The caller owes it two things. **From open to finish, nothing but
  /// the writer moves the sink's position**: a handle that shares it and
  /// is used meanwhile breaks the stream, whether or not the writer
  /// notices. And the sink writes where it is sent, which a file opened to
  /// append does not (see [the module](self#a-streams-end)).
  pub fn open_seekable(
    mut sink: W,
    tracks: &[Track<'_>],
    options: Options,
  ) -> Result<Self, OpenError<W>> {
    // Judged before the sink is so much as asked where it stands.
    let muxer = match Muxer::open(tracks, options.with_sink(Sink::Seekable)) {
      Ok(muxer) => muxer,
      Err(error) => {
        return Err(OpenError {
          error: error.into(),
          sink,
        });
      }
    };
    match sink.stream_position() {
      Ok(start) => Self::begin(sink, muxer, Some((W::seek, start))),
      Err(error) => Err(OpenError {
        error: WriteError::Io(error),
        sink,
      }),
    }
  }
}

impl<W: io::Write> Writer<W> {
  /// Judges the table, opens a muxer over it, and writes every track's
  /// header pages to `sink`.
  ///
  /// The table's order is the order of the streams in the output, and
  /// the caller's to get right ([`Muxer::open`]). Where the table is
  /// refused, or the sink fails, the sink comes back with the error
  /// ([`OpenError`]).
  ///
  /// The sink is written to and never back ([`Sink::Unseekable`],
  /// whatever `options` say of the sink): a FLAC track's first page is
  /// written of its block as handed over, and its stream is held to the
  /// samples the block states. Over a file, [`Self::open_seekable`]
  /// writes the block of the samples the track holds.
  pub fn open(sink: W, tracks: &[Track<'_>], options: Options) -> Result<Self, OpenError<W>> {
    match Muxer::open(tracks, options.with_sink(Sink::Unseekable)) {
      Ok(muxer) => Self::begin(sink, muxer, None),
      Err(error) => Err(OpenError {
        error: error.into(),
        sink,
      }),
    }
  }

  /// Writes the header pages, and answers the writer over the sink.
  fn begin(sink: W, muxer: Muxer, seek: Option<(SeekFn<W>, u64)>) -> Result<Self, OpenError<W>> {
    let mut writer = Self {
      muxer,
      sink,
      written: 0,
      seek,
    };
    match writer.drain(|muxer| muxer.headers()) {
      Ok(()) => Ok(writer),
      Err(error) => Err(OpenError {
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
  /// byte written and the track open: a caller that would mend a stream
  /// [`Self::finish`] refuses ends its tracks here first, where the
  /// writer is not given up.
  pub fn end_track(&mut self, track: usize) -> Result<(), WriteError> {
    self.drain(|muxer| muxer.end_track(track))
  }

  /// Ends every track still open, writes their last pages — and over a
  /// sink that seeks, each FLAC track's first page again, of what the
  /// track holds ([`Muxer::patches`]) — flushes the sink, and hands it
  /// back with the report: what the output does not hold of what the
  /// writer was handed, whole now that every track has ended.
  ///
  /// An error means that the stream is not delivered, wherever it came
  /// ([`FinishError`], and [the module](self#a-finish-that-fails)).
  pub fn finish(mut self) -> Result<(W, MuxReport), FinishError<W>> {
    let ended = self.end();
    let report = self.muxer.into_report();
    match ended {
      Ok(()) => Ok((self.sink, report)),
      Err((stage, error)) => Err(FinishError {
        error,
        stage,
        report,
        sink: self.sink,
      }),
    }
  }

  fn end(&mut self) -> Result<(), (Stage, WriteError)> {
    let mut pages = self
      .muxer
      .finish()
      .map_err(|refusal| (Stage::Pages, refusal.into()))?;
    // Each page is read, and once the sink has failed, not written: so
    // every track ends, and the report is whole.
    let mut wrote = Ok(());
    while let Some(page) = pages.next() {
      if wrote.is_ok() {
        wrote = put(&mut self.sink, &mut self.written, &page);
      }
    }
    wrote.map_err(|error| (Stage::Pages, WriteError::Io(error)))?;
    whole(&self.muxer).map_err(|error| (Stage::Pages, error))?;
    self.patch()?;
    self
      .sink
      .flush()
      .map_err(|error| (Stage::Flush, WriteError::Io(error)))
  }

  /// Writes the muxer's patches at their places, over a sink that
  /// seeks, and leaves the sink at the stream's end.
  fn patch(&mut self) -> Result<(), (Stage, WriteError)> {
    let Some((seek, start)) = self.seek else {
      return Ok(());
    };
    let of = self.muxer.patches().count();
    if of == 0 {
      return Ok(());
    }
    for (patch, page) in (1..).zip(self.muxer.patches()) {
      let at = start.saturating_add(page.offset());
      seek(&mut self.sink, SeekFrom::Start(at))
        .map_err(|error| (Stage::BeforePatch { patch, of }, WriteError::Io(error)))?;
      self
        .sink
        .write_all(page.bytes())
        .map_err(|error| (Stage::Patch { patch, of }, WriteError::Io(error)))?;
      let expected = at.saturating_add(page.bytes().len() as u64);
      let after = Stage::AfterPatch { patch, of };
      let found = seek(&mut self.sink, SeekFrom::Current(0))
        .map_err(|error| (after, WriteError::Io(error)))?;
      if found != expected {
        return Err((after, WriteError::Moved { expected, found }));
      }
    }
    let end = start.saturating_add(self.written);
    seek(&mut self.sink, SeekFrom::Start(end))
      .map(drop)
      .map_err(|error| (Stage::SeekBack, WriteError::Io(error)))
  }

  /// Writes the pages `call` answers.
  fn drain<'p>(
    &mut self,
    call: impl for<'m> FnOnce(&'m mut Muxer) -> Result<Pages<'m, 'p>, MuxRefusal>,
  ) -> Result<(), WriteError> {
    let mut pages = call(&mut self.muxer)?;
    // The muxer is failed until its last page is read: a sink that fails,
    // or that unwinds and is caught, leaves it so, and every later call
    // refused.
    while let Some(page) = pages.next() {
      put(&mut self.sink, &mut self.written, &page).map_err(WriteError::Io)?;
    }
    whole(&self.muxer)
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
  /// ([`Muxer::counts`]), whether a write failed, after which the writer
  /// takes nothing more ([`Muxer::is_failed`]), and how many entries one
  /// call adds to the report at most ([`Muxer::packet_entries_max`]).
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
}

/// Whether the muxer made every page of a call whose pages were all read:
/// where it could not, the call is an error, and not a stream that stops
/// short and says nothing.
fn whole(muxer: &Muxer) -> Result<(), WriteError> {
  if muxer.is_failed() {
    return Err(MuxRefusal::Failed.into());
  }
  Ok(())
}

/// Writes a page: its header, then its body.
fn put<W: io::Write>(sink: &mut W, written: &mut u64, page: &Page<'_>) -> io::Result<()> {
  sink.write_all(page.header())?;
  sink.write_all(page.body())?;
  *written += page.len() as u64;
  Ok(())
}
