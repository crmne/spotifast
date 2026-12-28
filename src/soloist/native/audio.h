// The native adapters own the OS objects. Rust owns DSP and visualizer state.
// No callback retains its buffer. Only control() runs on audio callbacks;
// process() and event() run on the dedicated worker, never on the UI thread.
#pragma once
#include <cstddef>
#include <cstdint>
using Control = uint32_t (*)(void *); // bit 0: stop; bit 1: playing
using Process = void (*)(void *, float *, size_t, uint32_t);
using Event = void (*)(void *, uint32_t); // 1: routed, 2: reset, 3: failure
// Whether the Mac route should start (1), stop (-1) or stay as it is (0).
extern "C" int spotifast_soloist_step(bool running, bool wanted, int64_t idle_ms);
#ifdef __APPLE__
// The app's side, given the helper's stdin and stdout, and the helper's own.
// Whether the Mac app should hold AirPods this long after its output started.
extern "C" bool spotifast_soloist_hold(bool running, int64_t started_ms);
extern "C" int spotifast_soloist_audio(uint32_t, int commands, int frames, void *, Control, Process, Event);
extern "C" void spotifast_soloist_capture(uint32_t, int commands, int frames);
#else
extern "C" int spotifast_soloist_audio(uint32_t, void *, Control, Process, Event);
#endif
