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
//!
//! A finish that fails after its last page went into the sink — at the
//! patches of a sink that seeks, or at the flush — carries the report
//! where the sink took the whole stream ([`SinkError::report`],
//! [`SinkError::take_report`]): every byte of it, and each FLAC track's
//! first page whole, patched or as written at open. The report is whole
//! then too, since every track has ended, and it is moved out of the
//! writer as it is, with no memory asked for. Every other failed finish
//! carries none, and leaves a stream the caller discards, which may be
//! cut short or torn: one that fails before its last page — a track's
//! end refused, or the sink failing as the last pages go in — and one
//! that fails once the sink took a byte of a patch past its first, before
//! the sink stands at the patch's end, which may leave the page torn
//! ([the seek back](#the-seek-back)). So a report with an error always
//! means the sink took the whole stream. The entries known by then are
//! not carried; a caller that wants them reads [`Writer::report`] before
//! the finish.
//!
//! **What a sink took it may not have delivered.** A [`WriteError::Io`]
//! after the last page went in — at a seek, at asking where the sink
//! stands, or at the flush — may be the sink failing to write out bytes
//! it took: a [`std::io::BufWriter`] writes out what it holds before each
//! seek, and at the flush. A caller that writes through a buffered sink
//! treats such an error as a stream not delivered, a report with it or
//! not.
//!
//! # The seek back
//!
//! | opened by | over | a FLAC track's first page | cut off before `finish` |
//! |---|---|---|---|
//! | [`Writer::open`] | any sink: a pipe, a socket, a file | the block as handed over; a stream of other samples refused | states the total and MD5 handed over |
//! | [`Writer::open_seekable`] | a sink that seeks: a file | no total and no MD5, and at `finish` the block of the samples written | states no total and no MD5 |
//!
//! A file cut off before `finish` — the writer given up
//! ([`Writer::into_sink`]), or a finish that failed before its last page —
//! holds its FLAC tracks' first pages as written at open. Opened by
//! [`Writer::open`], they state the total and the MD5 the caller handed
//! over, which a stream cut before its FLAC track's last frame falls
//! short of: libFLAC reads that total and fails the MD5 (the review's
//! case: a track of 9261 samples cut after 3072, read as a total of 9261,
//! 3072 decoded, the MD5 failed). Opened by [`Writer::open_seekable`],
//! the same file states no total and no MD5, and is read as the samples
//! it holds. A stream cut short is the caller's to discard: over
//! [`Writer::open`] the writer writes the block as handed, since it
//! cannot go back to it.
//!
//! A stream is written from wherever the sink stands at open, and a
//! patch goes that far in, plus [`Patch::offset`](crate::mux::Patch::offset)
//! ([`Muxer::patches`]). The patches are written after the last page, and
//! only where they are owed — a table with a FLAC track — and before a
//! byte of them, `finish` asks where the sink stands: its own position,
//! which its writes move. A sink whose position moved since open does
//! not stand where the pages end, and would take the patches in the
//! wrong place — one sent elsewhere by a seek, or written through a
//! handle that shares its position (`File::try_clone`, `dup`). It gets
//! none ([`WriteError::Moved`], the report with it), and its stream is
//! the one written, whose FLAC tracks state no total and no MD5 — read
//! so by every reader. Otherwise each patch is written at its place, and
//! the sink left at the stream's end again.
//!
//! **A handle opened on its own is not seen.** A file opened again, by
//! this process or another, has a position of its own, and its writes
//! move none of the writer's: `finish` cannot tell them, and ends well. A
//! page such a handle wrote over reads back wrong — its checksum fails,
//! and a reader passes it over (the review's case: four bytes written
//! 1000 bytes into a FLAC track of 9261 samples, libFLAC decoding 6189 of
//! them and failing the MD5). The writer does not ask where the file
//! ends, which would refuse a stream written inside a larger file; and
//! no writer can guard against one that writes after `finish` all the
//! same. A file is the caller's to keep from other writers while it is
//! written.
//!
//! A sink may take the seek and write elsewhere all the same. **A file
//! opened to append is one**: it seeks wherever it is sent and writes at
//! its end, which moves its position there. So each patch is written its
//! first byte first — the byte already there, since every page opens with
//! `OggS` — and `finish` asks where the sink stands before it writes the
//! other 78, and again after them. A sink that does not stand past the
//! byte did not take it at its place: the same error, and the sink holds
//! the stream as written and that one byte after it, which a reader
//! seeking the next page passes over as it passes any byte that opens
//! none — no page past the stream's end. Open such a sink with
//! [`Writer::open`]: it is written to, and never back.
//!
//! **A patch a sink took a part of may be torn.** The other 78 bytes of
//! a page hold its new checksum and its new STREAMINFO: a sink that takes
//! a part of them and fails — a disk full, or a buffered sink that
//! writes them out only when asked where it stands — leaves the new
//! checksum over the old body, a page every reader drops, and libavformat
//! refuses the file whole — opusfile too, of a file with an Opus track,
//! and libvorbisfile of one with a Vorbis track. So `finish` counts the
//! bytes of them the sink takes, as `Write::write` answers ("If an error
//! is returned then no bytes in the buffer were written to this
//! writer"), and asks for no position to guess what landed. A failure
//! before the first of them is taken leaves the page as written at open:
//! the stream is whole, and the error carries the report. Any failure
//! after — at the rest, or where the sink stands after it — carries none:
//! the page may be torn, even where the bytes taken equal those there,
//! and the stream is the caller's to discard. A failure at the seek back
//! to the stream's end, after the last patch, leaves every page whole,
//! and carries the report.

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
  /// A sink that seeks did not stand where the writer's bytes put it, at
  /// [`Writer::finish`]: before the patches, its position moved since
  /// open — by a seek, or by a write through a handle that shares it
  /// (`File::try_clone`, `dup`); or after a patch's first byte, having
  /// written it elsewhere than it was sent — a file opened to append,
  /// which then holds that one byte after the stream. A handle opened on
  /// its own moves no position of the writer's, and its writes are not
  /// seen ([the module](self#the-seek-back)). No more of a patch is written
  /// at the wrong place: the stream holds every page, each FLAC track's
  /// first page patched, or as written at open — stating no total and no
  /// MD5 (see [the module](self#the-seek-back)) — and the error the report
  /// ([`SinkError::report`]). A sink that took the rest of a patch and does
  /// not stand at its end may have torn it, and the error carries no
  /// report.
  #[error("the sink stood at byte {found}, where the stream put it at {expected}")]
  Moved {
    /// Where the writer's bytes put the sink, from its first.
    expected: u64,
    /// Where it stood.
    found: u64,
  },
}

