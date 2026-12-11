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
//! A law named for "every reader" holds each codec to the readers that
//! read it, and no other; this is what each checks, of the files a law
//! over an encoder's packets writes (`hold`):
//!
//! | reader | Opus | Vorbis | FLAC | Theora | VP8 |
//! |---|---|---|---|---|---|
//! | RFC 3533, from the bytes (`support::pages`) | packets, positions, headers carried | same | same | same | same |
//! | the `ogg` crate | packets, positions | same | same | same | same |
//! | FFmpeg's demuxer (`ffprobe`) | packets, times, durations | same | same | same, key frames | same, key frames |
//! | FFmpeg's decoders (`framecrc`) | every frame, beside its own file | same | same | same | same |
//! | symphonia's demuxer | packets, the pre-skip, the samples spanned | packets, the samples spanned | same as Vorbis | — | — |
//! | symphonia's decoders | — | every packet, the samples | same as Vorbis | — | — |
//! | opusfile (`op_open_file`, `op_read_float`) | the stream opened, its header, the samples it plays and decodes — those offered, and those of FFmpeg's own file | — | — | — | — |
//! | libvorbisfile (`ov_fopen`, `ov_read_float`) | — | the same | — | — | — |
//! | libFLAC 1.5.0 (`FLAC__stream_decoder_init_ogg_file`, the MD5 check on) | — | — | every FLAC stream, by its serial number: what its STREAMINFO states, every sample decoded — those offered, and those of FFmpeg's own file — and the MD5 the block states checked | — | — |
//!
//! opusfile and libvorbisfile read more than `hold`'s files: every file a
//! law writes with an Opus or a Vorbis track, held to what was offered
//! (`libraries_play`) — twenty-six laws. Each library opens a file's
//! first stream of its codec, and no other, and offers no way to open
//! another: of a file of two Opus tracks
//! (`an_empty_opus_track_beside_another_is_reported_or_refused`), the
//! second is read by FFmpeg alone, and reported so
//! (`Uncarried::NotFirstOfCodec`). libFLAC opens a FLAC stream by its
//! serial number, and reads every FLAC track a law writes and plays
//! (`libraries_play`), each sample offered decoded and the MD5 its
//! STREAMINFO states checked — seven laws: `flac_reads_back_by_every_reader`,
//! `a_flac_stream_is_held_to_the_samples_its_streaminfo_states`,
//! `over_a_file_a_flac_tracks_streaminfo_is_restated_of_the_samples_written`,
//! `sound_that_states_no_duration_is_written_as_its_samples`,
//! `a_comment_past_a_page_decodes_as_a_short_one_does`,
//! `metadata_and_chapters_read_back` and
//! `video_and_sound_read_back_by_every_reader`. The other fourteen laws
//! write no stream opusfile or libvorbisfile opens, three of them read by
//! libFLAC — FLAC (`flac_reads_back_by_every_reader`,
//! `a_flac_stream_that_begins_late_is_refused`,
//! `a_flac_stream_is_held_to_the_samples_its_streaminfo_states`,
//! `over_a_file_a_flac_tracks_streaminfo_is_restated_of_the_samples_written`), Theora
//! (`theora_reads_back_by_every_reader`,
//! `a_theora_header_is_as_long_as_ffmpegs_reader_keeps`,
//! `a_frame_too_long_after_a_gap_is_taken_after_a_frame_at_the_tick_named`), VP8
//! (`vp8_reads_back_by_every_reader`,
//! `a_vp8_aspect_ratio_is_read_as_stated_or_refused`,
//! `vp8_runs_are_counted_as_ffmpegs_writer_counts_them`,
//! `vp8_with_invisible_frames_reads_back_by_every_reader`), and both
//! (`video_is_read_at_the_times_offered`,
//! `a_video_clock_is_read_as_stated_reduced_or_refused`,
//! `a_frame_refused_after_a_gap_is_taken_after_a_frame_at_the_tick_named`).
//!
//! libavformat's API — what an application of FFmpeg's library is handed,
//! byte for byte, where `ffprobe` prints it as text, after
//! `avformat_find_stream_info` — reads the tags, the attached pictures,
//! their sizes and the chapters of six laws on comments:
//! `the_chapters_of_every_track_read_back_as_one_table_or_are_refused`,
//! `a_picture_ffmpeg_reads_as_its_block_states_is_not_reported`,
//! `what_opusfile_hands_out_of_a_picture_is_reported_by_name`,
//! `the_size_a_reader_hands_out_of_a_picture_is_reported_where_it_is_not_the_blocks`,
//! `a_picture_made_of_an_images_bytes_reads_as_its_block_states` and
//! `a_name_ffmpeg_renames_is_reported_where_it_meets_another`; and of a
//! FLAC stream its extradata — the STREAMINFO block, total and MD5 — and
//! its duration, of
//! `over_a_file_a_flac_tracks_streaminfo_is_restated_of_the_samples_written`.
//! opusfile's `op_tags` and `opus_picture_tag_parse` — what it hands an
//! application of a picture — read the pictures of the four laws on
//! pictures among them.
//!
//! symphonia has no Opus decoder and no video mapping, and opens no file
//! without a mapping of its own. The `ogg` crate reads Ogg's framing, and
//! decodes nothing. opusfile, libvorbisfile, libFLAC and libavformat's API
//! are read through the programs of `ci/readers/` (`support::cli`).
//! `OGGOAT_READERS=required` makes an absent FFmpeg, or an absent library
//! reader, a failure rather than a skip; it does not widen the table.

mod support;

use std::{collections::BTreeMap, io::Cursor, path::Path, time::Duration};

