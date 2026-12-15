/* Reads an Ogg FLAC stream as libFLAC's players do: opens the stream of
 * the serial number given, or the file's first FLAC stream where none is
 * (`FLAC__stream_decoder_set_ogg_serial_number`), with the MD5 check on
 * (`FLAC__stream_decoder_set_md5_checking`), and decodes it to the end.
 * Prints one `name value` line each: what its STREAMINFO states — the
 * samples, the channels, the rate, the bits of a sample, the least and
 * the most samples of a block and bytes of a frame, and whether it
 * states an MD5 — the
 * samples decoded, the errors met, whether the decoder came to the
 * stream's end, and whether the MD5 of the samples decoded is the one
 * stated (`FLAC__stream_decoder_finish`), as it is where the block states
 * none; or, where it refuses the file, the status it refused it with.
 *
 * With `comment` after the serial number, reads the stream's blocks
 * alone, and prints instead the samples and the MD5 its STREAMINFO states
 * and its comment, a line each, the strings in hexadecimal, `-` of none:
 *
 *   total <samples>
 *   md5 <bytes>
 *   vendor <string>
 *   field <string>
 *
 * With `seeks` after the serial number, and samples after it, decodes the
 * stream to its end and keeps what it plays, then seeks to each sample
 * with a decoder opened afresh (`FLAC__stream_decoder_seek_absolute`).
 * Prints the samples decoded, and for each sample sought a line of it and
 * of what the seek came to: 1 where the samples returned are the ones
 * played from there, 0 where they are others, and -1 where it failed.
 *
 * The reader laws run it (`tests/support/cli.rs`); `ci/readers.sh`
 * builds it against libFLAC 1.5.0, built from its release. */
#include <FLAC/stream_decoder.h>
#include <ctype.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct read {
  int comment;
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

static void line(const char *name, const FLAC__byte *bytes, size_t length) {
  printf("%s %s", name, length == 0 ? "-" : "");
  for (size_t at = 0; at < length; at++) {
    printf("%02x", bytes[at]);
  }
  putchar('\n');
}

static void metadata(const FLAC__StreamDecoder *decoder, const FLAC__StreamMetadata *block,
                     void *data) {
  (void)decoder;
  int comment = ((struct read *)data)->comment;
  if (comment && block->type == FLAC__METADATA_TYPE_VORBIS_COMMENT) {
    const FLAC__StreamMetadata_VorbisComment *tags = &block->data.vorbis_comment;
    line("vendor", tags->vendor_string.entry, tags->vendor_string.length);
    for (FLAC__uint32 nth = 0; nth < tags->num_comments; nth++) {
      line("field", tags->comments[nth].entry, tags->comments[nth].length);
    }
  }
  if (block->type != FLAC__METADATA_TYPE_STREAMINFO) {
    return;
  }
  const FLAC__StreamMetadata_StreamInfo *info = &block->data.stream_info;
  if (comment) {
    printf("total %llu\n", (unsigned long long)info->total_samples);
    line("md5", info->md5sum, 16);
    return;
  }
  int md5 = 0;
  for (int at = 0; at < 16; at++) {
    md5 |= info->md5sum[at] != 0;
  }
  printf("total %llu\n", (unsigned long long)info->total_samples);
  printf("channels %u\n", info->channels);
  printf("rate %u\n", info->sample_rate);
  printf("bits %u\n", info->bits_per_sample);
  printf("min_block %u\n", info->min_blocksize);
  printf("max_block %u\n", info->max_blocksize);
  printf("min_frame %u\n", info->min_framesize);
  printf("max_frame %u\n", info->max_framesize);
  printf("md5_stated %d\n", md5);
}

static void failed(const FLAC__StreamDecoder *decoder, FLAC__StreamDecoderErrorStatus status,
                   void *data) {
  (void)decoder;
  (void)status;
  ((struct read *)data)->errors++;
}

/* The samples a decoder hands over, the channels of each side by side. */
struct kept {
  FLAC__int32 *samples;
  size_t count;
  size_t room;
  unsigned channels;
};

static FLAC__StreamDecoderWriteStatus keep(const FLAC__StreamDecoder *decoder,
                                           const FLAC__Frame *frame,
                                           const FLAC__int32 *const buffer[], void *data) {
  (void)decoder;
  struct kept *kept = data;
  size_t more = (size_t)frame->header.blocksize * frame->header.channels;
  if (kept->count + more > kept->room) {
    size_t room = 2 * (kept->count + more);
    FLAC__int32 *samples = realloc(kept->samples, room * sizeof *samples);
    if (samples == NULL) {
      return FLAC__STREAM_DECODER_WRITE_STATUS_ABORT;
    }
    kept->samples = samples;
    kept->room = room;
  }
  kept->channels = frame->header.channels;
  for (unsigned at = 0; at < frame->header.blocksize; at++) {
    for (unsigned channel = 0; channel < kept->channels; channel++) {
      kept->samples[kept->count++] = buffer[channel][at];
    }
  }
  return FLAC__STREAM_DECODER_WRITE_STATUS_CONTINUE;
}

