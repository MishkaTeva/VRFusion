#pragma once

#include "consumer_recovery.h"
#include <cmath>
#include <cstdint>
#include <string_view>

namespace vrfusion_native::pressure {

// A lower, explicitly chosen CBR target. Zero is reserved for "not requested".
inline unsigned ParseTarget(std::wstring_view text) noexcept {
    if (text.empty() || text.size() > 3 || text.front() == L'0') return 0;
    unsigned value = 0;
    for (wchar_t c : text) {
        if (c < L'0' || c > L'9') return 0;
        value = value * 10 + static_cast<unsigned>(c - L'0');
    }
    return value >= 5 && value < 150 ? value : 0;
}

inline bool Allowed(int current, unsigned target, double fps) noexcept {
    return current > 5 && current <= 150 && target >= 5 && target < static_cast<unsigned>(current)
        && std::isfinite(fps) && fps >= 30 && fps <= 120;
}

// One completely written scene AU. Only time inside successful local send()
// calls contributes to writeUs. This is neither wire throughput nor a decoder ACK.
struct WriteSample {
    int64_t startUs = 0;
    int64_t endUs = 0;
    int64_t writeUs = 0;
};

class SendWindow {
    uint64_t epoch_ = 0, lastSeq_ = 0;
    int64_t start_ = 0, lastEnd_ = 0, blocked_ = 0;
    unsigned count_ = 0, slow_ = 0, pressured_ = 0;
public:
    // Conservative experimental thresholds: two consecutive full windows,
    // at least half the wall time writing and repeated frame-budget overruns.
    // A single large IDR, a slow encoder or a scheduler gap alone cannot qualify.
    bool Observe(uint64_t epoch, uint64_t seq, double fps, WriteSample sample) noexcept {
        if (!epoch || (epoch & 1) || !seq || !std::isfinite(fps) || fps < 30 || fps > 120 ||
            sample.startUs < 0 || sample.endUs < sample.startUs ||
            sample.endUs - sample.startUs >= 500000 || sample.writeUs < 0 ||
            sample.writeUs > sample.endUs - sample.startUs) {
            *this = {};
            return false;
        }
        if (epoch_ != epoch || sample.startUs - lastEnd_ > 250000) *this = {};
        if (seq <= lastSeq_ || sample.startUs < lastEnd_ || count_ >= 256) {
            *this = {};
            return false;
        }
        if (!epoch_) {
            epoch_ = epoch;
            start_ = sample.startUs;
        }
        lastSeq_ = seq;
        lastEnd_ = sample.endUs;
        blocked_ += sample.writeUs;
        ++count_;
        if (sample.writeUs * fps >= 1000000.0) ++slow_;
        const auto elapsed = lastEnd_ - start_;
        if (elapsed < 1000000) return false;
        const bool pressure = elapsed <= 1500000 && count_ >= 8 && slow_ >= 4 &&
                              slow_ * 4 >= count_ && blocked_ * 2 >= elapsed;
        pressured_ = pressure ? pressured_ + 1 : 0;
        start_ = lastEnd_;
        count_ = slow_ = 0;
        blocked_ = 0;
        return pressured_ == 2;
    }
};

} // namespace vrfusion_native::pressure
