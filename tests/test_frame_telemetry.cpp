#include <cassert>
#include <cstdint>
#include "../driver_vrfusion/src/frame_telemetry.h"

int main() {
    using namespace vrfusion_telemetry;

    // 1. FrameKey identity includes generation (Q6): same (epoch, seq) across generations differ.
    static_assert(!FrameKey{}.Valid());
    static_assert(!FrameKey{0, 2, 1}.Valid());
    static_assert(!FrameKey{1, 0, 1}.Valid());
    static_assert(!FrameKey{1, 2, 0}.Valid());
    static_assert(FrameKey{1, 2, 5}.Valid());
    static_assert(FrameKey{900, 2, 5} != FrameKey{7, 2, 5});
    static_assert(FrameKey{7, 2, 5} == FrameKey{7, 2, 5});

    // 2. QPC delta conversion rejects invalid frequency, zero ticks, and rollback.
    constexpr int64_t kFreq = 10'000'000; // 10 MHz -> 10 ticks = 1 us
    static_assert(QpcDeltaUs(100, 110, kFreq) == 1);
    static_assert(QpcDeltaUs(100, 100, kFreq) == 0);
    static_assert(QpcDeltaUs(110, 100, kFreq) == -1);
    static_assert(QpcDeltaUs(0, 100, kFreq) == -1);
    static_assert(QpcDeltaUs(100, 110, 0) == -1);
    static_assert(QpcDeltaUs(100, 110, -5) == -1);
    static_assert(QpcDeltaUs(1000, 1000 + 25'000, kFreq) == 2500);

    // QPC stages floor independently; each component's p95 remains <= total p95.
    // Frequencies intentionally do not divide one second into integral microseconds.
    for(const int64_t freq:{3LL,1000003LL,3579545LL,10000019LL}){
        SceneStageWindow sample;assert(sample.Bind(7,2));
        for(uint64_t seq=1;seq<=128;seq++){
            const int64_t capture=1000+static_cast<int64_t>(seq)*5000;
            const int64_t acquire=capture+static_cast<int64_t>(seq%7);
            const int64_t lock=acquire+static_cast<int64_t>(seq%13);
            const int64_t done=lock+static_cast<int64_t>(seq%19);
            assert(sample.Observe({7,2,seq},{freq,capture,acquire,lock,done}));
        }
        const auto report=sample.Drain();
        assert(report.count==128&&report.src>=0&&report.enc>=0&&report.snd>=0);
        assert(report.src<=report.total&&report.enc<=report.total&&report.snd<=report.total);
    }

    // 3. StageWindow excludes invalid samples and handles wrap-around deterministically.
    StageWindow<5> win;
    assert(win.Summary().count == 0);
    assert(win.Summary().p50Us == -1);
    assert(!win.PushUs(-1));
    assert(win.Summary().invalidDropped == 1);
    assert(win.PushUs(10));
    assert(win.PushUs(50));
    assert(win.PushUs(20));
    assert(win.PushUs(40));
    assert(win.PushUs(30));
    auto s = win.Summary();
    assert(s.count == 5 && s.p50Us == 30 && s.p95Us == 40 && s.maxUs == 50 && s.invalidDropped == 1);
    // Wrap around: overwrites oldest (10) with 100 -> sorted {20, 30, 40, 50, 100}.
    assert(win.PushUs(100));
    s = win.Summary();
    assert(s.count == 5 && s.p50Us == 40 && s.p95Us == 50 && s.maxUs == 100);

    // 4. FrameCorrelator with opaque random generation ID (no numeric ordering!).
    FrameCorrelator fc;
    FrameTimings okTiming{kFreq, 1000, 11000, 31000, 41000}; // src=1ms, enc=2ms, snd=1ms, total=4ms

    // Unbound correlator rejects valid keys; BindGeneration(0) fails closed.
    assert(!fc.BindGeneration(0));
    assert(fc.ActiveGeneration() == 0);
    assert(fc.Observe({900, 2, 1}, okTiming) == AcceptStatus::GenerationMismatch);
    assert(fc.Accepted() == 0 && fc.Rejected() == 1);

    // Authoritative bind to random generation 900.
    assert(fc.BindGeneration(900));
    assert(fc.ActiveGeneration() == 900 && fc.Accepted() == 0 && fc.Rejected() == 0);
    assert(fc.Observe({0, 2, 1}, okTiming) == AcceptStatus::InvalidKey);
    assert(fc.Observe({900, 2, 1}, {kFreq, 1000, 900, 31000, 41000}) == AcceptStatus::InvalidTimestamp);
    assert(fc.Rejected() == 2 && fc.Accepted() == 0 && !fc.HasKey());

    assert(fc.Observe({900, 2, 1}, okTiming) == AcceptStatus::Accepted);
    assert(fc.Accepted() == 1 && fc.LastKey() == (FrameKey{900, 2, 1}));
    assert(fc.TotalPc().count == 1 && fc.TotalPc().maxUs == 4000);

    // Unexpected LARGER generation (9999) without BindGeneration is rejected and leaves stats untouched!
    assert(fc.Observe({9999, 2, 1}, {kFreq, 1000, 2000, 3000, 4000}) == AcceptStatus::GenerationMismatch);
    assert(fc.LastKey() == (FrameKey{900, 2, 1}));
    assert(fc.TotalPc().count == 1 && fc.TotalPc().maxUs == 4000);

    // Invalid timestamp on current generation leaves stats/lastKey untouched.
    assert(fc.Observe({900, 2, 2}, {kFreq, 5000, 4000, 6000, 7000}) == AcceptStatus::InvalidTimestamp);
    assert(fc.LastKey() == (FrameKey{900, 2, 1}));
    assert(fc.TotalPc().count == 1 && fc.TotalPc().maxUs == 4000);

    // Duplicate/older seq and older epoch rejected.
    assert(fc.Observe({900, 2, 1}, okTiming) == AcceptStatus::DuplicateOrOldSeq);
    assert(fc.Observe({900, 3, 1}, okTiming) == AcceptStatus::DuplicateOrOldSeq);
    assert(fc.Observe({900, 1, 2}, okTiming) == AcceptStatus::StaleEpoch);

    // Valid newer frame on epoch 3 (seq 2).
    FrameTimings fastTiming{kFreq, 50000, 55000, 65000, 70000}; // total=2ms
    assert(fc.Observe({900, 3, 2}, fastTiming) == AcceptStatus::Accepted);
    assert(fc.Accepted() == 2 && fc.TotalPc().maxUs == 4000);

    // Authoritative rebind to SMALLER random generation 7 (must succeed and start clean empty window!).
    assert(fc.BindGeneration(7));
    assert(fc.ActiveGeneration() == 7 && !fc.HasKey());
    assert(fc.TotalPc().count == 0 && fc.Accepted() == 0 && fc.Rejected() == 0);
    // Old generation 900 (even though numerically > 7) is rejected!
    assert(fc.Observe({900, 9, 99}, okTiming) == AcceptStatus::GenerationMismatch);
    assert(!fc.HasKey() && fc.TotalPc().count == 0);
    // Rebind(0) must fail closed and NOT clear bound generation 7.
    assert(!fc.BindGeneration(0));
    assert(fc.ActiveGeneration() == 7);
    // Frame from bound generation 7 is accepted cleanly.
    FrameTimings gen7Timing{kFreq, 1000, 6000, 16000, 21000}; // total=2ms
    assert(fc.Observe({7, 2, 1}, gen7Timing) == AcceptStatus::Accepted);
    assert(fc.LastKey() == (FrameKey{7, 2, 1}));
    assert(fc.TotalPc().count == 1 && fc.TotalPc().maxUs == 2000);
    // Stale frame from old generation 900 still rejected.
    assert(fc.Observe({900, 9, 99}, okTiming) == AcceptStatus::GenerationMismatch);
    assert(fc.LastKey() == (FrameKey{7, 2, 1}));

    SceneStageWindow scene;
    assert(!scene.Observe({7,2,1},okTiming));
    assert(scene.Bind(7,2));
    assert(scene.Observe({7,2,1},okTiming));
    auto report=scene.Drain();
    assert(report.generation==7&&report.epoch==2&&report.seq==1&&report.count==1&&report.total==4000);
    assert(scene.Drain().count==0&&!scene.Observe({7,2,1},okTiming));
    assert(scene.Observe({7,2,2},fastTiming));
    assert(scene.SetEpoch(3)&&!scene.Observe({7,3,3},okTiming)&&scene.Drain().count==0);
    assert(scene.SetEpoch(4)&&!scene.SetEpoch(3));
    assert(!scene.Observe({7,2,3},okTiming)&&!scene.Observe({8,4,3},okTiming));
    assert(scene.Observe({7,4,3},fastTiming)&&scene.Drain().total==2000);
    assert(scene.Bind(1,2)&&scene.Observe({1,2,1},okTiming));
    assert(scene.Drain().generation==1);
    return 0;
}
