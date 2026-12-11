/* Reads an Ogg file as an application of FFmpeg's libavformat does:
 * opens it (`avformat_open_input`) and finds what its streams hold
 * (`avformat_find_stream_info`). Prints one line for each thing
 * libavformat hands the application of it — each string as the hex of
 * its bytes, `-` of none:
 *
 *   stream <index> <codec> <attached picture: 0 or 1> <width> <height>
 *   timing <stream> <start time> <duration> <time base numerator> <denominator>
 *   extradata <stream> <the codec's extradata>
 *   tag <stream> <name> <value>
 *   picture <stream> <data>
 *   chapter <index> <id> <start> <time base numerator> <denominator>
 *   chapter_tag <index> <name> <value>
 *
 * in the order of the streams and of each dictionary; or, where it
 * refuses the file, `refused <error>`. The reader laws run it
 * (`tests/support/cli.rs`); `ci/readers.sh` builds it against the pinned
 * FFmpeg's libraries. */
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/dict.h>
#include <libavutil/log.h>
#include <stdio.h>
#include <string.h>

static void hex(const unsigned char *bytes, size_t length) {
  if (length == 0) {
    fputs(" -", stdout);
    return;
  }
  putchar(' ');
  for (size_t at = 0; at < length; at++) {
    printf("%02x", bytes[at]);
  }
}

static void text(const char *string) {
  hex((const unsigned char *)string, string == NULL ? 0 : strlen(string));
}

static void tags(const char *kind, unsigned index, const AVDictionary *dictionary) {
  const AVDictionaryEntry *entry = NULL;
  while ((entry = av_dict_iterate(dictionary, entry)) != NULL) {
    printf("%s %u", kind, index);
    text(entry->key);
    text(entry->value);
    putchar('\n');
  }
}

int main(int argc, char **argv) {
  if (argc != 2) {
    fprintf(stderr, "usage: %s <file>\n", argv[0]);
    return 2;
  }
  av_log_set_level(AV_LOG_QUIET);
  AVFormatContext *format = NULL;
  int error = avformat_open_input(&format, argv[1], NULL, NULL);
  if (error < 0) {
    printf("refused %d\n", error);
    return 0;
  }
  error = avformat_find_stream_info(format, NULL);
  if (error < 0) {
    printf("refused %d\n", error);
    avformat_close_input(&format);
    return 0;
  }
  for (unsigned index = 0; index < format->nb_streams; index++) {
    const AVStream *stream = format->streams[index];
    const AVCodecParameters *parameters = stream->codecpar;
    int attached = (stream->disposition & AV_DISPOSITION_ATTACHED_PIC) != 0;
    printf("stream %u %s %d %d %d\n", index, avcodec_get_name(parameters->codec_id), attached,
           parameters->width, parameters->height);
    printf("timing %u %lld %lld %d %d\n", index, (long long)stream->start_time,
           (long long)stream->duration, stream->time_base.num, stream->time_base.den);
    printf("extradata %u", index);
    hex(parameters->extradata,
        parameters->extradata_size < 0 ? 0 : (size_t)parameters->extradata_size);
    putchar('\n');
    tags("tag", index, stream->metadata);
    if (attached) {
      printf("picture %u", index);
      hex(stream->attached_pic.data, (size_t)stream->attached_pic.size);
      putchar('\n');
    }
  }
  for (unsigned index = 0; index < format->nb_chapters; index++) {
    const AVChapter *chapter = format->chapters[index];
    printf("chapter %u %lld %lld %d %d\n", index, (long long)chapter->id,
           (long long)chapter->start, chapter->time_base.num, chapter->time_base.den);
    tags("chapter_tag", index, chapter->metadata);
  }
  avformat_close_input(&format);
  return 0;
}
