// The native adapters own the OS objects. Rust owns DSP and visualizer state.
// No callback retains its buffer. Only control() runs on audio callbacks;
// process() and event() run on the dedicated worker, never on the UI thread.
#pragma once
#include <cstddef>
#include <cstdint>
using Control = uint32_t (*)(void *); // bit 0: stop; bit 1: playing; rest: output choice
using Process = void (*)(void *, float *, size_t, uint32_t);
using Event = void (*)(void *, uint32_t); // 1: routed, 2: reset, 3: failure, 4: chosen output gone, 5: it is back
#ifdef __APPLE__
// Writes the chosen device's UID, empty for the system's default output. The
// upper bits of Control change whenever this does.
using Chosen = void (*)(void *, char *, size_t);
extern "C" int spotifast_soloist_audio(uint32_t, void *, Control, Process, Event, Chosen);
// How far the route puts the sound behind Soloist's own.
extern "C" uint32_t spotifast_soloist_delay_ms();
// Whether this macOS can capture a process, which moving its sound needs.
extern "C" bool spotifast_output_can_be_chosen();
#else
extern "C" int spotifast_soloist_audio(uint32_t, void *, Control, Process, Event);
#endif
