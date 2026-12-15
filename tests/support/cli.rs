//! FFmpeg's programs, as the laws use them: `ffmpeg` to encode what the
//! writer is handed — an encoder's packets, with the times and the
//! extradata it states — and `ffprobe` to read what the writer wrote with
//! FFmpeg's Ogg demuxer.
//!
//! Neither is a dependency of the crate. They are found at run time: at
//! `OGGOAT_FFMPEG` and `OGGOAT_FFPROBE` where those are set, else on the
//! path. A law that needs one skips, with the reason printed, where it is
//! absent, is of another major version than the laws are held to, or
//! lacks the encoder the law is about; and where
//! `OGGOAT_READERS` is `required` — the lane of CI that has the pinned
//! FFmpeg and exists to run these laws — a skip is a failure.
//!
//! Beside them, four readers of libraries, small programs of
//! `ci/readers/` that `ci/readers.sh` builds: opusfile's and
//! libvorbisfile's, found at `OGGOAT_OPUSFILE` and `OGGOAT_VORBISFILE`;
//! libFLAC's, at `OGGOAT_FLAC`, which checks a stream's MD5; and
//! libavformat's, at `OGGOAT_AVFORMAT`, which prints what FFmpeg's
//! library hands an application — tags, pictures and chapters — byte for
//! byte. A law skips the reading of one that is not named, as it skips a
//! law, and fails for it where `OGGOAT_READERS` is `required`.

use std::{
  collections::BTreeMap,
  path::{Path, PathBuf},
  process::Command,
};

use serde_json::Value;

/// The programs, for one law.
pub struct Tools {
  pub ffmpeg: PathBuf,
  pub ffprobe: PathBuf,
  /// opusfile's reader, where `OGGOAT_OPUSFILE` names it.
  opusfile: Option<PathBuf>,
  /// libvorbisfile's reader, where `OGGOAT_VORBISFILE` names it.
  vorbisfile: Option<PathBuf>,
  /// libFLAC's reader, where `OGGOAT_FLAC` names it.
  flac: Option<PathBuf>,
  /// libavformat's reader, where `OGGOAT_AVFORMAT` names it.
  avformat: Option<PathBuf>,
  /// The law, named where it skips a reader.
  law: String,
}

/// What opusfile's, libvorbisfile's or libFLAC's reader prints of a
/// file: each `name value` line of `ci/readers/*.c` — `refused` alone
/// where it does not open the file.
pub type LibraryRead = BTreeMap<String, i64>;

/// What libavformat hands an application of a file
/// (`ci/readers/avformat.c`): its streams and its chapters, each string
/// as its bytes — or the error it refused the file with.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AvRead {
  pub refused: Option<i64>,
  pub streams: Vec<AvStream>,
  pub chapters: Vec<AvChapter>,
}

/// A stream libavformat hands over.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AvStream {
  pub codec: String,
  /// Whether it is an attached picture, and then the picture.
  pub picture: Option<Vec<u8>>,
  pub width: i64,
  pub height: i64,
  /// The shape of a pixel, as its width over its height: 0/1 of one not
  /// known.
  pub aspect: (i64, i64),
  pub sample_rate: i64,
  pub channels: i64,
  /// The samples at its start a player drops.
  pub padding: i64,
  /// Its start time and its duration, in its time base, as
  /// `avformat_find_stream_info` leaves them (`AV_NOPTS_VALUE` of none).
  pub start: i64,
  pub duration: i64,
  pub time_base: (i64, i64),
  /// The codec's extradata: of FLAC, the STREAMINFO block.
  pub extradata: Vec<u8>,
  /// Its tags, in the dictionary's order.
  pub tags: Vec<(String, String)>,
  /// Its packets, as `av_read_frame` hands them over, where they were
  /// asked for ([`Tools::avformat_packets`]): none of an attached picture.
  pub packets: Vec<AvPacket>,
}

/// A packet libavformat hands over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AvPacket {
  /// Its presentation time (`AV_NOPTS_VALUE` of none), and its duration.
  pub pts: i64,
  pub duration: i64,
  pub key: bool,
  pub size: usize,
  /// The checksum of its bytes, as [`super::checksum`] sums them.
  pub checksum: u32,
}

/// What a codec's library hands an application of a stream's comment
/// header (`ci/readers/{opusfile,vorbisfile,flac}.c`, `comment`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LibraryComment {
  pub vendor: Vec<u8>,
  /// The fields, in the header's order, each its name, `=` and its value:
  /// of opusfile, those that are not pictures.
  pub fields: Vec<Vec<u8>>,
  /// Of opusfile, its pictures.
  pub pictures: Vec<OpusPicture>,
  /// Of libFLAC, the samples and the MD5 the stream's block states.
  pub total: i64,
  pub md5: Vec<u8>,
}

impl LibraryComment {
  /// The comment the lines of `output` state, or the error the library
  /// refused the file with.
  fn of(output: &str) -> Result<Self, i64> {
    let mut read = Self::default();
    for line in output.lines() {
      let words: Vec<&str> = line.split(' ').collect();
      let number = |nth: usize| -> i64 { words[nth].parse().expect("a number") };
      match words[0] {
        "refused" => return Err(number(1)),
        "total" => read.total = number(1),
        "md5" => read.md5 = unhex(words[1]),
        "vendor" => read.vendor = unhex(words[1]),
        "field" => read.fields.push(unhex(words[1])),
        "picture" if number(1) != 0 => read.pictures.push(OpusPicture::Refused(number(1))),
        "picture" => read.pictures.push(OpusPicture::Read {
          kind: number(2),
          mime: unhex(words[3]),
          description: unhex(words[4]),
          size: [5, 6, 7, 8].map(|nth| words[nth].parse().expect("a number")),
          format: number(9),
          data: unhex(words[10]),
        }),
        other => panic!("a line of a library's reader: {other}"),
      }
    }
    Ok(read)
  }
}

