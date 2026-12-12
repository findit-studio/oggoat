#!/bin/bash
# Builds the pinned FFmpeg into a prefix: the `ffmpeg` and `ffprobe`
# programs, with the encoders whose packets the reader laws write —
# libopus, libvorbis, libtheora and libvpx, beside FFmpeg's own FLAC —
# and FFmpeg's Ogg demuxer, which reads what was written.
#
# Neither program is linked: the laws run them (`tests/support/cli.rs`).
# Homebrew has no versioned formula for FFmpeg 9, and its unversioned
# `ffmpeg` moves with every release and carries neither libtheora nor
# libvorbis, so CI builds the release tarball itself, pinned by version
# and checksum, and caches the result (see `.github/actions/ffmpeg`).
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <prefix>" >&2
  exit 1
fi
PREFIX="$1"

VERSION="9.0.1"
# The release tarball's SHA-256, as Homebrew's `ffmpeg` 9.0.1 formula
# records it.
SHA256="cf38e0e28c7e5605942c4a77755349b0145804a397af37eb1fb4c77cb237f635"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

curl -fsSL --retry 3 "https://ffmpeg.org/releases/ffmpeg-${VERSION}.tar.xz" -o "$work/ffmpeg.tar.xz"
echo "${SHA256}  $work/ffmpeg.tar.xz" | shasum -a 256 -c -
tar -xJf "$work/ffmpeg.tar.xz" -C "$work"
cd "$work/ffmpeg-${VERSION}"

# libvorbis, libopus and libvpx are found through pkg-config; configure
# finds libtheora by its header and its library instead, and Apple's
# compiler does not search Homebrew's prefix on its own.
extra=()
if command -v brew > /dev/null; then
  brew_prefix="$(brew --prefix)"
  extra+=(--extra-cflags="-I$brew_prefix/include" --extra-ldflags="-L$brew_prefix/lib")
fi

# `${extra[@]+...}`: an empty array under `set -u` is an error in the
# bash 3.2 macOS ships as /bin/bash.
./configure ${extra[@]+"${extra[@]}"} \
  --prefix="$PREFIX" \
  --disable-shared \
  --enable-static \
  --disable-autodetect \
  --enable-pthreads \
  --disable-doc \
  --disable-debug \
  --disable-ffplay \
  --enable-libopus \
  --enable-libvorbis \
  --enable-libtheora \
  --enable-libvpx

if [ "$(uname)" = "Darwin" ]; then
  jobs="$(sysctl -n hw.ncpu)"
else
  jobs="$(nproc)"
fi
make -j"$jobs"
make install