static void passed(const FLAC__StreamDecoder *decoder, FLAC__StreamDecoderErrorStatus status,
                   void *data) {
  (void)decoder;
  (void)status;
  (void)data;
}

/* A decoder of the stream `serial` of `path`, which hands its samples to
 * `kept`, read through its blocks; or none, where libFLAC refuses it. */
static FLAC__StreamDecoder *opened(const char *path, long serial, struct kept *kept) {
  FLAC__StreamDecoder *decoder = FLAC__stream_decoder_new();
  if (decoder == NULL) {
    return NULL;
  }
  FLAC__stream_decoder_set_ogg_serial_number(decoder, serial);
  if (FLAC__stream_decoder_init_ogg_file(decoder, path, keep, NULL, passed, kept) !=
          FLAC__STREAM_DECODER_INIT_STATUS_OK ||
      !FLAC__stream_decoder_process_until_end_of_metadata(decoder)) {
    FLAC__stream_decoder_delete(decoder);
    return NULL;
  }
  return decoder;
}

/* What a seek to the sample `target` comes to, beside `played`, the
 * stream's samples from its start. */
static int sought(const char *path, long serial, unsigned long long target,
                  const struct kept *played) {
  struct kept kept = {NULL, 0, 0, 0};
  FLAC__StreamDecoder *decoder = opened(path, serial, &kept);
  int came = -1;
  if (decoder != NULL && FLAC__stream_decoder_seek_absolute(decoder, target)) {
    size_t from = (size_t)target * played->channels;
    came = kept.count != 0 && kept.channels == played->channels && from <= played->count &&
           kept.count <= played->count - from &&
           memcmp(kept.samples, played->samples + from, kept.count * sizeof *kept.samples) == 0;
  }
  FLAC__stream_decoder_delete(decoder);
  free(kept.samples);
  return came;
}

static int seeks(const char *path, long serial, int targets, char **target) {
  struct kept played = {NULL, 0, 0, 0};
  FLAC__StreamDecoder *decoder = opened(path, serial, &played);
  if (decoder == NULL || !FLAC__stream_decoder_process_until_end_of_stream(decoder)) {
    fprintf(stderr, "a stream not played to its end: %s\n", path);
    FLAC__stream_decoder_delete(decoder);
    free(played.samples);
    return 1;
  }
  FLAC__stream_decoder_delete(decoder);
  printf("decoded %zu\n", played.channels == 0 ? 0 : played.count / played.channels);
  for (int nth = 0; nth < targets; nth++) {
    unsigned long long sample = strtoull(target[nth], NULL, 10);
    printf("%llu %d\n", sample, sought(path, serial, sample, &played));
  }
  free(played.samples);
  return 0;
}

int main(int argc, char **argv) {
  int comment = argc == 4 && strcmp(argv[3], "comment") == 0;
  int seek = argc >= 5 && strcmp(argv[3], "seeks") == 0;
  if (argc != 2 && argc != 3 && !comment && !seek) {
    fprintf(stderr, "usage: %s <file> [serial [comment | seeks <sample>...]]\n", argv[0]);
    return 2;
  }
  FLAC__StreamDecoder *decoder = FLAC__stream_decoder_new();
  if (decoder == NULL) {
    fprintf(stderr, "no decoder\n");
    return 1;
  }
  FLAC__stream_decoder_set_md5_checking(decoder, true);
  if (argc >= 3) {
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
    if (seek) {
      FLAC__stream_decoder_delete(decoder);
      return seeks(argv[1], bits, argc - 4, argv + 4);
    }
    FLAC__stream_decoder_set_ogg_serial_number(decoder, bits);
  }
  if (comment) {
    FLAC__stream_decoder_set_metadata_respond(decoder, FLAC__METADATA_TYPE_VORBIS_COMMENT);
  }
  struct read read = {comment, 0, 0};
  FLAC__StreamDecoderInitStatus status =
      FLAC__stream_decoder_init_ogg_file(decoder, argv[1], wrote, metadata, failed, &read);
  if (status != FLAC__STREAM_DECODER_INIT_STATUS_OK) {
    printf("refused %d\n", (int)status);
    FLAC__stream_decoder_delete(decoder);
    return 0;
  }
  if (comment) {
    FLAC__stream_decoder_process_until_end_of_metadata(decoder);
    FLAC__stream_decoder_finish(decoder);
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
