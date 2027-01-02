#pragma once

#include "pressure_bitrate.h"
#include "stream_policy.h"
#include <nvEncodeAPI.h>
#include <stdexcept>

namespace vrfusion_native::pressure {

// Probe the actual initialized encoder and codec. Unknown support keeps
// the original encoder running; no attempt is made to switch RC modes.
inline bool Supported(const NV_ENCODE_API_FUNCTION_LIST& api, void* encoder, GUID codec) {
    if (!encoder || !api.nvEncGetEncodeCaps || !api.nvEncReconfigureEncoder) return false;
    NV_ENC_CAPS_PARAM caps{};
    caps.version = NV_ENC_CAPS_PARAM_VER;
    caps.capsToQuery = NV_ENC_CAPS_SUPPORT_DYN_BITRATE_CHANGE;
    int value = 0;
    return api.nvEncGetEncodeCaps(encoder, codec, &caps, &value) == NV_ENC_SUCCESS && value == 1;
}

class Transition {
    // The encoder was initialized before claim, so bind the scene epoch
    // only when the evidence is complete. Never inherit it across standby.
    const StreamProfile source_;
    const unsigned target_;
    void* const encoder_;
    const uint32_t producer_, consumer_;
    NV_ENC_INITIALIZE_PARAMS init_;
    NV_ENC_CONFIG config_;
    SendWindow window_;
    uint64_t epoch_ = 0, beforeSeq_ = 0;
    enum class Phase { Observing, Attempted, PendingIdr, LocalSent };
    Phase phase_ = Phase::Observing;
public:
    Transition(const NV_ENC_INITIALIZE_PARAMS& init, const StreamProfile& source,
               unsigned target, void* encoder, uint32_t producer, uint32_t consumer)
        : source_(source), target_(target), encoder_(encoder), producer_(producer),
          consumer_(consumer), init_(init), config_{} {
        const bool avc = source.codec == VideoCodecKind::H264;
        if (!encoder || !producer || !consumer || !source.generation || !source.adapterLuid ||
            (!avc && source.codec != VideoCodecKind::Hevc) || source.hdr != HdrModeKind::Off ||
            source.width != 2160 || source.height != 1080 ||
            !Allowed(static_cast<int>(source.bitrateMbps), target, source.fps) ||
            !init.encodeConfig || init.encodeGUID != (avc ? NV_ENC_CODEC_H264_GUID : NV_ENC_CODEC_HEVC_GUID) ||
            init.encodeWidth != source.width || init.encodeHeight != source.height ||
            init.frameRateDen != 1000 || init.frameRateNum != static_cast<uint32_t>(std::lround(source.fps * 1000)))
            throw std::invalid_argument("pressure bitrate source mismatch");
        config_ = *init.encodeConfig;
        init_.encodeConfig = nullptr; // never retain the initEncoder stack pointer
        if (config_.profileGUID != (avc ? NV_ENC_H264_PROFILE_HIGH_GUID : NV_ENC_HEVC_PROFILE_MAIN_GUID) ||
            config_.frameIntervalP != 1 || config_.rcParams.enableLookahead ||
            config_.rcParams.rateControlMode != NV_ENC_PARAMS_RC_CBR ||
            config_.rcParams.averageBitRate != source.bitrateMbps * 1000000u)
            throw std::invalid_argument("pressure bitrate incompatible encoder");
    }

    bool Pending() const noexcept { return phase_ == Phase::PendingIdr; }
    bool Observing() const noexcept { return phase_ == Phase::Observing; }
    unsigned Target() const noexcept { return target_; }
    uint64_t Epoch() const noexcept { return epoch_; }
    bool Matches(const StreamProfile& active, void* encoder, uint32_t producer, uint32_t consumer) const noexcept {
        return encoder == encoder_ && producer == producer_ && consumer == consumer_ &&
               active.generation == source_.generation && active.adapterLuid == source_.adapterLuid &&
               active.codec == source_.codec && active.hdr == source_.hdr && active.fps == source_.fps &&
               active.width == source_.width && active.height == source_.height &&
               active.bitrateMbps == source_.bitrateMbps && active.epoch && !(active.epoch & 1) &&
               (!epoch_ || epoch_ == active.epoch);
    }

    bool Trigger(uint64_t epoch, uint64_t seq, WriteSample sample) noexcept {
        if (!Observing() || !window_.Observe(epoch, seq, source_.fps, sample)) return false;
        epoch_ = epoch;
        beforeSeq_ = seq;
        return true;
    }

    // The caller guards the exact active claim and idle surfaces on both
    // sides. A failed driver call may have changed state: never retry or
    // advertise a successful rollback on this encoder.
    void Apply(PNVENCRECONFIGUREENCODER reconfigure) {
        if (!Observing() || !epoch_ || !reconfigure)
            throw std::runtime_error("pressure bitrate not armed");
        auto current = source_;
        current.epoch = epoch_;
        auto next = current;
        next.bitrateMbps = target_;
        const auto plan = PlanConsumerRecovery(current, next, true, true, false);
        if (plan.action != RecoveryAction::HotBitrateReconfigure || !plan.requireForcedIdr)
            throw std::runtime_error("pressure bitrate requires a different session");
        auto candidate = config_;
        auto& rc = candidate.rcParams;
        rc.averageBitRate = rc.maxBitRate = target_ * 1000000u;
        rc.vbvBufferSize = rc.vbvInitialDelay = VbvBits(rc.averageBitRate, current.fps);
        NV_ENC_RECONFIGURE_PARAMS change{};
        change.version = NV_ENC_RECONFIGURE_PARAMS_VER;
        change.reInitEncodeParams = init_;
        change.reInitEncodeParams.encodeConfig = &candidate;
        change.resetEncoder = 1;
        change.forceIDR = 1;
        phase_ = Phase::Attempted;
        if (reconfigure(encoder_, &change) != NV_ENC_SUCCESS)
            throw std::runtime_error("pressure bitrate NVENC state uncertain; restart consumer");
        phase_ = Phase::PendingIdr;
    }

    // Called only after the normal AU validator and whole TCP write succeeded.
    void Confirm(uint64_t epoch, uint64_t seq, bool forcedIdr) {
        if (!Pending() || epoch != epoch_ || seq <= beforeSeq_ || !forcedIdr)
            throw std::runtime_error("pressure bitrate missing current IDR; restart consumer");
        phase_ = Phase::LocalSent;
    }
};

} // namespace vrfusion_native::pressure
