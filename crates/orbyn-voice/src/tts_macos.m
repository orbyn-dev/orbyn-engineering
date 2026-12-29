#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>

#include <math.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef void (*OrbynMacosTtsCompletionCallback)(uint64_t generation, bool cancelled, void *ctx);

@interface OrbynMacosTtsSynthesizer : NSObject <AVSpeechSynthesizerDelegate>
@property (nonatomic, strong) NSCondition *cond;
@property (nonatomic, strong) AVSpeechSynthesizer *synthesizer;
@property (nonatomic, strong, nullable) AVSpeechUtterance *currentUtterance;
@property (nonatomic, assign) BOOL speakingActive;
@property (nonatomic, assign) BOOL playbackStarted;
@property (nonatomic, assign) BOOL pausedActive;
@property (nonatomic, assign) uint64_t utteranceGeneration;
@property (nonatomic, assign) BOOL detached;
@property (nonatomic, assign) NSUInteger inFlightCallbacks;
@property (nonatomic, assign) OrbynMacosTtsCompletionCallback completionCallback;
@property (nonatomic, assign) void *completionCtx;
@end

@implementation OrbynMacosTtsSynthesizer

- (instancetype)init {
    if ((self = [super init])) {
        _cond = [[NSCondition alloc] init];
        _synthesizer = [[AVSpeechSynthesizer alloc] init];
        _synthesizer.delegate = self;
    }
    return self;
}

- (void)invokeCallback:(OrbynMacosTtsCompletionCallback)cb
            generation:(uint64_t)gen
             cancelled:(BOOL)cancelled
                   ctx:(void *)ctx {
    if (cb == NULL) return;
    cb(gen, cancelled ? true : false, ctx);
    [self.cond lock];
    if (self.inFlightCallbacks > 0) self.inFlightCallbacks -= 1;
    if (self.inFlightCallbacks == 0) [self.cond broadcast];
    [self.cond unlock];
}

- (void)notifyCompletionForUtterance:(AVSpeechUtterance *)utterance cancelled:(BOOL)cancelled {
    OrbynMacosTtsCompletionCallback cb = NULL;
    void *ctx = NULL;
    uint64_t gen = 0;

    [self.cond lock];
    if (utterance != nil && self.currentUtterance == utterance) {
        self.speakingActive = NO;
        self.pausedActive = NO;
        self.currentUtterance = nil;
        gen = self.utteranceGeneration;
        if (!self.detached && self.completionCallback != NULL) {
            cb = self.completionCallback;
            ctx = self.completionCtx;
            self.inFlightCallbacks += 1;
        }
    }
    [self.cond unlock];
    [self invokeCallback:cb generation:gen cancelled:cancelled ctx:ctx];
}

- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didStartSpeechUtterance:(AVSpeechUtterance *)utterance {
    (void)synthesizer;
    [self.cond lock];
    if (!self.detached && self.currentUtterance == utterance && self.speakingActive) {
        self.playbackStarted = YES;
    }
    [self.cond unlock];
}

- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didFinishSpeechUtterance:(AVSpeechUtterance *)utterance {
    (void)synthesizer;
    [self notifyCompletionForUtterance:utterance cancelled:NO];
}

- (void)speechSynthesizer:(AVSpeechSynthesizer *)synthesizer didCancelSpeechUtterance:(AVSpeechUtterance *)utterance {
    (void)synthesizer;
    [self notifyCompletionForUtterance:utterance cancelled:YES];
}

@end

static AVSpeechSynthesisVoice *orbyn_resolve_voice(const char *voice_utf8, const char *locale_utf8) {
    if (voice_utf8 != NULL && voice_utf8[0] != '\0') {
        NSString *req = [NSString stringWithUTF8String:voice_utf8];
        if (req.length > 0 && [req caseInsensitiveCompare:@"system"] != NSOrderedSame) {
            AVSpeechSynthesisVoice *byId = [AVSpeechSynthesisVoice voiceWithIdentifier:req];
            if (byId != nil) return byId;
            for (AVSpeechSynthesisVoice *v in [AVSpeechSynthesisVoice speechVoices]) {
                if ([v.name caseInsensitiveCompare:req] == NSOrderedSame) return v;
            }
        }
    }
    if (locale_utf8 != NULL && locale_utf8[0] != '\0') {
        NSString *lang = [NSString stringWithUTF8String:locale_utf8];
        if (lang.length > 0 && [lang caseInsensitiveCompare:@"auto"] != NSOrderedSame) {
            return [AVSpeechSynthesisVoice voiceWithLanguage:lang];
        }
    }
    return nil;
}

void *orbyn_macos_tts_create(void) {
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = [[OrbynMacosTtsSynthesizer alloc] init];
        return (holder && holder.synthesizer) ? (__bridge_retained void *)holder : NULL;
    }
}

void orbyn_macos_tts_set_completion_callback(void *handle, OrbynMacosTtsCompletionCallback cb, void *ctx) {
    if (handle == NULL) return;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge OrbynMacosTtsSynthesizer *)handle;
        [holder.cond lock];
        if (!holder.detached) {
            holder.completionCallback = cb;
            holder.completionCtx = ctx;
        }
        [holder.cond unlock];
    }
}

