#pragma once
#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>

namespace vrfusion_audio {

// Local playback-ONLY anti-pop / anti-click soft ramp (T1, VRFUSION_IDEAS.md).
//
// HARD PRIVACY INVARIANT:
//   Use EXCLUSIVELY for user-enabled LOCAL headset playback (or synthetic tests).
//   NEVER attach this helper to microphone uplink! When micIntent is revoked,
//   existing privacy barriers drop queued mic data immediately with zero tail.
//
// At 48 kHz:
//   - fade-out tail on underrun / stop / mute / reconnect: 96 stereo frames (2 ms)
//   - fade-in / rebase ramp on resume:                   144 stereo frames (3 ms)
// Uses half-cosine envelope, preserves fade-out progress across short callbacks
// (96x1 == 1x96), and tracks the actual last emitted sample separately from the
// immutable fade-out origin so interrupting a partial tail rebases smoothly
// without stepping back to the pre-tail sample.
class PlaybackSoftRamp {
public:
    static constexpr size_t kDefaultFadeOutFrames = 96;  // 2 ms @ 48 kHz
    static constexpr size_t kDefaultFadeInFrames = 144;  // 3 ms @ 48 kHz
    static constexpr double kPi = 3.14159265358979323846;

    explicit constexpr PlaybackSoftRamp(size_t fadeOutFrames = kDefaultFadeOutFrames,
                                        size_t fadeInFrames = kDefaultFadeInFrames) noexcept
        : fadeOutTotal_(fadeOutFrames),
          fadeInTotal_(fadeInFrames),
          fadeInActive_(fadeInFrames > 0) {}

    // Clears held tail state and arms fade-in from silence (0, 0) for the next packet.
    constexpr void Reset() noexcept {
        lastL_ = 0;
        lastR_ = 0;
        fadeOriginL_ = 0;
        fadeOriginR_ = 0;
        fadeFromL_ = 0;
        fadeFromR_ = 0;
        fadeInDone_ = 0;
        fadeInActive_ = (fadeInTotal_ > 0);
        fadeOutDone_ = 0;
        fadeOutActive_ = false;
        inGap_ = true;
    }

    // Processes an active interleaved stereo int16 PCM playback buffer in place.
    // If resuming from a complete gap, ramps from (0, 0) -> input over fadeInTotal_.
    // If interrupting a partial fade-out tail, rebases smoothly from the ACTUAL
    // last emitted tail sample (lastL_, lastR_) -> input over fadeInTotal_.
    void ProcessPlayback(int16_t* stereoPcm, size_t frames) noexcept {
        if (!stereoPcm || frames == 0) return;

        if (fadeOutActive_) {
            // Rebase seamlessly from the actual last emitted tail sample.
            fadeFromL_ = lastL_;
            fadeFromR_ = lastR_;
            fadeOutActive_ = false;
            fadeOutDone_ = 0;
            fadeInDone_ = 0;
            fadeInActive_ = (fadeInTotal_ > 0);
        }

        for (size_t i = 0; i < frames; ++i) {
            if (fadeInActive_) {
                const double t = static_cast<double>(fadeInDone_) / static_cast<double>(fadeInTotal_);
                const double gain = 0.5 * (1.0 - std::cos(kPi * t));
                stereoPcm[i * 2] = BlendSample(fadeFromL_, stereoPcm[i * 2], gain);
                stereoPcm[i * 2 + 1] = BlendSample(fadeFromR_, stereoPcm[i * 2 + 1], gain);
                ++fadeInDone_;
                if (fadeInDone_ >= fadeInTotal_) {
                    fadeInActive_ = false;
                    fadeFromL_ = 0;
                    fadeFromR_ = 0;
                }
            }
        }
        lastL_ = stereoPcm[(frames - 1) * 2];
        lastR_ = stereoPcm[(frames - 1) * 2 + 1];
        inGap_ = false;
    }

