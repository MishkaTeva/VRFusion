#include "../driver_vrfusion/src/stereo_layout.h"
#include "../driver_vrfusion/src/stereo_frame_pool.h"
#include "../driver_vrfusion/src/gpu_stream_gate.h"
#include <algorithm>
#include <atomic>
#include <chrono>
#include <mutex>
#include <iterator>
#include <thread>
#include <utility>
#include <cassert>
#include <cstdio>
#include <vector>

using namespace vrfusion;
static std::uint8_t pixel(const std::vector<std::uint8_t>& v, int x, int y) {
    return v[std::size_t(y)*kStereoPitch + x*4];
}
static void fillEyes(std::vector<std::uint8_t>& v, int width, int height, int pitch) {
    for (int y=0; y<height; ++y) {
        std::memset(v.data()+std::size_t(y)*pitch, 17, width/2*4);
        std::memset(v.data()+std::size_t(y)*pitch+width/2*4, 223, width/2*4);
    }
}

static void testImmutableFramePool() {
    // Real sized frame, four simultaneous snapshots (latest, two writers
    // and producer), then recycle only a released slot.
    StereoFramePool pool(kStereoFrameBytes);
    pool.Prepare();
    std::array<StereoFramePool::Snapshot, StereoFramePool::kSlots> retained{};
    for (std::size_t i = 0; i < retained.size(); ++i) {
        auto write = pool.TryAcquire();
        assert(write && write->size() == kStereoFrameBytes);
        write->front() = static_cast<std::uint8_t>(i + 1);
        write->back() = static_cast<std::uint8_t>(i + 2);
        retained[i] = std::move(write);
    }
    assert(!pool.TryAcquire()); // Never allocate/overwrite a pinned frame.
    const auto* released = retained[1].get();
    retained[1].reset();
    auto recycled = pool.TryAcquire();
    assert(recycled.get() == released);
    recycled->front() = 90;
    recycled->back() = 91;
    for (std::size_t i : {std::size_t(0), std::size_t(2), std::size_t(3)}) {
        assert(retained[i]->front() == static_cast<std::uint8_t>(i + 1) && retained[i]->back() == static_cast<std::uint8_t>(i + 2));
    }
    pool.Clear();
    assert(recycled->front() == 90 && retained[3]->back() == 5);

    // Repeated publication while readers hold earlier frames; test the actual
    // pool lifetime with two independent consumer threads.
    StereoFramePool tiny(4096);
    tiny.Prepare();
    std::mutex mutex;
    StereoFramePool::Snapshot latest;
    std::atomic<bool> done{false};
    std::atomic<unsigned> observed{0};
    auto reader = [&] {
        do {
            StereoFramePool::Snapshot frame;
            {
                std::lock_guard<std::mutex> lk(mutex);
                frame = latest;
            }
            if (frame) {
                const auto expected = frame->front();
                std::this_thread::yield();
                assert(std::all_of(frame->begin(), frame->end(),
                    [expected](std::uint8_t v) { return v == expected; }));
                ++observed;
            }
        } while (!done.load());
    };
    std::thread phone(reader), mirror(reader);
    for (unsigned i = 0; i < 3000; ++i) {
        auto next = tiny.TryAcquire();
        // Exactly four maximum distinct owners: one producer, latest, and
        // one snapshot held by each of the two readers.
        assert(next);
        std::fill(next->begin(), next->end(), static_cast<std::uint8_t>(i));
        {
            std::lock_guard<std::mutex> lk(mutex);
            latest = std::move(next);
        }
    }
    done = true;
    phone.join();
    mirror.join();
    assert(observed > 0);
}

#if defined(_MSC_VER)
__declspec(noinline)
#elif defined(__GNUC__)
__attribute__((noinline))
#endif
static std::uint64_t sampleFrame(const std::vector<std::uint8_t>& frame) {
    std::uint64_t sum = 0;
    for (std::size_t i = 0; i < frame.size(); i += 4096) sum += frame[i];
    return sum;
}

