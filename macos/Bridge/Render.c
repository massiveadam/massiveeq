#include "MassiveEQ.h"
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

struct MEQRenderer {
    MEQAudio *audio;
    uint32_t input_index;
    uint32_t capacity;
    atomic_bool failed;
    atomic_uint cycles;
    dispatch_source_t fault;
    float samples[];
};

MEQRenderer *meq_renderer_create(MEQAudio *audio, uint32_t input_index, uint32_t capacity) {
    MEQRenderer *renderer = calloc(1, sizeof(*renderer) + 4 * capacity * sizeof(float));
    if (renderer != NULL) {
        renderer->audio = audio;
        renderer->input_index = input_index;
        renderer->capacity = capacity;
        atomic_init(&renderer->failed, false);
        atomic_init(&renderer->cycles, 0);
    }
    return renderer;
}

void meq_renderer_notify_fault(MEQRenderer *renderer, dispatch_queue_t queue, dispatch_block_t handler) {
    renderer->fault = dispatch_source_create(DISPATCH_SOURCE_TYPE_DATA_ADD, 0, 0, queue);
    if (renderer->fault != NULL) {
        dispatch_source_set_event_handler(renderer->fault, handler);
        dispatch_activate(renderer->fault);
    }
}

static void report_fault(MEQRenderer *renderer) {
    // Wake the control queue once on failure. A normal render quantum never
    // calls dispatch or enters the kernel.
    if (!atomic_exchange_explicit(&renderer->failed, true, memory_order_relaxed)
        && renderer->fault != NULL) {
        dispatch_source_merge_data(renderer->fault, 1);
    }
}

bool meq_renderer_failed(MEQRenderer *renderer) {
    return atomic_load_explicit(&renderer->failed, memory_order_relaxed);
}

uint32_t meq_renderer_cycles(MEQRenderer *renderer) {
    return atomic_load_explicit(&renderer->cycles, memory_order_relaxed);
}

void meq_renderer_free(MEQRenderer *renderer) {
    if (renderer->fault != NULL) {
        dispatch_source_cancel(renderer->fault);
        dispatch_release(renderer->fault);
    }
    meq_engine_audio_free(renderer->audio);
    free(renderer);
}

static bool stereo_pair(const AudioBufferList *list, uint32_t index) {
    return index + 1 < list->mNumberBuffers
        && list->mBuffers[index].mNumberChannels == 1
        && list->mBuffers[index + 1].mNumberChannels == 1;
}

static void clear_output(AudioBufferList *output) {
    for (uint32_t i = 0; i < output->mNumberBuffers; ++i) {
        AudioBuffer *buffer = &output->mBuffers[i];
        if (buffer->mData != NULL) {
            memset(buffer->mData, 0, buffer->mDataByteSize);
        }
    }
}

