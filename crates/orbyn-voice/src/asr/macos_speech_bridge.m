#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#import <Speech/Speech.h>

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef void (*OrbynMacosSpeechCallback)(int32_t kind, const char *text, void *ctx);

enum {
    ORBYN_SPEECH_EVENT_PARTIAL = 0,
    ORBYN_SPEECH_EVENT_FINAL = 1,
    ORBYN_SPEECH_EVENT_ERROR = 2,
    ORBYN_SPEECH_EVENT_NO_SPEECH = 3,
    ORBYN_SPEECH_EVENT_RETRY = 4,
};

static bool orbyn_is_no_speech_error(NSError *error) {
    if (error == nil) {
        return false;
    }
    if ([error.domain isEqualToString:@"kAFAssistantErrorDomain"] && error.code == 1110) {
        return true;
    }
    NSString *trimmed = [[error.localizedDescription ?: @"" stringByTrimmingCharactersInSet:
        [NSCharacterSet whitespaceAndNewlineCharacterSet]] lowercaseString];
    return [trimmed isEqualToString:@"no speech detected"] ||
           [trimmed isEqualToString:@"no speech detected."];
}

static bool orbyn_is_retryable_error(NSError *error) {
    return error != nil &&
           [error.domain isEqualToString:@"kAFAssistantErrorDomain"] &&
           error.code == 203;
}

static void orbyn_write_err(char *err_buf, size_t err_len, NSString *message) {
    if (err_buf == NULL || err_len == 0) {
        return;
    }
    const char *utf8 = message ? [message UTF8String] : "";
    if (utf8 == NULL) {
        utf8 = "";
    }
    size_t len = strlen(utf8);
    if (len >= err_len) {
        len = err_len - 1;
    }
    memcpy(err_buf, utf8, len);
    err_buf[len] = '\0';
}

static bool orbyn_has_speech_usage_description(void) {
    id value = [[NSBundle mainBundle] objectForInfoDictionaryKey:@"NSSpeechRecognitionUsageDescription"];
    return [value isKindOfClass:[NSString class]] && [(NSString *)value length] > 0;
}

static NSLocale *orbyn_resolve_locale(const char *locale_utf8) {
    if (locale_utf8 != NULL && locale_utf8[0] != '\0') {
        NSString *identifier = [NSString stringWithUTF8String:locale_utf8];
        if (identifier.length > 0) {
            return [NSLocale localeWithLocaleIdentifier:identifier];
        }
    }
    return [NSLocale localeWithLocaleIdentifier:@"en-US"];
}

@interface OrbynMacosSpeechSession : NSObject
@property (nonatomic, strong) NSLock *lock;
@property (nonatomic, assign) BOOL detached;
@property (nonatomic, assign) BOOL finished;
@property (nonatomic, assign) OrbynMacosSpeechCallback callback;
@property (nonatomic, assign) void *ctx;
@property (nonatomic, strong) SFSpeechRecognizer *recognizer;
@property (nonatomic, strong) SFSpeechAudioBufferRecognitionRequest *request;
@property (nonatomic, strong) SFSpeechRecognitionTask *task;
@property (nonatomic, strong) AVAudioFormat *audioFormat;
@end

@implementation OrbynMacosSpeechSession

- (instancetype)initWithCallback:(OrbynMacosSpeechCallback)cb ctx:(void *)ctx {
    self = [super init];
    if (self) {
        _lock = [[NSLock alloc] init];
        _detached = NO;
        _finished = NO;
        _callback = cb;
        _ctx = ctx;
    }
    return self;
}

- (void)emitKind:(int32_t)kind text:(NSString *)text {
    [self.lock lock];
    if (!self.detached && self.callback != NULL) {
        BOOL isErrorLike = kind == ORBYN_SPEECH_EVENT_ERROR ||
                           kind == ORBYN_SPEECH_EVENT_NO_SPEECH ||
                           kind == ORBYN_SPEECH_EVENT_RETRY;
        if (isErrorLike && self.finished) {
            [self.lock unlock];
            return;
        }
        if (kind == ORBYN_SPEECH_EVENT_FINAL || isErrorLike) {
            self.finished = YES;
        }
        const char *utf8 = text ? [text UTF8String] : "";
        self.callback(kind, utf8 ? utf8 : "", self.ctx);
    }
    [self.lock unlock];
}

- (void)detach {
    [self.lock lock];
    self.detached = YES;
    self.callback = NULL;
    self.ctx = NULL;
    [self.lock unlock];
}

@end

