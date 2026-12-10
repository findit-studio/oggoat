#!/bin/bash
# Builds the reader programs the reader laws run beside FFmpeg's —
# opusfile's and libvorbisfile's (`ci/readers/*.c`) — into a directory,
# against the libraries pkg-config finds, and prints the variables that
# point the laws at them (`tests/support/cli.rs`):
#
#   bash ci/readers.sh "$HOME/oggoat-readers" >> "$GITHUB_ENV"
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <directory>" >&2
  exit 1
fi
out="$1"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$out"

build() {
  local name="$1" package="$2"
  # shellcheck disable=SC2046 # pkg-config's flags are words
  cc -std=c99 -O2 -Wall -Wextra -Werror -o "$out/$name" "$here/readers/$name.c" \
    $(pkg-config --cflags --libs "$package") >&2
}
build opusfile opusfile
build vorbisfile vorbisfile

echo "OGGOAT_OPUSFILE=$out/opusfile"
echo "OGGOAT_VORBISFILE=$out/vorbisfile"