static OSStatus render(
    AudioObjectID device, const AudioTimeStamp *now, const AudioBufferList *input,
    const AudioTimeStamp *input_time, AudioBufferList *output,
    const AudioTimeStamp *output_time, void *context
) {
    (void)device;
    (void)now;
    (void)input_time;
    (void)output_time;

    MEQRenderer *renderer = context;
    if (output == NULL) {
        return noErr;
    }
    if (input == NULL || renderer->input_index >= input->mNumberBuffers
        || output->mNumberBuffers == 0) {
        goto silence;
    }

    const AudioBuffer *source = &input->mBuffers[renderer->input_index];
    AudioBuffer *target = &output->mBuffers[0];
    if (source->mData == NULL || target->mData == NULL) {
        goto silence;
    }
    const bool planar_input = stereo_pair(input, renderer->input_index);
    const bool planar_output = stereo_pair(output, 0);
    const uint32_t in_channels = source->mNumberChannels;
    const uint32_t out_channels = target->mNumberChannels;
    if (!(in_channels == 2 || planar_input) || !(out_channels == 1 || out_channels == 2)) {
        report_fault(renderer);
        goto silence;
    }

    uint32_t frames = source->mDataByteSize / (in_channels * sizeof(float));
    uint32_t available = target->mDataByteSize / (out_channels * sizeof(float));
    if (frames > available) {
        frames = available;
    }
    if (planar_input) {
        const AudioBuffer *right = &input->mBuffers[renderer->input_index + 1];
        if (right->mData == NULL) {
            goto silence;
        }
        available = right->mDataByteSize / sizeof(float);
        if (frames > available) {
            frames = available;
        }
    }
    if (planar_output) {
        const AudioBuffer *right = &output->mBuffers[1];
        if (right->mData == NULL) {
            goto silence;
        }
        available = right->mDataByteSize / sizeof(float);
        if (frames > available) {
            frames = available;
        }
    }
    if (frames == 0) {
        goto silence;
    }
    if (frames > renderer->capacity) {
        report_fault(renderer);
        goto silence;
    }

    if (atomic_load_explicit(&renderer->failed, memory_order_relaxed)) {
        goto silence;
    }
    // Clear spare channels or a short callback's tail, not fully written buffers.
    if (output->mNumberBuffers != (planar_output ? 2u : 1u)
        || target->mDataByteSize != frames * out_channels * sizeof(float)
        || (planar_output && output->mBuffers[1].mDataByteSize != frames * sizeof(float))) {
        clear_output(output);
    }
    if (planar_input && planar_output) {
        if (!meq_engine_process_planar(renderer->audio, source->mData,
                input->mBuffers[renderer->input_index + 1].mData, target->mData,
                output->mBuffers[1].mData, frames)) {
            report_fault(renderer);
            goto silence;
        }
        atomic_fetch_add_explicit(&renderer->cycles, 1, memory_order_relaxed);
        return noErr;
    }
    const float *samples = source->mData;
    if (planar_input) {
        const float *right = input->mBuffers[renderer->input_index + 1].mData;
        for (uint32_t frame = 0; frame < frames; ++frame) {
            renderer->samples[2 * frame] = samples[frame];
            renderer->samples[2 * frame + 1] = right[frame];
        }
        samples = renderer->samples;
    }

    float *scratch = renderer->samples + 2 * renderer->capacity;
    float *destination = out_channels == 2 ? target->mData : scratch;
    const float *processed = destination;
    if (!meq_engine_process(renderer->audio, samples, destination, frames)) {
        clear_output(output);
        report_fault(renderer);
        return noErr;
    }
    float *left = target->mData;
    if (planar_output) {
        float *right = output->mBuffers[1].mData;
        for (uint32_t frame = 0; frame < frames; ++frame) {
            left[frame] = processed[2 * frame];
            right[frame] = processed[2 * frame + 1];
        }
    } else if (out_channels == 1) {
        for (uint32_t frame = 0; frame < frames; ++frame) {
            left[frame] = (processed[2 * frame] + processed[2 * frame + 1]) * 0.5f;
        }
    } else if (processed != target->mData) {
        memcpy(target->mData, processed, frames * 2 * sizeof(float));
    }
    atomic_fetch_add_explicit(&renderer->cycles, 1, memory_order_relaxed);
    return noErr;
silence:
    clear_output(output);
    return noErr;
}

// Hardware smoke test. Exercise the normal callback, then discard its output
// while macOS continues playing the original signal directly.
static OSStatus probe_render(
    AudioObjectID device, const AudioTimeStamp *now, const AudioBufferList *input,
    const AudioTimeStamp *input_time, AudioBufferList *output,
    const AudioTimeStamp *output_time, void *context
) {
    OSStatus result = render(device, now, input, input_time, output, output_time, context);
    if (output != NULL) {
        clear_output(output);
    }
    return result;
}