static SFSpeechRecognizerAuthorizationStatus orbyn_ensure_authorization(void) {
    SFSpeechRecognizerAuthorizationStatus status = [SFSpeechRecognizer authorizationStatus];
    if (status != SFSpeechRecognizerAuthorizationStatusNotDetermined) {
        return status;
    }

    if ([NSThread isMainThread]) {
        __block SFSpeechRecognizerAuthorizationStatus resolved = status;
        __block BOOL done = NO;
        NSLock *lock = [[NSLock alloc] init];
        [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus next) {
            [lock lock];
            resolved = next;
            done = YES;
            [lock unlock];
        }];
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:30.0];
        while (true) {
            [lock lock];
            BOOL isDone = done;
            SFSpeechRecognizerAuthorizationStatus current = resolved;
            [lock unlock];
            if (isDone) {
                return current;
            }
            if ([deadline timeIntervalSinceNow] <= 0) {
                return SFSpeechRecognizerAuthorizationStatusNotDetermined;
            }
            [[NSRunLoop currentRunLoop]
                runMode:NSDefaultRunLoopMode
                beforeDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
        }
    }

    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    __block SFSpeechRecognizerAuthorizationStatus resolved = status;
    [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus next) {
        resolved = next;
        dispatch_semaphore_signal(sem);
    }];
    dispatch_time_t timeout = dispatch_time(DISPATCH_TIME_NOW, (int64_t)(30 * NSEC_PER_SEC));
    if (dispatch_semaphore_wait(sem, timeout) != 0) {
        return SFSpeechRecognizerAuthorizationStatusNotDetermined;
    }
    return resolved;
}

int32_t orbyn_macos_speech_availability(const char *locale_utf8, char *err_buf, size_t err_len) {
    @autoreleasepool {
        if (!orbyn_has_speech_usage_description()) {
            orbyn_write_err(
                err_buf,
                err_len,
                @"macOS Speech Recognition requires running inside the signed Orbyn Engineering.app bundle."
            );
            return 5;
        }
        SFSpeechRecognizerAuthorizationStatus auth = [SFSpeechRecognizer authorizationStatus];
        if (auth == SFSpeechRecognizerAuthorizationStatusDenied) {
            orbyn_write_err(
                err_buf,
                err_len,
                @"macOS Speech Recognition permission denied. Enable it in System Settings > Privacy & Security > Speech Recognition."
            );
            return 1;
        }
        if (auth == SFSpeechRecognizerAuthorizationStatusRestricted) {
            orbyn_write_err(
                err_buf,
                err_len,
                @"macOS Speech Recognition is restricted on this device."
            );
            return 2;
        }

        NSLocale *locale = orbyn_resolve_locale(locale_utf8);
        SFSpeechRecognizer *recognizer = [[SFSpeechRecognizer alloc] initWithLocale:locale];
        if (recognizer == nil) {
            orbyn_write_err(
                err_buf,
                err_len,
                [NSString stringWithFormat:@"SFSpeechRecognizer does not support locale %@.", locale.localeIdentifier]
            );
            return 3;
        }
        if (!recognizer.isAvailable) {
            orbyn_write_err(
                err_buf,
                err_len,
                [NSString stringWithFormat:@"SFSpeechRecognizer is currently unavailable for locale %@.", locale.localeIdentifier]
            );
            return 4;
        }

        if (@available(macOS 10.15, *)) {
            (void)recognizer.supportsOnDeviceRecognition;
        }

        orbyn_write_err(err_buf, err_len, @"");
        return 0;
    }
}