use oggoat::{
  comment::{Chapter, Comment, CommentAt, CommentLoss, CommentRefusal, VENDOR},
  io::{WriteError, Writer},
  mapping::{EndRefusal, HeaderRefusal, Packet, PacketRefusal, flac, opus, theora, vorbis, vp8},
  mux::{
    Codec, MuxOpenError, MuxRefusal, MuxReport, Muxer, Options, Reader, Sink, Track, Uncarried,
  },
  page::Serial,
  picture::{FIELD, Picture},
};
use support::{
  RawStream,
  cli::{
    AvRead, Encoded, EncodedPacket, EncodedStream, LibraryRead, OpusPicture, ProbedPacket, Tools,
    number, tools,
  },
  read_with_ogg_crate,
  synth::{base64, sized_block},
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
    Err(error) => match error.into_error() {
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
  let (bytes, report) = writer.finish_into_sink().expect("an end");
  // A track whose last packet is cut ended at it.
  assert!(bytes.len() as u64 >= written);
  Ok((bytes, report))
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

/// Every tag FFmpeg's reader hands over of stream `stream` of `path`, in
/// its dictionary's order: a name stated twice twice.
fn tags_read(tools: &Tools, path: &Path, stream: usize) -> Vec<(String, String)> {
  let output = std::process::Command::new(&tools.ffprobe)
    .args(["-v", "error", "-select_streams"])
    .arg(stream.to_string())
    .args([
      "-show_entries",
      "stream_tags",
      "-of",
      "default=noprint_wrappers=1",
    ])
    .arg(path)
    .output()
    .expect("ffprobe runs");
  assert!(
    output.status.success(),
    "ffprobe failed on {}",
    path.display()
  );
  String::from_utf8(output.stdout)
    .expect("UTF-8")
    .lines()
    .filter_map(|line| line.strip_prefix("TAG:"))
    .map(|tag| {
      let (name, value) = tag.split_once('=').expect("a name and a value");
      (name.to_owned(), value.to_owned())
    })
    .collect()
}

/// The chapters FFprobe reads of `probed`: each one's number, start in
/// milliseconds and title, in FFmpeg's order.
fn chapters_read(probed: &support::cli::Probed) -> Vec<(i64, i64, Option<String>)> {
  probed
    .chapters()
    .iter()
    .map(|chapter| {
      assert_eq!(chapter["time_base"], "1/1000");
      (
        number(chapter.get("id")).expect("an id"),
        number(chapter.get("start")).expect("a start"),
        chapter["tags"]["title"].as_str().map(str::to_owned),
      )
    })
    .collect()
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
    .all(|(_, stream)| matches!(codec(stream), Codec::Opus(head) if !head.opusfile_opens()))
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
    let (entry, reader) = match codec(stream) {
      Codec::Vorbis(headers) => (comment(headers.encoder_comment()), Some(Reader::Vorbisfile)),
      Codec::Theora(headers) => (comment(headers.encoder_comment()), None),
      Codec::Opus(head) => (
        (first && !head.opusfile_opens()).then_some(Uncarried::OpusFamily {
          track,
          family: head.mapping_family(),
        }),
        Some(Reader::Opusfile),
      ),
      _ => (None, None),
    };
    known.extend(entry);
    if let Some(reader) = reader.filter(|_| !first) {
      known.push(Uncarried::NotFirstOfCodec { track, reader });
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
  LibraryRead::from([
    ("total".to_owned(), info.total_samples() as i64),
    ("channels".to_owned(), i64::from(info.channels())),
    ("rate".to_owned(), i64::from(info.sample_rate())),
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
/// than 0 or 1, opusfile's refusal of the file
/// ([`opus::Head::opusfile_opens`]).
fn plays(codec: &Codec<'_>, [start, first_end, end]: Span) -> Option<(&'static str, LibraryRead)> {
  // opusfile refuses a file whose first Opus stream is of a family other
  // than 0 or 1: `OP_EIMPL` of 255, `OP_EBADHEADER` of another.
  if let Codec::Opus(head) = codec
    && !head.opusfile_opens()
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
      LibraryRead::from([
        ("channels".to_owned(), i64::from(head.channels())),
        ("pre_skip".to_owned(), i64::from(head.pre_skip())),
        (
          "pcm_total".to_owned(),
          end - start - i64::from(head.pre_skip()),
        ),
      ]),
    ),
    Codec::Vorbis(headers) => (
      "vorbis",
      LibraryRead::from([
        ("channels".to_owned(), i64::from(headers.channels())),
        ("rate".to_owned(), i64::from(headers.sample_rate())),
        ("pcm_total".to_owned(), end - first_end),
      ]),
    ),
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
  let (alone, _) = alone.finish_into_sink().expect("an end");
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
  let (bytes, report) = writer.finish_into_sink().expect("an end");
  let never = Uncarried::NotFirstOfCodec {
    track: 1,
    reader: Reader::Opusfile,
  };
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
  assert!(!writer.is_failed());
  assert_eq!(writer.written(), written);
  // A packet mends it.
  let first = &encoded.packets[0];
  writer
    .write(0, Packet::new(&first.data, first.pts, first.duration))
    .expect("a packet");
  let (bytes, report) = writer.finish_into_sink().expect("an end");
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
  let Err(error) = writer.finish_into_sink() else {
    panic!("an empty first Opus stream is refused");
  };
  assert!(matches!(
    error.error(),
    WriteError::Refused(refusal) if *refusal == refused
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
  let (bytes, report) = writer.finish_into_sink().expect("an end");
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
/// ([`EndRefusal::FlacShortOfTotal`]), the track left open; the rest of
/// the frames mend it, and a frame past them is refused
/// ([`PacketRefusal::FlacPastTotal`]). FFmpeg's demuxer reads the whole
/// stream's 9261 samples, FFmpeg decodes 9261 samples whose checksum is
/// the block's, and libFLAC decodes them and finds them of the block's
/// MD5. The first frame alone, written with the block the encoder handed
/// over, which states no length, is taken: FFmpeg reads its 1024 samples,
/// and libFLAC decodes them, the block stating no MD5 to check.
///
/// The first frame alone, of the finished block restated as the
/// refusal's remedy has it ([`flac::StreamInfo::with_total_samples`]) —
/// 1024 samples, and the MD5 zeroed — is taken, and libFLAC decodes its
/// 1024 samples and checks no MD5: `md5_ok`. Restated with the finished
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
  let past = writer
    .write(0, Packet::new(&frames[0].data, 9261, 1024))
    .expect_err("a frame past the block's samples");
  let WriteError::Refused(past) = past else {
    panic!("{past}")
  };
  assert_eq!(
    past,
    MuxRefusal::Packet {
      track: 0,
      refusal: PacketRefusal::FlacPastTotal {
        end: 10_285,
        total: 9261
      }
    }
  );
  let (bytes, report) = writer.finish_into_sink().expect("an end");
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
    let (bytes, report) = writer.finish_into_sink().expect("an end");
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
///   samples and no MD5, and the MD5 dropped reported by name
///   ([`Uncarried::FlacMd5Dropped`]). libFLAC reads 1024 samples and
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
///   of 0** (REVIEW-7, 62): its page restated to no MD5, the MD5 dropped
///   reported by name beside the track of no packet
///   ([`Uncarried::NoPackets`]). libFLAC reads it of no MD5, and no
///   sample, and checks none; libavformat hands out that block. The first
///   track reads as of every frame.
/// - **the first frame alone, over a file opened to append** (REVIEW-7,
///   63 and 64; on Unix): the patch's first byte goes to the file's end,
///   the writer stands one byte past where it wrote it, and `finish` stops
///   there with [`WriteError::Moved`] — the report, the MD5 dropped,
///   handed back with the error. The file is the stream as written at
///   open and one byte after it: libFLAC reads 1024 samples of no total
///   and no MD5, libavformat hands out that block and 1024, and FFmpeg
///   decodes 1024.
///
/// Before this law a caller that did not know the samples at open wrote
/// the block of no total and no MD5, and lost the MD5 of a stream whose
/// every frame came; or the block as handed over, and had a stream of
/// fewer frames refused at its end, the file left unfinished. Before
/// REVIEW-7's cases a writer that left the high bits of a total of 2³² or
/// more in the page written at open, or that kept the MD5 of a track of
/// no frame and a total of 0, passed it; and over a file opened to append
/// the writer wrote a whole first page after the stream's last, and the
/// report was lost with the writer.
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
  // `samples` samples written, and `after` the bytes after its stream.
  let read_as = |path: &Path, block: flac::StreamInfo, samples: i64, after: &[u8]| {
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
    let stream = bytes
      .strip_suffix(after)
      .expect("the bytes after the stream");
    let first = &support::pages(stream)[0];
    assert_eq!(first.body[17..], block.first_packet(1)[17..], "the page");
    let (count, md5) = decoded(path);
    assert_eq!(count as i64, samples, "FFmpeg's decoder");
    md5
  };

  // Every frame: the block as handed over.
  let (mut writer, path) = open("every.ogg", &tracks);
  write(&mut writer, &frames);
  let (sink, report) = writer.finish_into_sink().expect("an end");
  drop(sink);
  assert!(report.is_empty(), "{report:?}");
  assert_eq!(read_as(&path, finished, 9261, b""), digest);

  // The first frame alone: the samples written, and no MD5, reported.
  let (mut writer, path) = open("first.ogg", &tracks);
  write(&mut writer, &frames[..1]);
  let (sink, report) = writer.finish_into_sink().expect("an end");
  drop(sink);
  assert_eq!(report.uncarried(), [Uncarried::FlacMd5Dropped { track: 0 }]);
  let restated = finished.with_total_samples(1024, None).expect("a total");
  read_as(&path, restated, 1024, b"");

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
  read_as(&path, unknown, samples, b"");

  // A block of a total of 2³² or more, cut off so: no total, of none of
  // its bits.
  let large = finished
    .with_total_samples((1 << 32) + 9261, Some(finished.md5()))
    .expect("a total");
  let (path, samples) = cut(
    "large.ogg",
    &[Track::new(Serial::new(serial(0)), Codec::Flac(large))],
  );
  read_as(&path, unknown, samples, b"");

  // A second track of no frame, whose block states an MD5 and no total:
  // restated to no MD5, the MD5 dropped reported.
  let stated = finished
    .with_total_samples(0, Some(finished.md5()))
    .expect("a total");
  let both = [
    Track::new(Serial::new(serial(0)), Codec::Flac(finished)),
    Track::new(Serial::new(serial(1)), Codec::Flac(stated)),
  ];
  let (mut writer, path) = open("empty.ogg", &both);
  write(&mut writer, &frames);
  let (sink, report) = writer.finish_into_sink().expect("an end");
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
      Uncarried::FlacMd5Dropped { track: 1 }
    ]
  );

  // The first frame alone, over a file opened to append: the patch's
  // first byte goes to the file's end, and the writer stops there, the
  // report handed back with the error.
  #[cfg(unix)]
  {
    let path = encoded.dir.path().join("append.ogg");
    let sink = std::fs::OpenOptions::new()
      .create_new(true)
      .append(true)
      .open(&path)
      .expect("a file");
    let mut writer = Writer::open_seekable(sink, &tracks, options).expect("a table");
    write(&mut writer, &frames[..1]);
    let error = writer.finish_into_sink().expect_err("the writer moved");
    let length = std::fs::metadata(&path).expect("the file").len();
    assert!(
      matches!(
        *error.error(),
        WriteError::Moved { expected: 1, found } if found == length
      ),
      "{error:?}"
    );
    assert_eq!(
      error.report().map(MuxReport::uncarried),
      Some(&[Uncarried::FlacMd5Dropped { track: 0 }][..])
    );
    drop(error.into_sink());
    read_as(&path, unknown, 1024, b"O");
  }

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
  let longest = value(theora::HEADER_PACKET_BYTES_MAX);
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
  setup.resize(theora::HEADER_PACKET_BYTES_MAX, 0);
  let padded = theora::Headers::new(headers.identification(), &setup).expect("a setup header");
  let track = [Track::new(Serial::new(serial(0)), Codec::Theora(padded))];
  let mut writer = Writer::open(Vec::new(), &track, Options::default()).expect("a table");
  for packet in &encoded.packets {
    writer
      .write(0, Packet::new(&packet.data, packet.pts, packet.duration))
      .expect("a frame");
  }
  let (bytes, _) = writer.finish_into_sink().expect("an end");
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
  assert!(refused.sink().is_empty());
  assert!(
    matches!(
      refused.error(),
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
  let picture = "p".repeat(131_000);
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
    let (ours, (frames, complaints)) = decoded(&picture, "long.ogg");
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
    let (bytes, _) = writer.finish_into_sink().expect("an end");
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

/// **A video clock is read as stated, reduced, or refused**: libtheora's
/// frames and libvpx's, three of each, written at ticks 0, 1 and 2 of a
/// clock of 30 frames a second stated as 30/1 and as 3 000 000 000 frames
/// every 100 000 000 seconds. FFmpeg's demuxer reads a time base of 1/30
/// and the frames at 0, 1 and 2 of each: VP8's header states the terms as
/// given, which FFmpeg's reader reduces; Theora's states them reduced,
/// 30/1, as FFmpeg's reader would take its terms past 2³¹ − 1 for none,
/// and the report says so ([`Uncarried::TheoraFrameRateReduced`]). A rate
/// of 3 000 000 001/100 000 001, which reduces within no 31 bits, is
/// refused by name of both ([`HeaderRefusal::FrameRateUnrepresentable`]),
/// and so is VP8's 1/3 000 000 001.
///
/// Before this law Theora's wide terms were written as handed over, and
/// read at 25 frames a second; VP8's rates past 31 bits were written, and
/// read at a time base FFmpeg made the nearest it holds.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_video_clock_is_read_as_stated_reduced_or_refused() {
  let law = "a_video_clock_is_read_as_stated_reduced_or_refused";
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
  let wide = (3_000_000_000, 100_000_000);
  let unrepresentable = (3_000_000_001, 100_000_001);
  // Refused, of both.
  assert_eq!(
    theora::Headers::new(&identification(unrepresentable), encoder.setup()),
    Err(HeaderRefusal::FrameRateUnrepresentable {
      numerator: unrepresentable.0,
      denominator: unrepresentable.1
    })
  );
  for rate in [unrepresentable, (1, 3_000_000_001)] {
    assert_eq!(
      vp8::Header::new(160, 120, rate),
      Err(HeaderRefusal::FrameRateUnrepresentable {
        numerator: rate.0,
        denominator: rate.1
      })
    );
  }
  for rate in [(30, 1), wide] {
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
      let is_theora = matches!(codec, Codec::Theora(_));
      let tracks = [Track::new(Serial::new(serial(0)), codec)];
      let mut writer = Writer::open(Vec::new(), &tracks, Options::default()).expect("a table");
      let frames = packets_of(encoded, 0);
      assert_eq!(frames.len(), 3, "{context}");
      for (frame, pts) in frames.iter().zip(0..) {
        writer
          .write(0, Packet::new(&frame.data, pts, 1))
          .expect("a frame");
      }
      let (bytes, report) = writer.finish_into_sink().expect("an end");
      assert_eq!(
        report
          .uncarried()
          .contains(&Uncarried::TheoraFrameRateReduced { track: 0 }),
        is_theora && rate == wide,
        "{context}: {report:?}"
      );
      if is_theora {
        // The header as handed over, its rate reduced.
        assert_eq!(
          read_back(&bytes)[0].packets[0].data,
          identification((30, 1))
        );
      }
      let path = encoded.dir.path().join("clock.ogg");
      std::fs::write(&path, bytes).expect("the file");
      let probed = tools.probe(&path);
      assert_eq!(probed.complaints, "", "{context}");
      assert_eq!(
        probed.streams()[0]["time_base"].as_str(),
        Some("1/30"),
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
/// past its last frame shown — its invisible frames' times reported as
/// not carried.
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
      assert_eq!(
        report.uncarried(),
        [Uncarried::InvisibleFrameTimes { track: 0 }],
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
      let last = packets.len() - 1;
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
  assert_eq!(
    report.uncarried(),
    [Uncarried::InvisibleFrameTimes { track: 0 }]
  );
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
  assert_eq!(
    report.uncarried(),
    [Uncarried::InvisibleFrameTimes { track: 0 }]
  );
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

/// **Metadata and chapters read back**: the fields of a comment header as
/// FFmpeg's and symphonia's readers find them, and the chapters as
/// FFmpeg's reads them out of the fields Xiph's chapter extension names —
/// in every mapping.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn metadata_and_chapters_read_back() {
  let law = "metadata_and_chapters_read_back";
  let Some(tools) = tools(law) else { return };
  let fields = [
    ("TITLE", "Les oiseaux — 鳥"),
    ("ARTIST", "oggoat"),
    ("DATE", "2026-12-09"),
    ("COMMENT", "a value with = and\na second line"),
  ];
  let chapters = [
    Chapter::new(0, 0).with_title("Ouverture"),
    Chapter::new(1, 1250).with_title("第二章"),
    Chapter::new(2, 3_723_004),
  ];
  let comment = Comment::new().with_fields(&fields).with_chapters(&chapters);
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
    let ours = mux(&encoded, comment, Options::default());
    let path = encoded.dir.path().join("oggoat.ogg");
    std::fs::write(&path, &ours).expect("the file");
    libraries_play(&tools, &path, &encoder_spans(&encoded), encoder);
    let probed = tools.probe(&path);
    assert_eq!(probed.complaints, "", "{encoder}");
    for (name, value) in fields {
      assert_eq!(probed.tag(name), Some(value), "{encoder}: {name}");
    }
    let read: Vec<(i64, i64, Option<&str>)> = probed
      .chapters()
      .iter()
      .map(|chapter| {
        // FFmpeg counts a chapter's times in milliseconds here.
        assert_eq!(chapter["time_base"], "1/1000", "{encoder}");
        (
          number(chapter.get("id")).expect("an id"),
          number(chapter.get("start")).expect("a start"),
          chapter["tags"]["title"].as_str(),
        )
      })
      .collect();
    assert_eq!(
      read,
      [
        (0, 0, Some("Ouverture")),
        (1, 1250, Some("第二章")),
        (2, 3_723_004, None),
      ],
      "{encoder}"
    );
    // The comment header itself, by the `ogg` crate: the vendor, then
    // every field and chapter in the order written.
    let streams = read_back(&ours);
    let header = &streams[0].packets[1].data;
    let text = String::from_utf8_lossy(header);
    let mut at = 0;
    for needle in [
      VENDOR,
      "TITLE=Les oiseaux — 鳥",
      "COMMENT=a value with = and\na second line",
      "CHAPTER000=00:00:00.000",
      "CHAPTER000NAME=Ouverture",
      "CHAPTER001=00:00:01.250",
      "CHAPTER001NAME=第二章",
      "CHAPTER002=01:02:03.004",
    ] {
      let found = text[at..]
        .find(needle)
        .unwrap_or_else(|| panic!("{encoder}: {needle}"));
      at += found + needle.len();
    }
    // Symphonia finds the same fields in the audio mappings.
    if encoded.streams[0].sample_rate.is_some() {
      let tracks = read_with_symphonia(&ours);
      for (name, value) in fields {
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

/// **A chapter field is refused where FFmpeg's reader would drop a
/// definition, and read as a field or a chapter where it keeps both; a
/// NUL is read as FFmpeg reads it**: a start field of a stated chapter at
/// another time — the review's case — is refused by name at open, nothing
/// written, and the file it would be, made by rewriting another chapter's
/// field, reads one chapter, the stated one. A start field of a value
/// `sscanf` does not read, and a title field before its chapter, are
/// fields to FFprobe, beside the stated chapter; a start field of the
/// stated time, and a chapter field of another number, are chapters. A
/// value that holds a NUL is written whole, which the `ogg` crate reads,
/// and FFprobe reads up to the NUL — of a field, and of a chapter's title
/// — and the report says so ([`Uncarried::CommentNul`]).
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_chapter_field_is_refused_where_ffmpeg_drops_one_and_a_nul_is_read_as_ffmpeg_reads_it() {
  let law =
    "a_chapter_field_is_refused_where_ffmpeg_drops_one_and_a_nul_is_read_as_ffmpeg_reads_it";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND], &["-c:a", "libopus"]);
  let chapters = [
    Chapter::new(1, 0).with_title("one"),
    Chapter::new(3, 2000).with_title("th\0ree"),
  ];
  let open = |fields: &[(&str, &str)]| {
    let comment = Comment::new().with_fields(fields).with_chapters(&chapters);
    mux_commented(&encoded, &[comment], Options::default(), true)
  };
  let path = encoded.dir.path().join("oggoat.ogg");
  // The review's case: a start of chapter 1 beside the stated one.
  for name in ["chapter001", "CHAPTER01", "Chapter 1"] {
    assert_eq!(
      open(&[("TITLE", "t"), (name, "00:00:10.000")]).map(|_| ()),
      Err(MuxOpenError::Comment {
        track: 0,
        refusal: CommentRefusal::ChapterConflict {
          number: 1,
          at: CommentAt::Field(1),
          kept: CommentAt::Chapter(0),
        }
      }),
      "{name}"
    );
  }
  // The file it would be: the field written of chapter 2, a chapter of
  // its own, and made chapter 1's. FFmpeg keeps the stated chapter, and
  // drops the field's start.
  let (apart, _) = open(&[("TITLE", "t"), ("chapter002", "00:00:10.000")]).expect("a table");
  std::fs::write(&path, &apart).expect("the file");
  assert_eq!(
    chapters_read(&tools.probe(&path)),
    [
      (2, 10_000, None),
      (1, 0, Some("one".into())),
      (3, 2000, Some("th".into()))
    ]
  );
  std::fs::write(&path, rewritten(&apart, b"chapter002", b"chapter001")).expect("the file");
  assert_eq!(
    chapters_read(&tools.probe(&path)),
    [(1, 0, Some("one".into())), (3, 2000, Some("th".into()))]
  );

  let fields = [
    ("TITLE", "a\0b"),
    ("CHAPTER002", "00:00:01.000"),
    ("CHAPTER002NAME", "two"),
    // The review's false collision: no start to `sscanf`.
    ("CHAPTER001", "not a timestamp"),
    // A title before its chapter is defined.
    ("CHAPTER001NAME", "00:00:10.000"),
    ("Chapter3Name", "a title before its chapter"),
    // The stated chapter's start, again.
    ("chapter003", "00:00:02.000"),
  ];
  let (ours, report) = open(&fields).expect("a table");
  assert_eq!(report.uncarried(), [Uncarried::CommentNul { track: 0 }]);
  std::fs::write(&path, &ours).expect("the file");
  libraries_play(&tools, &path, &encoder_spans(&encoded), "a NUL");
  let probed = tools.probe(&path);
  assert_eq!(probed.complaints, "");
  assert_eq!(
    tags_read(&tools, &path, 0),
    [
      ("TITLE", "a"),
      ("CHAPTER001", "not a timestamp"),
      ("CHAPTER001NAME", "00:00:10.000"),
      ("Chapter3Name", "a title before its chapter"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned())),
    "FFmpeg reads up to the NUL"
  );
  // FFmpeg lists the chapters in the order the comment defines them: the
  // caller's fields come before the chapters stated.
  assert_eq!(
    chapters_read(&probed),
    [
      (2, 1000, Some("two".into())),
      (3, 2000, Some("th".into())),
      (1, 0, Some("one".into())),
    ]
  );
  // Every byte is on the page.
  let streams = read_back(&ours);
  let header = &streams[0].packets[1].data;
  for needle in [
    &b"TITLE=a\0b"[..],
    b"CHAPTER003NAME=th\0ree",
    b"CHAPTER001=not a timestamp",
  ] {
    assert!(header.windows(needle.len()).any(|bytes| bytes == needle));
  }
}

/// **The chapters of every track read back as one table, or are refused
/// by name**: FFmpeg's reader keeps one chapter of a number for the whole
/// file, from the comments in the order of their header pages — a Theora
/// track's first, wherever it is in the table. Libopus's track first and
/// libtheora's after it, each with a chapter 1 of another start — the
/// review's case — are refused, the definition FFmpeg keeps named: the
/// Opus track's, read last. The file it would be, made by rewriting the
/// Theora track's chapter 2 as 1, reads that one chapter alone. A title
/// field of the Opus track titles the Theora track's chapter, and is
/// refused; read before the chapter, as a field of the Theora track, it
/// is a field, and taken. The same chapter in both reads once, as stated.
///
/// A chapter of no title states only its start (the review's cases,
/// `r5/evidence/c52`, both ways round): the Theora track's chapter 1 at
/// zero of no title, read first, and the Opus track's of the title "x"
/// are taken, and libavformat hands an application chapter 1 at zero,
/// titled "x" — as it does of the Theora track's start field in its
/// place. The other way round, the Theora track's titled and the Opus
/// track's of no title, or its start field, are refused: the later start
/// drops the title, as libavformat reads of the file they would be.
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
  let probe = |bytes: &[u8]| {
    std::fs::write(&path, bytes).expect("the file");
    let probed = tools.probe(&path);
    assert_eq!(probed.complaints, "");
    probed
  };
  let open = |opus: Comment<'_>, theora: Comment<'_>| {
    mux_commented(&encoded, &[opus, theora], Options::default(), true)
  };
  let chapters = |chapters| Comment::new().with_chapters(chapters);
  let fields = |fields| Comment::new().with_fields(fields);
  let first = [Chapter::new(1, 0).with_title("first")];
  let second = [Chapter::new(1, 5).with_title("second")];
  let other = [Chapter::new(2, 5).with_title("second")];
  let titled = |title: &str| Some(title.to_owned());

  assert_eq!(
    open(chapters(&first), chapters(&second)).map(|_| ()),
    Err(MuxOpenError::ChapterConflict {
      number: 1,
      track: 1,
      at: CommentAt::Chapter(0),
      kept_track: 0,
      kept: CommentAt::Chapter(0),
    })
  );
  let (apart, report) = open(chapters(&first), chapters(&other)).expect("a table");
  assert!(
    !report
      .uncarried()
      .iter()
      .any(|entry| matches!(entry, Uncarried::CommentField { .. }))
  );
  assert_eq!(
    chapters_read(&probe(&apart)),
    [(2, 5, titled("second")), (1, 0, titled("first"))]
  );
  let one = rewritten(&apart, b"CHAPTER002", b"CHAPTER001");
  assert_eq!(chapters_read(&probe(&one)), [(1, 0, titled("first"))]);

  // A title field of the track read later.
  let title = [("CHAPTER001NAME", "premier")];
  assert_eq!(
    open(fields(&title), chapters(&first)).map(|_| ()),
    Err(MuxOpenError::ChapterConflict {
      number: 1,
      track: 1,
      at: CommentAt::Chapter(0),
      kept_track: 0,
      kept: CommentAt::Field(0),
    })
  );
  let two = [("CHAPTER002NAME", "premier")];
  let (apart, _) = open(fields(&two), chapters(&first)).expect("a table");
  let probed = probe(&apart);
  assert_eq!(chapters_read(&probed), [(1, 0, titled("first"))]);
  assert_eq!(probed.tag("CHAPTER002NAME"), Some("premier"));
  let probed = probe(&rewritten(&apart, b"CHAPTER002NAME", b"CHAPTER001NAME"));
  assert_eq!(chapters_read(&probed), [(1, 0, titled("premier"))]);
  assert_eq!(probed.tag("CHAPTER001NAME"), None);
  // Read before the chapter, the field is the Theora track's own.
  let (ours, _) = open(chapters(&first), fields(&title)).expect("a table");
  let probed = probe(&ours);
  assert_eq!(chapters_read(&probed), [(1, 0, titled("first"))]);
  assert_eq!(probed.tag("CHAPTER001NAME"), Some("premier"));

  // The same chapter twice.
  let (ours, _) = open(chapters(&first), chapters(&first)).expect("a table");
  assert_eq!(chapters_read(&probe(&ours)), [(1, 0, titled("first"))]);
  libraries_play(&tools, &path, &encoder_spans(&encoded), "one chapter twice");

  // A chapter of no title, read first, and one of a title: taken, the
  // title read; and of a start field in its place, the same.
  let untitled = [Chapter::new(1, 0)];
  let x = [Chapter::new(1, 0).with_title("x")];
  let start = [("CHAPTER001", "00:00:00.000")];
  let avformat = |bytes: &[u8]| {
    probe(bytes);
    tools.avformat(&path).map(|read| {
      assert_eq!(read.refused, None);
      read.chapters_ms()
    })
  };
  for theora in [chapters(&untitled), fields(&start)] {
    let (ours, report) = open(chapters(&x), theora).expect("a table");
    assert!(
      !report
        .uncarried()
        .iter()
        .any(|entry| matches!(entry, Uncarried::CommentField { .. }))
    );
    if let Some(read) = avformat(&ours) {
      assert_eq!(read, [(1, 0, titled("x"))]);
    }
  }
  // The other way round: refused, the definition kept the later start.
  for (opus, kept) in [
    (chapters(&untitled), CommentAt::Chapter(0)),
    (fields(&start), CommentAt::Field(0)),
  ] {
    assert_eq!(
      open(opus, chapters(&x)).map(|_| ()),
      Err(MuxOpenError::ChapterConflict {
        number: 1,
        track: 1,
        at: CommentAt::Chapter(0),
        kept_track: 0,
        kept,
      })
    );
  }
  // The file it would be: the Opus track's chapter 2 of no title made 1.
  let two = [Chapter::new(2, 0)];
  let (apart, _) = open(chapters(&two), chapters(&x)).expect("a table");
  if let Some(read) = avformat(&apart) {
    assert_eq!(read, [(1, 0, titled("x")), (2, 0, None)]);
  }
  if let Some(read) = avformat(&rewritten(&apart, b"CHAPTER002", b"CHAPTER001")) {
    assert_eq!(read, [(1, 0, None)]);
  }
}

/// A FLAC picture block: its type, MIME type, description, width and
/// height — a depth of 24 bits, no palette — and data.
fn picture_block(
  kind: u32,
  mime: &str,
  description: &str,
  (width, height): (u32, u32),
  data: &[u8],
) -> Vec<u8> {
  sized_block(
    kind,
    mime.as_bytes(),
    description.as_bytes(),
    [width, height, 24, 0],
    data,
  )
}

/// The fields of a FLAC picture block, as written: its type, MIME type,
/// description, width, height, depth and count of colours, and data.
struct Stated {
  kind: u32,
  mime: Vec<u8>,
  description: Vec<u8>,
  size: [u32; 4],
  data: Vec<u8>,
}

impl Stated {
  fn of(block: &[u8]) -> Self {
    let word = |at: usize| u32::from_be_bytes(block[at..at + 4].try_into().expect("a word"));
    let mime = word(4) as usize;
    let description = word(8 + mime) as usize;
    let at = 12 + mime + description;
    let data = word(at + 16) as usize;
    Self {
      kind: word(0),
      mime: block[8..8 + mime].to_vec(),
      description: block[12 + mime..at].to_vec(),
      size: [word(at), word(at + 4), word(at + 8), word(at + 12)],
      data: block[at + 20..at + 20 + data].to_vec(),
    }
  }
}

/// An image of 16 by 8 pixels of FFmpeg's encoder `encoder`.
fn image(tools: &Tools, encoder: &str) -> Vec<u8> {
  let output = std::process::Command::new(&tools.ffmpeg)
    .args(["-v", "error", "-f", "lavfi", "-i", "color=c=red:size=16x8"])
    .args(["-frames:v", "1", "-c:v", encoder, "-f", "image2pipe", "-"])
    .output()
    .expect("ffmpeg runs");
  assert!(
    output.status.success() && !output.stdout.is_empty(),
    "{encoder}: {}",
    String::from_utf8_lossy(&output.stderr)
  );
  output.stdout
}

/// A PNG of 1 by 1 pixel, of grey and alpha: a depth of 16 to opusfile.
const PNG_1X1: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0DIHDR\0\0\0\x01\0\0\0\x01\x08\x04\0\0\0\xB5\x1C\x0C\x02\0\0\0\x0BIDAT\x78\xDA\x63\xFC\xFF\x1F\0\x03\x03\x02\0\xEF\xA3\x29\x89\0\0\0\0IEND\xAE\x42\x60\x82";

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

/// The picture types' names FFmpeg's reader hands out
/// (`ff_id3v2_picture_types`), of the few the laws state.
fn type_name(kind: u32) -> &'static str {
  match kind {
    1 => "32x32 pixels 'file icon'",
    3 => "Cover (front)",
    4 => "Cover (back)",
    18 => "Illustration",
    _ => "Other",
  }
}

/// A picture of FFmpeg's encoding: a BMP of two by two pixels.
fn bmp(tools: &Tools) -> Vec<u8> {
  let output = std::process::Command::new(&tools.ffmpeg)
    .args(["-v", "error", "-f", "lavfi", "-i", "color=c=red:size=2x2"])
    .args(["-frames:v", "1", "-c:v", "bmp", "-f", "image2pipe", "-"])
    .output()
    .expect("ffmpeg runs");
  assert!(output.status.success() && output.stdout.starts_with(b"BM"));
  output.stdout
}

/// **What FFmpeg's reader does not keep of a field is reported by its
/// place**, and the field is written whole: libopus's stream with a
/// comment of two fields of a name in two cases, an empty one, a value of
/// a `;`, two names FFmpeg makes one, a picture that is no base64 block,
/// a BMP cover of FFmpeg's, a picture of a type past 20, and an empty chapter title.
/// FFmpeg's reader hands over the two first as one joined with `;` — as
/// it does the field of the `;` — and the renamed two under one name;
/// passes the empty value over, and the empty title; drops the broken
/// picture, as opusfile does; and reads the last picture's type as
/// "Other", which opusfile reads as 21. The report names each
/// ([`Uncarried::CommentField`]), and nothing else. The cover
/// reads back whole, its type and description too. The control, a comment
/// of nothing FFmpeg drops, reports nothing, and reads field by field.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn what_ffmpegs_reader_does_not_keep_of_a_field_is_reported() {
  let law = "what_ffmpegs_reader_does_not_keep_of_a_field_is_reported";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND], &["-c:a", "libopus"]);
  let path = encoded.dir.path().join("oggoat.ogg");
  let bmp = bmp(&tools);
  let cover = base64(&picture_block(3, "image/bmp", "the cover", (2, 2), &bmp));
  let other = base64(&picture_block(21, "image/bmp", "", (2, 2), &bmp));
  let fields = [
    ("TITLE", "a"),
    ("title", "b"),
    ("EMPTY", ""),
    ("ARTIST", "a;b"),
    ("ALBUMARTIST", "x"),
    ("album_artist", "y"),
    ("METADATA_BLOCK_PICTURE", "invalid"),
    ("METADATA_BLOCK_PICTURE", cover.as_str()),
    ("metadata_block_picture", other.as_str()),
    ("DATE", "2026-12-11"),
    ("GENRE", "kept"),
  ];
  let chapters = [Chapter::new(0, 0).with_title("")];
  let comment = Comment::new().with_fields(&fields).with_chapters(&chapters);
  let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
  let lost = |at, loss| Uncarried::CommentField { track: 0, at, loss };
  let field = CommentAt::Field;
  assert_eq!(
    report.uncarried(),
    [
      lost(field(0), CommentLoss::Merged { with: 1 }),
      lost(field(1), CommentLoss::Merged { with: 0 }),
      lost(field(2), CommentLoss::Empty),
      lost(field(3), CommentLoss::Semicolon),
      lost(field(4), CommentLoss::Merged { with: 5 }),
      lost(field(5), CommentLoss::Merged { with: 4 }),
      lost(
        field(6),
        CommentLoss::Picture {
          reader: Reader::Ffmpeg
        }
      ),
      lost(
        field(6),
        CommentLoss::Picture {
          reader: Reader::Opusfile
        }
      ),
      lost(
        field(8),
        CommentLoss::Picture {
          reader: Reader::Ffmpeg
        }
      ),
      lost(CommentAt::Chapter(0), CommentLoss::Empty),
    ]
  );
  // Every field is on the page, whole, in its order.
  let streams = read_back(&ours);
  let header = &streams[0].packets[1].data;
  let mut at = 0;
  for (name, value) in fields {
    let needle = [name.as_bytes(), b"=", value.as_bytes()].concat();
    let found = header[at..]
      .windows(needle.len())
      .position(|bytes| bytes == needle)
      .unwrap_or_else(|| panic!("{name}={value}"));
    at += found + needle.len();
  }
  assert!(header.windows(15).any(|bytes| bytes == b"CHAPTER000NAME="));
  std::fs::write(&path, &ours).expect("the file");
  libraries_play(&tools, &path, &encoder_spans(&encoded), "fields lost");
  // What FFmpeg's reader hands over of them.
  let pairs = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
    pairs
      .iter()
      .map(|&(name, value)| (name.to_owned(), value.to_owned()))
      .collect()
  };
  assert_eq!(
    tags_read(&tools, &path, 0),
    pairs(&[
      ("title", "a;b"),
      ("ARTIST", "a;b"),
      ("album_artist", "x"),
      ("album_artist", "y"),
      ("DATE", "2026-12-11"),
      ("GENRE", "kept"),
    ])
  );
  let probed = tools.probe(&path);
  assert!(
    probed
      .complaints
      .contains("Attached picture metadata block too short")
      && probed.complaints.contains("Invalid picture type: 21"),
    "{}",
    probed.complaints
  );
  assert_eq!(chapters_read(&probed), [(0, 0, None)]);
  let pictures: Vec<_> = probed.streams()[1..]
    .iter()
    .map(|stream| {
      assert_eq!(stream["disposition"]["attached_pic"], 1);
      (
        stream["codec_name"].as_str(),
        number(stream.get("width")),
        number(stream.get("height")),
        stream["tags"]["comment"].as_str(),
        stream["tags"]["title"].as_str(),
      )
    })
    .collect();
  assert_eq!(
    pictures,
    [
      (
        Some("bmp"),
        Some(2),
        Some(2),
        Some("Cover (front)"),
        Some("the cover")
      ),
      (Some("bmp"), Some(2), Some(2), Some("Other"), None),
    ]
  );
  assert_eq!(probed.packets_of(1)[0].data, bmp);

  // The control: nothing FFmpeg's reader drops.
  let fields = [
    ("TITLE", "t"),
    ("ARTIST", "a"),
    ("ALBUMARTIST", "b"),
    ("METADATA_BLOCK_PICTURE", cover.as_str()),
    ("DESCRIPTION", "d"),
  ];
  let chapters = [Chapter::new(0, 0).with_title("zero")];
  let comment = Comment::new().with_fields(&fields).with_chapters(&chapters);
  let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
  assert_eq!(report.uncarried(), []);
  std::fs::write(&path, &ours).expect("the file");
  assert_eq!(
    tags_read(&tools, &path, 0),
    pairs(&[
      ("TITLE", "t"),
      ("ARTIST", "a"),
      ("album_artist", "b"),
      ("comment", "d"),
    ])
  );
  let probed = tools.probe(&path);
  assert_eq!(probed.complaints, "");
  assert_eq!(chapters_read(&probed), [(0, 0, Some("zero".into()))]);
  assert_eq!(probed.streams().len(), 2);
  assert_eq!(probed.packets_of(1)[0].data, bmp);
}

/// **A picture FFmpeg's reader reads as its block states is not
/// reported, and one it drops is, by its place**: libopus's stream with a
/// BMP cover of FFmpeg's in the review's three forms that libavformat
/// reads whole — base64 with letters after its padding, base64 with a `=`
/// and more after its padding, and a block of five bytes after its data —
/// and two controls it drops: the cover's base64 broken by a line's end,
/// which `av_base64_decode` refuses, and a block whose data runs a byte
/// past it. The report names the two controls as FFmpeg's
/// ([`CommentLoss::Picture`]). libavformat hands an application three
/// attached pictures, each the BMP, of its type and its description, and
/// nothing of the controls. opusfile, whose stream this is, refuses the
/// two first forms — of a length no multiple of four — and both
/// controls, and reads the block of five bytes more: the report names
/// what it refuses as opusfile's.
///
/// Before this law the three forms were reported, though FFmpeg's reader
/// reads each as its block states it.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_picture_ffmpeg_reads_as_its_block_states_is_not_reported() {
  let law = "a_picture_ffmpeg_reads_as_its_block_states_is_not_reported";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND], &["-c:a", "libopus"]);
  let path = encoded.dir.path().join("oggoat.ogg");
  let bmp = bmp(&tools);
  // A description that leaves the block a byte past a group of three, so
  // that its base64 ends in padding.
  let mut description = String::from("the cover");
  let block = loop {
    let block = picture_block(3, "image/bmp", &description, (2, 2), &bmp);
    if block.len() % 3 == 1 {
      break block;
    }
    description.push('.');
  };
  let cover = base64(&block);
  assert!(cover.ends_with("=="));
  let half = cover.len() / 2;
  let mut past = block.clone();
  let data = block.len() - bmp.len() - 4;
  past[data..data + 4].copy_from_slice(&(bmp.len() as u32 + 1).to_be_bytes());
  let forms = [
    format!("{cover}xyz"),
    format!("{cover}=garbage"),
    base64(&[&block[..], b"trail"].concat()),
    format!("{}\n{}", &cover[..half], &cover[half..]),
    base64(&past),
  ];
  let fields: Vec<(&str, &str)> = forms
    .iter()
    .map(|form| ("METADATA_BLOCK_PICTURE", form.as_str()))
    .collect();
  let comment = Comment::new().with_fields(&fields);
  let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
  let lost = |at, reader| Uncarried::CommentField {
    track: 0,
    at: CommentAt::Field(at),
    loss: CommentLoss::Picture { reader },
  };
  let (ffmpeg, opusfile) = (Reader::Ffmpeg, Reader::Opusfile);
  assert_eq!(
    report.uncarried(),
    [
      lost(0, opusfile),
      lost(1, opusfile),
      lost(3, ffmpeg),
      lost(3, opusfile),
      lost(4, ffmpeg),
      lost(4, opusfile),
    ]
  );
  std::fs::write(&path, &ours).expect("the file");
  libraries_play(&tools, &path, &encoder_spans(&encoded), "pictures");
  if let Some(read) = tools.opusfile_pictures(&path) {
    let read = read.expect("opusfile opens the file");
    assert!(
      matches!(
        read[..],
        [
          OpusPicture::Refused(-132),
          OpusPicture::Refused(-132),
          OpusPicture::Read { .. },
          OpusPicture::Refused(-132),
          OpusPicture::Refused(-132)
        ]
      ),
      "{read:?}"
    );
    let OpusPicture::Read { data, size, .. } = &read[2] else {
      unreachable!()
    };
    assert_eq!((data, *size), (&bmp, [2, 2, 24, 0]));
  }
  let Some(read) = tools.avformat(&path) else {
    return;
  };
  assert_eq!(read.refused, None);
  assert_eq!(read.streams.len(), 4);
  assert_eq!(read.streams[0].codec, "opus");
  for stream in &read.streams[1..] {
    assert_eq!(stream.codec, "bmp");
    assert_eq!((stream.width, stream.height), (2, 2));
    assert_eq!(stream.picture.as_deref(), Some(&bmp[..]));
    assert_eq!(stream.tag("comment"), Some("Cover (front)"));
    assert_eq!(stream.tag("title"), Some(description.as_str()));
  }
}

/// **What opusfile hands out of a picture other than its block states is
/// reported by opusfile's name, apart from FFmpeg's**: libopus's stream
/// with the review's table of an Opus track's pictures (REVIEW-6, 55) — a
/// PNG of 1 by 1 of a padded value, the value with `xyz` after its
/// padding, with `=garbage` after it, five bytes after the data, the value
/// unpadded, a NUL and `xyz` after the padding, a JPEG of FFmpeg's of 16
/// by 8 stated so, stated 0 by 0, stated 640 by 480, the PNG stated 0 by 0
/// of a depth, a file's icon of the PNG, the PNG of `image/webp` — and
/// controls opusfile reads as stated: the PNG of its depth, an icon of a
/// PNG of 32 by 32, and a GIF and a JPEG of FFmpeg's made blocks of their
/// own ([`Picture::from_image`]); and a value of whole groups and a
/// character after them, which FFmpeg's reader reads and opusfile refuses
/// for its length. And the review's (REVIEW-7, 62): the value of whole
/// groups and `A===`, which FFmpeg's reader reads whole and opusfile
/// refuses for its padding, and the JPEG of `image/` and of `IMAGE/`
/// stated 640 by 480, whose image opusfile reads as of no MIME type —
/// with the JPEG of `image/` stated as it is. opusfile
/// (`opus_picture_tag_parse`) refuses what the review has it refuse, and
/// hands out each other picture's width, height, depth and colours, of
/// the image where it reads them. The report names opusfile's
/// [`CommentLoss::Picture`] where it refuses a picture or reads other than
/// the block, its [`CommentLoss::PictureDimensions`] where it hands out
/// another size, and FFmpeg's: its [`CommentLoss::Picture`] of each
/// picture libavformat drops — the three of a MIME type it does not know
/// — and where libavformat, after `avformat_find_stream_info`, hands out
/// another width or height — and of the PNG stated 0 by 0, which this
/// build hands out so, and a build of a PNG decoder would not
/// ([`oggoat::picture`]). Nothing else is reported.
///
/// Before this law the writer reported none of the pictures opusfile
/// refuses, nor any size a reader hands out; before REVIEW-7's rows a
/// writer that did not have opusfile read `image/` as no MIME type, or
/// that took three `=` after a character for padding opusfile reads,
/// passed it.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn what_opusfile_hands_out_of_a_picture_is_reported_by_name() {
  let law = "what_opusfile_hands_out_of_a_picture_is_reported_by_name";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "mjpeg", "gif"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND], &["-c:a", "libopus"]);
  let path = encoded.dir.path().join("oggoat.ogg");
  let jpeg = image(&tools, "mjpeg");
  let gif = image(&tools, "gif");
  // A global palette of 256 colours.
  assert_eq!(gif[10] & 0x87, 0x87);
  let icon = png(32, 32);
  let png_block = |size| sized_block(3, b"image/png", b"cover", size, PNG_1X1);
  let jpeg_block = |size| sized_block(3, b"image/jpeg", b"cover", size, &jpeg);
  // A block whose base64 ends in `==`, as the review made it.
  let mut description = b"cove".to_vec();
  let padded = loop {
    let block = sized_block(3, b"image/png", &description, [1, 1, 24, 0], PNG_1X1);
    if block.len() % 3 == 1 {
      break block;
    }
    description.push(b'.');
  };
  let text = base64(&padded);
  assert!(text.ends_with("=="));
  let whole = |block: Vec<u8>| {
    let value = base64(&block);
    (block, value)
  };
  let mut rows = vec![
    whole(png_block([1, 1, 24, 0])),
    (padded.clone(), format!("{text}xyz")),
    (padded.clone(), format!("{text}=garbage")),
    (
      png_block([1, 1, 24, 0]),
      base64(&[&png_block([1, 1, 24, 0])[..], b"trail"].concat()),
    ),
    (padded.clone(), text.trim_end_matches('=').to_owned()),
    (padded.clone(), format!("{text}\0xyz")),
    whole(jpeg_block([16, 8, 24, 0])),
    whole(jpeg_block([0, 0, 0, 0])),
    whole(jpeg_block([640, 480, 24, 0])),
    whole(png_block([0, 0, 24, 0])),
    whole(sized_block(
      1,
      b"image/png",
      b"cover",
      [1, 1, 24, 0],
      PNG_1X1,
    )),
    whole(sized_block(
      3,
      b"image/webp",
      b"cover",
      [1, 1, 24, 0],
      PNG_1X1,
    )),
    // The controls.
    whole(png_block([1, 1, 16, 0])),
    whole(sized_block(1, b"image/png", b"", [32, 32, 32, 0], &icon)),
  ];
  for data in [&gif, &jpeg] {
    let picture = Picture::from_image(3, "made", data).expect("a picture");
    let mut value = vec![0; picture.encoded_len()];
    let value = picture.encode_into(&mut value).expect("a value").to_owned();
    let size = [
      picture.width(),
      picture.height(),
      picture.depth(),
      picture.colours(),
    ];
    let block = sized_block(3, picture.mime().as_bytes(), b"made", size, data);
    assert_eq!(value, base64(&block));
    rows.push((block, value));
  }
  // A value of whole groups and a character after them: FFmpeg's reader
  // makes no byte of the character, and opusfile refuses a length that is
  // no multiple of four.
  let mut description = b"cover".to_vec();
  let grouped = loop {
    let block = sized_block(3, b"image/png", &description, [1, 1, 16, 0], PNG_1X1);
    if block.len().is_multiple_of(3) {
      break block;
    }
    description.push(b'.');
  };
  let value = format!("{}A", base64(&grouped));
  rows.push((grouped.clone(), value));
  // And the character padded: opusfile refuses three `=`.
  let value = format!("{}A===", base64(&grouped));
  rows.push((grouped, value));
  // A JPEG of `image/` or of `IMAGE/`: a MIME type FFmpeg's reader does
  // not know, and opusfile reads as none, of the image's own size.
  for (mime, size) in [
    (&b"image/"[..], [640, 480, 24, 0]),
    (b"IMAGE/", [640, 480, 24, 0]),
    // The control: stated as it is.
    (b"image/", [16, 8, 24, 0]),
  ] {
    rows.push(whole(sized_block(3, mime, b"cover", size, &jpeg)));
  }
  let fields: Vec<(&str, &str)> = rows
    .iter()
    .map(|(_, value)| (FIELD, value.as_str()))
    .collect();
  let comment = Comment::new().with_fields(&fields);
  let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
  let (ffmpeg, opusfile) = (Reader::Ffmpeg, Reader::Opusfile);
  let refused = |reader| CommentLoss::Picture { reader };
  let resized = |reader| CommentLoss::PictureDimensions { reader };
  let told: [&[CommentLoss]; 21] = [
    &[resized(opusfile)],
    &[refused(opusfile)],
    &[refused(opusfile)],
    &[resized(opusfile)],
    &[refused(opusfile)],
    &[resized(opusfile)],
    &[],
    &[resized(ffmpeg), resized(opusfile)],
    &[resized(ffmpeg), resized(opusfile)],
    &[resized(ffmpeg), refused(opusfile)],
    &[refused(opusfile)],
    &[],
    &[],
    &[],
    &[],
    &[],
    &[refused(opusfile)],
    &[refused(opusfile)],
    &[refused(ffmpeg), resized(opusfile)],
    &[refused(ffmpeg), resized(opusfile)],
    &[refused(ffmpeg)],
  ];
  let mut expected = vec![Uncarried::CommentNul { track: 0 }];
  for (at, losses) in told.iter().enumerate() {
    expected.extend(losses.iter().map(|&loss| Uncarried::CommentField {
      track: 0,
      at: CommentAt::Field(at),
      loss,
    }));
  }
  assert_eq!(report.uncarried(), expected);
  let reported = |at: usize, loss: CommentLoss| told[at].contains(&loss);
  std::fs::write(&path, &ours).expect("the file");
  libraries_play(&tools, &path, &encoder_spans(&encoded), "pictures");
  if let Some(read) = tools.opusfile_pictures(&path) {
    let read = read.expect("opusfile opens the file");
    let handed: Vec<Option<[u32; 4]>> = read
      .iter()
      .map(|picture| match picture {
        OpusPicture::Refused(error) => {
          assert_eq!(*error, -132);
          None
        }
        OpusPicture::Read { size, .. } => Some(*size),
      })
      .collect();
    let (png, jpeg) = (Some([1, 1, 16, 0]), Some([16, 8, 24, 0]));
    assert_eq!(
      handed,
      [
        png,
        None,
        None,
        png,
        None,
        png,
        jpeg,
        jpeg,
        jpeg,
        None,
        None,
        Some([1, 1, 24, 0]),
        png,
        Some([32, 32, 32, 0]),
        Some([16, 8, 24, 256]),
        jpeg,
        None,
        None,
        jpeg,
        jpeg,
        jpeg,
      ]
    );
    // Each entry of opusfile's, as opusfile hands the picture out.
    for (at, ((block, _), picture)) in rows.iter().zip(&read).enumerate() {
      let stated = Stated::of(block);
      match picture {
        OpusPicture::Refused(_) => {
          assert!(reported(at, refused(opusfile)), "{at}");
          assert!(!reported(at, resized(opusfile)), "{at}");
        }
        OpusPicture::Read {
          kind,
          mime,
          description,
          size,
          data,
          ..
        } => {
          let whole = *kind == i64::from(stated.kind)
            && *mime == stated.mime
            && *description == stated.description
            && *data == stated.data;
          assert_eq!(reported(at, refused(opusfile)), !whole, "{at}");
          assert_eq!(
            reported(at, resized(opusfile)),
            *size != stated.size,
            "{at}"
          );
        }
      }
    }
  }
  if let Some(read) = tools.avformat(&path) {
    assert_eq!(read.refused, None);
    // A stream of each picture but those reported FFmpeg's reader drops.
    let kept: Vec<usize> = (0..rows.len())
      .filter(|&at| !reported(at, refused(ffmpeg)))
      .collect();
    assert_eq!(kept.len(), rows.len() - 3);
    assert_eq!(read.streams.len(), 1 + kept.len());
    let sizes: Vec<(i64, i64)> = read.streams[1..]
      .iter()
      .map(|stream| (stream.width, stream.height))
      .collect();
    let (png, jpeg) = ((1, 1), (16, 8));
    assert_eq!(
      sizes,
      [
        png,
        png,
        png,
        png,
        png,
        png,
        jpeg,
        jpeg,
        (16, 16),
        (0, 0),
        png,
        png,
        png,
        (32, 32),
        (16, 8),
        jpeg,
        png,
        png,
      ]
    );
    // Each entry of FFmpeg's, as libavformat hands the picture out.
    for (&at, stream) in kept.iter().zip(&read.streams[1..]) {
      let stated = Stated::of(&rows[at].0);
      assert_eq!(stream.picture.as_deref(), Some(&stated.data[..]), "{at}");
      assert_eq!(stream.tag("comment"), Some(type_name(stated.kind)), "{at}");
      assert_eq!(
        stream.tag("title").map(str::as_bytes),
        (!stated.description.is_empty()).then_some(&stated.description[..]),
        "{at}"
      );
      let block_size = (i64::from(stated.size[0]), i64::from(stated.size[1]));
      if !reported(at, resized(ffmpeg)) {
        assert_eq!((stream.width, stream.height), block_size, "{at}");
      } else if (stream.width, stream.height) == block_size {
        // Reported of what another build hands out otherwise.
        assert_eq!(at, 9, "the PNG stated 0 by 0 alone");
      }
    }
  }
}