// Optional synthetic measurement, not a hardware performance claim. Both
// paths compose one 2160x1080 frame; only the old path adds a consumer copy.
static void benchmarkFrameHandoff() {
    using Clock = std::chrono::steady_clock;
    constexpr int frames = 60;
    std::vector<std::uint8_t> src(kStereoFrameBytes, 17), oldFrame(kStereoFrameBytes),
        oldSend(kStereoFrameBytes);
    StereoFramePool pool(kStereoFrameBytes);
    pool.Prepare();
    StereoFramePool::Snapshot latest;
    std::uint64_t checksum = 0;
    auto run = [&](bool snapshots) {
        std::fill(src.begin(), src.end(), std::uint8_t{17});
        const auto start = Clock::now();
        for (int i = 0; i < frames; ++i) {
            src[std::size_t(i) * 4096] = static_cast<std::uint8_t>(i + 17);
            if (snapshots) {
                auto writable = pool.TryAcquire();
                assert(writable);
                std::memcpy(writable->data(), src.data(), src.size());
                latest = std::move(writable);
                StereoFramePool::Snapshot reader = latest;
                checksum += sampleFrame(*reader);
            } else {
                std::memcpy(oldFrame.data(), src.data(), src.size());
                std::memcpy(oldSend.data(), oldFrame.data(), oldFrame.size());
                checksum += sampleFrame(oldSend);
            }
        }
        return std::chrono::duration<double, std::milli>(Clock::now() - start).count() / frames;
    };
    double old[3], improved[3];
    for (int n = 0; n < 3; ++n) {
        if (n & 1) { improved[n] = run(true); old[n] = run(false); }
        else { old[n] = run(false); improved[n] = run(true); }
    }
    std::sort(std::begin(old), std::end(old));
    std::sort(std::begin(improved), std::end(improved));
    std::printf("CPU-only 2160x1080 producer+consumer handoff median: old=%.3f ms/frame snapshot=%.3f ms/frame; removed=%zu bytes/frame; checksum=%llu\n",
        old[1], improved[1], kStereoFrameBytes, static_cast<unsigned long long>(checksum));
}

