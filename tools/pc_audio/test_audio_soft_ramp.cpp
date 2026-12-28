#include <cassert>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <iostream>
#include <vector>
#include "audio_soft_ramp.h"

namespace {
constexpr double kSampleRate = 48000.0;
constexpr double kTwoPi = 6.28318530717958647692;

std::vector<int16_t> makeSineStereo(size_t frames, double freqHz, double amp, double startPhase = 0.0) {
    std::vector<int16_t> buf(frames * 2);
    for (size_t i = 0; i < frames; ++i) {
        const double p = startPhase + kTwoPi * freqHz * static_cast<double>(i) / kSampleRate;
        const int16_t v = static_cast<int16_t>(std::llround(amp * std::sin(p)));
        buf[i * 2] = v;
        buf[i * 2 + 1] = static_cast<int16_t>(-v);
    }
    return buf;
}

int maxStep(const std::vector<int16_t>& pcm, size_t startFrame, size_t endFrame) {
    int best = 0;
    for (size_t i = startFrame + 1; i < endFrame; ++i) {
        const int dl = std::abs(static_cast<int>(pcm[i * 2]) - static_cast<int>(pcm[(i - 1) * 2]));
        const int dr = std::abs(static_cast<int>(pcm[i * 2 + 1]) - static_cast<int>(pcm[(i - 1) * 2 + 1]));
        if (dl > best) best = dl;
        if (dr > best) best = dr;
    }
    return best;
}
} // namespace

