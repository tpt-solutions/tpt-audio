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

    /* Waveform overview of the tone: 4800 frames at 100 buckets/s is 10 buckets. */
    TpAvOverview *overview = NULL;
    CHECK(tpt_av_overview_from_file(tone, 100, &overview));
    TpAvOverviewInfo oinfo;
    CHECK(tpt_av_overview_info(overview, &oinfo));
    EXPECT(oinfo.bucket_count == 10 && oinfo.channels == 2);
    EXPECT(oinfo.sample_rate == 48000 && oinfo.buckets_per_second == 100);
    float omin = 0.0f, omax = 0.0f;
    CHECK(tpt_av_overview_min_max(overview, 0, &omin, &omax));
    EXPECT(omax > 0.3f && omax < 0.4f && omin > 0.3f);
    /* Bucket 10 is past the end of a 10-bucket overview. */
    EXPECT(tpt_av_overview_min_max(overview, 10, &omin, &omax) == TpAvStatus_InvalidArgument);
    CHECK(tpt_av_overview_min_max_window(overview, 0, 4800, &omin, &omax));
    EXPECT(omax > 0.3f);
    tpt_av_overview_free(overview);

    /* Background decode: queue the tone, poll until it completes, then read it back. */
    TpAvEngine *decoder = NULL;
    CHECK(tpt_av_engine_create(session, 256, 2, &decoder));
    uint64_t queued = 0;
    EXPECT(tpt_av_engine_queue_asset(decoder, tone, &queued) == TpAvStatus_InvalidConfig);
    CHECK(tpt_av_engine_spawn_decode_workers(decoder, 1));
    CHECK(tpt_av_engine_queue_asset(decoder, tone, &queued));
    uint64_t done = 0;
    size_t written = 0;
    /* Bounded busy-wait: C99 has no portable sleep, and a 4800-frame decode is quick. */
    for (long spins = 0; spins < 50000000L && written == 0; spins++) {
        CHECK(tpt_av_engine_poll_completed(decoder, &done, 1, &written));
    }
    EXPECT(written == 1 && done == queued);
    TpAvOverview *decoded = NULL;
    CHECK(tpt_av_engine_overview(decoder, done, 100, &decoded));
    CHECK(tpt_av_overview_info(decoded, &oinfo));
    EXPECT(oinfo.bucket_count == 10);
    tpt_av_overview_free(decoded);
    CHECK(tpt_av_engine_finish_decode_workers(decoder));
    tpt_av_engine_free(decoder);

    tpt_av_engine_free(engine);
    tpt_av_session_free(session);
    return 0;
}

/* Loads a CLAP bundle (the clap-gain fixture) and checks parameters, processing,
 * and clamping. Only runs when a bundle path is passed on the command line. */
static int run_plugin(const char *bundle) {
    TpAvPlugin *plugin = NULL;
    CHECK(tpt_av_plugin_load(bundle, 48000.0, 2, 512, &plugin));

    const char *name = NULL;
    CHECK(tpt_av_plugin_name(plugin, &name));
    EXPECT(strcmp(name, "TPT Test Gain") == 0);

    size_t count = 0;
    CHECK(tpt_av_plugin_parameter_count(plugin, &count));
    EXPECT(count == 1);
    TpAvParameterInfo info;
    CHECK(tpt_av_plugin_parameter_info(plugin, 0, &info));
    EXPECT(info.id == 0 && info.default_value > 0.49f && info.default_value < 0.51f);
    EXPECT(tpt_av_plugin_set_parameter(plugin, 99, 0.5f) == TpAvStatus_NotFound);

    /* Default gain 0.5 halves a constant 0.8 block, processed in place. */
    float block[512 * 2];
    for (size_t i = 0; i < sizeof block / sizeof block[0]; i++) block[i] = 0.8f;
    CHECK(tpt_av_plugin_process(plugin, block, 256));
    EXPECT(block[0] > 0.39f && block[0] < 0.41f);

    /* Gain 1.0 passes the block through; an oversized block is refused. */
    CHECK(tpt_av_plugin_set_parameter(plugin, 0, 1.0f));
    for (size_t i = 0; i < sizeof block / sizeof block[0]; i++) block[i] = 0.8f;
    CHECK(tpt_av_plugin_process(plugin, block, 256));
    EXPECT(block[0] > 0.79f && block[0] < 0.81f);
    EXPECT(tpt_av_plugin_process(plugin, block, 513) == TpAvStatus_InvalidArgument);

    size_t dropped = 99;
    CHECK(tpt_av_plugin_dropped_events(plugin, &dropped));
    EXPECT(dropped == 0);

    tpt_av_plugin_free(plugin);
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 2 && argc != 3) {
        fprintf(stderr, "usage: %s <scratch-dir> [clap-bundle]\n", argv[0]);
        return 2;
    }
    int code = run(argv[1]);
    if (code == 0 && argc == 3) code = run_plugin(argv[2]);
    if (code == 0) printf("smoke: ok\n");
    return code;
}
