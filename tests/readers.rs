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

mod support;

use std::{collections::BTreeMap, io::Cursor, path::Path, time::Duration};

use oggoat::{
  comment::{Chapter, Comment, VENDOR},
  io::{WriteError, Writer},
  mapping::{Packet, PacketRefusal, flac, opus, theora, vorbis, vp8},
  mux::{Codec, MuxRefusal, Options, Track},
  page::Serial,
};
use support::{
  RawStream,
  cli::{Encoded, EncodedPacket, EncodedStream, ProbedPacket, Tools, number, tools},
  read_with_ogg_crate,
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
  let tracks: Vec<Track<'_>> = encoded
    .streams
    .iter()
    .enumerate()
    .map(|(index, stream)| {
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
  let mut writer = Writer::open(Vec::new(), &tracks, options).expect("a table");
  for packet in &encoded.packets {
    let offered = Packet::new(&packet.data, packet.pts, packet.duration);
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
  let bytes = writer.finish().expect("an end");
  assert!(bytes.len() as u64 > written);
  bytes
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
    assert!(
      packets.last().expect("a packet").2,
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

/// **Every packet reads back, byte for byte**: by the reader of RFC 3533
/// and by the `ogg` crate's, each track's headers and then the encoder's
/// packets, in order, the stream ended on the page of its last.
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
    for (read, written) in read.packets[headers..].iter().zip(&written) {
      assert_eq!(read.data, written.data, "{}", stream.codec);
    }
    assert!(read.ended);
    let last = read.pages.last().expect("a page");
    assert!(
      last.completed() > 0,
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

/// [`ffmpeg_reads_it_as_its_own`], the times held to the encoder's only
/// where `as_stated`.
fn ffmpeg_reads_it(tools: &Tools, encoded: &Encoded, ours: &Path, as_stated: bool) {
  let (ours, theirs) = (tools.probe(ours), tools.probe(&encoded.ffmpeg_ogg));
  assert_eq!(ours.complaints, "", "ffprobe complained of the file");
  assert_eq!(ours.streams().len(), encoded.streams.len());
  for (index, stream) in encoded.streams.iter().enumerate() {
    assert_eq!(
      described(&ours, index),
      described(&theirs, index),
      "{}: the stream FFmpeg describes",
      stream.codec
    );
    let (read, reference) = (ours.packets_of(index), theirs.packets_of(index));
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
  assert_eq!(frames, reference, "the decoded frames");
  assert_eq!(complaints, reference_complaints, "what FFmpeg warned of");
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
  let ours = mux(encoded, Comment::new(), Options::default());
  let path = encoded.dir.path().join("oggoat.ogg");
  std::fs::write(&path, &ours).expect("the file");
  every_packet_reads_back(encoded, &ours);
  ffmpeg_reads_it_as_its_own(tools, encoded, &path);
  ffmpeg_decodes_it_as_its_own(tools, encoded, &path);
  symphonia_reads_the_audio(encoded, &ours);
  positions_are_ffmpegs(encoded);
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

/// **VP8, as libvpx encodes it, reads back by every reader**, its headers
/// made of the stream's own parameters.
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
  hold(&tools, &encoded);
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

/// **A stream laid on one page reads as FFmpeg's own does**: with no page
/// duration, in this writer and in FFmpeg's, a short stream's packets are
/// one page, the page that ends it — where a reader of Vorbis has one
/// position to tell an encoder's delay from a last packet cut short, and
/// FFmpeg's reads the first as the second (`vorbis_packet`,
/// `oggparsevorbis.c`). The times it reads are not the encoder's, in
/// either file; they are the same in both.
#[test]
#[cfg_attr(miri, ignore = "runs the FFmpeg programs")]
fn a_stream_laid_on_one_page_reads_as_ffmpegs_own_does() {
  let law = "a_stream_laid_on_one_page_reads_as_ffmpegs_own_does";
  let Some(tools) = tools(law) else { return };
  if !tools.encodes(law, &["libvorbis", "libopus"]) {
    return;
  }
  for arguments in [
    &["-c:a", "libvorbis", "-q:a", "3"][..],
    &["-c:a", "libopus"],
  ] {
    let encoded = tools.encode_with(&[SOUND], arguments, ":page_duration=0");
    let options = Options::new().with_page_duration(Duration::ZERO);
    let ours = mux(&encoded, Comment::new(), options);
    let streams = read_back(&ours);
    let headers = headers(&encoded.streams[0]);
    let data_pages = streams[0].pages.len() - streams[0].packets[headers].first_page;
    assert_eq!(data_pages, 1, "{arguments:?}");
    let path = encoded.dir.path().join("oggoat.ogg");
    std::fs::write(&path, &ours).expect("the file");
    ffmpeg_reads_it(&tools, &encoded, &path, false);
    ffmpeg_decodes_it_as_its_own(&tools, &encoded, &path);
  }
}
