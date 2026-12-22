// A private tap of the owned Soloist process, followed by our existing DSP.
// Audio callbacks only move floats through bounded single-producer rings.
#import <Foundation/Foundation.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreAudio/AudioHardwareTapping.h>
#import <CoreAudio/CATapDescription.h>
#import <AudioToolbox/AudioToolbox.h>
#include "audio.h"
#include "drift.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <memory>
#include <pthread.h>
#include <string>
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
    static constexpr size_t capacity = 65536;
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
    size_t waiting() const { return write.load(std::memory_order_acquire) - read.load(std::memory_order_acquire); }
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
// Counts changes to the default output and to the devices there are, so a
// route hears of one at once instead of at its next check. Never removed: the
// listener touches nothing but this counter.
std::atomic<uint32_t> hardware{0};
OSStatus hardwareChanged(AudioObjectID, UInt32, const AudioObjectPropertyAddress *, void *) {
    hardware.fetch_add(1); return noErr;
}
void watchHardware() {
    static const bool watching = [] {
        for (auto selector : {kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices}) {
            auto address = property(selector);
            AudioObjectAddPropertyListener(kAudioObjectSystemObject, &address, hardwareChanged, nullptr);
        }
        return true;
    }();
    (void)watching;
}
AudioObjectID deviceFor(NSString *uid) {
    AudioObjectID device = 0; UInt32 size = sizeof device;
    auto address = property(kAudioHardwarePropertyTranslateUIDToDevice);
    CFStringRef value = (__bridge CFStringRef)uid;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, sizeof value, &value, &size, &device)) return 0;
    if (!device) return 0;
    UInt32 alive = 0; size = sizeof alive;
    address = property(kAudioDevicePropertyDeviceIsAlive);
    if (AudioObjectGetPropertyData(device, &address, 0, nullptr, &size, &alive) || !alive) return 0;
    return device;
}
// The UID of the output `chosen` names. Older builds saved a device's name, so
// an output with that name counts too. nil when there is none.
NSString *outputFor(NSString *chosen) {
    if (deviceFor(chosen)) return chosen;
    auto address = property(kAudioHardwarePropertyDevices); UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &address, 0, nullptr, &size)) return nil;
    std::vector<AudioObjectID> devices(size / sizeof(AudioObjectID));
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, 0, nullptr, &size, devices.data())) return nil;
    devices.resize(size / sizeof(AudioObjectID));
    for (AudioObjectID device : devices) {
        // An interface's microphone may be a device with the same name.
        AudioObjectPropertyAddress streams = {kAudioDevicePropertyStreams,
            kAudioObjectPropertyScopeOutput, kAudioObjectPropertyElementMain};
        if (AudioObjectGetPropertyDataSize(device, &streams, 0, nullptr, &size) || !size) continue;
        try {
            NSString *name = (__bridge_transfer NSString *)get<CFStringRef>(device, kAudioObjectPropertyName);
            if (![name isEqualToString:chosen]) continue;
            NSString *uid = (__bridge_transfer NSString *)get<CFStringRef>(device, kAudioDevicePropertyDeviceUID);
            if (deviceFor(uid)) return uid;
        } catch (OSStatus) {} // It went away meanwhile.
    }
    return nil;
}
constexpr uint32_t choiceBits = ~3u;
// 60 ms in blocks of 10: half of it ran dry now and then on a busy Mac.
constexpr int queueBlocks = 6;
API_AVAILABLE(macos(14.2)) NSDictionary *tapDevice(CATapDescription *description, NSString *name) {
    return @{@kAudioAggregateDeviceNameKey:name,
        @kAudioAggregateDeviceUIDKey:NSUUID.UUID.UUIDString, @kAudioAggregateDeviceIsPrivateKey:@YES,
        @kAudioAggregateDeviceTapAutoStartKey:@YES,
        @kAudioAggregateDeviceTapListKey:@[@{@kAudioSubTapUIDKey:description.UUID.UUIDString,
                                            @kAudioSubTapDriftCompensationKey:@YES}]};
}
// Keeps Soloist's own sound off every output, not only the one a route taps,
// for as long as routes come and go. Its source plays at full volume behind
// the route, so an output it moves to by itself, such as headphones just
// plugged in, must never play it before the next route is up. macOS mutes a
// process only while something reads its tap, whatever the mute behaviour
// says, so this reads it and drops the sound.
struct API_AVAILABLE(macos(14.2)) Guard {
    AudioObjectID tap = 0, device = 0;
    AudioDeviceIOProcID io = nullptr;
    ~Guard() { release(); }
    void release() {
        if (io) { AudioDeviceStop(device, io); AudioDeviceDestroyIOProcID(device, io); }
        if (device) AudioHardwareDestroyAggregateDevice(device);
        if (tap) AudioHardwareDestroyProcessTap(tap);
        io = nullptr; device = tap = 0;
    }
    static OSStatus drop(AudioObjectID, const AudioTimeStamp *, const AudioBufferList *,
                         const AudioTimeStamp *, AudioBufferList *, const AudioTimeStamp *, void *) { return noErr; }
    void hold(AudioObjectID process) {
        if (io) return;
        CATapDescription *all = [[CATapDescription alloc] initStereoMixdownOfProcesses:@[@(process)]];
        all.name = @"Spotifast Soloist guard";
        all.privateTap = YES;
        all.muteBehavior = CATapMutedWhenTapped;
        // Without it the route's own tap still mutes the output it is on.
        if (AudioHardwareCreateProcessTap(all, &tap)
            || AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)tapDevice(all, @"Spotifast Soloist guard"), &device)
            || AudioDeviceCreateIOProcID(device, drop, nullptr, &io) || AudioDeviceStart(device, io)) release();
    }
};
struct API_AVAILABLE(macos(14.2)) Route {
    void *context; Control control; Chosen chosen;
    Guard &guard;
    AudioObjectID source = 0, tap = 0, device = 0, output = 0;
    AudioDeviceIOProcID io = nullptr;
    AudioQueueRef queue = nullptr;
    CATapDescription *description = nil;
    // The tap carries the output stream's own channels; `format` is the
    // stereo pair taken from it, which the DSP and the queue play.
    AudioStreamBasicDescription tapFormat{}, format{};
    Layout channels;
    std::array<float, 4096> pair{};
    Ring input, rendered;
    // Whether the queue plays what is rendered, or waits for its cushion.
    std::atomic<bool> flowing{false}, closing{false};
    Drift drift;
    std::vector<float> paced;
    std::atomic<bool> audible{false}, overflow{false}, resetOutput{false};
    std::atomic<OSStatus> error{noErr}, queueError{noErr};
    bool muted = false;
    // The output the queue plays on: the UID chosen, or nil while it follows
    // the default. `lost` is a chosen output that cannot be played on now.
    NSString *target = nil;
    uint32_t choice = 0;
    bool lost = false;
    Route(void *ctx, Control ctl, Chosen chose, Guard &keep)
        : context(ctx), control(ctl), chosen(chose), guard(keep) {}
    static void fade(float *data, size_t count, bool in) {
        const size_t frames = count / 2;
        for (size_t i = 0; i < frames; ++i) {
            const float at = (static_cast<float>(i) + 0.5f) / static_cast<float>(frames);
            const float gain = 0.5f - 0.5f * std::cos(static_cast<float>(M_PI) * (in ? at : 1 - at));
            data[2 * i] *= gain; data[2 * i + 1] *= gain;
        }
    }
    // Lets what is playing fade and the silence after it reach the device,
    // which may otherwise stop on the last thing it held.
    void quietQueue() {
        if (!queue || !flowing.load()) return;
        closing.store(true);
        for (int i = 0; i < 25 && flowing.load() && !queueError.load(); ++i)
            std::this_thread::sleep_for(std::chrono::milliseconds(2));
        std::this_thread::sleep_for(std::chrono::milliseconds(10 * queueBlocks + 40));
    }
    void closeQueue() {
        audible.store(false);
        if (queue) { AudioQueueStop(queue, true); AudioQueueDispose(queue, true); }
        queue = nullptr;
        // No callback runs now: the next queue starts from silence.
        flowing.store(false); closing.store(false);
    }
    ~Route() {
        closeQueue();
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
        auto data = static_cast<float *>(buffer->mAudioData);
        const size_t count = buffer->mAudioDataBytesCapacity / sizeof(float);
        size_t copied = 0;
        // Sound cut or begun in the middle of a wave is a sharp click, so the
        // first and last block of every stretch is faded.
        const bool stop = self.resetOutput.load() || self.closing.load() || !self.audible.load()
            || !(self.control(self.context) & 2);
        if (self.flowing.load()) {
            copied = self.rendered.pop(data, count);
            // Running dry fills the cushion again: one short pause, not a
            // stretch of clicks.
            if (stop || copied < count || self.rendered.waiting() < count) {
                fade(data, copied, false);
                self.flowing.store(false);
            }
        } else if (stop) {
            self.resetOutput.store(false);
            self.rendered.discard();
        } else if (self.rendered.waiting() >= 2 * Drift::cushion(self.format.mSampleRate)) {
            copied = self.rendered.pop(data, count);
            fade(data, copied, true);
            self.flowing.store(true);
        }
        std::fill(data + copied, data + count, 0.f);
        buffer->mAudioDataByteSize = static_cast<UInt32>(count * sizeof(float));
        OSStatus result = AudioQueueEnqueueBuffer(queue, buffer, 0, nullptr);
        if (result) self.queueError.store(result);
    }
    // Opens the queue on the chosen output. Throws when it cannot.
    void startQueue() {
        check(AudioQueueNewOutput(&format, render, this, nullptr, nullptr, 0, &queue));
        check(AudioQueueSetParameter(queue, kAudioQueueParam_Volume, 1));
        if (target) {
            CFStringRef uid = (__bridge CFStringRef)target;
            check(AudioQueueSetProperty(queue, kAudioQueueProperty_CurrentDevice, &uid, sizeof uid));
        }
        const UInt32 bytes = static_cast<UInt32>(format.mSampleRate / 100) * 8;
        for (int i = 0; i < queueBlocks; ++i) {
            AudioQueueBufferRef buffer = nullptr;
            check(AudioQueueAllocateBuffer(queue, bytes, &buffer)); render(this, queue, buffer);
        }
        check(queueError.load());
        check(AudioQueueStart(queue, nullptr));
    }
    // A chosen output that is missing or refuses to play leaves Soloist muted
    // and says so; it never falls back to other speakers by itself. The
    // default output failing is the route's own failure.
    void openQueue(Event event) {
        quietQueue();
        closeQueue();
        queueError.store(noErr); resetOutput.store(true);
        drift.reset(format.mSampleRate);
        std::array<char, 1024> uid{};
        choice = control(context) & choiceBits;
        chosen(context, uid.data(), uid.size());
        target = uid[0] ? [NSString stringWithUTF8String:uid.data()] : nil;
        bool missing = false;
        if (target) {
            NSString *found = outputFor(target);
            missing = !found;
            if (found) {
                target = found;
                try { startQueue(); }
                catch (OSStatus) { closeQueue(); missing = true; }
            }
        } else startQueue();
        // Also said when nothing changed for this route: a choice made while
        // the last one was lost starts from a clean slate on the other side.
        lost = missing;
        // What came in meanwhile is late by now.
        input.discard();
        event(context, lost ? 4 : 5);
    }
    bool open(pid_t pid, bool mutedFromStart, Event event) {
        AudioObjectID process = 0; UInt32 size = sizeof process;
        auto address = property(kAudioHardwarePropertyTranslatePIDToProcessObject);
        if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, sizeof pid, &pid, &size, &process) || !process)
            return false; // Soloist has not opened its audio device yet.
        source = process;
        output = get<AudioObjectID>(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice);
        NSString *uid = (__bridge_transfer NSString *)get<CFStringRef>(output, kAudioDevicePropertyDeviceUID);
        channels = layout(output);
        description = channels.mixdown
            ? [[CATapDescription alloc] initStereoMixdownOfProcesses:@[@(process)]]
            : [[CATapDescription alloc] initWithProcesses:@[@(process)] andDeviceUID:uid withStream:channels.stream];
        description.name = @"Spotifast Soloist";
        description.privateTap = YES;
        // Waiting for permission must not silence ordinary playback. A route
        // that replaces one already heard has the permission.
        description.muteBehavior = mutedFromStart ? CATapMutedWhenTapped : CATapUnmuted;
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
        NSDictionary *aggregate = tapDevice(description, @"Spotifast Soloist (private)");
        check(AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)aggregate, &device));
        check(AudioDeviceCreateIOProcID(device, capture, this, &io));
        check(AudioDeviceStart(device, io));
        // Prepare a silent output before muting Soloist.
        openQueue(event);
        muted = mutedFromStart;
        return true;
    }
    void mute() {
        description.muteBehavior = CATapMutedWhenTapped;
        auto address = property(kAudioTapPropertyDescription);
        CATapDescription *value = description;
        check(AudioObjectSetPropertyData(tap, &address, 0, nullptr, sizeof value, &value));
        guard.hold(source);
        muted = true;
    }
    void run(Process process, Event event) {
        std::array<float, 1920> samples{};
        bool playing = false;
        auto nextCheck = std::chrono::steady_clock::now();
        uint32_t seen = hardware.load();
        while (!(control(context) & 1)) {
            check(error.load());
            if ((control(context) & choiceBits) != choice) openQueue(event);
            bool wanted = (control(context) & 2) != 0;
            if (wanted != playing || overflow.exchange(false)) {
                audible.store(false); resetOutput.store(true); drift.reset(format.mSampleRate); input.discard(); event(context, 2); playing = wanted;
            }
            auto now = std::chrono::steady_clock::now();
            const uint32_t change = hardware.load();
            if (now >= nextCheck || change != seen || queueError.load()) {
                seen = change;
                nextCheck = now + std::chrono::milliseconds(500);
                auto current = get<AudioStreamBasicDescription>(tap, kAudioTapPropertyFormat);
                if (output != get<AudioObjectID>(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice)
                    || current.mSampleRate != tapFormat.mSampleRate || current.mFormatFlags != tapFormat.mFormatFlags
                    || current.mChannelsPerFrame != tapFormat.mChannelsPerFrame || layout(output) != channels)
                    throw static_cast<OSStatus>(kAudioHardwareBadDeviceError);
                if (!target) check(queueError.load());
                else if (!lost && (queueError.load() || !deviceFor(target))) {
                    closeQueue(); lost = true; event(context, 4);
                } else if (lost && outputFor(target)) openQueue(event);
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
                if (!queue) continue;
                if (!flowing.load()) drift.unsettle();
                const double step = flowing.load() ? drift.step(rendered.waiting() / 2, count / 2) : 1;
                drift.process(samples.data(), count / 2, step, paced);
                if (!rendered.push(paced.data(), paced.size())) overflow.store(true);
                audible.store(true);
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(2));
        }
    }
};
// How often in a row a route that fails at once is opened again.
constexpr int reopenLimit = 10;
int run(uint32_t pid, void *context, Control control, Process process, Event event, Chosen chosen) API_AVAILABLE(macos(14.2));
int run(uint32_t pid, void *context, Control control, Process process, Event event, Chosen chosen) {
    watchHardware();
    // This thread feeds the output: other work must not hold it up.
    pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    const auto stopped = [&] { return (control(context) & 1) != 0; };
    Guard guard;
    std::unique_ptr<Route> route;
    bool muted = false;
    for (int failures = 0;;) {
        const auto opened = std::chrono::steady_clock::now();
        try {
            // The route before this one keeps its output muted until the new
            // one has taken over.
            auto next = std::make_unique<Route>(context, control, chosen, guard);
            while (!stopped() && !next->open(static_cast<pid_t>(pid), muted, event))
                std::this_thread::sleep_for(std::chrono::milliseconds(100));
            route = std::move(next);
            if (stopped()) return 0;
            if (muted) event(context, 2);
            route->run(process, event);
            return 0;
        } catch (OSStatus error) {
            if (route) { route->audible.store(false); muted = muted || route->muted; }
            if (std::chrono::steady_clock::now() - opened > std::chrono::seconds(10)) failures = 0;
            // The default output moving, to headphones just plugged in for
            // one, or changing its format needs a route made for it. Soloist
            // itself plays on.
            if (++failures <= reopenLimit) {
                if (failures > 1) std::this_thread::sleep_for(std::chrono::milliseconds(200));
                if (stopped()) return 0;
                continue;
            }
            if (muted) {
                // Keep the dry source muted until the backend stops its child.
                event(context, 3);
                while (!stopped()) std::this_thread::sleep_for(std::chrono::milliseconds(20));
            }
            return static_cast<int>(error);
        }
    }
}
}
extern "C" int spotifast_soloist_audio(uint32_t pid, void *context, Control control, Process process, Event event, Chosen chosen) {
    @autoreleasepool {
        // Not @available: with macOS 11 as the target it calls
        // __isPlatformVersionAtLeast, and link-time optimisation leaves the
        // release without a copy of that, so the app would not link.
        if (![NSProcessInfo.processInfo isOperatingSystemAtLeastVersion:{14, 2, 0}])
            return static_cast<int>(kAudioHardwareUnsupportedOperationError);
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
        return run(pid, context, control, process, event, chosen);
#pragma clang diagnostic pop
    }
}
extern "C" uint32_t spotifast_soloist_delay_ms() {
    return static_cast<uint32_t>(Drift::cushion(1000)) + 10 * queueBlocks;
}
extern "C" bool spotifast_output_can_be_chosen() {
    // Not @available, for the reason given in spotifast_soloist_audio.
    return [NSProcessInfo.processInfo isOperatingSystemAtLeastVersion:{14, 2, 0}];
}
// The Rust tests drive the clock correction through these.
extern "C" void *spotifast_drift_test_new(double rate) { auto *drift = new Drift; drift->reset(rate); return drift; }
extern "C" void spotifast_drift_test_free(void *drift) { delete static_cast<Drift *>(drift); }
extern "C" double spotifast_drift_test_step(void *drift, size_t waiting, size_t added) {
    return static_cast<Drift *>(drift)->step(waiting, added);
}
// Returns how many frames came out; `out` has room for `room` of them.
extern "C" size_t spotifast_drift_test_process(void *drift, const float *data, size_t frames, double step, float *out, size_t room) {
    std::vector<float> paced;
    static_cast<Drift *>(drift)->process(data, frames, step, paced);
    std::copy_n(paced.data(), std::min(paced.size(), 2 * room), out);
    return paced.size() / 2;
}
