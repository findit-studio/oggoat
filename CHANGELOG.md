# UNRELEASED

FEATURES

- The Ogg writer ([findit-studio/mediaio#97]): sans-I/O, constant memory, fallible allocation.
  - `crc`: the page checksum (CRC-32, polynomial `0x04C11DB7`, not reflected), folded by carry-less multiplication on x86_64 (`PCLMULQDQ`) and aarch64 (`PMULL`), by table elsewhere.
  - `page`: the framing of one logical stream over a buffer the caller gives: lacing, continued packets, granule positions, the first and last page marks, serial numbers and page sequence numbers.
  - `comment`: the comment header, with metadata and chapters, encoded into a buffer the caller gives.
  - `mapping`: the header packets and granule position rule of Opus, Vorbis, FLAC, Theora and VP8.
  - `mux` (feature `alloc`): the multiplexer. Every stream's first page first, each stream's headers flushed where its mapping demands, one page buffer a stream allocated once at open.
  - `io` (feature `std`): the adapter over a `std::io::Write`.

[findit-studio/mediaio#97]: https://github.com/findit-studio/mediaio/issues/97