/// **The width and the height a reader hands out of a picture are
/// reported where they may be other than its block's, by the reader's
/// name, and a block of its image's own size is not**: libopus's stream
/// with the review's pictures (REVIEW-6, 56: `dims.py`, `dims2.py`) — a
/// JPEG, a GIF, a BMP and a TIFF of FFmpeg's, of 16 by 8, each stated 16
/// by 8, 0 by 0, 640 by 480, 0 by 8 and 1 by 1; a PNG of 1 by 1, twelve
/// bytes of `image/jpeg` that are no image, and a byte of `image/gif`,
/// each stated of ten sizes from 1 by 1 to 2³² − 1 each way; and the
/// review's BMP whose header states 2147483520 by 1073741696, a size whose
/// rows at 8 bytes a pixel overflow 64 bits to 0 (REVIEW-7, 62), stated so
/// and 16 by 8, which this build's decoder refuses and libavformat hands
/// out as 0 by 0. libavformat,
/// after `avformat_find_stream_info`, hands out the block's size of each
/// that is not reported. The report names FFmpeg's
/// ([`CommentLoss::PictureDimensions`]) of every block that does not state
/// its image's own size, as the image's header does: where this build
/// hands out the block's all the same — of a GIF, of a PNG, which it has
/// no decoder of, and of data that is no image, which it cannot tell the
/// size of — the case is listed here; the twelve bytes stated 1 by 1,
/// handed out 1 by 1, are one. opusfile's entries are as opusfile hands
/// each picture out: its refusal ([`CommentLoss::Picture`]), and another
/// width, height, depth or count of colours.
///
/// Before this law no size a reader hands out was reported, and the
/// module said FFmpeg's reader kept the block's.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn the_size_a_reader_hands_out_of_a_picture_is_reported_where_it_is_not_the_blocks() {
  let law = "the_size_a_reader_hands_out_of_a_picture_is_reported_where_it_is_not_the_blocks";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "mjpeg", "gif", "bmp", "tiff"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND], &["-c:a", "libopus"]);
  let path = encoded.dir.path().join("oggoat.ogg");
  let few: &[(u32, u32)] = &[(16, 8), (0, 0), (640, 480), (0, 8), (1, 1)];
  let many: &[(u32, u32)] = &[
    (1, 1),
    (0, 0),
    (640, 480),
    (0, 1),
    (1, 0),
    (46_340, 46_340),
    (16_384, 16_384),
    (i32::MAX as u32, 1),
    (1 << 31, 1),
    (u32::MAX, u32::MAX),
  ];
  let huge = (2_147_483_520, 1_073_741_696);
  let too_large: &[(u32, u32)] = &[huge, (16, 8)];
  // A header of 54 bytes, 24 bits a pixel, and 64 bytes of pixels.
  let large_bmp = [
    &b"BM"[..],
    &(54_u32 + 64).to_le_bytes(),
    &[0; 4],
    &54_u32.to_le_bytes(),
    &40_u32.to_le_bytes(),
    &u32::to_le_bytes(huge.0),
    &u32::to_le_bytes(huge.1),
    &1_u16.to_le_bytes(),
    &24_u16.to_le_bytes(),
    &[0; 24],
    &[0; 64],
  ]
  .concat();
  let images = [
    (
      "a JPEG",
      "image/jpeg",
      image(&tools, "mjpeg"),
      Some((16, 8)),
      few,
    ),
    (
      "a GIF",
      "image/gif",
      image(&tools, "gif"),
      Some((16, 8)),
      few,
    ),
    (
      "a BMP",
      "image/bmp",
      image(&tools, "bmp"),
      Some((16, 8)),
      few,
    ),
    (
      "a TIFF",
      "image/tiff",
      image(&tools, "tiff"),
      Some((16, 8)),
      few,
    ),
    ("a PNG", "image/png", PNG_1X1.to_vec(), Some((1, 1)), many),
    (
      "twelve bytes",
      "image/jpeg",
      b"\xFF\xD8\xFF\xE0jpegdata".to_vec(),
      None,
      many,
    ),
    ("a byte", "image/gif", b"x".to_vec(), None, many),
    ("a BMP too large", "image/bmp", large_bmp, None, too_large),
  ];
  // Reported, and handed out as stated by this build: a GIF's size is the
  // block's where it takes it, a PNG's in a build of no PNG decoder, and
  // data that is no image has none of its own.
  let as_stated: [(&str, &[(u32, u32)]); 4] = [
    ("a GIF", &[(640, 480), (1, 1)]),
    (
      "a PNG",
      &[
        (0, 0),
        (640, 480),
        (0, 1),
        (1, 0),
        (46_340, 46_340),
        (16_384, 16_384),
        (i32::MAX as u32, 1),
      ],
    ),
    ("twelve bytes", &[(1, 1), (0, 0), (640, 480)]),
    ("a byte", &[(1, 1), (0, 0), (640, 480)]),
  ];
  for (name, mime, data, own, sizes) in &images {
    let values: Vec<String> = sizes
      .iter()
      .map(|&size| base64(&picture_block(3, mime, "", size, data)))
      .collect();
    let fields: Vec<(&str, &str)> = values.iter().map(|value| (FIELD, value.as_str())).collect();
    let comment = Comment::new().with_fields(&fields);
    let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
    let of = |reader: Reader| -> Vec<(usize, CommentLoss)> {
      report
        .uncarried()
        .iter()
        .filter_map(|entry| match *entry {
          Uncarried::CommentField {
            track: 0,
            at: CommentAt::Field(at),
            loss:
              loss @ (CommentLoss::Picture { reader: by }
              | CommentLoss::PictureDimensions { reader: by }),
          } if by == reader => Some((at, loss)),
          _ => None,
        })
        .collect()
    };
    let ffmpeg: Vec<(usize, CommentLoss)> = (0..sizes.len())
      .filter(|&at| Some(sizes[at]) != *own)
      .map(|at| {
        let loss = CommentLoss::PictureDimensions {
          reader: Reader::Ffmpeg,
        };
        (at, loss)
      })
      .collect();
    assert_eq!(of(Reader::Ffmpeg), ffmpeg, "{name}");
    assert_eq!(
      report.uncarried().len(),
      ffmpeg.len() + of(Reader::Opusfile).len(),
      "{name}"
    );
    std::fs::write(&path, &ours).expect("the file");
    libraries_play(&tools, &path, &encoder_spans(&encoded), name);
    if let Some(read) = tools.opusfile_pictures(&path) {
      let read = read.expect("opusfile opens the file");
      let mut opusfile = Vec::new();
      for (at, (&(width, height), picture)) in sizes.iter().zip(&read).enumerate() {
        match picture {
          OpusPicture::Refused(_) => opusfile.push((
            at,
            CommentLoss::Picture {
              reader: Reader::Opusfile,
            },
          )),
          OpusPicture::Read {
            kind,
            mime: read_mime,
            description,
            size,
            data: read_data,
            ..
          } => {
            assert_eq!(
              (*kind, &read_mime[..], &description[..], read_data),
              (3, mime.as_bytes(), &b""[..], data),
              "{name}"
            );
            if *size != [width, height, 24, 0] {
              opusfile.push((
                at,
                CommentLoss::PictureDimensions {
                  reader: Reader::Opusfile,
                },
              ));
            }
          }
        }
      }
      assert_eq!(of(Reader::Opusfile), opusfile, "{name}");
    }
    if let Some(read) = tools.avformat(&path) {
      assert_eq!(read.refused, None, "{name}");
      assert_eq!(read.streams.len(), 1 + sizes.len(), "{name}");
      let mut kept = Vec::new();
      for (&size, stream) in sizes.iter().zip(&read.streams[1..]) {
        assert_eq!(stream.picture.as_deref(), Some(&data[..]), "{name}");
        let stated = (i64::from(size.0), i64::from(size.1));
        if Some(size) == *own {
          assert_eq!((stream.width, stream.height), stated, "{name} {size:?}");
        } else if (stream.width, stream.height) == stated {
          kept.push(size);
        }
      }
      let listed = as_stated
        .iter()
        .find(|(listed, _)| listed == name)
        .map_or(&[][..], |(_, sizes)| sizes);
      assert_eq!(kept, listed, "{name}");
    }
  }
}