/// What opusfile hands an application of a picture of the comment of a
/// file's first Opus stream (`ci/readers/opusfile.c`, `pictures`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpusPicture {
  /// `opus_picture_tag_parse` refused it, with this error.
  Refused(i64),
  /// It read it.
  Read {
    kind: i64,
    mime: Vec<u8>,
    description: Vec<u8>,
    /// The width, the height, the depth and the count of colours.
    size: [u32; 4],
    format: i64,
    data: Vec<u8>,
  },
}

/// A chapter libavformat hands over.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AvChapter {
  pub id: i64,
  pub start: i64,
  pub time_base: (i64, i64),
  /// Its tags, in the dictionary's order.
  pub tags: Vec<(String, String)>,
}

impl AvStream {
  /// The value of the tag `name`, in the case it is stored in.
  pub fn tag(&self, name: &str) -> Option<&str> {
    let (_, value) = self.tags.iter().find(|(key, _)| key == name)?;
    Some(value)
  }
}

impl AvChapter {
  /// Its title.
  pub fn title(&self) -> Option<&str> {
    let (_, title) = self.tags.iter().find(|(key, _)| key == "title")?;
    Some(title)
  }
}

impl AvRead {
  /// The chapters, each its number, start in milliseconds and title.
  pub fn chapters_ms(&self) -> Vec<(i64, i64, Option<String>)> {
    self
      .chapters
      .iter()
      .map(|chapter| {
        assert_eq!(chapter.time_base, (1, 1000));
        (
          chapter.id,
          chapter.start,
          chapter.title().map(str::to_owned),
        )
      })
      .collect()
  }
}

/// The bytes of a string `ci/readers/avformat.c` prints: hex, or `-` of
/// none.
fn unhex(text: &str) -> Vec<u8> {
  if text == "-" {
    return Vec::new();
  }
  (0..text.len())
    .step_by(2)
    .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
    .collect()
}

/// A string `ci/readers/avformat.c` prints, as text.
fn unhex_text(text: &str) -> String {
  String::from_utf8(unhex(text)).expect("UTF-8")
}

/// Says why a law did not run; where `OGGOAT_READERS` is `required`, a
/// law that does not run has failed.
pub fn skip(law: &str, reason: &str) {
  assert!(
    std::env::var_os("OGGOAT_READERS").is_none_or(|value| value != "required"),
    "{law} did not run, and OGGOAT_READERS requires it: {reason}"
  );
  println!("skipped: {law}: {reason}");
}

/// The `name value` lines a library's reader prints.
fn values(output: &str) -> LibraryRead {
  output
    .lines()
    .map(|line| {
      let (name, value) = line.split_once(' ').expect("a name and a value");
      (name.to_owned(), value.parse().expect("a number"))
    })
    .collect()
}

/// The major version of FFmpeg the laws are held to: the one whose Ogg
/// writer and demuxer they were written beside, and the one CI pins
/// (`ci/ffmpeg.sh`). Another's demuxer may read the same pages another
/// way, and a law that failed for that would say nothing of the writer.
const FFMPEG_MAJOR: &str = "9";

/// Where a program is, and the version it states: `None` where it does
/// not run.
fn program(variable: &str, name: &str) -> Option<(PathBuf, String)> {
  let path = std::env::var_os(variable).map_or_else(|| PathBuf::from(name), PathBuf::from);
  let output = Command::new(&path).arg("-version").output().ok()?;
  if !output.status.success() {
    return None;
  }
  // `ffmpeg version 9.0.1 Copyright (c) 2000-2026 the FFmpeg developers`
  let text = String::from_utf8_lossy(&output.stdout);
  let version = text
    .split_whitespace()
    .nth(2)
    .unwrap_or_default()
    .to_owned();
  Some((path, version))
}

/// Whether a version a program states is of the major the laws are held
/// to: `9.0.1` is, `8.1` and `N-123456-gabcdef` are not.
fn is_held_to(version: &str) -> bool {
  version.split('.').next() == Some(FFMPEG_MAJOR)
}

/// The programs, or `None` where either is absent or of another major
/// version than [`FFMPEG_MAJOR`], the law named skipped.
pub fn tools(law: &str) -> Option<Tools> {
  let Some(((ffmpeg, version), (ffprobe, probe_version))) =
    program("OGGOAT_FFMPEG", "ffmpeg").zip(program("OGGOAT_FFPROBE", "ffprobe"))
  else {
    skip(
      law,
      "the `ffmpeg` and `ffprobe` programs are not both found",
    );
    return None;
  };
  if !is_held_to(&version) || !is_held_to(&probe_version) {
    skip(
      law,
      &format!(
        "`ffmpeg` is {version} and `ffprobe` {probe_version}: the laws are held to FFmpeg \
         {FFMPEG_MAJOR}"
      ),
    );
    return None;
  }
  let named = |variable: &str| std::env::var_os(variable).map(PathBuf::from);
  Some(Tools {
    ffmpeg,
    ffprobe,
    opusfile: named("OGGOAT_OPUSFILE"),
    vorbisfile: named("OGGOAT_VORBISFILE"),
    flac: named("OGGOAT_FLAC"),
    avformat: named("OGGOAT_AVFORMAT"),
    law: law.to_owned(),
  })
}

