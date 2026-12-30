#pragma once
#ifndef _WIN32
#error Windows worker scheduling adapter
#endif
#include <windows.h>
#include "thread_priority_policy.h"

namespace vrfusion {

// Per-owned-worker lifetime only. No process priority, affinity, host-thread
// mutation, or persistent Windows settings. EcoQoS ends with worker termination.
class ScopedWorkerSchedule final {
public:
    struct Evidence {
        ThreadScheduleOutcome outcome = ThreadScheduleOutcome::Unchanged;
        bool mmcssAttempted=false, mmcssRegistered=false;
        bool ecoAttempted=false, ecoApplied=false;
        bool fallbackAttempted=false, fallbackApplied=false;
        bool mmcssRevertAttempted=false, mmcssReverted=false;
        bool priorityRestoreAttempted=false, priorityRestored=false;
    };
    explicit ScopedWorkerSchedule(WorkerThreadRole role, bool optIn) noexcept
        : ScopedWorkerSchedule(role, ThreadScheduleConfig{optIn, false, false}) {}
    explicit ScopedWorkerSchedule(WorkerThreadRole role, const ThreadScheduleConfig& cfg) noexcept {
        ThreadScheduleGuard guard;
        Ops ops{*this};
        evidence_.outcome=guard.Apply(role, cfg, GetTickCount64(), ops);
    }
    ScopedWorkerSchedule(const ScopedWorkerSchedule&) = delete;
    ScopedWorkerSchedule& operator=(const ScopedWorkerSchedule&) = delete;
    ~ScopedWorkerSchedule() noexcept { Close(); }
    const Evidence& GetEvidence() const noexcept { return evidence_; }

    // Idempotent; only the constructing worker may call this, and it must
    // terminate immediately afterwards (the EcoQoS policy lives on the thread).
    void Close() noexcept {
        if (mmcss_ && revert_) {
            evidence_.mmcssRevertAttempted=true;
            evidence_.mmcssReverted=revert_(mmcss_)!=FALSE;
            mmcss_=nullptr;
        }
        if (avrt_) { FreeLibrary(avrt_); avrt_=nullptr; revert_=nullptr; }
        if (changedPriority_) {
            evidence_.priorityRestoreAttempted=true;
            evidence_.priorityRestored=SetThreadPriority(GetCurrentThread(), prevPriority_)!=FALSE;
            changedPriority_=false;
        }
    }

private:
    using AvSetFn=HANDLE(WINAPI*)(LPCWSTR, LPDWORD);
    using AvRevFn=BOOL(WINAPI*)(HANDLE);
    HMODULE avrt_=nullptr;
    AvRevFn revert_=nullptr;
    HANDLE mmcss_=nullptr;
    int prevPriority_=THREAD_PRIORITY_NORMAL;
    bool changedPriority_=false;
    Evidence evidence_{};

    struct Ops {
        ScopedWorkerSchedule& self;
        bool registerMmcss(const char* task) noexcept {
            self.evidence_.mmcssAttempted=true;
            if (!task) return false;
            wchar_t wtask[32]{};
            size_t i=0;
            while (task[i] && i+1<32) { wtask[i]=static_cast<wchar_t>(task[i]); ++i; }
            self.avrt_=LoadLibraryExW(L"avrt.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
            if (!self.avrt_) return false;
            auto setFn=reinterpret_cast<AvSetFn>(GetProcAddress(self.avrt_, "AvSetMmThreadCharacteristicsW"));
            self.revert_=reinterpret_cast<AvRevFn>(GetProcAddress(self.avrt_, "AvRevertMmThreadCharacteristics"));
            if (!setFn || !self.revert_) {
                FreeLibrary(self.avrt_); self.avrt_=nullptr; self.revert_=nullptr; return false;
            }
            DWORD taskIdx=0;
            self.mmcss_=setFn(wtask, &taskIdx);
            if (!self.mmcss_) {
                FreeLibrary(self.avrt_); self.avrt_=nullptr; self.revert_=nullptr; return false;
            }
            self.evidence_.mmcssRegistered=true;
            return true;
        }
        bool setEcoQos(EcoQosAction action) noexcept {
            self.evidence_.ecoAttempted=true;
            using SetInfoFn=BOOL(WINAPI*)(HANDLE, THREAD_INFORMATION_CLASS, LPVOID, DWORD);
            HMODULE k32=GetModuleHandleW(L"kernel32.dll");
            if (!k32) return false;
            auto fn=reinterpret_cast<SetInfoFn>(GetProcAddress(k32, "SetThreadInformation"));
            if (!fn) return false;
            THREAD_POWER_THROTTLING_STATE pts{};
            pts.Version=THREAD_POWER_THROTTLING_CURRENT_VERSION;
            pts.ControlMask=THREAD_POWER_THROTTLING_EXECUTION_SPEED;
            pts.StateMask=action==EcoQosAction::EnableThrottling?THREAD_POWER_THROTTLING_EXECUTION_SPEED:0;
            self.evidence_.ecoApplied=fn(GetCurrentThread(), ThreadPowerThrottling, &pts, sizeof(pts))!=FALSE;
            return self.evidence_.ecoApplied;
        }
        bool setFallbackPriority(ThreadPriorityFallback prio) noexcept {
            self.evidence_.fallbackAttempted=true;
            int target=THREAD_PRIORITY_NORMAL;
            if (prio==ThreadPriorityFallback::AboveNormal) target=THREAD_PRIORITY_ABOVE_NORMAL;
            else if (prio==ThreadPriorityFallback::BelowNormal) target=THREAD_PRIORITY_BELOW_NORMAL;
            const int prior=GetThreadPriority(GetCurrentThread());
            if (prior==THREAD_PRIORITY_ERROR_RETURN) return false;
            self.prevPriority_=prior;
            self.changedPriority_=SetThreadPriority(GetCurrentThread(),target)!=FALSE;
            self.evidence_.fallbackApplied=self.changedPriority_;
            return self.changedPriority_;
        }
    };
};
} // namespace vrfusion
