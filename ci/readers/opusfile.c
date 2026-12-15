/* Reads an Ogg Opus file as opusfile's players do: opens it, which reads
 * the file's first Opus stream (`op_open_file`), and decodes it to the
 * end. Prints one `name value` line each: what the stream's header
 * states, the samples opusfile says the stream plays (`op_pcm_total`),
 * the samples it decoded, and the holes it met — or, where it refuses
 * the file, the error it refused it with.
 *
 * With `comment` after the file, reads instead the stream's comment, as
 * a player that shows its tags and its cover does: the vendor string and
 * each field of `op_tags`, in their order, and each
 * `METADATA_BLOCK_PICTURE` field through `opus_picture_tag_parse`.
 * Prints a line each:
 *
 *   vendor <string>
 *   field <string>
 *   picture <error>
 *   picture 0 <type> <MIME type> <description> <width> <height> <depth>
 *     <colours> <format> <data>
 *
 * the strings and the data in hexadecimal, `-` of none — or `refused
 * <error>` alone where opusfile refuses the file.
 *
 * With `samples` after the file, prints instead the samples decoded, and
 * a sum of every one of them, each channel's in turn (FNV-1a of their 32
 * bits each), by which the sound of two files is told to be the same.
 *
 * The reader laws run it (`tests/support/cli.rs`); `ci/readers.sh`
 * builds it. */
#include <opusfile.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static void hex(const unsigned char *bytes, size_t count) {
  putchar(' ');
  if (count == 0) {
    putchar('-');
  }
  for (size_t at = 0; at < count; at++) {
    printf("%02x", bytes[at]);
  }
}

static void comment(OggOpusFile *file) {
  const OpusTags *tags = op_tags(file, -1);
  printf("vendor");
  hex((const unsigned char *)tags->vendor, strlen(tags->vendor));
  putchar('\n');
  for (int nth = 0; nth < tags->comments; nth++) {
    const char *field = tags->user_comments[nth];
    if (opus_tagncompare("METADATA_BLOCK_PICTURE", 22, field) != 0) {
      printf("field");
      hex((const unsigned char *)field, (size_t)tags->comment_lengths[nth]);
      putchar('\n');
      continue;
    }
    OpusPictureTag picture;
    int error = opus_picture_tag_parse(&picture, field);
    printf("picture %d", error);
    if (error == 0) {
      printf(" %ld", (long)picture.type);
      hex((const unsigned char *)picture.mime_type, strlen(picture.mime_type));
      hex((const unsigned char *)picture.description, strlen(picture.description));
      printf(" %lu %lu %lu %lu %d", (unsigned long)picture.width,
             (unsigned long)picture.height, (unsigned long)picture.depth,
             (unsigned long)picture.colors, picture.format);
      hex(picture.data, picture.data_length);
      opus_picture_tag_clear(&picture);
    }
    putchar('\n');
  }
}

static uint64_t summed(uint64_t sum, float sample) {
  uint32_t bits;
  memcpy(&bits, &sample, sizeof bits);
  return (sum ^ bits) * 0x100000001B3u;
}

int main(int argc, char **argv) {
  int samples = argc == 3 && strcmp(argv[2], "samples") == 0;
  if (argc != 2 && !samples && !(argc == 3 && strcmp(argv[2], "comment") == 0)) {
    fprintf(stderr, "usage: %s <file> [comment | samples]\n", argv[0]);
    return 2;
  }
  int error = 0;
  OggOpusFile *file = op_open_file(argv[1], &error);
  if (file == NULL) {
    printf("refused %d\n", error);
    return 0;
  }
  if (argc == 3 && !samples) {
    comment(file);
    op_free(file);
    return 0;
  }
  const OpusHead *head = op_head(file, -1);
  if (!samples) {
    printf("channels %d\n", head->channel_count);
    printf("pre_skip %u\n", head->pre_skip);
    printf("input_rate %lu\n", (unsigned long)head->input_sample_rate);
    printf("gain %d\n", head->output_gain);
    printf("family %d\n", head->mapping_family);
    printf("streams %d\n", head->stream_count);
    printf("coupled %d\n", head->coupled_count);
    printf("pcm_total %lld\n", (long long)op_pcm_total(file, -1));
  }
  /* 120 ms at 48 kHz, of eight channels: the most a packet holds. */
  static float pcm[5760 * 8];
  long long decoded = 0;
  uint64_t sum = 0xCBF29CE484222325u;
  int holes = 0;
  int read;
  for (;;) {
    read = op_read_float(file, pcm, (int)(sizeof pcm / sizeof *pcm), NULL);
    if (read == OP_HOLE) {
      holes++;
      continue;
    }
    if (read <= 0) {
      break;
    }
    decoded += read;
    for (int at = 0; samples && at < read * head->channel_count; at++) {
      sum = summed(sum, pcm[at]);
    }
  }
  printf("decoded %lld\n", decoded);
  if (samples) {
    printf("sum %lld\n", (long long)(sum >> 1));
  }
  printf("holes %d\n", holes);
  printf("error %d\n", read < 0 ? read : 0);
  op_free(file);
  return 0;
}
