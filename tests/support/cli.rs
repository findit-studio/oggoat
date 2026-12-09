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

use std::{
  path::{Path, PathBuf},
  process::Command,
};

use serde_json::Value;

/// The two programs.
pub struct Tools {
  pub ffmpeg: PathBuf,
  pub ffprobe: PathBuf,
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
  Some(Tools { ffmpeg, ffprobe })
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
    let mut streams: Vec<EncodedStream> = probed
      .streams()
      .iter()
      .map(|stream| EncodedStream {
        codec: stream["codec_name"].as_str().expect("a codec").to_owned(),
        extradata: stream.get("extradata").map_or_else(Vec::new, hexdump),
        time_base: (0, 0),
        sample_rate: number(stream.get("sample_rate")).map(|rate| rate as u32),
        channels: number(stream.get("channels")).map(|channels| channels as u8),
        width: number(stream.get("width")).map(|width| width as u16),
        height: number(stream.get("height")).map(|height| height as u16),
        aspect: stream
          .get("sample_aspect_ratio")
          .and_then(Value::as_str)
          .and_then(|ratio| ratio.split_once(':'))
          .and_then(|(numerator, denominator)| {
            Some((numerator.parse().ok()?, denominator.parse().ok()?))
          }),
      })
      .collect();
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
    let output = Command::new(&self.ffmpeg)
      .args(["-v", "warning", "-xerror", "-i"])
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
