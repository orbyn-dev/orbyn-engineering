#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef void (*OrbynMacosSpeechCallback)(int32_t kind, const char *text, void *ctx);

bool orbyn_macos_speech_analyzer_is_available(const char *locale_utf8) {
    (void)locale_utf8;
    return false;
}

void *orbyn_macos_speech_analyzer_start(
    const char *locale_utf8, uint32_t sample_rate_hz,
    OrbynMacosSpeechCallback cb, void *ctx, char *err_buf, size_t err_len
) {
    (void)locale_utf8; (void)sample_rate_hz; (void)cb; (void)ctx;
    if (err_buf != NULL && err_len > 0) {
        const char *msg = "macOS 26+ SpeechAnalyzer requires Xcode SDK 26 or newer.";
        size_t len = strlen(msg);
        if (len >= err_len) len = err_len - 1;
        memcpy(err_buf, msg, len);
        err_buf[len] = '\0';
    }
    return NULL;
}

bool orbyn_macos_speech_analyzer_push_pcm(void *handle, const float *samples, size_t count) {
    (void)handle; (void)samples; (void)count;
    return false;
}

void orbyn_macos_speech_analyzer_finish(void *handle) { (void)handle; }
void orbyn_macos_speech_analyzer_cancel(void *handle) { (void)handle; }
void orbyn_macos_speech_analyzer_destroy(void *handle) { (void)handle; }
