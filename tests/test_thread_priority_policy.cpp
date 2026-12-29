#include "thread_priority_policy.h"
#include <cassert>
#include <cstdio>
#include <cstring>

using namespace vrfusion;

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
        assert(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 100, ops) == ThreadScheduleOutcome::Unchanged);
        assert(ops.mmcssCalls == 0 && ops.ecoCalls == 0 && ops.fallbackCalls == 0);
    }

    // 2. vrserver host thread is unconditionally forbidden even when opted in.
    {
        ThreadScheduleConfig cfg{true, true, true};
        FakeOps ops;
        ThreadScheduleGuard guard;
        assert(guard.Apply(WorkerThreadRole::VrServerHost, cfg, 100, ops) == ThreadScheduleOutcome::DeniedForbiddenRole);
        assert(ops.mmcssCalls == 0 && ops.ecoCalls == 0 && ops.fallbackCalls == 0);
    }

    // 3. KinectSkeleton and AudioTransport get exact MMCSS tasks and disable EcoQoS.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ThreadScheduleGuard guard;
        assert(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 100, ops) == ThreadScheduleOutcome::Applied);
        assert(std::strcmp(ops.lastTask, "Games") == 0);
        assert(ops.lastEco == EcoQosAction::DisableThrottling);
        assert(ops.fallbackCalls == 0);

        assert(guard.Apply(WorkerThreadRole::AudioTransport, cfg, 200, ops) == ThreadScheduleOutcome::Applied);
        assert(std::strcmp(ops.lastTask, "Pro Audio") == 0);
    }

    // 4. VideoEncode skips MMCSS unless explicitly opted in.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ThreadScheduleGuard guard;
        assert(guard.Apply(WorkerThreadRole::VideoEncode, cfg, 100, ops) == ThreadScheduleOutcome::Applied);
        assert(ops.mmcssCalls == 0);
        assert(ops.lastEco == EcoQosAction::DisableThrottling);
    }

    // 5. PreviewOrTelemetry opt-in enables EcoQoS + BelowNormal.
    {
        ThreadScheduleConfig cfg{true, false, true};
        FakeOps ops;
        ThreadScheduleGuard guard;
        assert(guard.Apply(WorkerThreadRole::PreviewOrTelemetry, cfg, 100, ops) == ThreadScheduleOutcome::Applied);
        assert(ops.mmcssCalls == 0);
        assert(ops.lastEco == EcoQosAction::EnableThrottling);
        assert(ops.lastFallback == ThreadPriorityFallback::BelowNormal);
    }

    // 6. MMCSS failure falls back to AboveNormal and activates cooldown.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ops.mmcssResult = false;
        ThreadScheduleGuard guard;
        assert(guard.Apply(WorkerThreadRole::AudioTransport, cfg, 1000, ops) == ThreadScheduleOutcome::FallbackApplied);
        assert(ops.lastFallback == ThreadPriorityFallback::AboveNormal);
        assert(ops.mmcssCalls == 1);

        // Cooldown prevents hammering AVRT before 30s elapses.
        assert(guard.Apply(WorkerThreadRole::AudioTransport, cfg, 5000, ops) == ThreadScheduleOutcome::CooldownActive);
        assert(ops.mmcssCalls == 1);

        // After cooldown, retry works when OS recovers.
        ops.mmcssResult = true;
        assert(guard.Apply(WorkerThreadRole::AudioTransport, cfg, 32000, ops) == ThreadScheduleOutcome::Applied);
        assert(ops.mmcssCalls == 2);
    }

    // 7. ScopedMmcssHandle always reverts once on scope exit and move.
    {
        static int revertCount = 0;
        revertCount = 0;
        int dummy = 42;
        auto fn = [](void* p) noexcept {
            assert(p != nullptr);
            ++revertCount;
        };
        {
            ScopedMmcssHandle<void(*)(void*)> h1(&dummy, fn);
            assert(h1.Active());
            ScopedMmcssHandle<void(*)(void*)> h2(static_cast<ScopedMmcssHandle<void(*)(void*)>&&>(h1));
            assert(!h1.Active() && h2.Active());
        }
        assert(revertCount == 1);
    }

    // 8. Total OS failure returns OsErrorFallback without blocking.
    {
        ThreadScheduleConfig cfg{true, false, false};
        FakeOps ops;
        ops.mmcssResult = false;
        ops.ecoResult = false;
        ops.fallbackResult = false;
        ThreadScheduleGuard guard;
        assert(guard.Apply(WorkerThreadRole::KinectSkeleton, cfg, 1000, ops) == ThreadScheduleOutcome::OsErrorFallback);
    }

    std::printf("THREAD_PRIORITY_POLICY_PASS\n");
    return 0;
}
