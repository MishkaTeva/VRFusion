#pragma once
#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>

namespace vrfusion_telemetry {

// Canonical frame correlation identity (A6 / D6 / O1 / Q6).
// Reuses existing VGS2 Slot/State fields WITHOUT changing shared memory ABI:
//   generation = State::generation (opaque random nonzero ID via BCryptGenRandom; NOT ordered!)
//   epoch      = Slot::epoch       (even = scene, odd = standby; monotonic within generation)
//   seq        = Slot::seq         (nonzero increasing within generation)
struct FrameKey {
    uint64_t generation = 0;
    uint64_t epoch = 0;
    uint64_t seq = 0;

    constexpr bool Valid() const noexcept {
        return generation != 0 && epoch != 0 && seq != 0;
    }

    constexpr bool operator==(const FrameKey& other) const noexcept {
        return generation == other.generation && epoch == other.epoch && seq == other.seq;
    }

    constexpr bool operator!=(const FrameKey& other) const noexcept {
        return !(*this == other);
    }
};

// Computes non-negative microsecond delta from two QPC ticks.
// Returns -1 on missing/zero/reversed timestamps or invalid frequency (never invents 0).
constexpr int64_t QpcDeltaUs(int64_t startQpc, int64_t endQpc, int64_t freqHz) noexcept {
    if (freqHz <= 0 || startQpc <= 0 || endQpc <= 0 || endQpc < startQpc) return -1;
    const uint64_t diff = static_cast<uint64_t>(endQpc - startQpc);
    const uint64_t freq = static_cast<uint64_t>(freqHz);
    const uint64_t wholeSeconds = diff / freq;
    const uint64_t remTicks = diff % freq;
    constexpr uint64_t kMaxSafeUs = static_cast<uint64_t>(INT64_MAX);
    if (wholeSeconds > kMaxSafeUs / 1000000ULL) return -1;
    const uint64_t remUs = (remTicks <= UINT64_MAX / 1000000ULL)
        ? (remTicks * 1000000ULL) / freq
        : static_cast<uint64_t>((static_cast<long double>(remTicks) * 1000000.0L) / static_cast<long double>(freq));
    const uint64_t total = wholeSeconds * 1000000ULL + remUs;
    if (total > kMaxSafeUs) return -1;
    return static_cast<int64_t>(total);
}

// Per-frame monotonic QPC stage timestamps on the PC side (no wall clock, no heap).
// Note: captureQpc is Slot::frameQpc (capture publication), NOT a proven rendered pose timestamp.
struct FrameTimings {
    int64_t qpcFreqHz = 0;
    int64_t captureQpc = 0;
    int64_t acquireQpc = 0;
    int64_t encodeDoneQpc = 0;
    int64_t sendDoneQpc = 0;

    constexpr int64_t SourceAgeUs() const noexcept {
        return QpcDeltaUs(captureQpc, acquireQpc, qpcFreqHz);
    }
    constexpr int64_t EncodeUs() const noexcept {
        return QpcDeltaUs(acquireQpc, encodeDoneQpc, qpcFreqHz);
    }
    constexpr int64_t SendUs() const noexcept {
        return QpcDeltaUs(encodeDoneQpc, sendDoneQpc, qpcFreqHz);
    }
    constexpr int64_t TotalPcUs() const noexcept {
        return QpcDeltaUs(captureQpc, sendDoneQpc, qpcFreqHz);
    }
};

struct StageSummary {
    size_t count = 0;
    int64_t p50Us = -1;
    int64_t p95Us = -1;
    int64_t maxUs = -1;
    uint64_t invalidDropped = 0;
};

// Fixed-capacity rolling window of non-negative microsecond durations.
// Invalid samples (< 0) are counted in invalidDropped and never pollute percentiles.
// Percentiles use deterministic lower-index order statistic: idx = ((size - 1) * p) / 100.
template <size_t Capacity = 128>
class StageWindow {
public:
    static_assert(Capacity >= 1, "StageWindow capacity must be >= 1");

    void Reset() noexcept {
        head_ = 0;
        size_ = 0;
        invalidDropped_ = 0;
    }

    bool PushUs(int64_t valueUs) noexcept {
        if (valueUs < 0) {
            ++invalidDropped_;
            return false;
        }
        samples_[head_] = valueUs;
        head_ = (head_ + 1) % Capacity;
        if (size_ < Capacity) ++size_;
        return true;
    }

