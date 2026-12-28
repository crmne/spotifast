// A private tap of the owned Soloist process, followed by our existing DSP.
// Audio callbacks only move floats through bounded single-producer rings.
#import <Foundation/Foundation.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreAudio/AudioHardwareTapping.h>
#import <CoreAudio/CATapDescription.h>
#import <AudioToolbox/AudioToolbox.h>
#include "audio.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <thread>
#include <vector>
namespace {
void check(OSStatus status) { if (status != noErr) throw status; }
AudioObjectPropertyAddress property(AudioObjectPropertySelector selector) {
    return {selector, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
}
template<class T> T get(AudioObjectID object, AudioObjectPropertySelector selector) {
    T value{}; UInt32 size = sizeof value; auto address = property(selector);
    check(AudioObjectGetPropertyData(object, &address, 0, nullptr, &size, &value));
    return value;
}
struct Ring {
    static constexpr size_t capacity = 16384;
    std::array<float, capacity> samples{};
    std::atomic<uint64_t> read{0}, write{0};
    // Only the consumer can discard. Never overwrite samples it is reading.
    void discard() { read.store(write.load(std::memory_order_acquire), std::memory_order_release); }
    bool push(const float *data, size_t count) {
        auto w = write.load(std::memory_order_relaxed);
        if (count > capacity - (w - read.load(std::memory_order_acquire))) return false;
        for (size_t i = 0; i < count; ++i) samples[(w + i) % capacity] = data[i];
        write.store(w + count, std::memory_order_release); return true;
    }
    size_t pop(float *data, size_t count) {
        auto r = read.load(std::memory_order_relaxed);
        count = std::min(count, static_cast<size_t>(write.load(std::memory_order_acquire) - r));
        for (size_t i = 0; i < count; ++i) data[i] = samples[(r + i) % capacity];
        read.store(r + count, std::memory_order_release); return count;
    }
};
// Where the device plays stereo: the output stream holding its preferred
// pair and the pair's channels within it. A pair split across streams, a
// mono stream or an unreadable layout falls back to a stereo mixdown, which
// is quiet on a multichannel interface but always carries the source.
struct Layout {
    bool mixdown = true;
    UInt32 stream = 0, left = 0, right = 1;
    bool operator!=(const Layout &other) const {
        return mixdown != other.mixdown || stream != other.stream || left != other.left || right != other.right;
    }
};
Layout layout(AudioObjectID output) {
    UInt32 stereo[2] = {1, 2}; UInt32 size = sizeof stereo;
    AudioObjectPropertyAddress address = {kAudioDevicePropertyPreferredChannelsForStereo,
        kAudioObjectPropertyScopeOutput, kAudioObjectPropertyElementMain};
    AudioObjectGetPropertyData(output, &address, 0, nullptr, &size, stereo);
    address.mSelector = kAudioDevicePropertyStreamConfiguration;
    if (AudioObjectGetPropertyDataSize(output, &address, 0, nullptr, &size) || size < sizeof(AudioBufferList))
        return {};
    std::vector<UInt64> storage((size + sizeof(UInt64) - 1) / sizeof(UInt64));
    auto *streams = reinterpret_cast<AudioBufferList *>(storage.data());
    if (AudioObjectGetPropertyData(output, &address, 0, nullptr, &size, streams)) return {};
    // Device channels are numbered from 1 across every stream in order.
    UInt32 first = 1;
    for (UInt32 stream = 0; stream < streams->mNumberBuffers; ++stream) {
        const UInt32 count = streams->mBuffers[stream].mNumberChannels;
        auto inside = [&](UInt32 channel) { return channel >= first && channel < first + count; };
        if (stereo[0] != stereo[1] && inside(stereo[0]) && inside(stereo[1]))
            return {false, stream, stereo[0] - first, stereo[1] - first};
        first += count;
    }
    return {};
}
struct API_AVAILABLE(macos(14.2)) Route {
    void *context; Control control;
    AudioObjectID tap = 0, device = 0, output = 0;
    AudioDeviceIOProcID io = nullptr;
    AudioQueueRef queue = nullptr;
    std::array<AudioQueueBufferRef, 3> buffers{};
    CATapDescription *description = nil;
    // The tap carries the output stream's own channels; `format` is the
    // stereo pair taken from it, which the DSP and the queue play.
    AudioStreamBasicDescription tapFormat{}, format{};
    Layout channels;
    std::array<float, 4096> pair{};
    Ring input, rendered;
    std::atomic<bool> audible{false}, overflow{false}, resetOutput{false};
    std::atomic<OSStatus> error{noErr};
    // Set while the queue runs: a stopping queue returns its buffers through
    // render(), which must not hand them back.
    std::atomic<bool> queueing{false};
    bool muted = false, running = false;
    Route(void *ctx, Control ctl) : context(ctx), control(ctl) {}
    ~Route() {
        audible.store(false); queueing.store(false);
        if (queue) { AudioQueueStop(queue, true); AudioQueueDispose(queue, true); }
        if (io) { AudioDeviceStop(device, io); AudioDeviceDestroyIOProcID(device, io); }
        if (device) AudioHardwareDestroyAggregateDevice(device);
        if (tap) AudioHardwareDestroyProcessTap(tap);
    }
    static OSStatus capture(AudioObjectID, const AudioTimeStamp *, const AudioBufferList *buffers,
                            const AudioTimeStamp *, AudioBufferList *, const AudioTimeStamp *, void *ctx) {
        auto &self = *static_cast<Route *>(ctx);
        if (!(self.control(self.context) & 2) || !buffers) return noErr;
        // The tapped stream's interleaved float32 channels; only the stereo
        // pair goes on. A stereo mixdown would fold every channel of a
        // multichannel interface into two at a fraction of their level.
        const UInt32 channels = self.tapFormat.mChannelsPerFrame;
        if (buffers->mNumberBuffers != 1 || buffers->mBuffers[0].mNumberChannels != channels) {
            self.error.store(kAudioHardwareUnsupportedOperationError); return noErr;
        }
        const auto &buffer = buffers->mBuffers[0];
        if (!buffer.mData) return noErr;
        const auto *data = static_cast<const float *>(buffer.mData);
        const size_t frames = buffer.mDataByteSize / (sizeof(float) * channels);
        for (size_t at = 0; at < frames;) {
            const size_t count = std::min(frames - at, self.pair.size() / 2);
            for (size_t i = 0; i < count; ++i) {
                self.pair[2 * i] = data[(at + i) * channels + self.channels.left];
                self.pair[2 * i + 1] = data[(at + i) * channels + self.channels.right];
            }
            if (!self.input.push(self.pair.data(), count * 2)) { self.overflow.store(true); break; }
            at += count;
        }
        return noErr;
    }
    static void render(void *ctx, AudioQueueRef queue, AudioQueueBufferRef buffer) {
        auto &self = *static_cast<Route *>(ctx);
        if (!self.queueing.load()) return;
        auto data = static_cast<float *>(buffer->mAudioData);
        const size_t count = buffer->mAudioDataBytesCapacity / sizeof(float);
        size_t copied = 0;
        if (self.resetOutput.exchange(false)) self.rendered.discard();
        if (self.audible.load() && (self.control(self.context) & 2)) copied = self.rendered.pop(data, count);
        else self.rendered.discard();
        std::fill(data + copied, data + count, 0.f);
        buffer->mAudioDataByteSize = static_cast<UInt32>(count * sizeof(float));
        OSStatus result = AudioQueueEnqueueBuffer(queue, buffer, 0, nullptr);
        if (result && self.queueing.load()) self.error.store(result);
    }
    bool open(pid_t pid) {
        AudioObjectID process = 0; UInt32 size = sizeof process;
        auto address = property(kAudioHardwarePropertyTranslatePIDToProcessObject);
        if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, sizeof pid, &pid, &size, &process) || !process)
            return false; // Soloist has not opened its audio device yet.
        output = get<AudioObjectID>(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice);
        NSString *uid = (__bridge_transfer NSString *)get<CFStringRef>(output, kAudioDevicePropertyDeviceUID);
        channels = layout(output);
        description = channels.mixdown
            ? [[CATapDescription alloc] initStereoMixdownOfProcesses:@[@(process)]]
            : [[CATapDescription alloc] initWithProcesses:@[@(process)] andDeviceUID:uid withStream:channels.stream];
        description.name = @"Spotifast Soloist";
        description.privateTap = YES;
        // Waiting for permission must not silence ordinary playback.
        description.muteBehavior = CATapUnmuted;
        check(AudioHardwareCreateProcessTap(description, &tap));
        tapFormat = get<AudioStreamBasicDescription>(tap, kAudioTapPropertyFormat);
        if (tapFormat.mFormatID != kAudioFormatLinearPCM || !(tapFormat.mFormatFlags & kAudioFormatFlagIsFloat)
            || (tapFormat.mFormatFlags & (kAudioFormatFlagIsNonInterleaved | kAudioFormatFlagIsBigEndian))
            || tapFormat.mBitsPerChannel != 32 || tapFormat.mChannelsPerFrame <= std::max(channels.left, channels.right)
            || (channels.mixdown && tapFormat.mChannelsPerFrame != 2)
            || tapFormat.mSampleRate < 8000 || tapFormat.mSampleRate > 192000)
            throw static_cast<OSStatus>(kAudioHardwareUnsupportedOperationError);
        format = tapFormat;
        format.mChannelsPerFrame = 2;
        format.mBytesPerFrame = format.mBytesPerPacket = 2 * sizeof(float);
        NSDictionary *aggregate = @{@kAudioAggregateDeviceNameKey:@"Spotifast Soloist (private)",
            @kAudioAggregateDeviceUIDKey:NSUUID.UUID.UUIDString, @kAudioAggregateDeviceIsPrivateKey:@YES,
            @kAudioAggregateDeviceTapAutoStartKey:@YES,
            @kAudioAggregateDeviceTapListKey:@[@{@kAudioSubTapUIDKey:description.UUID.UUIDString,
                                                @kAudioSubTapDriftCompensationKey:@YES}]};
        check(AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)aggregate, &device));
        check(AudioDeviceCreateIOProcID(device, capture, this, &io));
        // The queue follows the default device; a change restarts the route to
        // renegotiate its format.
        check(AudioQueueNewOutput(&format, render, this, nullptr, nullptr, 0, &queue));
        check(AudioQueueSetParameter(queue, kAudioQueueParam_Volume, 1));
        const UInt32 bytes = static_cast<UInt32>(format.mSampleRate / 100) * 8;
        for (auto &buffer : buffers) check(AudioQueueAllocateBuffer(queue, bytes, &buffer));
        return true;
    }
    // Runs the capture and a silent output. macOS ranks a process doing both
    // like a call, above any music, when it decides which device AirPods play,
    // so they run only while Soloist plays.
    void start() {
        check(AudioDeviceStart(device, io));
        queueing.store(true);
        for (auto buffer : buffers) render(this, queue, buffer);
        check(AudioQueueStart(queue, nullptr));
        running = true;
    }
    void stop() {
        // Muted only while tapped, Soloist would come back at full volume
        // until the capture runs again.
        if (muted) mute(CATapMuted);
        queueing.store(false);
        check(AudioQueueStop(queue, true));
        check(AudioDeviceStop(device, io));
        running = false;
    }
    void mute(CATapMuteBehavior behavior) {
        if (description.muteBehavior == behavior) return;
        description.muteBehavior = behavior;
        auto address = property(kAudioTapPropertyDescription);
        CATapDescription *value = description;
        check(AudioObjectSetPropertyData(tap, &address, 0, nullptr, sizeof value, &value));
        muted = true;
    }
    void run(Process process, Event event) {
        std::array<float, 1920> samples{};
        bool playing = false;
        auto nextCheck = std::chrono::steady_clock::now(), lastWanted = nextCheck;
        while (!(control(context) & 1)) {
            check(error.load());
            bool wanted = (control(context) & 2) != 0;
            if (wanted != playing || overflow.exchange(false)) {
                audible.store(false); resetOutput.store(true); input.discard(); event(context, 2); playing = wanted;
            }
            auto now = std::chrono::steady_clock::now();
            if (wanted) lastWanted = now;
            const auto idle = std::chrono::duration_cast<std::chrono::milliseconds>(now - lastWanted);
            const int step = spotifast_soloist_step(running, wanted, idle.count());
            if (step > 0) start();
            else if (step < 0) stop();
            if (now >= nextCheck) {
                nextCheck = now + std::chrono::milliseconds(500);
                auto current = get<AudioStreamBasicDescription>(tap, kAudioTapPropertyFormat);
                if (output != get<AudioObjectID>(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice)
                    || current.mSampleRate != tapFormat.mSampleRate || current.mFormatFlags != tapFormat.mFormatFlags
                    || current.mChannelsPerFrame != tapFormat.mChannelsPerFrame || layout(output) != channels)
                    throw static_cast<OSStatus>(kAudioHardwareBadDeviceError);
            }
            size_t count = input.pop(samples.data(), samples.size());
            if (playing && count) {
                if (!muted) {
                    if (!std::any_of(samples.begin(), samples.begin() + count, [](float value) { return value != 0.f; }))
                        continue; // Permission pending, denied, or the source is silent.
                    mute(CATapMutedWhenTapped); input.discard(); event(context, 2); event(context, 1);
                    continue; // Discard audio that was already heard on the dry route.
                }
                process(context, samples.data(), count, static_cast<uint32_t>(format.mSampleRate));
                if (!rendered.push(samples.data(), count)) overflow.store(true);
                audible.store(true);
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(2));
        }
    }
};
int run(uint32_t pid, void *context, Control control, Process process, Event event) API_AVAILABLE(macos(14.2));
int run(uint32_t pid, void *context, Control control, Process process, Event event) {
    Route route(context, control);
    try {
        while (!(control(context) & 1) && !route.open(static_cast<pid_t>(pid)))
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
        if (!(control(context) & 1)) route.run(process, event);
        return 0;
    } catch (OSStatus error) {
        route.audible.store(false);
        if (route.muted) {
            // Keep the dry source muted until the backend stops its child.
            event(context, 3);
            while (!(control(context) & 1)) std::this_thread::sleep_for(std::chrono::milliseconds(20));
        }
        return static_cast<int>(error);
    }
}
}
extern "C" int spotifast_soloist_step(bool running, bool wanted, int64_t idle_ms) {
    if (wanted) return running ? 0 : 1;
    // Not at once: Soloist reports a pause between songs too.
    return running && idle_ms >= 1000 ? -1 : 0;
}
extern "C" int spotifast_soloist_audio(uint32_t pid, void *context, Control control, Process process, Event event) {
    @autoreleasepool {
        // Not @available: with macOS 11 as the target it calls
        // __isPlatformVersionAtLeast, and link-time optimisation leaves the
        // release without a copy of that, so the app would not link.
        if (![NSProcessInfo.processInfo isOperatingSystemAtLeastVersion:{14, 2, 0}])
            return static_cast<int>(kAudioHardwareUnsupportedOperationError);
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
        return run(pid, context, control, process, event);
#pragma clang diagnostic pop
    }
}
