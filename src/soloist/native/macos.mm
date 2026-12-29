// A private tap of the owned Soloist process, followed by our existing DSP.
// Audio callbacks only move floats through bounded single-producer rings.
//
// Two processes share the work. macOS ranks a process that captures and plays
// at once like a call, above any music, when it decides which device AirPods
// play, so a phone could not take them back. The helper (Capture) only taps
// and the app (Route) only plays. They talk over the helper's stdin and
// stdout, whose end also tells each that the other is gone.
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
#include <csignal>
#include <cstring>
#include <memory>
#include <poll.h>
#include <sys/sysctl.h>
#include <thread>
#include <unistd.h>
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
// The process that started this one, or 0. Soloist and the helper are both
// started by the app, and a number reused by another program is not.
pid_t parent(pid_t pid) {
    int name[] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
    kinfo_proc info{}; size_t size = sizeof info;
    return sysctl(name, 4, &info, &size, nullptr, 0) || !size ? 0 : info.kp_eproc.e_ppid;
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
// What the app asks of the helper, one byte each. The end of the stream asks
// it to quit.
enum Command : char { Start = 'P', Stop = 'S', Mute = 'M' };
// What the helper tells the app. Only Samples has a payload: `value` floats.
enum Kind : uint32_t { Opened = 1, Samples, Muted, Gap, Failed };
struct Frame { uint32_t kind, value; };
constexpr size_t frameSamples = 1920;
bool put(int fd, const void *data, size_t size) {
    auto bytes = static_cast<const char *>(data);
    while (size) {
        const ssize_t count = write(fd, bytes, size);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) return false;
        bytes += count; size -= static_cast<size_t>(count);
    }
    return true;
}
bool readable(int fd, int milliseconds) {
    pollfd wait = {fd, POLLIN, 0};
    return poll(&wait, 1, milliseconds) > 0;
}
// A private device that carries only the tap, which mutes nothing without one.
OSStatus carry(CATapDescription *tap, AudioObjectID *device) API_AVAILABLE(macos(14.2));
OSStatus carry(CATapDescription *tap, AudioObjectID *device) {
    NSDictionary *aggregate = @{@kAudioAggregateDeviceNameKey:@"Spotifast Soloist (private)",
        @kAudioAggregateDeviceUIDKey:NSUUID.UUID.UUIDString, @kAudioAggregateDeviceIsPrivateKey:@YES,
        @kAudioAggregateDeviceTapAutoStartKey:@YES,
        @kAudioAggregateDeviceTapListKey:@[@{@kAudioSubTapUIDKey:tap.UUID.UUIDString,
                                            @kAudioSubTapDriftCompensationKey:@YES}]};
    return AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)aggregate, device);
}
AudioObjectID processOf(pid_t pid) {
    AudioObjectID process = 0; UInt32 size = sizeof process;
    auto address = property(kAudioHardwarePropertyTranslatePIDToProcessObject);
    return AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, sizeof pid, &pid, &size, &process) ? 0 : process;
}
// The helper's side: the tap, and its muting of Soloist.
struct API_AVAILABLE(macos(14.2)) Capture {
    AudioObjectID tap = 0, device = 0, output = 0;
    AudioDeviceIOProcID io = nullptr;
    CATapDescription *description = nil;
    // The tap carries the output stream's own channels; `format` is the
    // stereo pair taken from it, which the DSP and the queue play.
    AudioStreamBasicDescription tapFormat{}, format{};
    Layout channels;
    std::array<float, 4096> pair{};
    Ring input;
    std::atomic<bool> overflow{false};
    std::atomic<OSStatus> error{noErr};
    bool muted = false, running = false;
    ~Capture() {
        if (io) { AudioDeviceStop(device, io); AudioDeviceDestroyIOProcID(device, io); }
        if (device) AudioHardwareDestroyAggregateDevice(device);
        if (tap) AudioHardwareDestroyProcessTap(tap);
    }
    static OSStatus capture(AudioObjectID, const AudioTimeStamp *, const AudioBufferList *buffers,
                            const AudioTimeStamp *, AudioBufferList *, const AudioTimeStamp *, void *ctx) {
        auto &self = *static_cast<Capture *>(ctx);
        if (!buffers) return noErr;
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
    bool open(pid_t pid, CATapMuteBehavior behavior = CATapUnmuted) {
        const AudioObjectID process = processOf(pid);
        if (!process) return false; // Soloist has not opened its audio device yet.
        output = get<AudioObjectID>(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice);
        NSString *uid = (__bridge_transfer NSString *)get<CFStringRef>(output, kAudioDevicePropertyDeviceUID);
        channels = layout(output);
        description = channels.mixdown
            ? [[CATapDescription alloc] initStereoMixdownOfProcesses:@[@(process)]]
            : [[CATapDescription alloc] initWithProcesses:@[@(process)] andDeviceUID:uid withStream:channels.stream];
        description.name = @"Spotifast Soloist";
        description.privateTap = YES;
        // Waiting for permission must not silence ordinary playback.
        description.muteBehavior = behavior;
        muted = behavior != CATapUnmuted;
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
        check(carry(description, &device));
        check(AudioDeviceCreateIOProcID(device, capture, this, &io));
        return true;
    }
    void mute(CATapMuteBehavior behavior) {
        if (description.muteBehavior == behavior) return;
        description.muteBehavior = behavior;
        auto address = property(kAudioTapPropertyDescription);
        CATapDescription *value = description;
        check(AudioObjectSetPropertyData(tap, &address, 0, nullptr, sizeof value, &value));
        muted = true;
    }
    void start() {
        if (running) return;
        input.discard();
        check(AudioDeviceStart(device, io));
        running = true;
    }
    void stop() {
        if (!running) return;
        // Muted only while tapped, Soloist would come back at full volume
        // until the capture runs again.
        if (muted) mute(CATapMuted);
        check(AudioDeviceStop(device, io));
        running = false;
    }
    // Whether the output it was opened for is no longer the one in use.
    bool stale() {
        check(error.load());
        auto current = get<AudioStreamBasicDescription>(tap, kAudioTapPropertyFormat);
        return output != get<AudioObjectID>(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice)
            || current.mSampleRate != tapFormat.mSampleRate || current.mFormatFlags != tapFormat.mFormatFlags
            || current.mChannelsPerFrame != tapFormat.mChannelsPerFrame || layout(output) != channels;
    }
};
// The helper's work: it follows the output from device to device, as AirPods
// come and go, while Soloist plays on.
struct API_AVAILABLE(macos(14.2)) Helper {
    using Clock = std::chrono::steady_clock;
    pid_t pid; int commands, frames;
    std::unique_ptr<Capture> capture;
    // `told` is whether the app knows that Soloist is muted.
    bool wanted = false, muted = false, told = false, reopen = false;
    Clock::time_point failing, failed, nextCheck;
    bool tell(Kind kind, uint32_t value) {
        const Frame frame = {kind, value};
        return put(frames, &frame, sizeof frame);
    }
    // The old tap mutes Soloist until the new one does.
    bool replace() {
        auto next = std::make_unique<Capture>();
        if (!next->open(pid, muted ? CATapMuted : CATapUnmuted)) return true; // No audio device yet.
        if (!tell(Opened, static_cast<uint32_t>(next->format.mSampleRate))) return false;
        if (wanted) next->start();
        capture = std::move(next);
        reopen = false;
        // The old tap may have refused to mute, which this one does.
        return !muted || told || (told = tell(Muted, 0));
    }
    // Takes in what the app asks. False once it has closed the stream.
    bool listen(int milliseconds) {
        if (!readable(commands, milliseconds)) return true;
        char asked[16];
        const ssize_t count = read(commands, asked, sizeof asked);
        if (count <= 0) return false;
        for (ssize_t i = 0; i < count; ++i) switch (asked[i]) {
            case Start: wanted = true; break;
            case Stop: wanted = false; break;
            case Mute:
                // Audio from before was already heard on the dry route.
                muted = true;
                if (capture) { capture->mute(CATapMuted); capture->input.discard(); }
                // Without a tap yet, replace() opens a muted one and tells.
                if (capture && !(told = tell(Muted, 0))) return false;
                break;
            default: break;
        }
        return true;
    }
    bool work() {
        if (!capture || reopen) return replace();
        if (wanted) capture->start(); else capture->stop();
        const auto now = Clock::now();
        if (now >= nextCheck) {
            nextCheck = now + std::chrono::milliseconds(250);
            if (capture->stale()) { reopen = true; return true; }
        }
        if (capture->overflow.exchange(false)) { capture->input.discard(); if (!tell(Gap, 0)) return false; }
        std::array<float, frameSamples> samples;
        while (const size_t count = capture->running ? capture->input.pop(samples.data(), samples.size()) : 0)
            if (!tell(Samples, static_cast<uint32_t>(count)) || !put(frames, samples.data(), count * sizeof(float))) return false;
        return true;
    }
    // Returns once the app has closed either stream.
    void run() {
        int pause = 0;
        while (true) {
            try {
                if (!listen(pause) || !work()) return;
                // Paused, there is only the app to listen to, which wakes it.
                pause = !capture ? 100 : reopen ? 20 : wanted ? 2 : 100;
            } catch (OSStatus error) {
                // A device on its way in or out refuses for a moment.
                const auto now = Clock::now();
                if (!capture) throw;
                if (now - failed > std::chrono::seconds(2)) failing = now;
                failed = now;
                if (now - failing > std::chrono::seconds(6)) throw;
                reopen = true; pause = 100;
            }
        }
    }
};
// Holds AirPods here while playback starts. Spotify's own app on a phone shows
// this computer's song as playing there, and iOS then takes the AirPods back
// within seconds. An app that captures as well as plays outranks that, so the
// app captures its own output, unheard and unused, until the phone has tried.
struct API_AVAILABLE(macos(14.2)) Hold {
    std::unique_ptr<Capture> own;
    bool failed = false;
    // Playback goes on without it when anything here fails.
    void set(bool wanted) {
        if (!wanted) failed = false;
        if (failed || wanted == (own && own->running)) return;
        try {
            if (!wanted) { own->stop(); return; }
            if (!own) {
                auto capture = std::make_unique<Capture>();
                if (!capture->open(getpid())) return; // Not known to Core Audio yet.
                own = std::move(capture);
            }
            own->start();
        } catch (OSStatus) { own.reset(); failed = true; }
    }
};
// Keeps Soloist, which plays at full volume under the route, muted should the
// helper die and take its own mute along. It never runs, so macOS does not
// count the app as capturing, and it covers every output.
struct API_AVAILABLE(macos(14.2)) Guard {
    AudioObjectID tap = 0, device = 0;
    ~Guard() { close(); }
    void close() {
        if (device) AudioHardwareDestroyAggregateDevice(device);
        if (tap) AudioHardwareDestroyProcessTap(tap);
        device = tap = 0;
    }
    void open(pid_t pid) {
        const AudioObjectID process = processOf(pid);
        if (device || !process) return;
        CATapDescription *description = [[CATapDescription alloc] initStereoMixdownOfProcesses:@[@(process)]];
        description.name = @"Spotifast Soloist";
        description.privateTap = YES;
        description.muteBehavior = CATapMuted;
        if (AudioHardwareCreateProcessTap(description, &tap) || carry(description, &device)) close();
    }
};
// The app's side: DSP and the output.
struct API_AVAILABLE(macos(14.2)) Route {
    pid_t soloist; void *context; Control control; int commands, frames;
    AudioQueueRef queue = nullptr;
    std::array<AudioQueueBufferRef, 3> buffers{};
    double rate = 0;
    Ring rendered;
    std::atomic<bool> audible{false}, resetOutput{false};
    std::atomic<OSStatus> error{noErr};
    // Set while the queue runs: a stopping queue returns its buffers through
    // render(), which must not hand them back.
    std::atomic<bool> queueing{false};
    bool muted = false, asked = false, running = false, playing = false, overflow = false, gone = false;
    std::vector<char> received;
    bool queueRunning = false;
    std::chrono::steady_clock::time_point started, nextTry, failing;
    Hold hold;
    Guard guard;
    Route(pid_t soloist, void *ctx, Control ctl, int commands, int frames)
        : soloist(soloist), context(ctx), control(ctl), commands(commands), frames(frames) {}
    ~Route() {
        close();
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
    bool deviceless() { return (control(context) & 4) != 0; }
    void ask(Command command) { if (!put(commands, &command, 1)) lost(); }
    [[noreturn]] void lost() { gone = true; throw static_cast<OSStatus>(kAudioHardwareNotRunningError); }
    // The queue follows the default device. The helper reopens its tap for a
    // new one, and says so again, as the format may differ.
    void open(uint32_t sampleRate) {
        if (sampleRate < 8000 || sampleRate > 192000) lost();
        close();
        rate = sampleRate;
        const AudioStreamBasicDescription format = {rate, kAudioFormatLinearPCM,
            static_cast<AudioFormatFlags>(kAudioFormatFlagIsFloat) | kAudioFormatFlagIsPacked,
            2 * sizeof(float), 1, 2 * sizeof(float), 2, 32, 0};
        check(AudioQueueNewOutput(&format, render, this, nullptr, nullptr, 0, &queue));
        check(AudioQueueSetParameter(queue, kAudioQueueParam_Volume, 1));
        const UInt32 bytes = sampleRate / 100 * 8;
        for (auto &buffer : buffers) check(AudioQueueAllocateBuffer(queue, bytes, &buffer));
        overflow = true; // Nothing held from the last output fits this one.
    }
    void close() {
        audible.store(false); queueing.store(false); queueRunning = false;
        if (!queue) return;
        AudioQueueStop(queue, true); AudioQueueDispose(queue, true);
        queue = nullptr; error.store(noErr);
    }
    // The device may refuse for a moment while it comes in, as AirPods do.
    void keepPlaying() {
        const auto now = std::chrono::steady_clock::now();
        if (!running || queueRunning || !queue || now < nextTry) return;
        queueing.store(true);
        for (auto buffer : buffers) render(this, queue, buffer);
        const OSStatus status = deviceless() ? noErr : AudioQueueStart(queue, nullptr);
        queueRunning = status == noErr;
        if (queueRunning) { failing = {}; return; }
        queueing.store(false); AudioQueueReset(queue);
        if (failing == std::chrono::steady_clock::time_point{}) failing = now;
        if (now - failing > std::chrono::seconds(6)) throw status;
        nextTry = now + std::chrono::milliseconds(100);
    }
    // The capture and the output run only while Soloist plays: either one
    // keeps AirPods on this computer.
    void start() {
        ask(Start);
        running = true;
        started = std::chrono::steady_clock::now();
    }
    void stop() {
        hold.set(false);
        ask(Stop);
        running = false;
        queueing.store(false);
        if (queueRunning) check(AudioQueueStop(queue, true));
        queueRunning = false; failing = {};
    }
    void play(float *samples, size_t count, Process process) {
        if (!playing) return;
        if (!muted) {
            // Silence is permission pending or denied, or a silent source.
            // Soloist stays heard until the output that replaces it runs.
            if (!asked && queueRunning && std::any_of(samples, samples + count, [](float value) { return value != 0.f; })) {
                asked = true; ask(Mute);
            }
            return; // Already heard on the dry route.
        }
        process(context, samples, count, static_cast<uint32_t>(rate));
        if (!rendered.push(samples, count)) overflow = true;
        audible.store(true);
    }
    // Handles what the helper sent, waiting up to 2 ms for it.
    void receive(Process process, Event event) {
        if (!readable(frames, 2)) return;
        const size_t held = received.size();
        received.resize(held + 65536);
        const ssize_t count = read(frames, received.data() + held, 65536);
        received.resize(held + static_cast<size_t>(std::max<ssize_t>(count, 0)));
        if (count <= 0) lost();
        size_t at = 0;
        while (received.size() - at >= sizeof(Frame)) {
            Frame frame;
            memcpy(&frame, received.data() + at, sizeof frame);
            const size_t payload = frame.kind == Samples ? frame.value * sizeof(float) : 0;
            if (payload > frameSamples * sizeof(float)) lost();
            if (received.size() - at < sizeof frame + payload) break;
            std::array<float, frameSamples> samples;
            memcpy(samples.data(), received.data() + at + sizeof frame, payload);
            at += sizeof frame + payload;
            switch (frame.kind) {
                case Opened: open(frame.value); break;
                case Samples: play(samples.data(), frame.value, process); break;
                case Muted:
                    // Before the app hears of it and raises Soloist's volume.
                    if (!deviceless()) guard.open(soloist);
                    muted = true; event(context, 2); event(context, 1); break;
                case Gap: overflow = true; break;
                case Failed: throw static_cast<OSStatus>(frame.value);
                default: lost();
            }
        }
        received.erase(received.begin(), received.begin() + static_cast<ptrdiff_t>(at));
    }
    void run(Process process, Event event) {
        auto lastWanted = std::chrono::steady_clock::now();
        while (!(control(context) & 1)) {
            check(error.load());
            const bool wanted = (control(context) & 2) != 0;
            if (wanted != playing || overflow) {
                overflow = false;
                audible.store(false); resetOutput.store(true); event(context, 2); playing = wanted;
            }
            auto now = std::chrono::steady_clock::now();
            if (wanted) lastWanted = now;
            const auto idle = std::chrono::duration_cast<std::chrono::milliseconds>(now - lastWanted);
            const int step = queue ? spotifast_soloist_step(running, wanted, idle.count()) : 0;
            if (step > 0) start();
            else if (step < 0) stop();
            keepPlaying();
            const auto since = std::chrono::duration_cast<std::chrono::milliseconds>(now - started);
            if (!deviceless()) hold.set(spotifast_soloist_hold(running, std::max<int64_t>(since.count(), 0)));
            receive(process, event);
        }
    }
};
int run(uint32_t pid, int commands, int frames, void *context, Control control, Process process, Event event) API_AVAILABLE(macos(14.2));
int run(uint32_t pid, int commands, int frames, void *context, Control control, Process process, Event event) {
    Route route(static_cast<pid_t>(pid), context, control, commands, frames);
    try {
        route.run(process, event);
        return 0;
    } catch (OSStatus error) {
        route.audible.store(false);
        if (route.muted) {
            // The helper and the guard keep the dry source muted until the
            // backend stops its child. With neither, Soloist would play at
            // full volume, so it is held still instead.
            if (route.gone && !route.guard.device && parent(static_cast<pid_t>(pid)) == getpid()) kill(static_cast<pid_t>(pid), SIGSTOP);
            event(context, 3);
            while (!(control(context) & 1)) std::this_thread::sleep_for(std::chrono::milliseconds(20));
        }
        return static_cast<int>(error);
    }
}
void capture(uint32_t pid, int commands, int frames) API_AVAILABLE(macos(14.2));
void capture(uint32_t pid, int commands, int frames) {
    // Only for the app that started it, and only what that app started.
    const pid_t app = getppid();
    if (static_cast<pid_t>(pid) != app && parent(static_cast<pid_t>(pid)) != app) return;
    Helper helper{static_cast<pid_t>(pid), commands, frames};
    try {
        helper.run();
    } catch (OSStatus error) {
        const Frame frame = {Failed, static_cast<uint32_t>(error)};
        char ignored[16];
        // The tap stays, muted as it was, until the app closes the stream.
        if (put(frames, &frame, sizeof frame)) while (read(commands, ignored, sizeof ignored) > 0) {}
    }
}
// Not @available: with macOS 11 as the target it calls
// __isPlatformVersionAtLeast, and link-time optimisation leaves the release
// without a copy of that, so the app would not link.
bool supported() { return [NSProcessInfo.processInfo isOperatingSystemAtLeastVersion:{14, 2, 0}]; }
}
extern "C" int spotifast_soloist_step(bool running, bool wanted, int64_t idle_ms) {
    if (wanted) return running ? 0 : 1;
    // Not at once: Soloist reports a pause between songs too.
    return running && idle_ms >= 1000 ? -1 : 0;
}
extern "C" bool spotifast_soloist_hold(bool running, int64_t started_ms) {
    // Phones were measured trying up to 7.1 s after playback started here.
    return running && started_ms < 8000;
}
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunguarded-availability-new"
extern "C" int spotifast_soloist_audio(uint32_t pid, int commands, int frames, void *context, Control control, Process process, Event event) {
    @autoreleasepool {
        if (!supported()) return static_cast<int>(kAudioHardwareUnsupportedOperationError);
        return run(pid, commands, frames, context, control, process, event);
    }
}
extern "C" void spotifast_soloist_capture(uint32_t pid, int commands, int frames) {
    @autoreleasepool {
        if (supported()) capture(pid, commands, frames);
    }
}
#pragma clang diagnostic pop
