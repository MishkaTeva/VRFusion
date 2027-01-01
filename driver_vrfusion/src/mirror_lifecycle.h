#pragma once
#include <openvr_driver.h>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <mutex>

// A counter change while native output is active isn't a raw mirror frame.
// Predicate stays false until CPU output is eligible or the worker stops.
inline bool MirrorFrameReady(bool nativeActive,uint64_t current,uint64_t consumed) {
    return !nativeActive && current!=consumed;
}

// A timed-wait failure may itself consume the entire requested wait. Never
// reuse the original duration when choosing a fallback sleep.
inline int64_t RemainingVsyncUs(std::chrono::steady_clock::time_point target,
                                std::chrono::steady_clock::time_point now) {
    return target>now ? std::chrono::duration_cast<std::chrono::microseconds>(target-now).count() : 0;
}

// Virtual scheduled VSync only, never a measured physical panel clock.
// Keep the scheduled anchor and frame counter coherent for concurrent OpenVR
// timing queries. A wait owns an observation, not a lock during native waits.
class VirtualVsyncTiming {
public:
    using Clock = std::chrono::steady_clock;
    struct Snapshot {
        int64_t anchorNs = 0;
        uint64_t counter = 0;
        uint64_t generation = 0;
        bool active = false;
    };

    void Activate(Clock::time_point anchor) {
        std::lock_guard<std::mutex> lock(mutex_);
        ++state_.generation;
        state_.anchorNs = std::chrono::duration_cast<std::chrono::nanoseconds>(
            anchor.time_since_epoch()).count();
        // Preserve the driver's historical counter across activation.
        state_.active = true;
    }
    void Deactivate() {
        std::lock_guard<std::mutex> lock(mutex_);
        ++state_.generation;
        state_.active = false;
    }
    Snapshot Read() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return state_;
    }
    bool Commit(const Snapshot& observed, Clock::time_point target) {
        const auto ns = std::chrono::duration_cast<std::chrono::nanoseconds>(
            target.time_since_epoch()).count();
        std::lock_guard<std::mutex> lock(mutex_);
        if (!observed.active || !state_.active ||
            observed.generation != state_.generation ||
            observed.counter != state_.counter ||
            observed.anchorNs != state_.anchorNs || ns <= state_.anchorNs) return false;
        state_.anchorNs = ns;
        ++state_.counter;
        return true;
    }
    static Clock::time_point Anchor(const Snapshot& state) {
        return Clock::time_point(std::chrono::nanoseconds(state.anchorNs));
    }
    static float PhaseSeconds(const Snapshot& state, Clock::time_point now) {
        // Preserve the nominal 120 Hz phase convention and future clamp.
        const float elapsed = std::chrono::duration<float>(now - Anchor(state)).count();
        const float framePeriod = 1.0f / 120.0f;
        return elapsed >= 0.0f ? fmodf(elapsed, framePeriod) : 0.0f;
    }
private:
    mutable std::mutex mutex_;
    Snapshot state_;
};

class PhoneFrameGate {
public:
    enum class Reason : unsigned { Device = 1, Runtime = 2, Presence = 4 };
    static constexpr uint64_t kInitialEpoch = 2;

    bool WouldChange(Reason reason,bool standby) const {
        const unsigned bit=static_cast<unsigned>(reason);
        const unsigned next=standby?(m_reasons|bit):(m_reasons&~bit);
        return (m_reasons!=0)!=(next!=0);
    }

    bool Set(Reason reason, bool standby) {
        const bool wasInStandby = m_reasons != 0;
        const unsigned bit = static_cast<unsigned>(reason);
        m_reasons = standby ? (m_reasons | bit) : (m_reasons & ~bit);
        if (wasInStandby == (m_reasons != 0)) return false;
        ++m_epoch;
        return true;
    }

    uint64_t Epoch() const { return m_epoch.load(); }

    static bool NeedsBlack(uint64_t epoch, uint64_t readyEpoch) {
        return (epoch & 1) != 0 || (epoch != kInitialEpoch && readyEpoch != epoch);
    }

    static bool IsHmdWakeEvent(const vr::VREvent_t &event, uint32_t deviceId) {
        return deviceId != vr::k_unTrackedDeviceIndexInvalid && event.trackedDeviceIndex == deviceId &&
            (event.eventType == vr::VREvent_LeaveStandbyMode || event.eventType == vr::VREvent_TrackedDeviceUserInteractionStarted);
    }

private:
    unsigned m_reasons = 0;
    std::atomic<uint64_t> m_epoch{kInitialEpoch};
};

struct PhoneFrameCursor {
    static int64_t CaptureAgeAtWrite(int64_t presentedUs, int64_t startedUs, uint64_t frameEpoch, uint64_t currentEpoch) {
        return presentedUs > 0 && presentedUs <= startedUs && frameEpoch == currentEpoch ? startedUs - presentedUs : -1;
    }

    // Mirror the native encoder's 100 ms local scene age limit. Only the
    // exact raw scene has a SteamVR Present timestamp; camera-only/black are
    // deliberately not mistaken for scene frames with missing timestamps.
    static constexpr int64_t kMaxSceneAgeUs=100000;
    enum class WriteAdmission {Stopped, Retired, StaleScene, Ready};
    static WriteAdmission AdmitWrite(bool running,bool nativeActive,uint64_t epoch,uint64_t currentEpoch,
            bool hasScene,int64_t presentedUs,int64_t startedUs) noexcept {
        if(!running)return WriteAdmission::Stopped;
        if(nativeActive||epoch!=currentEpoch)return WriteAdmission::Retired;
        if(hasScene){const auto age=CaptureAgeAtWrite(presentedUs,startedUs,epoch,currentEpoch);
            if(age<0||age>kMaxSceneAgeUs)return WriteAdmission::StaleScene;}
        return WriteAdmission::Ready;
    }