impl Tools {
  /// Whether this `ffmpeg` has every one of `encoders`; the law named is
  /// skipped where it lacks one.
  pub fn encodes(&self, law: &str, encoders: &[&str]) -> bool {
    for encoder in encoders {
      let output = Command::new(&self.ffmpeg)
        .args(["-hide_banner", "-h", &format!("encoder={encoder}")])
        .output()
        .expect("ffmpeg runs");
      let text = String::from_utf8_lossy(&output.stdout);
      if !text.contains(&format!("Encoder {encoder} ")) {
        skip(law, &format!("this `ffmpeg` has no `{encoder}` encoder"));
        return false;
      }
    }
    true
  }

  /// The formats of pixels this `ffmpeg`'s encoder `encoder` takes, as its
  /// help lists them; none where it has no such encoder.
  pub fn pixel_formats(&self, encoder: &str) -> Vec<String> {
    let output = Command::new(&self.ffmpeg)
      .args(["-hide_banner", "-h", &format!("encoder={encoder}")])
      .output()
      .expect("ffmpeg runs");
    String::from_utf8_lossy(&output.stdout)
      .lines()
      .filter_map(|line| line.trim().strip_prefix("Supported pixel formats:"))
      .flat_map(str::split_whitespace)
      .map(str::to_owned)
      .collect()
  }

  /// Encodes `inputs`, each a `lavfi` source, with `arguments`, once, and
  /// answers the encoder's own packets three ways from that one run: their
  /// bytes and extradata (kept by NUT), their times as the encoder stated
  /// them (`framecrc`), and FFmpeg's own Ogg of them.
  pub fn encode(&self, inputs: &[&str], arguments: &[&str]) -> Encoded {
    self.encode_with(inputs, arguments, "")
  }

  /// [`Self::encode`], FFmpeg's own Ogg written with `ogg_options`: its
  /// muxer's, each behind a colon, as `:page_duration=0`.
  pub fn encode_with(&self, inputs: &[&str], arguments: &[&str], ogg_options: &str) -> Encoded {
    let dir = tempfile::tempdir().expect("a directory for the corpus");
    let mut command = Command::new(&self.ffmpeg);
    command.current_dir(dir.path()).args(["-v", "error", "-y"]);
    for input in inputs {
      command.args(["-f", "lavfi", "-i", input]);
    }
    command.args(arguments);
    for index in 0..inputs.len() {
      command.args(["-map", &index.to_string()]);
    }
    command.args([
      "-f",
      "tee",
      &format!("[f=nut]packets.nut|[f=framecrc]packets.crc|[f=ogg{ogg_options}]ffmpeg.ogg"),
    ]);
    let output = command.output().expect("ffmpeg runs");
    assert!(
      output.status.success(),
      "ffmpeg failed: {}",
      String::from_utf8_lossy(&output.stderr)
    );

    let probed = self.probe(&dir.path().join("packets.nut"));
    let times = std::fs::read_to_string(dir.path().join("packets.crc")).expect("the framecrc");
    // Their clocks are the encoder's, below, and not NUT's.
    let mut streams: Vec<EncodedStream> = probed.streams().iter().map(EncodedStream::of).collect();
    let mut stated = Vec::new();
    for line in times.lines() {
      if let Some(rest) = line.strip_prefix("#tb ") {
        // `#tb 0: 1/48000`
        let (stream, base) = rest.split_once(": ").expect("a time base line");
        let (seconds, ticks) = base.split_once('/').expect("a fraction");
        streams[stream.parse::<usize>().unwrap()].time_base =
          (seconds.parse().unwrap(), ticks.parse().unwrap());
      } else if !line.starts_with('#') {
        // `stream, dts, pts, duration, size, adler32[, side data…]`
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        stated.push((
          fields[0].parse::<usize>().unwrap(),
          fields[2].parse::<i64>().unwrap(),
          fields[3].parse::<u64>().unwrap(),
          fields[4].parse::<usize>().unwrap(),
          u32::from_str_radix(fields[5].trim_start_matches("0x"), 16).unwrap(),
        ));
      }
    }
    let kept = probed.packets();
    assert_eq!(
      kept.len(),
      stated.len(),
      "NUT and framecrc took the same packets"
    );
    let packets = kept
      .into_iter()
      .zip(stated)
      .map(|(kept, (stream, pts, duration, size, adler))| {
        assert_eq!(kept.stream, stream);
        assert_eq!(kept.data.len(), size);
        assert_eq!(
          adler32(&kept.data),
          adler,
          "the packet NUT kept is the one timed"
        );
        EncodedPacket {
          stream,
          pts,
          duration,
          key: kept.key,
          data: kept.data,
        }
      })
      .collect();
    Encoded {
      streams,
      packets,
      ffmpeg_ogg: dir.path().join("ffmpeg.ogg"),
      dir,
    }
  }

