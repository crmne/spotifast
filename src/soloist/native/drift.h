// Keeps two devices' clocks together. Soloist is captured at the pace of the
// output it believes it plays on and heard at the pace of the chosen one, and
// no two run exactly alike: tens of parts per million empty or fill any buffer
// between them within minutes. This plays up to 0.1% slow or fast, under two
// cents of pitch, to hold the buffer at its cushion.
#pragma once
#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <vector>
class Drift {
    static constexpr int taps = 32, phases = 512;
    // Windowed sinc, one row per phase and one more to interpolate towards.
    std::vector<float> table = std::vector<float>((phases + 1) * taps);
    std::vector<float> held = std::vector<float>(2 * taps);
    double position = 0, level = 0, rate = 44100;
    bool settled = false;
public:
    // The slack a level may wander in before it is corrected: the devices'
    // block sizes move it by a few milliseconds all the time. Within it the
    // samples pass through untouched.
    static constexpr double slack = 0.008, limit = 0.001;
    Drift() {
        const double pi = std::acos(-1.0);
        for (int phase = 0; phase <= phases; ++phase)
            for (int tap = 0; tap < taps; ++tap) {
                const double x = tap - (taps / 2 - 1) - static_cast<double>(phase) / phases;
                const double window = 0.42 + 0.5 * std::cos(2 * pi * x / taps) + 0.08 * std::cos(4 * pi * x / taps);
                const double value = std::abs(x) < 1e-9 ? 1 : std::sin(pi * x) / (pi * x) * window;
                table[phase * taps + tap] = static_cast<float>(phase % phases ? value : std::abs(x) < 1e-9);
            }
    }
    static size_t cushion(double sampleRate) { return static_cast<size_t>(sampleRate * 0.08); }
    void reset(double sampleRate) {
        rate = sampleRate; position = 0; settled = false;
        held.assign(2 * taps, 0.f);
    }
    // The buffer is refilling: its level says nothing about the clocks.
    void unsettle() { settled = false; }
    // How many input frames to take for each output frame, from the frames
    // waiting in the buffer after `added` more came.
    double step(size_t waiting, size_t added) {
        const double wanted = static_cast<double>(cushion(rate));
        if (!settled) { settled = true; level = wanted; }
        // Averaged over about two seconds.
        level += (static_cast<double>(waiting) - level) * std::min(1.0, added / (2 * rate));
        const double off = (level - wanted) / rate;
        const double over = off > slack ? off - slack : off < -slack ? off + slack : 0;
        return 1 + std::clamp(over / 10, -limit, limit);
    }
    // Appends the stereo frames of `data`, played `step` times as fast.
    void process(const float *data, size_t frames, double step, std::vector<float> &out) {
        held.insert(held.end(), data, data + 2 * frames);
        const size_t have = held.size() / 2;
        out.clear();
        while (static_cast<size_t>(position) + taps <= have) {
            const size_t first = static_cast<size_t>(position);
            const double exact = (position - first) * phases;
            const int phase = static_cast<int>(exact);
            const float blend = static_cast<float>(exact - phase);
            const float *a = &table[phase * taps], *b = a + taps, *in = &held[2 * first];
            float left = 0, right = 0;
            for (int tap = 0; tap < taps; ++tap) {
                const float weight = a[tap] + (b[tap] - a[tap]) * blend;
                left += in[2 * tap] * weight; right += in[2 * tap + 1] * weight;
            }
            out.push_back(left); out.push_back(right);
            position += step;
        }
        const size_t used = std::min(static_cast<size_t>(position), have);
        held.erase(held.begin(), held.begin() + 2 * used);
        position -= used;
    }
};
