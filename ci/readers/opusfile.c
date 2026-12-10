/* Reads an Ogg Opus file as opusfile's players do: opens it, which reads
 * the file's first Opus stream (`op_open_file`), and decodes it to the
 * end. Prints one `name value` line each: what the stream's header
 * states, the samples opusfile says the stream plays (`op_pcm_total`),
 * the samples it decoded, and the holes it met — or, where it refuses
 * the file, the error it refused it with. The reader laws run it
 * (`tests/support/cli.rs`); `ci/readers.sh` builds it. */
#include <opusfile.h>
#include <stdio.h>

int main(int argc, char **argv) {
  if (argc != 2) {
    fprintf(stderr, "usage: %s <file>\n", argv[0]);
    return 2;
  }
  int error = 0;
  OggOpusFile *file = op_open_file(argv[1], &error);
  if (file == NULL) {
    printf("refused %d\n", error);
    return 0;
  }
  const OpusHead *head = op_head(file, -1);
  printf("channels %d\n", head->channel_count);
  printf("pre_skip %u\n", head->pre_skip);
  printf("pcm_total %lld\n", (long long)op_pcm_total(file, -1));
  /* 120 ms at 48 kHz, of eight channels: the most a packet holds. */
  static float pcm[5760 * 8];
  long long decoded = 0;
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
  }
  printf("decoded %lld\n", decoded);
  printf("holes %d\n", holes);
  printf("error %d\n", read < 0 ? read : 0);
  op_free(file);
  return 0;
}
