#pragma once
#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <stdexcept>
#include <string_view>

namespace vrfusion_native::gop {

enum class Mode { Off, Baseline, Long };

inline Mode Parse(std::wstring_view value) {
    if (value == L"baseline") return Mode::Baseline;
    if (value == L"long") return Mode::Long;
    throw std::invalid_argument("GOP recovery requires baseline or long");
}

inline bool Allowed(Mode mode, int bitrate, double fps) noexcept {
    return (mode == Mode::Baseline || mode == Mode::Long) &&
           bitrate >= 5 && bitrate <= 150 && std::isfinite(fps) && fps >= 30 && fps <= 120;
}

// The bound is in pictures at the nominal rate, not a wall-clock guarantee.
inline unsigned Frames(Mode mode, double fps) {
    if (!std::isfinite(fps) || fps < 1 || fps > 120)
        throw std::invalid_argument("invalid GOP frame rate");
    if (mode == Mode::Long) return static_cast<unsigned>(fps);
    return (std::max)(1u, static_cast<unsigned>(std::lround(fps / 4)));
}

// Sliding window of complete local TCP writes in one scene. No inference
// about decoder state, presentation, or the time spent on the wire.
struct Report {
    uint64_t lastSeq = 0;
    size_t count = 0, encoderIdrs = 0, idleIdrs = 0, ages = 0;
    uint32_t p95Bytes = 0, p99Bytes = 0;
    int64_t p95AgeUs = -1, p99AgeUs = -1;
};

class Recovery {
    using Time = std::chrono::steady_clock::time_point;
    struct Sample {
        int64_t ageUs;
        uint32_t bytes;
        bool encoderIdr, idleIdr;
    };
    const uint64_t generation_;
    uint64_t epoch_ = 0, lastSeq_ = 0;
    Time completed_{};
    static constexpr size_t capacity = 600;
    std::array<Sample, capacity> samples_{};
    size_t count_ = 0, next_ = 0;
    bool dirty_ = false;

    // Nearest rank over the available observations, including small windows.
    static size_t Rank(size_t n, size_t percentile) noexcept {
        return (n * percentile + 99) / 100 - 1;
    }
public:
    explicit Recovery(uint64_t generation) : generation_(generation) {
        if (!generation) throw std::invalid_argument("missing GOP generation");
    }

    bool Bind(uint64_t generation, uint64_t epoch) noexcept {
        if (generation != generation_ || !epoch || epoch < epoch_) return false;
        if (epoch_ != epoch) {
            epoch_ = epoch;
            lastSeq_ = 0;
            count_ = next_ = 0;
            dirty_ = false;
        }
        return true;
    }

    // Evaluate at admission of a fresh source, never in the middle of an AU.
    // First frame and encoded discards remain the responsibility of EpochPolicy.
    bool Idle(Time admission) const noexcept {
        return lastSeq_ && (admission < completed_ ||
                            admission - completed_ >= std::chrono::milliseconds(500));
    }

    bool Complete(uint64_t generation, uint64_t epoch, uint64_t seq, Time done,
                  size_t bytes, int64_t ageUs, bool encoderIdr, bool idleIdr) noexcept {
        if (generation != generation_ || !epoch || epoch != epoch_ || (epoch & 1) ||
            seq <= lastSeq_ || bytes < 5 || bytes > 8u * 1024 * 1024 ||
            (lastSeq_ && done < completed_)) return false;
        samples_[next_] = {ageUs,static_cast<uint32_t>(bytes),encoderIdr,idleIdr};
        next_ = (next_ + 1) % capacity;
        if (count_ < capacity) ++count_;
        completed_ = done;
        lastSeq_ = seq;
        dirty_ = true;
        return true;
    }

    std::optional<Report> Take(uint64_t generation, uint64_t epoch) noexcept {
        if (!dirty_ || generation != generation_ || epoch != epoch_) return std::nullopt;
        Report out;
        out.lastSeq = lastSeq_;
        out.count = count_;
        std::array<uint32_t, capacity> sizes{};
        std::array<int64_t, capacity> ages{};
        for (size_t i = 0; i < count_; ++i) {
            const auto& s = samples_[i];
            sizes[i] = s.bytes;
            if (s.ageUs >= 0) ages[out.ages++] = s.ageUs;
            if (s.encoderIdr) ++out.encoderIdrs;
            if (s.idleIdr) ++out.idleIdrs;
        }
        std::sort(sizes.begin(), sizes.begin() + static_cast<std::ptrdiff_t>(count_));
        out.p95Bytes = sizes[Rank(count_,95)];
        out.p99Bytes = sizes[Rank(count_,99)];
        if (out.ages) {
            std::sort(ages.begin(), ages.begin() + static_cast<std::ptrdiff_t>(out.ages));
            out.p95AgeUs = ages[Rank(out.ages,95)];
            out.p99AgeUs = ages[Rank(out.ages,99)];
        }
        dirty_ = false;
        return out;
    }
};

} // namespace vrfusion_native::gop
