#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef void (*OrbynMacosSpeechCallback)(int32_t kind, const char *text, void *ctx);

bool orbyn_macos_speech_analyzer_is_available(const char *l) { (void)l; return false; }
void *orbyn_macos_speech_analyzer_start(const char *l, uint32_t r, OrbynMacosSpeechCallback cb, void *c, char *e, size_t n) {
    (void)l; (void)r; (void)cb; (void)c;
    if (e && n > 0) {
        const char *m = "macOS 26+ SpeechAnalyzer requires Xcode SDK 26 or newer.";
        size_t k = strlen(m);
        if (k >= n) k = n - 1;
        memcpy(e, m, k);
        e[k] = '\0';
    }
    return NULL;
}
bool orbyn_macos_speech_analyzer_push_pcm(void *h, const float *s, size_t n) { (void)h; (void)s; (void)n; return false; }
void orbyn_macos_speech_analyzer_finish(void *h) { (void)h; }
void orbyn_macos_speech_analyzer_cancel(void *h) { (void)h; }
void orbyn_macos_speech_analyzer_destroy(void *h) { (void)h; }
