// Manual Windows scheduling diagnostic. Own short-lived threads only.
#include "thread_worker_schedule_win.h"
#include <cstdio>
#include <cstdlib>
#include <thread>
using namespace vrfusion;
static void Require(bool ok,const char* why) {
    if(!ok){ std::fprintf(stderr,"FAIL %s\n",why); std::exit(1); }
}
struct Result {
    ScopedWorkerSchedule::Evidence live{}, closed{};
    int before=0, during=0, after=0;
    bool queried=false;
    DWORD control=0,state=0;
};
static Result Run(WorkerThreadRole role,ThreadScheduleConfig cfg) {
    Result r;
    std::thread worker([&]{
        r.before=GetThreadPriority(GetCurrentThread());
        ScopedWorkerSchedule s(role,cfg);
        r.live=s.GetEvidence();
        r.during=GetThreadPriority(GetCurrentThread());
        using GetInfoFn=BOOL(WINAPI*)(HANDLE,THREAD_INFORMATION_CLASS,LPVOID,DWORD);
        auto k32=GetModuleHandleW(L"kernel32.dll");
        auto fn=k32?reinterpret_cast<GetInfoFn>(GetProcAddress(k32,"GetThreadInformation")):nullptr;
        THREAD_POWER_THROTTLING_STATE p{};p.Version=THREAD_POWER_THROTTLING_CURRENT_VERSION;
        r.queried=fn&&fn(GetCurrentThread(),ThreadPowerThrottling,&p,sizeof(p));
        if(r.queried){r.control=p.ControlMask;r.state=p.StateMask;}
        s.Close();r.closed=s.GetEvidence();
        s.Close();const auto twice=s.GetEvidence();
        Require(twice.mmcssReverted==r.closed.mmcssReverted&&twice.priorityRestored==r.closed.priorityRestored,"idempotent close");
        r.after=GetThreadPriority(GetCurrentThread());
        // EcoQoS applies to this worker only; exit directly after cleanup.
    });
    worker.join();
    Require(r.before!=THREAD_PRIORITY_ERROR_RETURN&&r.after==r.before,"owned worker priority restored");
    Require(r.live.mmcssRegistered==r.closed.mmcssRevertAttempted,"MMCSS revert attempted exactly for registered handle");
    Require(!r.live.mmcssRegistered||r.closed.mmcssReverted,"MMCSS revert success");
    Require(r.live.fallbackApplied==r.closed.priorityRestoreAttempted,"restore requested iff priority changed");
    Require(!r.live.fallbackApplied||r.closed.priorityRestored,"priority restore success");
    return r;
}
static void Print(const char* name,const Result& r) {
    std::printf("%s outcome=%u MMCSS=%u/%u EcoQoS=%u/%u fallback=%u/%u readback=%u control=%lu state=%lu baseline=%d during=%d restored=%d revert=%u/%u\n",
        name,static_cast<unsigned>(r.live.outcome),
        unsigned(r.live.mmcssRegistered),unsigned(r.live.mmcssAttempted),
        unsigned(r.live.ecoApplied),unsigned(r.live.ecoAttempted),
        unsigned(r.live.fallbackApplied),unsigned(r.live.fallbackAttempted),
        unsigned(r.queried),r.control,r.state,r.before,r.during,r.after,
        unsigned(r.closed.mmcssReverted),unsigned(r.closed.mmcssRevertAttempted));
}
static void NoCalls(const Result& r,ThreadScheduleOutcome expected) {
    Require(r.live.outcome==expected&&!r.live.mmcssAttempted&&!r.live.ecoAttempted&&!r.live.fallbackAttempted&&r.during==r.before,"default/forbidden no mutation");
}
static void CheckEco(const Result& r,bool enable) {
    Require(r.live.ecoAttempted,"EcoQoS attempted");
    if(r.live.ecoApplied&&r.queried) {
        const DWORD bit=THREAD_POWER_THROTTLING_EXECUTION_SPEED;
        Require((r.control&bit)!=0&&((r.state&bit)!=0)==enable,"EcoQoS readback");
    }
}
int main() {
    const auto off=Run(WorkerThreadRole::KinectSkeleton,{});NoCalls(off,ThreadScheduleOutcome::Unchanged);Print("off",off);
    const auto host=Run(WorkerThreadRole::VrServerHost,{true,true,true});NoCalls(host,ThreadScheduleOutcome::DeniedForbiddenRole);Print("host_denied",host);
    const auto kinect=Run(WorkerThreadRole::KinectSkeleton,{true,false,false});Require(kinect.live.mmcssAttempted,"Games attempted");CheckEco(kinect,false);Print("Games",kinect);
    const auto audio=Run(WorkerThreadRole::AudioTransport,{true,false,false});Require(audio.live.mmcssAttempted,"Pro Audio attempted");CheckEco(audio,false);Print("Pro_Audio",audio);
    const auto video=Run(WorkerThreadRole::VideoEncode,{true,false,false});Require(!video.live.mmcssAttempted&&!video.live.fallbackAttempted,"video MMCSS off");CheckEco(video,false);Print("video",video);
    const auto preview=Run(WorkerThreadRole::PreviewOrTelemetry,{true,false,true});Require(!preview.live.mmcssAttempted&&preview.live.fallbackAttempted,"preview background only");CheckEco(preview,true);if(preview.live.fallbackApplied)Require(preview.during==THREAD_PRIORITY_BELOW_NORMAL,"preview priority");Print("preview",preview);
    std::puts("PASS L2 own-worker policy and cleanup (OS refusals reported separately)");
}