    // Emits the next slice of a decaying playback tail toward exact (0, 0) on underrun/gap,
    // fills any remaining frames in outStereo with silence, and arms fade-in once complete.
    // Preserves fadeOriginL_/R_ independently of lastL_/R_ so both short-chunk continuity
    // (96x1 == 1x96) and interrupted-tail rebasing remain exact.
    // Calling with outStereo == nullptr explicitly resets state and returns 0.
    // Calling with a non-null outStereo and maxFrames == 0 is a strict no-op (returns 0).
    size_t EmitFadeOutTail(int16_t* outStereo, size_t maxFrames) noexcept {
        if (!outStereo) {
            Reset();
            return 0;
        }
        if (maxFrames == 0) {
            return 0;
        }
        if (!fadeOutActive_ && !inGap_ && fadeOutTotal_ > 0 && (lastL_ != 0 || lastR_ != 0)) {
            fadeOriginL_ = lastL_;
            fadeOriginR_ = lastR_;
            fadeOutActive_ = true;
            fadeOutDone_ = 0;
        }
        size_t written = 0;
        if (fadeOutActive_) {
            const size_t remaining = fadeOutTotal_ - fadeOutDone_;
            const size_t n = (std::min)(maxFrames, remaining);
            for (size_t i = 0; i < n; ++i) {
                const size_t idx = fadeOutDone_ + i;
                // Strictly < 1.0 on frame 0 and exact 0.0 on frame fadeOutTotal_ - 1.
                const double t = static_cast<double>(idx + 1) / static_cast<double>(fadeOutTotal_);
                const double gain = 0.5 * (1.0 + std::cos(kPi * t));
                int16_t l = ScaleSample(fadeOriginL_, gain);
                int16_t r = ScaleSample(fadeOriginR_, gain);
                if (idx + 1 == fadeOutTotal_) {
                    l = 0;
                    r = 0;
                }
                outStereo[i * 2] = l;
                outStereo[i * 2 + 1] = r;
                lastL_ = l;
                lastR_ = r;
            }
            fadeOutDone_ += n;
            written = n;
            if (fadeOutDone_ >= fadeOutTotal_) {
                Reset();
            }
        } else {
            Reset();
        }
        for (size_t i = written; i < maxFrames; ++i) {
            outStereo[i * 2] = 0;
            outStereo[i * 2 + 1] = 0;
        }
        return written;
    }

    bool InGap() const noexcept { return inGap_; }
    bool FadeInPending() const noexcept { return fadeInActive_; }
    bool FadeOutInProgress() const noexcept { return fadeOutActive_; }
    int16_t LastLeft() const noexcept { return lastL_; }
    int16_t LastRight() const noexcept { return lastR_; }

private:
    static int16_t ClampSample(long long value) noexcept {
        if (value < INT16_MIN) return INT16_MIN;
        if (value > INT16_MAX) return INT16_MAX;
        return static_cast<int16_t>(value);
    }
    static int16_t ScaleSample(int16_t s, double gain) noexcept {
        return ClampSample(std::llround(static_cast<double>(s) * gain));
    }
    static int16_t BlendSample(int16_t from, int16_t to, double gain) noexcept {
        return ClampSample(std::llround(
            static_cast<double>(from) * (1.0 - gain) + static_cast<double>(to) * gain));
    }

    size_t fadeOutTotal_ = kDefaultFadeOutFrames;
    size_t fadeInTotal_ = kDefaultFadeInFrames;
    int16_t lastL_ = 0;
    int16_t lastR_ = 0;
    int16_t fadeOriginL_ = 0;
    int16_t fadeOriginR_ = 0;
    int16_t fadeFromL_ = 0;
    int16_t fadeFromR_ = 0;
    size_t fadeInDone_ = 0;
    bool fadeInActive_ = true;
    size_t fadeOutDone_ = 0;
    bool fadeOutActive_ = false;
    bool inGap_ = true;
};

} // namespace vrfusion_audio
