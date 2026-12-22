#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>

#include <math.h>
#include <stdbool.h>
#include <stddef.h>

@interface OrbynMacosTtsSynthesizer : NSObject
@property (nonatomic, strong) NSLock *lock;
@property (nonatomic, strong) AVSpeechSynthesizer *synthesizer;
@end

@implementation OrbynMacosTtsSynthesizer

- (instancetype)init {
    self = [super init];
    if (self) {
        _lock = [[NSLock alloc] init];
        _synthesizer = [[AVSpeechSynthesizer alloc] init];
    }
    return self;
}

@end

void *orbyn_macos_tts_create(void) {
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = [[OrbynMacosTtsSynthesizer alloc] init];
        if (holder == nil || holder.synthesizer == nil) {
            return NULL;
        }
        return (__bridge_retained void *)holder;
    }
}

bool orbyn_macos_tts_speak(
    void *handle,
    const char *text_utf8,
    const char *locale_utf8,
    float rate
) {
    if (handle == NULL || text_utf8 == NULL || text_utf8[0] == '\0') {
        return false;
    }
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge OrbynMacosTtsSynthesizer *)handle;
        NSString *text = [NSString stringWithUTF8String:text_utf8];
        if (text == nil || text.length == 0) {
            return false;
        }

        AVSpeechUtterance *utterance = [AVSpeechUtterance speechUtteranceWithString:text];
        if (utterance == nil) {
            return false;
        }

        if (locale_utf8 != NULL && locale_utf8[0] != '\0') {
            NSString *lang = [NSString stringWithUTF8String:locale_utf8];
            if (lang != nil && lang.length > 0) {
                AVSpeechSynthesisVoice *voice = [AVSpeechSynthesisVoice voiceWithLanguage:lang];
                if (voice != nil) {
                    utterance.voice = voice;
                }
            }
        }

        if (isnan(rate) || rate < 0.0f) {
            utterance.rate = AVSpeechUtteranceDefaultSpeechRate;
        } else if (rate < AVSpeechUtteranceMinimumSpeechRate) {
            utterance.rate = AVSpeechUtteranceMinimumSpeechRate;
        } else if (rate > AVSpeechUtteranceMaximumSpeechRate) {
            utterance.rate = AVSpeechUtteranceMaximumSpeechRate;
        } else {
            utterance.rate = rate;
        }

        [holder.lock lock];
        AVSpeechSynthesizer *synth = holder.synthesizer;
        if (synth == nil) {
            [holder.lock unlock];
            return false;
        }
        if (synth.isSpeaking || synth.isPaused) {
            [synth stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
        }
        [synth speakUtterance:utterance];
        [holder.lock unlock];
        return true;
    }
}

bool orbyn_macos_tts_stop(void *handle) {
    if (handle == NULL) {
        return true;
    }
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge OrbynMacosTtsSynthesizer *)handle;
        [holder.lock lock];
        AVSpeechSynthesizer *synth = holder.synthesizer;
        if (synth != nil && (synth.isSpeaking || synth.isPaused)) {
            [synth stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
        }
        [holder.lock unlock];
        return true;
    }
}

bool orbyn_macos_tts_is_speaking(void *handle) {
    if (handle == NULL) {
        return false;
    }
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder = (__bridge OrbynMacosTtsSynthesizer *)handle;
        [holder.lock lock];
        BOOL speaking = holder.synthesizer != nil && holder.synthesizer.isSpeaking;
        [holder.lock unlock];
        return speaking ? true : false;
    }
}

void orbyn_macos_tts_destroy(void *handle) {
    if (handle == NULL) {
        return;
    }
    @autoreleasepool {
        OrbynMacosTtsSynthesizer *holder =
            (__bridge_transfer OrbynMacosTtsSynthesizer *)handle;
        [holder.lock lock];
        AVSpeechSynthesizer *synth = holder.synthesizer;
        if (synth != nil) {
            [synth stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
        }
        holder.synthesizer = nil;
        [holder.lock unlock];
    }
}
