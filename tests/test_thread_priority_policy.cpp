#include "thread_priority_policy.h"
#include <cstdio>
#include <cstdlib>
#include <cstring>

using namespace vrfusion;

namespace {
void Require(bool cond, const char* msg) {
    if (!cond) {
        std::fprintf(stderr, "FAIL: %s\n", msg);
        std::exit(1);
    }
}
} // namespace

struct FakeOps {
    bool mmcssResult = true;
    bool ecoResult = true;
    bool fallbackResult = true;
    int mmcssCalls = 0;
    int ecoCalls = 0;
    int fallbackCalls = 0;
    const char* lastTask = nullptr;
    EcoQosAction lastEco = EcoQosAction::Unchanged;
    ThreadPriorityFallback lastFallback = ThreadPriorityFallback::Normal;

    bool registerMmcss(const char* task) noexcept {
        ++mmcssCalls;
        lastTask = task;
        return mmcssResult;
    }
    bool setEcoQos(EcoQosAction action) noexcept {
        ++ecoCalls;
        lastEco = action;
        return ecoResult;
    }
    bool setFallbackPriority(ThreadPriorityFallback prio) noexcept {
        ++fallbackCalls;
        lastFallback = prio;
        return fallbackResult;
    }
};

int main() {
    // 1. Default OFF leaves every role untouched.
    {
        ThreadScheduleConfig cfg{};
        FakeOps ops;
        ThreadScheduleGuard guard;
        Require(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 100, ops) == ThreadScheduleOutcome::Unchanged, "default off");
        Require(ops.mmcssCalls == 0 && ops.ecoCalls == 0 && ops.fallbackCalls == 0, "default off no calls");
    }

    // 2. vrserver host thread is unconditionally forbidden even when opted in.
    {
        ThreadScheduleConfig cfg{true, true, true};
        FakeOps ops;
        ThreadScheduleGuard guard;
        Require(guard.Apply(WorkerThreadRole::VrServerHost, cfg, 100, ops) == ThreadScheduleOutcome::DeniedForbiddenRole, "vrserver forbidden");
        Require(ops.mmcssCalls == 0 && ops.ecoCalls == 0 && ops.fallbackCalls == 0, "vrserver no calls");
    }

    // 3. KinectSkeleton and AudioTransport get exact MMCSS tasks and disable EcoQoS.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ThreadScheduleGuard guard;
        Require(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 100, ops) == ThreadScheduleOutcome::Applied, "kinect applied");
        Require(std::strcmp(ops.lastTask, "Games") == 0, "kinect Games task");
        Require(ops.lastEco == EcoQosAction::DisableThrottling, "kinect disable eco");
        Require(ops.fallbackCalls == 0, "kinect no fallback");

        Require(guard.Apply(WorkerThreadRole::AudioTransport, cfg, 200, ops) == ThreadScheduleOutcome::Applied, "audio applied");
        Require(std::strcmp(ops.lastTask, "Pro Audio") == 0, "audio Pro Audio task");
    }

    // 4. VideoEncode skips MMCSS unless explicitly opted in.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ThreadScheduleGuard guard;
        Require(guard.Apply(WorkerThreadRole::VideoEncode, cfg, 100, ops) == ThreadScheduleOutcome::Applied, "video applied");
        Require(ops.mmcssCalls == 0, "video no mmcss by default");
        Require(ops.lastEco == EcoQosAction::DisableThrottling, "video disable eco");

        ThreadScheduleConfig cfgMmcss{true, true, false};
        Require(guard.Apply(WorkerThreadRole::VideoEncode, cfgMmcss, 200, ops) == ThreadScheduleOutcome::Applied, "video mmcss opt-in");
        Require(ops.mmcssCalls == 1 && std::strcmp(ops.lastTask, "Games") == 0, "video mmcss Games");
    }

    // 5. PreviewOrTelemetry opt-in enables EcoQoS + BelowNormal; off stays Unchanged.
    {
        ThreadScheduleConfig cfgOff{true, false, false};
        FakeOps ops;
        ThreadScheduleGuard guard;
        Require(guard.Apply(WorkerThreadRole::PreviewOrTelemetry, cfgOff, 100, ops) == ThreadScheduleOutcome::Unchanged, "preview off unchanged");
        Require(ops.mmcssCalls == 0 && ops.ecoCalls == 0 && ops.fallbackCalls == 0, "preview off no calls");

        ThreadScheduleConfig cfg{true, false, true};
        Require(guard.Apply(WorkerThreadRole::PreviewOrTelemetry, cfg, 100, ops) == ThreadScheduleOutcome::Applied, "preview applied");
        Require(ops.mmcssCalls == 0, "preview no mmcss");
        Require(ops.lastEco == EcoQosAction::EnableThrottling, "preview enable eco");
        Require(ops.lastFallback == ThreadPriorityFallback::BelowNormal, "preview BelowNormal");
    }

    // 6. MMCSS failure falls back to AboveNormal and enforces exact 30s cooldown boundary.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ops.mmcssResult = false;
        ThreadScheduleGuard guard;
        Require(guard.Apply(WorkerThreadRole::AudioTransport, cfg, 1000, ops) == ThreadScheduleOutcome::FallbackApplied, "fallback applied");
        Require(ops.lastFallback == ThreadPriorityFallback::AboveNormal, "fallback AboveNormal");
        Require(ops.mmcssCalls == 1, "one mmcss call");

        // Exact boundary: 29999 ms stays in cooldown, 30000 ms retries.
        Require(guard.Apply(WorkerThreadRole::AudioTransport, cfg, 30999, ops) == ThreadScheduleOutcome::CooldownActive, "cooldown 29999");
        Require(ops.mmcssCalls == 1, "no retry during cooldown");

        ops.mmcssResult = true;
        Require(guard.Apply(WorkerThreadRole::AudioTransport, cfg, 31000, ops) == ThreadScheduleOutcome::Applied, "retry at 30000");
        Require(ops.mmcssCalls == 2, "retried once");
    }

    // 7. ScopedMmcssHandle always reverts once on scope exit, move, Reset(), and ignores nullptr.
    {
        static int revertCount = 0;
        revertCount = 0;
        int dummy = 42;
        auto fn = [](void* p) noexcept {
            Require(p != nullptr, "revert non-null");
            ++revertCount;
        };
        {
            ScopedMmcssHandle<void(*)(void*)> hNull(nullptr, fn);
            Require(!hNull.Active(), "null inactive");
            hNull.Reset();
        }
        Require(revertCount == 0, "null no revert");
        {
            ScopedMmcssHandle<void(*)(void*)> h1(&dummy, fn);
            Require(h1.Active(), "h1 active");
            ScopedMmcssHandle<void(*)(void*)> h2(static_cast<ScopedMmcssHandle<void(*)(void*)>&&>(h1));
            Require(!h1.Active() && h2.Active(), "moved to h2");
            h2.Reset();
            h2.Reset();
            Require(!h2.Active(), "h2 inactive after reset");
        }
        Require(revertCount == 1, "reverted exactly once");
    }

    // 8. Total OS failure returns OsErrorFallback without blocking.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ops.mmcssResult = false;
        ops.ecoResult = false;
        ops.fallbackResult = false;
        ThreadScheduleGuard guard;
        Require(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 1000, ops) == ThreadScheduleOutcome::OsErrorFallback, "os error fallback");
    }

    // 9. Clock rollback during cooldown must NOT bypass retry guard.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ops.mmcssResult = false;
        ThreadScheduleGuard guard;
        Require(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 5000, ops) == ThreadScheduleOutcome::FallbackApplied, "initial fail");
        Require(ops.mmcssCalls == 1, "initial call");
        Require(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 1000, ops) == ThreadScheduleOutcome::CooldownActive, "rollback keeps cooldown");
        Require(ops.mmcssCalls == 1, "rollback no retry");
        Require(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 30999, ops) == ThreadScheduleOutcome::CooldownActive, "restarted cooldown 29999");
        Require(ops.mmcssCalls == 1, "still no retry");
        ops.mmcssResult = true;
        Require(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 31000, ops) == ThreadScheduleOutcome::Applied, "retry after restarted cooldown");
        Require(ops.mmcssCalls == 2, "retried after rollback cooldown");
    }

    // 10. Out-of-range WorkerThreadRole fails closed as not allowed / Unchanged.
    {
        ThreadScheduleConfig cfg{true, true, true};
        const auto invalidRole = static_cast<WorkerThreadRole>(99);
        const auto plan = PlanThreadScheduling(invalidRole, cfg);
        Require(!plan.allowed && !plan.forbiddenRole && plan.mmcssTask == nullptr, "invalid role not allowed");
        FakeOps ops;
        ThreadScheduleGuard guard;
        Require(guard.Apply(invalidRole, cfg, 100, ops) == ThreadScheduleOutcome::Unchanged, "invalid role unchanged");
        Require(ops.mmcssCalls == 0 && ops.ecoCalls == 0 && ops.fallbackCalls == 0, "invalid role no calls");
    }

    std::printf("THREAD_PRIORITY_POLICY_PASS\n");
    return 0;
}