/// **A picture made of an image's bytes reads in every reader as its
/// block states, and nothing of it is reported**: a JPEG, a GIF, a BMP and
/// a TIFF of FFmpeg's, of 16 by 8, a PNG of 1 by 1 and an icon of a PNG
/// of 32 by 32, each made a block of its own size, depth and colours
/// ([`Picture::from_image`]) — what a caller of nothing but the image's
/// bytes writes — on libopus's stream. The report is empty. libavformat,
/// after `avformat_find_stream_info`, hands out each picture's data,
/// type, description, width and height as the block states them;
/// opusfile, each one's type, MIME type, description, width, height,
/// depth, colours and data.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_picture_made_of_an_images_bytes_reads_as_its_block_states() {
  let law = "a_picture_made_of_an_images_bytes_reads_as_its_block_states";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus", "mjpeg", "gif", "bmp", "tiff"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND], &["-c:a", "libopus"]);
  let path = encoded.dir.path().join("oggoat.ogg");
  let images = [
    (
      3,
      "the cover",
      image(&tools, "mjpeg"),
      "image/jpeg",
      [16, 8, 24, 0],
    ),
    (
      4,
      "the back",
      image(&tools, "gif"),
      "image/gif",
      [16, 8, 24, 256],
    ),
    (0, "", image(&tools, "bmp"), "image/bmp", [16, 8, 24, 0]),
    (
      18,
      "a drawing",
      image(&tools, "tiff"),
      "image/tiff",
      [16, 8, 24, 0],
    ),
    (3, "", PNG_1X1.to_vec(), "image/png", [1, 1, 16, 0]),
    (1, "an icon", png(32, 32), "image/png", [32, 32, 32, 0]),
  ];
  let pictures: Vec<Picture<'_>> = images
    .iter()
    .map(|(kind, description, data, _, _)| {
      Picture::from_image(*kind, description, data).expect("a picture")
    })
    .collect();
  for (picture, (_, _, _, mime, size)) in pictures.iter().zip(&images) {
    assert_eq!(picture.mime(), *mime);
    let made = [
      picture.width(),
      picture.height(),
      picture.depth(),
      picture.colours(),
    ];
    assert_eq!(made, *size, "{mime}");
  }
  let values: Vec<String> = pictures
    .iter()
    .map(|picture| {
      let mut value = vec![0; picture.encoded_len()];
      picture.encode_into(&mut value).expect("a value").to_owned()
    })
    .collect();
  let fields: Vec<(&str, &str)> = values.iter().map(|value| (FIELD, value.as_str())).collect();
  let comment = Comment::new().with_fields(&fields);
  let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
  assert_eq!(report.uncarried(), []);
  std::fs::write(&path, &ours).expect("the file");
  libraries_play(&tools, &path, &encoder_spans(&encoded), "pictures made");
  if let Some(read) = tools.avformat(&path) {
    let AvRead {
      refused, streams, ..
    } = read;
    assert_eq!(refused, None);
    assert_eq!(streams.len(), 1 + images.len());
    for ((kind, description, data, mime, [width, height, ..]), stream) in
      images.iter().zip(&streams[1..])
    {
      assert_eq!(stream.picture.as_deref(), Some(&data[..]), "{mime}");
      assert_eq!(stream.tag("comment"), Some(type_name(*kind)), "{mime}");
      assert_eq!(
        stream.tag("title"),
        (!description.is_empty()).then_some(*description)
      );
      assert_eq!(
        (stream.width, stream.height),
        (i64::from(*width), i64::from(*height)),
        "{mime}"
      );
    }
  }
  if let Some(read) = tools.opusfile_pictures(&path) {
    let read = read.expect("opusfile opens the file");
    assert_eq!(read.len(), images.len());
    for ((kind, description, data, mime, size), picture) in images.iter().zip(&read) {
      let OpusPicture::Read {
        kind: read_kind,
        mime: read_mime,
        description: read_description,
        size: read_size,
        data: read_data,
        ..
      } = picture
      else {
        panic!("{mime}: {picture:?}");
      };
      assert_eq!(*read_kind, i64::from(*kind));
      assert_eq!(read_mime, mime.as_bytes());
      assert_eq!(read_description, description.as_bytes());
      assert_eq!(read_size, size, "{mime}");
      assert_eq!(read_data, data, "{mime}");
    }
  }
}

