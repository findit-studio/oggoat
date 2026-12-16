//! The laws of the writer over an encoder's own packets: what FFmpeg's
//! encoders hand a muxer — packets, their times, the codec's extradata —
//! written by this crate and read back by FFmpeg's Ogg demuxer, by
//! symphonia and by the `ogg` crate, each of which must find what was
//! written; and held beside FFmpeg's own Ogg of the same packets.
//!
//! Symphonia reads the sound alone: it has a mapping for Opus, Vorbis
//! and FLAC, decodes the last two, and opens no file without one of them.
//! A file of Theora or of VP8 alone is held to FFmpeg and to the `ogg`
//! crate, and the pictures of a file with sound to those two as well.
//!
//! The encoders and FFmpeg's reader are the `ffmpeg` and `ffprobe`
//! programs ([`support::cli`]): a law skips, saying so, where they are
//! absent.
//!
//! # Which reader holds what
//!
//! | reader | what it is asked |
//! |---|---|
//! | RFC 3533, from the bytes (`support::pages`), and the `ogg` crate | every packet, every position, the headers carried |
//! | FFmpeg's demuxer and decoders (`ffprobe`, `framecrc`) | packets, times, durations and key frames; every frame decoded, beside FFmpeg's own file |
//! | libavformat's API after `avformat_find_stream_info` (`ci/readers/avformat.c`) | byte for byte what an application is handed: the extradata, the size, the shape, the rate, the channels, the pre-skip, the clock, every packet's times and bytes, the tags, the pictures and the chapters |
//! | opusfile and libvorbisfile | the file's first stream of their codec: its header, the samples it plays and decodes; its vendor string, its fields and, of opusfile, its pictures |
//! | libFLAC 1.5.0 | every FLAC stream, by its serial number: its STREAMINFO, every sample decoded, the MD5 the block states checked, the samples a seek returns beside the ones played; its vendor string and fields |
//! | symphonia | packets of Opus, Vorbis and FLAC, the samples spanned, and the last two decoded |
//!
//! `hold` holds an encoder's packets to all of them, and
//! `libraries_play` the codecs' own libraries to every file a law writes
//! of sound; `is_handed_back` holds what a header states and what a
//! packet is offered with to libavformat's API. A law named for "every
//! reader" holds each codec to the readers that read it, and no other:
//! symphonia has no Opus decoder and no video mapping, and the `ogg`
//! crate decodes nothing.
//!
//! `OGGOAT_READERS=required` makes an absent FFmpeg, or an absent library
//! reader, a failure rather than a skip.

mod support;

use std::{collections::BTreeMap, io::Cursor, path::Path, time::Duration};

use oggoat::{
  comment::{Chapter, Comment, CommentAt, CommentLoss, CommentRefusal},
  io::{WriteError, Writer},
  mapping::{
    EndRefusal, HeaderRefusal, Packet, PacketRefusal, Placed, flac, opus, theora, vorbis, vp8,
  },
  mux::{Codec, MuxOpenError, MuxRefusal, MuxReport, Muxer, Options, Sink, Track, Uncarried},
  page::{BODY_BYTES_MAX, GranulePosition, LogicalStream, Placement, Serial},
  picture::Picture,
};
use support::{
  RawStream,
  cli::{
    AvPacket, AvRead, AvStream, Demuxed, DemuxedPacket, Encoded, EncodedPacket, EncodedStream,
    LibraryComment, LibraryRead, OpusPicture, ProbedPacket, Tools, tools,
  },
  read_with_ogg_crate,
  synth::{self, base64, sized_block},
};
use symphonia::core::{
  codecs::{CODEC_TYPE_FLAC, CODEC_TYPE_NULL, CODEC_TYPE_OPUS, CODEC_TYPE_VORBIS, DecoderOptions},
  errors::Error as SymphoniaError,
  formats::FormatOptions,
  io::MediaSourceStream,
  meta::MetadataOptions,
  probe::Hint,
};

/// Sound for the audio encoders: a sweep, so that no two packets are the
/// same, of a length that ends inside a frame of every codec here.
const SOUND: &str = "aevalsrc=sin(2*PI*(200+300*t)*t):sample_rate=48000:duration=2.345";
/// The same at the rate of a compact disc.
const SOUND_44K: &str = "aevalsrc=sin(2*PI*(200+300*t)*t):sample_rate=44100:duration=2.345";
/// Pictures for the video encoders, at a rate that is not a whole number.
const PICTURES: &str = "testsrc2=size=160x120:rate=30000/1001:duration=2";
/// Pictures at a whole rate.
const PICTURES_25: &str = "testsrc2=size=160x120:rate=25:duration=2";
/// Pictures enough for libvpx's two passes to place several alternate
/// reference frames among.
const PICTURES_LONG: &str = "testsrc2=size=160x120:rate=25:duration=4";

/// The serial number of a file's track.
fn serial(track: usize) -> u32 {
  0x0660_0000 + track as u32
}

/// The codec of an encoder's stream, made of what it handed over: its
/// extradata, or for VP8, which has none, its picture and its clock.
fn codec(stream: &EncodedStream) -> Codec<'_> {
  let extradata = &stream.extradata[..];
  match stream.codec.as_str() {
    "opus" => Codec::Opus(opus::Head::parse(extradata).expect("libopus's OpusHead")),
    "vorbis" => {
      Codec::Vorbis(vorbis::Headers::from_extradata(extradata).expect("libvorbis's headers"))
    }
    "flac" => Codec::Flac(flac::StreamInfo::from_extradata(extradata).expect("flac's STREAMINFO")),
    "theora" => {
      Codec::Theora(theora::Headers::from_extradata(extradata).expect("libtheora's headers"))
    }
    "vp8" => {
      let (seconds, ticks) = stream.time_base;
      let (width, height) = (
        stream.width.expect("a width"),
        stream.height.expect("a height"),
      );
      let (numerator, denominator) = stream.aspect.unwrap_or((0, 1));
      Codec::Vp8(
        vp8::Header::new(width, height, (ticks, seconds))
          .and_then(|header| header.with_aspect_ratio(numerator, denominator))
          .expect("a VP8 stream"),
      )
    }
    other => panic!("no mapping for {other}"),
  }
}

/// The header packets a mapping opens a stream with.
fn headers(stream: &EncodedStream) -> usize {
  match stream.codec.as_str() {
    "vorbis" | "theora" => 3,
    _ => 2,
  }
}

/// Writes the encoder's packets with this crate, each track's comment
/// `comment`, and answers the file's bytes.
fn mux(encoded: &Encoded, comment: Comment<'_>, options: Options) -> Vec<u8> {
  mux_reported(encoded, comment, options, true).0
}

/// [`mux`], each packet's duration stated only where `timed`, and with
/// the bytes the report of what they do not hold.
fn mux_reported(
  encoded: &Encoded,
  comment: Comment<'_>,
  options: Options,
  timed: bool,
) -> (Vec<u8>, MuxReport) {
  let comments = vec![comment; encoded.streams.len()];
  mux_commented(encoded, &comments, options, timed).expect("a table")
}

/// [`mux_reported`], each track's comment its own — or the refusal of
/// the table.
fn mux_commented(
  encoded: &Encoded,
  comments: &[Comment<'_>],
  options: Options,
  timed: bool,
) -> Result<(Vec<u8>, MuxReport), MuxOpenError> {
  let tracks: Vec<Track<'_>> = encoded
    .streams
    .iter()
    .zip(comments)
    .enumerate()
    .map(|(index, (stream, &comment))| {
      let codec = codec(stream);
      // The clock the mapping gives the stream is the encoder's.
      let rate = codec.tick_rate();
      assert_eq!(
        (rate.seconds, rate.ticks),
        stream.time_base,
        "{}",
        stream.codec
      );
      Track::new(Serial::new(serial(index)), codec).with_comment(comment)
    })
    .collect();
  let mut writer = match Writer::open(Vec::new(), &tracks, options) {
    Ok(writer) => writer,
    Err(error) => match error.error {
      WriteError::Open(refusal) => return Err(refusal),
      error => panic!("the table: {error}"),
    },
  };
  for packet in &encoded.packets {
    let video = matches!(
      encoded.streams[packet.stream].codec.as_str(),
      "theora" | "vp8"
    );
    // FFmpeg states a duration of zero where it does not know one, as
    // libavcodec's libvpx wrapper does of every frame after an alternate
    // reference: a caller says so ([`Packet::without_duration`]).
    let offered = if timed && !(video && packet.duration == 0) {
      Packet::new(&packet.data, packet.pts, packet.duration)
    } else {
      Packet::without_duration(&packet.data, packet.pts)
    };
    if is_flac_trailer(encoded, packet) {
      // FFmpeg's FLAC encoder ends with a packet of no bytes, which
      // carries a STREAMINFO to rewrite: no frame, and refused by name.
      assert!(matches!(
        writer.write(packet.stream, offered),
        Err(WriteError::Refused(MuxRefusal::Packet {
          refusal: PacketRefusal::FlacNotAFrame,
          ..
        }))
      ));
      continue;
    }
    writer
      .write(packet.stream, offered)
      .unwrap_or_else(|error| panic!("an encoder's packet at {}: {error}", packet.pts));
  }
  let written = writer.written();
  let (bytes, report) = writer.finish().expect("an end");
  // A track whose last packet is cut ended at it.
  assert!(bytes.len() as u64 >= written);
  Ok((bytes, report))
}

/// `out`, the pages of a file, every page's checksum made again.
fn resealed(mut out: Vec<u8>) -> Vec<u8> {
  let mut at = 0;
  while at < out.len() {
    assert_eq!(&out[at..at + 4], b"OggS");
    let segments = usize::from(out[at + 26]);
    let body: usize = out[at + 27..at + 27 + segments]
      .iter()
      .map(|&lacing| usize::from(lacing))
      .sum();
    let end = at + 27 + segments + body;
    out[at + 22..at + 26].fill(0);
    let sum = support::checksum(&out[at..end]);
    out[at + 22..at + 26].copy_from_slice(&sum.to_le_bytes());
    at = end;
  }
  out
}

/// `bytes`, each run of `from` in it made `to`, of the same length, and
/// every page's checksum made again: a file this crate would not write,
/// which the readers read as a file.
fn rewritten(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
  assert_eq!(from.len(), to.len());
  let mut out = bytes.to_vec();
  let mut found = 0;
  let mut at = 0;
  while let Some(offset) = out[at..].windows(from.len()).position(|run| run == from) {
    out[at + offset..at + offset + from.len()].copy_from_slice(to);
    at += offset + from.len();
    found += 1;
  }
  assert!(
    found > 0,
    "{} is not in the file",
    String::from_utf8_lossy(from)
  );
  resealed(out)
}

/// The streams of `bytes` by the reader of RFC 3533, in the order of the
/// table — and the `ogg` crate's reading, which must hold the same.
fn read_back(bytes: &[u8]) -> Vec<RawStream> {
  let mut streams = support::streams(&support::pages(bytes));
  let theirs = read_with_ogg_crate(bytes);
  assert_eq!(theirs.len(), streams.len());
  for ((serial, packets), stream) in theirs.iter().zip(&streams) {
    assert_eq!(*serial, stream.serial);
    assert_eq!(packets.len(), stream.packets.len());
    for (theirs, ours) in packets.iter().zip(&stream.packets) {
      assert_eq!(theirs.0, ours.data);
      assert_eq!(theirs.1, ours.granule);
    }
    // The last packet is marked so — or the stream ends on a page of no
    // packet after it (RFC 3533, section 4), as a video track does.
    let ends_apart = stream
      .pages
      .last()
      .is_some_and(|page| page.is_last() && page.segments.is_empty());
    assert!(
      packets.last().expect("a packet").2 || ends_apart,
      "the last packet is marked so"
    );
  }
  streams.sort_by_key(|stream| stream.serial);
  streams
}

/// Whether `packet` is the one of no bytes FFmpeg's FLAC encoder ends
/// with, which FFmpeg's own Ogg writer leaves out too
/// (`ogg_write_packet`, `oggenc.c` 767–772 in FFmpeg 9.0.1).
fn is_flac_trailer(encoded: &Encoded, packet: &EncodedPacket) -> bool {
  packet.data.is_empty() && encoded.streams[packet.stream].codec == "flac"
}

/// The packets of one stream of an encoder's run that are written.
fn packets_of(encoded: &Encoded, stream: usize) -> Vec<&EncodedPacket> {
  encoded
    .packets
    .iter()
    .filter(|packet| packet.stream == stream && !is_flac_trailer(encoded, packet))
    .collect()
}

/// The header packets a file holds of what an encoder handed over, cut
/// out of its extradata by the framing FFmpeg gives it — not by the
/// crate — and changed only as the mapping changes them: `None` for a
/// comment header, which is the track's own
/// (`metadata_and_chapters_read_back`), and for VP8's, which is made of
/// the picture and the clock (`vp8_reads_back_by_every_reader`).
fn carried_headers(stream: &EncodedStream) -> Vec<Option<Vec<u8>>> {
  let extradata = &stream.extradata[..];
  match stream.codec.as_str() {
    // RFC 7845, section 5.1: the OpusHead as the encoder made it, every
    // field, its output gain among them.
    "opus" => vec![Some(extradata.to_vec()), None],
    // FFmpeg's Xiph lacing (`av_xiphlacing`): the count of packets less
    // one, the first two lengths in runs of 255, then the packets.
    "vorbis" => {
      assert_eq!(extradata[0], 2, "three packets");
      let mut at = 1;
      let mut lengths = [0usize; 2];
      for length in &mut lengths {
        while extradata[at] == 255 {
          *length += 255;
          at += 1;
        }
        *length += usize::from(extradata[at]);
        at += 1;
      }
      let identification = extradata[at..at + lengths[0]].to_vec();
      let setup = extradata[at + lengths[0] + lengths[1]..].to_vec();
      vec![Some(identification), None, Some(setup)]
    }
    // FFmpeg's Theora extradata: each header behind its length, in two
    // bytes, most significant first.
    "theora" => {
      let mut packets = Vec::new();
      let mut rest = extradata;
      while let [high, low, tail @ ..] = rest {
        let len = usize::from(*high) << 8 | usize::from(*low);
        packets.push(tail[..len].to_vec());
        rest = &tail[len..];
      }
      assert_eq!(packets.len(), 3, "three packets");
      vec![Some(packets[0].clone()), None, Some(packets[2].clone())]
    }
    // RFC 9639, section 10.1: the mapping's signature, its version 1.0,
    // one header packet after this one, the stream's signature, and the
    // STREAMINFO behind a block header that is not the last's, of 34
    // bytes — every bit of the STREAMINFO handed over, its digest among
    // them.
    "flac" => {
      let info = if extradata.starts_with(b"fLaC") {
        &extradata[8..42]
      } else {
        &extradata[..34]
      };
      let first = [&b"\x7FFLAC\x01\x00\x00\x01fLaC\x00\x00\x00\x22"[..], info].concat();
      vec![Some(first), None]
    }
    _ => vec![None, None],
  }
}

/// **Every packet reads back, byte for byte**: by the reader of RFC 3533
/// and by the `ogg` crate's, each track's headers — those it carries of
/// the encoder's as the encoder handed them ([`carried_headers`]) — and
/// then the encoder's packets, in order, the stream ended on the page of
/// its last.
fn every_packet_reads_back(encoded: &Encoded, ours: &[u8]) {
  let streams = read_back(ours);
  assert_eq!(streams.len(), encoded.streams.len());
  for (index, (read, stream)) in streams.iter().zip(&encoded.streams).enumerate() {
    let written = packets_of(encoded, index);
    let headers = headers(stream);
    assert_eq!(read.serial, serial(index));
    assert_eq!(
      read.packets.len(),
      headers + written.len(),
      "{}",
      stream.codec
    );
    let carried = carried_headers(stream);
    assert_eq!(carried.len(), headers);
    for (nth, (read, carried)) in read.packets.iter().zip(&carried).enumerate() {
      if let Some(carried) = carried {
        assert_eq!(&read.data, carried, "{} header {nth}", stream.codec);
      }
    }
    for (read, written) in read.packets[headers..].iter().zip(&written) {
      assert_eq!(read.data, written.data, "{}", stream.codec);
    }
    assert!(read.ended);
    // The last page holds the last packet — or none, after the page that
    // does: a video track's, and one whose first page of packets is its
    // last, which FFmpeg's reader would time forward.
    let last = read.pages.last().expect("a page");
    let holder = read.packets.last().expect("a packet").last_page;
    assert!(
      last.completed() > 0 || (last.segments.is_empty() && holder + 2 == read.pages.len()),
      "{}: the last page holds the last packet",
      stream.codec
    );
  }
}

/// What FFmpeg's demuxer says of a stream that the writer chose.
fn described(probed: &support::cli::Probed, stream: usize) -> BTreeMap<&'static str, String> {
  let value = &probed.streams()[stream];
  [
    "codec_name",
    "codec_type",
    "sample_rate",
    "channels",
    "channel_layout",
    "width",
    "height",
    "sample_aspect_ratio",
    "r_frame_rate",
    "avg_frame_rate",
    "time_base",
    "start_pts",
    "duration_ts",
    "initial_padding",
  ]
  .into_iter()
  .filter_map(|key| value.get(key).map(|value| (key, value.to_string())))
  .collect()
}

/// **FFmpeg's demuxer reads the file as it reads FFmpeg's own**: the same
/// streams, and packet for packet the same bytes, times, durations and
/// key frames as in FFmpeg's Ogg of the same packets — and, with them,
/// what the encoder stated. It complains of nothing.
fn ffmpeg_reads_it_as_its_own(tools: &Tools, encoded: &Encoded, ours: &Path) {
  ffmpeg_reads_it(tools, encoded, ours, true);
}

/// The stream FFmpeg reads each track of `encoded`'s table as in this
/// writer's file: its place among the streams' first pages, where a
/// Theora track's comes first ([`Muxer::reader_index`]). FFmpeg's own
/// writer keeps the table's order.
fn read_as(encoded: &Encoded) -> Vec<usize> {
  let tracks: Vec<Track<'_>> = encoded
    .streams
    .iter()
    .enumerate()
    .map(|(index, stream)| Track::new(Serial::new(serial(index)), codec(stream)))
    .collect();
  let muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  (0..tracks.len())
    .map(|track| muxer.reader_index(track).expect("a track"))
    .collect()
}

/// [`ffmpeg_reads_it_as_its_own`], the times held to the encoder's only
/// where `as_stated`.
fn ffmpeg_reads_it(tools: &Tools, encoded: &Encoded, ours: &Path, as_stated: bool) {
  let (ours, theirs) = (tools.probe(ours), tools.probe(&encoded.ffmpeg_ogg));
  assert_eq!(ours.complaints, "", "ffprobe complained of the file");
  assert_eq!(ours.streams().len(), encoded.streams.len());
  let read_as = read_as(encoded);
  for (index, stream) in encoded.streams.iter().enumerate() {
    assert_eq!(
      described(&ours, read_as[index]),
      described(&theirs, index),
      "{}: the stream FFmpeg describes",
      stream.codec
    );
    let (read, reference) = (ours.packets_of(read_as[index]), theirs.packets_of(index));
    let written = packets_of(encoded, index);
    assert_eq!(read.len(), written.len(), "{}", stream.codec);
    assert_eq!(read.len(), reference.len(), "{}", stream.codec);
    for (number, ((read, reference), written)) in
      read.iter().zip(&reference).zip(&written).enumerate()
    {
      let context = format!("{} packet {number}", stream.codec);
      assert_eq!(read.data, written.data, "{context}");
      assert_eq!(
        (read.pts, read.duration, read.key),
        (reference.pts, reference.duration, reference.key),
        "{context}: beside FFmpeg's own file"
      );
      if as_stated {
        assert_eq!(
          (read.pts, read.duration),
          (Some(written.pts), Some(written.duration as i64)),
          "{context}: beside what the encoder stated"
        );
      }
      assert_eq!(read.key, written.key, "{context}");
    }
  }
}

/// **FFmpeg decodes the file to what it decodes its own to**: every
/// frame of every stream, by its checksum, with no warning that its own
/// file does not draw.
fn ffmpeg_decodes_it_as_its_own(tools: &Tools, encoded: &Encoded, ours: &Path) {
  let (frames, complaints) = tools.decode(ours);
  let (reference, reference_complaints) = tools.decode(&encoded.ffmpeg_ogg);
  assert!(!frames.is_empty());
  // Each stream's frames, by the table's track: `framecrc` opens each
  // line with the stream's place in the file.
  let by_track = |frames: &str, read_as: &[usize]| {
    let mut tracks = vec![Vec::new(); read_as.len()];
    for line in frames.lines() {
      let (stream, rest) = line.split_once(',').expect("a frame");
      let stream: usize = stream.trim().parse().expect("a stream");
      let track = read_as
        .iter()
        .position(|&read| read == stream)
        .expect("a track");
      tracks[track].push(rest.to_owned());
    }
    tracks
  };
  let table: Vec<usize> = (0..encoded.streams.len()).collect();
  assert_eq!(
    by_track(&frames, &read_as(encoded)),
    by_track(&reference, &table),
    "the decoded frames"
  );
  // Each warning names its context's address, which differs run to run.
  let unaddressed = |complaints: &str| -> String {
    complaints
      .split(" @ 0x")
      .enumerate()
      .map(|(nth, part)| {
        if nth == 0 {
          part
        } else {
          part.trim_start_matches(|c: char| c.is_ascii_hexdigit())
        }
      })
      .collect()
  };
  assert_eq!(
    unaddressed(&complaints),
    unaddressed(&reference_complaints),
    "what FFmpeg warned of"
  );
}

/// One track as symphonia read it: its codec, its sample rate, and its
/// packets' bytes, times and durations.
struct SymphoniaTrack {
  codec: symphonia::core::codecs::CodecType,
  sample_rate: Option<u32>,
  /// The samples it says an encoder put before the first.
  delay: Option<u32>,
  packets: Vec<(Vec<u8>, u64, u64)>,
  /// The frames its decoder made, where the test has one.
  decoded: Option<u64>,
  tags: Vec<(String, String)>,
}

/// Whether symphonia's Ogg reader opens `bytes`.
fn symphonia_opens(bytes: &[u8]) -> bool {
  let source = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
  symphonia::default::get_probe()
    .format(
      Hint::new().with_extension("ogg"),
      source,
      &FormatOptions::default(),
      &MetadataOptions::default(),
    )
    .is_ok()
}

/// Reads `bytes` with symphonia's Ogg reader, and decodes what it has a
/// decoder for.
fn read_with_symphonia(bytes: &[u8]) -> Vec<SymphoniaTrack> {
  let source = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
  let mut probed = symphonia::default::get_probe()
    .format(
      Hint::new().with_extension("ogg"),
      source,
      // Gapless: the samples an encoder's delay and padding add are
      // trimmed, as the stream's positions say.
      &FormatOptions {
        enable_gapless: true,
        ..FormatOptions::default()
      },
      &MetadataOptions::default(),
    )
    .expect("a stream symphonia opens");
  let format = &mut probed.format;
  let tags: Vec<(String, String)> = format
    .metadata()
    .current()
    .map(|revision| {
      revision
        .tags()
        .iter()
        .map(|tag| (tag.key.clone(), tag.value.to_string()))
        .collect()
    })
    .unwrap_or_default();
  let mut ids = Vec::new();
  let mut tracks = Vec::new();
  let mut decoders = Vec::new();
  for track in format.tracks() {
    ids.push(track.id);
    decoders.push(
      symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .ok(),
    );
    tracks.push(SymphoniaTrack {
      codec: track.codec_params.codec,
      sample_rate: track.codec_params.sample_rate,
      delay: track.codec_params.delay,
      packets: Vec::new(),
      decoded: None,
      tags: tags.clone(),
    });
  }
  loop {
    let packet = match format.next_packet() {
      Ok(packet) => packet,
      Err(SymphoniaError::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
        break;
      }
      Err(error) => panic!("symphonia stopped at {error}"),
    };
    let index = ids
      .iter()
      .position(|id| *id == packet.track_id())
      .expect("a track");
    if let Some(decoder) = &mut decoders[index] {
      let decoded = decoder.decode(&packet).expect("a packet symphonia decodes");
      *tracks[index].decoded.get_or_insert(0) += decoded.frames() as u64;
    }
    tracks[index]
      .packets
      .push((packet.buf().to_vec(), packet.ts(), packet.dur()));
  }
  tracks
}

/// **Symphonia reads the audio as written**: each audio track's codec and
/// sample rate, and its packets byte for byte in order; it decodes every
/// Vorbis and FLAC packet; and in a file of one stream its durations and
/// its decoded samples are the encoder's, to the sample — the delay
/// before the first trimmed, and the last packet cut where the stream's
/// last position says.
///
/// In a file of several streams symphonia 0.5 scans the last pages for
/// every stream with one state between them (`scan_stream_end`,
/// `physical.rs` 144–184 in symphonia-format-ogg 0.5.5), so that what it
/// trims of a stream's end depends on the other streams' pages: there the
/// law holds it to the packets' bytes, and to decoding each.
fn symphonia_reads_the_audio(encoded: &Encoded, ours: &[u8]) {
  let audio: Vec<(usize, &EncodedStream)> = encoded
    .streams
    .iter()
    .enumerate()
    .filter(|(_, stream)| stream.sample_rate.is_some())
    .collect();
  if audio.is_empty() {
    // Symphonia opens no file it has no audio mapping for.
    return;
  }
  // Nor Opus of a channel mapping family other than 0 or 1: it opens
  // neither this file nor FFmpeg's own of the same packets.
  if audio
    .iter()
    .all(|(_, stream)| matches!(codec(stream), Codec::Opus(head) if head.mapping_family() > 1))
  {
    let ffmpegs = std::fs::read(&encoded.ffmpeg_ogg).expect("FFmpeg's file");
    assert!(!symphonia_opens(ours) && !symphonia_opens(&ffmpegs));
    return;
  }
  let alone = encoded.streams.len() == 1;
  let tracks = read_with_symphonia(ours);
  // Symphonia lists a stream it has no mapping for under a codec of none.
  let read: Vec<&SymphoniaTrack> = tracks
    .iter()
    .filter(|track| track.codec != CODEC_TYPE_NULL)
    .collect();
  assert_eq!(read.len(), audio.len());
  for (track, (index, stream)) in read.into_iter().zip(audio) {
    let expected = match stream.codec.as_str() {
      "opus" => CODEC_TYPE_OPUS,
      "vorbis" => CODEC_TYPE_VORBIS,
      _ => CODEC_TYPE_FLAC,
    };
    assert_eq!(track.codec, expected);
    // An Opus stream's clock is 48 kHz whatever its input was.
    assert_eq!(
      track.sample_rate,
      Some(stream.time_base.1),
      "{}",
      stream.codec
    );
    let written = packets_of(encoded, index);
    assert_eq!(track.packets.len(), written.len(), "{}", stream.codec);
    for (number, (read, written)) in track.packets.iter().zip(&written).enumerate() {
      assert_eq!(read.0, written.data, "{} packet {number}", stream.codec);
    }
    // The samples: what the encoder's packets span, from the stream's
    // zero to the end of the last.
    let (first, last) = (written[0], written.last().expect("a packet"));
    let samples = (last.pts + last.duration as i64) as u64;
    let spanned: u64 = track.packets.iter().map(|packet| packet.2).sum();
    let context = format!("{}: the durations symphonia gives", stream.codec);
    if stream.codec == "opus" {
      // Symphonia states an Opus stream's pre-skip apart, as the track's
      // delay, and counts it in the durations: together they are the
      // stream's last position (RFC 7845, section 4).
      let pre_skip = (-first.pts) as u64;
      assert_eq!(track.delay, Some(pre_skip as u32), "{}", stream.codec);
      if alone {
        assert_eq!(spanned, samples + pre_skip, "{context}");
      }
    } else if alone {
      assert_eq!(spanned, samples, "{context}");
      assert_eq!(
        track.decoded,
        Some(samples),
        "{}: the samples decoded",
        stream.codec
      );
    } else {
      // Every packet decoded: `read_with_symphonia` stops at the first
      // that does not.
      assert!(track.decoded.is_some(), "{}", stream.codec);
    }
  }
}

/// **Every position FFmpeg's writer states for a packet, this writer
/// states for it**: with a page ended at every packet, each packet's
/// position is on its own page here — and where FFmpeg's own file ends a
/// page on the same packet, the two positions are one.
fn positions_are_ffmpegs(encoded: &Encoded) {
  let options = Options::new().with_page_duration(Duration::from_nanos(1));
  let ours = read_back(&mux(encoded, Comment::new(), options));
  let theirs_bytes = std::fs::read(&encoded.ffmpeg_ogg).expect("FFmpeg's file");
  let theirs = support::streams(&support::pages(&theirs_bytes));
  // FFmpeg draws its serial numbers at random, and writes the streams'
  // first pages in the table's order, as this writer does: the reader
  // has sorted them so.
  let table = 0..encoded.streams.len();
  assert_eq!(theirs.len(), encoded.streams.len());
  let mut compared = 0;
  for (theirs, index) in theirs.iter().zip(table) {
    let stream = &encoded.streams[index];
    let headers = headers(stream);
    let ours = &ours[index].packets[headers..];
    let theirs = &theirs.packets[headers..];
    assert_eq!(ours.len(), theirs.len(), "{}", stream.codec);
    for (number, (ours, theirs)) in ours.iter().zip(theirs).enumerate() {
      assert_eq!(ours.data, theirs.data);
      assert!(
        ours.ends_page,
        "{} packet {number} ends its page here",
        stream.codec
      );
      if theirs.ends_page {
        assert_eq!(
          ours.granule, theirs.granule,
          "{} packet {number}",
          stream.codec
        );
        compared += 1;
      }
    }
  }
  assert!(
    compared >= encoded.streams.len(),
    "{compared} positions compared"
  );
}

/// Holds one encoder run to every law above.
fn hold(tools: &Tools, encoded: &Encoded) {
  let (ours, report) = mux_reported(encoded, Comment::new(), Options::default(), true);
  // What the file does not hold of what the encoder handed over is the
  // comment header in a Vorbis or a Theora encoder's extradata, and
  // nothing else; what opusfile does not open is the first Opus track of
  // a family other than 0 or 1; and what opusfile and libvorbisfile never
  // open is a track after the first of its codec.
  let mut known = Vec::new();
  for (track, stream) in encoded.streams.iter().enumerate() {
    let first = encoded
      .streams
      .iter()
      .position(|other| other.codec == stream.codec)
      == Some(track);
    let comment = |comment: Option<&[u8]>| {
      comment.map(|comment| Uncarried::EncoderComment {
        track,
        bytes: comment.len(),
      })
    };
    // Whether a library opens the codec's first track and no other.
    let (entry, first_alone) = match codec(stream) {
      Codec::Vorbis(headers) => (comment(headers.encoder_comment()), true),
      Codec::Theora(headers) => (comment(headers.encoder_comment()), false),
      Codec::Opus(head) => (
        (first && head.mapping_family() > 1).then_some(Uncarried::OpusFamily {
          track,
          family: head.mapping_family(),
        }),
        true,
      ),
      _ => (None, false),
    };
    known.extend(entry);
    if first_alone && !first {
      known.push(Uncarried::NotFirstOfCodec { track });
    }
  }
  assert_eq!(report.uncarried(), known);
  let path = encoded.dir.path().join("oggoat.ogg");
  std::fs::write(&path, &ours).expect("the file");
  every_packet_reads_back(encoded, &ours);
  ffmpeg_reads_it_as_its_own(tools, encoded, &path);
  ffmpeg_decodes_it_as_its_own(tools, encoded, &path);
  libraries_read_it_as_ffmpegs(tools, encoded, &path);
  libraries_play(tools, &path, &encoder_spans(encoded), "the encoder's times");
  symphonia_reads_the_audio(encoded, &ours);
  positions_are_ffmpegs(encoded);
}

/// **opusfile and libvorbisfile read the file as they read FFmpeg's own
/// Ogg of the same packets**: each opens it — opusfile its first Opus
/// stream, libvorbisfile its first Vorbis stream — finds the stream plays
/// the samples it finds FFmpeg's plays (`op_pcm_total`, `ov_pcm_total`),
/// of the same header, and decodes every one of them, with no hole.
fn libraries_read_it_as_ffmpegs(tools: &Tools, encoded: &Encoded, path: &Path) {
  type Reader = fn(&Tools, &Path) -> Option<LibraryRead>;
  let readers: [(&str, Reader); 2] = [("opus", Tools::opusfile), ("vorbis", Tools::vorbisfile)];
  for (codec, read) in readers {
    if !encoded.streams.iter().any(|stream| stream.codec == codec) {
      continue;
    }
    let (Some(ours), Some(theirs)) = (read(tools, path), read(tools, &encoded.ffmpeg_ogg)) else {
      continue;
    };
    assert_eq!(ours, theirs, "{codec}: ours, then FFmpeg's");
    // A first Opus stream of a family opusfile does not open: both files
    // refused the same.
    let first = encoded
      .streams
      .iter()
      .find(|stream| stream.codec == codec)
      .expect("a stream");
    if let Some((_, refused)) =
      plays(&self::codec(first), [0, 0, 0]).filter(|(_, read)| read.contains_key("refused"))
    {
      assert_eq!(ours, refused, "{codec}: refused");
      continue;
    }
    assert!(!ours.contains_key("refused"), "{codec}: {ours:?}");
    assert_eq!(ours["decoded"], ours["pcm_total"], "{codec}: {ours:?}");
    assert_eq!((ours["holes"], ours["error"]), (0, 0), "{codec}: {ours:?}");
  }
  // libFLAC opens each FLAC stream by its serial number: every one of
  // ours as it reads the one of FFmpeg's in its place, decoded to its
  // end, its MD5 checked.
  let theirs = flac_serials(&encoded.ffmpeg_ogg);
  for (ours, theirs) in flac_serials(path).into_iter().zip(theirs) {
    let (Some(ours), Some(theirs)) = (
      tools.flac(path, ours),
      tools.flac(&encoded.ffmpeg_ogg, theirs),
    ) else {
      continue;
    };
    assert_eq!(ours, theirs, "flac: ours, then FFmpeg's");
    assert_eq!(
      (ours["errors"], ours["ended"], ours["md5_ok"]),
      (0, 1, 1),
      "flac: {ours:?}"
    );
  }
}

/// The serial numbers of the FLAC streams of the file at `path`, in the
/// order of their first pages.
fn flac_serials(path: &Path) -> Vec<u32> {
  let bytes = std::fs::read(path).expect("the file");
  support::pages(&bytes)
    .iter()
    .filter(|page| page.is_first() && page.body.starts_with(b"\x7FFLAC"))
    .map(|page| page.serial)
    .collect()
}

/// What libFLAC reads of a FLAC stream of `info` offered over `span`: what
/// the block states, and every sample offered decoded, with no error, to
/// the stream's end, of the MD5 the block states, where it states one.
fn flac_plays(info: &flac::StreamInfo, [start, _, end]: Span) -> LibraryRead {
  // RFC 9639, section 8.2: the least and the most samples of a block, 16
  // bits each, the least and the most bytes of a frame, 24 each; then the
  // sample rate in 20, the channels less one in 3, and the bits of a
  // sample less one in 5.
  let block = &info.first_packet(1)[17..];
  let word = |at: usize, bytes: usize| {
    let word = block[at..at + bytes].iter();
    word.fold(0, |word, &byte| word << 8 | i64::from(byte))
  };
  LibraryRead::from([
    ("total".to_owned(), info.total_samples() as i64),
    ("channels".to_owned(), i64::from(info.channels())),
    ("rate".to_owned(), i64::from(info.sample_rate())),
    ("bits".to_owned(), (word(12, 2) >> 4 & 0x1F) + 1),
    ("min_block".to_owned(), word(0, 2)),
    ("max_block".to_owned(), word(2, 2)),
    ("min_frame".to_owned(), word(4, 3)),
    ("max_frame".to_owned(), word(7, 3)),
    ("md5_stated".to_owned(), i64::from(info.md5() != [0; 16])),
    ("decoded".to_owned(), end - start),
    ("errors".to_owned(), 0),
    ("ended".to_owned(), 1),
    ("md5_ok".to_owned(), 1),
  ])
}

/// The times a track's packets were offered at, as opusfile and
/// libvorbisfile count a stream: the first packet's start and end, and
/// the last packet's end.
type Span = [i64; 3];

/// The span of packets offered at `times`, each its presentation time
/// and duration.
fn span(times: impl IntoIterator<Item = (i64, u64)>) -> Span {
  let mut times = times.into_iter();
  let (start, duration) = times.next().expect("a packet");
  let first_end = start + duration as i64;
  let end = times
    .last()
    .map_or(first_end, |(pts, duration)| pts + duration as i64);
  [start, first_end, end]
}

/// The tracks of `encoded`, each its codec and the span of its encoder's
/// packets at the encoder's times — what [`mux`] writes.
fn encoder_spans(encoded: &Encoded) -> Vec<(Codec<'_>, Span)> {
  encoded
    .streams
    .iter()
    .enumerate()
    .map(|(track, stream)| {
      let packets = packets_of(encoded, track);
      (
        codec(stream),
        span(packets.iter().map(|packet| (packet.pts, packet.duration))),
      )
    })
    .collect()
}

/// What opusfile or libvorbisfile reads of a stream of `codec` offered
/// over `span`, or `None` of another codec: its header, and as many
/// samples played and decoded, with no hole, as were offered — of Opus,
/// those after its pre-skip (`op_pcm_total`); of Vorbis, those after its
/// first packet, whose block a decoder makes no sample of
/// (`ov_pcm_total`). Of an Opus stream of a channel mapping family other
/// than 0 or 1, opusfile's refusal of the file.
fn plays(codec: &Codec<'_>, [start, first_end, end]: Span) -> Option<(&'static str, LibraryRead)> {
  // opusfile refuses a file whose first Opus stream is of a family other
  // than 0 or 1: `OP_EIMPL` of 255, `OP_EBADHEADER` of another.
  if let Codec::Opus(head) = codec
    && head.mapping_family() > 1
  {
    let refused = if head.mapping_family() == 255 {
      -130
    } else {
      -133
    };
    return Some(("opus", LibraryRead::from([("refused".to_owned(), refused)])));
  }
  let (name, mut read) = match codec {
    Codec::Opus(head) => (
      "opus",
      // RFC 7845, section 5.1: the rate fed to the encoder, the output
      // gain, and of family 1 the streams and the coupled ones among
      // them; of family 0, one stream, coupled where it is stereo.
      LibraryRead::from([
        ("channels".to_owned(), i64::from(head.channels())),
        ("pre_skip".to_owned(), i64::from(head.pre_skip())),
        (
          "input_rate".to_owned(),
          i64::from(u32::from_le_bytes(
            head.packet()[12..16].try_into().expect("a rate"),
          )),
        ),
        (
          "gain".to_owned(),
          i64::from(i16::from_le_bytes(
            head.packet()[16..18].try_into().expect("a gain"),
          )),
        ),
        ("family".to_owned(), i64::from(head.mapping_family())),
        (
          "streams".to_owned(),
          head.packet().get(19).copied().map_or(1, i64::from),
        ),
        (
          "coupled".to_owned(),
          head
            .packet()
            .get(20)
            .copied()
            .map_or(i64::from(head.channels()) - 1, i64::from),
        ),
        (
          "pcm_total".to_owned(),
          end - start - i64::from(head.pre_skip()),
        ),
      ]),
    ),
    Codec::Vorbis(headers) => {
      let bitrate = |at: usize| {
        let bytes = &headers.identification()[at..at + 4];
        i64::from(i32::from_le_bytes(bytes.try_into().expect("a rate")))
      };
      (
        "vorbis",
        LibraryRead::from([
          ("channels".to_owned(), i64::from(headers.channels())),
          ("rate".to_owned(), i64::from(headers.sample_rate())),
          // The Vorbis I specification, 4.2.2: the most, the nominal and the
          // least bits a second, each with a sign.
          ("bitrate_upper".to_owned(), bitrate(16)),
          ("bitrate_nominal".to_owned(), bitrate(20)),
          ("bitrate_lower".to_owned(), bitrate(24)),
          ("pcm_total".to_owned(), end - first_end),
        ]),
      )
    }
    _ => return None,
  };
  let samples = read["pcm_total"];
  read.extend([
    ("decoded".to_owned(), samples),
    ("holes".to_owned(), 0),
    ("error".to_owned(), 0),
  ]);
  Some((name, read))
}

/// **opusfile, libvorbisfile and libFLAC play what was offered**: of the
/// file at `path`, of `tracks` in the table's order, each its codec and
/// the span its packets were offered over, opusfile opens the first Opus
/// track and libvorbisfile the first Vorbis one — each library opens its
/// codec's first stream, and no other — and reads what [`plays`] counts
/// of it; libFLAC opens every FLAC track by its serial number, and reads
/// what [`flac_plays`] counts of it, its MD5 checked.
fn libraries_play(tools: &Tools, path: &Path, tracks: &[(Codec<'_>, Span)], context: &str) {
  let flac = tracks.iter().filter_map(|(codec, span)| match codec {
    Codec::Flac(info) => Some(flac_plays(info, *span)),
    _ => None,
  });
  for (expected, serial) in flac.zip(flac_serials(path)) {
    if let Some(read) = tools.flac(path, serial) {
      assert_eq!(read, expected, "{context}: libFLAC of {}", path.display());
    }
  }
  type Reader = fn(&Tools, &Path) -> Option<LibraryRead>;
  let readers: [(&str, Reader); 2] = [("opus", Tools::opusfile), ("vorbis", Tools::vorbisfile)];
  for (name, read) in readers {
    let Some((_, expected)) = tracks
      .iter()
      .filter_map(|(codec, span)| plays(codec, *span))
      .find(|(codec, _)| *codec == name)
    else {
      continue;
    };
    if let Some(read) = read(tools, path) {
      assert_eq!(read, expected, "{context}: {name} of {}", path.display());
    }
  }
}

/// **Opus, as libopus encodes it, reads back by every reader**: the
/// pre-skip before the first sample, and the last packet cut short where
/// the sound ends inside it (RFC 7845, section 4).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn opus_reads_back_by_every_reader() {
  let law = "opus_reads_back_by_every_reader";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  for arguments in [
    &["-c:a", "libopus", "-b:a", "64k"][..],
    &[
      "-c:a",
      "libopus",
      "-b:a",
      "96k",
      "-ac",
      "2",
      "-frame_duration",
      "60",
    ],
  ] {
    let encoded = tools.encode(&[SOUND], arguments);
    // The encoder's own packets hold what the law is about.
    let packets = &encoded.packets;
    assert!(packets[0].pts < 0, "a pre-skip");
    let last = packets.last().expect("a packet");
    assert!(
      last.duration < packets[0].duration,
      "a last packet cut short"
    );
    hold(&tools, &encoded);
  }
}

/// **An Opus track of no packet beside one of libopus's packets is read
/// as nothing beside them, or refused**: after the other, it is ended and
/// reported, and FFmpeg reads and decodes the other's packets as it does
/// in a file of that track alone, and nothing of it; as the file's first
/// Opus stream, the one opusfile reads, its end is refused by name —
/// opusfile refuses a file whose first Opus stream holds no packet and
/// states a pre-skip — and the writer stays whole, so that a packet
/// written to it mends it. The second Opus track, which opusfile never
/// opens, is reported so from the start ([`Uncarried::NotFirstOfCodec`]).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn an_empty_opus_track_beside_another_is_reported_or_refused() {
  let law = "an_empty_opus_track_beside_another_is_reported_or_refused";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND], &["-c:a", "libopus", "-b:a", "64k"]);
  let stream = &encoded.streams[0];
  let pre_skip = match codec(stream) {
    Codec::Opus(head) => head.pre_skip(),
    _ => unreachable!("an Opus stream"),
  };
  assert!(pre_skip > 0, "libopus states a pre-skip");
  // The encoder's packets on track `full` of `tracks` Opus tracks.
  let opened = |tracks: usize| {
    let table: Vec<Track<'_>> = (0..tracks)
      .map(|track| Track::new(Serial::new(serial(track)), codec(stream)))
      .collect();
    Writer::open(Vec::new(), &table, Options::default()).expect("a table")
  };
  let write_all = |writer: &mut Writer<Vec<u8>>, full: usize| {
    for packet in &encoded.packets {
      writer
        .write(full, Packet::new(&packet.data, packet.pts, packet.duration))
        .expect("an encoder's packet");
    }
  };
  let probed_and_decoded = |name: &str, bytes: &[u8]| {
    let path = encoded.dir.path().join(name);
    std::fs::write(&path, bytes).expect("the file");
    (tools.probe(&path), tools.decode(&path).0)
  };

  // The control: the track alone.
  let mut alone = opened(1);
  write_all(&mut alone, 0);
  let (alone, _) = alone.finish().expect("an end");
  let (alone_read, alone_decoded) = probed_and_decoded("alone.opus", &alone);
  // opusfile opens a file's first Opus stream, and no other.
  let full = span(
    encoded
      .packets
      .iter()
      .map(|packet| (packet.pts, packet.duration)),
  );
  let path = |name: &str| encoded.dir.path().join(name);
  libraries_play(
    &tools,
    &path("alone.opus"),
    &[(codec(stream), full)],
    "alone",
  );

  // An empty track after it: ended, reported, and read as nothing.
  let mut writer = opened(2);
  write_all(&mut writer, 0);
  let (bytes, report) = writer.finish().expect("an end");
  let never = Uncarried::NotFirstOfCodec { track: 1 };
  assert_eq!(
    report.uncarried(),
    [never, Uncarried::NoPackets { track: 1 }]
  );
  let streams = read_back(&bytes);
  assert!(streams.iter().all(|stream| stream.ended));
  assert_eq!(streams[1].packets.len(), 2, "its headers alone");
  let (read, decoded) = probed_and_decoded("second-empty.opus", &bytes);
  assert_eq!(read.streams().len(), 2);
  let packet = |packet: &ProbedPacket| (packet.pts, packet.duration, packet.data.clone());
  assert_eq!(
    read.packets_of(0).iter().map(packet).collect::<Vec<_>>(),
    alone_read
      .packets_of(0)
      .iter()
      .map(packet)
      .collect::<Vec<_>>()
  );
  assert_eq!(read.packets_of(0).len(), encoded.packets.len());
  assert!(read.packets_of(1).is_empty());
  assert_eq!(
    decoded, alone_decoded,
    "the other track's sound, and none of it"
  );
  libraries_play(
    &tools,
    &path("second-empty.opus"),
    &[(codec(stream), full)],
    "an empty track after it",
  );

  // The empty track first: its end is refused by name, by the track's
  // end and by the file's, and the writer stays whole.
  let refused = MuxRefusal::TrackEnd {
    track: 0,
    refusal: oggoat::mapping::EndRefusal::OpusEmpty { pre_skip },
  };
  let mut writer = opened(2);
  write_all(&mut writer, 1);
  let written = writer.written();
  assert!(matches!(
    writer.end_track(0),
    Err(WriteError::Refused(refusal)) if refusal == refused
  ));
  assert!(!writer.muxer().is_failed());
  assert_eq!(writer.written(), written);
  // A packet mends it.
  let first = &encoded.packets[0];
  writer
    .write(0, Packet::new(&first.data, first.pts, first.duration))
    .expect("a packet");
  let (bytes, report) = writer.finish().expect("an end");
  // Written after the other track's, its page leaves late: reported.
  assert_eq!(
    report.uncarried(),
    [never, Uncarried::PagesLate { track: 0 }]
  );
  let (read, _) = probed_and_decoded("first-mended.opus", &bytes);
  assert_eq!(read.packets_of(0).len(), 1);
  assert_eq!(read.packets_of(1).len(), encoded.packets.len());
  let one = span([(first.pts, first.duration)]);
  libraries_play(
    &tools,
    &path("first-mended.opus"),
    &[(codec(stream), one), (codec(stream), full)],
    "the first mended",
  );
  // Refused at the file's end as well.
  let mut writer = opened(2);
  write_all(&mut writer, 1);
  let Err(error) = writer.finish() else {
    panic!("an empty first Opus stream is refused");
  };
  assert!(matches!(
    error.error,
    WriteError::Refused(refusal) if refusal == refused
  ));
}

/// **Opus fed 24 kHz reads at its encoder's instants through mediaio's
/// clock**: libopus fed 24 kHz states its times in 1/24000 — its first
/// packet at −156 for 480 — which the mapping, at 48 kHz, refuses as
/// they are; rescaled by mediaio's own clock (`mediaio::time`, the
/// `mediatime` crate), each end on its own and with no rounding, as
/// `tests/clock.rs` holds the bridge, every packet is taken, FFmpeg reads
/// each at the instant and for the time the encoder stated, as it reads
/// its own file of the same packets, and decodes the same sound.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn opus_fed_24_khz_reads_at_its_instants_through_mediaios_clock() {
  use mediatime::{Rounding, Timebase};
  let law = "opus_fed_24_khz_reads_at_its_instants_through_mediaios_clock";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  let encoded = tools.encode(
    &[SOUND],
    &["-c:a", "libopus", "-b:a", "48k", "-ar", "24000"],
  );
  let stream = &encoded.streams[0];
  assert_eq!(stream.time_base, (1, 24_000));
  let first = &encoded.packets[0];
  assert_eq!((first.pts, first.duration), (-156, 480));
  let codec = codec(stream);
  let rate = codec.tick_rate();
  // The source's timebase, and the mapping's: `seconds / ticks` of a
  // second a tick.
  let (seconds, ticks) = stream.time_base;
  let from = Timebase::new(
    i32::try_from(seconds).expect("seconds"),
    std::num::NonZeroI32::new(i32::try_from(ticks).expect("ticks")).expect("ticks"),
  );
  let to = Timebase::new(
    i32::try_from(rate.seconds).expect("seconds"),
    std::num::NonZeroI32::new(i32::try_from(rate.ticks).expect("ticks")).expect("ticks"),
  );
  let count = |at: i64| {
    from
      .checked_rescale_with(at, to, Rounding::Exact)
      .expect("an instant 48 kHz counts")
  };
  // Directly, the times are refused by name.
  let tracks = [Track::new(Serial::new(serial(0)), codec)];
  let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
  assert!(matches!(
    writer.write(0, Packet::new(&first.data, first.pts, first.duration)),
    Err(WriteError::Refused(MuxRefusal::Packet { .. }))
  ));
  let offered: Vec<(i64, u64)> = encoded
    .packets
    .iter()
    .map(|packet| {
      let start = count(packet.pts);
      let end = count(packet.pts + packet.duration as i64);
      (start, end.abs_diff(start))
    })
    .collect();
  assert_eq!(offered[0], (-312, 960));
  for (packet, &(pts, duration)) in encoded.packets.iter().zip(&offered) {
    writer
      .write(0, Packet::new(&packet.data, pts, duration))
      .unwrap_or_else(|error| panic!("a packet at {pts}: {error}"));
  }
  let (bytes, report) = writer.finish().expect("an end");
  assert!(report.is_empty());
  let path = encoded.dir.path().join("bridged.opus");
  std::fs::write(&path, &bytes).expect("the file");
  libraries_play(
    &tools,
    &path,
    &[(codec, span(offered.iter().copied()))],
    "at 48 kHz",
  );
  let (ours, theirs) = (tools.probe(&path), tools.probe(&encoded.ffmpeg_ogg));
  assert_eq!(ours.complaints, "");
  let (read, reference) = (ours.packets_of(0), theirs.packets_of(0));
  assert_eq!(read.len(), offered.len());
  for (number, ((read, reference), &(pts, duration))) in
    read.iter().zip(&reference).zip(&offered).enumerate()
  {
    assert_eq!(
      (read.pts, read.duration),
      (Some(pts), Some(duration as i64)),
      "packet {number}: beside the encoder's instant, at 48 kHz"
    );
    assert_eq!(
      (read.pts, read.duration),
      (reference.pts, reference.duration),
      "packet {number}: beside FFmpeg's own file"
    );
  }
  assert_eq!(
    tools.decode(&path),
    tools.decode(&encoded.ffmpeg_ogg),
    "the sound FFmpeg decodes of its own file"
  );
}

/// **Vorbis, as libvorbis encodes it, reads back by every reader**: its
/// three headers out of Xiph's lacing, long and short blocks.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn vorbis_reads_back_by_every_reader() {
  let law = "vorbis_reads_back_by_every_reader";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis"]) {
    return;
  }
  for (sound, arguments) in [
    (SOUND_44K, &["-c:a", "libvorbis", "-q:a", "3"][..]),
    (SOUND, &["-c:a", "libvorbis", "-q:a", "6", "-ac", "2"]),
  ] {
    let encoded = tools.encode(&[sound], arguments);
    hold(&tools, &encoded);
  }
}

/// **FLAC, as FFmpeg encodes it, reads back by every reader**: frames of
/// a few thousand bytes, and of tens of thousands, which fill pages.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn flac_reads_back_by_every_reader() {
  let law = "flac_reads_back_by_every_reader";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["flac"]) {
    return;
  }
  for (sound, arguments) in [
    (SOUND_44K, &["-c:a", "flac"][..]),
    // Noise does not compress: each frame of 16 384 stereo samples at 24
    // bits is past a page, and is continued.
    (
      "anoisesrc=sample_rate=96000:duration=1.5:colour=white",
      &[
        "-c:a",
        "flac",
        "-ac",
        "2",
        "-sample_fmt",
        "s32",
        "-frame_size",
        "16384",
      ],
    ),
  ] {
    let encoded = tools.encode(&[sound], arguments);
    hold(&tools, &encoded);
  }
}

/// **A FLAC stream that begins late is refused, as no page carries its
/// start to FFmpeg's reader**: FFmpeg's own writer, given FLAC that
/// begins half a second in, states it — its first page of frames ends
/// 22 050 samples later than from zero — and FFmpeg's own reader reads
/// the stream from zero all the same: its FLAC reader times no page back
/// from its position (`flac_packet`, `oggparseflac.c` 84–108), where its
/// Vorbis and Opus readers do. This writer refuses the stream's first
/// frame by name ([`PacketRefusal::FlacStartsElsewhere`]); the same
/// frames from zero are taken.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_flac_stream_that_begins_late_is_refused() {
  let law = "a_flac_stream_that_begins_late_is_refused";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["flac"]) {
    return;
  }
  let late = tools.encode(&[SOUND_44K], &["-c:a", "flac", "-output_ts_offset", "0.5"]);
  let first = &late.packets[0];
  assert_eq!(first.pts, 22_050, "the encoder's packets begin late");
  // FFmpeg's own file states the start, and its reader reads from zero.
  let pages = support::pages(&std::fs::read(&late.ffmpeg_ogg).expect("FFmpeg's file"));
  let first_page_of_frames = pages
    .iter()
    .find(|page| page.granule > 0)
    .expect("a page of frames");
  let frames_on_it: u64 = late
    .packets
    .iter()
    .take(first_page_of_frames.completed())
    .map(|packet| packet.duration)
    .sum();
  assert_eq!(first_page_of_frames.granule, 22_050 + frames_on_it);
  let probed = tools.probe(&late.ffmpeg_ogg);
  assert_eq!(probed.packets_of(0)[0].pts, Some(0));
  // This writer refuses it by name, and takes it from zero.
  let tracks = [Track::new(Serial::new(serial(0)), codec(&late.streams[0]))];
  let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
  let mut pages = muxer.headers().expect("the header pages");
  while pages.next().is_some() {}
  drop(pages);
  assert_eq!(
    muxer
      .write(0, Packet::new(&first.data, first.pts, first.duration))
      .map(|_| ()),
    Err(MuxRefusal::Packet {
      track: 0,
      refusal: PacketRefusal::FlacStartsElsewhere { pts: 22_050 }
    })
  );
  // The frames, without the packet of no bytes FFmpeg's encoder ends
  // with.
  let frames = Encoded {
    streams: late.streams.clone(),
    packets: late
      .packets
      .iter()
      .filter(|packet| !is_flac_trailer(&late, packet))
      .cloned()
      .collect(),
    ffmpeg_ogg: late.ffmpeg_ogg.clone(),
    dir: tempfile::tempdir().expect("a directory"),
  };
  let times: Vec<(i64, Option<u64>)> = frames
    .packets
    .iter()
    .map(|packet| (packet.pts - 22_050, Some(packet.duration)))
    .collect();
  let (path, _) = write_at(&frames, &times, Options::default(), "from_zero.ogg");
  assert_eq!(tools.probe(&path).packets_of(0)[0].pts, Some(0));
}

/// **A FLAC stream is held to the samples its STREAMINFO states**:
/// FFmpeg's encoder hands its STREAMINFO over stating no length, and
/// states it — 9261 samples, and their checksum — in the block of the
/// file it has finished. Written with that finished block, the encoder's
/// first frame alone is a stream whose end is refused by name
/// ([`EndRefusal::FlacShortOfTotal`]), the track left open, and the rest
/// of the frames mend it. FFmpeg's demuxer reads the whole
/// stream's 9261 samples, FFmpeg decodes 9261 samples whose checksum is
/// the block's, and libFLAC decodes them and finds them of the block's
/// MD5. The first frame alone, written with the block the encoder handed
/// over, which states no length, is taken: FFmpeg reads its 1024 samples,
/// and libFLAC decodes them, the block stating no MD5 to check.
///
/// The first frame alone, of the finished block restated as the
/// refusal's remedy has it ([`flac::StreamInfo::with_total_samples`]) —
/// 1024 samples, and the MD5 zeroed — is taken, and libFLAC decodes its
/// 1024 samples and checks no MD5: `md5_ok`; the second frame after it is
/// past the block's samples ([`PacketRefusal::FlacPastTotal`]). Restated with the finished
/// MD5 kept, which is not of those samples, it is taken too — this crate
/// cannot count an MD5 — and libFLAC finds the samples not of it: the
/// reader checks what the law holds it to. Of no total and the finished
/// MD5, the block is reported ([`Uncarried::FlacMd5WithoutTotal`]), and
/// libFLAC fails it the same.
///
/// Before this law the first frame alone was taken with the finished
/// block, which FFmpeg's demuxer read as 1024 samples where the block
/// states 9261 and the checksum of samples the stream does not hold.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_flac_stream_is_held_to_the_samples_its_streaminfo_states() {
  use std::process::Command;
  let law = "a_flac_stream_is_held_to_the_samples_its_streaminfo_states";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["flac"]) {
    return;
  }
  let sound = "sine=frequency=800:sample_rate=44100:duration=0.21";
  let arguments = ["-sample_fmt", "s16", "-c:a", "flac"];
  let encoded = tools.encode(&[sound], &arguments);
  // The encoder's finished file, whose block states the stream's length.
  let native = encoded.dir.path().join("native.flac");
  let output = Command::new(&tools.ffmpeg)
    .args(["-v", "error", "-y", "-f", "lavfi", "-i", sound])
    .args(arguments)
    .arg(&native)
    .output()
    .expect("ffmpeg runs");
  assert!(output.status.success(), "{output:?}");
  let file = std::fs::read(&native).expect("the encoder's file");
  assert_eq!(
    &file[..8],
    b"fLaC\x00\x00\x00\x22",
    "a STREAMINFO block first"
  );
  let finished = file[8..42].to_vec();
  let frames = packets_of(&encoded, 0);
  let samples: u64 = frames.iter().map(|frame| frame.duration).sum();
  assert_eq!(samples, 9261);
  let handed = flac::StreamInfo::from_extradata(&encoded.streams[0].extradata).expect("a block");
  assert_eq!(handed.total_samples(), 0, "the block handed over");
  let finished = flac::StreamInfo::from_extradata(&finished).expect("the finished block");
  assert_eq!(finished.total_samples(), samples);
  let digest: String = file[26..42]
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect();
  let decoded = |path: &Path| {
    let pcm = |format: &[&str]| {
      let output = Command::new(&tools.ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-c:a", "pcm_s16le"])
        .args(format)
        .arg("-")
        .output()
        .expect("ffmpeg runs");
      assert!(output.status.success(), "{output:?}");
      output.stdout
    };
    let md5 = String::from_utf8(pcm(&["-f", "md5"])).expect("a digest");
    (
      pcm(&["-f", "s16le"]).len() / 2,
      md5.trim().trim_start_matches("MD5=").to_owned(),
    )
  };
  let write = |info: flac::StreamInfo, frames: &[&EncodedPacket], name: &str| {
    let tracks = [Track::new(Serial::new(serial(0)), Codec::Flac(info))];
    let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
    for frame in frames {
      writer
        .write(0, Packet::new(&frame.data, frame.pts, frame.duration))
        .expect("a frame");
    }
    let path = encoded.dir.path().join(name);
    (writer, path)
  };

  // The first frame alone, of the finished block: refused, and mended.
  let (mut writer, path) = write(finished, &frames[..1], "finished.ogg");
  let refused = writer
    .end_track(0)
    .expect_err("a stream short of its block");
  let WriteError::Refused(refused) = refused else {
    panic!("{refused}")
  };
  assert_eq!(
    refused,
    MuxRefusal::TrackEnd {
      track: 0,
      refusal: EndRefusal::FlacShortOfTotal {
        written: 1024,
        total: 9261
      }
    }
  );
  for frame in &frames[1..] {
    writer
      .write(0, Packet::new(&frame.data, frame.pts, frame.duration))
      .expect("the rest of the frames");
  }
  let (bytes, report) = writer.finish().expect("an end");
  assert!(report.is_empty(), "{report:?}");
  std::fs::write(&path, bytes).expect("the file");
  let probed = tools.probe(&path);
  assert_eq!(probed.complaints, "");
  assert_eq!(probed.streams()[0]["duration_ts"].as_i64(), Some(9261));
  assert_eq!(decoded(&path), (9261, digest));
  assert_ne!(finished.md5(), [0; 16]);
  let libflac = |path: &Path| tools.flac(path, serial(0));
  if let Some(read) = libflac(&path) {
    assert_eq!(read, flac_plays(&finished, [0, 1024, 9261]));
  }

  // The first frame alone, of a block, written to the end.
  let alone = |info: flac::StreamInfo, name: &str| {
    let (writer, path) = write(info, &frames[..1], name);
    let (bytes, report) = writer.finish().expect("an end");
    std::fs::write(&path, bytes).expect("the file");
    let probed = tools.probe(&path);
    assert_eq!(probed.complaints, "");
    assert_eq!(probed.streams()[0]["duration_ts"].as_i64(), Some(1024));
    assert_eq!(decoded(&path).0, 1024);
    (path, report)
  };
  // Of the block handed over: taken.
  let (path, report) = alone(handed, "handed.ogg");
  assert!(report.is_empty(), "{report:?}");
  if let Some(read) = libflac(&path) {
    assert_eq!(read, flac_plays(&handed, [0, 1024, 1024]));
  }
  // Of the finished block restated, as the remedy has it: taken, and
  // libFLAC has no MD5 to find the samples otherwise than.
  let restated = finished.with_total_samples(1024, None).expect("a total");
  assert_eq!((restated.total_samples(), restated.md5()), (1024, [0; 16]));
  let (mut writer, _) = write(restated, &frames[..1], "past.ogg");
  assert!(matches!(
    writer.write(0, Packet::new(&frames[1].data, 1024, 1024)),
    Err(WriteError::Refused(MuxRefusal::Packet {
      track: 0,
      refusal: PacketRefusal::FlacPastTotal {
        end: 2048,
        total: 1024
      }
    }))
  ));
  let (path, report) = alone(restated, "restated.ogg");
  assert!(report.is_empty(), "{report:?}");
  if let Some(read) = libflac(&path) {
    assert_eq!(read, flac_plays(&restated, [0, 1024, 1024]));
  }
  // Restated with the finished MD5 kept: taken, and libFLAC finds the
  // samples not of it.
  let stale = finished
    .with_total_samples(1024, Some(finished.md5()))
    .expect("a total");
  let (path, report) = alone(stale, "stale.ogg");
  assert!(report.is_empty(), "{report:?}");
  if let Some(read) = libflac(&path) {
    let mut failed = flac_plays(&stale, [0, 1024, 1024]);
    failed.insert("md5_ok".to_owned(), 0);
    assert_eq!(read, failed);
  }
  // Of no total and the finished MD5: reported, and failed the same.
  let unknown = finished
    .with_total_samples(0, Some(finished.md5()))
    .expect("a total");
  let (path, report) = alone(unknown, "unknown.ogg");
  assert_eq!(
    report.uncarried(),
    [Uncarried::FlacMd5WithoutTotal { track: 0 }]
  );
  if let Some(read) = libflac(&path) {
    let mut failed = flac_plays(&unknown, [0, 1024, 1024]);
    failed.insert("md5_ok".to_owned(), 0);
    assert_eq!(read, failed);
  }
}

/// **Over a file, a FLAC track's first page is restated at the end, of
/// the samples written** ([`Sink::Seekable`], `Writer::open_seekable`).
/// FFmpeg's encoder's stream of 9261 samples is written with its finished
/// block — the total and the MD5, as a caller that knows them hands it
/// over — in pages of 50 ms, and read back by libFLAC, libavformat's API
/// and FFmpeg's decoder:
///
/// - **every frame**: the page restated to the block as handed over.
///   libFLAC reads 9261 samples and finds them of the block's MD5;
///   libavformat hands out the block, MD5 and all, as the stream's
///   extradata, and a duration of 9261; FFmpeg decodes 9261 samples of the
///   encoder's checksum. Nothing is reported.
/// - **the first frame alone**: taken at the end, where over a sink that
///   cannot seek it is refused by name — the page restated to 1024
///   samples and no MD5, and reported by name
///   ([`Uncarried::FlacRestated`]). libFLAC reads 1024 samples and
///   checks no MD5; libavformat hands out that block and 1024; FFmpeg
///   decodes 1024.
/// - **every frame, the file cut off before `finish`** — the writer
///   given up ([`Writer::into_sink`]): the page as written at open, no
///   total and no MD5, and the pages written before the cut. libFLAC
///   reads the samples they hold, to their end, and checks no MD5;
///   libavformat hands out the block of no total and their duration;
///   FFmpeg decodes them.
/// - **every frame of a block stating 2³² + 9261, the file cut off before
///   `finish`** (REVIEW-7, 62): the page as written at open, of no total —
///   none of the total's high bits left. libFLAC and libavformat read a
///   total of 0, as of the cut above.
/// - **a second track of no frame, whose block states an MD5 and a total
///   of 0** (REVIEW-7, 62): its page restated to no MD5, which is
///   reported by name beside the track of no packet
///   ([`Uncarried::NoPackets`]). libFLAC reads it of no MD5, and no
///   sample, and checks none; libavformat hands out that block. The first
///   track reads as of every frame.
///
/// Before this law a caller that did not know the samples at open wrote
/// the block of no total and no MD5, and lost the MD5 of a stream whose
/// every frame came; or the block as handed over, and had a stream of
/// fewer frames refused at its end, the file left unfinished. Before
/// REVIEW-7's cases a writer that left the high bits of a total of 2³² or
/// more in the page written at open, or that kept the MD5 of a track of
/// no frame and a total of 0, passed it.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn over_a_file_a_flac_tracks_streaminfo_is_restated_of_the_samples_written() {
  use std::process::Command;
  let law = "over_a_file_a_flac_tracks_streaminfo_is_restated_of_the_samples_written";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["flac"]) {
    return;
  }
  let sound = "sine=frequency=800:sample_rate=44100:duration=0.21";
  let arguments = ["-sample_fmt", "s16", "-c:a", "flac"];
  let encoded = tools.encode(&[sound], &arguments);
  let native = encoded.dir.path().join("native.flac");
  let output = Command::new(&tools.ffmpeg)
    .args(["-v", "error", "-y", "-f", "lavfi", "-i", sound])
    .args(arguments)
    .arg(&native)
    .output()
    .expect("ffmpeg runs");
  assert!(output.status.success(), "{output:?}");
  let file = std::fs::read(&native).expect("the encoder's file");
  assert_eq!(&file[..8], b"fLaC\x00\x00\x00\x22");
  let finished = flac::StreamInfo::from_extradata(&file[8..42]).expect("the finished block");
  let digest: String = file[26..42]
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect();
  let frames = packets_of(&encoded, 0);
  assert_eq!(finished.total_samples(), 9261);
  assert_ne!(finished.md5(), [0; 16]);
  let options = Options::default().with_page_duration(Duration::from_millis(50));
  let tracks = [Track::new(Serial::new(serial(0)), Codec::Flac(finished))];
  let open = |name: &str, tracks: &[Track<'_>]| {
    let path = encoded.dir.path().join(name);
    let sink = std::fs::File::create(&path).expect("a file");
    let writer = Writer::open_seekable(sink, tracks, options).expect("a table");
    (writer, path)
  };
  let write = |writer: &mut Writer<std::fs::File>, frames: &[&EncodedPacket]| {
    for frame in frames {
      writer
        .write(0, Packet::new(&frame.data, frame.pts, frame.duration))
        .expect("a frame");
    }
  };
  let decoded = |path: &Path| {
    let pcm = |format: &[&str]| {
      let output = Command::new(&tools.ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-c:a", "pcm_s16le"])
        .args(format)
        .arg("-")
        .output()
        .expect("ffmpeg runs");
      assert!(output.status.success(), "{output:?}");
      output.stdout
    };
    let md5 = String::from_utf8(pcm(&["-f", "md5"])).expect("a digest");
    (
      pcm(&["-f", "s16le"]).len() / 2,
      md5.trim().trim_start_matches("MD5=").to_owned(),
    )
  };
  // What every reader reads of a file whose block is `block`, of
  // `samples` samples written.
  let read_as = |path: &Path, block: flac::StreamInfo, samples: i64| {
    if let Some(read) = tools.flac(path, serial(0)) {
      assert_eq!(read, flac_plays(&block, [0, 1024, samples]), "libFLAC");
    }
    if let Some(read) = tools.avformat(path) {
      assert_eq!(read.refused, None);
      let stream = &read.streams[0];
      assert_eq!(stream.codec, "flac");
      assert_eq!(stream.extradata, block.first_packet(1)[17..], "libavformat");
      assert_eq!(
        (stream.start, stream.duration, stream.time_base),
        (0, samples, (1, 44100)),
        "libavformat"
      );
    }
    let bytes = std::fs::read(path).expect("the file");
    let first = &support::pages(&bytes)[0];
    assert_eq!(first.body[17..], block.first_packet(1)[17..], "the page");
    let (count, md5) = decoded(path);
    assert_eq!(count as i64, samples, "FFmpeg's decoder");
    md5
  };

  // Every frame: the block as handed over.
  let (mut writer, path) = open("every.ogg", &tracks);
  write(&mut writer, &frames);
  let (sink, report) = writer.finish().expect("an end");
  drop(sink);
  assert!(report.is_empty(), "{report:?}");
  assert_eq!(read_as(&path, finished, 9261), digest);

  // The first frame alone: the samples written, and no MD5, reported.
  let (mut writer, path) = open("first.ogg", &tracks);
  write(&mut writer, &frames[..1]);
  let (sink, report) = writer.finish().expect("an end");
  drop(sink);
  assert_eq!(
    report.uncarried(),
    [Uncarried::FlacRestated {
      track: 0,
      stated: 9261,
      written: 1024
    }]
  );
  let restated = finished.with_total_samples(1024, None).expect("a total");
  read_as(&path, restated, 1024);

  // Every frame, the file cut off before its end: the block of no total.
  let cut = |name: &str, tracks: &[Track<'_>]| {
    let (mut writer, path) = open(name, tracks);
    write(&mut writer, &frames);
    drop(writer.into_sink());
    let bytes = std::fs::read(&path).expect("the file");
    let pages = support::pages(&bytes);
    let samples = pages.last().expect("a page").granule as i64;
    assert!(
      pages.len() > 3 && (1024..9261).contains(&samples),
      "{samples}"
    );
    (path, samples)
  };
  let (path, samples) = cut("cut.ogg", &tracks);
  let unknown = finished.with_total_samples(0, None).expect("a total");
  read_as(&path, unknown, samples);

  // A block of a total of 2³² or more, cut off so: no total, of none of
  // its bits.
  let large = finished
    .with_total_samples((1 << 32) + 9261, Some(finished.md5()))
    .expect("a total");
  let (path, samples) = cut(
    "large.ogg",
    &[Track::new(Serial::new(serial(0)), Codec::Flac(large))],
  );
  read_as(&path, unknown, samples);

  // A second track of no frame, whose block states an MD5 and no total:
  // restated to no MD5, and reported.
  let stated = finished
    .with_total_samples(0, Some(finished.md5()))
    .expect("a total");
  let both = [
    Track::new(Serial::new(serial(0)), Codec::Flac(finished)),
    Track::new(Serial::new(serial(1)), Codec::Flac(stated)),
  ];
  let (mut writer, path) = open("empty.ogg", &both);
  write(&mut writer, &frames);
  let (sink, report) = writer.finish().expect("an end");
  drop(sink);
  // The readers first, then the page's bytes, then the report.
  if let Some(read) = tools.flac(&path, serial(0)) {
    assert_eq!(read, flac_plays(&finished, [0, 1024, 9261]), "libFLAC");
  }
  if let Some(read) = tools.flac(&path, serial(1)) {
    assert_eq!(read, flac_plays(&unknown, [0, 0, 0]), "libFLAC");
  }
  if let Some(read) = tools.avformat(&path) {
    assert_eq!(read.refused, None);
    let blocks: Vec<&[u8]> = read
      .streams
      .iter()
      .map(|stream| &stream.extradata[..])
      .collect();
    let (whole, empty) = (finished.first_packet(1), unknown.first_packet(1));
    assert_eq!(blocks, [&whole[17..], &empty[17..]], "libavformat");
  }
  let bytes = std::fs::read(&path).expect("the file");
  let pages = support::pages(&bytes);
  let firsts: Vec<(u32, &[u8])> = pages
    .iter()
    .filter(|page| page.is_first())
    .map(|page| (page.serial, &page.body[17..]))
    .collect();
  assert_eq!(
    firsts,
    [
      (serial(0), &finished.first_packet(1)[17..]),
      (serial(1), &unknown.first_packet(1)[17..])
    ],
    "the pages"
  );
  assert_eq!(
    report.uncarried(),
    [
      Uncarried::NoPackets { track: 1 },
      Uncarried::FlacRestated {
        track: 1,
        stated: 0,
        written: 0
      }
    ]
  );

  // Over a sink that cannot seek, the first frame alone is refused at its
  // end, as the block handed over states 9261.
  let tracks = [Track::new(Serial::new(serial(0)), Codec::Flac(finished))];
  let mut writer =
    Writer::open(Vec::new(), &tracks, options.with_sink(Sink::Seekable)).expect("a table");
  writer
    .write(0, Packet::new(&frames[0].data, 0, 1024))
    .expect("a frame");
  assert!(matches!(
    writer.end_track(0),
    Err(WriteError::Refused(MuxRefusal::TrackEnd {
      track: 0,
      refusal: EndRefusal::FlacShortOfTotal {
        written: 1024,
        total: 9261
      }
    }))
  ));
}

/// Tones of six channels, in FFmpeg's order of 5.1 — front left and
/// right, centre, low frequencies, back left and right — each its own.
const TONES_51: [u32; 6] = [300, 500, 800, 60, 1300, 2100];

/// **Mapped Opus channels read back each in its place**: libopus's 5.1
/// of a tone a channel ([`TONES_51`]), mapping family 1 — four streams,
/// two of them coupled, and the channels mapped `[0, 4, 1, 2, 3, 5]`.
/// The header is written as handed over, map and all, and held to every
/// reader as FFmpeg's own Ogg of the same packets is (`hold`); and FFmpeg
/// decodes each channel to its own tone, the strongest of the six in it.
///
/// Before this law no law wrote a mapped stream of distinct channels:
/// a writer that swapped two entries of the map passed every law, and
/// changed the sound decoded.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn mapped_opus_channels_read_back_each_in_its_place() {
  let law = "mapped_opus_channels_read_back_each_in_its_place";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  let tones: Vec<String> = TONES_51
    .iter()
    .map(|tone| format!("sin(2*PI*{tone}*t)"))
    .collect();
  let sound = format!(
    "aevalsrc={}:channel_layout=5.1:sample_rate=48000:duration=1",
    tones.join("|")
  );
  let encoded = tools.encode(&[&sound], &["-c:a", "libopus", "-b:a", "256k"]);
  let extradata = &encoded.streams[0].extradata;
  // Family 1 of six channels: four streams, two coupled, and the map.
  assert_eq!(extradata[9], 6);
  assert_eq!(&extradata[18..], &[1, 4, 2, 0, 4, 1, 2, 3, 5]);
  hold(&tools, &encoded);
  let path = encoded.dir.path().join("oggoat.ogg");
  let written = read_back(&std::fs::read(&path).expect("the file"));
  assert_eq!(&written[0].packets[0].data, extradata, "the OpusHead");
  // Each channel decoded is its own tone: by Goertzel's measure of each
  // of the six frequencies, its own is the strongest.
  let output = std::process::Command::new(&tools.ffmpeg)
    .args(["-v", "error", "-i"])
    .arg(&path)
    .args(["-c:a", "pcm_s16le", "-f", "s16le", "-"])
    .output()
    .expect("ffmpeg runs");
  assert!(output.status.success(), "{output:?}");
  let samples: Vec<i16> = output
    .stdout
    .as_chunks::<2>()
    .0
    .iter()
    .map(|&pair| i16::from_le_bytes(pair))
    .collect();
  let frames = samples.len() / 6;
  assert!(frames >= 40_000, "{frames} frames");
  let power = |channel: usize, tone: u32| {
    let coefficient = 2.0 * (2.0 * std::f64::consts::PI * f64::from(tone) / 48_000.0).cos();
    let (mut before, mut last) = (0.0, 0.0);
    for frame in 0..frames {
      let next = f64::from(samples[frame * 6 + channel]) + coefficient * last - before;
      before = last;
      last = next;
    }
    last * last + before * before - coefficient * last * before
  };
  for (channel, &own) in TONES_51.iter().enumerate() {
    let strongest = TONES_51
      .iter()
      .copied()
      .max_by(|&a, &b| power(channel, a).total_cmp(&power(channel, b)))
      .expect("a tone");
    assert_eq!(strongest, own, "channel {channel}");
  }
}

/// **Opus of every channel mapping family libopus encodes reads as each
/// reader opens it**: libopus's packets of one channel under families 0,
/// 2 and 255, each header written as the encoder handed it over. FFmpeg's
/// demuxer reads every packet as it reads FFmpeg's own Ogg of them, and
/// FFmpeg decodes each family as it decodes its own; opusfile plays the
/// family-0 stream, and refuses the other two files as it refuses
/// FFmpeg's own — `OP_EBADHEADER` of 2, `OP_EIMPL` of 255 — which the
/// report names ([`Uncarried::OpusFamily`]). symphonia, which maps no
/// other family either, opens neither those files nor FFmpeg's own. Of
/// family 0 nothing is reported.
///
/// Before this law the other two families were written with nothing
/// reported, and opusfile refused them.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn opus_of_every_channel_family_reads_as_each_reader_opens_it() {
  let law = "opus_of_every_channel_family_reads_as_each_reader_opens_it";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  for family in [0u8, 2, 255] {
    let encoded = tools.encode(
      &[SOUND],
      &[
        "-c:a",
        "libopus",
        "-b:a",
        "64k",
        "-mapping_family",
        &family.to_string(),
      ],
    );
    let Codec::Opus(head) = codec(&encoded.streams[0]) else {
      panic!("an Opus stream")
    };
    assert_eq!(head.mapping_family(), family);
    assert_eq!(head.channels(), 1);
    let (_, report) = mux_reported(&encoded, Comment::new(), Options::default(), true);
    let reported = [Uncarried::OpusFamily { track: 0, family }];
    assert_eq!(
      report.uncarried(),
      if family == 0 { &[][..] } else { &reported },
      "family {family}"
    );
    // Every reader, opusfile held to its refusal ([`plays`]).
    hold(&tools, &encoded);
    let path = encoded.dir.path().join("oggoat.ogg");
    let read = tools.opusfile(&path);
    if let Some(read) = read {
      assert_eq!(
        read.get("refused").copied(),
        match family {
          0 => None,
          2 => Some(-133),
          _ => Some(-130),
        },
        "family {family}: {read:?}"
      );
    }
  }
}

/// **Every field of a header handed over is written as it was handed
/// over**: libopus's OpusHead with an output gain set — which FFmpeg
/// applies, so the sound decoded changes with it — and FFmpeg's FLAC
/// STREAMINFO with a digest set, each set here, outside the writer, and
/// each read back byte for byte ([`carried_headers`]).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn every_field_of_a_header_handed_over_reads_back() {
  let law = "every_field_of_a_header_handed_over_reads_back";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "flac"]) {
    return;
  }
  // RFC 7845, section 5.1: the output gain, in steps of 1/256 dB, at
  // bytes 16 and 17, least significant first.
  let mut opus = tools.encode(&[SOUND], &["-c:a", "libopus", "-b:a", "64k"]);
  let plain = mux(&opus, Comment::new(), Options::default());
  let plain_path = opus.dir.path().join("plain.opus");
  std::fs::write(&plain_path, &plain).expect("the file");
  libraries_play(&tools, &plain_path, &encoder_spans(&opus), "no gain");
  for gain in [-6 * 256i16, 3 * 256 + 1] {
    opus.streams[0].extradata[16..18].copy_from_slice(&gain.to_le_bytes());
    let ours = mux(&opus, Comment::new(), Options::default());
    every_packet_reads_back(&opus, &ours);
    let path = opus.dir.path().join("gain.opus");
    std::fs::write(&path, &ours).expect("the file");
    libraries_play(
      &tools,
      &path,
      &encoder_spans(&opus),
      &format!("gain {gain}"),
    );
    // FFmpeg applies the gain: the sound decoded is not the plain one's.
    assert_ne!(
      tools.decode(&path).0,
      tools.decode(&plain_path).0,
      "gain {gain}"
    );
  }

  // RFC 9639, section 8.2: the MD5 digest of the samples, the
  // STREAMINFO's last 16 bytes, which FFmpeg's encoder hands over as
  // zeros and rewrites at its end.
  let mut flac = tools.encode(&[SOUND_44K], &["-c:a", "flac"]);
  let extradata = &mut flac.streams[0].extradata;
  let at = if extradata.starts_with(b"fLaC") {
    8 + 18
  } else {
    18
  };
  let digest: Vec<u8> = (1..=16).map(|byte| byte * 15).collect();
  extradata[at..at + 16].copy_from_slice(&digest);
  let ours = mux(&flac, Comment::new(), Options::default());
  every_packet_reads_back(&flac, &ours);
  assert!(ours.windows(16).any(|bytes| bytes == digest));
}

/// **Sound that states no duration is written as the samples it holds**:
/// a caller whose packets carry a time and no duration — an encoder's
/// may — is handed positions made of the packets' own bytes, and never
/// of a duration it did not have. Beside the same packets written with
/// the encoder's durations:
///
/// - every position is the same, up to the last packet's;
/// - the last packet's is the same where the encoder's duration was the
///   packet's whole, and past it by what the encoder cut where it was
///   not: nothing says the stream ends inside its last packet, and it is
///   written whole;
/// - FFmpeg and symphonia decode as many samples as the last position
///   states: the positions are those of the frames in the file.
///
/// The video mappings count a frame that states no duration as the one
/// frame it is: their files are the same, byte for byte.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn sound_that_states_no_duration_is_written_as_its_samples() {
  let law = "sound_that_states_no_duration_is_written_as_its_samples";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(
    law,
    &["libopus", "libvorbis", "flac", "libtheora", "libvpx"],
  ) {
    return;
  }
  let each = Options::new().with_page_duration(Duration::from_nanos(1));
  let runs: [(&str, &[&str], bool); 4] = [
    (SOUND, &["-c:a", "libopus", "-b:a", "64k"], true),
    (
      SOUND,
      &["-c:a", "libopus", "-frame_duration", "60", "-ac", "2"],
      true,
    ),
    (SOUND_44K, &["-c:a", "libvorbis", "-q:a", "3"], true),
    (SOUND_44K, &["-c:a", "flac"], false),
  ];
  for (sound, arguments, cut) in runs {
    let encoded = tools.encode(&[sound], arguments);
    let codec = encoded.streams[0].codec.as_str();
    let headers = headers(&encoded.streams[0]);
    let written = packets_of(&encoded, 0);
    let (first, last) = (written[0], written[written.len() - 1]);
    let (timed, _) = mux_reported(&encoded, Comment::new(), each, true);
    let (bare, report) = mux_reported(&encoded, Comment::new(), each, false);
    // The report is of the headers alone: no packet's time was passed
    // over.
    assert!(
      report
        .uncarried()
        .iter()
        .all(|entry| matches!(entry, Uncarried::EncoderComment { .. })),
      "{codec}: {report:?}"
    );
    let (timed, read) = (read_back(&timed), read_back(&bare));
    let (timed, read) = (&timed[0].packets[headers..], &read[0].packets[headers..]);
    assert_eq!(read.len(), written.len(), "{codec}");
    assert_eq!(timed.len(), written.len(), "{codec}");
    let end = read.len() - 1;
    for (number, (read, timed)) in read.iter().zip(timed).enumerate() {
      assert_eq!(read.data, timed.data, "{codec} packet {number}");
      assert!(read.ends_page && timed.ends_page, "{codec} packet {number}");
      if number < end {
        assert_eq!(read.granule, timed.granule, "{codec} packet {number}");
      }
    }
    // The encoder's own last packet holds what the law is about: cut
    // short, or stating its own length.
    let whole = read[end].granule - read[end - 1].granule;
    if cut {
      assert!(last.duration < whole, "{codec}: a last packet cut short");
      assert_eq!(
        timed[end].granule + (whole - last.duration),
        read[end].granule,
        "{codec}"
      );
    } else {
      assert_eq!(last.duration, whole, "{codec}");
      assert_eq!(timed[end].granule, read[end].granule, "{codec}");
    }
    if codec == "opus" {
      // The packet's own first byte, by RFC 6716.
      assert_eq!(whole, support::opus_samples(&last.data));
      assert_eq!(
        support::opus_rules(&read_back(&bare)[0]),
        Ok((0, read[end].granule))
      );
    }

    // The readers: as many samples decoded as the last position states,
    // after what the encoder put before the first.
    let before = if codec == "opus" { -first.pts } else { 0 } as u64;
    let samples = read[end].granule - before;
    let path = encoded.dir.path().join("bare.ogg");
    std::fs::write(&path, &bare).expect("the file");
    // Offered from the first packet's time, and read to the last
    // position.
    let offered = [first.pts, first.pts + first.duration as i64, samples as i64];
    libraries_play(
      &tools,
      &path,
      &[(crate::codec(&encoded.streams[0]), offered)],
      codec,
    );
    let probed = tools.probe(&path);
    assert_eq!(probed.complaints, "", "{codec}: ffprobe complained");
    let read_by_ffmpeg = probed.packets_of(0);
    assert_eq!(read_by_ffmpeg.len(), written.len(), "{codec}");
    for (number, (read, written)) in read_by_ffmpeg.iter().zip(&written).enumerate() {
      assert_eq!(read.data, written.data, "{codec} packet {number}");
      if number < end {
        assert_eq!(
          (read.pts, read.duration),
          (Some(written.pts), Some(written.duration as i64)),
          "{codec} packet {number}: the times FFmpeg reads are the encoder's"
        );
      }
    }
    let (frames, complaints) = tools.decode(&path);
    assert_eq!(complaints, "", "{codec}: what FFmpeg warned of");
    let decoded: u64 = frames
      .lines()
      .map(|line| {
        // `stream, dts, pts, duration, size, checksum`
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        fields[3].parse::<u64>().expect("a frame's samples")
      })
      .sum();
    assert_eq!(decoded, samples, "{codec}: the samples FFmpeg decodes");
    let tracks = read_with_symphonia(&bare);
    let spanned: u64 = tracks[0].packets.iter().map(|packet| packet.2).sum();
    assert_eq!(
      spanned, read[end].granule,
      "{codec}: the durations symphonia gives"
    );
    if codec != "opus" {
      assert_eq!(
        tracks[0].decoded,
        Some(samples),
        "{codec}: the samples symphonia decodes"
      );
    }
  }

  for (pictures, arguments) in [
    (
      PICTURES,
      &["-c:v", "libtheora", "-q:v", "5", "-g", "12"][..],
    ),
    (PICTURES_25, &["-c:v", "libvpx", "-b:v", "300k", "-g", "10"]),
  ] {
    let encoded = tools.encode(&[pictures], arguments);
    let (timed, _) = mux_reported(&encoded, Comment::new(), Options::default(), true);
    let (bare, _) = mux_reported(&encoded, Comment::new(), Options::default(), false);
    assert_eq!(timed, bare, "{}", encoded.streams[0].codec);
  }
}

/// **Theora, as libtheora encodes it, reads back by every reader**: key
/// frames and the frames between, at a rate that is not a whole number.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn theora_reads_back_by_every_reader() {
  let law = "theora_reads_back_by_every_reader";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora"]) {
    return;
  }
  let encoded = tools.encode(&[PICTURES], &["-c:v", "libtheora", "-q:v", "5", "-g", "12"]);
  assert!(encoded.packets.iter().any(|packet| !packet.key));
  hold(&tools, &encoded);
}

/// **A Theora header as long as FFmpeg's reader keeps decodes as a short
/// one does, and one longer is refused**: FFmpeg hands its decoder the
/// headers each behind a 16-bit length (`theora_header`,
/// `oggparsetheora.c` 131–142). A comment header of 65 535 bytes gives
/// every picture a short one gives, with nothing said of it; a setup
/// header as long — the encoder's, and zeros after it — gives them too,
/// the decoder saying only that it left the zeros unread. Of 65 536, the
/// table is refused by name, and the sink has no byte; a setup header so
/// long is refused where the headers are made (`theora::Headers::new`,
/// in its own law).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_theora_header_is_as_long_as_ffmpegs_reader_keeps() {
  let law = "a_theora_header_is_as_long_as_ffmpegs_reader_keeps";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora"]) {
    return;
  }
  let encoded = tools.encode(&[PICTURES], &["-c:v", "libtheora", "-q:v", "5", "-g", "12"]);
  // A comment whose header packet — `\x81theora` and the comment — is
  // `bytes` long.
  let empty = Comment::new()
    .with_fields(&[("C", "")])
    .encoded_len()
    .expect("a comment");
  let value = |bytes: usize| "c".repeat(bytes - theora::COMMENT_PREFIX.len() - empty);
  let decoded = |comment: Comment<'_>, name: &str| {
    let ours = mux(&encoded, comment, Options::default());
    let path = encoded.dir.path().join(name);
    std::fs::write(&path, &ours).expect("the file");
    tools.decode(&path)
  };
  let short = decoded(Comment::new().with_fields(&[("C", "c")]), "short.ogv");
  let longest = value(65_535);
  let fields = [("C", longest.as_str())];
  let long = Comment::new().with_fields(&fields);
  assert_eq!(
    long
      .encoded_len()
      .map(|len| len + theora::COMMENT_PREFIX.len()),
    Ok(65_535)
  );
  let (frames, complaints) = decoded(long, "long.ogv");
  assert_eq!(frames.lines().count(), encoded.packets.len());
  assert_eq!(
    (frames.as_str(), complaints.as_str()),
    (short.0.as_str(), "")
  );

  let Codec::Theora(headers) = codec(&encoded.streams[0]) else {
    panic!("a Theora stream")
  };
  let mut setup = headers.setup().to_vec();
  setup.resize(65_535, 0);
  let padded = theora::Headers::new(headers.identification(), &setup).expect("a setup header");
  let track = [Track::new(Serial::new(serial(0)), Codec::Theora(padded))];
  let mut writer = Writer::open(Vec::new(), &track, Options::default()).expect("a table");
  for packet in &encoded.packets {
    writer
      .write(0, Packet::new(&packet.data, packet.pts, packet.duration))
      .expect("a frame");
  }
  let (bytes, _) = writer.finish().expect("an end");
  let path = encoded.dir.path().join("long-setup.ogv");
  std::fs::write(&path, bytes).expect("the file");
  let (frames, complaints) = tools.decode(&path);
  assert_eq!(frames, short.0);
  // The decoder keeps all of it, and says that the zeros were left over.
  assert!(
    !complaints.is_empty()
      && complaints
        .lines()
        .all(|line| line.contains("bits left in packet 82")),
    "{complaints}"
  );

  let past = value(65_536);
  let fields = [("C", past.as_str())];
  let track = [
    Track::new(Serial::new(serial(0)), codec(&encoded.streams[0]))
      .with_comment(Comment::new().with_fields(&fields)),
  ];
  let refused = Writer::open(Vec::new(), &track, Options::default()).expect_err("refused");
  assert!(refused.sink.is_empty());
  assert!(
    matches!(
      refused.error,
      WriteError::Open(MuxOpenError::Header {
        track: 0,
        refusal: HeaderRefusal::TheoraHeaderTooLong { bytes: 65_536 }
      })
    ),
    "{refused}"
  );
}

/// **A comment past a page decodes as a short one does**: a Vorbis or a
/// FLAC comment of 131 000 bytes is continued across pages that
/// state zero, as their mappings have every header page do (Vorbis I,
/// Appendix A.2; RFC 9639, section 10.1), and FFmpeg decodes every frame
/// to what it does beside a short comment, with nothing said of it, and
/// symphonia reads the sound as written.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_comment_past_a_page_decodes_as_a_short_one_does() {
  let law = "a_comment_past_a_page_decodes_as_a_short_one_does";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis", "flac"]) {
    return;
  }
  let words = "p".repeat(131_000);
  for arguments in [&["-c:a", "libvorbis", "-q:a", "3"][..], &["-c:a", "flac"]] {
    let encoded = tools.encode(&[SOUND_44K], arguments);
    let decoded = |value: &str, name: &str| {
      let fields = [("LYRICS", value)];
      let ours = mux(
        &encoded,
        Comment::new().with_fields(&fields),
        Options::default(),
      );
      let path = encoded.dir.path().join(name);
      std::fs::write(&path, &ours).expect("the file");
      libraries_play(&tools, &path, &encoder_spans(&encoded), name);
      (ours, tools.decode(&path))
    };
    let (_, short) = decoded("p", "short.ogg");
    let (ours, (frames, complaints)) = decoded(&words, "long.ogg");
    let pages = support::pages(&ours);
    let headers = headers(&encoded.streams[0]);
    let mut header_pages = 0;
    for page in pages
      .iter()
      .take_while(|page| page.completed() == 0 || page.granule == 0)
    {
      if page.completed() == 0 {
        assert_eq!(page.granule, 0, "{arguments:?} page {}", page.sequence);
        header_pages += 1;
      }
    }
    assert!(header_pages >= 2, "{arguments:?}: {headers} headers");
    assert_eq!(
      (frames, complaints.as_str()),
      (short.0, ""),
      "{arguments:?}"
    );
    symphonia_reads_the_audio(&encoded, &ours);
  }
}

/// **A VP8 pixel aspect ratio is read as stated, or refused**: libvpx's
/// frames written with a ratio of 4:3, and with none — `0:1`, as FFmpeg
/// writes one it does not know; FFmpeg's demuxer reads 4:3, and a ratio
/// not known (`N/A`). A ratio of 2:0 — a numerator over nothing, which
/// FFmpeg's reader takes for a ratio not known too — is refused by name
/// ([`HeaderRefusal::Vp8AspectOverZero`]).
///
/// Before this law 2:0 was taken, and read as `N/A`: its numerator lost.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_vp8_aspect_ratio_is_read_as_stated_or_refused() {
  let law = "a_vp8_aspect_ratio_is_read_as_stated_or_refused";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvpx"]) {
    return;
  }
  let encoded = tools.encode(
    &["testsrc2=size=160x120:rate=25:duration=0.2"],
    &["-c:v", "libvpx", "-b:v", "300k"],
  );
  let header = vp8::Header::new(160, 120, (25, 1)).expect("a header");
  assert_eq!(
    header.with_aspect_ratio(2, 0),
    Err(HeaderRefusal::Vp8AspectOverZero { numerator: 2 })
  );
  // FFprobe's JSON states no ratio it does not know, where its text
  // prints `N/A`.
  for ((numerator, denominator), read) in [((4, 3), Some("4:3")), ((0, 1), None)] {
    let header = header
      .with_aspect_ratio(numerator, denominator)
      .expect("a ratio");
    let tracks = [Track::new(Serial::new(serial(0)), Codec::Vp8(header))];
    let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
    for packet in packets_of(&encoded, 0) {
      writer
        .write(0, Packet::new(&packet.data, packet.pts, 1))
        .expect("a frame");
    }
    let (bytes, _) = writer.finish().expect("an end");
    let path = encoded
      .dir
      .path()
      .join(format!("aspect-{numerator}-{denominator}.ogg"));
    std::fs::write(&path, bytes).expect("the file");
    let probed = tools.probe(&path);
    assert_eq!(probed.complaints, "", "{numerator}:{denominator}");
    assert_eq!(
      probed.streams()[0]["sample_aspect_ratio"].as_str(),
      read,
      "{numerator}:{denominator}"
    );
    assert_eq!(probed.packets_of(0).len(), 5, "{numerator}:{denominator}");
  }
}

/// **A video clock is read as stated, or refused**: libtheora's frames
/// and libvpx's, three of each, written at ticks 0, 1 and 2 of a clock
/// of 30 frames a second stated as 30/1 and as 60/2, and of the widest
/// terms a header takes, 2³¹ − 1 of each in turn. FFmpeg's demuxer reads
/// each clock, in its lowest terms, and the frames at 0, 1 and 2 of it. A
/// term of 2³¹ is refused by name of both codecs
/// ([`HeaderRefusal::FrameRateTooLarge`]): FFmpeg's reader keeps each in
/// 31 bits and a sign.
///
/// Before this law Theora's wide terms were written as handed over, and
/// read at 25 frames a second; VP8's rates past 31 bits were written, and
/// read at a time base FFmpeg made the nearest it holds.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_video_clock_is_read_as_stated_or_refused() {
  const MOST: u32 = i32::MAX as u32;
  let law = "a_video_clock_is_read_as_stated_or_refused";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora", "libvpx"]) {
    return;
  }
  let pictures = "testsrc2=size=160x120:rate=25:duration=0.12";
  let theora = tools.encode(&[pictures], &["-c:v", "libtheora"]);
  let vp8 = tools.encode(&[pictures], &["-c:v", "libvpx", "-b:v", "300k"]);
  let Codec::Theora(encoder) = codec(&theora.streams[0]) else {
    panic!("Theora")
  };
  let identification = |(numerator, denominator): (u32, u32)| {
    let mut header = encoder.identification().to_vec();
    header[22..26].copy_from_slice(&numerator.to_be_bytes());
    header[26..30].copy_from_slice(&denominator.to_be_bytes());
    header
  };
  for rate in [(MOST + 1, 1), (1, MOST + 1), (3_000_000_000, 100_000_000)] {
    let refused = HeaderRefusal::FrameRateTooLarge {
      numerator: rate.0,
      denominator: rate.1,
    };
    assert_eq!(
      theora::Headers::new(&identification(rate), encoder.setup()),
      Err(refused)
    );
    assert_eq!(vp8::Header::new(160, 120, rate), Err(refused));
  }
  for (rate, time_base) in [
    ((30, 1), "1/30".to_owned()),
    ((60, 2), "1/30".to_owned()),
    ((MOST, 1), format!("1/{MOST}")),
    ((1, MOST), format!("{MOST}/1")),
  ] {
    let theora_header = identification(rate);
    let codecs = [
      (
        &theora,
        Codec::Theora(theora::Headers::new(&theora_header, encoder.setup()).expect("headers")),
      ),
      (
        &vp8,
        Codec::Vp8(vp8::Header::new(160, 120, rate).expect("a header")),
      ),
    ];
    for (encoded, codec) in codecs {
      let context = format!("{} at {}/{}", encoded.streams[0].codec, rate.0, rate.1);
      let tracks = [Track::new(Serial::new(serial(0)), codec)];
      let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
      let frames = packets_of(encoded, 0);
      assert_eq!(frames.len(), 3, "{context}");
      for (frame, pts) in frames.iter().zip(0..) {
        writer
          .write(0, Packet::new(&frame.data, pts, 1))
          .expect("a frame");
      }
      let (bytes, _) = writer.finish().expect("an end");
      let path = encoded.dir.path().join("clock.ogg");
      std::fs::write(&path, bytes).expect("the file");
      let probed = tools.probe(&path);
      assert_eq!(probed.complaints, "", "{context}");
      assert_eq!(
        probed.streams()[0]["time_base"].as_str(),
        Some(time_base.as_str()),
        "{context}"
      );
      let read: Vec<Option<i64>> = probed
        .packets_of(0)
        .iter()
        .map(|packet| packet.pts)
        .collect();
      assert_eq!(read, [Some(0), Some(1), Some(2)], "{context}");
    }
  }
}

/// **VP8, as libvpx encodes it in one pass, reads back by every reader**,
/// its headers made of the stream's own parameters. One pass makes no
/// frame that is not shown, and the law says so of its corpus: the frames
/// libvpx's two passes hide are another law's
/// ([`vp8_with_invisible_frames_reads_back_by_every_reader`]).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn vp8_reads_back_by_every_reader() {
  let law = "vp8_reads_back_by_every_reader";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvpx"]) {
    return;
  }
  let encoded = tools.encode(
    &[PICTURES_25],
    &[
      "-c:v",
      "libvpx",
      "-b:v",
      "300k",
      "-g",
      "10",
      "-auto-alt-ref",
      "0",
    ],
  );
  assert!(encoded.packets.iter().any(|packet| !packet.key));
  assert!(
    encoded
      .packets
      .iter()
      .all(|packet| packet.data[0] & 0x10 != 0),
    "every frame of one pass is shown"
  );
  hold(&tools, &encoded);
}

/// **An invisible frame's times are reported where they are read
/// otherwise, and nowhere else**: every order of shown and invisible
/// frames of up to six, a key frame first, each shown frame at the next
/// tick for one, in pages of the default rules and in a page a packet,
/// from zero, from a tick before it and from twenty after. Its invisible
/// frames state the time of the frame shown after them for a tick, as
/// libavcodec's libvpx wrapper states them; for no duration; for none
/// stated, as libvpx itself; and a tick later, as a muxer that wants
/// times to climb does. libavformat hands every shown frame back at its
/// time for a tick, and the report names the invisible ones'
/// ([`Uncarried::InvisibleFrameTimes`]) exactly where it hands one back at
/// another time, or for another duration, than it stated.
///
/// Before this law the times were reported of every track with an
/// invisible frame (REVIEW-FINAL-3, 113); and of a track that ends on a
/// run of three, whose last frames are read a tick late whatever they
/// state, that they are was said nowhere else.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn an_invisible_frames_times_are_reported_where_they_are_read_otherwise() {
  let law = "an_invisible_frames_times_are_reported_where_they_are_read_otherwise";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("oggoat.ogg");
  let header = vp8::Header::new(160, 120, (25, 1)).expect("a header");
  let tracks = [Track::new(Serial::new(1), Codec::Vp8(header))];
  let (mut kept, mut lost) = (0, 0);
  let orders = (1..=6u32).flat_map(|frames| (0..1u32 << frames).map(move |order| (frames, order)));
  for (start, (frames, pattern)) in [0, -1, 20]
    .into_iter()
    .flat_map(|start| orders.clone().map(move |order| (start, order)))
  {
    let hidden = |nth: u32| pattern >> nth & 1 == 1;
    // No position states an invisible frame before zero.
    if start < 0 && hidden(0) {
      continue;
    }
    for (later, duration) in [(0, Some(1)), (0, None), (0, Some(0)), (1, Some(1))] {
      for options in [Options::default(), Options::new().with_page_bytes(1)] {
        let order: String = (0..frames)
          .map(|nth| if hidden(nth) { 'h' } else { 'S' })
          .collect();
        let context = format!("{order} from {start}, +{later} for {duration:?}");
        let mut writer = Writer::open(Vec::new(), &tracks, options).expect("a table");
        let mut offered = Vec::new();
        let mut shown = start;
        for nth in 0..frames {
          let frame = synth::vp8_frame(nth == 0, !hidden(nth), u64::from(nth), 40);
          let (pts, duration) = match hidden(nth) {
            false => (shown, Some(1)),
            // The stream's first frame states where it begins.
            true if nth == 0 => (shown, duration),
            true => (shown + later, duration),
          };
          let packet = match duration {
            Some(duration) => Packet::new(&frame, pts, duration),
            None => Packet::without_duration(&frame, pts),
          };
          writer
            .write(0, packet)
            .unwrap_or_else(|error| panic!("{context}: frame {nth}: {error}"));
          offered.push((hidden(nth), pts, duration));
          shown += i64::from(!hidden(nth));
        }
        let (bytes, report) = writer.finish().expect("an end");
        std::fs::write(&path, bytes).expect("the file");
        let Some(read) = tools.avformat_packets(&path) else {
          return;
        };
        let packets = &read.streams[0].packets;
        assert_eq!(packets.len(), offered.len(), "{context}");
        let mut differs = false;
        for (read, (hidden, pts, duration)) in packets.iter().zip(offered) {
          let same =
            read.pts == pts && duration.is_none_or(|duration| read.duration == duration as i64);
          assert!(hidden || same, "{context}: {read:?}");
          differs |= !same;
        }
        let entry = [Uncarried::InvisibleFrameTimes { track: 0 }];
        let expected = if differs { &entry[..] } else { &[] };
        assert_eq!(report.uncarried(), expected, "{context}: {packets:?}");
        *if differs { &mut lost } else { &mut kept } += 1;
      }
    }
  }
  assert!(kept > 300 && lost > 300, "{kept} kept, {lost} lost");
}

/// What a VP8 position states (`ogg_write_packet`, `oggenc.c` in FFmpeg
/// 9.0.1): the frames through the packet's end, a count of the invisible
/// frames since the last shown — three at a shown frame — and the packets
/// since the key frame.
fn vp8_fields(position: u64) -> (u64, u64, u64) {
  (
    position >> 32,
    position >> 30 & 3,
    position >> 3 & 0x07FF_FFFF,
  )
}

/// **A run of invisible VP8 frames is counted as FFmpeg's writer counts
/// it, and read at its times**: libvpx's alternate references, each
/// given one to six and nine times in a row, the stream whole, ended on
/// the first run, or on the frame shown after it. Packet for packet where
/// both end a page, the positions are those FFmpeg's own writer gives the
/// same packets — the frames, the count of the run at bit 30, 0 to 3, and
/// the distance — but past a run's fourth frame, which FFmpeg's writer
/// counts 0 again, its position going back, and this writer 3; and this
/// writer ends no page on a run's second frame or later, which FFmpeg's
/// reader would read a tick late (`vp8_gptopts`), but the track's last.
/// FFmpeg's demuxer reads every frame shown at the time its encoder
/// stated, and every invisible frame at the time of the frame shown
/// after it; a track ended on a run's second frame or later ends, as
/// FFmpeg reads it, where the frame shown after the run would, a tick
/// past its last frame shown, and one ended on a run's third or later
/// is reported, as its last frames are read there
/// ([`Uncarried::InvisibleFrameTimes`]).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn vp8_runs_are_counted_as_ffmpegs_writer_counts_them() {
  let law = "vp8_runs_are_counted_as_ffmpegs_writer_counts_them";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvpx"]) {
    return;
  }
  let encoded = tools.encode_two_pass(
    PICTURES_LONG,
    &[
      "-c:v",
      "libvpx",
      "-b:v",
      "100k",
      "-g",
      "30",
      "-auto-alt-ref",
      "1",
      "-lag-in-frames",
      "16",
    ],
  );
  let shown = |packet: &EncodedPacket| packet.data[0] & 0x10 != 0;
  let first = encoded
    .packets
    .iter()
    .position(|packet| !shown(packet))
    .expect("an alternate reference");
  let mut went_back = false;
  for run in [1, 2, 3, 4, 5, 6, 9] {
    let mut packets = Vec::new();
    for packet in &encoded.packets {
      let times = if shown(packet) { 1 } else { run };
      packets.extend(std::iter::repeat_n(packet.clone(), times));
    }
    for end in [packets.len(), first + run, first + run + 1] {
      let context = format!("runs of {run}, ended at {end}");
      let stream = Encoded {
        streams: encoded.streams.clone(),
        packets: packets[..end].to_vec(),
        ffmpeg_ogg: encoded.ffmpeg_ogg.clone(),
        dir: tempfile::tempdir().expect("a directory"),
      };
      let packets = &stream.packets;
      // The run each frame is of — zero of a frame shown — counted from
      // one.
      let mut nth_in_run = Vec::with_capacity(packets.len());
      for packet in packets {
        let before = nth_in_run.last().copied().unwrap_or(0);
        nth_in_run.push(if shown(packet) { 0 } else { before + 1 });
      }

      // The positions beside FFmpeg's own, wherever both end a page.
      let (each, report) = mux_reported(
        &stream,
        Comment::new(),
        Options::new().with_page_bytes(1),
        true,
      );
      let last = packets.len() - 1;
      let late = [Uncarried::InvisibleFrameTimes { track: 0 }];
      assert_eq!(
        report.uncarried(),
        if nth_in_run[last] > 2 { &late[..] } else { &[] },
        "{context}"
      );
      let path = stream.dir.path().join("each.ogg");
      std::fs::write(&path, &each).expect("the file");
      let (theirs, complaints) = tools.remux_each(&path);
      assert_eq!(complaints, "", "{context}");
      let ours = &read_back(&each)[0].packets[2..];
      // FFmpeg's writer counts a run's fifth frame 0 again, below the
      // fourth's 3: its position goes back where the two are counted the
      // same frames.
      let theirs = support::streams_going_back(&support::pages(&theirs));
      let positions: Vec<u64> = theirs[0]
        .pages
        .iter()
        .filter(|page| page.completed() > 0)
        .map(|page| page.granule)
        .collect();
      let goes_back = positions.windows(2).any(|pair| pair[1] < pair[0]);
      assert!(!goes_back || run > 4, "{context}");
      went_back |= goes_back;
      let theirs = &theirs[0].packets[2..];
      assert_eq!(ours.len(), packets.len(), "{context}");
      assert_eq!(theirs.len(), packets.len(), "{context}");
      let mut compared = [0; 10];
      for (number, (ours, theirs)) in ours.iter().zip(theirs).enumerate() {
        assert_eq!(ours.data, theirs.data, "{context}: packet {number}");
        let nth = nth_in_run[number];
        // No page ends on a run's second frame or later but the last.
        assert_eq!(
          ours.ends_page,
          nth < 2 || number == last,
          "{context}: packet {number}"
        );
        if ours.ends_page && theirs.ends_page {
          // FFmpeg's demuxer reads a track's last frame, where it is a
          // run's third or later — after the first on the run's last
          // page — a tick past the frame shown before the run (see
          // below), and its writer counts it from there.
          let (frames, count, distance) = vp8_fields(theirs.granule);
          let late = number == last && nth > 2;
          // FFmpeg's writer counts a run's fifth frame 0 again; this one
          // holds the count at 3.
          assert_eq!(
            count,
            if nth == 0 { 3 } else { (nth - 1) % 4 },
            "{context}: packet {number}"
          );
          let held = if nth == 0 { 3 } else { (nth - 1).min(3) };
          assert_eq!(
            vp8_fields(ours.granule),
            (frames - u64::from(late), held, distance),
            "{context}: packet {number}"
          );
          compared[nth as usize] += 1;
        }
      }
      // Every run's first frame, and the last packet, are compared.
      assert!(compared[1] > 0, "{context}: {compared:?}");
      if end < packets.len() || nth_in_run[last] > 0 {
        assert!(compared[nth_in_run[last] as usize] > 0, "{context}");
      }

      // FFmpeg's demuxer, of the file written with the default pages.
      let (ours, _) = mux_reported(&stream, Comment::new(), Options::default(), true);
      let path = stream.dir.path().join("oggoat.ogg");
      std::fs::write(&path, &ours).expect("the file");
      let probed = tools.probe(&path);
      assert_eq!(probed.complaints, "", "{context}");
      let read = probed.packets_of(0);
      assert_eq!(read.len(), packets.len(), "{context}");
      let shown_frames = packets.iter().filter(|packet| shown(packet)).count() as i64;
      let mut frames = 0;
      for (number, (read, written)) in read.iter().zip(packets).enumerate() {
        assert_eq!(read.data, written.data, "{context}: packet {number}");
        if shown(written) {
          assert_eq!(read.pts, Some(written.pts), "{context}: packet {number}");
          assert_eq!(read.pts, Some(frames), "{context}: packet {number}");
          frames += 1;
        } else if number + nth_in_run.len() > 0 && frames < shown_frames {
          // At the time of the frame shown after it.
          assert_eq!(read.pts, Some(frames), "{context}: packet {number}");
        }
      }
      let duration = described(&probed, 0)
        .get("duration_ts")
        .and_then(|duration| duration.parse::<i64>().ok());
      let ends_in_run = nth_in_run[last] > 1;
      assert_eq!(
        duration,
        Some(shown_frames + i64::from(ends_in_run)),
        "{context}"
      );
    }
  }
  // Where this writer is held to a run of five or more, FFmpeg's writer's
  // position goes back.
  assert!(went_back);
}

/// The decoded frames `framecrc` printed: the time and the checksum of
/// each.
fn decoded_frames(frames: &str) -> Vec<(i64, String)> {
  frames
    .lines()
    .map(|line| {
      // `stream, dts, pts, duration, size, checksum`
      let fields: Vec<&str> = line.split(',').map(str::trim).collect();
      (fields[2].parse().expect("a time"), fields[5].to_owned())
    })
    .collect()
}

/// **VP8 with frames that are not shown, as libvpx encodes it in two
/// passes, reads back by every reader**: its alternate reference frames
/// are packets a decoder takes and shows nothing for, and the encoder
/// states them at times that do not grow. The writer takes the encoder's
/// own times, and:
///
/// - FFmpeg's demuxer reads every packet, the shown frames at the times
///   the encoder was fed them and the others at the time of the frame
///   shown next (`vp8_gptopts`, `oggparsevp8.c`);
/// - FFmpeg decodes it to the pictures it decodes its own file to, each
///   at the time its frame was encoded from;
/// - packet for packet, its positions are those of FFmpeg's own Ogg of
///   the same packets: the frames shown, an invisible frame counted with
///   the frame shown after it, the counts of invisible frames and of
///   packets since the key frame.
///
/// An invisible frame's own times are not read: libvpx's own, which state
/// it for no time at the frame shown next, write the same file. And the
/// stream ends on a page of no packet, which FFmpeg's does not: wherever
/// it is ended, FFmpeg's reader times every frame as the encoder did.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn vp8_with_invisible_frames_reads_back_by_every_reader() {
  let law = "vp8_with_invisible_frames_reads_back_by_every_reader";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvpx"]) {
    return;
  }
  let encoded = tools.encode_two_pass(
    PICTURES_LONG,
    &[
      "-c:v",
      "libvpx",
      "-b:v",
      "100k",
      "-g",
      "30",
      "-auto-alt-ref",
      "1",
      "-lag-in-frames",
      "16",
    ],
  );
  let packets = &encoded.packets;
  // RFC 6386, section 9.1: the fifth bit of a frame's first byte says
  // whether it is shown.
  let shown = |packet: &EncodedPacket| packet.data[0] & 0x10 != 0;
  let invisible: Vec<usize> = (0..packets.len())
    .filter(|&index| !shown(&packets[index]))
    .collect();
  // The corpus holds what the law is about: frames that are not shown,
  // each stated to end no earlier than the frame shown after it.
  assert!(invisible.len() >= 2, "{} invisible frames", invisible.len());
  for &index in &invisible {
    let (hidden, next) = (&packets[index], &packets[index + 1]);
    assert!(!hidden.key && shown(next));
    assert!(
      next.pts + next.duration as i64 <= hidden.pts + hidden.duration as i64,
      "packet {index}: the encoder's times do not grow"
    );
  }
  let shown_frames = packets.len() - invisible.len();

  let (ours, report) = mux_reported(&encoded, Comment::new(), Options::default(), true);
  assert_eq!(report.uncarried(), []);
  every_packet_reads_back(&encoded, &ours);
  let path = encoded.dir.path().join("oggoat.ogg");
  std::fs::write(&path, &ours).expect("the file");

  // FFmpeg's demuxer: every packet, a shown frame at the time its
  // encoder stated, an invisible one at the time of the frame shown
  // next.
  let (probed, theirs) = (tools.probe(&path), tools.probe(&encoded.ffmpeg_ogg));
  assert_eq!(probed.complaints, "", "ffprobe complained of the file");
  assert_eq!(described(&probed, 0), described(&theirs, 0));
  assert_eq!(
    described(&probed, 0).get("duration_ts"),
    Some(&shown_frames.to_string())
  );
  let (read, reference) = (probed.packets_of(0), theirs.packets_of(0));
  assert_eq!(read.len(), packets.len());
  assert_eq!(reference.len(), packets.len());
  let mut frames = 0;
  for (number, ((read, reference), written)) in read.iter().zip(&reference).zip(packets).enumerate()
  {
    assert_eq!(read.data, written.data, "packet {number}");
    assert_eq!(read.data, reference.data, "packet {number}");
    assert_eq!(read.key, written.key, "packet {number}");
    assert_eq!(read.key, reference.key, "packet {number}");
    // FFmpeg gives a packet its demuxer states no duration for a frame's
    // (`compute_pkt_fields`, `libavformat/demux.c`).
    assert_eq!(
      (read.pts, read.duration),
      (Some(frames), Some(1)),
      "packet {number}"
    );
    if shown(written) {
      assert_eq!(
        written.pts, frames,
        "packet {number}: as the encoder stated"
      );
      frames += 1;
    }
  }

  // No packet lies on the last page. FFmpeg's reader times the packets
  // of a stream's last page one after another, a frame's duration each,
  // where on every other page it counts the frames shown (`vp8_packet`,
  // `oggparsevp8.c`): a shown frame that followed an invisible one on the
  // last page would be read a tick late.
  let pages = &read_back(&ours)[0];
  let last = pages.pages.last().expect("a page");
  assert!(last.is_last() && last.segments.is_empty());
  // Wherever the stream ends: cut on the first invisible frame, one frame
  // and two frames after it, and before the next key frame, its last
  // page is read as the encoder stated it.
  let first = invisible[0];
  let group_end = (first + 1..packets.len())
    .find(|&index| packets[index].key)
    .unwrap_or(packets.len());
  assert!(group_end > first + 2, "frames shown after an invisible one");
  for end in [first + 1, first + 2, first + 3, group_end] {
    let cut = Encoded {
      streams: encoded.streams.clone(),
      packets: packets[..end].to_vec(),
      ffmpeg_ogg: encoded.ffmpeg_ogg.clone(),
      dir: tempfile::tempdir().expect("a directory"),
    };
    let path = cut.dir.path().join("cut.ogg");
    std::fs::write(&path, mux(&cut, Comment::new(), Options::default())).expect("the file");
    let probed = tools.probe(&path);
    assert_eq!(probed.complaints, "", "cut at {end}");
    let read = probed.packets_of(0);
    assert_eq!(read.len(), end);
    let mut frames = 0;
    for (number, (read, written)) in read.iter().zip(&cut.packets).enumerate() {
      assert_eq!(read.data, written.data, "cut at {end}: packet {number}");
      assert_eq!(read.pts, Some(frames), "cut at {end}: packet {number}");
      frames += i64::from(shown(written));
    }
    let (frames, complaints) = tools.decode(&path);
    assert_eq!(complaints, "", "cut at {end}");
    let times: Vec<i64> = decoded_frames(&frames)
      .iter()
      .map(|frame| frame.0)
      .collect();
    let shown_frames = cut.packets.iter().filter(|packet| shown(packet)).count();
    assert_eq!(times, (0..shown_frames as i64).collect::<Vec<_>>());
  }

  // FFmpeg's decoder: the pictures of its own file, each at the time its
  // frame was encoded from — the frames shown, counted from zero.
  let (frames, complaints) = tools.decode(&path);
  let (reference, _) = tools.decode(&encoded.ffmpeg_ogg);
  assert_eq!(complaints, "", "what FFmpeg warned of");
  let (frames, reference) = (decoded_frames(&frames), decoded_frames(&reference));
  assert_eq!(frames.len(), shown_frames);
  assert_eq!(frames.len(), reference.len());
  for (number, (ours, theirs)) in frames.iter().zip(&reference).enumerate() {
    assert_eq!(ours.1, theirs.1, "frame {number}: the picture");
    assert_eq!(ours.0, number as i64, "frame {number}: its time");
  }

  // The positions, packet for packet, beside FFmpeg's own with a page
  // ended at every packet: here by a page target of a byte, which every
  // packet reaches — an invisible frame lasts no time, and reaches no page
  // duration.
  let options = Options::new().with_page_bytes(1);
  let each = read_back(&mux(&encoded, Comment::new(), options));
  let theirs = std::fs::read(encoded.ffmpeg_each()).expect("FFmpeg's file");
  let theirs = support::streams(&support::pages(&theirs));
  let (ours, theirs) = (&each[0].packets[2..], &theirs[0].packets[2..]);
  assert_eq!(ours.len(), packets.len());
  assert_eq!(theirs.len(), packets.len());
  let (mut hidden_before, mut compared, mut compared_hidden) = (0, 0, 0);
  for (number, ((ours, theirs), written)) in ours.iter().zip(theirs).zip(packets).enumerate() {
    assert_eq!(ours.data, theirs.data, "packet {number}");
    assert!(ours.ends_page, "packet {number} ends its page here");
    // FFmpeg's ends a page where time has passed, which it has not at
    // the frame shown after an invisible one.
    if theirs.ends_page {
      assert_eq!(
        vp8_fields(ours.granule),
        vp8_fields(theirs.granule),
        "packet {number}"
      );
      compared += 1;
      compared_hidden += usize::from(!shown(written));
    }
    // The frames through a shown frame's end are the frames shown; an
    // invisible frame is counted with the frame shown after it, and
    // from zero.
    let shown_through = number as u64 + 1 - hidden_before;
    let (frames, invisible, _) = vp8_fields(ours.granule);
    assert_eq!(
      (frames, invisible),
      (shown_through, if shown(written) { 3 } else { 0 }),
      "packet {number}"
    );
    hidden_before += u64::from(!shown(written));
  }
  // Every invisible frame's position was read in FFmpeg's file, and all
  // but the frame after each.
  assert_eq!(compared_hidden, invisible.len());
  assert!(
    compared >= packets.len() - invisible.len(),
    "{compared} positions compared"
  );

  // An invisible frame's own times are not read: libvpx's convention,
  // which states it for no time at the frame shown next, and each shown
  // frame for one, writes the same file.
  let mut native = Encoded {
    streams: encoded.streams.clone(),
    packets: encoded.packets.clone(),
    ffmpeg_ogg: encoded.ffmpeg_ogg.clone(),
    dir: tempfile::tempdir().expect("a directory"),
  };
  let mut frames = 0;
  for packet in &mut native.packets {
    (packet.pts, packet.duration) = (frames, u64::from(shown(packet)));
    frames += i64::from(shown(packet));
  }
  let (native, report) = mux_reported(&native, Comment::new(), Options::default(), true);
  assert_eq!(native, std::fs::read(&path).expect("the file"));
  assert_eq!(report.uncarried(), []);
}

/// **Video and sound in one file read back by every reader**: Theora with
/// Vorbis, and VP8 with Opus, their packets in the order FFmpeg's own
/// interleaving hands them to a muxer.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn video_and_sound_read_back_by_every_reader() {
  let law = "video_and_sound_read_back_by_every_reader";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(
    law,
    &["libtheora", "libvorbis", "libvpx", "libopus", "flac"],
  ) {
    return;
  }
  let encoded = tools.encode(
    &[PICTURES, SOUND_44K],
    &[
      "-c:v",
      "libtheora",
      "-q:v",
      "5",
      "-g",
      "12",
      "-c:a",
      "libvorbis",
      "-q:a",
      "3",
    ],
  );
  hold(&tools, &encoded);
  let encoded = tools.encode(
    &[PICTURES_25, SOUND],
    &[
      "-c:v",
      "libvpx",
      "-b:v",
      "300k",
      "-g",
      "10",
      "-auto-alt-ref",
      "0",
      "-c:a",
      "libopus",
    ],
  );
  hold(&tools, &encoded);
  // Sound first in the table, and two tracks of it.
  let encoded = tools.encode(
    &[SOUND, PICTURES_25, SOUND_44K],
    &[
      "-c:a:0",
      "libopus",
      "-c:v",
      "libtheora",
      "-q:v",
      "5",
      "-c:a:1",
      "flac",
    ],
  );
  hold(&tools, &encoded);
}

/// The entries of `report` on the fields of `track`'s comment.
fn field_losses(report: &MuxReport, track: usize) -> Vec<(CommentAt, CommentLoss)> {
  report
    .uncarried()
    .iter()
    .filter_map(|entry| match *entry {
      Uncarried::CommentField {
        track: of,
        at,
        loss,
      } if of == track => Some((at, loss)),
      _ => None,
    })
    .collect()
}

/// **A comment is handed back as it was written, or what is not is
/// reported by its place**, in every mapping. A vendor string of the
/// caller's, fields, and chapters, written with an encoder's packets:
///
/// - opusfile, libvorbisfile and libFLAC hand an application the vendor
///   string and every field whole, in their order, the chapters' two
///   fields each after them;
/// - libavformat hands it every tag and every chapter as written, but
///   those the report names ([`Uncarried::CommentField`]), each handed
///   out as its entry says: a field under the name the reader gives it
///   ([`CommentLoss::Renamed`]), two of one name with their values joined
///   or under the one name ([`CommentLoss::Merged`]), a value with a `;`,
///   which a joined one has too ([`CommentLoss::Semicolon`]), a value up
///   to its first NUL ([`CommentLoss::Nul`]), and none of an empty one
///   ([`CommentLoss::Empty`]). Nothing else is reported of a field: each
///   entry stands where the reader hands back other than was written, and
///   nowhere else.
///
/// Symphonia finds the fields of the sound among its tags.
///
/// Before this law a field the reader renames was reported only where it
/// met another of the new name (REVIEW-FINAL-3, 109).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_comment_is_handed_back_as_written_or_reported() {
  let law = "a_comment_is_handed_back_as_written_or_reported";
  let Some(tools) = tools(law) else { return };
  let vendor = "a caller's own — 鳥";
  let renamed = |name| CommentLoss::Renamed { name };
  let merged = |with| CommentLoss::Merged { with };
  let (semicolon, nul, empty) = (CommentLoss::Semicolon, CommentLoss::Nul, CommentLoss::Empty);
  // Each field, what is reported of it, and the tag libavformat hands out
  // for it — of two it joins, under the last one's name.
  type Told<'a> = (
    &'a str,
    &'a str,
    &'a [CommentLoss],
    Option<(&'a str, &'a str)>,
  );
  let told: [Told<'_>; 19] = [
    (
      "TITLE",
      "Les oiseaux — 鳥",
      &[],
      Some(("TITLE", "Les oiseaux — 鳥")),
    ),
    (
      "a }name",
      "a = and\na line",
      &[],
      Some(("a }name", "a = and\na line")),
    ),
    (
      "ENCODER",
      "a caller's",
      &[],
      Some(("ENCODER", "a caller's")),
    ),
    (
      "ALBUMARTIST",
      "a",
      &[renamed("album_artist")],
      Some(("album_artist", "a")),
    ),
    (
      "TrackNumber",
      "7",
      &[renamed("track")],
      Some(("track", "7")),
    ),
    (
      "DISCSUBTITLE",
      "b",
      &[renamed("disc_subtitle")],
      Some(("disc_subtitle", "b")),
    ),
    (
      "DESCRIPTION",
      "c",
      &[renamed("comment")],
      Some(("comment", "c")),
    ),
    ("ARTIST", "one", &[merged(8)], Some(("Artist", "one;two"))),
    ("Artist", "two", &[merged(7)], None),
    (
      "DISCNUMBER",
      "1",
      &[renamed("disc"), merged(10)],
      Some(("disc", "1")),
    ),
    ("disc", "2", &[merged(9)], Some(("disc", "2"))),
    ("LYRICS", "la;la", &[semicolon], Some(("LYRICS", "la;la"))),
    ("NOTE", "cut\0here", &[nul], Some(("NOTE", "cut"))),
    ("KEPT", "before\0a;b", &[nul], Some(("KEPT", "before"))),
    ("MOOD", "", &[empty], None),
    ("mood", "calm", &[], Some(("mood", "calm"))),
    // No chapter of FFmpeg's reader, though its name begins as one's.
    (
      "CHAPTER001",
      "not a start",
      &[],
      Some(("CHAPTER001", "not a start")),
    ),
    (
      "CHAPTER0010",
      "00:00:05.000",
      &[],
      Some(("CHAPTER0010", "00:00:05.000")),
    ),
    (
      "CHAPTER001NAME",
      "no title yet",
      &[],
      Some(("CHAPTER001NAME", "no title yet")),
    ),
  ];
  let fields = told.map(|(name, value, _, _)| (name, value));
  let chapters = [
    Chapter::new(0, 0).with_title("Ouverture"),
    Chapter::new(1, 1250).with_title("第二章"),
    Chapter::new(2, 1250).with_title("cut\0here"),
    Chapter::new(3, 2000).with_title(""),
    Chapter::new(999, 359_999_999),
  ];
  let comment = Comment::new()
    .with_vendor(vendor)
    .with_fields(&fields)
    .with_chapters(&chapters);
  let mut reported: Vec<(CommentAt, CommentLoss)> = told
    .iter()
    .enumerate()
    .flat_map(|(at, (_, _, losses, _))| {
      losses.iter().map(move |loss| (CommentAt::Field(at), *loss))
    })
    .collect();
  reported.extend([(CommentAt::Chapter(2), nul), (CommentAt::Chapter(3), empty)]);
  let mut tags: Vec<(String, String)> = told
    .iter()
    .filter_map(|(_, _, _, tag)| tag.map(|(name, value)| (name.to_owned(), value.to_owned())))
    .collect();
  tags.sort();
  let mut written: Vec<String> = fields
    .iter()
    .map(|(name, value)| format!("{name}={value}"))
    .collect();
  written.extend(
    [
      "CHAPTER000=00:00:00.000",
      "CHAPTER000NAME=Ouverture",
      "CHAPTER001=00:00:01.250",
      "CHAPTER001NAME=第二章",
      "CHAPTER002=00:00:01.250",
      "CHAPTER002NAME=cut\0here",
      "CHAPTER003=00:00:02.000",
      "CHAPTER003NAME=",
      "CHAPTER999=99:59:59.999",
    ]
    .map(str::to_owned),
  );

  let runs: [(&str, &[&str], &[&str]); 5] = [
    ("libopus", &[SOUND], &["-c:a", "libopus"]),
    ("libvorbis", &[SOUND_44K], &["-c:a", "libvorbis"]),
    ("flac", &[SOUND_44K], &["-c:a", "flac"]),
    ("libtheora", &[PICTURES_25], &["-c:v", "libtheora"]),
    (
      "libvpx",
      &[PICTURES_25],
      &["-c:v", "libvpx", "-auto-alt-ref", "0"],
    ),
  ];
  for (encoder, inputs, arguments) in runs {
    if !tools.encodes(law, &[encoder]) {
      continue;
    }
    let encoded = tools.encode(inputs, arguments);
    let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
    assert_eq!(field_losses(&report, 0), reported, "{encoder}");
    let path = encoded.dir.path().join("oggoat.ogg");
    std::fs::write(&path, &ours).expect("the file");
    libraries_play(&tools, &path, &encoder_spans(&encoded), encoder);

    if let Some(read) = tools.avformat(&path) {
      assert_eq!(read.refused, None, "{encoder}");
      let mut handed = read.streams[0].tags.clone();
      // The encoder's own name, which the reader makes a tag of.
      handed.sort();
      assert_eq!(handed, tags, "{encoder}");
      assert_eq!(
        read.chapters_ms(),
        [
          (0, 0, Some("Ouverture".to_owned())),
          (1, 1250, Some("第二章".to_owned())),
          (2, 1250, Some("cut".to_owned())),
          (3, 2000, None),
          (999, 359_999_999, None),
        ],
        "{encoder}"
      );
    }
    let library = match encoded.streams[0].codec.as_str() {
      "opus" => tools.opusfile_comment(&path),
      "vorbis" => tools.vorbisfile_comment(&path),
      "flac" => tools.flac_comment(&path, serial(0)),
      _ => None,
    };
    if let Some(read) = library {
      let read = read.expect("the library opens the file");
      assert_eq!(String::from_utf8_lossy(&read.vendor), vendor, "{encoder}");
      let fields: Vec<_> = read
        .fields
        .iter()
        .map(|field| String::from_utf8_lossy(field))
        .collect();
      assert_eq!(fields, written, "{encoder}");
    }
    if encoded.streams[0].sample_rate.is_some() {
      let tracks = read_with_symphonia(&ours);
      for (name, value) in &fields[..3] {
        assert!(
          tracks[0]
            .tags
            .iter()
            .any(|(key, read)| key.eq_ignore_ascii_case(name) && read == value),
          "{encoder}: {name} by symphonia, of {:?}",
          tracks[0].tags
        );
      }
    }
  }
}

/// **A vendor string or a field a reader would hand back otherwise, and
/// that has a place of its own or none, is refused by name**, and the
/// readers read of the file it would be what the refusal says
/// ([`rewritten`]):
///
/// - a NUL in the vendor string (REVIEW-FINAL-3, 107): opusfile and
///   libvorbisfile hand out the string up to it. A vendor string of any
///   other byte is taken, and handed back whole
///   ([`a_comment_is_handed_back_as_written_or_reported`]);
/// - a field FFmpeg's reader makes a chapter of (108): libavformat hands
///   out a chapter, at the four numbers the value begins with, and no tag
///   — whatever stood after them is gone. The same of a name a letter
///   off is a field, and handed out as one;
/// - a `METADATA_BLOCK_PICTURE` field (110, 111): a picture is made of an
///   image's bytes, and reads back whole
///   ([`a_picture_is_handed_back_as_its_image_states`]).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn what_a_reader_takes_for_another_thing_is_refused_by_name() {
  let law = "what_a_reader_takes_for_another_thing_is_refused_by_name";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "libvorbis"]) {
    return;
  }
  let opus = tools.encode(&[SOUND], &["-c:a", "libopus"]);
  let vorbis = tools.encode(&[SOUND_44K], &["-c:a", "libvorbis"]);
  let path = opus.dir.path().join("oggoat.ogg");
  let refused =
    |comment: Comment<'_>| match mux_commented(&opus, &[comment], Options::default(), true) {
      Err(MuxOpenError::Comment { track: 0, refusal }) => refusal,
      other => panic!("{:?}", other.map(|_| ())),
    };

  let vendor = Comment::new().with_vendor("one\0two");
  assert_eq!(refused(vendor), CommentRefusal::VendorNul);
  type Read = fn(&Tools, &Path) -> Option<Result<LibraryComment, i64>>;
  let libraries: [(&Encoded, Read); 2] = [
    (&opus, Tools::opusfile_comment),
    (&vorbis, Tools::vorbisfile_comment),
  ];
  for (encoded, read) in libraries {
    let ours = mux(
      encoded,
      Comment::new().with_vendor("one-two"),
      Options::default(),
    );
    for (bytes, vendor) in [
      (ours.clone(), &b"one-two"[..]),
      (rewritten(&ours, b"one-two", b"one\0two"), b"one"),
    ] {
      std::fs::write(&path, bytes).expect("the file");
      if let Some(read) = read(&tools, &path) {
        assert_eq!(read.expect("a file it opens").vendor, vendor);
      }
    }
  }

  for (name, value, start) in [
    ("CHAPTER001", "00:00:10.000", 10_000),
    ("chapter01", "00:00:10.000 and more", 10_000),
    ("Chapter 1", " 1:+2: 3.4\0of it", 3_723_004),
  ] {
    let fields = [("TITLE", "t"), (name, value)];
    assert_eq!(
      refused(Comment::new().with_fields(&fields)),
      CommentRefusal::ChapterField { index: 1 },
      "{name}"
    );
    let near = name.replacen(['C', 'c'], "K", 1);
    let fields = [("TITLE", "t"), (near.as_str(), value)];
    let comment = Comment::new().with_fields(&fields);
    let (ours, _) = mux_reported(&opus, comment, Options::default(), true);
    let read_to = value.split('\0').next().expect("a value");
    let title = ("TITLE".to_owned(), "t".to_owned());
    for (bytes, tags, chapters) in [
      (
        ours.clone(),
        vec![title.clone(), (near.clone(), read_to.to_owned())],
        vec![],
      ),
      (
        rewritten(&ours, near.as_bytes(), name.as_bytes()),
        vec![title],
        vec![(1, start, None)],
      ),
    ] {
      std::fs::write(&path, bytes).expect("the file");
      if let Some(read) = tools.avformat(&path) {
        assert_eq!(read.streams[0].tags, tags, "{name}");
        assert_eq!(read.chapters_ms(), chapters, "{name}");
      }
    }
  }

  for name in ["METADATA_BLOCK_PICTURE", "metadata_block_Picture"] {
    let fields = [("TITLE", "t"), (name, "AAAA")];
    assert_eq!(
      refused(Comment::new().with_fields(&fields)),
      CommentRefusal::PictureField { index: 1 }
    );
  }
}

/// **The chapters of every track read back as one table, or are refused
/// by name**: FFmpeg's reader keeps one chapter of a number for the whole
/// file, from the comments in the order of their header pages — a Theora
/// track's first, wherever it is in the table. Libopus's track first and
/// libtheora's after it, each with a chapter 1 of another start, or of
/// another title, are refused, both tracks named
/// ([`MuxOpenError::ChapterConflict`]). The file it would be, made by
/// rewriting the Theora track's chapter 2 as 1, reads one chapter of the
/// two. A `CHAPTER001NAME` field of the Opus track titles the Theora
/// track's chapter 1, and is refused as a chapter's field; of the Theora
/// track, read before the chapter is, it is a tag, and taken. The same
/// chapter in both reads once, as stated.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn the_chapters_of_every_track_read_back_as_one_table_or_are_refused() {
  let law = "the_chapters_of_every_track_read_back_as_one_table_or_are_refused";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "libtheora"]) {
    return;
  }
  let encoded = tools.encode(
    &[SOUND, PICTURES_25],
    &["-c:a", "libopus", "-c:v", "libtheora"],
  );
  assert_eq!(encoded.streams[1].codec, "theora");
  let path = encoded.dir.path().join("oggoat.ogg");
  let open = |opus: Comment<'_>, theora: Comment<'_>| {
    mux_commented(&encoded, &[opus, theora], Options::default(), true).map(|(bytes, report)| {
      assert_eq!([0, 1].map(|track| field_losses(&report, track)), [[], []]);
      bytes
    })
  };
  let reads = |bytes: &[u8], chapters: &[(i64, i64, &str)]| {
    std::fs::write(&path, bytes).expect("the file");
    let read = tools.avformat(&path)?;
    let chapters: Vec<_> = chapters
      .iter()
      .map(|&(id, start, title)| (id, start, (!title.is_empty()).then(|| title.to_owned())))
      .collect();
    assert_eq!(read.chapters_ms(), chapters);
    Some(read)
  };
  fn chapters<'a>(chapters: &'a [Chapter<'a>]) -> Comment<'a> {
    Comment::new().with_chapters(chapters)
  }
  fn fields<'a>(fields: &'a [(&'a str, &'a str)]) -> Comment<'a> {
    Comment::new().with_fields(fields)
  }
  let first = [Chapter::new(1, 0).with_title("first")];

  for other in [
    Chapter::new(1, 5).with_title("first"),
    Chapter::new(1, 0).with_title("second"),
    Chapter::new(1, 0),
  ] {
    for (opus, theora) in [([other], first), (first, [other])] {
      assert_eq!(
        open(chapters(&opus), chapters(&theora)),
        Err(MuxOpenError::ChapterConflict {
          number: 1,
          first: 1,
          track: 0,
        })
      );
    }
  }
  let second = [Chapter::new(2, 5).with_title("second")];
  let apart = open(chapters(&first), chapters(&second)).expect("a table");
  reads(&apart, &[(2, 5, "second"), (1, 0, "first")]);
  // Neither track's chapter: the title of one, at the start of the other.
  reads(
    &rewritten(&apart, b"CHAPTER002", b"CHAPTER001"),
    &[(1, 0, "first")],
  );

  // A title's field of the track read later.
  let title = [("CHAPTER001NAME", "premier")];
  assert_eq!(
    open(fields(&title), chapters(&first)),
    Err(MuxOpenError::Comment {
      track: 0,
      refusal: CommentRefusal::ChapterField { index: 0 }
    })
  );
  let other = [("CHAPTER002NAME", "premier")];
  let apart = open(fields(&other), chapters(&first)).expect("a table");
  let tag = |read: &AvRead, codec: &str, name: &str| {
    let stream = read.streams.iter().find(|stream| stream.codec == codec);
    stream.expect("a stream").tag(name).map(str::to_owned)
  };
  if let Some(read) = reads(&apart, &[(1, 0, "first")]) {
    assert_eq!(
      tag(&read, "opus", "CHAPTER002NAME").as_deref(),
      Some("premier")
    );
  }
  reads(
    &rewritten(&apart, b"CHAPTER002NAME", b"CHAPTER001NAME"),
    &[(1, 0, "premier")],
  );
  // Of the track read first, it is that track's own.
  let ours = open(chapters(&first), fields(&title)).expect("a table");
  if let Some(read) = reads(&ours, &[(1, 0, "first")]) {
    assert_eq!(
      tag(&read, "theora", "CHAPTER001NAME").as_deref(),
      Some("premier")
    );
  }

  // The same chapter twice.
  let ours = open(chapters(&first), chapters(&first)).expect("a table");
  reads(&ours, &[(1, 0, "first")]);
  libraries_play(&tools, &path, &encoder_spans(&encoded), "one chapter twice");
}

/// An image, and what its header states of it.
struct ImageFile {
  /// What made it, of which pixels.
  name: String,
  data: Vec<u8>,
  mime: &'static str,
  /// FFmpeg's name of its codec.
  codec: &'static str,
  /// Its width, its height, its depth and the colours of its palette.
  size: [u32; 4],
}

/// One of FFmpeg's encoders of still images, and every format of pixels it
/// takes.
struct Cover {
  encoder: &'static str,
  mime: &'static str,
  /// FFmpeg's name of its images' codec, as it reads a picture's.
  codec: &'static str,
  /// Each format of pixels, the depth an image of it has, and the colours
  /// of its palette.
  pixels: &'static [(&'static str, u32, u32)],
}

/// FFmpeg's encoders of the images this crate reads the size of, but for
/// WebP, whose encoder is a library's ([`images`]): each with every format
/// of pixels it offers, which [`images`] holds to the encoder's own list.
///
/// The depths and the colours are stated here of the format of the pixels
/// and the specification of the image, and not read of the bytes or of this
/// crate:
///
/// - a JPEG's depth is its precision times its components (ITU-T T.81,
///   B.2.2; JPEG-LS, T.87, has the same frame header), however few samples
///   its colour planes keep. That is eight bits each, sixteen of grey of
///   sixteen, and nine of a lossless image of red, green and blue, whose
///   differences take one more. It has no palette;
/// - a GIF's colours are three numbers of eight bits out of a palette
///   (GIF89a, sections 18 and 19), of 256 of them by this encoder;
/// - a BMP's is its `biBitCount`: 16 of the formats of 15, 12 and 16 bits.
///   One of eight bits or fewer is of a palette, of all the colours that
///   many bits number where the header counts none (`biClrUsed`);
/// - a TIFF's is the sum of its `BitsPerSample`, one for each component of
///   a pixel (TIFF 6.0, sections 4 to 6, 18 and 21), of 16 bits each where
///   the components have them, and one bit of a bilevel image. Of a palette
///   it is the eight bits that number one of its 256 colours (section 5);
/// - a PNG's is its bit depth times the samples of its colour type (PNG,
///   section 11.2.2): grey, grey and alpha, three colours, and those and
///   alpha. Of a palette the colours are three numbers of eight bits
///   (section 11.2.3), of 256 of them by this encoder.
const COVERS: [Cover; 7] = [
  Cover {
    encoder: "mjpeg",
    mime: "image/jpeg",
    codec: "mjpeg",
    pixels: &[
      ("yuvj420p", 24, 0),
      ("yuvj422p", 24, 0),
      ("yuvj444p", 24, 0),
      ("yuv420p", 24, 0),
      ("yuv422p", 24, 0),
      ("yuv444p", 24, 0),
    ],
  },
  Cover {
    encoder: "ljpeg",
    mime: "image/jpeg",
    codec: "mjpeg",
    pixels: &[
      ("bgr24", 27, 0),
      ("bgra", 36, 0),
      ("bgr0", 27, 0),
      ("yuvj420p", 24, 0),
      ("yuvj444p", 24, 0),
      ("yuvj422p", 24, 0),
      ("yuv420p", 24, 0),
      ("yuv444p", 24, 0),
      ("yuv422p", 24, 0),
    ],
  },
  Cover {
    encoder: "jpegls",
    mime: "image/jpeg",
    codec: "mjpeg",
    pixels: &[
      ("bgr24", 24, 0),
      ("rgb24", 24, 0),
      ("gray", 8, 0),
      ("gray16le", 16, 0),
    ],
  },
  Cover {
    encoder: "gif",
    mime: "image/gif",
    codec: "gif",
    pixels: &[
      ("rgb8", 24, 256),
      ("bgr8", 24, 256),
      ("rgb4_byte", 24, 256),
      ("bgr4_byte", 24, 256),
      ("gray", 24, 256),
      ("pal8", 24, 256),
    ],
  },
  Cover {
    encoder: "bmp",
    mime: "image/bmp",
    codec: "bmp",
    pixels: &[
      ("bgra", 32, 0),
      ("bgr24", 24, 0),
      ("rgb565le", 16, 0),
      ("rgb555le", 16, 0),
      ("rgb444le", 16, 0),
      ("rgb8", 8, 256),
      ("bgr8", 8, 256),
      ("rgb4_byte", 8, 256),
      ("bgr4_byte", 8, 256),
      ("gray", 8, 256),
      ("pal8", 8, 256),
      ("monob", 1, 2),
    ],
  },
  Cover {
    encoder: "tiff",
    mime: "image/tiff",
    codec: "tiff",
    pixels: &[
      ("rgb24", 24, 0),
      ("rgb48le", 48, 0),
      ("pal8", 8, 256),
      ("rgba", 32, 0),
      ("rgba64le", 64, 0),
      ("gray", 8, 0),
      ("ya8", 16, 0),
      ("gray16le", 16, 0),
      ("ya16le", 32, 0),
      ("monob", 1, 0),
      ("monow", 1, 0),
      ("yuv420p", 24, 0),
      ("yuv422p", 24, 0),
      ("yuv440p", 24, 0),
      ("yuv444p", 24, 0),
      ("yuv410p", 24, 0),
      ("yuv411p", 24, 0),
    ],
  },
  Cover {
    encoder: "png",
    mime: "image/png",
    codec: "png",
    pixels: &[
      ("rgb24", 24, 0),
      ("rgba", 32, 0),
      ("rgb48be", 48, 0),
      ("rgba64be", 64, 0),
      ("pal8", 24, 256),
      ("gray", 8, 0),
      ("ya8", 16, 0),
      ("gray16be", 16, 0),
      ("ya16be", 32, 0),
      ("monob", 1, 0),
    ],
  },
];

/// The image of `tests/media/` that FFmpeg's PNG encoder made of `pixels`,
/// 16 by 8 of them: that encoder needs zlib, which the pinned build has none
/// of. They are of an FFmpeg 9.0.2 that has it.
fn png_of(pixels: &str) -> &'static [u8] {
  match pixels {
    "rgb24" => include_bytes!("media/rgb24.png"),
    "rgba" => include_bytes!("media/rgba.png"),
    "rgb48be" => include_bytes!("media/rgb48.png"),
    "rgba64be" => include_bytes!("media/rgba64.png"),
    "pal8" => include_bytes!("media/palette.png"),
    "gray" => include_bytes!("media/gray.png"),
    "ya8" => include_bytes!("media/graya.png"),
    "gray16be" => include_bytes!("media/gray16.png"),
    "ya16be" => include_bytes!("media/graya16.png"),
    "monob" => include_bytes!("media/mono.png"),
    _ => panic!("no PNG of {pixels}"),
  }
}

/// Whether FFmpeg makes the images [`images`] has it make, the law `law`
/// skipped where it does not.
fn encodes_covers(tools: &Tools, law: &str) -> bool {
  let encoders: Vec<&str> = COVERS.iter().map(|cover| cover.encoder).collect();
  tools.encodes(law, &encoders[..6])
}

/// An image of every format of pixels that FFmpeg's encoders of still
/// images take ([`COVERS`]), and beside them: two PNGs of [`png`], the
/// first an icon's size; a TIFF of 300 by 400 pixels of red, green, blue
/// and alpha, and a JPEG of 400 by 300, of FFmpeg's encoders, so that
/// both sides of a picture are past what a byte holds, each in two
/// formats; a GIF of eight colours, `tests/media/palette.gif`,
/// of macOS's `sips`; and the five kinds of still WebP of `cwebp` 1.6,
/// libwebp's program — coded without loss and with, each with alpha and
/// without, and one extended ([`webps`]) —, whose pixels are three colours
/// of eight bits, and as many of alpha where it has any (RFC 9649, sections
/// 2.7 and 3). The size, the depth and the colours of each are stated here,
/// and not read of the bytes.
///
/// An encoder that takes a format of pixels not stated here, or no longer
/// takes one that is, fails the law that asks: none is left out unseen.
fn images(tools: &Tools) -> Vec<ImageFile> {
  let mut images = Vec::new();
  for cover in &COVERS {
    let mut stated: Vec<&str> = cover.pixels.iter().map(|&(pixels, ..)| pixels).collect();
    let mut offered = tools.pixel_formats(cover.encoder);
    stated.sort_unstable();
    offered.sort_unstable();
    assert!(
      offered == stated || cover.encoder == "png" && offered.is_empty(),
      "{}: {offered:?} offered, {stated:?} stated",
      cover.encoder
    );
    for &(pixels, depth, colours) in cover.pixels {
      images.push(ImageFile {
        name: format!("{} {pixels}", cover.encoder),
        data: match cover.encoder {
          "png" => png_of(pixels).to_vec(),
          encoder => image(tools, encoder, pixels),
        },
        mime: cover.mime,
        codec: cover.codec,
        size: [16, 8, depth, colours],
      });
    }
  }
  let [webp, extended] = webps();
  let lossy = include_bytes!("media/lossy.webp").to_vec();
  let lossy_alpha = include_bytes!("media/lossy-alpha.webp").to_vec();
  let lossless_alpha = include_bytes!("media/lossless-alpha.webp").to_vec();
  let eight_colours = include_bytes!("media/palette.gif").to_vec();
  for (name, data, kind, size) in [
    ("an icon", png(32, 32), "png", [32, 32, 32, 0]),
    ("a large PNG", png(300, 200), "png", [300, 200, 32, 0]),
    (
      "a tall TIFF",
      image_of(
        tools,
        "tiff",
        "rgba",
        [300, 400],
        &["-compression_algo", "lzw"],
      ),
      "tiff",
      [300, 400, 32, 0],
    ),
    (
      "a wide JPEG",
      image_of(tools, "mjpeg", "yuvj420p", [400, 300], &[]),
      "jpeg",
      [400, 300, 24, 0],
    ),
    ("eight colours", eight_colours, "gif", [16, 8, 24, 8]),
    ("lossless WebP", webp, "webp", [16, 8, 24, 0]),
    ("extended WebP", extended, "webp", [16, 8, 24, 0]),
    ("lossy WebP", lossy, "webp", [16, 8, 24, 0]),
    ("lossy WebP, alpha", lossy_alpha, "webp", [16, 8, 32, 0]),
    (
      "lossless WebP, alpha",
      lossless_alpha,
      "webp",
      [16, 8, 32, 0],
    ),
  ] {
    images.push(ImageFile {
      name: name.to_owned(),
      data,
      mime: match kind {
        "png" => "image/png",
        "gif" => "image/gif",
        "tiff" => "image/tiff",
        "jpeg" => "image/jpeg",
        _ => "image/webp",
      },
      codec: if kind == "jpeg" { "mjpeg" } else { kind },
      size,
    });
  }
  images
}

/// Holds what opusfile hands an application of a picture to every field
/// its block states, and to the format it finds the data to be of
/// (`opus_picture_tag_parse`): the type, the MIME type, the description,
/// the width, the height, the depth, the colours and the bytes.
fn opusfile_hands_out(
  read: &OpusPicture,
  (kind, description): (u32, &str),
  image: &ImageFile,
  context: &str,
) {
  let OpusPicture::Read {
    kind: read_kind,
    mime,
    description: read_description,
    size,
    format,
    data,
  } = read
  else {
    panic!("{context}: {read:?}");
  };
  let format_of = match image.mime {
    "image/jpeg" => 1,
    "image/png" => 2,
    "image/gif" => 3,
    _ => -1,
  };
  assert_eq!(
    (*read_kind, mime.as_slice(), *size, *format),
    (
      i64::from(kind),
      image.mime.as_bytes(),
      image.size,
      format_of
    ),
    "{context}: {}",
    image.name
  );
  assert_eq!(read_description, description.as_bytes(), "{context}");
  assert!(*data == image.data, "{context}: {}", image.name);
}

/// An image of 16 by 8 pixels of FFmpeg's encoder `encoder`, its pixels of
/// the format `pixels`.
fn image(tools: &Tools, encoder: &str, pixels: &str) -> Vec<u8> {
  image_of(tools, encoder, pixels, [16, 8], &[])
}

/// An image of `width` by `height` pixels of FFmpeg's encoder `encoder`,
/// its pixels of the format `pixels`, the encoder given `options`.
fn image_of(
  tools: &Tools,
  encoder: &str,
  pixels: &str,
  [width, height]: [u32; 2],
  options: &[&str],
) -> Vec<u8> {
  let source = format!("testsrc2=size={width}x{height}");
  let output = std::process::Command::new(&tools.ffmpeg)
    .args(["-v", "error", "-f", "lavfi", "-i", &source])
    .args(["-frames:v", "1", "-pix_fmt", pixels, "-c:v", encoder])
    .args(options)
    // A JPEG of other than full-range samples is asked for so.
    .args(["-strict", "unofficial", "-f", "image2pipe", "-"])
    .output()
    .expect("ffmpeg runs");
  assert!(
    output.status.success() && !output.stdout.is_empty(),
    "{encoder} {pixels}: {}",
    String::from_utf8_lossy(&output.stderr)
  );
  output.stdout
}

/// A PNG of `width` by `height` pixels of red, green, blue and alpha of 8
/// bits each, its pixels in deflate's stored blocks: FFmpeg's PNG encoder
/// needs zlib, which the pinned build has none of.
fn png(width: u32, height: u32) -> Vec<u8> {
  fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
      (0..8).fold(crc ^ u32::from(byte), |crc, _| {
        if crc & 1 == 1 {
          crc >> 1 ^ 0xEDB8_8320
        } else {
          crc >> 1
        }
      })
    })
  }
  let row = 1 + 4 * width as usize;
  let pixels: Vec<u8> = (0..height)
    .flat_map(|_| (0..row).map(|at| if at == 0 { 0 } else { 0x80 }))
    .collect();
  let mut zlib = vec![0x78, 0x01];
  let blocks = pixels.chunks(0xFFFF).count();
  for (nth, block) in pixels.chunks(0xFFFF).enumerate() {
    zlib.push(u8::from(nth + 1 == blocks));
    let length = block.len() as u16;
    zlib.extend(length.to_le_bytes());
    zlib.extend((!length).to_le_bytes());
    zlib.extend(block);
  }
  let (low, high) = pixels.iter().fold((1u32, 0u32), |(low, high), &byte| {
    let low = (low + u32::from(byte)) % 65_521;
    (low, (high + low) % 65_521)
  });
  zlib.extend((high << 16 | low).to_be_bytes());
  let header = [
    &width.to_be_bytes()[..],
    &height.to_be_bytes(),
    &[8, 6, 0, 0, 0],
  ]
  .concat();
  let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
  for (name, data) in [
    (&b"IHDR"[..], &header[..]),
    (b"IDAT", &zlib),
    (b"IEND", &[]),
  ] {
    out.extend((data.len() as u32).to_be_bytes());
    let named = [name, data].concat();
    out.extend(&named);
    out.extend(crc32(&named).to_be_bytes());
  }
  out
}

/// A still WebP of 16 by 8 red pixels, as `cwebp` 1.6 codes it without
/// loss — the image's chunk alone — and the same extended, as `webpmux`
/// lays one with metadata: a canvas of its size before it, and a chunk of
/// XMP after.
fn webps() -> [Vec<u8>; 2] {
  const IMAGE: [u8; 24] =
    *b"VP8L\x0F\0\0\0\x2F\x0F\xC0\x01\0\x07\x10\xF5\x8F\xFE\x07\x22\xA2\xFF\x01\0";
  let riff = |chunks: &[&[u8]]| {
    let chunks = chunks.concat();
    let length = (4 + chunks.len() as u32).to_le_bytes();
    [&b"RIFF"[..], &length, b"WEBP", &chunks].concat()
  };
  let canvas = b"VP8X\x0A\0\0\0\x04\0\0\0\x0F\0\0\x07\0\0";
  let metadata = b"XMP \x0A\0\0\0<rdf:RDF/>";
  [riff(&[&IMAGE]), riff(&[canvas, &IMAGE, metadata])]
}

/// The names FFmpeg's reader gives the picture types (`ff_id3v2_picture_types`),
/// in the order of their numbers.
const PICTURE_TYPES: [&str; 21] = [
  "Other",
  "32x32 pixels 'file icon'",
  "Other file icon",
  "Cover (front)",
  "Cover (back)",
  "Leaflet page",
  "Media (e.g. label side of CD)",
  "Lead artist/lead performer/soloist",
  "Artist/performer",
  "Conductor",
  "Band/Orchestra",
  "Composer",
  "Lyricist/text writer",
  "Recording Location",
  "During recording",
  "During performance",
  "Movie/video screen capture",
  "A bright coloured fish",
  "Illustration",
  "Band/artist logotype",
  "Publisher/Studio logotype",
];

/// **A picture is handed back as its image states**: an image of every
/// format of pixels that FFmpeg's encoders of JPEG, GIF, BMP, TIFF and PNG
/// take, one component to four of them, of one bit to sixteen, and a
/// palette where the format has one; pictures 300 and 400 pixels a side;
/// and still WebPs of every kind ([`images`]). Each is made a picture of
/// its bytes
/// ([`Picture::from_image`]), of every type and of a description, on
/// libopus's stream, libvorbis's and the FLAC encoder's. None of them is
/// refused, nothing of it is reported, and:
///
/// - libavformat, after `avformat_find_stream_info`, hands out each as an
///   attached picture: the codec of its image, its bytes, its type by
///   name, its description, and the width and height of its header;
/// - opusfile hands out each one's type, MIME type, description, width,
///   height, depth, colours and bytes ([`opusfile_hands_out`]);
/// - libvorbisfile and libFLAC, which have no call for a picture of a
///   comment, hand out the field: the same block, in base64.
///
/// Before this law an extended WebP's dimensions were reported lost where
/// every reader hands out the ones its block states (REVIEW-FINAL-3,
/// 111); and a block of the caller's own, whose MIME type named another
/// image than its bytes, was written with nothing said (110), which no
/// caller can state now. A TIFF of a palette was written as one of no
/// colours, with nothing said, and a depth past 32 bits was held by no
/// reader (REVIEW-FINAL-4, 201 and 204); nor was one of four components or
/// of two, of which a crate that counted three at most passed every law
/// (REVIEW-FINAL-5, 302). No picture was taller than a byte holds, and a
/// crate that wrote a height of a byte passed it (REVIEW-FINAL-6, 401).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_picture_is_handed_back_as_its_image_states() {
  let law = "a_picture_is_handed_back_as_its_image_states";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "libvorbis", "flac"]) || !encodes_covers(&tools, law) {
    return;
  }
  // The picture type and the name FFmpeg's reader gives it, and the
  // description, for each image. An icon's type is a PNG's of its size.
  let images = images(&tools);
  let pictures: Vec<((usize, &str, &str), &ImageFile)> = images
    .iter()
    .enumerate()
    .map(|(nth, image)| {
      let kind = match nth % PICTURE_TYPES.len() {
        _ if image.name == "an icon" => 1,
        1 => 3,
        kind => kind,
      };
      let description = match nth {
        0 => "the cover — 鳥",
        1 => "",
        _ => image.name.as_str(),
      };
      ((kind, PICTURE_TYPES[kind], description), image)
    })
    .collect();
  let made: Vec<Picture<'_>> = pictures
    .iter()
    .map(|((kind, _, description), image)| {
      Picture::from_image(*kind as u32, description, &image.data)
        .unwrap_or_else(|refusal| panic!("{}: {refusal}", image.name))
    })
    .collect();
  let blocks: Vec<Vec<u8>> = pictures
    .iter()
    .map(|((kind, _, description), image)| {
      let mime = image.mime.as_bytes();
      let block = sized_block(
        *kind as u32,
        mime,
        description.as_bytes(),
        image.size,
        &image.data,
      );
      format!("METADATA_BLOCK_PICTURE={}", base64(&block)).into_bytes()
    })
    .collect();
  let fields = [("TITLE", "t")];
  let comment = Comment::new().with_fields(&fields).with_pictures(&made);
  for (input, encoder) in [
    (SOUND, "libopus"),
    (SOUND_44K, "libvorbis"),
    (SOUND_44K, "flac"),
  ] {
    let encoded = tools.encode(&[input], &["-c:a", encoder]);
    let path = encoded.dir.path().join("oggoat.ogg");
    let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
    assert_eq!(field_losses(&report, 0), [], "{encoder}");
    std::fs::write(&path, &ours).expect("the file");
    libraries_play(&tools, &path, &encoder_spans(&encoded), "pictures");
    if let Some(read) = tools.avformat(&path) {
      assert_eq!(read.refused, None, "{encoder}");
      assert_eq!(read.streams.len(), 1 + pictures.len(), "{encoder}");
      for (((_, kind, description), image), stream) in pictures.iter().zip(&read.streams[1..]) {
        let name = &image.name;
        assert_eq!(stream.codec, image.codec, "{name}");
        assert!(stream.picture.as_ref() == Some(&image.data), "{name}");
        assert_eq!(stream.tag("comment"), Some(*kind), "{name}");
        assert_eq!(
          stream.tag("title"),
          (!description.is_empty()).then_some(*description)
        );
        let [width, height, ..] = image.size.map(i64::from);
        assert_eq!((stream.width, stream.height), (width, height), "{name}");
      }
    }
    let title = b"TITLE=t".to_vec();
    let library = match encoder {
      "libopus" => {
        if let Some(read) = tools.opusfile_comment(&path) {
          let read = read.expect("opusfile opens the file");
          assert_eq!(read.fields, [title]);
          assert_eq!(read.pictures.len(), pictures.len());
          for (((kind, _, description), image), picture) in pictures.iter().zip(&read.pictures) {
            opusfile_hands_out(picture, (*kind as u32, description), image, encoder);
          }
        }
        continue;
      }
      "libvorbis" => tools.vorbisfile_comment(&path),
      _ => tools.flac_comment(&path, serial(0)),
    };
    if let Some(read) = library {
      let read = read.expect("the library opens the file");
      assert_eq!(read.fields[0], title);
      assert!(read.fields[1..] == blocks, "{encoder}");
    }
  }
}

/// **The page rules a caller sets change the pages, and no packet**: with
/// pages of a quarter second, and with pages of a few hundred bytes,
/// FFmpeg reads the same packets at the same times as with pages of a
/// second.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn the_page_rules_change_the_pages_and_no_packet() {
  let law = "the_page_rules_change_the_pages_and_no_packet";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora", "libvorbis"]) {
    return;
  }
  let encoded = tools.encode(
    &[PICTURES, SOUND_44K],
    &[
      "-c:v",
      "libtheora",
      "-q:v",
      "5",
      "-g",
      "12",
      "-c:a",
      "libvorbis",
      "-q:a",
      "3",
    ],
  );
  let read = |options: Options, name: &str| -> (Vec<ProbedPacket>, usize) {
    let ours = mux(&encoded, Comment::new(), options);
    let path = encoded.dir.path().join(name);
    std::fs::write(&path, &ours).expect("the file");
    libraries_play(&tools, &path, &encoder_spans(&encoded), name);
    let probed = tools.probe(&path);
    assert_eq!(probed.complaints, "");
    (probed.packets(), support::pages(&ours).len())
  };
  let (default, default_pages) = read(Options::default(), "default.ogg");
  let (short, short_pages) = read(
    Options::new().with_page_duration(Duration::from_millis(250)),
    "short.ogg",
  );
  let (small, small_pages) = read(Options::new().with_page_bytes(300), "small.ogg");
  assert!(default_pages < short_pages && default_pages < small_pages);
  let sorted = |mut packets: Vec<ProbedPacket>| {
    packets.sort_by_key(|packet| (packet.stream, packet.pts));
    packets
  };
  let default = sorted(default);
  assert_eq!(default.len(), encoded.packets.len());
  for (name, other) in [("short", sorted(short)), ("small", sorted(small))] {
    assert_eq!(other.len(), default.len(), "{name}");
    for (number, (other, default)) in other.iter().zip(&default).enumerate() {
      assert_eq!(
        (other.stream, other.pts, other.duration, other.key),
        (default.stream, default.pts, default.duration, default.key),
        "{name}: packet {number}"
      );
      assert_eq!(other.data, default.data, "{name}: packet {number}");
    }
  }
}

/// **A stream with no page duration reads at the encoder's times**:
/// with no page duration a short stream's packets would be one page, the
/// page that ends it — where a reader of Vorbis has one position to tell
/// an encoder's delay from a last packet cut short, and FFmpeg's reads
/// the first as the second, timing a last page forward from the page
/// before and a first back from its own (`vorbis_packet`,
/// `oggparsevorbis.c`), as it does FFmpeg's own file of the packets. Here
/// a Vorbis stream's first page of packets is not its last, and the packet
/// cut short has the last page to itself; Opus, whose reader times a first
/// page back from its position even where it is the last, lies on one.
/// FFmpeg reads every packet at the time and for the duration its encoder
/// stated, and decodes every sample from the stream's zero to its end.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_stream_with_no_page_duration_reads_at_the_encoders_times() {
  let law = "a_stream_with_no_page_duration_reads_at_the_encoders_times";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis", "libopus"]) {
    return;
  }
  for arguments in [
    &["-c:a", "libvorbis", "-q:a", "3"][..],
    &["-c:a", "libopus"],
  ] {
    let encoded = tools.encode(&[SOUND], arguments);
    let options = Options::new().with_page_duration(Duration::ZERO);
    let ours = mux(&encoded, Comment::new(), options);
    let streams = read_back(&ours);
    let headers = headers(&encoded.streams[0]);
    let first = &streams[0].pages[streams[0].packets[headers].first_page];
    // Vorbis's first page of packets is not its last; Opus's may be.
    assert!(
      arguments[1] == "libopus" || !first.is_last(),
      "{arguments:?}"
    );
    let path = encoded.dir.path().join("oggoat.ogg");
    std::fs::write(&path, &ours).expect("the file");
    libraries_play(
      &tools,
      &path,
      &encoder_spans(&encoded),
      &format!("{arguments:?}"),
    );
    let probed = tools.probe(&path);
    assert_eq!(probed.complaints, "", "{arguments:?}");
    let read = probed.packets_of(0);
    let written = packets_of(&encoded, 0);
    assert_eq!(read.len(), written.len(), "{arguments:?}");
    for (number, (read, written)) in read.iter().zip(&written).enumerate() {
      assert_eq!(
        (read.pts, read.duration),
        (Some(written.pts), Some(written.duration as i64)),
        "{arguments:?}: packet {number}"
      );
    }
    let (frames, complaints) = tools.decode(&path);
    assert_eq!(complaints, "", "{arguments:?}");
    let samples: i64 = frames
      .lines()
      .map(|line| {
        let duration = line.split(',').nth(3).expect("a duration");
        duration.trim().parse::<i64>().expect("a number")
      })
      .sum();
    let end = written
      .last()
      .map(|packet| packet.pts + packet.duration as i64);
    assert_eq!(Some(samples), end, "{arguments:?}: the samples decoded");
  }
}

/// Sound with a click every 0.37 s, which makes libvorbis switch to its
/// short blocks and back: short blocks right after long ones.
const CLICKS: &str =
  "aevalsrc=0.6*lt(mod(t\\,0.37)\\,0.003)+0.05*sin(2*PI*300*t):sample_rate=48000:duration=6";

/// Writes the packets of `encoded`'s one track, packet `n` offered at
/// `times[n]` — its presentation time and duration, the duration `None`
/// where not stated — with `options`, to the file `name` in the run's
/// directory; answers the file and the report.
fn write_at(
  encoded: &Encoded,
  times: &[(i64, Option<u64>)],
  options: Options,
  name: &str,
) -> (std::path::PathBuf, MuxReport) {
  let tracks = [Track::new(
    Serial::new(serial(0)),
    codec(&encoded.streams[0]),
  )];
  let mut writer = Writer::open(Vec::new(), &tracks, options).expect("a table");
  for (packet, &(pts, duration)) in encoded.packets.iter().zip(times) {
    let offered = match duration {
      Some(duration) => Packet::new(&packet.data, pts, duration),
      None => Packet::without_duration(&packet.data, pts),
    };
    writer
      .write(0, offered)
      .unwrap_or_else(|error| panic!("{name}: the packet at {pts}: {error}"));
  }
  let (bytes, report) = writer.finish().expect("an end");
  let path = encoded.dir.path().join(name);
  std::fs::write(&path, bytes).expect("the file");
  (path, report)
}

/// The page rules the timing laws write with: the default, a page for
/// every packet, and pages of 80 ms.
fn timing_options() -> [Options; 3] {
  [
    Options::default(),
    Options::new().with_page_bytes(1),
    Options::new().with_page_duration(Duration::from_millis(80)),
  ]
}

/// **Vorbis is read at the times and the samples offered**: libvorbis's
/// own packets — a stream of 441 samples, its priming and its last packet
/// cut short, and one whose clicks put short blocks right after long ones —
/// offered at the encoder's times and 16000 samples later, and written
/// with the page rules of [`timing_options`]. FFmpeg's demuxer reads
/// every packet at the time and for the duration offered, and FFmpeg
/// decodes every sample from the first packet's end to the last's, with
/// nothing to complain of.
///
/// Before this law a short stream's packets shared their one page, whose
/// priming FFmpeg read as sound and whose cut it took from the wrong
/// packet; and a short block after a long one inside a page was read
/// late and short, at (1338496, 128) for (1338048, 576).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn vorbis_is_read_at_the_times_and_samples_offered() {
  let law = "vorbis_is_read_at_the_times_and_samples_offered";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis"]) {
    return;
  }
  let tiny = tools.encode(
    &["aevalsrc=sin(2*PI*440*t):sample_rate=44100:duration=0.01"],
    &["-c:a", "libvorbis"],
  );
  // Its priming, a packet, and the last cut short: 441 samples.
  assert_eq!(
    tiny
      .packets
      .iter()
      .map(|packet| (packet.pts, packet.duration))
      .collect::<Vec<_>>(),
    [(-128, 128), (0, 128), (128, 313)]
  );
  let clicks = tools.encode(&[CLICKS], &["-c:a", "libvorbis"]);
  let headers = vorbis::Headers::from_extradata(&clicks.streams[0].extradata).expect("headers");
  let blocks: Vec<u16> = clicks
    .packets
    .iter()
    .map(|packet| headers.block_size(&packet.data).expect("an audio packet"))
    .collect();
  let short_after_long = blocks.windows(2).filter(|pair| pair[1] < pair[0]).count();
  assert!(
    short_after_long >= 10,
    "{short_after_long} short blocks after long ones"
  );

  for encoded in [&tiny, &clicks] {
    for offset in [0, 16_000] {
      for (rule, options) in timing_options().into_iter().enumerate() {
        let times: Vec<(i64, Option<u64>)> = encoded
          .packets
          .iter()
          .map(|packet| (packet.pts + offset, Some(packet.duration)))
          .collect();
        let context = format!("{} packets at +{offset}, rule {rule}", times.len());
        let (path, _) = write_at(encoded, &times, options, "offered.ogg");
        let offered = span(
          times
            .iter()
            .map(|&(pts, duration)| (pts, duration.expect("stated"))),
        );
        libraries_play(
          &tools,
          &path,
          &[(codec(&encoded.streams[0]), offered)],
          &context,
        );
        let probed = tools.probe(&path);
        assert_eq!(probed.complaints, "", "{context}");
        let read = probed.packets_of(0);
        assert_eq!(read.len(), times.len(), "{context}");
        for (number, (read, &(pts, duration))) in read.iter().zip(&times).enumerate() {
          assert_eq!(
            (read.pts, read.duration),
            (Some(pts), duration.map(|duration| duration as i64)),
            "{context}: packet {number}"
          );
        }
        let (frames, complaints) = tools.decode(&path);
        assert_eq!(complaints, "", "{context}");
        let samples: i64 = frames
          .lines()
          .map(|line| {
            let duration = line.split(',').nth(3).expect("a duration");
            duration.trim().parse::<i64>().expect("a number")
          })
          .sum();
        let end = |(pts, duration): (i64, Option<u64>)| pts + duration.expect("stated") as i64;
        assert_eq!(
          samples,
          end(times[times.len() - 1]) - end(times[0]),
          "{context}: the samples decoded"
        );
      }
    }
  }
}

/// **A Vorbis track of one packet is reported**: libvorbis's first
/// packet alone, offered at the encoder's time and 47 872 samples later
/// cut short to 64, as a stream that begins late does. A decoder makes
/// no sample of a stream's first packet: FFmpeg decodes none, and
/// libvorbisfile finds the stream plays none; FFmpeg's
/// demuxer reads the packet at another time than offered — at zero, and
/// as its whole block — and the report names the track
/// ([`Uncarried::VorbisOnePacket`]). Of two packets, nothing is
/// reported.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_vorbis_track_of_one_packet_is_reported() {
  let law = "a_vorbis_track_of_one_packet_is_reported";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis"]) {
    return;
  }
  let tiny = tools.encode(
    &["aevalsrc=sin(2*PI*440*t):sample_rate=44100:duration=0.01"],
    &["-c:a", "libvorbis"],
  );
  let first = |count: usize| Encoded {
    streams: tiny.streams.clone(),
    packets: tiny.packets[..count].to_vec(),
    ffmpeg_ogg: tiny.ffmpeg_ogg.clone(),
    dir: tempfile::tempdir().expect("a directory"),
  };
  let one = first(1);
  for (offered, read) in [((-128, 128), (0, 128)), ((47_872, 64), (47_808, 128))] {
    let (path, report) = write_at(
      &one,
      &[(offered.0, Some(offered.1))],
      Options::default(),
      "one.ogg",
    );
    assert!(
      report
        .uncarried()
        .contains(&Uncarried::VorbisOnePacket { track: 0 }),
      "{offered:?}: {:?}",
      report.uncarried()
    );
    let probed = tools.probe(&path);
    let packets = probed.packets_of(0);
    assert_eq!(packets.len(), 1, "{offered:?}");
    assert_eq!(
      (packets[0].pts, packets[0].duration),
      (Some(read.0), Some(read.1)),
      "{offered:?}"
    );
    let (frames, _) = tools.decode(&path);
    assert_eq!(frames, "", "{offered:?}: no sample");
    // libvorbisfile finds it plays nothing, and decodes nothing.
    libraries_play(
      &tools,
      &path,
      &[(codec(&one.streams[0]), span([offered]))],
      &format!("{offered:?}"),
    );
  }
  let two = first(2);
  let (path, report) = write_at(
    &two,
    &[(-128, Some(128)), (0, Some(128))],
    Options::default(),
    "two.ogg",
  );
  assert!(
    !report
      .uncarried()
      .contains(&Uncarried::VorbisOnePacket { track: 0 })
  );
  libraries_play(
    &tools,
    &path,
    &[(codec(&two.streams[0]), span([(-128, 128), (0, 128)]))],
    "two packets",
  );
}

/// The samples FFmpeg decodes of `path`'s first stream, each channel's
/// counted once.
fn samples_decoded(tools: &Tools, path: &Path) -> usize {
  let output = std::process::Command::new(&tools.ffmpeg)
    .args(["-v", "error", "-i"])
    .arg(path)
    .args(["-map", "0:a:0", "-ac", "1", "-f", "s16le", "-"])
    .output()
    .expect("ffmpeg runs");
  assert!(
    output.status.success(),
    "ffmpeg could not decode {}: {}",
    path.display(),
    String::from_utf8_lossy(&output.stderr)
  );
  output.stdout.len() / 2
}

/// **A packet cut to no sample is reported**: libopus's first three
/// packets, and libvorbis's three, each written at the encoder's times
/// with its last packet cut to no sample — a duration of zero stated —
/// and, beside them, cut to one sample. The cut to none is taken and
/// reported by name ([`Uncarried::CutToNoSample`]): FFmpeg's demuxer
/// hands the packet over lasting one sample of Opus, and of Vorbis a
/// duration not known, where zero was stated; FFmpeg, opusfile and
/// libvorbisfile decode the samples offered, none of the packet's. The cut
/// to one is read lasting one, one sample more is decoded, and nothing
/// is reported.
///
/// Before this law the cut to none was taken with nothing reported.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_packet_cut_to_no_sample_is_reported() {
  let law = "a_packet_cut_to_no_sample_is_reported";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "libvorbis"]) {
    return;
  }
  let opus = tools.encode(&[SOUND], &["-c:a", "libopus", "-b:a", "64k"]);
  let vorbis = tools.encode(
    &["aevalsrc=sin(2*PI*440*t):sample_rate=44100:duration=0.01"],
    &["-c:a", "libvorbis"],
  );
  for (encoded, read_none) in [(&opus, Some(1)), (&vorbis, None)] {
    let three = Encoded {
      streams: encoded.streams.clone(),
      packets: encoded.packets[..3].to_vec(),
      ffmpeg_ogg: encoded.ffmpeg_ogg.clone(),
      dir: tempfile::tempdir().expect("a directory"),
    };
    let codec_name = &encoded.streams[0].codec;
    // Where the encoder's second packet ends: the samples a decoder
    // plays from, after the pre-skip or the first packet's block.
    let skipped = match codec(&encoded.streams[0]) {
      Codec::Opus(head) => i64::from(head.pre_skip()),
      _ => 0,
    };
    for cut in [0u64, 1] {
      let context = format!("{codec_name}, cut to {cut}");
      let mut times: Vec<(i64, Option<u64>)> = three
        .packets
        .iter()
        .map(|packet| (packet.pts, Some(packet.duration)))
        .collect();
      assert!(times[2].1 > Some(1), "{context}: a packet to cut");
      times[2].1 = Some(cut);
      let (path, report) = write_at(&three, &times, Options::default(), "cut.ogg");
      assert_eq!(
        report
          .uncarried()
          .contains(&Uncarried::CutToNoSample { track: 0 }),
        cut == 0,
        "{context}: {report:?}"
      );
      let probed = tools.probe(&path);
      assert_eq!(probed.complaints, "", "{context}");
      let read = probed.packets_of(0);
      assert_eq!(read.len(), 3, "{context}");
      for (number, (read, &(pts, duration))) in read.iter().zip(&times).enumerate() {
        let duration = duration.map(|duration| duration as i64);
        let duration = if number == 2 && cut == 0 {
          read_none
        } else {
          duration
        };
        assert_eq!(
          (read.pts, read.duration),
          (Some(pts), duration),
          "{context}: packet {number}"
        );
      }
      let offered = span(
        times
          .iter()
          .map(|&(pts, duration)| (pts, duration.expect("stated"))),
      );
      // Of Opus, from the stream's start less its pre-skip; of Vorbis,
      // from the first packet's end.
      let played = match codec(&encoded.streams[0]) {
        Codec::Opus(_) => offered[2] - offered[0] - skipped,
        _ => offered[2] - offered[1],
      };
      assert_eq!(
        samples_decoded(&tools, &path) as i64,
        played,
        "{context}: FFmpeg's samples"
      );
      libraries_play(
        &tools,
        &path,
        &[(codec(&three.streams[0]), offered)],
        &context,
      );
    }
  }
}

/// **A Vorbis first packet that lasts other than FFmpeg reads it is
/// reported**: libvorbis's three packets of 441 samples, offered at the
/// encoder's times and 16000 samples later, the first stating 128 — the
/// quarter of its short block and of the short block FFmpeg's reader
/// takes to lie before it — or 127, 0 or 2000, each ending where the
/// encoder's ends. FFmpeg's demuxer reads the first packet ending there
/// and lasting 128 whatever it states — offered at (15 873, 127), as
/// (15 872, 128) — and every other as offered; FFmpeg and libvorbisfile
/// decode the samples offered. A first packet of 128 is not reported,
/// and one of another duration is ([`Uncarried::VorbisFirstDuration`]).
///
/// Before this law the first packet's duration was taken as stated with
/// nothing reported.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_vorbis_first_packet_read_otherwise_is_reported() {
  let law = "a_vorbis_first_packet_read_otherwise_is_reported";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis"]) {
    return;
  }
  let tiny = tools.encode(
    &["aevalsrc=sin(2*PI*440*t):sample_rate=44100:duration=0.01"],
    &["-c:a", "libvorbis"],
  );
  let encoder: Vec<(i64, u64)> = tiny
    .packets
    .iter()
    .map(|packet| (packet.pts, packet.duration))
    .collect();
  assert_eq!(encoder, [(-128, 128), (0, 128), (128, 313)]);
  for offset in [0, 16_000] {
    for first in [128u64, 127, 0, 2000] {
      let context = format!("+{offset}, the first lasting {first}");
      let mut times: Vec<(i64, Option<u64>)> = encoder
        .iter()
        .map(|&(pts, duration)| (pts + offset, Some(duration)))
        .collect();
      times[0] = (offset - first as i64, Some(first));
      let (path, report) = write_at(&tiny, &times, Options::default(), "first.ogg");
      assert_eq!(
        report
          .uncarried()
          .contains(&Uncarried::VorbisFirstDuration { track: 0 }),
        first != 128,
        "{context}: {report:?}"
      );
      let probed = tools.probe(&path);
      assert_eq!(probed.complaints, "", "{context}");
      let read = probed.packets_of(0);
      assert_eq!(read.len(), 3, "{context}");
      let mut expected = times.clone();
      expected[0] = (offset - 128, Some(128));
      for (number, (read, &(pts, duration))) in read.iter().zip(&expected).enumerate() {
        assert_eq!(
          (read.pts, read.duration),
          (Some(pts), duration.map(|duration| duration as i64)),
          "{context}: packet {number}"
        );
      }
      let offered = span(
        times
          .iter()
          .map(|&(pts, duration)| (pts, duration.expect("stated"))),
      );
      assert_eq!(
        samples_decoded(&tools, &path) as i64,
        offered[2] - offered[1],
        "{context}: FFmpeg's samples"
      );
      libraries_play(
        &tools,
        &path,
        &[(codec(&tiny.streams[0]), offered)],
        &context,
      );
    }
  }
}

/// Whether FFmpeg's complaints are only that a key frame shares its page
/// with the frame after it: its reader takes a page's key frame flag from
/// the page's position, which states the frame after, and mends it from
/// the frame's own bits (`ogg_validate_keyframe`, `oggdec.c`).
fn only_keyframes_mended(complaints: &str) -> bool {
  complaints
    .lines()
    .all(|line| line.contains("Broken file, keyframe not correctly marked"))
}

/// **Video is read at the times offered**: libtheora's frames and
/// libvpx's two-pass frames with their alternate references — a stream of
/// one frame, and the encoder's frames as they are, later by 100 ticks,
/// with gaps of two ticks among them and before the last, each frame
/// stating the time to the next, a tick, or nothing; and for VP8 each
/// alternate reference given two, three, five and nine times in a row, a
/// run of invisible frames, at its times and with gaps — written with the
/// page rules of [`timing_options`].
/// FFmpeg's demuxer reads every frame shown at the time offered, and an
/// invisible VP8 frame at the time of the frame shown after it; FFmpeg
/// decodes the pictures of its own file of the encoder's frames, each at
/// the time offered. The durations a page cannot state are reported.
///
/// Before this law FFmpeg read a frame after a gap that the frame before
/// it did not state at the end of that frame — three frames offered at 0,
/// 1 and 10 were read at 0, 1 and 2 — and a single frame offered at 10
/// at 0; a run of invisible frames was refused.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn video_is_read_at_the_times_offered() {
  let law = "video_is_read_at_the_times_offered";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora", "libvpx"]) {
    return;
  }
  let theora = tools.encode(&[PICTURES_25], &["-c:v", "libtheora", "-g", "12"]);
  let vp8 = tools.encode_two_pass(
    PICTURES_LONG,
    &[
      "-c:v",
      "libvpx",
      "-b:v",
      "100k",
      "-g",
      "30",
      "-auto-alt-ref",
      "1",
      "-lag-in-frames",
      "16",
    ],
  );
  for encoded in [&theora, &vp8] {
    let vp8 = encoded.streams[0].codec == "vp8";
    let shown = |packet: &EncodedPacket| !vp8 || packet.data[0] & 0x10 != 0;
    let (reference, _) = tools.decode(&encoded.ffmpeg_ogg);
    let reference = decoded_frames(&reference);
    let with_packets = |packets: Vec<EncodedPacket>| Encoded {
      streams: encoded.streams.clone(),
      packets,
      ffmpeg_ogg: encoded.ffmpeg_ogg.clone(),
      dir: tempfile::tempdir().expect("a directory"),
    };
    let one = with_packets(encoded.packets[..1].to_vec());
    // Runs of two, three, five and nine invisible frames: each of
    // libvpx's alternate references, given again.
    let runs: Vec<Encoded> = if vp8 {
      [2, 3, 5, 9]
        .map(|run| {
          let mut packets = Vec::new();
          for packet in &encoded.packets {
            let times = if shown(packet) { 1 } else { run };
            packets.extend(std::iter::repeat_n(packet.clone(), times));
          }
          with_packets(packets)
        })
        .into()
    } else {
      Vec::new()
    };
    // The frames shown, from zero, and whether a gap of two ticks comes
    // before each — among them, and before the last — but never right
    // after the first frame, nor two in a row, which no page lets
    // FFmpeg's reader read.
    let gap_before = |nth: i64, last: i64| {
      let among = |nth: i64| nth >= 3 && nth % 9 == 3;
      among(nth) || (nth == last && nth >= 2 && !among(nth - 1))
    };
    // What each frame states of its duration: the time to the next frame
    // shown, a tick, or nothing.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Stated {
      ToNext,
      Tick,
      Nothing,
    }
    let mut cases: Vec<(&Encoded, i64, bool, Stated)> = vec![
      (&one, 10, false, Stated::Tick),
      (encoded, 0, false, Stated::Tick),
      (encoded, 100, false, Stated::Nothing),
      (encoded, 100, true, Stated::ToNext),
      (encoded, 0, true, Stated::Tick),
      (encoded, 0, true, Stated::Nothing),
    ];
    for run in &runs {
      cases.extend([
        (run, 0, false, Stated::Tick),
        (run, 100, true, Stated::Tick),
      ]);
    }
    for (stream, offset, gaps, stated) in cases {
      // Each frame shown at its time; an invisible one at the time of the
      // frame shown after it, as libvpx states it.
      let count = stream.packets.iter().filter(|packet| shown(packet)).count() as i64;
      let mut shown_times = Vec::new();
      let mut at = offset;
      for nth in 0..count {
        if gaps && gap_before(nth, count - 1) {
          at += 2;
        }
        shown_times.push(at);
        at += 1;
      }
      let mut times = Vec::new();
      let mut nth = 0;
      for packet in &stream.packets {
        let pts = shown_times[nth.min(shown_times.len() - 1)];
        let to_next = shown_times
          .get(nth + 1)
          .map_or(1, |next| (next - pts) as u64);
        let duration = match (stated, shown(packet)) {
          (Stated::Nothing, _) => None,
          (Stated::ToNext, true) => Some(to_next),
          (Stated::ToNext, false) => Some(0),
          (Stated::Tick, _) => Some(1),
        };
        times.push((pts, duration));
        nth += usize::from(shown(packet));
      }
      for (rule, options) in timing_options().into_iter().enumerate() {
        let context = format!(
          "{} of {} frames at +{offset}, gaps {gaps}, {stated:?}, rule {rule}",
          encoded.streams[0].codec,
          stream.packets.len()
        );
        let (path, report) = write_at(stream, &times, options, "offered.ogg");
        let stated_long = times
          .iter()
          .zip(&stream.packets)
          .any(|(&(_, duration), packet)| {
            shown(packet) && duration.is_some_and(|duration| duration != 1)
          });
        assert_eq!(
          report
            .uncarried()
            .contains(&Uncarried::FrameDurations { track: 0 }),
          stated_long,
          "{context}"
        );
        let probed = tools.probe(&path);
        assert!(
          only_keyframes_mended(&probed.complaints),
          "{context}: {}",
          probed.complaints
        );
        let read = probed.packets_of(0);
        assert_eq!(read.len(), stream.packets.len(), "{context}");
        for (number, ((read, written), &(pts, _))) in
          read.iter().zip(&stream.packets).zip(&times).enumerate()
        {
          assert_eq!(read.data, written.data, "{context}: packet {number}");
          assert_eq!(read.key, written.key, "{context}: packet {number}");
          assert_eq!(read.pts, Some(pts), "{context}: packet {number}");
        }
        let (frames, complaints) = tools.decode_at_read_times(&path);
        assert!(
          only_keyframes_mended(&complaints),
          "{context}: {complaints}"
        );
        let frames = decoded_frames(&frames);
        assert_eq!(frames.len(), shown_times.len(), "{context}");
        for (number, ((ours, theirs), &pts)) in
          frames.iter().zip(&reference).zip(&shown_times).enumerate()
        {
          assert_eq!(ours.1, theirs.1, "{context}: picture {number}");
          assert_eq!(ours.0, pts, "{context}: picture {number}'s time");
        }
      }
    }
  }
}

/// Writes the packets of `encoded`'s one video track a tick apart from
/// zero, `stills[n]` ticks more before its `n`th frame shown and an
/// invisible VP8 frame at the time of the frame shown after it, with
/// `options`, to the file `name` in the run's directory — as a caller
/// does that, refused a frame after a gap, writes first a frame at the
/// tick the refusal names: of Theora a packet of no bytes, which repeats
/// the frame before it, and then the frame refused; of VP8, which has
/// none, the encoder's frame there, the frame refused, and then its next
/// frame after the gap. Holds that each refusal names the tick after the
/// frame shown before it, and that the frame shown after the one refused
/// is refused the same until a frame is written there.
fn write_bridged(
  encoded: &Encoded,
  stills: &BTreeMap<usize, i64>,
  options: Options,
  name: &str,
) -> Bridged {
  let theora = encoded.streams[0].codec == "theora";
  let shown = |data: &[u8]| theora || data[0] & 0x10 != 0;
  let tracks = [Track::new(
    Serial::new(serial(0)),
    codec(&encoded.streams[0]),
  )];
  let mut writer = Writer::open(Vec::new(), &tracks, options).expect("a table");
  let mut written: Vec<(Vec<u8>, i64)> = Vec::new();
  let mut refusals = Vec::new();
  // The tick the next frame shown is offered at, and the encoder's frames
  // shown before it.
  let mut at = 0;
  let mut nth = 0;
  let mut packets = encoded.packets.iter();
  'packets: while let Some(packet) = packets.next() {
    let still = stills.get(&nth).copied().unwrap_or(0);
    if !shown(&packet.data) {
      writer
        .write(0, Packet::new(&packet.data, at + still, 0))
        .unwrap_or_else(|error| panic!("{name}: an invisible frame at {at}: {error}"));
      written.push((packet.data.clone(), at + still));
      continue;
    }
    at += still;
    nth += 1;
    loop {
      let refusal = match writer.write(0, Packet::new(&packet.data, at, 1)) {
        Ok(()) => break,
        Err(WriteError::Refused(MuxRefusal::Packet { track: 0, refusal })) => refusal,
        Err(error) => panic!("{name}: the frame at {at}: {error}"),
      };
      let (bridge, named): (i64, fn(i64, i64) -> PacketRefusal) = match refusal {
        PacketRefusal::GapAfterFirstFrame { bridge, .. } => (bridge, |pts, bridge| {
          PacketRefusal::GapAfterFirstFrame { pts, bridge }
        }),
        PacketRefusal::GapAfterGap { bridge, .. } => (bridge, |pts, bridge| {
          PacketRefusal::GapAfterGap { pts, bridge }
        }),
        PacketRefusal::Vp8GapAfterRun { bridge, .. } => (bridge, |pts, bridge| {
          PacketRefusal::Vp8GapAfterRun { pts, bridge }
        }),
        refusal => panic!("{name}: the frame at {at}: {refusal}"),
      };
      let last_shown = written
        .iter()
        .rev()
        .find(|(data, _)| data.is_empty() || shown(data))
        .map(|&(_, pts)| pts);
      assert_eq!(Some(bridge - 1), last_shown, "{name}: {refusal}");
      assert_eq!(refusal, named(at, bridge), "{name}");
      let next = packets
        .clone()
        .find(|packet| shown(&packet.data))
        .expect("a frame after the one refused");
      match writer.write(0, Packet::new(&next.data, at + 1, 1)) {
        Err(WriteError::Refused(MuxRefusal::Packet { track: 0, refusal })) => {
          assert_eq!(refusal, named(at + 1, bridge), "{name}");
        }
        taken => panic!("{name}: the frame after the one refused: {taken:?}"),
      }
      refusals.push(refusal);
      let bridging: &[u8] = if theora { &[] } else { &packet.data };
      writer
        .write(0, Packet::new(bridging, bridge, 1))
        .unwrap_or_else(|error| panic!("{name}: the frame at {bridge}: {error}"));
      written.push((bridging.to_vec(), bridge));
      if !theora {
        continue 'packets;
      }
    }
    written.push((packet.data.clone(), at));
    at += 1;
  }
  let (bytes, _) = writer.finish().expect("an end");
  let path = encoded.dir.path().join(name);
  std::fs::write(&path, bytes).expect("the file");
  Bridged {
    path,
    written,
    refusals,
  }
}

/// What [`write_bridged`] wrote.
struct Bridged {
  /// The file.
  path: std::path::PathBuf,
  /// Each packet written, and its time.
  written: Vec<(Vec<u8>, i64)>,
  /// The refusals of frames after a gap.
  refusals: Vec<PacketRefusal>,
}

/// **A frame refused after a gap is taken after a frame at the tick its
/// refusal names**: libtheora's frames, and libvpx's — of one pass, and
/// of two with alternate references given twice, a run of two invisible
/// frames — with a still of four ticks after the first frame, two of
/// three in a row, and, of the runs, one right after the frame shown
/// after the first run; written with the page rules of
/// [`timing_options`] by a caller that, refused, writes a frame at the
/// tick named first ([`write_bridged`]): of Theora a packet of no bytes,
/// of VP8 the encoder's frame. Each refusal is the one its gap is named
/// for, the frame after it is refused the same, and then the frame is
/// taken. FFmpeg's demuxer reads every packet written at the time
/// written, an invisible VP8 frame at the time of the frame shown after
/// it; FFmpeg decodes the pictures of its own file of the encoder's
/// frames, each at the time written, and of a packet of no bytes none:
/// the picture before it is shown on through its tick.
///
/// Before this law a refusal named no tick, and a caller that dropped
/// the frame refused had every frame after it refused: 59 of 60 frames
/// after a still right after the first.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_frame_refused_after_a_gap_is_taken_after_a_frame_at_the_tick_named() {
  let law = "a_frame_refused_after_a_gap_is_taken_after_a_frame_at_the_tick_named";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora", "libvpx"]) {
    return;
  }
  let theora = tools.encode(&[PICTURES_25], &["-c:v", "libtheora", "-g", "12"]);
  let vp8 = tools.encode(&[PICTURES_25], &["-c:v", "libvpx", "-b:v", "300k"]);
  let arf = tools.encode_two_pass(
    PICTURES_LONG,
    &[
      "-c:v",
      "libvpx",
      "-b:v",
      "100k",
      "-g",
      "30",
      "-auto-alt-ref",
      "1",
      "-lag-in-frames",
      "16",
    ],
  );
  let shown = |packet: &EncodedPacket| packet.data[0] & 0x10 != 0;
  assert!(vp8.packets.iter().all(shown), "libvpx's one pass");
  let mut packets = Vec::new();
  for packet in &arf.packets {
    let times = if shown(packet) { 1 } else { 2 };
    packets.extend(std::iter::repeat_n(packet.clone(), times));
  }
  // The frame shown after the first run, by its number among the frames
  // shown.
  let after_run = arf
    .packets
    .iter()
    .position(|packet| !shown(packet))
    .map(|run| {
      arf.packets[..run]
        .iter()
        .filter(|packet| shown(packet))
        .count()
    })
    .expect("an alternate reference");
  let runs = Encoded {
    streams: arf.streams.clone(),
    packets,
    ffmpeg_ogg: arf.ffmpeg_ogg.clone(),
    dir: tempfile::tempdir().expect("a directory"),
  };
  let stills = BTreeMap::from([(1, 4), (10, 3), (11, 3)]);
  let cases: [(&Encoded, BTreeMap<usize, i64>, &[&str]); 3] = [
    (
      &theora,
      stills.clone(),
      &["GapAfterFirstFrame", "GapAfterGap"],
    ),
    (&vp8, stills, &["GapAfterFirstFrame", "GapAfterGap"]),
    (
      &runs,
      BTreeMap::from([(after_run + 1, 4)]),
      &["Vp8GapAfterRun"],
    ),
  ];
  for (encoded, stills, named) in cases {
    let theora = encoded.streams[0].codec == "theora";
    let shown = |data: &[u8]| theora || data.first().is_some_and(|byte| byte & 0x10 != 0);
    let (reference, _) = tools.decode(&encoded.ffmpeg_ogg);
    let reference = decoded_frames(&reference);
    for (rule, options) in timing_options().into_iter().enumerate() {
      let context = format!(
        "{} of {} packets, rule {rule}",
        encoded.streams[0].codec,
        encoded.packets.len()
      );
      let Bridged {
        path,
        written,
        refusals,
      } = write_bridged(encoded, &stills, options, "bridged.ogg");
      let kinds: Vec<String> = refusals
        .iter()
        .map(|refusal| {
          let debug = format!("{refusal:?}");
          debug[..debug.find(' ').unwrap_or(debug.len())].to_owned()
        })
        .collect();
      assert_eq!(kinds, named, "{context}");
      let probed = tools.probe(&path);
      assert!(
        only_keyframes_mended(&probed.complaints),
        "{context}: {}",
        probed.complaints
      );
      let read = probed.packets_of(0);
      assert_eq!(read.len(), written.len(), "{context}");
      for (number, (read, (data, pts))) in read.iter().zip(&written).enumerate() {
        // An invisible frame at the time of the frame shown after it.
        let at = if data.is_empty() || shown(data) {
          *pts
        } else {
          written[number..]
            .iter()
            .find(|(data, _)| shown(data))
            .map_or(*pts, |&(_, pts)| pts)
        };
        assert_eq!(&read.data, data, "{context}: packet {number}");
        assert_eq!(read.pts, Some(at), "{context}: packet {number}");
      }
      // The encoder's pictures at the times written; of a packet of no
      // bytes none, the picture before it shown on through its tick.
      let pictures: Vec<i64> = written
        .iter()
        .filter(|(data, _)| !data.is_empty() && shown(data))
        .map(|&(_, pts)| pts)
        .collect();
      let (frames, complaints) = tools.decode_at_read_times(&path);
      assert!(
        only_keyframes_mended(&complaints),
        "{context}: {complaints}"
      );
      let frames = decoded_frames(&frames);
      assert_eq!(frames.len(), pictures.len(), "{context}");
      assert_eq!(reference.len(), pictures.len(), "{context}");
      for (number, ((ours, theirs), &pts)) in
        frames.iter().zip(&reference).zip(&pictures).enumerate()
      {
        assert_eq!(ours.1, theirs.1, "{context}: picture {number}");
        assert_eq!(ours.0, pts, "{context}: picture {number}'s time");
      }
    }
  }
}

/// **A frame too long to follow a gap is taken after a frame at the tick
/// its refusal names**: libtheora's frames of noise, each longer than a
/// page holds beside the frame before it ([`GAP_FRAME_BYTES_MAX`]), the
/// first two at ticks 0 and 1 and the third at 10. The third is refused
/// by name ([`PacketRefusal::GapFrameTooLarge`]), naming tick 9 in its
/// field and its text, and refused the same when offered again; a packet
/// of no bytes written at the tick named takes the gap, and the same
/// frame is then taken. FFmpeg's demuxer reads the four packets at 0, 1,
/// 9 and 10, and FFmpeg decodes the encoder's three pictures at 0, 1 and
/// 10, each as it decodes FFmpeg's own file of them.
///
/// Before this law the refusal named no tick, where the refusals of the
/// other gaps did.
///
/// [`GAP_FRAME_BYTES_MAX`]: oggoat::mapping::GAP_FRAME_BYTES_MAX
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_frame_too_long_after_a_gap_is_taken_after_a_frame_at_the_tick_named() {
  let law = "a_frame_too_long_after_a_gap_is_taken_after_a_frame_at_the_tick_named";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora"]) {
    return;
  }
  let encoded = tools.encode(
    &["testsrc2=size=320x240:rate=25:duration=0.12,noise=alls=100:allf=t+u"],
    &["-c:v", "libtheora", "-q:v", "10"],
  );
  let frames = packets_of(&encoded, 0);
  assert_eq!(frames.len(), 3, "the encoder's frames");
  assert!(
    frames
      .iter()
      .all(|frame| frame.data.len() > oggoat::mapping::GAP_FRAME_BYTES_MAX),
    "frames too long to follow a gap"
  );
  let tracks = [Track::new(
    Serial::new(serial(0)),
    codec(&encoded.streams[0]),
  )];
  let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
  for (frame, pts) in frames[..2].iter().zip(0..) {
    writer
      .write(0, Packet::new(&frame.data, pts, 1))
      .expect("a frame in step");
  }
  let long = &frames[2].data;
  for _ in 0..2 {
    let refused = writer
      .write(0, Packet::new(long, 10, 1))
      .expect_err("a frame too long after a gap");
    assert!(
      refused
        .to_string()
        .ends_with("a frame at 9 ticks, which takes the gap, is to be written first"),
      "{refused}"
    );
    let WriteError::Refused(refused) = refused else {
      panic!("{refused}")
    };
    assert_eq!(
      refused,
      MuxRefusal::Packet {
        track: 0,
        refusal: PacketRefusal::GapFrameTooLarge {
          pts: 10,
          bytes: long.len(),
          most: oggoat::mapping::GAP_FRAME_BYTES_MAX,
          bridge: 9,
        },
      }
    );
  }
  writer
    .write(0, Packet::new(&[], 9, 1))
    .expect("a packet of no bytes at the tick named");
  writer
    .write(0, Packet::new(long, 10, 1))
    .expect("the frame, in step");
  let (bytes, report) = writer.finish().expect("an end");
  assert_eq!(report.uncarried().len(), 1, "{report:?}");
  assert!(
    matches!(report.uncarried()[0], Uncarried::EncoderComment { .. }),
    "{report:?}"
  );
  let path = encoded.dir.path().join("bridged.ogg");
  std::fs::write(&path, bytes).expect("the file");
  let probed = tools.probe(&path);
  assert!(
    only_keyframes_mended(&probed.complaints),
    "{}",
    probed.complaints
  );
  let read = probed.packets_of(0);
  let written: [(&[u8], i64); 4] = [
    (&frames[0].data, 0),
    (&frames[1].data, 1),
    (&[], 9),
    (long, 10),
  ];
  assert_eq!(read.len(), written.len());
  for (number, (read, (data, pts))) in read.iter().zip(written).enumerate() {
    assert_eq!(read.data, data, "packet {number}");
    assert_eq!(read.pts, Some(pts), "packet {number}");
  }
  let (reference, _) = tools.decode(&encoded.ffmpeg_ogg);
  let reference = decoded_frames(&reference);
  let (pictures, complaints) = tools.decode_at_read_times(&path);
  // The key frame after the gap ends on the page of the frame before it,
  // which FFmpeg's reader takes for no key frame's.
  assert!(only_keyframes_mended(&complaints), "{complaints}");
  let pictures = decoded_frames(&pictures);
  assert_eq!(pictures.len(), 3);
  assert_eq!(reference.len(), 3);
  for (number, ((ours, theirs), pts)) in pictures.iter().zip(&reference).zip([0, 1, 10]).enumerate()
  {
    assert_eq!(ours.1, theirs.1, "picture {number}");
    assert_eq!(ours.0, pts, "picture {number}'s time");
  }
}

/// Sound of twelve seconds, to run under pictures spread by gaps.
const SOUND_LONG: &str = "aevalsrc=sin(2*PI*(200+30*t)*t):sample_rate=48000:duration=12";
/// The same at the rate of a compact disc.
const SOUND_LONG_44K: &str = "aevalsrc=sin(2*PI*(200+30*t)*t):sample_rate=44100:duration=12";

/// The ticks the frames of `frames` are offered at: one after another
/// from zero, but for a gap of 1.2 s or of 3.2 s, in turn, before every
/// key frame but the first, and a gap of a frame or of 0.24 s, in turn,
/// before the twelfth frame after each key frame and before the last —
/// never right after the first frame nor right after a gap, which no
/// page lets FFmpeg's reader read, and where `most` frames from a key
/// frame are counted at most, only where the frames up to the next key
/// frame stay within it.
fn spread(frames: &[&EncodedPacket], most: u64) -> Vec<i64> {
  let (mut long, mut short) = ([30, 80].into_iter().cycle(), [1, 6].into_iter().cycle());
  let mut ticks: Vec<i64> = Vec::with_capacity(frames.len());
  let (mut key_tick, mut key_nth, mut after_gap) = (0, 0, false);
  for (nth, frame) in frames.iter().enumerate() {
    let next = ticks.last().map_or(0, |last| last + 1);
    let gap = if nth < 2 || after_gap {
      0
    } else if frame.key {
      long.next().expect("a gap")
    } else if nth - key_nth == 12 || nth == frames.len() - 1 {
      let gap = short.next().expect("a gap");
      // The last frame before the next key frame, or the stream's.
      let last = frames[nth..]
        .iter()
        .position(|frame| frame.key)
        .map_or(frames.len() - 1, |key| nth + key - 1);
      let distance = next + gap + (last - nth) as i64 - key_tick;
      if distance as u64 <= most { gap } else { 0 }
    } else {
      0
    };
    let tick = next + gap;
    after_gap = gap > 0;
    if frame.key {
      (key_tick, key_nth) = (tick, nth);
    }
    ticks.push(tick);
  }
  ticks
}

/// **Video with sound, written in the order of their times, is read at
/// the times offered, gaps and all**: libtheora's frames with libopus's
/// packets, and libvpx's with libvorbis's, the frames spread by gaps of
/// one frame, of 0.24 s, of 1.2 s and of 3.2 s ([`spread`]) — past a
/// page's span, and several — and every packet written in the order of
/// the time it begins at, with pages of a second and of 200 ms, each
/// track ended as its packets end, or none before the file. Nothing is
/// refused. FFmpeg's demuxer reads every frame and every packet of sound
/// at the time offered, and the sound for its duration, with nothing to
/// complain of but key frames it mends; no page of video holds more of
/// its frames than its span, though a frame after a gap shares its page
/// with the frame before it; and where each track ends as its packets
/// do, no page of data lies a page's span or more after a page it
/// precedes in time.
///
/// Before this law a frame after a gap past a page's span was refused as
/// having no packet to share its page with
/// ([`oggoat::page::PageRefusal::NoPacketToJoin`]), and every frame after
/// it: the sound had handed out the page the video held, all but the
/// frame before the gap, which was carried to the next page — where the
/// framing did not look for it.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn video_with_sound_in_time_order_is_read_at_the_times_offered() {
  let law = "video_with_sound_in_time_order_is_read_at_the_times_offered";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora", "libvpx", "libopus", "libvorbis"]) {
    return;
  }
  let theora = tools.encode(
    &[PICTURES_LONG, SOUND_LONG],
    &[
      "-c:v",
      "libtheora",
      "-q:v",
      "5",
      "-g",
      "25",
      "-c:a",
      "libopus",
    ],
  );
  let vp8 = tools.encode(
    &[PICTURES_LONG, SOUND_LONG_44K],
    &[
      "-c:v",
      "libvpx",
      "-b:v",
      "300k",
      "-g",
      "25",
      "-auto-alt-ref",
      "0",
      "-c:a",
      "libvorbis",
    ],
  );
  for encoded in [&theora, &vp8] {
    let video = encoded
      .streams
      .iter()
      .position(|stream| matches!(stream.codec.as_str(), "theora" | "vp8"))
      .expect("a video stream");
    let codecs: Vec<Codec<'_>> = encoded.streams.iter().map(codec).collect();
    let most = match codecs[video] {
      Codec::Theora(headers) => (1 << headers.key_frame_shift()) - 1,
      _ => u64::MAX,
    };
    let packets: Vec<Vec<&EncodedPacket>> = (0..encoded.streams.len())
      .map(|stream| packets_of(encoded, stream))
      .collect();
    let ticks = spread(&packets[video], most);
    // What each packet is offered as: a frame at its tick, for a tick; a
    // packet of sound as the encoder stated it.
    let offered = |track: usize, nth: usize| -> (i64, u64) {
      if track == video {
        (ticks[nth], 1)
      } else {
        (packets[track][nth].pts, packets[track][nth].duration)
      }
    };
    let nanos = |track: usize, pts: i64| -> i128 {
      let (seconds, ticks) = encoded.streams[track].time_base;
      i128::from(pts) * 1_000_000_000 * i128::from(seconds) / i128::from(ticks)
    };
    let tick_nanos = nanos(video, 1);
    let spans: Vec<(Codec<'_>, Span)> = codecs
      .iter()
      .enumerate()
      .map(|(track, codec)| {
        let times = (0..packets[track].len()).map(|nth| offered(track, nth));
        (*codec, span(times))
      })
      .collect();
    // Every packet, in the order of the time it begins at.
    let mut order: Vec<(i128, usize, usize)> = packets
      .iter()
      .enumerate()
      .flat_map(|(track, list)| (0..list.len()).map(move |nth| (track, nth)))
      .map(|(track, nth)| (nanos(track, offered(track, nth).0), track, nth))
      .collect();
    order.sort();
    let tracks: Vec<Track<'_>> = codecs
      .iter()
      .enumerate()
      .map(|(index, codec)| Track::new(Serial::new(serial(index)), *codec))
      .collect();
    let read_as = read_as(encoded);
    for page_millis in [1000u64, 200] {
      for ended in [true, false] {
        let context = format!(
          "{} with {} gaps, pages of {page_millis} ms, ended {ended}",
          encoded.streams[video].codec,
          ticks
            .windows(2)
            .filter(|pair| pair[1] > pair[0] + 1)
            .count()
        );
        let options = Options::new().with_page_duration(Duration::from_millis(page_millis));
        let mut writer = Writer::open(Vec::new(), &tracks, options).expect("a table");
        for &(_, track, nth) in &order {
          let (pts, duration) = offered(track, nth);
          writer
            .write(track, Packet::new(&packets[track][nth].data, pts, duration))
            .unwrap_or_else(|error| {
              panic!("{context}: packet {nth} of track {track}, at {pts}: {error}")
            });
          if ended && nth == packets[track].len() - 1 {
            writer.end_track(track).expect("an end");
          }
        }
        let (bytes, report) = writer.finish().expect("an end");
        // The video, ended by the file's end, has its last pages leave
        // late, and they are reported; the sound ends last.
        let late = report
          .uncarried()
          .iter()
          .filter(|entry| !matches!(entry, Uncarried::EncoderComment { .. }))
          .copied()
          .collect::<Vec<_>>();
        let expected = if ended {
          Vec::new()
        } else {
          vec![Uncarried::PagesLate { track: video }]
        };
        assert_eq!(late, expected, "{context}");
        let path = encoded.dir.path().join("in-order.ogg");
        std::fs::write(&path, &bytes).expect("the file");
        libraries_play(&tools, &path, &spans, &context);

        let probed = tools.probe(&path);
        assert!(
          only_keyframes_mended(&probed.complaints),
          "{context}: {}",
          probed.complaints
        );
        for (track, list) in packets.iter().enumerate() {
          let read = probed.packets_of(read_as[track]);
          assert_eq!(read.len(), list.len(), "{context}: track {track}");
          for (nth, (read, written)) in read.iter().zip(list).enumerate() {
            let (pts, duration) = offered(track, nth);
            assert_eq!(
              read.data, written.data,
              "{context}: track {track}, packet {nth}"
            );
            assert_eq!(
              read.pts,
              Some(pts),
              "{context}: track {track}, packet {nth}"
            );
            if track != video {
              assert_eq!(
                read.duration,
                Some(duration as i64),
                "{context}: track {track}, packet {nth}"
              );
            }
          }
        }

        // No page of video holds more frames than its span.
        let streams = read_back(&bytes);
        let page_nanos = i128::from(page_millis) * 1_000_000;
        let frames_most = ((page_nanos + tick_nanos - 1) / tick_nanos) as usize;
        let mut frames_on = BTreeMap::new();
        for packet in &streams[video].packets[headers(&encoded.streams[video])..] {
          *frames_on.entry(packet.last_page).or_insert(0) += 1;
        }
        for (page, &frames) in &frames_on {
          assert!(
            frames <= frames_most,
            "{context}: page {page} of video holds {frames} frames"
          );
        }

        // The pages of data in the order they lie, each at the time its
        // position states.
        let time_of = |track: usize, granule: u64| -> i128 {
          match codecs[track] {
            Codec::Theora(headers) => {
              let shift = headers.key_frame_shift();
              let frames = (granule >> shift) + (granule & ((1 << shift) - 1));
              frames as i128 * tick_nanos
            }
            Codec::Vp8(_) => (granule >> 32) as i128 * tick_nanos,
            Codec::Opus(head) => nanos(track, granule as i64 - i64::from(head.pre_skip())),
            _ => nanos(track, granule as i64),
          }
        };
        let pages = support::pages(&bytes);
        let last_pages: Vec<usize> = (0..tracks.len())
          .map(|track| {
            pages
              .iter()
              .rposition(|page| page.serial == serial(track) && page.completed() > 0)
              .expect("a page")
          })
          .collect();
        let mut latest: Option<(usize, i128)> = None;
        for (number, page) in pages.iter().enumerate() {
          let track = (page.serial - serial(0)) as usize;
          if page.completed() == 0 || page.granule == 0 || page.granule == u64::MAX {
            continue;
          }
          if !ended && last_pages[track] == number {
            // The page held until the file ends.
            continue;
          }
          let time = time_of(track, page.granule);
          if let Some((before, end)) = latest {
            assert!(
              end - time < page_nanos,
              "{context}: page {number}, of track {track}, ends at {time} ns, after page \
               {before}, which ends at {end} ns"
            );
          }
          if latest.is_none_or(|(_, end)| time > end) {
            latest = Some((number, time));
          }
        }
      }
    }
  }
}

/// A packet offered at `pts` for `duration` ticks, a key frame or not.
fn offered(data: Vec<u8>, pts: i64, duration: u64, key: bool) -> EncodedPacket {
  EncodedPacket {
    stream: 0,
    pts,
    duration,
    key,
    data,
  }
}

/// `packets` written as a track of `codec` and of the serial number
/// `serial`.
fn written(codec: Codec<'_>, serial: u32, packets: &[EncodedPacket]) -> (Vec<u8>, MuxReport) {
  let tracks = [Track::new(Serial::new(serial), codec)];
  let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
  for packet in packets {
    writer
      .write(0, Packet::new(&packet.data, packet.pts, packet.duration))
      .expect("a packet");
  }
  writer.finish().expect("an end")
}

/// What libavformat hands over of a track of `codec` and `packets` where
/// it hands over what was offered: the header's fields, the clock in its
/// lowest terms, and every packet's times, flag and bytes. The extradata
/// is taken out and answered apart, where the codec has any: Vorbis's and
/// Theora's are laced with the comment header.
fn hands_over(codec: &Codec<'_>, packets: &[EncodedPacket]) -> AvStream {
  let word = |bytes: &[u8]| {
    bytes
      .iter()
      .fold(0, |word, &byte| word << 8 | i64::from(byte))
  };
  let rate = codec.tick_rate();
  let (ticks, seconds) = (i64::from(rate.ticks), i64::from(rate.seconds));
  let (mut a, mut b) = (ticks, seconds);
  while b != 0 {
    (a, b) = (b, a % b);
  }
  let stream = AvStream {
    aspect: (0, 1),
    time_base: (seconds / a, ticks / a),
    packets: packets
      .iter()
      .map(|packet| AvPacket {
        pts: packet.pts,
        duration: packet.duration as i64,
        key: packet.key,
        size: packet.data.len(),
        checksum: support::checksum(&packet.data),
      })
      .collect(),
    ..AvStream::default()
  };
  match codec {
    Codec::Opus(head) => AvStream {
      codec: "opus".to_owned(),
      sample_rate: 48_000,
      channels: i64::from(head.channels()),
      padding: i64::from(head.pre_skip()),
      extradata: head.packet().to_vec(),
      ..stream
    },
    Codec::Vorbis(headers) => AvStream {
      codec: "vorbis".to_owned(),
      sample_rate: i64::from(headers.sample_rate()),
      channels: i64::from(headers.channels()),
      ..stream
    },
    Codec::Flac(info) => AvStream {
      codec: "flac".to_owned(),
      sample_rate: i64::from(info.sample_rate()),
      channels: i64::from(info.channels()),
      extradata: info.first_packet(1)[17..].to_vec(),
      ..stream
    },
    Codec::Theora(headers) => {
      // The Theora specification, 6.2: the picture's width and height,
      // and the shape of its pixels.
      let id = headers.identification();
      AvStream {
        codec: "theora".to_owned(),
        width: word(&id[14..17]),
        height: word(&id[17..20]),
        aspect: (word(&id[30..33]), word(&id[33..36])),
        ..stream
      }
    }
    Codec::Vp8(header) => {
      let id = header.first_packet();
      AvStream {
        codec: "vp8".to_owned(),
        width: word(&id[8..10]),
        height: word(&id[10..12]),
        aspect: (word(&id[12..15]), word(&id[15..18])),
        ..stream
      }
    }
    _ => unreachable!("a codec this crate writes"),
  }
}

/// **What was offered is handed back**: `packets`, written as a track of
/// `codec` and of the serial number `serial`, are what libavformat hands
/// over ([`hands_over`]), the headers byte for byte, and what the codec's
/// own library plays ([`libraries_play`]); the file's pages state the
/// serial number. Answers the report.
fn is_handed_back(
  tools: &Tools,
  path: &Path,
  context: &str,
  (codec, serial): (Codec<'_>, u32),
  packets: &[EncodedPacket],
) -> MuxReport {
  let (bytes, report) = written(codec, serial, packets);
  assert!(
    support::pages(&bytes)
      .iter()
      .all(|page| page.serial == serial),
    "{context}"
  );
  std::fs::write(path, bytes).expect("the file");
  if let Some(mut read) = tools.avformat_packets(path) {
    assert_eq!((read.refused, read.streams.len()), (None, 1), "{context}");
    let mut stream = read.streams.remove(0);
    let expected = hands_over(&codec, packets);
    let laced = match &codec {
      Codec::Vorbis(headers) => Some([headers.identification(), headers.setup()]),
      Codec::Theora(headers) => Some([headers.identification(), headers.setup()]),
      _ => None,
    };
    if let Some(headers) = laced {
      let extradata = std::mem::take(&mut stream.extradata);
      for header in headers {
        assert!(
          extradata.windows(header.len()).any(|run| run == header),
          "{context}"
        );
      }
    }
    // The stream's own start and duration are FFmpeg's, summed of the
    // packets'.
    (stream.start, stream.duration) = (0, 0);
    stream.tags.clear();
    assert_eq!(stream, expected, "{context}");
  }
  let times = packets.iter().map(|packet| (packet.pts, packet.duration));
  libraries_play(tools, path, &[(codec, span(times))], context);
  report
}

/// The report's entries but an encoder's own comment header, which every
/// Vorbis and Theora track of FFmpeg's encoders has.
fn learned(report: &MuxReport) -> Vec<Uncarried> {
  let entries = report.uncarried().iter().copied();
  entries
    .filter(|entry| !matches!(entry, Uncarried::EncoderComment { .. }))
    .collect()
}

/// The serial numbers the laws on values give their tracks in turn: both
/// ends of 32 bits, and of 31.
const SERIALS: [u32; 5] = [0, 1, i32::MAX as u32, 1 << 31, u32::MAX];

/// Bytes to write over a header, each run at its place.
type Edits<'a> = &'a [(usize, &'a [u8])];

/// `bytes`, `edits` written over them.
fn edited(bytes: &[u8], edits: Edits<'_>) -> Vec<u8> {
  let mut bytes = bytes.to_vec();
  for (at, edit) in edits {
    bytes[*at..*at + edit.len()].copy_from_slice(edit);
  }
  bytes
}

/// **What a sound track's header states is handed back**: of OpusHeads of
/// both versions, of every mapping family written, of one to 255
/// channels, of the least and the most pre-skip, input rate and gain; of
/// STREAMINFO blocks of the least and the most rate, channels, bits and
/// block, of frame sizes no frame has, and of an MD5; and of Vorbis
/// identification headers of the least and the most sample rate, of every
/// bitrate and of other channel counts — each under another of the serial
/// numbers at the ends of their 32 bits. libavformat hands the headers
/// over byte for byte, the rate, the channels, the pre-skip and every
/// packet's times, and opusfile, libvorbisfile and libFLAC what each
/// reads of a header ([`is_handed_back`]). What a library reader does not
/// open, and an MD5 nothing checks, are reported.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn what_a_sound_tracks_header_states_is_handed_back() {
  let law = "what_a_sound_tracks_header_states_is_handed_back";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis"]) {
    return;
  }
  let vorbis = tools.encode(
    &["sine=duration=0.3:sample_rate=44100"],
    &["-c:a", "libvorbis"],
  );
  let path = vorbis.dir.path().join("header.ogg");
  let mut serials = SERIALS.into_iter().cycle();
  let mut next = || serials.next().expect("a cycle");

  // RFC 7845, section 5.1: the version, the channels, the pre-skip, the
  // input rate, the gain, the family and its table.
  type Opus<'a> = (u8, u8, u16, u32, i16, u8, &'a [u8]);
  let every: Vec<u8> = [255, 0].into_iter().chain(0..255).collect();
  let heads: [Opus<'_>; 11] = [
    (1, 1, 312, 48_000, 0, 0, &[]),
    (0, 1, 312, 48_000, 0, 0, &[]),
    (1, 2, 0, 0, i16::MIN, 0, &[]),
    (1, 2, u16::MAX, u32::MAX, i16::MAX, 0, &[]),
    (1, 1, 312, 48_000, 0, 1, &[1, 0, 0]),
    (1, 1, 312, 48_000, 0, 1, &[1, 0, 255]),
    (1, 8, 312, 48_000, 0, 1, &[8, 0, 7, 6, 5, 4, 3, 2, 1, 0]),
    (1, 2, 312, 48_000, 0, 1, &[3, 2, 0, 0]),
    (1, 4, 312, 48_000, 0, 2, &[4, 0, 0, 1, 2, 3]),
    (1, 2, 312, 48_000, 0, 255, &[1, 1, 1, 0]),
    (1, 255, 312, 48_000, 0, 255, &every),
  ];
  for (version, channels, pre_skip, rate, gain, family, table) in heads {
    let mut head = b"OpusHead".to_vec();
    head.extend([version, channels]);
    head.extend(pre_skip.to_le_bytes());
    head.extend(rate.to_le_bytes());
    head.extend(gain.to_le_bytes());
    head.push(family);
    head.extend(table);
    // A frame of 20 ms a stream, each but the last behind its length.
    let streams = table.first().copied().unwrap_or(1);
    let mut data = [0xF8, 2, 0xFF, 0xFE].repeat(usize::from(streams) - 1);
    data.extend([0xF8, 0xFF, 0xFE]);
    let frames: Vec<EncodedPacket> = (0..80)
      .map(|nth| offered(data.clone(), nth * 960 - i64::from(pre_skip), 960, true))
      .collect();
    let parsed = opus::Head::parse(&head).expect("a head");
    let context = format!("{head:?}");
    let track = (Codec::Opus(parsed), next());
    let report = is_handed_back(&tools, &path, &context, track, &frames);
    let reported = [Uncarried::OpusFamily { track: 0, family }];
    assert_eq!(
      report.uncarried(),
      if family < 2 { &[][..] } else { &reported },
      "{context}"
    );
  }

  // RFC 9639, section 8.2: the least and the most samples of a block and
  // bytes of a frame, the rate, the channels, the bits, the total and the
  // MD5; and the samples of the frames written of it.
  type Flac = ([u16; 2], [u32; 2], u32, u8, u8, u64, u8, u32);
  let blocks: [Flac; 8] = [
    ([4096, 4096], [0, 0], 44_100, 2, 16, 0, 0, 4096),
    (
      [4096, 4096],
      [0xFF_FFFF, 1],
      (1 << 20) - 1,
      1,
      4,
      0,
      0,
      4096,
    ),
    ([16, 65_535], [5, 9], 1, 8, 32, 4 * 4096, 0, 4096),
    ([65_535, 65_535], [0, 0], 655_350, 8, 24, 0, 0, 65_535),
    ([16, 16], [1, 1], 96_000, 2, 8, 4 * 16, 0, 16),
    ([4608, 4608], [0, 0], 8_000, 3, 12, 0, 0, 4608),
    ([4608, 4608], [0, 0], 8_000, 5, 20, 0, 0, 4608),
    ([4608, 4608], [0, 0], 8_000, 7, 17, 0, 0, 4608),
  ];
  for ([least, most], bytes, rate, channels, bits, total, md5, samples) in blocks {
    let packed =
      u64::from(rate) << 44 | u64::from(channels - 1) << 41 | u64::from(bits - 1) << 36 | total;
    let mut block = [least.to_be_bytes(), most.to_be_bytes()].concat();
    block.extend(
      bytes
        .iter()
        .flat_map(|bytes| bytes.to_be_bytes()[1..].to_vec()),
    );
    block.extend(packed.to_be_bytes());
    block.extend([md5; 16]);
    let info = flac::StreamInfo::from_extradata(&block).expect("a block");
    let frames: Vec<EncodedPacket> = (0..4u64)
      .map(|nth| {
        // Of blocks of other sizes a frame codes its first sample.
        let first = nth * u64::from(samples);
        let data = if least == most {
          synth::flac_silence(samples, nth, channels, bits)
        } else {
          synth::flac_silent_block(samples, first, channels, bits)
        };
        offered(data, first as i64, u64::from(samples), true)
      })
      .collect();
    let context = format!("{block:?}");
    let report = is_handed_back(
      &tools,
      &path,
      &context,
      (Codec::Flac(info), next()),
      &frames,
    );
    assert_eq!(report.uncarried(), [], "{context}");
  }

  // The Vorbis I specification, 4.2.2: the channels, the rate and the
  // most, the nominal and the least bitrate.
  let Codec::Vorbis(encoder) = codec(&vorbis.streams[0]) else {
    panic!("a Vorbis stream")
  };
  let most = (i32::MAX as u32).to_le_bytes();
  let edits: [Edits<'_>; 6] = [
    &[],
    &[(12, &[1, 0, 0, 0])],
    &[(12, &most)],
    &[(12, &[0x01, 0xB8, 0x0B, 0x00])],
    &[(16, &[1, 0, 0, 128, 255, 255, 255, 127, 255, 255, 255, 255])],
    &[(16, &[255; 12])],
  ];
  for edits in edits {
    let identification = edited(encoder.identification(), edits);
    let headers = vorbis::Headers::new(&identification, encoder.setup()).expect("headers");
    let context = format!("{identification:?}");
    let report = is_handed_back(
      &tools,
      &path,
      &context,
      (Codec::Vorbis(headers), next()),
      &vorbis.packets,
    );
    assert_eq!(report.uncarried(), [], "{context}");
  }
}

/// **What a video track's header states is handed back, or refused by
/// name**: of libtheora's identification header, with pictures of other
/// sizes and at other places in its frame, pixels of any shape, other
/// rates, colour spaces, bitrates, revisions, pixel formats and key frame
/// shifts, and of VP8 headers of other sizes and shapes, libavformat hands
/// over the picture's size, the shape as its two terms, the clock and
/// every frame's times ([`is_handed_back`]).
///
/// A header whose format does not allow it, or whose size FFmpeg does not
/// take, is refused: a Theora picture that does not end in its frame's
/// last block each way, the reserved pixel format, a reserved bit
/// ([`HeaderRefusal::TheoraIdentification`]), and a VP8 picture of 65 535
/// pixels each way ([`HeaderRefusal::Vp8Dimensions`]). The file either
/// would make is written here, of a header of the same length put in
/// place of one taken: libavformat hands over another size than it
/// states.
///
/// Before this law both were written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn what_a_video_tracks_header_states_is_handed_back_or_refused() {
  let law = "what_a_video_tracks_header_states_is_handed_back_or_refused";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libtheora", "libvpx"]) {
    return;
  }
  let pictures = "testsrc2=size=160x120:rate=25:duration=0.4";
  let theora = tools.encode(&[pictures], &["-c:v", "libtheora"]);
  let vp8 = tools.encode(&[pictures], &["-c:v", "libvpx", "-b:v", "300k"]);
  let path = theora.dir.path().join("header.ogg");
  let mut serials = SERIALS.into_iter().cycle();
  let mut next = || serials.next().expect("a cycle");
  let size = |path: &Path| {
    let read = tools.avformat(path)?;
    Some((read.streams[0].width, read.streams[0].height))
  };

  let Codec::Theora(encoder) = codec(&theora.streams[0]) else {
    panic!("a Theora stream")
  };
  // The Theora specification, 6.2: the picture's width and height at byte
  // 14, 24 bits each, and its offsets; the aspect ratio at 30; the colour
  // space at 36 and the bitrate after it; then six bits of quality, five
  // of the shift, two of the pixel format and three reserved.
  let base = encoder.identification();
  let last = base[41];
  let edits: [Edits<'_>; 16] = [
    &[],
    &[(14, &[0, 0, 150, 0, 0, 113, 0, 0])],
    &[(14, &[0, 0, 150, 0, 0, 113, 5, 3])],
    &[(14, &[0, 0, 145, 0, 0, 113, 15, 15])],
    &[(14, &[0, 0, 160, 0, 0, 128, 0, 0])],
    &[(30, &[0, 0, 4, 0, 0, 3])],
    &[(30, &[0, 0, 8, 0, 0, 6])],
    &[(30, &[0; 6])],
    &[(30, &[0, 0, 2, 0, 0, 0])],
    &[(30, &[255, 255, 255, 255, 255, 254])],
    &[(22, &[0, 0, 0, 50, 0, 0, 0, 2])],
    &[(36, &[2, 255, 255, 255])],
    &[(9, &[0])],
    &[(9, &[255])],
    &[(41, &[last & 0xE0 | 2 << 3])],
    &[(41, &[last & 0xE0 | 3 << 3])],
  ];
  for edits in edits {
    let identification = edited(base, edits);
    let headers = theora::Headers::new(&identification, encoder.setup()).expect("headers");
    let context = format!("{identification:?}");
    let track = (Codec::Theora(headers), next());
    let report = is_handed_back(&tools, &path, &context, track, &theora.packets);
    assert_eq!(report.uncarried(), [], "{context}");
  }
  let (plain, _) = written(Codec::Theora(encoder), 7, &theora.packets);
  // A picture wider than its frame, taller, of 16 pixels across and of
  // none; and a frame of none.
  let misread: [(Edits<'_>, (i64, i64)); 5] = [
    (&[(14, &[0, 0, 161, 0, 0, 120])], (161, 120)),
    (&[(14, &[0, 0, 160, 0, 0, 129])], (160, 129)),
    (&[(14, &[0, 0, 16, 0, 0, 16])], (16, 16)),
    (&[(14, &[0; 6])], (0, 0)),
    (&[(10, &[0; 4])], (160, 120)),
  ];
  for (edits, stated) in misread {
    let identification = edited(base, edits);
    assert_eq!(
      theora::Headers::new(&identification, encoder.setup()),
      Err(HeaderRefusal::TheoraIdentification)
    );
    std::fs::write(&path, rewritten(&plain, base, &identification)).expect("the file");
    if let Some(read) = size(&path) {
      assert_ne!(read, stated, "{identification:?}");
    }
  }
  // A picture 16 pixels short of its frame, which libavformat reads right
  // where FFmpeg's decoder is there to tell it; one past the frame's
  // edge, to the right and up; the reserved
  // pixel format, and a reserved bit; and a frame past FFmpeg's size.
  let refused: [Edits<'_>; 6] = [
    &[(14, &[0, 0, 144, 0, 0, 120])],
    &[(20, &[1, 0])],
    &[(20, &[0, 9])],
    &[(41, &[last & 0xE0 | 1 << 3])],
    &[(41, &[last | 1])],
    &[(10, &[255; 4])],
  ];
  for edits in refused {
    let identification = edited(base, edits);
    assert_eq!(
      theora::Headers::new(&identification, encoder.setup()),
      Err(HeaderRefusal::TheoraIdentification)
    );
  }

  for (width, height, aspect) in [
    (160, 120, (0, 1)),
    (320, 240, (0, 1)),
    (1, 1, (1, 1)),
    (16_383, 15_872, (0, 1)),
    (65_535, 1, (0, 1)),
    (160, 120, (8, 6)),
    (160, 120, (0xFF_FFFF, 0xFF_FFFE)),
    (160, 120, (0, 0)),
    (160, 120, (0, 5)),
  ] {
    let header = vp8::Header::new(width, height, (25, 1))
      .and_then(|header| header.with_aspect_ratio(aspect.0, aspect.1))
      .expect("a header");
    let context = format!("{width}x{height} at {aspect:?}");
    let track = (Codec::Vp8(header), next());
    let report = is_handed_back(&tools, &path, &context, track, &vp8.packets);
    assert_eq!(report.uncarried(), [], "{context}");
  }
  let header = vp8::Header::new(160, 120, (25, 1)).expect("a header");
  let (plain, _) = written(Codec::Vp8(header), 7, &vp8.packets);
  let most = u16::MAX;
  assert_eq!(
    vp8::Header::new(most, most, (25, 1)),
    Err(HeaderRefusal::Vp8Dimensions {
      width: most,
      height: most
    })
  );
  let first = header.first_packet();
  let refused = edited(&first, &[(8, &[255; 4])]);
  std::fs::write(&path, rewritten(&plain, &first, &refused)).expect("the file");
  if let Some(read) = size(&path) {
    assert_ne!(read, (i64::from(most), i64::from(most)));
  }
}

/// `bytes`, every position past zero its pages state moved `ticks` later.
fn moved_later(bytes: &[u8], ticks: u64) -> Vec<u8> {
  let mut out = bytes.to_vec();
  for page in support::pages(bytes) {
    if page.granule == 0 || page.granule == u64::MAX {
      continue;
    }
    out[page.at + 6..page.at + 14].copy_from_slice(&(page.granule + ticks).to_le_bytes());
  }
  resealed(out)
}

/// **A start is read as offered, or refused**: packets of libopus,
/// libvorbis, libtheora and libvpx, written from the encoder's times moved
/// by one tick to 2⁵⁶ ticks, are handed back at the times offered, every
/// one, and opusfile and libvorbisfile play as many samples as from zero.
///
/// The latest start each has is handed back too, and a tick later a packet
/// is refused ([`PacketRefusal::Unrepresentable`],
/// [`PacketRefusal::Vp8FrameCount`]): sound may end at a
/// position of 2⁶² ticks, and video where its positions count no further.
/// The file Opus past its last position would be is made here, of the one
/// taken: libavformat does not hand over all of its packets.
///
/// Before this law such sound was written up to the last position 63 bits
/// state, with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_start_is_read_as_offered_or_refused() {
  let law = "a_start_is_read_as_offered_or_refused";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "libvorbis", "libtheora", "libvpx"]) {
    return;
  }
  let pictures = "testsrc2=size=160x120:rate=25:duration=0.4";
  for (input, arguments) in [
    (
      "sine=duration=0.3:sample_rate=48000",
      &["-c:a", "libopus"][..],
    ),
    (
      "sine=duration=0.3:sample_rate=44100",
      &["-c:a", "libvorbis"],
    ),
    (pictures, &["-c:v", "libtheora"]),
    (pictures, &["-c:v", "libvpx", "-b:v", "300k"]),
  ] {
    let encoded = tools.encode(&[input], arguments);
    let codec = codec(&encoded.streams[0]);
    let path = encoded.dir.path().join("start.ogg");
    let end = encoded.packets.last().expect("a packet");
    let end = end.pts + end.duration as i64;
    // The latest start: of sound, where the last position is 2⁶² — of
    // Opus past the pre-skip; of Theora, where the first frame, the one
    // key frame, is the last its shift of six bits leaves room to count;
    // of VP8, where the last frame is the last 31 bits count.
    let latest = match codec {
      Codec::Opus(head) => (1 << 62) - end - i64::from(head.pre_skip()),
      Codec::Vorbis(_) => (1 << 62) - end,
      Codec::Theora(_) => (1 << 57) - 2,
      _ => (1 << 31) - 1 - end,
    };
    let from = |start: i64| -> Vec<EncodedPacket> {
      let moved = encoded.packets.iter().cloned();
      moved
        .map(|packet| EncodedPacket {
          pts: packet.pts + start,
          ..packet
        })
        .collect()
    };
    let mut starts = vec![
      1,
      2,
      100,
      48_000,
      1 << 30,
      1 << 32,
      1 << 48,
      (1 << 53) + 1,
      1 << 56,
    ];
    starts.retain(|&start| start < latest);
    starts.push(latest);
    for start in starts {
      let context = format!("{} from {start}", encoded.streams[0].codec);
      let report = is_handed_back(&tools, &path, &context, (codec, 1), &from(start));
      // The encoder's own first packet ends at zero.
      let late = [Uncarried::VorbisLateStart {
        track: 0,
        start: start as u64,
      }];
      let named = matches!(codec, Codec::Vorbis(_));
      let named = if named { &late[..] } else { &[] };
      assert_eq!(learned(&report), named, "{context}");
    }
    let (tracks, late) = ([Track::new(Serial::new(1), codec)], from(latest + 1));
    let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
    let refused = late.iter().find_map(|packet| {
      let offered = Packet::new(&packet.data, packet.pts, packet.duration);
      writer.write(0, offered).err()
    });
    assert!(
      matches!(
        refused,
        Some(WriteError::Refused(MuxRefusal::Packet {
          track: 0,
          refusal: PacketRefusal::Unrepresentable { .. } | PacketRefusal::Vp8FrameCount { .. }
        }))
      ),
      "{}: {refused:?}",
      encoded.streams[0].codec
    );
    if encoded.streams[0].codec == "opus" {
      let (bytes, _) = written(codec, 1, &from(latest));
      std::fs::write(&path, moved_later(&bytes, 1)).expect("the file");
      if let Some(read) = tools.avformat_packets(&path) {
        let read: usize = read.streams.iter().map(|stream| stream.packets.len()).sum();
        assert!(read < encoded.packets.len(), "{read} packets");
      }
    }
  }
}

/// **A FLAC frame's number is what the reader places it by, and one that
/// does not follow is refused by name** (REVIEW-FINAL-3, 101): frames
/// numbered from zero and from three, one after the other, are read as the
/// samples they hold, by libavformat and by libFLAC, of blocks of one size
/// and of several. A frame numbered past the one before it, the same, or
/// before it, is refused ([`PacketRefusal::FlacNumber`]), and the frame
/// that follows is taken after it.
///
/// The file the first of these would be is made here, its frames' numbers
/// 0, 2 and 3 in place of 0, 1 and 2: of its 3072 samples libFLAC decodes
/// 4096, a block of silence where the number jumps, at the times
/// libavformat hands over for 3072.
///
/// Before this law the jump was written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_flac_frames_number_follows_the_one_before_or_is_refused() {
  let law = "a_flac_frames_number_follows_the_one_before_or_is_refused";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("numbers.ogg");
  let mut block = synth::flac_streaminfo(2, 44_100, 16);
  block[..4].copy_from_slice(&[4, 0, 4, 0]);
  let fixed = flac::StreamInfo::from_extradata(&block).expect("a block");
  block[..4].copy_from_slice(&[2, 0, 4, 0]);
  let varied = flac::StreamInfo::from_extradata(&block).expect("a block");
  let frame = |nth: i64, data| offered(data, nth * 1024, 1024, true);
  let numbered = |nth: i64, number| frame(nth, synth::flac_silence(1024, number, 2, 16));
  let counted = |nth: i64, first| frame(nth, synth::flac_silent_block(1024, first, 2, 16));
  for first in [0, 3, 1 << 20] {
    let frames: Vec<EncodedPacket> = (0..3)
      .map(|nth| numbered(nth, first + nth as u64))
      .collect();
    let context = format!("from frame {first}");
    let report = is_handed_back(&tools, &path, &context, (Codec::Flac(fixed), 1), &frames);
    let numbered = [Uncarried::FlacNumberedFrom {
      track: 0,
      coded: first * 1024,
    }];
    let numbered = if first == 0 { &[][..] } else { &numbered };
    assert_eq!(report.uncarried(), numbered, "{context}");
    let frames: Vec<EncodedPacket> = (0..3)
      .map(|nth| counted(nth, first * 1024 + nth as u64 * 1024))
      .collect();
    let context = format!("from sample {}", first * 1024);
    let report = is_handed_back(&tools, &path, &context, (Codec::Flac(varied), 1), &frames);
    assert_eq!(report.uncarried(), numbered, "{context}");
  }
  for (info, unit, make) in [
    (fixed, 1, &numbered as &dyn Fn(i64, u64) -> EncodedPacket),
    (varied, 1024, &counted),
  ] {
    let tracks = [Track::new(Serial::new(1), Codec::Flac(info))];
    let mut muxer = Muxer::open(&tracks, Options::default()).expect("a table");
    let mut pages = muxer.headers().expect("the header pages");
    while pages.next().is_some() {}
    drop(pages);
    let mut offer = |packet: &EncodedPacket| {
      let packet = Packet::new(&packet.data, packet.pts, packet.duration);
      muxer
        .write(0, packet)
        .map(|mut pages| while pages.next().is_some() {})
    };
    for nth in 0..2 {
      assert_eq!(offer(&make(nth as i64, (nth + 3) * unit)), Ok(()));
    }
    for number in [6, 4, 3, 0] {
      assert_eq!(
        offer(&make(2, number * unit)),
        Err(MuxRefusal::Packet {
          track: 0,
          refusal: PacketRefusal::FlacNumber {
            expected: 5 * 1024,
            coded: number * 1024
          }
        })
      );
    }
    assert_eq!(offer(&make(2, 5 * unit)), Ok(()));
  }
  let frames: Vec<EncodedPacket> = (0..4).map(|nth| numbered(nth, nth as u64)).collect();
  let (bytes, _) = written(Codec::Flac(fixed), 1, &frames[..3]);
  let jumped = rewritten(&bytes, &frames[2].data, &frames[3].data);
  let jumped = rewritten(&jumped, &frames[1].data, &frames[2].data);
  std::fs::write(&path, jumped).expect("the file");
  if let Some(read) = tools.flac(&path, 1) {
    assert_eq!(read["decoded"], 4096);
  }
  if let Some(read) = tools.avformat_packets(&path) {
    let times: Vec<i64> = read.streams[0]
      .packets
      .iter()
      .map(|read| read.pts)
      .collect();
    assert_eq!(times, [0, 1024, 2048]);
  }
}

/// **libFLAC seeks a stream to the samples it plays there, or the report
/// names the number its frames begin at** (REVIEW-FINAL-4, 203): seven
/// frames of FFmpeg's FLAC encoder, from its first and from its third and
/// its tenth, the times counted from zero and the bytes as they are. Each
/// file plays whole, from its start. Of the frames from the encoder's
/// first, a seek to every place tried returns the samples played from
/// there, and nothing is reported. Of the others, whose frames are not
/// numbered from zero, no seek does: each fails, or returns other samples
/// than played — and the report is [`Uncarried::FlacNumberedFrom`] with
/// the first frame's number, alone. The same holds over a sink that seeks,
/// whose STREAMINFO states the samples written.
///
/// Before this law the cuts were written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_flac_stream_seeks_to_what_it_plays_or_its_numbers_are_reported() {
  let law = "a_flac_stream_seeks_to_what_it_plays_or_its_numbers_are_reported";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["flac"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND_44K], &["-c:a", "flac"]);
  let Codec::Flac(info) = codec(&encoded.streams[0]) else {
    panic!("a FLAC stream");
  };
  let info = info.with_total_samples(0, None).expect("no total");
  let frames = packets_of(&encoded, 0);
  let block = frames[0].duration as i64;
  let path = encoded.dir.path().join("cut.ogg");
  let end = 7 * block;
  let sought = [
    0,
    1,
    1024,
    block - 1,
    block,
    2 * block,
    3 * block + 100,
    end - block - 1,
    end - 1,
  ];
  for first in [0, 2, 9] {
    let cut: Vec<EncodedPacket> = frames[first..first + 7]
      .iter()
      .map(|&frame| EncodedPacket {
        pts: frame.pts - first as i64 * block,
        ..frame.clone()
      })
      .collect();
    let context = format!("from frame {first}");
    let report = is_handed_back(&tools, &path, &context, (Codec::Flac(info), 1), &cut);
    let tracks = [Track::new(Serial::new(1), Codec::Flac(info))];
    let sink = Cursor::new(Vec::new());
    let mut writer = Writer::open_seekable(sink, &tracks, Options::default()).expect("a table");
    for packet in &cut {
      let packet = Packet::new(&packet.data, packet.pts, packet.duration);
      writer.write(0, packet).expect("a frame");
    }
    let (sink, seekable) = writer.finish().expect("an end");
    let restated = path.with_extension("restated.ogg");
    std::fs::write(&restated, sink.into_inner()).expect("the file");
    assert_eq!(report.uncarried(), seekable.uncarried(), "{context}");
    let named = [Uncarried::FlacNumberedFrom {
      track: 0,
      coded: (first as i64 * block) as u64,
    }];
    let named = if first == 0 { &[][..] } else { &named };
    assert_eq!(report.uncarried(), named, "{context}");
    for path in [&path, &restated] {
      let Some((decoded, came)) = tools.flac_seeks(path, 1, &sought) else {
        return;
      };
      assert_eq!(decoded, end, "{context}");
      if first == 0 {
        assert_eq!(came, [Some(true); 9], "{context}");
      } else {
        assert!(!came.contains(&Some(true)), "{context}: {came:?}");
      }
      // Both ways a cut goes wrong are among these: a seek that returns
      // other samples, and one that fails.
      assert_eq!(came.contains(&Some(false)), first == 2, "{context}");
      assert_eq!(came.contains(&None), first != 0, "{context}");
    }
  }
}

/// **A packet libavformat joined of several FLAC frames is refused**
/// (REVIEW-FINAL-5, 301): `tests/media/flake.flac` is the end of a stream
/// Flake coded, of blocks it split as it pleased: three frames whose
/// numbers take six bytes, and six whose numbers, from 2³¹ on, take
/// seven. libavformat's demuxer reads no header of the six, and hands the
/// file over in three packets, the last of them the third frame and the
/// six after it, with the third's duration.
///
/// - Handed over as they come, the first two are taken, and the third is
///   refused by name, where its second frame begins and at the sample that
///   one codes ([`PacketRefusal::FlacSecondFrame`]).
/// - Its first frame alone is taken in its place, and the next is refused
///   as what it is ([`PacketRefusal::FlacNumberUnread`]). The file that
///   ends there plays the same samples in FFmpeg as Flake's, which FFmpeg
///   cuts at the same place, and in libFLAC.
/// - The controls, the three packets laid on pages as they came, and the
///   nine frames one to a packet, are what the refusals are for: of either
///   FFmpeg plays the first three frames alone, for it decodes none whose
///   number takes seven bytes, and libFLAC all nine.
///
/// Before this law the three were written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_packet_libavformat_joined_of_several_flac_frames_is_refused() {
  let law = "a_packet_libavformat_joined_of_several_flac_frames_is_refused";
  let Some(tools) = tools(law) else { return };
  let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/media/flake.flac");
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("copy.ogg");
  let demuxed = tools.probe(&file).demuxed(0);
  let Codec::Flac(info) = codec(&demuxed.stream) else {
    panic!("a FLAC stream");
  };
  // A range of a stream: of samples not counted, and timed from zero.
  let info = info.with_total_samples(0, None).expect("no total");
  let first = demuxed.packets[0].pts.expect("a time");
  let mut packets: Vec<EncodedPacket> = demuxed
    .packets
    .into_iter()
    .map(|packet| {
      let pts = packet.pts.expect("a time") - first;
      offered(packet.data, pts, packet.duration as u64, packet.key)
    })
    .collect();
  let durations: Vec<u64> = packets.iter().map(|packet| packet.duration).collect();
  assert_eq!(durations, [2048, 1024, 5120]);
  assert_eq!(first + 8192, 1 << 31);
  let joined = packets.pop().expect("a packet");

  // Where the frames after it begin: each codes a first byte of 0xFE, and
  // no two of the sync code and it stand elsewhere in these bytes.
  let begins: Vec<usize> = (1..joined.data.len() - 4)
    .filter(|&at| joined.data[at..at + 2] == [0xFF, 0xF9] && joined.data[at + 4] == 0xFE)
    .collect();
  assert_eq!(begins.len(), 6);
  let third = &joined.data[..begins[0]];

  let tracks = [Track::new(Serial::new(1), Codec::Flac(info))];
  let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
  let mut offer =
    |data: &[u8], pts, duration| match writer.write(0, Packet::new(data, pts, duration)) {
      Ok(()) => Ok(()),
      Err(WriteError::Refused(MuxRefusal::Packet { refusal, .. })) => Err(refusal),
      Err(error) => panic!("{error}"),
    };
  for packet in &packets {
    assert_eq!(offer(&packet.data, packet.pts, packet.duration), Ok(()));
  }
  assert_eq!(
    offer(&joined.data, joined.pts, joined.duration),
    Err(PacketRefusal::FlacSecondFrame {
      at: begins[0],
      coded: 1 << 31
    })
  );
  assert_eq!(offer(third, joined.pts, joined.duration), Ok(()));
  let frame = |nth: usize, at: usize| {
    let end = begins.get(nth + 1).copied().unwrap_or(joined.data.len());
    &joined.data[at..end]
  };
  for (nth, &at) in begins.iter().enumerate() {
    let refused = offer(frame(nth, at), 8192, 2048);
    let Err(PacketRefusal::FlacNumberUnread { coded }) = refused else {
      panic!("frame {nth}: {refused:?}");
    };
    assert!(coded >= 1 << 31, "frame {nth}: {coded}");
  }
  let (bytes, report) = writer.finish().expect("an end");
  let coded = first as u64;
  let numbered = Uncarried::FlacNumberedFrom { track: 0, coded };
  assert_eq!(report.uncarried(), [numbered]);
  std::fs::write(&path, &bytes).expect("the file");
  libraries_play(&tools, &path, &[(Codec::Flac(info), [0, 2048, 8192])], law);
  let ours = tools.raw(&path, false);
  assert_eq!(ours.len(), 4 * 8192);
  assert!(tools.raw(&file, false) == ours);

  // The three laid as they came, and every frame in a packet of its own,
  // behind the same headers: each on a page that states its end.
  let read = read_back(&bytes);
  let read = read[0].data();
  let ends = [2048, 3072].into_iter().zip(&packets);
  let ends: Vec<(&[u8], u64)> = ends.map(|(end, packet)| (&packet.data[..], end)).collect();
  let behind = [2048, 3072, 8192].map(|end| [8192, 16_384].map(|from| from + end));
  let mut behind: Vec<u64> = behind.concat();
  behind.sort_unstable();
  let frames = behind.into_iter().zip(&begins).enumerate();
  let mut apart = [&ends[..], &[(third, 8192)]].concat();
  apart.extend(frames.map(|(nth, (end, &at))| (frame(nth, at), end)));
  for sound in [[&ends[..], &[(&joined.data, 8192)]].concat(), apart] {
    let mut buffer = vec![0; BODY_BYTES_MAX];
    let mut stream = LogicalStream::new(Serial::new(1), &mut buffer[..]).expect("a buffer");
    let mut laid = Vec::new();
    let headers = read[..2].iter().map(|&header| (header, 0));
    for (data, position) in headers.chain(sound) {
      let position = GranulePosition::new(position).expect("a position");
      let mut pages = stream
        .push(data, position, Placement::Alone)
        .expect("a packet");
      while let Some(page) = pages.next() {
        laid.extend_from_slice(page.header());
        laid.extend_from_slice(page.body());
      }
    }
    let page = stream.finish().expect("an end");
    laid.extend_from_slice(page.header());
    laid.extend_from_slice(page.body());
    std::fs::write(&path, laid).expect("the file");
    assert!(tools.raw(&path, false) == ours);
    if let Some(read) = tools.flac(&path, 1) {
      assert_eq!((read["decoded"], read["errors"]), (3 * 8192, 0));
    }
  }
}

/// **A file of a thousand streams is handed back whole, and one of more is
/// refused** (REVIEW-FINAL-3, 105): an Opus track with 999 covers is one
/// stream and 999 pictures to libavformat, each picture's bytes the
/// image's; a thousand tracks are a thousand streams. One more of either
/// is refused by name ([`MuxOpenError::TooManyStreams`]).
///
/// The files either would be are made here: of a thousand covers
/// libavformat drops the last, and it does not open a thousand and one
/// tracks.
///
/// Before this law both were written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_file_of_a_thousand_streams_is_handed_back_and_one_more_is_refused() {
  let law = "a_file_of_a_thousand_streams_is_handed_back_and_one_more_is_refused";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("streams.ogg");
  let head = synth::opus_head(1, 312);
  let codec = Codec::Opus(opus::Head::parse(&head).expect("a head"));
  let data = [0xF8, 0xFF, 0xFE];
  let refused = |streams| {
    Err(MuxOpenError::TooManyStreams {
      streams,
      most: 1000,
    })
  };
  let image = png(2, 2);
  let cover = Picture::from_image(3, "", &image).expect("a picture");
  let covers = vec![cover; 1000];
  let play = |tracks: &[Track<'_>]| {
    let mut writer = Writer::open(Vec::new(), tracks, Options::default()).expect("a table");
    for track in 0..tracks.len() {
      let packet = Packet::new(&data, -312, 960);
      writer.write(track, packet).expect("a packet");
    }
    let (bytes, report) = writer.finish().expect("an end");
    (bytes, report.uncarried().len())
  };

  let track = |covers| {
    let comment = Comment::new().with_pictures(covers);
    Track::new(Serial::new(1), codec).with_comment(comment)
  };
  assert_eq!(
    Muxer::open(&[track(&covers)], Options::default()).map(|_| ()),
    refused(1001)
  );
  let (bytes, reported) = play(&[track(&covers[..999])]);
  assert_eq!(reported, 0);
  std::fs::write(&path, &bytes).expect("the file");
  let pictures = |path: &Path| {
    tools.avformat(path).map(|read| {
      assert_eq!(read.refused, None);
      let pictures = read.streams.into_iter().filter_map(|stream| stream.picture);
      pictures.map(|picture| assert_eq!(picture, image)).count()
    })
  };
  if let Some(read) = pictures(&path) {
    assert_eq!(read, 999);
  }
  // The thousandth, stated under another name and renamed.
  let block = sized_block(3, b"image/png", b"", [2, 2, 24, 0], &image);
  let value = base64(&block);
  let field = [("METADATA_BLOCK_PICTURX", value.as_str())];
  let comment = Comment::new()
    .with_pictures(&covers[..999])
    .with_fields(&field);
  let (bytes, _) = play(&[Track::new(Serial::new(1), codec).with_comment(comment)]);
  let thousand = rewritten(&bytes, b"BLOCK_PICTURX", b"BLOCK_PICTURE");
  std::fs::write(&path, thousand).expect("the file");
  if let Some(read) = pictures(&path) {
    assert_eq!(read, 999, "of a thousand covers");
  }

  let tracks: Vec<Track<'_>> = (0..1001)
    .map(|serial| Track::new(Serial::new(serial), codec))
    .collect();
  assert_eq!(
    Muxer::open(&tracks, Options::default()).map(|_| ()),
    refused(1001)
  );
  let (bytes, reported) = play(&tracks[..1000]);
  // opusfile opens the first of them and no other, and the report says so.
  assert_eq!(reported, 999);
  std::fs::write(&path, &bytes).expect("the file");
  let streams = |path: &Path| {
    tools
      .avformat(path)
      .map(|read| (read.refused, read.streams.len()))
  };
  if let Some(read) = streams(&path) {
    assert_eq!(read, (None, 1000));
  }
  // One more, its first page before the others' and the rest behind them.
  let (last, _) = play(&tracks[1000..]);
  let first = support::pages(&last)[0].len();
  let chained = [&last[..first], &bytes, &last[first..]].concat();
  std::fs::write(&path, chained).expect("the file");
  if let Some((refused, _)) = streams(&path) {
    assert!(refused.is_some(), "a thousand and one tracks");
  }
}

/// **A picture of a track opusfile does not open is not judged by it**
/// (REVIEW-FINAL-3, 112): an Opus track of mapping family 2, which
/// opusfile refuses, with a cover. The report names the family and
/// nothing of the cover, which libavformat hands over as the image's
/// bytes. Of family 0 nothing is reported, and both readers hand it over.
///
/// Before this law the cover was reported as one opusfile does not hand
/// out, of a track opusfile does not open.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_picture_of_a_track_opusfile_does_not_open_is_not_judged_by_it() {
  let law = "a_picture_of_a_track_opusfile_does_not_open_is_not_judged_by_it";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("family.opus");
  let image = png(2, 2);
  let cover = [Picture::from_image(3, "", &image).expect("a picture")];
  for family in [0, 2] {
    let mut head = synth::opus_head(1, 312);
    if family == 2 {
      *head.last_mut().expect("a family") = 2;
      head.extend([1, 0, 0]);
    }
    let codec = Codec::Opus(opus::Head::parse(&head).expect("a head"));
    let comment = Comment::new().with_pictures(&cover);
    let tracks = [Track::new(Serial::new(1), codec).with_comment(comment)];
    let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
    let packet = Packet::new(&[0xF8, 0xFF, 0xFE], -312, 960);
    writer.write(0, packet).expect("a packet");
    let (bytes, report) = writer.finish().expect("an end");
    let reported = [Uncarried::OpusFamily { track: 0, family }];
    assert_eq!(
      report.uncarried(),
      if family == 0 { &[][..] } else { &reported }
    );
    std::fs::write(&path, bytes).expect("the file");
    if let Some(read) = tools.avformat(&path) {
      assert_eq!(read.streams[1].picture.as_ref(), Some(&image));
    }
    if let Some(read) = tools.opusfile_comment(&path) {
      let pictures = read.map(|comment| comment.pictures.len());
      assert_eq!(pictures, if family == 0 { Ok(1) } else { Err(-133) });
    }
  }
}

/// **A recording of more samples than a STREAMINFO counts is written to
/// its end, and the count is reported** (REVIEW-FINAL-3, 115): of 48 kHz
/// and of no total stated, 1 048 593 frames of 65 535 samples of silence,
/// over a sink that seeks, are 68 719 542 255 samples, 65 519 past the 36
/// bits the block counts them in. Every frame is taken, the total is
/// written as not known, and the count is reported
/// ([`Uncarried::FlacTotalUnstated`]); libavformat hands over every packet
/// and the duration, counted from the pages. Of a block handed over with a
/// total and an MD5, neither is left in the file, and both are reported
/// ([`Uncarried::FlacRestated`]). Of one frame fewer the block states the
/// total, 2³⁶ − 16, and nothing is reported.
///
/// Before this law the total was written as not known with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_recording_of_more_samples_than_a_streaminfo_counts_is_reported() {
  const FRAMES: u64 = (1 << 20) + 17;
  const SAMPLES: u64 = 65_535;
  let law = "a_recording_of_more_samples_than_a_streaminfo_counts_is_reported";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("long.ogg");
  let mut block = synth::flac_streaminfo(1, 48_000, 16);
  block[..4].fill(0xFF);
  let unstated = flac::StreamInfo::from_extradata(&block).expect("a block");
  let stating = unstated
    .with_total_samples(SAMPLES, Some([0x51; 16]))
    .expect("a total");
  for (frames, info) in [
    (FRAMES - 1, unstated),
    (FRAMES, unstated),
    (FRAMES, stating),
  ] {
    let tracks = [Track::new(Serial::new(1), Codec::Flac(info))];
    let sink = Cursor::new(Vec::new());
    let mut writer = Writer::open_seekable(sink, &tracks, Options::default()).expect("a table");
    for nth in 0..frames {
      let data = synth::flac_silence(SAMPLES as u32, nth, 1, 16);
      let packet = Packet::new(&data, (nth * SAMPLES) as i64, SAMPLES);
      writer.write(0, packet).expect("a frame");
    }
    // Both entries below, where both are said.
    assert_eq!(writer.muxer().finish_entries_max(), 2);
    let (sink, report) = writer.finish().expect("an end");
    std::fs::write(&path, sink.into_inner()).expect("the file");
    let samples = frames * SAMPLES;
    let counted = samples < 1 << 36;
    let restated = Uncarried::FlacRestated {
      track: 0,
      stated: SAMPLES,
      written: samples,
    };
    let uncounted = Uncarried::FlacTotalUnstated { track: 0, samples };
    let reported = [restated, uncounted];
    assert_eq!(
      report.uncarried(),
      match (counted, info == stating) {
        (true, _) => &[][..],
        (false, false) => &reported[1..],
        (false, true) => &reported,
      },
      "{frames}"
    );
    let total = if counted { samples as i64 } else { 0 };
    if let Some(read) = tools.avformat_packets(&path) {
      let stream = &read.streams[0];
      assert_eq!(stream.packets.len() as u64, frames);
      assert_eq!(stream.duration, samples as i64);
      let last = stream.packets.last().expect("a packet");
      assert_eq!(last.pts + last.duration, samples as i64);
      let read = flac::StreamInfo::from_extradata(&stream.extradata).expect("a block");
      assert_eq!((read.total_samples() as i64, read.md5()), (total, [0; 16]));
    }
    if let Some(read) = tools.flac_comment(&path, 1) {
      assert_eq!(read.map(|read| read.total), Ok(total));
    }
  }
}

/// What libavformat hands over of the file `bytes` of one track, written
/// to `path`: each packet's time, its duration and whether it is a key
/// frame.
fn times_read(tools: &Tools, path: &Path, bytes: &[u8]) -> Option<Vec<(i64, i64, bool)>> {
  std::fs::write(path, bytes).expect("the file");
  let read = tools.avformat_packets(path)?;
  let packets = read.streams[0].packets.iter();
  Some(
    packets
      .map(|read| (read.pts, read.duration, read.key))
      .collect(),
  )
}

/// The times, durations and key flags of `packets`, as offered.
fn times_offered(packets: &[EncodedPacket]) -> Vec<(i64, i64, bool)> {
  packets
    .iter()
    .map(|packet| (packet.pts, packet.duration as i64, packet.key))
    .collect()
}

/// Offers `packets` as a track of `codec`, and answers the last's refusal:
/// those before it are taken.
fn refuses_last(codec: Codec<'_>, packets: &[EncodedPacket]) -> PacketRefusal {
  let tracks = [Track::new(Serial::new(1), codec)];
  let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
  let (last, before) = packets.split_last().expect("a packet");
  let mut offer = |packet: &EncodedPacket| {
    writer.write(0, Packet::new(&packet.data, packet.pts, packet.duration))
  };
  for packet in before {
    offer(packet).expect("a packet");
  }
  match offer(last) {
    Err(WriteError::Refused(MuxRefusal::Packet { track: 0, refusal })) => refusal,
    taken => panic!("the last packet: {taken:?}"),
  }
}

/// **A stream whose first packet passes a page begins where it was
/// offered**: an Opus stream, and a Vorbis one, of two packets and of
/// three, from zero and from later, its first packet of as many bytes as a
/// page holds and of more. libavformat learns where a sound stream begins
/// from the first page a packet ends on, and not from the stream's last:
/// where the packets all end on one, that one leaves before the last
/// ([`Muxer::finish`]).
///
/// Before this law that page was the last where the first packet had begun
/// on one before it: libavformat read the Opus stream from zero, and the
/// Vorbis one's second packet with no time.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_stream_whose_first_packet_passes_a_page_begins_where_it_was_offered() {
  let law = "a_stream_whose_first_packet_passes_a_page_begins_where_it_was_offered";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("first.ogg");
  let head = synth::opus_head(2, 0);
  let opus = Codec::Opus(opus::Head::parse(&head).expect("a head"));
  // One frame of silence, and padding behind it, its count of bytes in
  // steps of 254 (RFC 6716, section 3.2.5).
  let silence = |len: usize| {
    let (full, rest) = ((len - 5) / 255, (len - 5) % 255);
    let mut data = vec![0xFB, 0x41];
    data.resize(2 + full, 255);
    data.extend([rest as u8, 0xFF, 0xFE]);
    data.resize(len, 0);
    data
  };
  let identification = synth::vorbis_identification(2, 44_100);
  let setup = synth::vorbis_setup(0);
  let headers = vorbis::Headers::new(&identification, &setup).expect("headers");
  for len in [400, 65_024, 65_025, 65_219, 200_000] {
    for start in [0, 1000] {
      for packets in 2..=3 {
        let context = format!("{packets} packets from {start}, the first of {len} bytes");
        let first = [silence(len), vec![0xF8, 0xFF, 0xFE], vec![0xF8, 0xFF, 0xFE]];
        let sound: Vec<EncodedPacket> = (start..)
          .step_by(960)
          .zip(first)
          .take(packets)
          .map(|(pts, data)| offered(data, pts, 960, true))
          .collect();
        let report = is_handed_back(&tools, &path, &context, (opus, 1), &sound);
        assert_eq!(report.uncarried(), [], "{context}");
        let block = |long, seed, len| synth::vorbis_packet(false, long, seed, len);
        let sound = [
          offered(block(false, 1, len), start - 128, 128, true),
          offered(block(true, 2, 433), start, 576, true),
          offered(
            synth::vorbis_packet(true, true, 3, 433),
            start + 576,
            1024,
            true,
          ),
        ];
        let sound = &sound[..packets];
        let (bytes, report) = written(Codec::Vorbis(headers), 1, sound);
        let late = [Uncarried::VorbisLateStart {
          track: 0,
          start: start as u64,
        }];
        let named = if start == 0 { &[][..] } else { &late };
        assert_eq!(report.uncarried(), named, "{context}");
        if let Some(read) = times_read(&tools, &path, &bytes) {
          assert_eq!(read, times_offered(sound), "{context}");
        }
      }
    }
  }
}

/// **A Vorbis block follows the one its window names, or is refused by
/// name**: the encoder's packets, of both blocks, are handed back at their
/// times, and play as many samples by libvorbisfile. A long block whose
/// window names another than the packet before it is refused
/// ([`PacketRefusal::VorbisBlockBefore`]): where the packets between two
/// were dropped, and where the window's bit is another. The file the last
/// would make is made here, and libavformat reads the packet as other
/// samples than it holds.
///
/// Before this law both were written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_vorbis_block_follows_the_one_its_window_names_or_is_refused() {
  let law = "a_vorbis_block_follows_the_one_its_window_names_or_is_refused";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis"]) {
    return;
  }
  let clicks = tools.encode(&[CLICKS], &["-c:a", "libvorbis"]);
  let path = clicks.dir.path().join("blocks.ogg");
  let headers = vorbis::Headers::from_extradata(&clicks.streams[0].extradata).expect("headers");
  let codec = Codec::Vorbis(headers);
  let block = |packet: &EncodedPacket| headers.block_size(&packet.data).expect("audio");
  let (short, long) = (256, 2048);
  // A long block after a short one, and the last long one before it.
  let packets = &clicks.packets;
  let after = (2..packets.len())
    .rfind(|&nth| block(&packets[nth]) == long && block(&packets[nth - 1]) == short)
    .expect("a long block after a short one");
  let before = (0..after)
    .rfind(|&nth| block(&packets[nth]) == long)
    .expect("a long block before it");
  is_handed_back(&tools, &path, "the encoder's", (codec, 1), packets);

  let mut dropped = packets[..=before].to_vec();
  dropped.push(EncodedPacket {
    pts: packets[before + 1].pts,
    duration: 1024,
    ..packets[after].clone()
  });
  let refused = |named, previous| PacketRefusal::VorbisBlockBefore { named, previous };
  assert_eq!(refuses_last(codec, &dropped), refused(short, long));

  // The bit after the packet's type and its mode, of two.
  let mut changed = packets[..=after].to_vec();
  changed[after].data[0] ^= 4;
  assert_eq!(refuses_last(codec, &changed), refused(long, short));
  let (bytes, _) = written(codec, 1, packets);
  let bytes = rewritten(&bytes, &packets[after].data, &changed[after].data);
  if let Some(read) = times_read(&tools, &path, &bytes) {
    let samples = packets[after].duration as i64;
    assert_eq!((read[after].1, samples), (1024, 576));
  }
}

/// **A packet no decoder takes for a frame is refused by name**, where
/// libavformat would read it otherwise than offered: a FLAC frame whose
/// first subframe is of a reserved type ([`PacketRefusal::FlacNotAFrame`]),
/// and a VP8 packet of fewer bytes than a frame's tag, or of a version the
/// format does not have ([`PacketRefusal::Vp8NotAFrame`]). The frames
/// beside them are handed back. The files the FLAC frame and the VP8
/// version would make are made here: libavformat reads the one for no
/// time at all, and the other by the key flag of the frame before it.
///
/// Before this law all were written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_packet_no_decoder_takes_for_a_frame_is_refused() {
  let law = "a_packet_no_decoder_takes_for_a_frame_is_refused";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("frames.ogg");
  let block = synth::flac_streaminfo(2, 44_100, 16);
  let flac = Codec::Flac(flac::StreamInfo::from_extradata(&block).expect("a block"));
  // A last block shorter than those before it.
  let frames: Vec<EncodedPacket> = [4096u32, 1000]
    .into_iter()
    .enumerate()
    .map(|(nth, samples)| {
      let data = synth::flac_silence(samples, nth as u64, 2, 16);
      offered(data, nth as i64 * 4096, u64::from(samples), true)
    })
    .collect();
  let vp8 = Codec::Vp8(vp8::Header::new(160, 120, (25, 1)).expect("a header"));
  let pictures: Vec<EncodedPacket> = (0..3)
    .map(|nth| {
      offered(
        synth::vp8_frame(nth == 0, true, nth, 50),
        nth as i64,
        1,
        nth == 0,
      )
    })
    .collect();
  // The subframe's type, behind the header's six bytes, and the version,
  // behind the tag's first bit.
  let cases = [
    (flac, &frames, 6, 4, PacketRefusal::FlacNotAFrame),
    (vp8, &pictures, 0, 8, PacketRefusal::Vp8NotAFrame),
  ];
  for (codec, packets, at, bit, refusal) in cases {
    let context = format!("{refusal:?}");
    let (bytes, report) = written(codec, 1, packets);
    assert_eq!(report.uncarried(), [], "{context}");
    let read = times_read(&tools, &path, &bytes);
    assert_eq!(
      read.unwrap_or(times_offered(packets)),
      times_offered(packets),
      "{context}"
    );
    let mut changed = packets[..2].to_vec();
    changed[1].data[at] ^= bit;
    assert_eq!(refuses_last(codec, &changed), refusal);
    let bytes = rewritten(&bytes, &packets[1].data, &changed[1].data);
    if let Some(read) = times_read(&tools, &path, &bytes) {
      assert_ne!(read, times_offered(packets), "{context}");
    }
  }
  for len in 0..3 {
    let mut short = pictures[..2].to_vec();
    short[1].data.truncate(len);
    assert_eq!(refuses_last(vp8, &short), PacketRefusal::Vp8NotAFrame);
  }
}

/// **A VP8 frame after a gap right after a run of three invisible frames
/// or more is refused** ([`PacketRefusal::Vp8GapAfterRun`]): after a run of
/// two it is handed back at its time, with every frame before it, and
/// after a longer run it is in step, and not after a gap. The file it would
/// make is made here, of the one in step: libavformat reads the run's third
/// frame, and those after it, at the time of the frame after the gap.
///
/// Before this law it was written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_vp8_frame_after_a_gap_and_a_long_run_is_refused() {
  let law = "a_vp8_frame_after_a_gap_and_a_long_run_is_refused";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("run.ogg");
  let codec = Codec::Vp8(vp8::Header::new(160, 120, (25, 1)).expect("a header"));
  for run in 1..=6i64 {
    // Three frames shown, the run, and a frame shown `gap` ticks after
    // it, and one more.
    let frames = |gap: i64| -> Vec<EncodedPacket> {
      let shown = (0..3).map(|at| (at, true));
      let hidden = (0..run).map(|_| (3, false));
      let after = [(3 + gap, true), (4 + gap, true)];
      let times = shown.chain(hidden).chain(after).enumerate();
      times
        .map(|(nth, (pts, shown))| {
          let data = synth::vp8_frame(nth == 0, shown, nth as u64, 50);
          offered(data, pts, 1, nth == 0)
        })
        .collect()
    };
    for gap in [0, 1, 5] {
      let packets = frames(gap);
      if gap > 0 && run > 2 {
        assert_eq!(
          refuses_last(codec, &packets[..packets.len() - 1]),
          PacketRefusal::Vp8GapAfterRun {
            pts: 3 + gap,
            bridge: 3
          }
        );
        continue;
      }
      let (bytes, report) = written(codec, 1, &packets);
      assert_eq!(report.uncarried(), [], "a run of {run}, +{gap}");
      if let Some(read) = times_read(&tools, &path, &bytes) {
        assert_eq!(read, times_offered(&packets), "a run of {run}, +{gap}");
      }
    }
    if run > 2 {
      let (mut bytes, _) = written(codec, 1, &frames(0));
      // The pages from the one the frame after the run ends on.
      for page in support::pages(&bytes.clone()) {
        if page.granule >> 32 > 3 && page.granule >> 30 & 3 == 3 {
          let later = page.granule + (5 << 32);
          bytes[page.at + 6..page.at + 14].copy_from_slice(&later.to_le_bytes());
        }
      }
      if let Some(read) = times_read(&tools, &path, &resealed(bytes)) {
        let times: Vec<i64> = read.iter().map(|read| read.0).collect();
        let late = std::iter::repeat_n(8, run as usize - 2);
        let expected = [0, 1, 2, 3, 3].into_iter().chain(late).chain([8, 9]);
        assert_eq!(times, expected.collect::<Vec<_>>(), "a run of {run}");
      }
    }
  }
}

/// Numbers no two seeds share the order of.
struct Draws(u64);

impl Draws {
  /// The next, below `most`.
  fn below(&mut self, most: u64) -> u64 {
    self.0 ^= self.0 << 13;
    self.0 ^= self.0 >> 7;
    self.0 ^= self.0 << 17;
    (self.0 >> 20) % most
  }

  /// One of `values`.
  fn of<T: Copy>(&mut self, values: &[T]) -> T {
    values[self.below(values.len() as u64) as usize]
  }

  /// Once in `times`.
  fn once_in(&mut self, times: u64) -> bool {
    self.below(times) == 0
  }
}

/// A track packets are drawn for, and those the writer took.
struct DrawnTrack<'a> {
  codec: Codec<'a>,
  /// Where the next packet lies in step.
  next: i64,
  /// Whether the last packet was of Vorbis's long block.
  long: bool,
  /// The number of a FLAC stream's first frame.
  numbered: u64,
  /// The packets taken, each as its place in the stream has it.
  taken: Vec<EncodedPacket>,
  /// Whether one of them stated a later start than that.
  late: bool,
}

impl<'a> DrawnTrack<'a> {
  fn new(codec: Codec<'a>, draws: &mut Draws) -> Self {
    let next = match codec {
      Codec::Opus(head) => {
        let first = -i64::from(head.pre_skip());
        draws.of(&[first, first, first, 0, 5000])
      }
      Codec::Vorbis(_) => draws.of(&[-1000, -128, 0, 0, 700]),
      Codec::Flac(_) => 0,
      _ => draws.of(&[0, 0, 0, -1, 1, 2, 40]),
    };
    Self {
      codec,
      next,
      long: false,
      numbered: draws.of(&[0, 0, 0, 3]),
      taken: Vec::new(),
      late: false,
    }
  }

  /// A packet, most often one that follows the last taken, of any size
  /// up to a page's and past it, and where the next then lies: now and
  /// then its duration is another, and of video a gap lies before it. And
  /// how many ticks later than that it is offered to begin, its end where
  /// it was: of Vorbis, now and then, as libavformat states a short block
  /// after a long one.
  fn draw(&self, draws: &mut Draws) -> (EncodedPacket, i64, i64) {
    let first = self.taken.is_empty();
    let seed = draws.below(1 << 30);
    let len = match draws.below(8) {
      0 => draws.below(70_000).max(1),
      1 => 250 + draws.below(12),
      2 => 64_000 + draws.below(2000),
      _ => 1 + draws.below(900),
    } as usize;
    let nth = self.taken.len() as u64;
    let key = first || draws.once_in(8);
    let gap = if draws.once_in(5) {
      draws.below(30) as i64
    } else {
      0
    };
    let (data, samples) = match self.codec {
      Codec::Opus(_) => {
        let (toc, samples) = draws.of(&[(0xF8, 960), (0xE0, 120), (0x18, 2880), (0xF0, 480)]);
        let mut data = support::noise(len, seed);
        data[0] = toc;
        (data, samples)
      }
      Codec::Vorbis(_) => {
        let long = draws.once_in(2);
        let before = if first { draws.once_in(2) } else { self.long };
        let named = before != draws.once_in(40);
        let data = synth::vorbis_packet(named, long, seed, len);
        (
          data,
          synth::vorbis_samples(if first { long } else { before }, long),
        )
      }
      Codec::Flac(_) => {
        let samples = if draws.once_in(15) {
          1 + draws.below(4096)
        } else {
          4096
        };
        let number = self.numbered + nth;
        (
          synth::flac_frame(samples as u32, number, seed, len),
          samples,
        )
      }
      Codec::Theora(_) if !key && draws.once_in(6) => (Vec::new(), 1),
      Codec::Theora(_) => (synth::theora_frame(key, seed, len), 1),
      _ => (synth::vp8_frame(key, !draws.once_in(3), seed, len), 1),
    };
    let video = matches!(self.codec, Codec::Theora(_) | Codec::Vp8(_));
    let duration = if draws.once_in(if video { 12 } else { 25 }) {
      draws.below(if video { 5 } else { samples + 1 })
    } else {
      samples
    };
    let pts = self.next + if video { gap } else { 0 };
    let next = match self.codec {
      Codec::Vp8(_) if hides(&data) => pts,
      Codec::Theora(_) | Codec::Vp8(_) => pts + 1,
      _ => pts + duration as i64,
    };
    let late = match self.codec {
      Codec::Vorbis(_) if !first && duration > 1 && draws.once_in(6) => {
        1 + draws.below(duration - 1) as i64
      }
      _ => 0,
    };
    (offered(data, pts, duration, key || !video), next, late)
  }
}

/// Whether a VP8 packet is of a frame that is never shown.
fn hides(packet: &[u8]) -> bool {
  packet[0] & 0x10 == 0
}

/// **Whatever a packet is offered with is read as offered, refused, or
/// reported by name**: files of one to three tracks of the five codecs,
/// by any page rules, over a sink that seeks and one that does not, each
/// track begun at zero, before it or after, and offered packets of any
/// size in any order, with durations of their own, gaps between frames,
/// runs of invisible frames, blocks that name another before them, Vorbis
/// packets that state a later start and their own end, FLAC frames not
/// numbered from zero, and ends of any track at any place. libavformat
/// hands over every packet the writer took, its bytes, its key flag, its
/// time and its duration as offered, but for the ones an entry of the
/// report names; and the report names a later start, a Vorbis stream that
/// begins after zero and a number other than zero where there is one, and
/// nowhere else. No call adds more entries to it than the muxer says one
/// does.
///
/// `OGGOAT_CASES` draws more of them than the four hundred here.
///
/// Before the rules it found, 28 files of three thousand were read
/// otherwise with nothing said: those of
/// [`PacketRefusal::VorbisBlockBefore`], [`PacketRefusal::FlacNotAFrame`],
/// [`PacketRefusal::Vp8NotAFrame`] and [`PacketRefusal::Vp8GapAfterRun`],
/// and the end of a stream whose first packet passes a page.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn whatever_is_offered_is_read_as_offered_refused_or_reported() {
  let law = "whatever_is_offered_is_read_as_offered_refused_or_reported";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("drawn.ogg");
  let heads = [synth::opus_head(1, 312), synth::opus_head(2, 0)];
  let sound = (
    synth::vorbis_identification(2, 44_100),
    synth::vorbis_setup(0),
  );
  let block = synth::flac_streaminfo(2, 44_100, 16);
  let video = (
    synth::theora_identification(160, 120, (25, 1), 4),
    synth::theora_setup(100),
  );
  let codecs = [
    Codec::Opus(opus::Head::parse(&heads[0]).expect("a head")),
    Codec::Opus(opus::Head::parse(&heads[1]).expect("a head")),
    Codec::Vorbis(vorbis::Headers::new(&sound.0, &sound.1).expect("headers")),
    Codec::Flac(flac::StreamInfo::from_extradata(&block).expect("a block")),
    Codec::Theora(theora::Headers::new(&video.0, &video.1).expect("headers")),
    Codec::Vp8(vp8::Header::new(160, 120, (25, 1)).expect("a header")),
  ];
  let cases = std::env::var("OGGOAT_CASES").map_or(400, |cases| cases.parse().expect("a count"));
  let (mut files, mut packets, mut refused) = (0, 0, 0);
  for case in 0..cases {
    let mut draws = Draws(u64::wrapping_mul(case, 0x9E37_79B9_7F4A_7C15) | 1);
    let mut drawn: Vec<DrawnTrack<'_>> = (0..1 + draws.below(3))
      .map(|_| DrawnTrack::new(draws.of(&codecs), &mut draws))
      .collect();
    let tracks: Vec<Track<'_>> = (0..)
      .zip(&drawn)
      .map(|(serial, track)| Track::new(Serial::new(serial), track.codec))
      .collect();
    let options = match draws.below(4) {
      0 => Options::new(),
      1 => Options::new().with_page_duration(Duration::ZERO),
      2 => Options::new().with_page_duration(Duration::from_millis(draws.below(400))),
      _ => Options::new().with_page_bytes(1 + draws.below(20_000) as usize),
    };
    let sink = Cursor::new(Vec::new());
    let mut writer = if draws.once_in(2) {
      Writer::open_seekable(sink, &tracks, options)
    } else {
      Writer::open(sink, &tracks, options)
    }
    .expect("a table");
    let most = writer.muxer();
    let most = [
      most.packet_entries_max(),
      most.end_entries_max(),
      most.finish_entries_max(),
    ];
    // Each call adds no more entries to the report than the muxer says.
    let mut entries = writer.muxer().report().uncarried().len();
    let mut holds = |report: &MuxReport, most: usize| {
      let added = report.uncarried().len() - entries;
      entries += added;
      assert!(added <= most, "case {case}: {added} of {most}");
    };
    for _ in 0..1 + draws.below(40) {
      let track = draws.below(drawn.len() as u64) as usize;
      let (packet, next, late) = drawn[track].draw(&mut draws);
      let duration = packet.duration - late as u64;
      match writer.write(
        track,
        Packet::new(&packet.data, packet.pts + late, duration),
      ) {
        Ok(()) => {
          let drawn = &mut drawn[track];
          if let Codec::Vorbis(headers) = drawn.codec {
            drawn.long = headers.block_size(&packet.data) == Some(2048);
          }
          drawn.next = next;
          drawn.late |= late > 0;
          drawn.taken.push(packet);
        }
        Err(WriteError::Refused(_)) => refused += 1,
        Err(error) => panic!("case {case}: {error}"),
      }
      holds(writer.muxer().report(), most[0]);
      if draws.once_in(30) {
        // Refused where nothing of the file would be left, and the like.
        let _ = writer.end_track(track);
        holds(writer.muxer().report(), most[1]);
      }
    }
    let streams: Vec<usize> = (0..drawn.len())
      .map(|track| writer.muxer().reader_index(track).expect("a track"))
      .collect();
    // An end may be refused: an Opus stream short of its pre-skip.
    let Ok((sink, report)) = writer.finish() else {
      continue;
    };
    holds(&report, most[2]);
    std::fs::write(&path, sink.into_inner()).expect("the file");
    let Some(read) = tools.avformat_packets(&path) else {
      return;
    };
    assert_eq!(
      (read.refused, read.streams.len()),
      (None, drawn.len()),
      "case {case}"
    );
    files += 1;
    let first_of_vorbis = drawn
      .iter()
      .position(|drawn| matches!(drawn.codec, Codec::Vorbis(_)));
    for (track, (drawn, stream)) in drawn.iter().zip(streams).enumerate() {
      let read = &read.streams[stream].packets;
      assert_eq!(read.len(), drawn.taken.len(), "case {case}, track {track}");
      let says = |entry| report.uncarried().contains(&entry);
      let one = says(Uncarried::VorbisOnePacket { track });
      let first = one || says(Uncarried::VorbisFirstDuration { track });
      let last = says(Uncarried::CutToNoSample { track });
      let durations = says(Uncarried::FrameDurations { track });
      let invisible = says(Uncarried::InvisibleFrameTimes { track });
      assert_eq!(
        says(Uncarried::VorbisPacketStarts { track }),
        drawn.late,
        "case {case}, track {track}"
      );
      // What its first packet says of it: where the sound begins, of the
      // stream libvorbisfile opens, and the number a frame is coded with.
      let start = drawn.taken.first().map(|packet| match drawn.codec {
        Codec::Vorbis(_) => packet.pts + packet.duration as i64,
        _ => 0,
      });
      let start = start.filter(|&end| end > 0 && first_of_vorbis == Some(track));
      let start = start.map(|end| Uncarried::VorbisLateStart {
        track,
        start: end as u64,
      });
      let coded = match drawn.codec {
        Codec::Flac(_) if !drawn.taken.is_empty() => drawn.numbered * 4096,
        _ => 0,
      };
      let coded = (coded != 0).then_some(Uncarried::FlacNumberedFrom { track, coded });
      let told = report.uncarried().iter().copied().filter(|entry| {
        matches!(
          entry,
          Uncarried::VorbisLateStart { track: of, .. }
            | Uncarried::FlacNumberedFrom { track: of, .. } if *of == track
        )
      });
      assert!(
        told.eq(start.into_iter().chain(coded)),
        "case {case}, track {track}: {:?}",
        report.uncarried()
      );
      for (nth, (read, packet)) in read.iter().zip(&drawn.taken).enumerate() {
        let hidden = invisible && hides(&packet.data);
        let named = first && nth == 0 || hidden;
        let mut expected = AvPacket {
          pts: packet.pts,
          duration: packet.duration as i64,
          key: packet.key,
          size: packet.data.len(),
          checksum: support::checksum(&packet.data),
        };
        if named {
          expected.pts = read.pts;
        }
        if named || durations || last && nth + 1 == drawn.taken.len() {
          expected.duration = read.duration;
        }
        assert_eq!(
          *read,
          expected,
          "case {case}, track {track}, packet {nth} of {}: {:?}",
          drawn.taken.len(),
          report.uncarried()
        );
      }
      packets += read.len();
    }
  }
  assert!(
    files * 10 > cases * 9 && packets as u64 > files * 10 && refused > files,
    "{files} files of {packets} packets, {refused} refused"
  );
}

/// Names of fields FFmpeg's reader gives another, or takes for another
/// thing, names a letter off them, and others.
const NAMES: [&str; 40] = [
  "TITLE",
  "Artist",
  "ALBUMARTIST",
  "album_artist",
  "TRACKNUMBER",
  "track",
  "DISCNUMBER",
  "disc",
  "DISCSUBTITLE",
  "disc_subtitle",
  "DESCRIPTION",
  "comment",
  "ENCODER",
  "LANGUAGE",
  "DATE",
  "creation_time",
  "COVERART",
  "COVERARTMIME",
  "METADATA_BLOCK_PICTUR",
  "METADATA_BLOCK_PICTURES",
  "CHAPTER",
  "CHAPTER0",
  "CHAPTER001",
  "CHAPTER01NAME",
  "CHAPTER001NAME",
  "CHAPTER0010",
  "CHAPTER001URL",
  "chapter 1",
  "R128_TRACK_GAIN",
  "REPLAYGAIN_TRACK_GAIN",
  "WAVEFORMATEXTENSIBLE_CHANNEL_MASK",
  "title-eng",
  "rotate",
  "duration",
  "filename",
  " ",
  "a b",
  "a:b",
  "%s",
  "}",
];

/// Values a reader may cut, join, or read a time in, and others.
const VALUES: [&str; 24] = [
  "",
  "a",
  "b",
  "a;b",
  ";",
  "cut\0here",
  "\0",
  "a=b",
  "=",
  " a ",
  "a\nb",
  "\r\n",
  "\t",
  "鳥 — é",
  "\u{FEFF}x",
  "\u{1}",
  "\u{10FFFF}",
  "00:00:05.000",
  "0:0:0.0",
  "99:59:59.999 x",
  "-6.5 dB",
  "AAAA",
  r"a\;b",
  "'q'",
];

/// A picture drawn: its type, its description, and its image's place.
type DrawnPicture = (u32, String, usize);

/// The strings a comment is drawn with: its vendor string, its fields, its
/// chapters, each a number, a start and a title, and its pictures.
struct DrawnComment {
  vendor: String,
  fields: Vec<(String, String)>,
  chapters: Vec<(u16, u64, Option<String>)>,
  pictures: Vec<DrawnPicture>,
}

impl DrawnComment {
  fn draw(draws: &mut Draws, images: usize) -> Self {
    let value = |draws: &mut Draws| match draws.below(8) {
      0 => (0..draws.below(12))
        .filter_map(|_| char::from_u32(draws.below(0x3400) as u32))
        .collect(),
      1 if draws.once_in(20) => "x".repeat(70_000),
      _ => draws.of(&VALUES).to_owned(),
    };
    let fields = (0..draws.below(7))
      .map(|_| {
        let name: &str = draws.of(&NAMES);
        let name = match draws.below(6) {
          0 => name.to_lowercase(),
          1 => name.to_uppercase(),
          2 => (0..draws.below(9))
            .map(|_| char::from(0x20 + draws.below(0x5F) as u8))
            .collect(),
          _ => name.to_owned(),
        };
        (name, value(draws))
      })
      .collect();
    let (mut number, mut start) = (draws.below(3) as u16, 0);
    let chapters = (0..draws.below(4))
      .map(|_| {
        let title = (!draws.once_in(3)).then(|| value(draws));
        let chapter = (number, start, title);
        number += draws.of(&[1, 1, 1, 2, 30, 900]);
        start += draws.of(&[0, 1, 999, 1000, 60_000, 3_600_000, 350_000_000]);
        chapter
      })
      .collect();
    let pictures = (0..draws.below(4))
      .map(|_| {
        let image = draws.below(images as u64) as usize;
        (draws.below(22) as u32, value(draws), image)
      })
      .collect();
    Self {
      vendor: value(draws),
      fields,
      chapters,
      pictures,
    }
  }
}

/// The tags libavformat hands over of `fields` as their `losses` have it:
/// one of an empty value is none, one of a NUL ends there, one of another
/// name has that name, two of the same name in any case are one, their
/// values joined, and two of one value whose names are then the same in
/// any case are the first of them. The first is the first of its
/// dictionary, which puts the last in the place of one it takes out
/// (`av_dict_set`, `dict.c` in FFmpeg 9.0.1).
fn tags_told(
  fields: &[(&str, &str)],
  losses: &[(CommentAt, CommentLoss)],
) -> Vec<(String, String)> {
  let mut tags: Vec<(String, (String, String))> = Vec::new();
  for (nth, &(name, value)) in fields.iter().enumerate() {
    let told = |loss: &dyn Fn(&CommentLoss) -> bool| {
      let of = losses.iter().filter(|(at, _)| *at == CommentAt::Field(nth));
      of.map(|(_, told)| *told).find(|told| loss(told))
    };
    if told(&|loss| *loss == CommentLoss::Empty).is_some() {
      continue;
    }
    let value = match told(&|loss| *loss == CommentLoss::Nul) {
      Some(_) => value.split('\0').next().expect("a first"),
      None => value,
    };
    let handed = match told(&|loss| matches!(loss, CommentLoss::Renamed { .. })) {
      Some(CommentLoss::Renamed { name }) => name,
      _ => name,
    };
    let merged = told(&|loss| matches!(loss, CommentLoss::Merged { .. })).is_some();
    let raw = name.to_ascii_lowercase();
    let before = tags.iter().position(|(of, _)| merged && *of == raw);
    let value = match before.map(|at| tags.swap_remove(at)) {
      Some((_, (_, values))) => format!("{values};{value}"),
      None => value.to_owned(),
    };
    tags.push((raw, (handed.to_owned(), value)));
  }
  let mut told: Vec<(String, String)> = Vec::new();
  for (_, (name, value)) in tags {
    let same = |(of, held): &(String, String)| of.eq_ignore_ascii_case(&name) && *held == value;
    if !told.iter().any(same) {
      told.push((name, value));
    }
  }
  told.sort();
  told
}

/// **Whatever a comment states is handed back, refused, or reported by
/// name**: files of one or two of five encoders' tracks, each with a
/// comment of a vendor string, fields, chapters and pictures drawn from
/// names and values FFmpeg's reader changes, ones near them, and any
/// characters. Of a table taken, libavformat hands over every tag of every
/// track as written but where the report names the field ([`tags_told`]),
/// every chapter, and every picture's bytes, size, description and type;
/// opusfile, libvorbisfile and libFLAC hand over the vendor string, every
/// field and chapter whole and in order, and opusfile every picture and
/// every field of its block ([`opusfile_hands_out`]), of images of every
/// format, depth and palette ([`images`]).
///
/// `OGGOAT_CASES` draws more than the three hundred here.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn whatever_a_comment_states_is_handed_back_refused_or_reported() {
  let law = "whatever_a_comment_states_is_handed_back_refused_or_reported";
  let Some(tools) = tools(law) else { return };
  let encoders = ["libopus", "libvorbis", "flac", "libtheora", "libvpx"];
  if !tools.encodes(law, &encoders) || !encodes_covers(&tools, law) {
    return;
  }
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("comment.ogg");
  let encoded = encoders.iter().map(|encoder| {
    if encoder.starts_with("lib") && encoder.ends_with(['a', 'x']) {
      tools.encode(
        &["testsrc2=size=160x120:rate=25:duration=0.2"],
        &["-c:v", encoder],
      )
    } else {
      tools.encode(&["sine=duration=0.2:sample_rate=48000"], &["-c:a", encoder])
    }
  });
  let encoded: Vec<Encoded> = encoded.collect();
  let mut images = images(&tools);
  // The large one tells no more than the others, and takes the longest.
  images.retain(|image| image.data.len() < 10_000);
  let cases = std::env::var("OGGOAT_CASES").map_or(300, |cases| cases.parse().expect("a count"));
  let (mut files, mut told) = (0, 0);
  for case in 0..cases {
    let mut draws = Draws(u64::wrapping_mul(case, 0x9E37_79B9_7F4A_7C15) | 1);
    let drawn: Vec<(usize, DrawnComment)> = (0..1 + draws.below(2))
      .map(|_| {
        (
          draws.below(5) as usize,
          DrawnComment::draw(&mut draws, images.len()),
        )
      })
      .collect();
    // A type past the last, and an icon of another size, are no picture.
    let made: Vec<Vec<(Picture<'_>, &DrawnPicture)>> = drawn
      .iter()
      .map(|(_, comment)| {
        let pictures = comment.pictures.iter();
        pictures
          .filter_map(|picture| {
            let image = &images[picture.2].data;
            let made = Picture::from_image(picture.0, &picture.1, image).ok()?;
            Some((made, picture))
          })
          .collect()
      })
      .collect();
    let pictures: Vec<Vec<Picture<'_>>> = made
      .iter()
      .map(|made| made.iter().map(|(picture, _)| *picture).collect())
      .collect();
    let fields: Vec<Vec<(&str, &str)>> = drawn
      .iter()
      .map(|(_, comment)| {
        let fields = comment.fields.iter();
        fields
          .map(|(name, value)| (name.as_str(), value.as_str()))
          .collect()
      })
      .collect();
    let chapters: Vec<Vec<Chapter<'_>>> = drawn
      .iter()
      .map(|(_, comment)| {
        let chapters = comment.chapters.iter();
        chapters
          .map(|(number, start, title)| match title {
            Some(title) => Chapter::new(*number, *start).with_title(title),
            None => Chapter::new(*number, *start),
          })
          .collect()
      })
      .collect();
    let tracks: Vec<Track<'_>> = drawn
      .iter()
      .enumerate()
      .map(|(track, (of, comment))| {
        let comment = Comment::new()
          .with_vendor(&comment.vendor)
          .with_fields(&fields[track])
          .with_chapters(&chapters[track])
          .with_pictures(&pictures[track]);
        let codec = codec(&encoded[*of].streams[0]);
        Track::new(Serial::new(serial(track)), codec).with_comment(comment)
      })
      .collect();
    let Ok(mut writer) = Writer::open(Vec::new(), &tracks, Options::default()) else {
      continue;
    };
    for (track, (of, _)) in drawn.iter().enumerate() {
      for packet in packets_of(&encoded[*of], 0) {
        let packet = Packet::new(&packet.data, packet.pts, packet.duration);
        writer.write(track, packet).expect("an encoder's packet");
      }
    }
    let streams: Vec<usize> = (0..drawn.len())
      .map(|track| writer.muxer().reader_index(track).expect("a track"))
      .collect();
    let (bytes, report) = writer.finish().expect("an end");
    std::fs::write(&path, bytes).expect("the file");
    files += 1;
    let losses: Vec<_> = (0..drawn.len())
      .map(|track| field_losses(&report, track))
      .collect();
    told += losses.iter().map(Vec::len).sum::<usize>();

    let Some(read) = tools.avformat(&path) else {
      return;
    };
    let attached: usize = made.iter().map(Vec::len).sum();
    let count = drawn.len() + attached;
    assert_eq!(
      (read.refused, read.streams.len()),
      (None, count),
      "case {case}"
    );
    let mut attached = read.streams[drawn.len()..].iter();
    let mut table = BTreeMap::new();
    // The tracks in the order of their streams, and so of their pictures.
    let order = (0..drawn.len()).map(|stream| streams.iter().position(|&of| of == stream));
    for track in order.map(|track| track.expect("a track")) {
      let mut tags = read.streams[streams[track]].tags.clone();
      tags.sort();
      assert_eq!(
        tags,
        tags_told(&fields[track], &losses[track]),
        "case {case}, track {track}"
      );
      for (_, (_, description, image)) in &made[track] {
        let picture = attached.next().expect("a picture");
        let image = &images[*image];
        assert!(picture.picture.as_ref() == Some(&image.data), "case {case}");
        let [width, height, ..] = image.size.map(i64::from);
        assert_eq!(
          (picture.width, picture.height),
          (width, height),
          "case {case}"
        );
        assert_eq!(
          picture.tag("title").unwrap_or_default(),
          description,
          "case {case}"
        );
      }
      for (nth, chapter) in chapters[track].iter().enumerate() {
        let lost = |loss| losses[track].contains(&(CommentAt::Chapter(nth), loss));
        let title = chapter.title().filter(|_| !lost(CommentLoss::Empty));
        let title = title.map(|title| match lost(CommentLoss::Nul) {
          true => title.split('\0').next().expect("a first").to_owned(),
          false => title.to_owned(),
        });
        let start = chapter.start_ms() as i64;
        table.insert(i64::from(chapter.number()), (start, title));
      }
    }
    let mut handed = read.chapters_ms();
    handed.sort();
    let table: Vec<_> = table
      .into_iter()
      .map(|(number, (start, title))| (number, start, title))
      .collect();
    assert_eq!(handed, table, "case {case}");

    for (track, (of, comment)) in drawn.iter().enumerate() {
      // opusfile and libvorbisfile open the first stream of their codec.
      let first = drawn.iter().position(|(other, _)| other == of) == Some(track);
      let library = match of {
        0 if first => tools.opusfile_comment(&path),
        1 if first => tools.vorbisfile_comment(&path),
        2 => tools.flac_comment(&path, serial(track)),
        _ => None,
      };
      let Some(read) = library else { continue };
      let mut read = read.expect("the library opens the file");
      assert_eq!(
        String::from_utf8(read.vendor).as_ref(),
        Ok(&comment.vendor),
        "case {case}"
      );
      let count = fields[track].len();
      let pictures = match of {
        0 => read.pictures.len(),
        _ => {
          let after = read.fields[count..].iter();
          let pictures = after
            .take_while(|field| field.starts_with(b"METADATA_BLOCK_PICTURE="))
            .count();
          read.fields.drain(count..count + pictures);
          pictures
        }
      };
      assert_eq!(pictures, made[track].len(), "case {case}");
      for (read, (_, (kind, description, image))) in read.pictures.iter().zip(&made[track]) {
        let context = format!("case {case}");
        opusfile_hands_out(read, (*kind, description), &images[*image], &context);
      }
      let mut written: Vec<String> = fields[track]
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
      for chapter in &chapters[track] {
        let (number, ms) = (chapter.number(), chapter.start_ms());
        let (hours, minutes) = (ms / 3_600_000, ms / 60_000 % 60);
        let (seconds, ms) = (ms / 1000 % 60, ms % 1000);
        written.push(format!(
          "CHAPTER{number:03}={hours:02}:{minutes:02}:{seconds:02}.{ms:03}"
        ));
        let title = chapter.title();
        written.extend(title.map(|title| format!("CHAPTER{number:03}NAME={title}")));
      }
      let read: Vec<_> = read
        .fields
        .into_iter()
        .map(|field| String::from_utf8(field).expect("text"))
        .collect();
      assert_eq!(read, written, "case {case}");
    }
  }
  assert!(
    files * 2 > cases && told as u64 > files,
    "{files} files, {told} reported"
  );
}

/// **A Vorbis stream of any modes and any blocks is read as offered, or
/// its setup header is refused by name**: of one mode to sixty-three, of
/// either block or both, the first of the long one or of the short, the
/// blocks of one size, of the least and the most, forty packets of each
/// are handed back at their times.
///
/// A setup header FFmpeg's reader finds other modes in than it states is
/// refused ([`HeaderRefusal::VorbisSetup`]): of sixty-four; with a bit set
/// behind the framing bit; and one whose parts before its modes, read
/// from the end, pass for more of them. The files two such would make are
/// made here, of a header as long that is taken: libavformat opens none of
/// the first, and reads every packet of the second for no time at all.
///
/// Before this law each was written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the reader programs")]
fn a_vorbis_stream_of_any_modes_is_read_as_offered_or_refused() {
  let law = "a_vorbis_stream_of_any_modes_is_read_as_offered_or_refused";
  let Some(tools) = tools(law) else { return };
  let dir = tempfile::tempdir().expect("a directory");
  let path = dir.path().join("modes.ogg");
  let many = |count| -> Vec<bool> { (0..count).map(|mode| mode % 3 == 1).collect() };
  // Forty packets of the modes in turn, each long block's window naming
  // the one before it; the first ends where the stream begins.
  let packets = |sizes: u8, modes: &[bool]| -> Vec<EncodedPacket> {
    let quarter = |long: bool| 1u64 << (if long { sizes >> 4 } else { sizes & 15 }) >> 2;
    let bits = usize::BITS - (modes.len() - 1).leading_zeros();
    let (mut before, mut end) = (None, 0);
    (0..40)
      .map(|nth| {
        let mode = nth * 7 % modes.len();
        let long = modes[mode];
        let previous: bool = before.unwrap_or(long);
        let mut data = support::noise(30, nth as u64);
        data[0] = (mode as u8) << 1;
        if previous && long {
          // The bit after the mode, and FFmpeg's of one mode.
          data[0] |= 1 << (bits + 1) | if bits == 0 { 4 } else { 0 };
        }
        let duration = quarter(previous) + quarter(long);
        let pts = if before.is_none() {
          -(duration as i64)
        } else {
          end
        };
        (before, end) = (Some(long), pts + duration as i64);
        offered(data, pts, duration, true)
      })
      .collect()
  };
  for sizes in [0xB8, 0x66, 0xD6, 0xDD] {
    let mut identification = synth::vorbis_identification(2, 44_100);
    identification[28] = sizes;
    for modes in [
      vec![false],
      vec![true],
      vec![false, true],
      vec![true, true],
      many(5),
      many(33),
      many(63),
    ] {
      let setup = synth::vorbis_setup_of(0, 16, &modes);
      let headers = vorbis::Headers::new(&identification, &setup).expect("headers");
      let packets = packets(sizes, &modes);
      let (bytes, report) = written(Codec::Vorbis(headers), 1, &packets);
      let context = format!("{} modes, blocks {sizes:X}", modes.len());
      assert_eq!(report.uncarried(), [], "{context}");
      if let Some(read) = times_read(&tools, &path, &bytes) {
        assert_eq!(read, times_offered(&packets), "{context}");
      }
    }
  }

  let identification = synth::vorbis_identification(2, 44_100);
  let refused = |setup: &[u8]| {
    assert_eq!(
      vorbis::Headers::new(&identification, setup),
      Err(HeaderRefusal::VorbisSetup)
    );
  };
  refused(&synth::vorbis_setup_of(0, 16, &many(64)));
  // Of one mode, three read from the end: the partitions' size holds the
  // count, and zeros lie between.
  let good = synth::vorbis_setup_of(0, 16, &[true]);
  let longer = [&good[..], &[0; 3]].concat();
  let behind = [&good[..], &[0, 0x10, 1]].concat();
  let passing = synth::vorbis_setup_of(0, 2049, &[true]);
  refused(&behind);
  refused(&passing);
  let packets = packets(0xB8, &[true]);
  for (taken, other) in [(&longer, &behind), (&good, &passing)] {
    let headers = vorbis::Headers::new(&identification, taken).expect("headers");
    let (bytes, _) = written(Codec::Vorbis(headers), 1, &packets);
    for (bytes, same) in [
      (bytes.clone(), true),
      (rewritten(&bytes, taken, other), false),
    ] {
      std::fs::write(&path, bytes).expect("the file");
      if let Some(read) = tools.avformat_packets(&path) {
        let durations: Vec<i64> = read
          .streams
          .iter()
          .flat_map(|stream| stream.packets.iter().map(|packet| packet.duration))
          .collect();
        let expected = match same {
          true => vec![1024; 40],
          false if taken.len() == good.len() => vec![0; 40],
          false => Vec::new(),
        };
        assert_eq!(durations, expected, "{:?}", read.refused);
      }
    }
  }
}

/// What answers each packet's place, after the ones before it.
type Counter = Box<dyn FnMut(Packet<'_>) -> Result<Placed, PacketRefusal>>;

/// A codec's own rule of positions, which a caller counts its packets by
/// (`Timeline::place`).
fn counter(codec: &Codec<'_>) -> Counter {
  macro_rules! by {
    ($timeline:expr) => {{
      let mut timeline = $timeline;
      Box::new(move |packet: Packet<'_>| {
        let (after, placed) = timeline.place(&packet)?;
        timeline = after;
        Ok(placed)
      })
    }};
  }
  match codec {
    Codec::Opus(head) => by!(head.timeline()),
    Codec::Vorbis(headers) => by!(headers.timeline()),
    Codec::Flac(info) => by!(info.timeline()),
    Codec::Theora(headers) => by!(headers.timeline()),
    Codec::Vp8(header) => by!(header.timeline()),
    _ => unreachable!("a codec this crate writes"),
  }
}

/// The packets as libavformat hands them over, in the stream's own clock,
/// each with its time and its duration: none where it states zero, which
/// an `AVPacket` takes for a duration not known.
fn as_they_come(packets: &[DemuxedPacket]) -> Vec<Packet<'_>> {
  packets
    .iter()
    .map(|packet| {
      let pts = packet.pts.expect("a time");
      match packet.duration {
        0 => Packet::without_duration(&packet.data, pts),
        duration => Packet::new(&packet.data, pts, duration as u64),
      }
    })
    .collect()
}

/// Whether a Vorbis stream of an Ogg file lies on one page, and is timed
/// from zero, where its first packet, which gives no sample, belongs
/// before it: libavformat counts the first packet's duration into the
/// times of such a file, its one page of sound being its last
/// (`vorbis_packet`, `oggparsevorbis.c` in FFmpeg 9.0.1). Told by the
/// packets alone, as the README has a caller tell it: all are at one
/// place in the file.
fn lies_on_one_page(packets: &[DemuxedPacket]) -> bool {
  let first = &packets[0];
  first.pts == Some(0)
    && packets
      .iter()
      .all(|packet| packet.position == first.position)
}

/// The packets of a Vorbis stream that [`lies_on_one_page`], as the README
/// has a caller put them right: every one a first packet's duration
/// earlier, and the last still ending where it did — at its time and its
/// duration, which wraps at 2³² where it is below zero, or, stated with no
/// time, where the packet before it ended.
fn put_right(packets: &[DemuxedPacket]) -> Vec<Packet<'_>> {
  let (first, (last, before)) = (&packets[0], packets.split_last().expect("a packet"));
  let end = |packet: &DemuxedPacket| packet.pts.expect("a time") + packet.duration;
  let mut offers: Vec<Packet<'_>> = before
    .iter()
    .map(|packet| {
      let pts = packet.pts.expect("a time") - first.duration;
      Packet::new(&packet.data, pts, packet.duration as u64)
    })
    .collect();
  let (pts, ends) = match last.pts {
    Some(pts) => (pts, pts + i64::from(last.duration as u32 as i32)),
    None => (
      end(&before[before.len() - 1]),
      end(&before[before.len() - 1]),
    ),
  };
  let pts = pts - first.duration;
  offers.push(Packet::new(&last.data, pts, (ends - pts) as u64));
  offers
}

/// The packets of a stream in a container whose clock does not count its
/// ticks, Matroska's and WebM's milliseconds, as the README has a caller
/// count them.
///
/// Of sound: the first begins the container's padding before zero, where
/// the container's own first time is that within a tick of its clock, and
/// at that time where it is not — a track that was cut, or starts late;
/// each after it begins where the one before it ended, by the codec's own
/// rule ([`counter`]), where the container's time is that within a tick,
/// and at the container's time where it is not, which is a gap; each lasts
/// its samples, the last less the ones the container says to drop. Of
/// video: each at the tick nearest its time, of no duration stated.
fn counted<'p>(codec: &Codec<'_>, demuxed: &'p Demuxed) -> Vec<Packet<'p>> {
  let rate = codec.tick_rate();
  let (seconds, ticks) = demuxed.stream.time_base;
  // A tick of the container's clock is `of` parts of `per` of a tick of
  // the stream's.
  let of = i64::from(seconds) * i64::from(rate.ticks);
  let per = i64::from(ticks) * i64::from(rate.seconds);
  let nearest = |time: i64| (2 * time * of + per).div_euclid(2 * per);
  let times = demuxed
    .packets
    .iter()
    .map(|packet| packet.pts.expect("a time"));
  if matches!(codec, Codec::Theora(_) | Codec::Vp8(_)) {
    let frames = demuxed.packets.iter().zip(times);
    return frames
      .map(|(packet, time)| Packet::without_duration(&packet.data, nearest(time)))
      .collect();
  }
  let mut place = counter(codec);
  let mut offers = Vec::new();
  let mut at = -demuxed.padding;
  for (packet, time) in demuxed.packets.iter().zip(times) {
    if (time * of - at * per).abs() > of {
      at = nearest(time);
    }
    let whole = Packet::without_duration(&packet.data, at);
    let Ok(placed) = place(whole) else {
      // A gap, which the writer refuses by name.
      offers.push(whole);
      return offers;
    };
    offers.push(match packet.discard {
      0 => whole,
      drop => Packet::new(&packet.data, at, (placed.end - at - drop) as u64),
    });
    at = placed.end;
  }
  offers
}

/// `offers` written as a track of `codec`: the file and the report, or the
/// packet refused, its number, and why.
fn copied(
  codec: Codec<'_>,
  offers: &[Packet<'_>],
) -> Result<(Vec<u8>, MuxReport), (usize, MuxRefusal)> {
  let tracks = [Track::new(Serial::new(1), codec)];
  let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
  for (nth, &packet) in offers.iter().enumerate() {
    match writer.write(0, packet) {
      Ok(()) => {}
      Err(WriteError::Refused(refusal)) => return Err((nth, refusal)),
      Err(error) => panic!("packet {nth}: {error}"),
    }
  }
  Ok(writer.finish().expect("an end"))
}

/// The stream of `demuxed`, its clock the one its frames count: of VP8 the
/// one its header is made of, which libavformat hands over as a rate where
/// the container's clock is another.
fn counting(demuxed: &Demuxed) -> EncodedStream {
  let mut stream = demuxed.stream.clone();
  if stream.codec == "vp8" {
    let (frames, seconds) = demuxed.frame_rate.expect("a frame rate");
    stream.time_base = (seconds, frames);
  }
  stream
}

/// Holds a `copy` to the `file` it was made of by what libavformat reads of
/// each, and by nothing this crate answers: packet for packet, the same
/// bytes, the same key flag, and the same time. The times are compared in
/// seconds, as fractions, the clock of each file read beside them:
///
/// - the copy's clock counts the file's own samples, or its own frames: one
///   tick is a sample of its sample rate, or a frame of its frame rate,
///   which the copy's frame rate is too;
/// - of a file whose clock counts those, each packet of the copy begins and
///   ends when the file's does. Where its starts are `restated`, it ends
///   when the file's does, and begins when the one before it ended;
/// - of a file of another clock, which is milliseconds, each begins when the
///   file's does, within one tick of that clock.
fn reads_as_the_file(file: &Demuxed, copy: &Demuxed, restated: bool, context: &str) {
  type Fraction = (i128, i128);
  let same = |(a, b): Fraction, (c, d): Fraction| a * d == c * b;
  let wide = |(seconds, ticks): (u32, u32)| (i128::from(seconds), i128::from(ticks));
  let at = |time: i64, stream: &EncodedStream| {
    let (seconds, ticks) = wide(stream.time_base);
    (i128::from(time) * seconds, ticks)
  };
  let tick = match file.stream.sample_rate {
    Some(rate) => (1, i128::from(rate)),
    None => {
      let rate = wide(file.frame_rate.expect("a frame rate"));
      let read = wide(copy.frame_rate.expect("a frame rate"));
      assert!(same(read, rate), "{context}: {read:?} frames, of {rate:?}");
      (rate.1, rate.0)
    }
  };
  let (of_file, of_copy) = (wide(file.stream.time_base), wide(copy.stream.time_base));
  assert!(same(of_copy, tick), "{context}: {of_copy:?} of {tick:?}");
  let exact = same(of_file, tick);
  assert_eq!(copy.packets.len(), file.packets.len(), "{context}");
  let mut before = None;
  for (nth, (read, stated)) in copy.packets.iter().zip(&file.packets).enumerate() {
    let context = format!(
      "{context}: packet {nth}: {:?} of {:?}",
      (read.pts, read.duration),
      (stated.pts, stated.duration)
    );
    assert!(read.data == stated.data, "{context}");
    assert_eq!(read.key, stated.key, "{context}");
    let (start, stated_start) = (read.pts.expect("a time"), stated.pts.expect("a time"));
    let (begins, began) = (at(start, &copy.stream), at(stated_start, &file.stream));
    if !exact {
      let ((a, b), (c, d), (seconds, ticks)) = (begins, began, of_file);
      assert!(
        (a * d - c * b).abs() * ticks <= seconds * b * d,
        "{context}"
      );
      continue;
    }
    let ended = at(stated_start + stated.duration, &file.stream);
    assert!(
      same(at(start + read.duration, &copy.stream), ended),
      "{context}"
    );
    assert!(
      same(begins, before.filter(|_| restated).unwrap_or(began)),
      "{context}"
    );
    before = Some(ended);
  }
}

/// **An ordinary file is copied, its packets handed over as libavformat
/// hands them over** (REVIEW-FINAL-4, 205): files of every codec this
/// crate carries, of several encoders — FFmpeg's own of Opus, Vorbis and
/// FLAC; libopus, libvorbis, and libtheora and libvpx with a key frame
/// every ten frames; `tests/media/
/// libvorbis.ogg`, of libvorbis's encoder loop with libogg laying its
/// pages; and `tests/media/coreaudio.flac`, of macOS's `afconvert` — in
/// Ogg, Matroska or WebM, MP4, and FLAC's own files. Each packet is
/// written with the time and the duration its `AVPacket` has. Every one is
/// taken, and the copy is the sound or the pictures of the file:
///
/// - FFmpeg decodes both to the same samples, or the same pictures, byte
///   for byte — of Opus in MP4, whose end its decoder does not cut, to as
///   many of them as the packets state;
/// - opusfile and libvorbisfile decode both of two Ogg files to the same
///   samples, and libFLAC, opusfile and libvorbisfile read of the copy the
///   samples its packets state;
/// - libavformat reads the same clock, the same frame rate and every
///   packet at the same time of both, in seconds, and of one key flag
///   ([`reads_as_the_file`]) — which it reads of a frame's own bits
///   whatever a position says (`ogg_validate_keyframe`, `oggdec.c`), so
///   that it complains of no position of the copy besides;
/// - it reads each packet of the copy where its codec's rule puts it, one
///   after another, to the sample.
///
/// The one clock that does not count a stream's ticks is Matroska's, of
/// milliseconds: of it this law takes what the README has a caller count
/// in its place ([`counted`]). A packet as it comes, put in the stream's
/// clock, is refused by name in every such file of sound.
///
/// Nothing is reported of any copy but a Vorbis stream of both blocks from
/// Ogg: that its packets' starts were restated
/// ([`Uncarried::VorbisPacketStarts`]).
///
/// Before this law a Vorbis stream from an ordinary Ogg file was refused
/// at its first short block after a long one.
/// And until it read the clocks and the times of the files themselves, it
/// passed over a writer that gave every VP8 stream 25 frames a second: the
/// ticks and the pictures were the same, and the film a fifth longer
/// (REVIEW-FINAL-5, 303). Its VP8 had one key frame, and so it passed over
/// a writer whose VP8 positions count every frame from that one
/// (REVIEW-FINAL-6, 405); libtheora's had four more, at its own choosing.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn an_ordinary_file_is_copied_as_libavformat_hands_it_over() {
  let law = "an_ordinary_file_is_copied_as_libavformat_hands_it_over";
  let Some(tools) = tools(law) else { return };
  let encoders = [
    "libopus",
    "opus",
    "libvorbis",
    "vorbis",
    "flac",
    "libtheora",
    "libvpx",
  ];
  if !tools.encodes(law, &encoders) {
    return;
  }
  let dir = tempfile::tempdir().expect("a directory");
  let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/media");
  let mut files = vec![
    (media.join("libvorbis.ogg"), true),
    (media.join("coreaudio.flac"), false),
  ];
  for (encoder, input, arguments, containers) in [
    ("libopus", SOUND, &[][..], &["ogg", "webm", "mp4"][..]),
    ("opus", SOUND, &["-strict", "-2"], &["ogg", "mka"]),
    ("libvorbis", CLICKS, &[], &["ogg", "webm", "mp4"]),
    (
      "vorbis",
      SOUND_44K,
      &["-strict", "-2", "-ac", "2"],
      &["ogg", "mka"],
    ),
    ("flac", SOUND_44K, &[], &["ogg", "mka", "mp4", "flac"]),
    // A key frame every ten frames: a position that does not count from
    // the last one marks the next one wrong, and FFmpeg's reader says so.
    ("libtheora", PICTURES, &["-g", "10"], &["ogg", "mkv"]),
    (
      "libvpx",
      PICTURES,
      &["-auto-alt-ref", "1", "-lag-in-frames", "16", "-g", "10"],
      &["ogg", "webm"],
    ),
  ] {
    for container in containers {
      let path = dir.path().join(format!("{encoder}.{container}"));
      let inputs = ["-f", "lavfi", "-i", input];
      let codec = if matches!(encoder, "libtheora" | "libvpx") {
        "-c:v"
      } else {
        "-c:a"
      };
      let arguments = [&[codec, encoder][..], arguments].concat();
      tools.make(&inputs, &arguments, &path);
      files.push((path, encoder == "libvorbis" && *container == "ogg"));
    }
  }
  let mut coarse = 0;
  for (path, restated) in &files {
    let context = path.file_name().expect("a name").to_string_lossy();
    let demuxed = tools.probe(path).demuxed(0);
    let stream = counting(&demuxed);
    let codec = codec(&stream);
    let sound = !matches!(codec, Codec::Theora(_) | Codec::Vp8(_));
    // Whether the container's clock counts the stream's ticks.
    let exact = demuxed.stream.time_base == stream_clock(&codec);
    let matroska = ["webm", "mka", "mkv"].map(|name| context.ends_with(name));
    assert_eq!(exact, matroska == [false; 3], "{context}");
    let offers = if exact {
      as_they_come(&demuxed.packets)
    } else {
      counted(&codec, &demuxed)
    };
    if sound && !exact {
      let rate = i64::from(codec.tick_rate().ticks);
      let converted: Vec<Packet<'_>> = as_they_come(&demuxed.packets)
        .iter()
        .map(|packet| {
          let duration = packet.duration().expect("a duration") * rate as u64 / 1000;
          Packet::new(packet.data(), packet.pts() * rate / 1000, duration)
        })
        .collect();
      assert!(copied(codec, &converted).is_err(), "{context}");
      coarse += 1;
    }
    assert_eq!(offers.len(), demuxed.packets.len(), "{context}");
    let (bytes, report) =
      copied(codec, &offers).unwrap_or_else(|refused| panic!("{context}: {refused:?}"));
    let restated = if *restated {
      &[Uncarried::VorbisPacketStarts { track: 0 }][..]
    } else {
      &[]
    };
    assert_eq!(learned(&report), restated, "{context}");
    let copy = dir.path().join("copy.ogg");
    std::fs::write(&copy, bytes).expect("the file");

    // Where the codec's rule puts each packet, and where it is read.
    let mut place = counter(&codec);
    let placed: Vec<Placed> = offers
      .iter()
      .map(|&packet| place(packet).expect("in step"))
      .collect();
    let read = tools.probe(&copy).demuxed(0);
    reads_as_the_file(&demuxed, &read, !restated.is_empty(), &context);
    // It has the key flag of a video frame from the page's position, and
    // where the frame's own bits say another, from those, and says so.
    let (_, complaints) = tools.decode(&copy);
    assert_eq!(complaints, "", "{context}");
    for (nth, ((read, offered), placed)) in
      read.packets.iter().zip(&offers).zip(&placed).enumerate()
    {
      assert_eq!(read.data, offered.data(), "{context}: packet {nth}");
      if sound || !hides_frame(&codec, &read.data) {
        assert_eq!(
          (read.pts, read.duration),
          (Some(placed.start), placed.end - placed.start),
          "{context}: packet {nth}"
        );
      }
    }
    let times = placed
      .iter()
      .map(|placed| (placed.start, (placed.end - placed.start) as u64));
    let span = span(times);
    libraries_play(&tools, &copy, &[(codec, span)], &context);

    let (source, ours) = (tools.raw(path, !sound), tools.raw(&copy, !sound));
    assert!(!ours.is_empty(), "{context}");
    if context == "libopus.mp4" {
      let [.., end] = span;
      let channels = usize::from(demuxed.stream.channels.expect("channels"));
      assert_eq!(ours.len(), 4 * channels * end as usize, "{context}");
      assert!(source.starts_with(&ours), "{context}");
    } else {
      assert!(
        source == ours,
        "{context}: FFmpeg decodes other than the file's"
      );
    }
    if context.ends_with(".ogg") {
      let samples = match codec {
        Codec::Opus(_) => Tools::opusfile_samples,
        Codec::Vorbis(_) => Tools::vorbisfile_samples,
        _ => continue,
      };
      assert_eq!(samples(&tools, path), samples(&tools, &copy), "{context}");
    }
  }
  assert_eq!((files.len(), coarse), (20, 5));
}

/// The seconds and the ticks of a codec's clock, in its lowest terms, as
/// libavformat states a time base.
fn stream_clock(codec: &Codec<'_>) -> (u32, u32) {
  let rate = codec.tick_rate();
  let (mut a, mut b) = (rate.ticks, rate.seconds);
  while b != 0 {
    (a, b) = (b, a % b);
  }
  (rate.seconds / a, rate.ticks / a)
}

/// Whether a packet is of a VP8 frame that is never shown.
fn hides_frame(codec: &Codec<'_>, packet: &[u8]) -> bool {
  matches!(codec, Codec::Vp8(_)) && hides(packet)
}

/// **Sound that begins after zero is reported, and a Vorbis file of one
/// page is put right** (REVIEW-FINAL-4, 205): libavformat times a Vorbis
/// stream whose sound lies on one page of an Ogg file — up to a second of
/// it, of FFmpeg's writer — a first packet's duration late, but for the
/// last packet's end. libvorbis's and FFmpeg's own encoder's, each ended a
/// sample from a block's end, at it, and inside it:
///
/// - handed over as they come, a file is refused by name where its last
///   packet states a duration below zero, and has no time to be handed
///   over with where it states none; every other is taken, and the report
///   says that the sound begins after zero
///   ([`Uncarried::VorbisLateStart`]), where libvorbisfile plays as many
///   samples fewer than of the file itself;
/// - put right as the README has a caller do it ([`put_right`]), each is
///   copied with nothing reported, and libvorbisfile decodes the file and
///   the copy to the same samples. FFmpeg decodes as many of the copy; of
///   the file itself it decodes the same but for its end, which it cuts by
///   the first packet's duration more, or, where that is past the last
///   packet's samples, not at all.
///
/// The control is the same encoders' sound on two pages and more: its first
/// packet ends at zero, and nothing is said of its start. So is a stream
/// that begins at a first packet's end for another reason, on two pages,
/// which is no file to be put right: it is reported, and keeps its times.
///
/// Before this law the late copies were written with nothing said.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn sound_that_begins_late_is_reported_and_a_one_page_file_is_put_right() {
  let law = "sound_that_begins_late_is_reported_and_a_one_page_file_is_put_right";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis", "vorbis"]) {
    return;
  }
  let dir = tempfile::tempdir().expect("a directory");
  let (path, copy) = (dir.path().join("sound.ogg"), dir.path().join("copy.ogg"));
  let sound = "aevalsrc=0.6*lt(mod(t\\,0.17)\\,0.003)+0.05*sin(2*PI*300*t):sample_rate=44100";
  let make = |encoder: &str, samples: usize| {
    let end = format!("atrim=end_sample={samples}");
    let arguments = ["-af", &end, "-ac", "2", "-strict", "-2", "-c:a", encoder];
    tools.make(&["-f", "lavfi", "-i", sound], &arguments, &path);
    tools.probe(&path).demuxed(0)
  };
  let write = |codec: Codec<'_>, offers: &[Packet<'_>]| {
    let (bytes, report) = copied(codec, offers)?;
    std::fs::write(&copy, bytes).expect("the file");
    Ok::<_, (usize, MuxRefusal)>(learned(&report))
  };
  let mut came = [0; 3];
  for (encoder, samples) in [
    ("libvorbis", 12_000),
    ("libvorbis", 15_000),
    ("libvorbis", 15_936),
    ("libvorbis", 16_384),
    ("vorbis", 896),
    ("vorbis", 15_000),
    ("vorbis", 16_384),
  ] {
    let context = format!("{encoder} of {samples} samples");
    let demuxed = make(encoder, samples);
    let codec = codec(&demuxed.stream);
    let packets = &demuxed.packets;
    assert!(lies_on_one_page(packets), "{context}");
    let late = packets[0].duration;
    let plays = |path: &Path| Some(tools.vorbisfile_samples(path)?["decoded"]);
    if packets.iter().any(|packet| packet.pts.is_none()) {
      came[0] += 1;
    } else {
      match write(codec, &as_they_come(packets)) {
        Ok(report) => {
          came[1] += 1;
          let start = late as u64;
          let begins = Uncarried::VorbisLateStart { track: 0, start };
          assert_eq!(report, [begins], "{context}");
          if let Some((file, copy)) = plays(&path).zip(plays(&copy)) {
            assert_eq!(copy, file - late, "{context}");
          }
        }
        Err((nth, refused)) => {
          came[2] += 1;
          assert_eq!(nth, packets.len() - 1, "{context}");
          let MuxRefusal::Packet {
            refusal: PacketRefusal::DurationDisagrees { stated, .. },
            ..
          } = refused
          else {
            panic!("{context}: {refused}");
          };
          assert_eq!(stated, packets[nth].duration as u64, "{context}");
          assert!((stated as u32 as i32) < 0, "{context}: {stated}");
        }
      }
    }
    assert_eq!(write(codec, &put_right(packets)), Ok(vec![]), "{context}");
    assert_eq!(
      tools.vorbisfile_samples(&path),
      tools.vorbisfile_samples(&copy),
      "{context}"
    );
    let (file, ours) = (tools.raw(&path, false), tools.raw(&copy, false));
    let both = file.len().min(ours.len());
    assert!(file[..both] == ours[..both], "{context}");
    if let Some(played) = plays(&path) {
      assert_eq!(ours.len() as i64, 8 * played, "{context}");
    }
  }
  assert!(!came.contains(&0), "{came:?}");
  for encoder in ["libvorbis", "vorbis"] {
    let demuxed = make(encoder, 70_000);
    let codec = codec(&demuxed.stream);
    assert!(!lies_on_one_page(&demuxed.packets), "{encoder}");
    let begins = |report: Vec<Uncarried>| {
      let mut entries = report.into_iter();
      entries.find_map(|entry| match entry {
        Uncarried::VorbisLateStart { start, .. } => Some(start),
        _ => None,
      })
    };
    let report = write(codec, &as_they_come(&demuxed.packets)).expect("a copy");
    assert_eq!(begins(report), None, "{encoder}");
    // The same stream from a first packet's duration on.
    let late = demuxed.packets[0].duration;
    let later: Vec<Packet<'_>> = as_they_come(&demuxed.packets)
      .into_iter()
      .map(|packet| {
        let duration = packet.duration().expect("a duration");
        Packet::new(packet.data(), packet.pts() + late, duration)
      })
      .collect();
    let report = write(codec, &later).expect("a copy");
    assert_eq!(begins(report), Some(late as u64), "{encoder}");
    let again = tools.probe(&copy).demuxed(0);
    assert_eq!(again.packets[0].pts, Some(0), "{encoder}");
    assert!(!lies_on_one_page(&again.packets), "{encoder}");
  }
}

/// **A count of samples in place of a coarse clock begins where the
/// container does, and does not run over a gap** (REVIEW-FINAL-4, 205):
/// FFmpeg's WebM of Opus and of Vorbis and its Matroska of FLAC, of
/// milliseconds, counted as the README has a caller count them
/// ([`counted`]):
///
/// - of a file a packet was dropped from, the count stops at the gap: the
///   packet after it is offered at the container's time, and refused by
///   name ([`PacketRefusal::Gap`]), as long after the packet before it as
///   the one dropped lasts, within a tick of the container's clock. Counted
///   on without a look at the container's times, as the control does, the
///   same packets are taken where nothing in their bytes tells of the one
///   missing, and everything after it is heard that much early;
/// - of a track that begins half a second into its file, the first packet
///   begins there, and not before zero, and the copy is the same sound,
///   read from there: of FLAC, which no page can state that of, it is
///   refused by name.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_count_of_samples_begins_where_the_container_does_and_stops_at_a_gap() {
  let law = "a_count_of_samples_begins_where_the_container_does_and_stops_at_a_gap";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "libvorbis", "flac"]) {
    return;
  }
  let dir = tempfile::tempdir().expect("a directory");
  for (encoder, input, container) in [
    ("libopus", SOUND, "webm"),
    ("libvorbis", SOUND, "webm"),
    ("flac", SOUND_44K, "mka"),
  ] {
    let path = |name: &str| dir.path().join(format!("{encoder}-{name}.{container}"));
    let whole = path("whole");
    tools.make(&["-f", "lavfi", "-i", input], &["-c:a", encoder], &whole);
    let file = whole.to_str().expect("a path");
    let remake = |name: &str, arguments: &[&str]| {
      let arguments = [&["-c", "copy"][..], arguments].concat();
      tools.make(&["-i", file], &arguments, &path(name));
      tools.probe(&path(name)).demuxed(0)
    };

    let demuxed = remake("gap", &["-bsf:a", "noise=drop=eq(n\\,30)"]);
    let codec = codec(&demuxed.stream);
    let ticks = i64::from(codec.tick_rate().ticks);
    let offers = counted(&codec, &demuxed);
    assert_eq!(offers.len(), 31, "{encoder}");
    let refused = copied(codec, &offers).expect_err("a gap");
    let (
      30,
      MuxRefusal::Packet {
        refusal: PacketRefusal::Gap { expected, offered },
        ..
      },
    ) = refused
    else {
      panic!("{encoder}: {refused:?}");
    };
    // The packets of this sound last the same, but a Vorbis stream's first.
    let mut place = counter(&codec);
    let lasts = offers[..30].iter().map(|&packet| {
      let placed = place(packet).expect("in step");
      placed.end - placed.start
    });
    let dropped = lasts.last().expect("a packet");
    assert!(
      (offered - expected - dropped).abs() <= ticks / 1000 + 1,
      "{encoder}: {offered} after {expected}, {dropped} dropped"
    );
    let mut at = offers[0].pts();
    let mut place = counter(&codec);
    let mut unlooked = Vec::new();
    for packet in &demuxed.packets {
      let packet = Packet::without_duration(&packet.data, at);
      unlooked.push(packet);
      at = place(packet).map_or(at, |placed| placed.end);
    }
    match copied(codec, &unlooked) {
      Ok((_, report)) => assert_eq!(learned(&report), [], "{encoder}"),
      // Each FLAC frame's number tells.
      Err((30, MuxRefusal::Packet { refusal, .. })) => assert!(
        matches!(refusal, PacketRefusal::FlacNumber { .. }),
        "{encoder}: {refusal:?}"
      ),
      Err(refused) => panic!("{encoder}: {refused:?}"),
    }

    let demuxed = remake("late", &["-output_ts_offset", "0.5"]);
    let first = demuxed.packets[0].pts.expect("a time");
    let begins = 500 - demuxed.padding * 1000 / ticks;
    assert!((first - begins).abs() <= 1, "{encoder}: {first}");
    let offers = counted(&codec, &demuxed);
    let start = offers[0].pts();
    assert!(
      (start * 1000 - first * ticks).abs() <= 500,
      "{encoder}: {start}"
    );
    let copy = dir.path().join("copy.ogg");
    match copied(codec, &offers) {
      Ok((bytes, report)) => {
        let begins = Uncarried::VorbisLateStart {
          track: 0,
          start: (start + demuxed.padding) as u64,
        };
        let named = match codec {
          Codec::Vorbis(_) => &[begins][..],
          _ => &[],
        };
        assert_eq!(learned(&report), named, "{encoder}");
        std::fs::write(&copy, bytes).expect("the file");
        let read = tools.probe(&copy).demuxed(0);
        assert_eq!(read.packets[0].pts, Some(start), "{encoder}");
        assert!(
          tools.raw(&copy, false) == tools.raw(&whole, false),
          "{encoder}"
        );
      }
      Err(refused) => assert_eq!(
        refused,
        (
          0,
          MuxRefusal::Packet {
            track: 0,
            refusal: PacketRefusal::FlacStartsElsewhere { pts: start }
          }
        ),
        "{encoder}"
      ),
    }
  }
}
