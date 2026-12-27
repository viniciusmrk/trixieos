#define MINIMP3_NO_STDIO
#define MINIMP3_IMPLEMENTATION
#include "minimp3.h"
#include <stdint.h>
#include <stddef.h>

typedef struct { int rate; int channels; int samples; } Mp3Info;

/* Decodifica MP3 inteiro de `in` (in_len bytes) para PCM16 em `out`.
 * out_max_samples = capacidade total em samples int16 (inclui canais).
 * Retorna total de samples int16 escritos, ou -1 em erro. */
int mp3_decode_all(const uint8_t *in, int in_len,
                   int16_t *out, int out_max_samples,
                   int *out_rate, int *out_channels) {
    mp3dec_t dec;
    mp3dec_init(&dec);
    int total = 0;
    int rate = 0, ch = 0;
    const uint8_t *p = in;
    int left = in_len;
    short pcm[MINIMP3_MAX_SAMPLES_PER_FRAME];
    while (left > 0) {
        mp3dec_frame_info_t info;
        int samples = mp3dec_decode_frame(&dec, p, left, pcm, &info);
        if (info.frame_bytes <= 0) {
            /* tenta avancar 1 byte para ressincronizar */
            p++; left--; continue;
        }
        p += info.frame_bytes;
        left -= info.frame_bytes;
        if (samples > 0) {
            rate = info.hz;
            ch = info.channels;
            int n = samples * info.channels;
            if (total + n > out_max_samples) n = out_max_samples - total;
            for (int i = 0; i < n; i++) out[total + i] = pcm[i];
            total += n;
            if (total >= out_max_samples) break;
        }
    }
    if (out_rate) *out_rate = rate;
    if (out_channels) *out_channels = ch;
    return (total > 0) ? total : -1;
}

/* memcpy/memset/memmove fornecidos pelo runtime Rust */
