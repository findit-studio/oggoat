/* Reads an Ogg Vorbis file as libvorbisfile's players do: opens it
 * (`ov_fopen`) and decodes it to the end. Prints one `name value` line
 * each: what the stream's header states, the samples libvorbisfile says
 * the stream plays (`ov_pcm_total`), the samples it decoded, and the
 * holes it met — or, where it refuses the file, the error it refused it
 * with.
 *
 * With `comment` after the file, prints instead the stream's comment
 * (`ov_comment`), a line each, the strings in hexadecimal, `-` of none:
 *
 *   vendor <string>
 *   field <string>
 *
 * The reader laws run it (`tests/support/cli.rs`); `ci/readers.sh`
 * builds it. */
#include <stdio.h>
#include <string.h>
#include <vorbis/vorbisfile.h>

static void line(const char *name, const char *string, size_t length) {
  printf("%s %s", name, length == 0 ? "-" : "");
  for (size_t at = 0; at < length; at++) {
    printf("%02x", (unsigned char)string[at]);
  }
  putchar('\n');
}

int main(int argc, char **argv) {
  if (argc != 2 && !(argc == 3 && strcmp(argv[2], "comment") == 0)) {
    fprintf(stderr, "usage: %s <file> [comment]\n", argv[0]);
    return 2;
  }
  OggVorbis_File file;
  int error = ov_fopen(argv[1], &file);
  if (error != 0) {
    printf("refused %d\n", error);
    return 0;
  }
  if (argc == 3) {
    const vorbis_comment *comment = ov_comment(&file, -1);
    line("vendor", comment->vendor, strlen(comment->vendor));
    for (int nth = 0; nth < comment->comments; nth++) {
      line("field", comment->user_comments[nth], (size_t)comment->comment_lengths[nth]);
    }
    ov_clear(&file);
    return 0;
  }
  vorbis_info *info = ov_info(&file, -1);
  printf("channels %d\n", info->channels);
  printf("rate %ld\n", info->rate);
  printf("bitrate_upper %ld\n", info->bitrate_upper);
  printf("bitrate_nominal %ld\n", info->bitrate_nominal);
  printf("bitrate_lower %ld\n", info->bitrate_lower);
  printf("pcm_total %lld\n", (long long)ov_pcm_total(&file, -1));
  long long decoded = 0;
  int holes = 0;
  long read;
  for (;;) {
    float **pcm;
    int section;
    read = ov_read_float(&file, &pcm, 4096, &section);
    if (read == OV_HOLE) {
      holes++;
      continue;
    }
    if (read <= 0) {
      break;
    }
    decoded += read;
  }
  printf("decoded %lld\n", decoded);
  printf("holes %d\n", holes);
  printf("error %ld\n", read < 0 ? read : 0);
  ov_clear(&file);
  return 0;
}