  /// Encodes `input`, a `lavfi` source of pictures, with libvpx in two
  /// passes — which is where its alternate reference frames come from:
  /// packets a decoder takes and shows no picture for — and answers the
  /// encoder's own packets and FFmpeg's own Ogg of them.
  ///
  /// NUT and `framecrc` keep no such run as the encoder made it: the
  /// encoder states an invisible frame at the time of the frame shown
  /// after it, and before a muxer that wants times to climb sees a
  /// packet, the `ffmpeg` program moves a time that does not
  /// (`mux_fixup_ts`, `fftools/ffmpeg_mux.c`: "Non-monotonic DTS …
  /// changing to …") — as it does for `tee`, which the other runs here
  /// write through. FFmpeg's Ogg writer wants no such thing
  /// (`AVFMT_TS_NONSTRICT`, `oggenc.c`), and written to directly it is
  /// handed the encoder's times. So the times here are the encoder's, as
  /// `-debug_ts` prints them (`encoder ->`), and the bytes are the
  /// packets of FFmpeg's Ogg, which the size the program printed of each
  /// (`muxer <-`) is held to.
  ///
  /// FFmpeg's Ogg is written twice, by two runs of the second pass, which
  /// make the same packets: `ffmpeg.ogg` with its muxer's own pages, and
  /// `ffmpeg_each.ogg` with a page ended at every packet, so that every
  /// packet's position can be read ([`Encoded::ffmpeg_each`]).
  pub fn encode_two_pass(&self, input: &str, arguments: &[&str]) -> Encoded {
    let dir = tempfile::tempdir().expect("a directory for the corpus");
    let run = |pass: &str, rest: &[&str]| {
      let output = Command::new(&self.ffmpeg)
        .current_dir(dir.path())
        .args([
          "-hide_banner",
          "-y",
          "-debug_ts",
          "-f",
          "lavfi",
          "-i",
          input,
        ])
        .args(arguments)
        .args(["-pass", pass, "-passlogfile", "passes", "-map", "0"])
        .args(rest)
        .output()
        .expect("ffmpeg runs");
      assert!(
        output.status.success(),
        "ffmpeg failed in pass {pass}: {}",
        String::from_utf8_lossy(&output.stderr)
      );
      String::from_utf8_lossy(&output.stderr).into_owned()
    };
    run("1", &["-f", "null", "-"]);
    let log = run("2", &["-f", "ogg", "ffmpeg.ogg"]);
    run(
      "2",
      &["-page_duration", "1", "-f", "ogg", "ffmpeg_each.ogg"],
    );
    assert!(
      !log.contains("Non-monotonic DTS"),
      "the muxer was handed the encoder's times"
    );

    // `… encoder -> type:video pkt_pts:1 pkt_pts_time:0.04 pkt_dts:1
    // pkt_dts_time:0.04 duration:1 duration_time:0.04`, and
    // `… muxer <- pts:1 pts_time:0.04 dts:1 dts_time:0.04 duration:1
    // duration_time:0.04 size:4181 …`.
    let field = |line: &str, name: &str| -> i64 {
      line
        .split_whitespace()
        .find_map(|token| token.strip_prefix(name))
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("`{name}` in `{line}`"))
    };
    let stated: Vec<(i64, u64)> = log
      .lines()
      .filter(|line| line.contains("encoder -> type:video"))
      .map(|line| (field(line, "pkt_pts:"), field(line, "duration:") as u64))
      .collect();
    let sizes: Vec<usize> = log
      .lines()
      .filter(|line| line.contains("muxer <- "))
      .map(|line| field(line, "size:") as usize)
      .collect();
    // `… encoder <- type:video frame_pts:0 frame_pts_time:0 time_base:1/25`
    let base = log
      .lines()
      .find(|line| line.contains("encoder <- type:video"))
      .and_then(|line| {
        line
          .split_whitespace()
          .find_map(|token| token.strip_prefix("time_base:"))
      })
      .and_then(|base| base.split_once('/'))
      .expect("the encoder's time base");
    let time_base = (
      base.0.parse().expect("seconds"),
      base.1.parse().expect("ticks"),
    );