/// A failure of a call that had taken the sink by value, with the sink:
/// the error says why, and the sink is the caller's again
/// ([the module](self)) — and, of a finish that failed after its last
/// page went into the sink, the report ([`Self::report`]).
pub struct SinkError<W> {
  error: WriteError,
  sink: W,
  report: Option<MuxReport>,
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

  /// The report, of a finish that failed after its last page went into
  /// the sink where the sink took the whole stream: every byte of it, and
  /// each FLAC track's first page whole — patched, or as written at open.
  /// That is a failure at the flush, and one at the patches of a sink that
  /// seeks ([`WriteError::Moved`], [`WriteError::Io`]) before it took a
  /// byte of a patch past the first, or after it stood at the patch's
  /// end — the seek back to the stream's end among them. The report is
  /// whole, as [`Writer::finish_into_sink`] hands it back at a good end,
  /// since every track has ended.
  ///
  /// `Some` says what the sink took, not what it delivered: a
  /// [`WriteError::Io`] at a seek, at asking where the sink stands, or at
  /// the flush may be a buffered sink ([`std::io::BufWriter`]) failing to
  /// write out what it holds, and a caller that writes through one treats
  /// it as a stream not delivered
  /// ([the module](self#finishing-and-a-callers-own-errors)).
  ///
  /// `None` of every other failure, after which the sink holds a stream
  /// the caller discards, which may be cut short or torn: a finish that
  /// failed before its last page — a track's end refused, or the sink
  /// failing as the last pages went in — and one that failed after the
  /// sink took a byte of a patch past the first, before it stood at the
  /// patch's end, which may leave the page torn
  /// ([the module](self#the-seek-back)). The entries
  /// the report held by then are not carried, so that a report here says
  /// the sink took the whole stream; a caller that wants them reads
  /// [`Writer::report`] before the finish, and keeps a copy
  /// ([`MuxReport::try_clone`]).
  pub const fn report(&self) -> Option<&MuxReport> {
    self.report.as_ref()
  }