/// **A name FFmpeg's reader renames is reported where it meets another,
/// and a chapter's name of eleven bytes is a field**: libopus's stream
/// with each of the five names the reader renames
/// (`ff_vorbiscomment_metadata_conv`) beside a field of the name it
/// renames it to — `ALBUMARTIST` and `album_artist`, `TRACKNUMBER` and
/// `track`, `DISCNUMBER` and `disc`, `DISCSUBTITLE` and `disc_subtitle`,
/// `DESCRIPTION` and `comment` — each pair reported merged, both ways
/// ([`CommentLoss::Merged`]); and `CHAPTER0010`, of eleven bytes, beside
/// the stream's chapter 1 at zero: `ogm_chapter` takes a name of ten
/// bytes at most for a start, and one that ends in `NAME` for a title, so
/// it is a field, taken, and nothing is reported of it. libavformat hands
/// an application each pair's values under the one name, the field under
/// its own, and chapter 1 at zero. The control, each renamed name alone,
/// is not reported: libavformat hands its value whole, under the name it
/// gives it.
///
/// Before this law a writer that missed `DISCSUBTITLE`'s pair, and one
/// that took `CHAPTER0010` for chapter 1's start, passed every law.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_name_ffmpeg_renames_is_reported_where_it_meets_another() {
  let law = "a_name_ffmpeg_renames_is_reported_where_it_meets_another";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libopus"]) {
    return;
  }
  let encoded = tools.encode(&[SOUND], &["-c:a", "libopus"]);
  let path = encoded.dir.path().join("oggoat.ogg");
  let renamed = [
    ("ALBUMARTIST", "album_artist"),
    ("TRACKNUMBER", "track"),
    ("DISCNUMBER", "disc"),
    ("DISCSUBTITLE", "disc_subtitle"),
    ("DESCRIPTION", "comment"),
  ];
  let values: Vec<[String; 2]> = (0..renamed.len())
    .map(|nth| [format!("native {nth}"), format!("generic {nth}")])
    .collect();
  let mut fields: Vec<(&str, &str)> = renamed
    .iter()
    .zip(&values)
    .flat_map(|(&(native, generic), [one, other])| {
      [(native, one.as_str()), (generic, other.as_str())]
    })
    .collect();
  fields.push(("CHAPTER0010", "00:00:05.000"));
  let chapters = [Chapter::new(1, 0)];
  let comment = Comment::new().with_fields(&fields).with_chapters(&chapters);
  let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
  let merged = |at, with| Uncarried::CommentField {
    track: 0,
    at: CommentAt::Field(at),
    loss: CommentLoss::Merged { with },
  };
  let told: Vec<Uncarried> = (0..renamed.len())
    .flat_map(|nth| [merged(2 * nth, 2 * nth + 1), merged(2 * nth + 1, 2 * nth)])
    .collect();
  assert_eq!(report.uncarried(), told);
  std::fs::write(&path, &ours).expect("the file");
  libraries_play(&tools, &path, &encoder_spans(&encoded), "renamed");
  let owned = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
    pairs
      .iter()
      .map(|&(name, value)| (name.to_owned(), value.to_owned()))
      .collect()
  };
  if let Some(read) = tools.avformat(&path) {
    assert_eq!(read.refused, None);
    let mut handed: Vec<(&str, &str)> = renamed
      .iter()
      .zip(&values)
      .flat_map(|(&(_, generic), [one, other])| {
        [(generic, one.as_str()), (generic, other.as_str())]
      })
      .collect();
    handed.push(("CHAPTER0010", "00:00:05.000"));
    assert_eq!(read.streams[0].tags, owned(&handed));
    assert_eq!(read.chapters_ms(), [(1, 0, None)]);
  }

  // Each alone: kept, under the reader's name.
  let alone: Vec<(&str, &str)> = renamed
    .iter()
    .zip(&values)
    .map(|(&(native, _), [one, _])| (native, one.as_str()))
    .collect();
  let comment = Comment::new().with_fields(&alone);
  let (ours, report) = mux_reported(&encoded, comment, Options::default(), true);
  assert_eq!(report.uncarried(), []);
  std::fs::write(&path, &ours).expect("the file");
  if let Some(read) = tools.avformat(&path) {
    let handed: Vec<(&str, &str)> = renamed
      .iter()
      .zip(&values)
      .map(|(&(_, generic), [one, _])| (generic, one.as_str()))
      .collect();
    assert_eq!(read.streams[0].tags, owned(&handed));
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
/// `oggparsevorbis.c`), as it does FFmpeg's own file of the packets. Here a Vorbis stream's first page of
/// packets is not its last, and the packet cut short has the last page to
/// itself; Opus, whose reader times a first page back from its position
/// even where it is the last, lies on one. FFmpeg reads every packet at
/// the time and for the duration its encoder stated, and decodes every
/// sample from the stream's zero to its end.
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
  let (bytes, report) = writer.finish_into_sink().expect("an end");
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
  let (bytes, _) = writer.finish_into_sink().expect("an end");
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
  let (bytes, report) = writer.finish_into_sink().expect("an end");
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
        let (bytes, report) = writer.finish_into_sink().expect("an end");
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