    let ffmpeg_ogg = dir.path().join("ffmpeg.ogg");
    let probed = self.probe(&ffmpeg_ogg);
    let stream = &probed.streams()[0];
    let streams = vec![EncodedStream {
      codec: stream["codec_name"].as_str().expect("a codec").to_owned(),
      extradata: Vec::new(),
      time_base,
      sample_rate: None,
      channels: None,
      width: number(stream.get("width")).map(|width| width as u16),
      height: number(stream.get("height")).map(|height| height as u16),
      aspect: stream
        .get("sample_aspect_ratio")
        .and_then(Value::as_str)
        .and_then(|ratio| ratio.split_once(':'))
        .and_then(|(numerator, denominator)| {
          Some((numerator.parse().ok()?, denominator.parse().ok()?))
        }),
    }];
    let bytes = std::fs::read(&ffmpeg_ogg).expect("FFmpeg's file");
    let kept = super::streams(&super::pages(&bytes)).remove(0).packets;
    // The stream's two header packets, then the encoder's.
    let kept = &kept[2..];
    assert_eq!(kept.len(), stated.len(), "a time for every packet");
    assert_eq!(kept.len(), sizes.len(), "a size for every packet");
    let packets = kept
      .iter()
      .zip(stated)
      .zip(sizes)
      .map(|((kept, (pts, duration)), size)| {
        assert_eq!(kept.data.len(), size, "the packet kept is the one timed");
        EncodedPacket {
          stream: 0,
          pts,
          duration,
          // RFC 6386, section 9.1: the first bit of a frame is zero in a
          // key frame.
          key: kept.data[0] & 1 == 0,
          data: kept.data.clone(),
        }
      })
      .collect();
    Encoded {
      streams,
      packets,
      ffmpeg_ogg,
      dir,
    }
  }

  /// FFmpeg's own file `path` of `inputs`, with `arguments`: the container
  /// is the one the name ends in.
  pub fn make(&self, inputs: &[&str], arguments: &[&str], path: &Path) {
    let output = Command::new(&self.ffmpeg)
      .args(["-v", "error", "-y"])
      .args(inputs)
      .args(arguments)
      .arg(path)
      .output()
      .expect("ffmpeg runs");
    assert!(
      output.status.success(),
      "ffmpeg could not make {}: {}",
      path.display(),
      String::from_utf8_lossy(&output.stderr)
    );
  }

  /// Every sample of `path`'s first stream of sound, or every picture of
  /// its first of video, as FFmpeg decodes it: 32 bits a sample, or each
  /// picture once.
  pub fn raw(&self, path: &Path, video: bool) -> Vec<u8> {
    let arguments = if video {
      [
        "-map",
        "0:v:0",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
      ]
    } else {
      ["-map", "0:a:0", "-c:a", "pcm_f32le", "-f", "f32le"]
    };
    let output = Command::new(&self.ffmpeg)
      .args(["-v", "error", "-i"])
      .arg(path)
      .args(arguments)
      .arg("-")
      .output()
      .expect("ffmpeg runs");
    assert!(
      output.status.success(),
      "ffmpeg could not decode {}: {}",
      path.display(),
      String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
  }

  /// What `ffprobe` reads of `path`: its streams, packets with their
  /// bytes, chapters and tags.
  pub fn probe(&self, path: &Path) -> Probed {
    let output = Command::new(&self.ffprobe)
      .args(["-v", "error", "-of", "json"])
      .args(["-show_format", "-show_streams", "-show_chapters"])
      .args(["-show_packets", "-show_data"])
      .arg(path)
      .output()
      .expect("ffprobe runs");
    assert!(
      output.status.success(),
      "ffprobe failed on {}: {}",
      path.display(),
      String::from_utf8_lossy(&output.stderr)
    );
    Probed {
      json: serde_json::from_slice(&output.stdout).expect("ffprobe's JSON"),
      complaints: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
  }

  /// Decodes every stream of `path` with FFmpeg, stopping at the first
  /// error, and answers the checksum of each decoded frame, as `framecrc`
  /// prints them — and what FFmpeg complained of, which a clean file
  /// leaves empty.
  pub fn decode(&self, path: &Path) -> (String, String) {
    self.decode_with(path, &[])
  }

  /// [`Self::decode`], each frame at the time FFmpeg's demuxer gave it:
  /// not moved to begin the file at zero, as FFmpeg moves it unless told
  /// to copy times (`-copyts`).
  pub fn decode_at_read_times(&self, path: &Path) -> (String, String) {
    self.decode_with(path, &["-copyts"])
  }

  fn decode_with(&self, path: &Path, options: &[&str]) -> (String, String) {
    let output = Command::new(&self.ffmpeg)
      .args(["-v", "warning", "-xerror"])
      .args(options)
      .arg("-i")
      .arg(path)
      .args(["-map", "0", "-f", "framecrc", "-"])
      .output()
      .expect("ffmpeg runs");
    assert!(
      output.status.success(),
      "ffmpeg could not decode {}: {}",
      path.display(),
      String::from_utf8_lossy(&output.stderr)
    );
    let frames = String::from_utf8_lossy(&output.stdout)
      .lines()
      .filter(|line| !line.starts_with('#'))
      .collect::<Vec<_>>()
      .join("\n");
    (frames, String::from_utf8_lossy(&output.stderr).into_owned())
  }

  /// What opusfile reads of `path` — its first Opus stream — or `None`,
  /// the reading skipped, where `OGGOAT_OPUSFILE` names no reader.
  pub fn opusfile(&self, path: &Path) -> Option<LibraryRead> {
    self.library(self.opusfile.as_deref(), "OGGOAT_OPUSFILE", path)
  }

  /// The samples opusfile decodes of `path` and a sum of every one of
  /// them, or `None` as [`Self::opusfile`].
  pub fn opusfile_samples(&self, path: &Path) -> Option<LibraryRead> {
    let reader = self.opusfile.as_deref();
    let output = self.run(reader, "OGGOAT_OPUSFILE", path, &["samples"])?;
    Some(values(&output))
  }

  /// [`Self::opusfile_samples`] of libvorbisfile.
  pub fn vorbisfile_samples(&self, path: &Path) -> Option<LibraryRead> {
    let reader = self.vorbisfile.as_deref();
    let output = self.run(reader, "OGGOAT_VORBISFILE", path, &["samples"])?;
    Some(values(&output))
  }

  /// What opusfile hands an application of the comment of `path`'s first
  /// Opus stream — or the error it refused the file with — or `None`, the
  /// reading skipped, where `OGGOAT_OPUSFILE` names no reader.
  pub fn opusfile_comment(&self, path: &Path) -> Option<Result<LibraryComment, i64>> {
    let reader = self.opusfile.as_deref();
    let output = self.run(reader, "OGGOAT_OPUSFILE", path, &["comment"])?;
    Some(LibraryComment::of(&output))
  }

  /// [`Self::opusfile_comment`] of libvorbisfile, and `path`'s first
  /// Vorbis stream.
  pub fn vorbisfile_comment(&self, path: &Path) -> Option<Result<LibraryComment, i64>> {
    let reader = self.vorbisfile.as_deref();
    let output = self.run(reader, "OGGOAT_VORBISFILE", path, &["comment"])?;
    Some(LibraryComment::of(&output))
  }

  /// [`Self::opusfile_comment`] of libFLAC, and the FLAC stream of serial
  /// number `serial`.
  pub fn flac_comment(&self, path: &Path, serial: u32) -> Option<Result<LibraryComment, i64>> {
    let serial = serial.to_string();
    let reader = self.flac.as_deref();
    let output = self.run(reader, "OGGOAT_FLAC", path, &[&serial, "comment"])?;
    Some(LibraryComment::of(&output))
  }

  /// What libvorbisfile reads of `path`, or `None`, the reading skipped,
  /// where `OGGOAT_VORBISFILE` names no reader.
  pub fn vorbisfile(&self, path: &Path) -> Option<LibraryRead> {
    self.library(self.vorbisfile.as_deref(), "OGGOAT_VORBISFILE", path)
  }

  /// What libFLAC reads of the FLAC stream of serial number `serial` in
  /// `path`, its MD5 checked, or `None`, the reading skipped, where
  /// `OGGOAT_FLAC` names no reader.
  pub fn flac(&self, path: &Path, serial: u32) -> Option<LibraryRead> {
    let serial = serial.to_string();
    let output = self.run(self.flac.as_deref(), "OGGOAT_FLAC", path, &[&serial])?;
    Some(values(&output))
  }

  /// What libFLAC's seeks come to in the FLAC stream of serial number
  /// `serial` in `path` (`FLAC__stream_decoder_seek_absolute`), each of
  /// `samples` sought by a decoder opened afresh: the samples the stream
  /// plays from its start, and for each sample sought whether it returned
  /// the ones played from there, or `None` where it failed. `None`
  /// altogether, the reading skipped, where `OGGOAT_FLAC` names no reader.
  pub fn flac_seeks(
    &self,
    path: &Path,
    serial: u32,
    samples: &[i64],
  ) -> Option<(i64, Vec<Option<bool>>)> {
    let mut arguments = vec![serial.to_string(), "seeks".to_owned()];
    arguments.extend(samples.iter().map(i64::to_string));
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let output = self.run(self.flac.as_deref(), "OGGOAT_FLAC", path, &arguments)?;
    let mut lines = output.lines().map(|line| {
      let (name, value) = line.split_once(' ').expect("a name and a value");
      (name, value.parse::<i64>().expect("a number"))
    });
    let (name, decoded) = lines.next().expect("the samples decoded");
    assert_eq!(name, "decoded");
    let came: Vec<Option<bool>> = samples
      .iter()
      .zip(lines)
      .map(|(sample, (sought, came))| {
        assert_eq!(sought, sample.to_string());
        (came >= 0).then_some(came == 1)
      })
      .collect();
    assert_eq!(came.len(), samples.len(), "a line for each sample");
    Some((decoded, came))
  }

  /// What libavformat hands an application of `path`, or `None`, the
  /// reading skipped, where `OGGOAT_AVFORMAT` names no reader.
  pub fn avformat(&self, path: &Path) -> Option<AvRead> {
    self.avformat_with(path, &[])
  }

  /// [`Self::avformat`], and the packets of each stream.
  pub fn avformat_packets(&self, path: &Path) -> Option<AvRead> {
    self.avformat_with(path, &["packets"])
  }

  fn avformat_with(&self, path: &Path, arguments: &[&str]) -> Option<AvRead> {
    let output = self.run(self.avformat.as_deref(), "OGGOAT_AVFORMAT", path, arguments)?;
    let mut read = AvRead::default();
    for line in output.lines() {
      let words: Vec<&str> = line.split(' ').collect();
      let at = |nth: usize| -> usize { words[nth].parse().expect("an index") };
      let number = |nth: usize| -> i64 { words[nth].parse().expect("a number") };
      match words[0] {
        "refused" => read.refused = Some(number(1)),
        "stream" => {
          assert_eq!(at(1), read.streams.len());
          read.streams.push(AvStream {
            codec: words[2].to_owned(),
            picture: (number(3) == 1).then(Vec::new),
            width: number(4),
            height: number(5),
            ..AvStream::default()
          });
        }
        "timing" => {
          let stream = &mut read.streams[at(1)];
          stream.start = number(2);
          stream.duration = number(3);
          stream.time_base = (number(4), number(5));
        }
        "sound" => {
          let stream = &mut read.streams[at(1)];
          (stream.sample_rate, stream.channels) = (number(2), number(3));
          stream.padding = number(4);
        }
        "aspect" => read.streams[at(1)].aspect = (number(2), number(3)),
        "packet" => read.streams[at(1)].packets.push(AvPacket {
          pts: number(2),
          duration: number(3),
          key: number(4) == 1,
          size: at(5),
          // FFmpeg keeps a sum of this polynomial with its first byte
          // last (`av_crc`).
          checksum: words[6].parse::<u32>().expect("a sum").swap_bytes(),
        }),
        "extradata" => read.streams[at(1)].extradata = unhex(words[2]),
        "tag" => read.streams[at(1)]
          .tags
          .push((unhex_text(words[2]), unhex_text(words[3]))),
        "picture" => read.streams[at(1)].picture = Some(unhex(words[2])),
        "chapter" => {
          assert_eq!(at(1), read.chapters.len());
          read.chapters.push(AvChapter {
            id: number(2),
            start: number(3),
            time_base: (number(4), number(5)),
            tags: Vec::new(),
          });
        }
        "chapter_tag" => read.chapters[at(1)]
          .tags
          .push((unhex_text(words[2]), unhex_text(words[3]))),
        other => panic!("a line of libavformat's reader: {other}"),
      }
    }
    Some(read)
  }

  fn library(&self, program: Option<&Path>, variable: &str, path: &Path) -> Option<LibraryRead> {
    let output = self.run(program, variable, path, &[])?;
    Some(values(&output))
  }

  /// What the reader `program` prints of `path` — given `arguments` after
  /// it: a stream's serial number, or what to read — or `None`, the
  /// reading skipped, where `variable` names no program.
  fn run(
    &self,
    program: Option<&Path>,
    variable: &str,
    path: &Path,
    arguments: &[&str],
  ) -> Option<String> {
    let Some(program) = program else {
      skip(
        &self.law,
        &format!("`{variable}` names no reader program (`ci/readers.sh` builds one)"),
      );
      return None;
    };
    let output = Command::new(program)
      .arg(path)
      .args(arguments)
      .output()
      .expect("the reader program runs");
    assert!(
      output.status.success(),
      "{} failed on {}: {}",
      program.display(),
      path.display(),
      String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
  }

  /// FFmpeg's own Ogg of the packets FFmpeg's demuxer reads of `path`,
  /// copied and written with a page ended at every packet where time has
  /// passed (`-page_duration 1`), and what FFmpeg complained of.
  pub fn remux_each(&self, path: &Path) -> (Vec<u8>, String) {
    let to = path.with_extension("ffmpeg_each.ogg");
    let output = Command::new(&self.ffmpeg)
      .args(["-v", "warning", "-y", "-i"])
      .arg(path)
      .args([
        "-map",
        "0",
        "-c",
        "copy",
        "-page_duration",
        "1",
        "-f",
        "ogg",
      ])
      .arg(&to)
      .output()
      .expect("ffmpeg runs");
    assert!(
      output.status.success(),
      "ffmpeg could not copy {}: {}",
      path.display(),
      String::from_utf8_lossy(&output.stderr)
    );
    (
      std::fs::read(&to).expect("FFmpeg's file"),
      String::from_utf8_lossy(&output.stderr).into_owned(),
    )
  }
}

/// One encoder run's packets.
pub struct Encoded {
  pub streams: Vec<EncodedStream>,
  /// Every stream's packets, in the order FFmpeg's interleaving gave them
  /// to its muxers.
  pub packets: Vec<EncodedPacket>,
  /// FFmpeg's own Ogg of the same packets.
  pub ffmpeg_ogg: PathBuf,
  /// Where the files are, until this is dropped.
  pub dir: tempfile::TempDir,
}

impl Encoded {
  /// FFmpeg's own Ogg of the same packets with a page ended at every
  /// packet, where the run wrote one ([`Tools::encode_two_pass`]).
  pub fn ffmpeg_each(&self) -> PathBuf {
    self.dir.path().join("ffmpeg_each.ogg")
  }
}

/// A stream of an encoder run.
#[derive(Debug, Clone)]
pub struct EncodedStream {
  pub codec: String,
  /// The encoder's extradata, as it handed it over.
  pub extradata: Vec<u8>,
  /// The clock its packets' times count: `.0` seconds are `.1` ticks.
  pub time_base: (u32, u32),
  pub sample_rate: Option<u32>,
  pub channels: Option<u8>,
  pub width: Option<u16>,
  pub height: Option<u16>,
  /// The pixel aspect ratio the encoder stated.
  pub aspect: Option<(u32, u32)>,
}

impl EncodedStream {
  /// The stream `ffprobe` read, its clock the one libavformat reads it in.
  fn of(stream: &Value) -> Self {
    let pair = |name: &str, between: char| {
      let (first, second) = stream.get(name)?.as_str()?.split_once(between)?;
      Some((first.parse().ok()?, second.parse().ok()?))
    };
    Self {
      codec: stream["codec_name"].as_str().expect("a codec").to_owned(),
      extradata: stream.get("extradata").map_or_else(Vec::new, hexdump),
      time_base: pair("time_base", '/').expect("a time base"),
      sample_rate: number(stream.get("sample_rate")).map(|rate| rate as u32),
      channels: number(stream.get("channels")).map(|channels| channels as u8),
      width: number(stream.get("width")).map(|width| width as u16),
      height: number(stream.get("height")).map(|height| height as u16),
      aspect: pair("sample_aspect_ratio", ':'),
    }
  }
}

/// A packet of an encoder run.
#[derive(Debug, Clone)]
pub struct EncodedPacket {
  pub stream: usize,
  pub pts: i64,
  pub duration: u64,
  pub key: bool,
  pub data: Vec<u8>,
}

/// A packet as `ffprobe` read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedPacket {
  pub stream: usize,
  pub pts: Option<i64>,
  pub duration: Option<i64>,
  pub key: bool,
  pub data: Vec<u8>,
}

/// A stream of a file as libavformat hands it over, with what a caller
/// that copies it is told beside its packets.
pub struct Demuxed {
  pub stream: EncodedStream,
  /// The frames a second, of video.
  pub frame_rate: Option<(u32, u32)>,
  /// The samples at its start the container says are not sound
  /// (`AVCodecParameters.initial_padding`).
  pub padding: i64,
  pub packets: Vec<DemuxedPacket>,
}

/// A packet of a [`Demuxed`] stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemuxedPacket {
  /// Its presentation time, or `None` of none.
  pub pts: Option<i64>,
  /// Its duration, as `AVPacket` holds it: 0 of one not known.
  pub duration: i64,
  pub key: bool,
  pub data: Vec<u8>,
  /// Where it lies in the file (`AVPacket.pos`): of Ogg, where its page
  /// does.
  pub position: Option<i64>,
  /// The samples at its end the container says to drop
  /// (`AV_PKT_DATA_SKIP_SAMPLES`).
  pub discard: i64,
}