  /// [`Self::report`], taken out: so that a caller keeps it, and the
  /// error and the sink after ([`Self::into_parts`]).
  pub fn take_report(&mut self) -> Option<MuxReport> {
    self.report.take()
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
      .field("report", &self.report)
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

/// How a sink that seeks is sent back.
type SeekFn<W> = fn(&mut W, SeekFrom) -> io::Result<u64>;

/// An Ogg writer: a [`Muxer`], and the sink its pages go to.
pub struct Writer<W> {
  muxer: Muxer,
  sink: W,
  written: u64,
  failed: bool,
  /// How the sink seeks, of a writer opened over one that does
  /// ([`Writer::open_seekable`]).
  seek: Option<SeekFn<W>>,
  /// Where the sink stood at open.
  start: u64,
}

// By hand: a function pointer prints as its address.
impl<W: fmt::Debug> fmt::Debug for Writer<W> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Writer")
      .field("muxer", &self.muxer)
      .field("sink", &self.sink)
      .field("written", &self.written)
      .field("failed", &self.failed)
      .field("seeks", &self.seek.is_some())
      .field("start", &self.start)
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
  /// The sink must write where it is sent. A file opened to append
  /// (`OpenOptions::append`) seeks and does not: it takes a patch's first
  /// byte at its end, which `finish` tells before the other 78 are
  /// written ([`WriteError::Moved`]), leaving that one byte after the
  /// stream. Open it with [`Self::open`].
  pub fn open_seekable(
    mut sink: W,
    tracks: &[Track<'_>],
    options: Options,
  ) -> Result<Self, SinkError<W>> {
    // Judged before the sink is so much as asked where it stands.
    let muxer = match Muxer::open(tracks, options.with_sink(Sink::Seekable)) {
      Ok(muxer) => muxer,
      Err(error) => {
        return Err(SinkError {
          error: error.into(),
          sink,
          report: None,
        });
      }
    };
    match sink.stream_position() {
      Ok(start) => Self::begin(sink, muxer, Some(W::seek), start),
      Err(error) => Err(SinkError {
        error: WriteError::Io(error),
        sink,
        report: None,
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
  /// ([`SinkError`]).
  ///
  /// The sink is written to and never back ([`Sink::Unseekable`],
  /// whatever `options` say of the sink): a FLAC track's first page is
  /// written of its block as handed over, and its stream is held to the
  /// samples the block states. Over a file, [`Self::open_seekable`]
  /// writes the block of the samples the track holds.
  pub fn open(sink: W, tracks: &[Track<'_>], options: Options) -> Result<Self, SinkError<W>> {
    match Muxer::open(tracks, options.with_sink(Sink::Unseekable)) {
      Ok(muxer) => Self::begin(sink, muxer, None, 0),
      Err(error) => Err(SinkError {
        error: error.into(),
        sink,
        report: None,
      }),
    }
  }

  /// Writes the header pages, and answers the writer over the sink.
  fn begin(
    sink: W,
    muxer: Muxer,
    seek: Option<SeekFn<W>>,
    start: u64,
  ) -> Result<Self, SinkError<W>> {
    let mut writer = Self {
      muxer,
      sink,
      written: 0,
      failed: false,
      seek,
      start,
    };
    match writer.drain(|muxer| muxer.headers()) {
      Ok(()) => Ok(writer),
      Err(error) => Err(SinkError {
        error,
        sink: writer.sink,
        report: None,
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

  /// Ends every track still open, writes their last pages — and over a
  /// sink that seeks, each FLAC track's first page again, of what the
  /// track holds ([`Muxer::patches`]) — flushes the sink and hands it
  /// back.
  ///
  /// Where a track's end is refused ([`Muxer::finish`]), or the sink
  /// fails, the sink comes back with the error ([`SinkError`]) — and the
  /// writer is gone: [`Self::end_track`] judges an end without giving it
  /// up. Where it fails after the last page, the sink having taken the
  /// whole stream — at a patch, at the seek back to the stream's end, or
  /// at the flush — the report comes back with them
  /// ([`SinkError::report`]); through a buffered sink, an
  /// [`WriteError::Io`] there may still be a stream not delivered. Where
  /// it fails before the last page, or after the sink took a byte of a
  /// patch past its first, before it stood at the patch's end, the sink
  /// holds a stream the caller discards, which may be cut short or torn,
  /// and no report comes back: the entries known by then are read before
  /// the finish, from [`Self::report`].
  pub fn finish(self) -> Result<W, SinkError<W>> {
    self.finish_into_sink().map(|(sink, _)| sink)
  }

  /// [`Self::finish`], and the report with the sink: what the output
  /// does not hold of what the writer was handed, whole now that every
  /// track has ended ([`MuxReport`]). An error after the last page carries
  /// that report where the sink took the whole stream; one before it, or
  /// one after the sink took a byte of a patch past its first, before it
  /// stood at the patch's end — a stream the caller discards, which may
  /// be cut short or torn — carries none: the entries known by then are
  /// read before, from [`Self::report`].
  pub fn finish_into_sink(mut self) -> Result<(W, MuxReport), SinkError<W>> {
    if let Err(error) = self.drain(|muxer| muxer.finish()) {
      return Err(SinkError {
        error,
        sink: self.sink,
        report: None,
      });
    }
    // Every page is in the sink, and every track ended: the report is
    // whole, and goes with an error where the stream is whole too.
    self.failed = true;
    let ended = self.patch().and_then(|()| {
      let flushed = self.sink.flush();
      self.wrote(flushed).map_err(Unfinished::from)
    });
    let report = self.muxer.into_report();
    match ended {
      Ok(()) => Ok((self.sink, report)),
      Err(Unfinished { error, whole }) => Err(SinkError {
        error,
        sink: self.sink,
        report: whole.then_some(report),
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

  /// Writes the muxer's patches at their places, over a sink that
  /// seeks, and leaves the sink at the stream's end.
  fn patch(&mut self) -> Result<(), Unfinished> {
    let Some(seek) = self.seek else {
      return Ok(());
    };
    let mut patches = self.muxer.patches().peekable();
    if patches.peek().is_none() {
      return Ok(());
    }
    // Before a byte is written back, the sink must stand where the pages
    // end.
    let end = self.start.saturating_add(self.written);
    stands(&mut self.sink, seek, end)?;
    for patch in patches {
      let at = self.start.saturating_add(patch.offset());
      seek(&mut self.sink, SeekFrom::Start(at)).map_err(WriteError::Io)?;
      // A sink may take the seek and write elsewhere all the same: a file
      // opened to append writes at its end, wherever it was sent. So the
      // page's first byte goes first — the `O` of `OggS`, the byte already
      // there — and a sink that took it elsewhere holds one byte past the
      // stream, not a page.
      let (first, rest) = patch.bytes().split_at(1);
      debug_assert_eq!(first, b"O");
      self.sink.write_all(first).map_err(WriteError::Io)?;
      stands(&mut self.sink, seek, at.saturating_add(1))?;
      // The page is as written at open until a byte of the rest is taken.
      // A part of the rest puts the new checksum over the old body, and a
      // reader drops the page — libavformat, opusfile and libvorbisfile
      // refuse the file — so the bytes the sink takes are counted.
      // `Write::write` states: "If an error is returned then no bytes in
      // the buffer were written to this writer." A failure before the
      // first byte of the rest is taken leaves the page whole; any later
      // one, at the rest or where the sink stands after it, may leave it
      // torn — a buffered sink delivers the rest only there — and the
      // stream is not whole.
      write_counted(&mut self.sink, rest).map_err(|(error, taken)| Unfinished {
        error: WriteError::Io(error),
        whole: taken == 0,
      })?;
      stands(
        &mut self.sink,
        seek,
        at.saturating_add(patch.bytes().len() as u64),
      )
      .map_err(|error| Unfinished {
        error,
        whole: false,
      })?;
    }
    seek(&mut self.sink, SeekFrom::Start(end)).map_err(WriteError::Io)?;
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

/// A finish that failed after its last page went into the sink: the
/// error, and whether the stream the sink took is whole — each FLAC
/// track's first page patched, or as written at open.
struct Unfinished {
  error: WriteError,
  whole: bool,
}

impl From<WriteError> for Unfinished {
  /// A failure that left every page whole.
  fn from(error: WriteError) -> Self {
    Self { error, whole: true }
  }
}

/// Writes `bytes` as [`io::Write::write_all`] does — a write interrupted
/// is made again, and one that takes no byte is an error — and of a
/// failure, hands back how many of them the sink took before it.
fn write_counted<W: io::Write>(sink: &mut W, bytes: &[u8]) -> Result<(), (io::Error, usize)> {
  let mut taken = 0;
  while let Some(left) = bytes.get(taken..).filter(|left| !left.is_empty()) {
    match sink.write(left) {
      Ok(0) => return Err((io::ErrorKind::WriteZero.into(), taken)),
      // `Write::write` holds what it took to what it was handed.
      Ok(took) => taken += took.min(left.len()),
      Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
      Err(error) => return Err((error, taken)),
    }
  }
  Ok(())
}

/// Whether a sink that seeks stands at `expected`, from its first byte.
fn stands<W>(sink: &mut W, seek: SeekFn<W>, expected: u64) -> Result<(), WriteError> {
  let found = seek(sink, SeekFrom::Current(0)).map_err(WriteError::Io)?;
  if found != expected {
    return Err(WriteError::Moved { expected, found });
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