    StageSummary Summary() const noexcept {
        StageSummary out{};
        out.count = size_;
        out.invalidDropped = invalidDropped_;
        if (size_ == 0) return out;
        std::array<int64_t, Capacity> sorted{};
        for (size_t i = 0; i < size_; ++i) sorted[i] = samples_[i];
        std::sort(sorted.begin(), sorted.begin() + static_cast<std::ptrdiff_t>(size_));
        const size_t p50Idx = ((size_ - 1) * 50) / 100;
        const size_t p95Idx = ((size_ - 1) * 95) / 100;
        out.p50Us = sorted[p50Idx];
        out.p95Us = sorted[p95Idx];
        out.maxUs = sorted[size_ - 1];
        return out;
    }

private:
    std::array<int64_t, Capacity> samples_{};
    size_t head_ = 0;
    size_t size_ = 0;
    uint64_t invalidDropped_ = 0;
};

enum class AcceptStatus : uint8_t {
    Accepted = 0,
    InvalidKey = 1,
    GenerationMismatch = 2,
    StaleEpoch = 3,
    DuplicateOrOldSeq = 4,
    InvalidTimestamp = 5,
};

// Monotonic frame correlator bound explicitly to one authoritative random generation ID.
// Because State::generation is created via BCryptGenRandom, NO numeric ordering is assumed:
// only exact match to the bound generation is accepted. Changing owner requires BindGeneration().
// Failed Observe() calls never mutate windows or lastKey_ (only increment rejected_).
class FrameCorrelator {
public:
    void Reset() noexcept {
        activeGeneration_ = 0;
        lastKey_ = {};
        hasKey_ = false;
        accepted_ = 0;
        rejected_ = 0;
        sourceAge_.Reset();
        encode_.Reset();
        send_.Reset();
        totalPc_.Reset();
    }

    // Authoritative owner/consumer handshake binding. Rejects 0 and leaves state untouched.
    // On valid nonzero generation, starts a clean empty timing window until the first valid frame.
    bool BindGeneration(uint64_t generation) noexcept {
        if (generation == 0) return false;
        Reset();
        activeGeneration_ = generation;
        return true;
    }

    AcceptStatus Observe(const FrameKey& key, const FrameTimings& timing) noexcept {
        if (!key.Valid()) {
            ++rejected_;
            return AcceptStatus::InvalidKey;
        }
        if (activeGeneration_ == 0 || key.generation != activeGeneration_) {
            ++rejected_;
            return AcceptStatus::GenerationMismatch;
        }
        if (hasKey_) {
            if (key.epoch < lastKey_.epoch) {
                ++rejected_;
                return AcceptStatus::StaleEpoch;
            }
            if (key.seq <= lastKey_.seq) {
                ++rejected_;
                return AcceptStatus::DuplicateOrOldSeq;
            }
        }

        const int64_t srcUs = timing.SourceAgeUs();
        const int64_t encUs = timing.EncodeUs();
        const int64_t sndUs = timing.SendUs();
        const int64_t totUs = timing.TotalPcUs();
        if (srcUs < 0 || encUs < 0 || sndUs < 0 || totUs < 0) {
            ++rejected_;
            return AcceptStatus::InvalidTimestamp;
        }

        lastKey_ = key;
        hasKey_ = true;
        ++accepted_;
        sourceAge_.PushUs(srcUs);
        encode_.PushUs(encUs);
        send_.PushUs(sndUs);
        totalPc_.PushUs(totUs);
        return AcceptStatus::Accepted;
    }

    uint64_t ActiveGeneration() const noexcept { return activeGeneration_; }
    bool HasKey() const noexcept { return hasKey_; }
    const FrameKey& LastKey() const noexcept { return lastKey_; }
    uint64_t Accepted() const noexcept { return accepted_; }
    uint64_t Rejected() const noexcept { return rejected_; }
    StageSummary SourceAge() const noexcept { return sourceAge_.Summary(); }
    StageSummary Encode() const noexcept { return encode_.Summary(); }
    StageSummary Send() const noexcept { return send_.Summary(); }
    StageSummary TotalPc() const noexcept { return totalPc_.Summary(); }

private:
    uint64_t activeGeneration_ = 0;
    FrameKey lastKey_{};
    bool hasKey_ = false;
    uint64_t accepted_ = 0;
    uint64_t rejected_ = 0;
    StageWindow<> sourceAge_{};
    StageWindow<> encode_{};
    StageWindow<> send_{};
    StageWindow<> totalPc_{};
};

// Fresh scene-only interval; cumulative FrameCorrelator remains unchanged.
// Bind is authoritative; interval reset does not reset sequence ownership.
class SceneStageWindow {
public:
    bool Bind(uint64_t generation,uint64_t epoch) noexcept {
        if(!generation||!epoch)return false;
        generation_=generation;epoch_=epoch;lastSeq_=0;
        return interval_.BindGeneration(generation);
    }
    bool SetEpoch(uint64_t epoch) noexcept {
        if(!generation_||epoch<=epoch_)return false;
        epoch_=epoch;interval_.BindGeneration(generation_);return true;
    }
    bool Observe(const FrameKey& key,const FrameTimings& timing) noexcept {
        if(!generation_||key.generation!=generation_||key.epoch!=epoch_||(epoch_&1)||key.seq<=lastSeq_)return false;
        if(interval_.Observe(key,timing)!=AcceptStatus::Accepted)return false;
        lastSeq_=key.seq;return true;
    }
    struct Report {uint64_t generation=0,epoch=0,seq=0;size_t count=0;int64_t src=-1,enc=-1,snd=-1,total=-1;};
    Report Drain() noexcept {
        const auto src=interval_.SourceAge();const auto enc=interval_.Encode();
        const auto snd=interval_.Send();const auto total=interval_.TotalPc();
        const Report report{generation_,epoch_,lastSeq_,src.count,src.p95Us,enc.p95Us,snd.p95Us,total.p95Us};
        if(generation_)interval_.BindGeneration(generation_);
        return report;
    }
private:
    uint64_t generation_=0,epoch_=0,lastSeq_=0;
    FrameCorrelator interval_{};
};

} // namespace vrfusion_telemetry