/// What `ffprobe` read of a file.
pub struct Probed {
  pub json: Value,
  /// What it wrote to its error stream.
  pub complaints: String,
}

impl Probed {
  pub fn streams(&self) -> &[Value] {
    self.json["streams"].as_array().map_or(&[], Vec::as_slice)
  }

  pub fn chapters(&self) -> &[Value] {
    self.json["chapters"].as_array().map_or(&[], Vec::as_slice)
  }

  pub fn packets(&self) -> Vec<ProbedPacket> {
    self.json["packets"]
      .as_array()
      .map_or(&[][..], Vec::as_slice)
      .iter()
      .map(|packet| ProbedPacket {
        stream: number(packet.get("stream_index")).expect("a stream index") as usize,
        pts: number(packet.get("pts")),
        duration: number(packet.get("duration")),
        key: packet["flags"]
          .as_str()
          .is_some_and(|flags| flags.starts_with('K')),
        data: packet.get("data").map_or_else(Vec::new, hexdump),
      })
      .collect()
  }

  /// One stream, as libavformat hands it over.
  pub fn demuxed(&self, stream: usize) -> Demuxed {
    let read = &self.streams()[stream];
    let rate = read["r_frame_rate"].as_str().and_then(|rate| {
      let (frames, seconds) = rate.split_once('/')?;
      Some((frames.parse().ok()?, seconds.parse().ok()?))
    });
    let packets = self.json["packets"].as_array().expect("packets");
    let packets = packets
      .iter()
      .filter(|packet| number(packet.get("stream_index")) == Some(stream as i64))
      .map(|packet| DemuxedPacket {
        pts: number(packet.get("pts")),
        duration: number(packet.get("duration")).unwrap_or(0),
        key: packet["flags"]
          .as_str()
          .is_some_and(|flags| flags.starts_with('K')),
        data: packet.get("data").map_or_else(Vec::new, hexdump),
        position: number(packet.get("pos")),
        discard: packet["side_data_list"]
          .as_array()
          .and_then(|list| {
            list
              .iter()
              .find_map(|data| number(data.get("discard_padding")))
          })
          .unwrap_or(0),
      })
      .collect();
    Demuxed {
      stream: EncodedStream::of(read),
      frame_rate: rate.filter(|&(_, seconds)| seconds != 0),
      padding: number(read.get("initial_padding")).unwrap_or(0),
      packets,
    }
  }