static void testNativeFrameGate() {
    vrfusion_gpu_stream::FrameGate gate;
    assert(!gate.Scene(0) && !gate.BlackDue(0));
    assert(gate.Update(2) && gate.Scene(2) && !gate.Scene(4));
    assert(!gate.Update(2) && !gate.BlackDue(100));
    assert(gate.Update(3) && !gate.Scene(2) && !gate.Scene(3));
    assert(gate.BlackDue(100));
    gate.BlackPublished(100);
    assert(!gate.BlackDue(199) && gate.BlackDue(200));
    gate.BlackPublished(200);
    assert(!gate.BlackDue(299));
    assert(gate.Update(4) && gate.Scene(4) && !gate.Scene(2) && !gate.Scene(3));
    assert(!gate.Update(3) && gate.Scene(4));
    assert(!gate.BlackDue(1000));
    assert(gate.Update(5) && gate.BlackDue(1001));
    // Native consumer can arrive long after READY; the active grace timer
    // must not use the stale time from initial setup.
    vrfusion_gpu_stream::FrameGate late;
    assert(late.Update(2));late.StartInputGrace(100);
    assert(late.InputStale(5100));
    late.StartInputGrace(5100);
    assert(!late.InputStale(5099) && !late.InputStale(6100) && late.InputStale(6101));
    assert(!late.RecordSceneInput(1,6200) && late.InputStale(6200));
    assert(late.RecordSceneInput(2,6200) && !late.InputStale(6200));
    assert(late.Update(3));assert(!late.InputStale(9000));
    assert(late.Update(4));late.StartInputGrace(9000);
    assert(!late.InputStale(10000) && late.InputStale(10001));
    // A sequential reader starting during no-Present standby may restore
    // a black generation only after actual compatible source validation.
    vrfusion_gpu_stream::FrameGate reconnect;
    assert(reconnect.Update(2) && !reconnect.CanRestoreBlack(2));
    assert(reconnect.Update(3) && !reconnect.CanRestoreBlack(3)); // never saw exact source
    reconnect.RememberSource(true);
    assert(reconnect.CanRestoreBlack(3) && !reconnect.CanRestoreBlack(2) && !reconnect.Scene(3));
    assert(reconnect.Update(4) && !reconnect.CanRestoreBlack(4));
    assert(reconnect.Update(5) && reconnect.CanRestoreBlack(5));
    reconnect.RememberSource(false); // nonexact/open failure invalidates eligibility
    assert(!reconnect.CanRestoreBlack(5));
}
int main(int argc, char** argv) {
    testNativeFrameGate();
    testImmutableFramePool();
    if (argc > 1 && std::strcmp(argv[1], "--benchmark-handoff") == 0) benchmarkFrameHandoff();
    std::vector<std::uint8_t> dst(kStereoFrameBytes, 99);
    std::vector<std::uint8_t> src(kStereoFrameBytes);
    fillEyes(src,kStereoWidth,kStereoHeight,kStereoPitch);
    CopyStereoRgba(dst.data(),src.data(),kStereoWidth,kStereoHeight,kStereoPitch,0);
    assert(dst==src);
    for (int shift : {-120, 120}) {
        CopyStereoRgba(dst.data(),src.data(),kStereoWidth,kStereoHeight,kStereoPitch,shift);
        // Each eye has exactly the same colors on both sides of the seam.
        assert(pixel(dst,540,540)==17 && pixel(dst,1620,540)==223);
        assert(pixel(dst,1079,540)==(shift>0 ? 0 : 17));
        assert(pixel(dst,1080,540)==(shift>0 ? 0 : 223));
        assert(pixel(dst,0,540)==(shift>0 ? 17 : 0));
        assert(pixel(dst,2159,540)==(shift>0 ? 223 : 0));
    }
    for (int width : {1920, 2400}) {
        const int pitch=width*4+32, height=1000;
        std::vector<std::uint8_t> padded(std::size_t(pitch)*height, 99);
        fillEyes(padded,width,height,pitch);
        CopyStereoRgba(dst.data(),padded.data(),width,height,pitch,0);
        const auto narrow=width<kStereoWidth;
        assert(pixel(dst,540,540)==17 && pixel(dst,1620,540)==223);
        assert(pixel(dst,0,540)==(narrow ? 0 : 17));
        assert(pixel(dst,1079,540)==(narrow ? 0 : 17));
        assert(pixel(dst,1080,540)==(narrow ? 0 : 223));
        assert(pixel(dst,540,0)==0 && pixel(dst,540,1079)==0);
        CopyStereoRgba(dst.data(),padded.data(),width,height,pitch,120);
        for(int x=0;x<kStereoWidth;++x) {
            auto c=pixel(dst,x,540);
            assert(c==0 || c==(x<kEyeWidth ? 17 : 223));
        }
    }
    std::vector<std::uint8_t> camera(kCameraRgbaBytes, 50);
    DrawStereoCamera(dst.data(),camera.data(),false);
    assert(pixel(dst,540,134)==0 && pixel(dst,540,135)==50);
    assert(pixel(dst,1620,944)==50 && pixel(dst,1620,945)==0);
    assert(pixel(dst,1079,540)==50 && pixel(dst,1080,540)==50);
    CopyStereoRgba(dst.data(),src.data(),kStereoWidth,kStereoHeight,kStereoPitch,0);
    DrawStereoCamera(dst.data(),camera.data(),true);
    assert(pixel(dst,379,800)==17 && pixel(dst,380,800)==0);
    assert(pixel(dst,382,800)==50 && pixel(dst,1080+382,800)==50);
    assert(pixel(dst,700,800)==17 && pixel(dst,1080+700,800)==223);
    std::puts("square stereo: copy, pitch, padding, IPD and camera geometry pass");
}
