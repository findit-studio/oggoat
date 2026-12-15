# UNRELEASED

FEATURES

- The Ogg writer ([findit-studio/mediaio#97]): sans-I/O, constant memory, fallible allocation.
  - `crc`: the page checksum (CRC-32, polynomial `0x04C11DB7`, not reflected), folded by carry-less multiplication on x86_64 (`PCLMULQDQ`) and aarch64 (`PMULL`), by table elsewhere.
  - `page`: the framing of one logical stream over a buffer the caller gives: lacing, continued packets, granule positions, the first and last page marks, serial numbers and page sequence numbers.
  - `comment`: the comment header, with metadata, chapters and pictures, encoded into a buffer the caller gives.
  - `picture`: a picture of a comment, made of an image's bytes: its MIME type and its size are read from them.
  - `mapping`: the header packets and granule position rule of Opus, Vorbis, FLAC, Theora and VP8.
  - `mux` (feature `alloc`): the multiplexer. Every stream's first page first, each stream's headers flushed where its mapping demands, one page buffer a stream allocated once at open.
  - `io` (feature `std`): the adapter over a `std::io::Write`, and over a `std::io::Seek`, where a FLAC stream's length is restated at its end.

[findit-studio/mediaio#97]: https://github.com/findit-studio/mediaio/issues/97