  /// The packets of one stream.
  pub fn packets_of(&self, stream: usize) -> Vec<ProbedPacket> {
    self
      .packets()
      .into_iter()
      .filter(|packet| packet.stream == stream)
      .collect()
  }

  /// A stream's tag, its name compared without case as FFmpeg keeps
  /// them.
  pub fn stream_tag(&self, stream: usize, name: &str) -> Option<&str> {
    tag(&self.streams()[stream]["tags"], name)
  }

  /// A tag of the file, or of any of its streams: FFmpeg hangs a comment
  /// header's fields on the stream, or on the file where the file is one
  /// audio stream.
  pub fn tag(&self, name: &str) -> Option<&str> {
    tag(&self.json["format"]["tags"], name).or_else(|| {
      self
        .streams()
        .iter()
        .find_map(|stream| tag(&stream["tags"], name))
    })
  }
}

fn tag<'a>(tags: &'a Value, name: &str) -> Option<&'a str> {
  tags
    .as_object()?
    .iter()
    .find(|(key, _)| key.eq_ignore_ascii_case(name))
    .and_then(|(_, value)| value.as_str())
}

/// A number `ffprobe` wrote as one, or as a string of one.
pub fn number(value: Option<&Value>) -> Option<i64> {
  let value = value?;
  value
    .as_i64()
    .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

/// The bytes of `ffprobe`'s dump of them: lines of an offset, a colon,
/// bytes in hexadecimal by twos, and after two spaces the same as text.
pub fn hexdump(value: &Value) -> Vec<u8> {
  let mut bytes = Vec::new();
  for line in value.as_str().expect("a dump").lines() {
    let Some((_, rest)) = line.split_once(": ") else {
      continue;
    };
    let digits = rest.split("  ").next().unwrap_or("");
    let digits: Vec<u8> = digits.bytes().filter(|byte| *byte != b' ').collect();
    for pair in digits.chunks(2) {
      let pair = std::str::from_utf8(pair).expect("hexadecimal");
      bytes.push(u8::from_str_radix(pair, 16).expect("hexadecimal"));
    }
  }
  bytes
}

/// The checksum `framecrc` prints of a packet.
fn adler32(bytes: &[u8]) -> u32 {
  let (mut low, mut high) = (0u32, 0u32);
  for &byte in bytes {
    low = (low + u32::from(byte)) % 65_521;
    high = (high + low) % 65_521;
  }
  high << 16 | low
}
