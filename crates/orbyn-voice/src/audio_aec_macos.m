#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef void (*OrbynMacosAecCallback)(
    const float *samples, size_t count, uint32_t sample_rate_hz, void *ctx
);

static void orbyn_aec_write_err(char *err_buf, size_t err_len, NSString *message) {
    if (err_buf == NULL || err_len == 0) return;
    const char *utf8 = (message && [message UTF8String]) ? [message UTF8String] : "";
    size_t len = strlen(utf8);
    if (len >= err_len) len = err_len - 1;
    memcpy(err_buf, utf8, len);
    err_buf[len] = '\0';
}

@interface OrbynMacosAecCapture : NSObject
@property (nonatomic, strong) NSLock *lock;
@property (nonatomic, assign) BOOL detached;
@property (nonatomic, assign) OrbynMacosAecCallback callback;
@property (nonatomic, assign) void *ctx;
@property (nonatomic, strong) AVAudioEngine *engine;
@property (nonatomic, assign) BOOL tapInstalled;
@end

@implementation OrbynMacosAecCapture

- (instancetype)initWithCallback:(OrbynMacosAecCallback)cb ctx:(void *)ctx {
    if ((self = [super init])) {
        _lock = [[NSLock alloc] init];
        _callback = cb;
        _ctx = ctx;
    }
    return self;
}

// Real-time tap handler: non-blocking (tryLock) and allocation-free (stack chunk loop).
- (void)emitMonoBuffer:(AVAudioPCMBuffer *)buffer {
    if (buffer == nil || buffer.frameLength == 0 || buffer.floatChannelData == NULL) return;
    AVAudioFrameCount frames = buffer.frameLength;
    AVAudioChannelCount channels = buffer.format.channelCount;
    uint32_t sampleRate = (uint32_t)buffer.format.sampleRate;
    if (channels == 0 || sampleRate == 0 || ![self.lock tryLock]) return;

    if (!self.detached && self.callback != NULL) {
        if (channels == 1) {
            self.callback(buffer.floatChannelData[0], (size_t)frames, sampleRate, self.ctx);
        } else {
            float stackBuf[1024];
            float inv = 1.0f / (float)channels;
            for (AVAudioFrameCount off = 0; off < frames; off += 1024) {
                AVAudioFrameCount chunk = (frames - off > 1024) ? 1024 : (frames - off);
                for (AVAudioFrameCount i = 0; i < chunk; i++) {
                    float sum = 0.0f;
                    for (AVAudioChannelCount ch = 0; ch < channels; ch++) {
                        sum += buffer.floatChannelData[ch][off + i];
                    }
                    stackBuf[i] = sum * inv;
                }
                self.callback(stackBuf, (size_t)chunk, sampleRate, self.ctx);
            }
        }
    }
    [self.lock unlock];
}

- (void)stopAndDetach {
    [self.lock lock];
    self.detached = YES;
    self.callback = NULL;
    self.ctx = NULL;
    AVAudioEngine *engine = self.engine;
    BOOL hadTap = self.tapInstalled;
    self.tapInstalled = NO;
    [self.lock unlock];

    if (engine != nil) {
        if (hadTap) [engine.inputNode removeTapOnBus:0];
        if (engine.isRunning) [engine stop];
    }
}

@end

void *orbyn_macos_aec_start(OrbynMacosAecCallback cb, void *ctx, char *err_buf, size_t err_len) {
    @autoreleasepool {
        if (cb == NULL) {
            orbyn_aec_write_err(err_buf, err_len, @"AEC audio callback must not be null.");
            return NULL;
        }
        if (@available(macOS 10.15, *)) {
            AVAudioEngine *engine = [[AVAudioEngine alloc] init];
            AVAudioInputNode *input = engine.inputNode;
            if (engine == nil || input == nil) {
                orbyn_aec_write_err(err_buf, err_len, @"No macOS audio input node available.");
                return NULL;
            }
            NSError *err = nil;
            if (![input setVoiceProcessingEnabled:YES error:&err]) {
                orbyn_aec_write_err(err_buf, err_len, err.localizedDescription ?: @"VoiceProcessingIO failed.");
                return NULL;
            }
            AVAudioFormat *fmt = [input outputFormatForBus:0];
            if (fmt == nil || fmt.sampleRate <= 0.0 || fmt.channelCount == 0) {
                orbyn_aec_write_err(err_buf, err_len, @"VoiceProcessingIO input format unavailable.");
                return NULL;
            }
            OrbynMacosAecCapture *capture = [[OrbynMacosAecCapture alloc] initWithCallback:cb ctx:ctx];
            capture.engine = engine;
            __weak OrbynMacosAecCapture *weakCap = capture;
            [input installTapOnBus:0 bufferSize:1024 format:fmt block:^(AVAudioPCMBuffer *buf, AVAudioTime *when) {
                (void)when;
                @autoreleasepool { [weakCap emitMonoBuffer:buf]; }
            }];
            capture.tapInstalled = YES;
            [engine prepare];
            if (![engine startAndReturnError:&err]) {
                [capture stopAndDetach];
                orbyn_aec_write_err(err_buf, err_len, err.localizedDescription ?: @"Engine start failed.");
                return NULL;
            }
            orbyn_aec_write_err(err_buf, err_len, @"");
            return (__bridge_retained void *)capture;
        }
        orbyn_aec_write_err(err_buf, err_len, @"VoiceProcessingIO requires macOS 10.15+.");
        return NULL;
    }
}

void orbyn_macos_aec_stop(void *handle) {
    if (handle == NULL) return;
    @autoreleasepool { [(__bridge OrbynMacosAecCapture *)handle stopAndDetach]; }
}

void orbyn_macos_aec_destroy(void *handle) {
    if (handle == NULL) return;
    @autoreleasepool {
        OrbynMacosAecCapture *capture = (__bridge_transfer OrbynMacosAecCapture *)handle;
        [capture stopAndDetach];
        capture.engine = nil;
    }
}
