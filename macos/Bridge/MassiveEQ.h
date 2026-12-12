#pragma once

#include <CoreAudio/CoreAudio.h>
#include <dispatch/dispatch.h>
#include <stdbool.h>
#include <stdint.h>

typedef struct MEQControl MEQControl;
typedef struct MEQAudio MEQAudio;
typedef struct MEQRenderer MEQRenderer;

char *meq_library(const char *path, const char *request);
typedef bool (*MEQStoreSyncToken)(void *context, const char *token);
char *meq_sync(const char *path, const char *request, const char *token,
               void *context, MEQStoreSyncToken store_token);
bool meq_is_volume_jump(double previous, double next);
void meq_string_free(char *value);
char *meq_engine_create(
    const char *request,
    uint32_t sample_rate, uint32_t quantum, MEQControl **control, MEQAudio **audio
);
char *meq_engine_update(
    MEQControl *control, const char *request
);
char *meq_engine_validate(const char *request, uint32_t sample_rate, uint32_t quantum);
char *meq_engine_tone(MEQControl *control, const char *settings, const char *playback);
bool meq_engine_process_planar(MEQAudio *audio, const float *left, const float *right,
                               float *out_left, float *out_right, uint32_t frames);
bool meq_engine_process(MEQAudio *audio, const float *input, float *output, uint32_t frames);
void meq_engine_audio_free(MEQAudio *audio);
void meq_engine_control_free(MEQControl *control);

// The renderer owns audio after successful creation.
MEQRenderer *meq_renderer_create(MEQAudio *audio, uint32_t input_index, uint32_t capacity);
void meq_renderer_notify_fault(MEQRenderer *renderer, dispatch_queue_t queue, dispatch_block_t handler);
bool meq_renderer_failed(MEQRenderer *renderer);
uint32_t meq_renderer_cycles(MEQRenderer *renderer);
void meq_renderer_free(MEQRenderer *renderer);
OSStatus meq_renderer_register(
    AudioDeviceID device, MEQRenderer *renderer, bool capture_only, AudioDeviceIOProcID *callback
);
OSStatus meq_renderer_select_tap_inputs(
    AudioDeviceID device, AudioDeviceIOProcID callback, uint32_t hardware_inputs, uint32_t tap_inputs
);
bool meq_renderer_check(const char *request);
