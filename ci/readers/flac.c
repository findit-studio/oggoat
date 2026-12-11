/* Reads an Ogg FLAC stream as libFLAC's players do: opens the stream of
 * the serial number given, or the file's first FLAC stream where none is
 * (`FLAC__stream_decoder_set_ogg_serial_number`), with the MD5 check on
 * (`FLAC__stream_decoder_set_md5_checking`), and decodes it to the end.
 * Prints one `name value` line each: what its STREAMINFO states — the
 * samples, the channels, the rate, and whether it states an MD5 — the
 * samples decoded, the errors met, whether the decoder came to the
 * stream's end, and whether the MD5 of the samples decoded is the one
 * stated (`FLAC__stream_decoder_finish`), as it is where the block states
 * none; or, where it refuses the file, the status it refused it with.
 * The reader laws run it (`tests/support/cli.rs`); `ci/readers.sh`
 * builds it against libFLAC 1.5.0, built from its release. */
#include <FLAC/stream_decoder.h>
#include <ctype.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>

struct read {
  unsigned long long decoded;
  unsigned errors;
};

static FLAC__StreamDecoderWriteStatus wrote(const FLAC__StreamDecoder *decoder,
                                            const FLAC__Frame *frame,
                                            const FLAC__int32 *const buffer[],
                                            void *data) {
  (void)decoder;
  (void)buffer;
  ((struct read *)data)->decoded += frame->header.blocksize;
  return FLAC__STREAM_DECODER_WRITE_STATUS_CONTINUE;
}

static void metadata(const FLAC__StreamDecoder *decoder, const FLAC__StreamMetadata *block,
                     void *data) {
  (void)decoder;
  (void)data;
  if (block->type != FLAC__METADATA_TYPE_STREAMINFO) {
    return;
  }
  const FLAC__StreamMetadata_StreamInfo *info = &block->data.stream_info;
  int md5 = 0;
  for (int at = 0; at < 16; at++) {
    md5 |= info->md5sum[at] != 0;
  }
  printf("total %llu\n", (unsigned long long)info->total_samples);
  printf("channels %u\n", info->channels);
  printf("rate %u\n", info->sample_rate);
  printf("md5_stated %d\n", md5);
}

static void failed(const FLAC__StreamDecoder *decoder, FLAC__StreamDecoderErrorStatus status,
                   void *data) {
  (void)decoder;
  (void)status;
  ((struct read *)data)->errors++;
}

int main(int argc, char **argv) {
  if (argc != 2 && argc != 3) {
    fprintf(stderr, "usage: %s <file> [serial]\n", argv[0]);
    return 2;
  }
  FLAC__StreamDecoder *decoder = FLAC__stream_decoder_new();
  if (decoder == NULL) {
    fprintf(stderr, "no decoder\n");
    return 1;
  }
  FLAC__stream_decoder_set_md5_checking(decoder, true);
  if (argc == 3) {
    /* A serial number is the 32 bits of a page's header, which libogg
     * holds in an `int`: read as the unsigned number it is, and handed on
     * as libogg's `int` of those bits, the same where `long` is 32 bits
     * (LLP64) as where it is 64. Decimal digits alone, from the first
     * character: `strtoul` would skip white space, take a `+`, and take a
     * `-` after white space as the number negated. */
    char *end = NULL;
    errno = 0;
    unsigned long serial = strtoul(argv[2], &end, 10);
    if (!isdigit((unsigned char)argv[2][0]) || errno != 0 || *end != '\0' ||
        serial > 0xFFFFFFFFul) {
      fprintf(stderr, "not a serial number: %s\n", argv[2]);
      FLAC__stream_decoder_delete(decoder);
      return 2;
    }
    long bits = serial <= 0x7FFFFFFFul ? (long)serial : -(long)(0xFFFFFFFFul - serial) - 1;
    FLAC__stream_decoder_set_ogg_serial_number(decoder, bits);
  }
  struct read read = {0, 0};
  FLAC__StreamDecoderInitStatus status =
      FLAC__stream_decoder_init_ogg_file(decoder, argv[1], wrote, metadata, failed, &read);
  if (status != FLAC__STREAM_DECODER_INIT_STATUS_OK) {
    printf("refused %d\n", (int)status);
    FLAC__stream_decoder_delete(decoder);
    return 0;
  }
  FLAC__bool processed = FLAC__stream_decoder_process_until_end_of_stream(decoder);
  int ended = FLAC__stream_decoder_get_state(decoder) == FLAC__STREAM_DECODER_END_OF_STREAM;
  printf("decoded %llu\n", read.decoded);
  printf("errors %u\n", read.errors);
  printf("ended %d\n", processed && ended);
  printf("md5_ok %d\n", FLAC__stream_decoder_finish(decoder) ? 1 : 0);
  FLAC__stream_decoder_delete(decoder);
  return 0;
}