int main() {
    using vrfusion_audio::PlaybackSoftRamp;

    // 1. Negative baseline vs soft-ramp on 1 kHz sine cut right at peak (+24000 / -24000).
    // Note: mathematical step reduction on synthetic waveform, not a live psychoacoustic proof.
    const size_t cutFrames = 13;
    auto rawPre = makeSineStereo(cutFrames, 1000.0, 24000.0);
    auto rawResume = makeSineStereo(240, 1000.0, 24000.0, kTwoPi * 0.25);

    std::vector<int16_t> hardStream = rawPre;
    hardStream.insert(hardStream.end(), 96 * 2, 0);
    hardStream.insert(hardStream.end(), rawResume.begin(), rawResume.end());
    const int hardMaxStep = maxStep(hardStream, cutFrames - 1, hardStream.size() / 2);
    assert(hardMaxStep == 24000);

    PlaybackSoftRamp ramp;
    auto pre = rawPre;
    ramp.ProcessPlayback(pre.data(), cutFrames);
    assert(pre[0] == 0 && pre[1] == 0);

    std::vector<int16_t> tail(120 * 2, 12345);
    const size_t tapered = ramp.EmitFadeOutTail(tail.data(), 120);
    assert(tapered == PlaybackSoftRamp::kDefaultFadeOutFrames);
    assert(ramp.InGap() && ramp.FadeInPending() && !ramp.FadeOutInProgress());
    for (size_t i = tapered - 1; i < 120; ++i) {
        assert(tail[i * 2] == 0 && tail[i * 2 + 1] == 0);
    }

    // Split resume (48 + 48 + 48 + 96 = 240 frames) clears FadeInPending exactly on frame 144.
    auto resume = rawResume;
    ramp.ProcessPlayback(resume.data(), 48);
    assert(resume[0] == 0 && resume[1] == 0);
    assert(ramp.FadeInPending());
    ramp.ProcessPlayback(resume.data() + 48 * 2, 48);
    ramp.ProcessPlayback(resume.data() + 96 * 2, 48);
    assert(!ramp.FadeInPending());
    ramp.ProcessPlayback(resume.data() + 144 * 2, 96);

    std::vector<int16_t> softStream = pre;
    softStream.insert(softStream.end(), tail.begin(), tail.end());
    softStream.insert(softStream.end(), resume.begin(), resume.end());
    const int softMaxStep = maxStep(softStream, 0, softStream.size() / 2);
    assert(softMaxStep < 4000);

    // 2. Codex 115: zero-length constructors initialize FadeInPending accurately BEFORE Reset().
    PlaybackSoftRamp noFadeIn(96, 0);
    assert(!noFadeIn.FadeInPending());
    noFadeIn.Reset();
    assert(!noFadeIn.FadeInPending());

    PlaybackSoftRamp noFadeOut(0, 144);
    assert(noFadeOut.FadeInPending());
    std::vector<int16_t> dc(160 * 2, 24000);
    noFadeOut.ProcessPlayback(dc.data(), 160);
    std::vector<int16_t> zeroTail(16 * 2, 999);
    assert(noFadeOut.EmitFadeOutTail(zeroTail.data(), 16) == 0);
    for (int16_t s : zeroTail) assert(s == 0);

    // 3. Codex 115: 96 x 1-frame fade-out calls match 1 x 96-frame tail byte-for-byte!
    PlaybackSoftRamp whole, stepped;
    std::vector<int16_t> dcWhole(160 * 2, 24000);
    std::vector<int16_t> dcStepped(160 * 2, 24000);
    whole.ProcessPlayback(dcWhole.data(), 160);
    stepped.ProcessPlayback(dcStepped.data(), 160);

    std::vector<int16_t> wholeTail(96 * 2, 1);
    assert(whole.EmitFadeOutTail(wholeTail.data(), 96) == 96);
    std::vector<int16_t> steppedTail(96 * 2, 1);
    for (size_t i = 0; i < 96; ++i) {
        assert(stepped.EmitFadeOutTail(steppedTail.data() + i * 2, 1) == 1);
        if (i < 95) assert(stepped.FadeOutInProgress());
    }
    assert(!stepped.FadeOutInProgress() && stepped.InGap() && stepped.FadeInPending());
    assert(wholeTail == steppedTail);
    // Repeated call in gap emits pure silence.
    std::vector<int16_t> afterGap(16 * 2, 777);
    assert(stepped.EmitFadeOutTail(afterGap.data(), 16) == 0);
    for (int16_t s : afterGap) assert(s == 0);

    // 4. Codex 115: 144 x 1-frame fade-in matches 1 x 144-frame fade-in byte-for-byte!
    PlaybackSoftRamp inWhole, inStepped;
    std::vector<int16_t> fiWhole(144 * 2, 20000);
    std::vector<int16_t> fiStepped(144 * 2, 20000);
    inWhole.ProcessPlayback(fiWhole.data(), 144);
    for (size_t i = 0; i < 144; ++i) {
        inStepped.ProcessPlayback(fiStepped.data() + i * 2, 1);
    }
    assert(!inWhole.FadeInPending() && !inStepped.FadeInPending());
    assert(fiWhole == fiStepped);

    // 5. INT16_MIN / INT16_MAX saturation safety and null/zero guards.
    PlaybackSoftRamp r2;
    std::vector<int16_t> extremes(160 * 2);
    for (size_t i = 0; i < 160; ++i) {
        extremes[i * 2] = INT16_MIN;
        extremes[i * 2 + 1] = INT16_MAX;
    }
    r2.ProcessPlayback(nullptr, 10);
    r2.ProcessPlayback(extremes.data(), 0);
    r2.ProcessPlayback(extremes.data(), 160);
    assert(extremes[0] == 0 && extremes[1] == 0);
    assert(extremes[159 * 2] == INT16_MIN && extremes[159 * 2 + 1] == INT16_MAX);
    std::vector<int16_t> extTail(96 * 2, 1);
    assert(r2.EmitFadeOutTail(extTail.data(), 96) == 96);
    assert(extTail[95 * 2] == 0 && extTail[95 * 2 + 1] == 0);
    assert(r2.EmitFadeOutTail(nullptr, 10) == 0);
    assert(r2.InGap() && r2.FadeInPending() && r2.LastLeft() == 0 && r2.LastRight() == 0);

    // 6. GPT 120 repro: partial fade-out (+24000 -> 48/96 -> +12000) interrupted by fresh -24000.
    // Must update LastLeft() to the actual emitted sample (+12000), re-arm fade-in, and rebase
    // smoothly from +12000 -> -24000 without any 36000 LSB step!
    PlaybackSoftRamp interrupted;
    std::vector<int16_t> posDc(160 * 2, 24000);
    interrupted.ProcessPlayback(posDc.data(), 160);
    assert(!interrupted.FadeInPending() && interrupted.LastLeft() == 24000);
    std::vector<int16_t> halfTail(48 * 2, 0);
    assert(interrupted.EmitFadeOutTail(halfTail.data(), 48) == 48);
    assert(interrupted.FadeOutInProgress());
    const int16_t emittedTailEnd = halfTail[47 * 2];
    assert(interrupted.LastLeft() == emittedTailEnd && interrupted.LastRight() == emittedTailEnd);
    assert(emittedTailEnd < 13000 && emittedTailEnd > 11000); // ~12000 at half cosine
    std::vector<int16_t> negResume(160 * 2, -24000);
    interrupted.ProcessPlayback(negResume.data(), 1);
    assert(interrupted.FadeInPending() && !interrupted.FadeOutInProgress());
    // Frame 0 starts EXACTLY at emittedTailEnd (0 LSB jump from the partial tail!).
    assert(negResume[0] == emittedTailEnd && negResume[1] == emittedTailEnd);
    interrupted.ProcessPlayback(negResume.data() + 2, 159);
    assert(!interrupted.FadeInPending());
    assert(negResume[159 * 2] == -24000 && negResume[159 * 2 + 1] == -24000);
    std::vector<int16_t> joined = halfTail;
    joined.insert(joined.end(), negResume.begin(), negResume.end());
    const int interruptedMaxStep = maxStep(joined, 0, joined.size() / 2);
    assert(interruptedMaxStep < 1000); // vs old 36000 LSB jump!

    // 7. GPT 124 edge: valid buffer with maxFrames == 0 is a strict no-op (does NOT reset +32758).
    PlaybackSoftRamp zeroLen;
    std::vector<int16_t> loud(160 * 2, 32758);
    zeroLen.ProcessPlayback(loud.data(), 160);
    assert(zeroLen.LastLeft() == 32758 && !zeroLen.InGap() && !zeroLen.FadeInPending());
    int16_t dummy[2] = {111, -111};
    assert(zeroLen.EmitFadeOutTail(dummy, 0) == 0);
    assert(dummy[0] == 111 && dummy[1] == -111);
    assert(zeroLen.LastLeft() == 32758 && zeroLen.LastRight() == 32758);
    assert(!zeroLen.InGap() && !zeroLen.FadeInPending() && !zeroLen.FadeOutInProgress());
    std::vector<int16_t> cont(4 * 2, 32758);
    zeroLen.ProcessPlayback(cont.data(), 4);
    assert(cont[0] == 32758 && cont[1] == 32758); // zero jump to 0!
    // Null buffer still explicitly resets state.
    assert(zeroLen.EmitFadeOutTail(nullptr, 0) == 0);
    assert(zeroLen.InGap() && zeroLen.FadeInPending() && zeroLen.LastLeft() == 0 && zeroLen.LastRight() == 0);

    // Mid-tail zero-length call preserves exact remaining fade-out progress.
    PlaybackSoftRamp partialZero;
    std::vector<int16_t> dcZ(160 * 2, 24000);
    partialZero.ProcessPlayback(dcZ.data(), 160);
    std::vector<int16_t> tailZ(96 * 2, 0);
    assert(partialZero.EmitFadeOutTail(tailZ.data(), 48) == 48);
    const int16_t savedL = partialZero.LastLeft();
    assert(partialZero.EmitFadeOutTail(dummy, 0) == 0);
    assert(partialZero.FadeOutInProgress() && partialZero.LastLeft() == savedL);
    assert(partialZero.EmitFadeOutTail(tailZ.data() + 48 * 2, 48) == 48);
    assert(tailZ == wholeTail);

    std::cout << "AUDIO_SOFT_RAMP_PASS hard_step=" << hardMaxStep
              << " soft_step=" << softMaxStep
              << " interrupted_step=" << interruptedMaxStep << "\n";
    return 0;
}
