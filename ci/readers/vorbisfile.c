/* Reads an Ogg Vorbis file as libvorbisfile's players do: opens it
 * (`ov_fopen`) and decodes it to the end. Prints one `name value` line
 * each: what the stream's header states, the samples libvorbisfile says
 * the stream plays (`ov_pcm_total`), the samples it decoded, and the
 * holes it met — or, where it refuses the file, the error it refused it
 * with. The reader laws run it (`tests/support/cli.rs`);
 * `ci/readers.sh` builds it. */
#include <stdio.h>
#include <vorbis/vorbisfile.h>

int main(int argc, char **argv) {
  if (argc != 2) {
    fprintf(stderr, "usage: %s <file>\n", argv[0]);
    return 2;
  }
  OggVorbis_File file;
  int error = ov_fopen(argv[1], &file);
  if (error != 0) {
    printf("refused %d\n", error);
    return 0;
  }
  vorbis_info *info = ov_info(&file, -1);
  printf("channels %d\n", info->channels);
  printf("rate %ld\n", info->rate);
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