void *orbyn_macos_speech_start(
    const char *locale_utf8,
    OrbynMacosSpeechCallback cb,
    void *ctx,
    char *err_buf,
    size_t err_len
) {
    @autoreleasepool {
        if (cb == NULL) {
            orbyn_write_err(err_buf, err_len, @"Speech callback must not be null.");
            return NULL;
        }
        if (!orbyn_has_speech_usage_description()) {
            orbyn_write_err(
                err_buf,
                err_len,
                @"macOS Speech Recognition requires running inside the signed Orbyn Engineering.app bundle."
            );
            return NULL;
        }

        SFSpeechRecognizerAuthorizationStatus auth = orbyn_ensure_authorization();
        if (auth != SFSpeechRecognizerAuthorizationStatusAuthorized) {
            orbyn_write_err(
                err_buf,
                err_len,
                @"macOS Speech Recognition permission denied or not authorized. Enable it in System Settings > Privacy & Security > Speech Recognition."
            );
            return NULL;
        }

        NSLocale *locale = orbyn_resolve_locale(locale_utf8);
        SFSpeechRecognizer *recognizer = [[SFSpeechRecognizer alloc] initWithLocale:locale];
        if (recognizer == nil || !recognizer.isAvailable) {
            orbyn_write_err(
                err_buf,
                err_len,
                [NSString stringWithFormat:@"SFSpeechRecognizer is unavailable for locale %@.", locale.localeIdentifier]
            );
            return NULL;
        }

        AVAudioFormat *format = [[AVAudioFormat alloc]
            initWithCommonFormat:AVAudioPCMFormatInt16
                      sampleRate:16000.0
                        channels:1
                     interleaved:YES];
        if (format == nil) {
            orbyn_write_err(err_buf, err_len, @"Failed to create 16kHz mono PCM16 audio format.");
            return NULL;
        }

        SFSpeechAudioBufferRecognitionRequest *request =
            [[SFSpeechAudioBufferRecognitionRequest alloc] init];
        request.shouldReportPartialResults = YES;
        request.taskHint = SFSpeechRecognitionTaskHintDictation;
        if (@available(macOS 10.15, *)) {
            request.requiresOnDeviceRecognition = recognizer.supportsOnDeviceRecognition;
        }

        OrbynMacosSpeechSession *session = [[OrbynMacosSpeechSession alloc] initWithCallback:cb ctx:ctx];
        session.recognizer = recognizer;
        session.request = request;
        session.audioFormat = format;

        session.task = [recognizer
            recognitionTaskWithRequest:request
                         resultHandler:^(SFSpeechRecognitionResult * _Nullable result,
                                         NSError * _Nullable error) {
                             @autoreleasepool {
                                 if (result != nil) {
                                     NSString *text = result.bestTranscription.formattedString ?: @"";
                                     if (result.isFinal) {
                                         [session emitKind:ORBYN_SPEECH_EVENT_FINAL text:text];
                                     } else {
                                         [session emitKind:ORBYN_SPEECH_EVENT_PARTIAL text:text];
                                     }
                                 }
                                 if (error != nil) {
                                     if (orbyn_is_no_speech_error(error)) {
                                         [session emitKind:ORBYN_SPEECH_EVENT_NO_SPEECH text:@""];
                                     } else if (orbyn_is_retryable_error(error)) {
                                         NSString *msg = error.localizedDescription ?: @"Speech recognition service asked to retry.";
                                         [session emitKind:ORBYN_SPEECH_EVENT_RETRY text:msg];
                                     } else {
                                         NSString *msg = error.localizedDescription ?: @"Speech recognition failed.";
                                         [session emitKind:ORBYN_SPEECH_EVENT_ERROR text:msg];
                                     }
                                 }
                             }
                         }];

        if (session.task == nil) {
            [session detach];
            orbyn_write_err(err_buf, err_len, @"Failed to start SFSpeechRecognitionTask.");
            return NULL;
        }

        orbyn_write_err(err_buf, err_len, @"");
        return (__bridge_retained void *)session;
    }
}

bool orbyn_macos_speech_push_pcm16(void *handle, const int16_t *samples, size_t count) {
    if (handle == NULL || samples == NULL || count == 0 || count > UINT32_MAX) {
        return false;
    }
    @autoreleasepool {
        OrbynMacosSpeechSession *session = (__bridge OrbynMacosSpeechSession *)handle;
        [session.lock lock];
        BOOL inactive = session.detached || session.finished;
        [session.lock unlock];
        if (inactive || session.request == nil || session.audioFormat == nil) {
            return false;
        }
        AVAudioPCMBuffer *buffer = [[AVAudioPCMBuffer alloc]
            initWithPCMFormat:session.audioFormat
                frameCapacity:(AVAudioFrameCount)count];
        if (buffer == nil || buffer.int16ChannelData == NULL || buffer.int16ChannelData[0] == NULL) {
            return false;
        }
        buffer.frameLength = (AVAudioFrameCount)count;
        memcpy(buffer.int16ChannelData[0], samples, count * sizeof(int16_t));
        [session.request appendAudioPCMBuffer:buffer];
        return true;
    }
}

void orbyn_macos_speech_end_audio(void *handle) {
    if (handle == NULL) {
        return;
    }
    @autoreleasepool {
        OrbynMacosSpeechSession *session = (__bridge OrbynMacosSpeechSession *)handle;
        [session.request endAudio];
    }
}

void orbyn_macos_speech_cancel(void *handle) {
    if (handle == NULL) {
        return;
    }
    @autoreleasepool {
        OrbynMacosSpeechSession *session = (__bridge OrbynMacosSpeechSession *)handle;
        [session.task cancel];
    }
}

void orbyn_macos_speech_destroy(void *handle) {
    if (handle == NULL) {
        return;
    }
    @autoreleasepool {
        OrbynMacosSpeechSession *session = (__bridge_transfer OrbynMacosSpeechSession *)handle;
        [session detach];
        [session.task cancel];
        session.task = nil;
        session.request = nil;
        session.recognizer = nil;
        session.audioFormat = nil;
    }
}