    using Clock = std::chrono::steady_clock;
    enum class Output { Wait, Frame, Black };
    uint64_t blackEpoch = 0, lastCounter = 0;
    Clock::time_point nextBlack{};

    Output Select(uint64_t epoch, uint64_t readyEpoch, uint64_t frameEpoch, uint64_t counter, Clock::time_point now) {
        if (PhoneFrameGate::NeedsBlack(epoch, readyEpoch)) {
            if (blackEpoch == epoch && now < nextBlack) return Output::Wait;
            blackEpoch = epoch;
            nextBlack = now + std::chrono::milliseconds(100);
            return Output::Black;
        }
        blackEpoch = 0;
        if (frameEpoch != epoch || lastCounter == counter) return Output::Wait;
        lastCounter = counter;
        return Output::Frame;
    }
};

// The proximity timer and the local wake fallback use recent physical motion,
// not per-packet quaternion jitter or its equivalent negative representation.
class PhoneStandbyActivity {
public:
    void Reset(uint64_t nowMs) {
        m_lastMovementMs = nowMs;
        m_hasPresence = true;
        ResetMotion();
    }

    void ClearPresence() { m_hasPresence = false; ResetMotion(); }
    void ResetMotion() { m_hasAnchor = false; }

    bool Observe(const vr::HmdQuaternion_t &q, double gyroSq, uint64_t nowMs, bool continuous) {
        if (!continuous || !m_hasAnchor || nowMs < m_anchorMs || nowMs - m_anchorMs > 200) {
            SetAnchor(q, nowMs);
            return false;
        }
        constexpr double kCosHalfDegree = 0.999961923; // 1 degree of actual rotation.
        const double dot = m_anchor.w*q.w + m_anchor.x*q.x + m_anchor.y*q.y + m_anchor.z*q.z;
        if (std::abs(dot) > kCosHalfDegree) return false;
        SetAnchor(q, nowMs);
        if (!(gyroSq >= 0.15 * 0.15)) return false;
        m_lastMovementMs = nowMs;
        m_hasPresence = true;
        return true;
    }

    bool PresentAt(uint64_t nowMs) const {
        return m_hasPresence && nowMs >= m_lastMovementMs && nowMs - m_lastMovementMs < 20000;
    }

private:
    void SetAnchor(const vr::HmdQuaternion_t &q, uint64_t nowMs) {
        m_anchor = q;
        m_anchorMs = nowMs;
        m_hasAnchor = true;
    }

    vr::HmdQuaternion_t m_anchor{1, 0, 0, 0};
    uint64_t m_anchorMs = 0, m_lastMovementMs = 0;
    bool m_hasAnchor = false, m_hasPresence = false;
};

// Only successful SteamVR scene writes count. A standby, camera-only frame,
// reconnect, or long pause starts a new window instead of reusing old FPS.
struct PhoneSceneRate {
    int64_t Observe(int64_t nowUs, uint64_t epoch, bool scene) {
        if (!scene || nowUs <= 0) {
            *this = {};
        } else if (epoch != epoch_ || startedUs_ == 0 || nowUs < startedUs_ || nowUs - startedUs_ > 2500000) {
            *this = {};
            epoch_ = epoch;
            startedUs_ = nowUs;
        } else {
            ++frames_;
            const int64_t elapsedUs = nowUs - startedUs_;
            if (elapsedUs >= 1000000) {
                last_ = frames_ * 1000000000LL / elapsedUs;
                frames_ = 0;
                startedUs_ = nowUs;
            }
        }
        return last_;
    }
private:
    uint64_t epoch_ = 0;
    int64_t startedUs_ = 0, frames_ = 0, last_ = -1;
};

// The use of a waitable timer and handle retirement must not overlap. The
// lock covers only the specific handle operation, never the pose state.
template<typename Handle> class SynchronizedHandle {
    std::mutex mutex_;
    Handle handle_{};
public:
    template<typename Create> void CreateIfEmpty(Create create) {
        std::lock_guard<std::mutex> lock(mutex_);
        if(!handle_)handle_=create();
    }
    template<typename Use> bool WithHandle(Use use) {
        std::lock_guard<std::mutex> lock(mutex_);
        return handle_ && use(handle_);
    }
    template<typename Close> void CloseHandleIfPresent(Close close) {
        std::lock_guard<std::mutex> lock(mutex_);
        if(handle_){close(handle_);handle_=Handle{};}
    }
};

// A failed capture worker can clear running while its std::thread remains
// joinable. Reap all previous workers before assigning any new thread.
class MirrorWorkerLifecycle {
    std::mutex mutex_;
public:
    enum class StartResult { AlreadyRunning, Started, Failed };
    template<typename Reap,typename Launch>
    StartResult Start(std::atomic<bool>& running,Reap reap,Launch launch) {
        std::lock_guard<std::mutex> lock(mutex_);
        if(running.load())return StartResult::AlreadyRunning;
        reap();
        running.store(true);
        try {launch();}
        catch(...) {reap();return StartResult::Failed;}
        return StartResult::Started;
    }
    template<typename Reap> void Stop(Reap reap) {
        std::lock_guard<std::mutex> lock(mutex_);
        reap();
    }
};
