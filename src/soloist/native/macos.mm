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
#include <cerrno>
#include <chrono>
#include <memory>
#include <signal.h>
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
    CATapDescription *description = nil;
    // The tap carries the output stream's own channels; `format` is the
    // stereo pair taken from it, which the DSP and the queue play.
    AudioStreamBasicDescription tapFormat{}, format{};
    Layout channels;
    std::array<float, 4096> pair{};
    Ring input, rendered;
    std::atomic<bool> audible{false}, overflow{false}, resetOutput{false};
    std::atomic<OSStatus> error{noErr};
    bool muted = false;
    Route(void *ctx, Control ctl) : context(ctx), control(ctl) {}
    void stopStreams() {
        audible.store(false);
        if (queue) { AudioQueueStop(queue, true); AudioQueueDispose(queue, true); queue = nullptr; }
        if (io) { AudioDeviceStop(device, io); AudioDeviceDestroyIOProcID(device, io); io = nullptr; }
        if (device) { AudioHardwareDestroyAggregateDevice(device); device = 0; }
    }
    ~Route() {
        stopStreams();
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
        auto data = static_cast<float *>(buffer->mAudioData);
        const size_t count = buffer->mAudioDataBytesCapacity / sizeof(float);
        size_t copied = 0;
        if (self.resetOutput.exchange(false)) self.rendered.discard();
        if (self.audible.load() && (self.control(self.context) & 2)) copied = self.rendered.pop(data, count);
        else self.rendered.discard();
        std::fill(data + copied, data + count, 0.f);
        buffer->mAudioDataByteSize = static_cast<UInt32>(count * sizeof(float));
        OSStatus result = AudioQueueEnqueueBuffer(queue, buffer, 0, nullptr);
        if (result) self.error.store(result);
    }
    bool open(pid_t pid, bool startMuted = false) {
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
        // Waiting for permission must not silence ordinary playback; when
        // reopening an already-muted route (e.g. Bluetooth A2DP<->HFP switch),
        // start muted immediately to avoid any unattenuated volume spike.
        description.muteBehavior = startMuted ? CATapMutedWhenTapped : CATapUnmuted;
        muted = startMuted;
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
        check(AudioDeviceStart(device, io));
        // Prepare a silent output before muting Soloist. The queue follows the
        // default device; a change restarts the route to renegotiate its format.
        check(AudioQueueNewOutput(&format, render, this, nullptr, nullptr, 0, &queue));
        check(AudioQueueSetParameter(queue, kAudioQueueParam_Volume, 1));
        const UInt32 bytes = static_cast<UInt32>(format.mSampleRate / 100) * 8;
        for (int i = 0; i < 3; ++i) {
            AudioQueueBufferRef buffer = nullptr;
            check(AudioQueueAllocateBuffer(queue, bytes, &buffer)); render(this, queue, buffer);
        }
        check(AudioQueueStart(queue, nullptr));
        return true;
    }
    void mute() {
        description.muteBehavior = CATapMutedWhenTapped;
        auto address = property(kAudioTapPropertyDescription);
        CATapDescription *value = description;
        check(AudioObjectSetPropertyData(tap, &address, 0, nullptr, sizeof value, &value));
        muted = true;
    }
    void run(Process process, Event event) {
        std::array<float, 1920> samples{};
        bool playing = false;
        auto nextCheck = std::chrono::steady_clock::now();
        while (!(control(context) & 1)) {
            check(error.load());
            bool wanted = (control(context) & 2) != 0;
            if (wanted != playing || overflow.exchange(false)) {
                audible.store(false); resetOutput.store(true); input.discard(); event(context, 2); playing = wanted;
            }
            auto now = std::chrono::steady_clock::now();
            if (now >= nextCheck) {
                nextCheck = now + std::chrono::milliseconds(250);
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
                    mute(); input.discard(); event(context, 2); event(context, 1);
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
template<class RouteT, class MakeRoute, class NowFn, class SleepFn, class AliveFn>
int runRouteLoop(uint32_t pid, void *context, Control control, Process process, Event event,
                 MakeRoute &&makeRoute, NowFn &&now, SleepFn &&sleepMs, AliveFn &&isAlive,
                 int maxConsecutiveErrors = 40) {
    std::unique_ptr<RouteT> active;
    bool wasMuted = false;
    OSStatus lastError = noErr;
    int consecutiveErrors = 0;

    while (!(control(context) & 1)) {
        if (!isAlive(static_cast<pid_t>(pid))) return 0;
        try {
            auto next = makeRoute();
            bool opened = false;
            while (!(control(context) & 1)) {
                if (!isAlive(static_cast<pid_t>(pid))) return 0;
                if (next->open(static_cast<pid_t>(pid), wasMuted)) { opened = true; break; }
                sleepMs(100);
            }
            if (!opened || (control(context) & 1)) return 0;
            // Swap in the new route before destroying the old tap so a muted
            // source never unmutes at unity volume between routes.
            active = std::move(next);
            if (wasMuted) event(context, 2);
            const auto startedAt = now();
            try {
                active->run(process, event);
                return 0;
            } catch (OSStatus runError) {
                if (now() - startedAt >= std::chrono::seconds(2))
                    consecutiveErrors = 0;
                throw runError;
            }
        } catch (OSStatus error) {
            lastError = error;
            if (active) {
                wasMuted = wasMuted || active->muted;
                // Stop audio I/O immediately while keeping any muted tap alive
                // until the replacement route opens.
                active->stopStreams();
            }
            if (control(context) & 1) return 0;
            if (++consecutiveErrors >= maxConsecutiveErrors) {
                if (wasMuted) {
                    event(context, 3);
                    while (!(control(context) & 1)) sleepMs(20);
                }
                return static_cast<int>(lastError);
            }
            sleepMs(150);
        }
    }
    return 0;
}
int run(uint32_t pid, void *context, Control control, Process process, Event event) API_AVAILABLE(macos(14.2));
int run(uint32_t pid, void *context, Control control, Process process, Event event) {
    return runRouteLoop<Route>(
        pid, context, control, process, event,
        [&]() { return std::make_unique<Route>(context, control); },
        []() { return std::chrono::steady_clock::now(); },
        [](int ms) { std::this_thread::sleep_for(std::chrono::milliseconds(ms)); },
        [](pid_t p) { return kill(p, 0) == 0 || errno != ESRCH; });
}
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

extern "C" __attribute__((visibility("hidden"))) int spotifast_soloist_macos_test_route_loop() {
    struct Harness {
        bool stop = false;
        bool alive = true;
        int opens = 0;
        int liveMutedTaps = 0;
        int stopStreamsCalls = 0;
        int resetEvents = 0;
        int failEvents = 0;
        bool sawOverlapOnReopen = false;
        std::vector<bool> openMutedArgs;
        std::chrono::steady_clock::time_point clock{};
        std::vector<int> openPlan; // 0 = ok, >0 = throw OSStatus, -1 = return false
        std::vector<int> runPlan;  // 0 = return cleanly, >0 = throw OSStatus (and advance clock by runAdvanceMs)
        int runAdvanceMs = 0;
    };
    struct FakeRoute {
        Harness *h;
        bool muted = false;
        bool hasTap = false;
        bool streamsStopped = false;
        explicit FakeRoute(Harness *harness) : h(harness) {}
        void stopStreams() {
            if (!streamsStopped) {
                streamsStopped = true;
                h->stopStreamsCalls++;
            }
        }
        ~FakeRoute() {
            stopStreams();
            if (hasTap && muted) h->liveMutedTaps--;
        }
        bool open(pid_t, bool startMuted) {
            const int idx = h->opens++;
            h->openMutedArgs.push_back(startMuted);
            const int action = idx < static_cast<int>(h->openPlan.size()) ? h->openPlan[idx] : 0;
            if (action < 0) return false;
            if (action > 0) throw static_cast<OSStatus>(action);
            if (startMuted && h->liveMutedTaps > 0) h->sawOverlapOnReopen = true;
            muted = startMuted;
            hasTap = true;
            if (muted) h->liveMutedTaps++;
            return true;
        }
        void run(Process, Event) {
            if (!muted) {
                muted = true;
                h->liveMutedTaps++;
            }
            const int runIdx = static_cast<int>(h->runPlan.size()) > 0 ? 0 : -1;
            int action = 0;
            if (runIdx == 0) {
                action = h->runPlan.front();
                h->runPlan.erase(h->runPlan.begin());
            }
            if (h->runAdvanceMs > 0) h->clock += std::chrono::milliseconds(h->runAdvanceMs);
            if (action > 0) throw static_cast<OSStatus>(action);
            h->stop = true;
        }
    };
    auto ctl = [](void *ctx) -> uint32_t {
        auto *h = static_cast<Harness *>(ctx);
        return (h->stop ? 1u : 0u) | 2u;
    };
    auto proc = [](void *, float *, size_t, uint32_t) {};
    auto ev = [](void *ctx, uint32_t code) {
        auto *h = static_cast<Harness *>(ctx);
        if (code == 2) h->resetEvents++;
        if (code == 3) {
            h->failEvents++;
            h->stop = true;
        }
    };
    auto runCase = [&](Harness &h, int maxErr = 4) {
        return runRouteLoop<FakeRoute>(
            1234, &h, ctl, proc, ev,
            [&]() { return std::make_unique<FakeRoute>(&h); },
            [&]() { return h.clock; },
            [&](int ms) { h.clock += std::chrono::milliseconds(ms); },
            [&](pid_t) { return h.alive; },
            maxErr);
    };

    // 1. Bluetooth A2DP->HFP->A2DP switches reopen muted-to-muted with DSP reset and zero AudioLost.
    {
        Harness h;
        h.openPlan = {0, static_cast<int>(kAudioHardwareBadDeviceError), 0, 0};
        h.runPlan = {
            static_cast<int>(kAudioHardwareBadDeviceError),
            static_cast<int>(kAudioHardwareBadDeviceError),
            0,
        };
        if (runCase(h, 4) != 0) return 1;
        if (h.failEvents != 0) return 2;
        if (h.resetEvents != 2) return 3;
        if (!h.sawOverlapOnReopen) return 4;
        if (h.openMutedArgs.size() != 4 || h.openMutedArgs[0] || !h.openMutedArgs[1] || !h.openMutedArgs[2] || !h.openMutedArgs[3])
            return 5;
        if (h.liveMutedTaps != 0) return 6;
    }

    // 2. Routes running >= 2s reset consecutiveErrors so long sessions survive unlimited switches.
    {
        Harness h;
        h.runAdvanceMs = 2500;
        h.runPlan = {
            static_cast<int>(kAudioHardwareBadDeviceError),
            static_cast<int>(kAudioHardwareBadDeviceError),
            static_cast<int>(kAudioHardwareBadDeviceError),
            static_cast<int>(kAudioHardwareBadDeviceError),
            static_cast<int>(kAudioHardwareBadDeviceError),
            0,
        };
        if (runCase(h, 2) != 0) return 7;
        if (h.failEvents != 0) return 8;
        if (h.resetEvents != 5) return 9;
    }

    // 3. Persistent errors past maxConsecutiveErrors emit event(3) and return the OSStatus.
    {
        Harness h;
        h.openPlan = {
            0,
            static_cast<int>(kAudioHardwareBadDeviceError),
            static_cast<int>(kAudioHardwareBadDeviceError),
            static_cast<int>(kAudioHardwareBadDeviceError),
        };
        h.runPlan = {static_cast<int>(kAudioHardwareBadDeviceError)};
        const int status = runCase(h, 3);
        if (status != static_cast<int>(kAudioHardwareBadDeviceError)) return 10;
        if (h.failEvents != 1) return 11;
        if (h.liveMutedTaps != 0) return 12;
    }

    // 4. Child exit terminates cleanly without emitting AudioLost.
    {
        Harness h;
        h.alive = false;
        if (runCase(h, 3) != 0) return 13;
        if (h.failEvents != 0 || h.opens != 0) return 14;
    }

    return 0;
}
