#pragma once
#include <cstdint>

namespace vrfusion {

// L2: Best-effort Windows thread scheduling policy (MMCSS / EcoQoS).
//
// Standalone pure C++17 header: zero heap, zero Win32/AVRT deps.
// Hard guardrails:
//   - Default OFF (opt-in only).
//   - Never touches vrserver host threads, never sets CPU affinity,
//     never requests REALTIME_PRIORITY_CLASS.
//   - Fail-soft: OS denials fall back to unchanged normal scheduling with
//     cooldown so retry loops never hammer AvSetMmThreadCharacteristicsW.

enum class WorkerThreadRole : uint8_t {
    KinectSkeleton = 0,
    AudioTransport,
    VideoEncode,
    PreviewOrTelemetry,
    VrServerHost // Explicitly forbidden to mutate.
};

enum class EcoQosAction : uint8_t {
    Unchanged = 0,
    DisableThrottling,
    EnableThrottling
};

enum class ThreadPriorityFallback : uint8_t {
    Normal = 0,
    AboveNormal,
    BelowNormal
};

enum class ThreadScheduleOutcome : uint8_t {
    Unchanged = 0,
    Applied,
    FallbackApplied,
    DeniedForbiddenRole,
    CooldownActive,
    OsErrorFallback
};

struct ThreadScheduleConfig {
    bool optIn = false;
    bool allowVideoEncodeMmcss = false;
    bool allowEcoQosBackground = false;
};

struct ThreadSchedulePlan {
    const char* mmcssTask = nullptr; // nullptr means do not register with MMCSS.
    EcoQosAction ecoQos = EcoQosAction::Unchanged;
    ThreadPriorityFallback fallbackPriority = ThreadPriorityFallback::Normal;
    bool allowed = false;
    bool forbiddenRole = false;
};

inline ThreadSchedulePlan PlanThreadScheduling(WorkerThreadRole role, const ThreadScheduleConfig& cfg) noexcept {
    ThreadSchedulePlan plan{};
    if (role == WorkerThreadRole::VrServerHost) {
        plan.forbiddenRole = true;
        return plan;
    }
    if (!cfg.optIn) {
        return plan;
    }
    plan.allowed = true;
    switch (role) {
    case WorkerThreadRole::KinectSkeleton:
        plan.mmcssTask = "Games";
        plan.ecoQos = EcoQosAction::DisableThrottling;
        plan.fallbackPriority = ThreadPriorityFallback::AboveNormal;
        break;
    case WorkerThreadRole::AudioTransport:
        plan.mmcssTask = "Pro Audio";
        plan.ecoQos = EcoQosAction::DisableThrottling;
        plan.fallbackPriority = ThreadPriorityFallback::AboveNormal;
        break;
    case WorkerThreadRole::VideoEncode:
        plan.mmcssTask = cfg.allowVideoEncodeMmcss ? "Games" : nullptr;
        plan.ecoQos = EcoQosAction::DisableThrottling;
        plan.fallbackPriority = ThreadPriorityFallback::Normal;
        break;
    case WorkerThreadRole::PreviewOrTelemetry:
        plan.mmcssTask = nullptr;
        plan.ecoQos = cfg.allowEcoQosBackground ? EcoQosAction::EnableThrottling : EcoQosAction::Unchanged;
        plan.fallbackPriority = cfg.allowEcoQosBackground
            ? ThreadPriorityFallback::BelowNormal
            : ThreadPriorityFallback::Normal;
        break;
    case WorkerThreadRole::VrServerHost:
        plan.allowed = false;
        plan.forbiddenRole = true;
        break;
    default:
        plan.allowed = false;
        break;
    }
    return plan;
}

template <class RevertFn>
class ScopedMmcssHandle {
public:
    ScopedMmcssHandle(void* handle, RevertFn revert) noexcept
        : handle_(handle), revert_(revert) {}
    ScopedMmcssHandle(const ScopedMmcssHandle&) = delete;
    ScopedMmcssHandle& operator=(const ScopedMmcssHandle&) = delete;
    ScopedMmcssHandle(ScopedMmcssHandle&& other) noexcept
        : handle_(other.handle_), revert_(other.revert_) {
        other.handle_ = nullptr;
    }
    ~ScopedMmcssHandle() noexcept {
        Reset();
    }
    void* Get() const noexcept { return handle_; }
    bool Active() const noexcept { return handle_ != nullptr; }
    void Reset() noexcept {
        if (handle_ != nullptr) {
            revert_(handle_);
            handle_ = nullptr;
        }
    }
private:
    void* handle_ = nullptr;
    RevertFn revert_;
};

// Tracks best-effort application state and OS-rejection cooldown per worker thread.
class ThreadScheduleGuard {
public:
    static constexpr uint64_t kFailureCooldownMs = 30000;

    void Reset() noexcept {
        *this = {};
    }

    template <class Ops>
    ThreadScheduleOutcome Apply(WorkerThreadRole role, const ThreadScheduleConfig& cfg,
                                uint64_t nowMs, Ops& ops) noexcept {
        const ThreadSchedulePlan plan = PlanThreadScheduling(role, cfg);
        if (plan.forbiddenRole) {
            return ThreadScheduleOutcome::DeniedForbiddenRole;
        }
        if (!plan.allowed) {
            return ThreadScheduleOutcome::Unchanged;
        }
        if (hasFailure_) {
            if (nowMs < lastFailureMs_) {
                // Clock rollback during cooldown: restart conservatively from nowMs
                // instead of bypassing the retry guard.
                lastFailureMs_ = nowMs;
                return ThreadScheduleOutcome::CooldownActive;
            }
            if ((nowMs - lastFailureMs_) < kFailureCooldownMs) {
                return ThreadScheduleOutcome::CooldownActive;
            }
        }

        bool anyRequested = false;
        bool allSucceeded = true;

        if (plan.ecoQos != EcoQosAction::Unchanged) {
            anyRequested = true;
            if (!ops.setEcoQos(plan.ecoQos)) {
                allSucceeded = false;
            }
        }

        bool mmcssOk = true;
        if (plan.mmcssTask != nullptr) {
            anyRequested = true;
            mmcssOk = ops.registerMmcss(plan.mmcssTask);
            if (!mmcssOk) {
                allSucceeded = false;
            }
        }

        if (!mmcssOk && plan.fallbackPriority != ThreadPriorityFallback::Normal) {
            const bool fbOk = ops.setFallbackPriority(plan.fallbackPriority);
            lastFailureMs_ = nowMs;
            hasFailure_ = true;
            return fbOk ? ThreadScheduleOutcome::FallbackApplied : ThreadScheduleOutcome::OsErrorFallback;
        }

        if (mmcssOk && plan.mmcssTask == nullptr && plan.fallbackPriority == ThreadPriorityFallback::BelowNormal) {
            anyRequested = true;
            if (!ops.setFallbackPriority(plan.fallbackPriority)) {
                allSucceeded = false;
            }
        }

        if (!anyRequested) {
            return ThreadScheduleOutcome::Unchanged;
        }
        if (!allSucceeded) {
            lastFailureMs_ = nowMs;
            hasFailure_ = true;
            return ThreadScheduleOutcome::OsErrorFallback;
        }
        hasFailure_ = false;
        return ThreadScheduleOutcome::Applied;
    }

private:
    bool hasFailure_ = false;
    uint64_t lastFailureMs_ = 0;
};

} // namespace vrfusion
