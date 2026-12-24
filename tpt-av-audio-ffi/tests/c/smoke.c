/*
 * C smoke test for tpt-av-audio-ffi. It uses only the public header, the way a
 * C application would: sessions, offline render, convert, inspect, and the
 * pull-model engine.
 *
 * Usage: smoke <scratch-dir>
 * Exit status 0 on success. Any failure prints the failing call and the
 * library's last-error message.
 */
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "tpt_av_audio.h"

#define CHECK(call)                                                          \
    do {                                                                     \
        TpAvStatus status_ = (call);                                         \
        if (status_ != TpAvStatus_Ok) {                                      \
            fprintf(stderr, "%s:%d: %s failed with status %d: %s\n",         \
                    __FILE__, __LINE__, #call, (int)status_,                 \
                    tpt_av_last_error_message());                            \
            return 1;                                                        \
        }                                                                    \
    } while (0)

#define EXPECT(cond)                                                         \
    do {                                                                     \
        if (!(cond)) {                                                       \
            fprintf(stderr, "%s:%d: expectation failed: %s\n", __FILE__,     \
                    __LINE__, #cond);                                        \
            return 1;                                                        \
        }                                                                    \
    } while (0)

static void put_u16(unsigned char *p, uint16_t v) {
    p[0] = (unsigned char)(v & 0xFF);
    p[1] = (unsigned char)(v >> 8);
}

static void put_u32(unsigned char *p, uint32_t v) {
    put_u16(p, (uint16_t)(v & 0xFFFF));
    put_u16(p + 2, (uint16_t)(v >> 16));
}

/* Writes a canonical 16-bit stereo 48 kHz WAV of a constant level. */
static int write_tone_wav(const char *path, uint32_t frames) {
    const uint16_t channels = 2;
    const uint32_t data_bytes = frames * channels * 2;
    unsigned char header[44];
    FILE *f = fopen(path, "wb");
    if (!f) {
        fprintf(stderr, "cannot create %s\n", path);
        return 0;
    }
    memcpy(header, "RIFF", 4);
    put_u32(header + 4, 36 + data_bytes);
    memcpy(header + 8, "WAVEfmt ", 8);
    put_u32(header + 16, 16);
    put_u16(header + 20, 1); /* PCM */
    put_u16(header + 22, channels);
    put_u32(header + 24, 48000);
    put_u32(header + 28, 48000 * channels * 2);
    put_u16(header + 32, channels * 2);
    put_u16(header + 34, 16);
    memcpy(header + 36, "data", 4);
    put_u32(header + 40, data_bytes);
    fwrite(header, 1, sizeof header, f);
    for (uint32_t i = 0; i < frames * channels; i++) {
        unsigned char sample[2];
        put_u16(sample, (uint16_t)(int16_t)12000);
        fwrite(sample, 1, 2, f);
    }
    fclose(f);
    return 1;
}

static int run(const char *dir) {
    char tone[512], mix[512], flac[512];
    snprintf(tone, sizeof tone, "%s/tone.wav", dir);
    snprintf(mix, sizeof mix, "%s/mix.wav", dir);
    snprintf(flac, sizeof flac, "%s/mix.flac", dir);
    if (!write_tone_wav(tone, 4800)) return 1;

    /* Build a session: one track, one asset, one clip. */
    TpAvSession *session = NULL;
    CHECK(tpt_av_session_new("smoke", 48000, &session));

    uint64_t track = 0, asset = 0, clip = 0;
    CHECK(tpt_av_session_add_track(session, "lead", &track));
    CHECK(tpt_av_session_add_asset(session, tone, &asset));
    CHECK(tpt_av_session_add_clip(session, track, asset, 0, 4800, &clip));

    uint64_t frames = 0;
    CHECK(tpt_av_session_duration_frames(session, &frames));
    EXPECT(frames == 4800);

    uint32_t errors = 99, warnings = 99;
    CHECK(tpt_av_session_validate(session, &errors, &warnings));
    EXPECT(errors == 0 && warnings == 0);

    /* Offline render to WAV, then inspect the result. */
    CHECK(tpt_av_session_render(session, mix, TPT_AV_FORMAT_PCM16));
    TpAvAudioInfo info;
    CHECK(tpt_av_inspect(mix, &info));
    EXPECT(info.frames == 4800 && info.channels == 2 && info.sample_rate == 48000);

    /* Convert the same audio to FLAC. The file must start with the fLaC marker. */
    CHECK(tpt_av_convert(tone, flac, TPT_AV_FORMAT_FLAC16));
    FILE *f = fopen(flac, "rb");
    EXPECT(f != NULL);
    char marker[4] = {0};
    EXPECT(fread(marker, 1, 4, f) == 4);
    fclose(f);
    EXPECT(memcmp(marker, "fLaC", 4) == 0);

    /* Real-time engine, pull model: render one block at the audio callback's size. */
    TpAvEngine *engine = NULL;
    CHECK(tpt_av_engine_create(session, 256, 2, &engine));
    float block[256 * 2];
    CHECK(tpt_av_engine_render(engine, block, 256));
    int audible = 0;
    for (size_t i = 0; i < sizeof block / sizeof block[0]; i++) {
        if (block[i] > 0.1f || block[i] < -0.1f) audible = 1;
    }
    EXPECT(audible);

    /* Wrong block size is refused, with a message. */
    TpAvStatus bad = tpt_av_engine_render(engine, block, 128);
    EXPECT(bad == TpAvStatus_InvalidArgument);
    EXPECT(tpt_av_last_error_message() != NULL);

    tpt_av_engine_free(engine);
    tpt_av_session_free(session);
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "usage: %s <scratch-dir>\n", argv[0]);
        return 2;
    }
    int code = run(argv[1]);
    if (code == 0) printf("smoke: ok\n");
    return code;
}