OSStatus meq_renderer_register(
    AudioDeviceID device, MEQRenderer *renderer, bool capture_only, AudioDeviceIOProcID *callback
) {
    return AudioDeviceCreateIOProcID(device, capture_only ? probe_render : render, renderer, callback);
}

OSStatus meq_renderer_select_tap_inputs(
    AudioDeviceID device, AudioDeviceIOProcID callback, uint32_t hardware_inputs, uint32_t tap_inputs
) {
    if (hardware_inputs == 0) {
        return noErr;
    }
    const uint32_t count = hardware_inputs + tap_inputs;
    const size_t bytes = sizeof(AudioHardwareIOProcStreamUsage) + (count - 1) * sizeof(UInt32);
    AudioHardwareIOProcStreamUsage *usage = calloc(1, bytes);
    if (usage == NULL) {
        return kAudioHardwareUnspecifiedError;
    }
    usage->mIOProc = (void *)callback;
    usage->mNumberStreams = count;
    for (uint32_t i = hardware_inputs; i < count; ++i) {
        usage->mStreamIsOn[i] = 1;
    }
    const AudioObjectPropertyAddress address = {
        kAudioDevicePropertyIOProcStreamUsage,
        kAudioObjectPropertyScopeInput,
        kAudioObjectPropertyElementMain,
    };
    OSStatus status = AudioObjectSetPropertyData(device, &address, 0, NULL, (UInt32)bytes, usage);
    free(usage);
    return status;
}

bool meq_renderer_check(const char *request) {
    enum { frames = 512 };
    MEQControl *control = NULL;
    MEQAudio *audio = NULL;
    char *error = meq_engine_create(request, 48000, frames, &control, &audio);
    if (error != NULL) {
        meq_string_free(error);
        return false;
    }
    MEQRenderer *renderer = meq_renderer_create(audio, 0, frames);
    if (renderer == NULL) {
        meq_engine_audio_free(audio);
        meq_engine_control_free(control);
        return false;
    }

    float input[2 * frames];
    float output[2 * frames];
    for (uint32_t i = 0; i < 2 * frames; ++i) {
        input[i] = 0.25f;
    }
    const AudioBufferList input_buffers = { 1, {{2, sizeof(input), input}} };
    AudioBufferList output_buffers = { 1, {{2, sizeof(output), output}} };
    render(0, NULL, &input_buffers, NULL, &output_buffers, NULL, renderer);
    const bool passed = meq_renderer_cycles(renderer) == 1 && !meq_renderer_failed(renderer)
        && output[2 * frames - 1] > 0.01 && output[2 * frames - 1] < 0.125;
    dispatch_queue_t faults = dispatch_queue_create("org.massiveeq.render-test", DISPATCH_QUEUE_SERIAL);
    dispatch_semaphore_t notified = dispatch_semaphore_create(0);
    meq_renderer_notify_fault(renderer, faults, ^{ dispatch_semaphore_signal(notified); });
    const AudioBufferList invalid_input = { 1, {{3, sizeof(input), input}} };
    render(0, NULL, &invalid_input, NULL, &output_buffers, NULL, renderer);
    const bool received = dispatch_semaphore_wait(notified, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC)) == 0;
    render(0, NULL, &invalid_input, NULL, &output_buffers, NULL, renderer);
    dispatch_sync(faults, ^{});
    const bool only_once = dispatch_semaphore_wait(notified, DISPATCH_TIME_NOW) != 0;
    const bool faulted = meq_renderer_failed(renderer);
    memcpy(output, input, sizeof(input));
    render(0, NULL, &input_buffers, NULL, &output_buffers, NULL, renderer);
    bool silent = true;
    for (uint32_t i = 0; i < 2 * frames; ++i) {
        silent = silent && output[i] == 0.0f;
    }
    meq_renderer_free(renderer);
    dispatch_sync(faults, ^{});
    dispatch_release(notified);
    dispatch_release(faults);
    meq_engine_control_free(control);
    return passed && received && only_once && faulted && silent;
}
