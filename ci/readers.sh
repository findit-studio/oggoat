#!/bin/bash
# Builds the reader programs the reader laws run beside FFmpeg's programs
# (`ci/readers/*.c`) into a directory, and prints the variables that point
# the laws at them (`tests/support/cli.rs`):
#
#   - opusfile's and libvorbisfile's, against the libraries pkg-config
#     finds;
#   - libFLAC's, against libFLAC 1.5.0, built here from its release,
#     checked against its SHA-256, into the directory;
#   - libavformat's, against the static libraries of the pinned FFmpeg
#     (`ci/ffmpeg.sh`) installed at the prefix given.
#
#   bash ci/readers.sh "$HOME/oggoat-readers" "$HOME/ffmpeg" >> "$GITHUB_ENV"
set -euo pipefail

if [ "$#" -ne 2 ]; then
  echo "usage: $0 <directory> <ffmpeg prefix>" >&2
  exit 1
fi
mkdir -p "$1"
out="$(cd "$1" && pwd)"
ffmpeg="$(cd "$2" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"

build() {
  local name="$1"
  shift
  # shellcheck disable=SC2046 # pkg-config's flags are words
  cc -std=c99 -O2 -Wall -Wextra -Werror -o "$out/$name" "$here/readers/$name.c" \
    $(pkg-config "$@") >&2
}
build opusfile --cflags --libs opusfile
build vorbisfile --cflags --libs vorbisfile

# libFLAC 1.5.0, the release the laws were written beside, with Ogg.
flac_version=1.5.0
flac_sha256=f2c1c76592a82ffff8413ba3c4a1299b6c7ab06c734dee03fd88630485c2b920
flac="$out/libflac"
if [ ! -f "$flac/lib/pkgconfig/flac.pc" ]; then
  work="$(mktemp -d)"
  tarball="$work/flac-$flac_version.tar.xz"
  for url in \
    "https://downloads.xiph.org/releases/flac/flac-$flac_version.tar.xz" \
    "https://github.com/xiph/flac/releases/download/$flac_version/flac-$flac_version.tar.xz"; do
    if curl -fsSL --retry 3 -o "$tarball" "$url"; then
      break
    fi
  done
  echo "$flac_sha256  $tarball" | shasum -a 256 -c - >&2
  tar -xJf "$tarball" -C "$work"
  (
    cd "$work/flac-$flac_version"
    ./configure --prefix="$flac" --enable-static --disable-shared \
      --disable-cpplibs --disable-programs --disable-examples \
      --disable-doxygen-docs --with-ogg="$(pkg-config --variable=prefix ogg)" >&2
    make -j"$(sysctl -n hw.ncpu 2>/dev/null || nproc)" >&2
    make install >&2
  )
  rm -rf "$work"
fi
PKG_CONFIG_PATH="$flac/lib/pkgconfig" build flac --static --cflags --libs flac

PKG_CONFIG_PATH="$ffmpeg/lib/pkgconfig" build avformat --static --cflags --libs libavformat

echo "OGGOAT_OPUSFILE=$out/opusfile"
echo "OGGOAT_VORBISFILE=$out/vorbisfile"
echo "OGGOAT_FLAC=$out/flac"
echo "OGGOAT_AVFORMAT=$out/avformat"