bool orbyn_macos_tts_speak(
    void *handle, const char *text_utf8, const char *locale_utf8, const char *voice_utf8, float rate_mul
) {
    if (handle == NULL || text_utf8 == NULL || text_utf8[0] == '\0') return false;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge OrbynMacosTtsSynthesizer *)handle;
        NSString *text = [NSString stringWithUTF8String:text_utf8];
        if (text.length == 0) return false;
        AVSpeechUtterance *utterance = [AVSpeechUtterance speechUtteranceWithString:text];
        if (utterance == nil) return false;
        AVSpeechSynthesisVoice *voice = orbyn_resolve_voice(voice_utf8, locale_utf8);
        if (voice != nil) utterance.voice = voice;
        if (isnan(rate_mul) || rate_mul <= 0.0f) {
            utterance.rate = AVSpeechUtteranceDefaultSpeechRate;
        } else {
            float mapped = AVSpeechUtteranceDefaultSpeechRate * fminf(1.50f, fmaxf(0.75f, rate_mul));
            utterance.rate = fminf(AVSpeechUtteranceMaximumSpeechRate, fmaxf(AVSpeechUtteranceMinimumSpeechRate, mapped));
        }

        [holder.cond lock];
        AVSpeechSynthesizer *synth = holder.synthesizer;
        if (synth == nil || holder.detached) {
            [holder.cond unlock];
            return false;
        }
        holder.utteranceGeneration += 1;
        holder.currentUtterance = utterance;
        holder.speakingActive = YES;
        holder.playbackStarted = NO;
        holder.pausedActive = NO;
        [holder.cond unlock];

        // Call stop/speak OUTSIDE holder.cond so synchronous delegate callbacks never self-deadlock.
        if (synth.isSpeaking || synth.isPaused) {
            [synth stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
        }
        [synth speakUtterance:utterance];
        return true;
    }
}

bool orbyn_macos_tts_stop(void *handle) {
    if (handle == NULL) return true;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge OrbynMacosTtsSynthesizer *)handle;
        OrbynMacosTtsCompletionCallback cb = NULL;
        void *ctx = NULL;
        uint64_t gen = 0;

        [holder.cond lock];
        AVSpeechSynthesizer *synth = holder.synthesizer;
        BOOL wasSpeaking = holder.speakingActive;
        holder.speakingActive = NO;
        holder.pausedActive = NO;
        holder.currentUtterance = nil;
        // Cancellation belongs to the utterance that was stopped.
        gen = holder.utteranceGeneration;
        if (wasSpeaking && !holder.detached && holder.completionCallback != NULL) {
            cb = holder.completionCallback;
            ctx = holder.completionCtx;
            holder.inFlightCallbacks += 1;
        }
        [holder.cond unlock];

        if (synth != nil && (synth.isSpeaking || synth.isPaused)) {
            [synth stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
        }
        [holder invokeCallback:cb generation:gen cancelled:YES ctx:ctx];
        return true;
    }
}

bool orbyn_macos_tts_pause(void *handle) {
    if (handle == NULL) return false;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *h = (__bridge OrbynMacosTtsSynthesizer *)handle;
        [h.cond lock];
        AVSpeechSynthesizer *synth = (!h.detached && h.speakingActive && !h.pausedActive) ? h.synthesizer : nil;
        [h.cond unlock];
        if (synth == nil || ![synth pauseSpeakingAtBoundary:AVSpeechBoundaryImmediate]) return false;
        BOOL paused = NO;
        [h.cond lock];
        if (h.speakingActive && !h.detached) {
            h.pausedActive = YES;
            paused = YES;
        }
        [h.cond unlock];
        return paused ? true : false;
    }
}

bool orbyn_macos_tts_resume(void *handle) {
    if (handle == NULL) return false;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *h = (__bridge OrbynMacosTtsSynthesizer *)handle;
        [h.cond lock];
        AVSpeechSynthesizer *synth = (!h.detached && h.pausedActive) ? h.synthesizer : nil;
        [h.cond unlock];
        if (synth == nil) return false;
        BOOL ok = [synth continueSpeaking];
        [h.cond lock];
        if (ok) h.pausedActive = NO;
        [h.cond unlock];
        return ok ? true : false;
    }
}

bool orbyn_macos_tts_is_paused(void *handle) {
    if (handle == NULL) return false;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *h = (__bridge OrbynMacosTtsSynthesizer *)handle;
        [h.cond lock];
        BOOL paused = h.pausedActive;
        AVSpeechSynthesizer *synth = h.synthesizer;
        [h.cond unlock];
        return (paused || (synth != nil && synth.isPaused)) ? true : false;
    }
}

bool orbyn_macos_tts_playback_started(void *handle) {
    if (handle == NULL) return false;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge OrbynMacosTtsSynthesizer *)handle;
        [holder.cond lock];
        BOOL active = holder.speakingActive && holder.playbackStarted && !holder.pausedActive;
        [holder.cond unlock];
        return active ? true : false;
    }
}

bool orbyn_macos_tts_is_speaking(void *handle) {
    if (handle == NULL) return false;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge OrbynMacosTtsSynthesizer *)handle;
        [holder.cond lock];
        BOOL active = holder.speakingActive;
        AVSpeechSynthesizer *synth = holder.synthesizer;
        [holder.cond unlock];
        return (active || (synth != nil && synth.isSpeaking)) ? true : false;
    }
}

void orbyn_macos_tts_destroy(void *handle) {
    if (handle == NULL) return;
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge_transfer OrbynMacosTtsSynthesizer *)handle;
        [holder.cond lock];
        holder.detached = YES;
        holder.completionCallback = NULL;
        holder.completionCtx = NULL;
        holder.speakingActive = NO;
        holder.pausedActive = NO;
        holder.currentUtterance = nil;
        AVSpeechSynthesizer *synth = holder.synthesizer;
        holder.synthesizer = nil;
        while (holder.inFlightCallbacks > 0) {
            [holder.cond wait];
        }
        [holder.cond unlock];

        if (synth != nil) {
            synth.delegate = nil;
            [synth stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
        }
    }
}
