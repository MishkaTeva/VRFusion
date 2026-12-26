#include "../driver_vrfusion/src/stereo_layout.h"
#include "../driver_vrfusion/src/stereo_frame_pool.h"
#include "../driver_vrfusion/src/gpu_stream_gate.h"
#include "../driver_vrfusion/src/display_settings_command.h"
#include <algorithm>
#include <atomic>
#include <chrono>
#include <mutex>
#include <iterator>
#include <thread>
#include <utility>
#include <limits>
#include <string>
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

static void testExactGpuEyeRegions() {
    const int limits[]={ (std::numeric_limits<int>::min)(), -121, 121,
        (std::numeric_limits<int>::max)() };
    for (int input=-120;input<=120;++input) {
        for (int eye=0;eye<2;++eye) {
            const auto r=ExactEyeShift(eye,kEyeWidth,input);
            const int origin=eye*kEyeWidth, delta=(eye==0 ? -input : input);
            assert(r.width==kEyeWidth-std::abs(delta));
            assert(r.sourceX>=origin && r.sourceX+r.width<=origin+kEyeWidth);
            assert(r.destinationX>=origin && r.destinationX+r.width<=origin+kEyeWidth);
            assert(r.destinationX-r.sourceX==delta);
            // Independent CPU pixel model: no wrap or eye crossover.
            for(int x=origin;x<origin+kEyeWidth;++x) {
                const int src=x-delta;
                const bool valid=src>=origin && src<origin+kEyeWidth;
                const bool covered=x>=r.destinationX && x<r.destinationX+r.width;
                assert(valid==covered);
                if(covered)assert(r.sourceX+x-r.destinationX==src);
            }
        }
    }
    for(int input:limits) {
        const auto r=ExactEyeShift(0,kEyeWidth,input);
        const auto clamped=ExactEyeShift(0,kEyeWidth,input<0?-120:120);
        assert(r.sourceX==clamped.sourceX && r.destinationX==clamped.destinationX && r.width==clamped.width);
    }
    assert(ExactEyeShift(0,20,120).width==0);
}

static void testDisplaySettingsCommand() {
    auto shift=ParseDisplayCommand("SET_IPD_SHIFT -61");
    assert(shift.kind==DisplayCommandKind::Shift && shift.valid && shift.value==-61);
    assert(ParseDisplayCommand("SET_IPD_SHIFT 1000").value==100);
    assert(ParseDisplayCommand("SET_IPD_SHIFT -1000").value==-100);
    for (const char* command:{"SET_IPD_SHIFT", "SET_IPD_SHIFT -", "SET_IPD_SHIFT 99junk",
        "SET_IPD_SHIFT  12", "SET_IPD_SHIFT 12 ", "SET_IPD_SHIFT 2147483648",
        "SET_IPD_SHIFT -2147483649", "SET_IPD_SHIFT\t12", "SET_IPD_SHIFT aGET_STAT"}) {
        const auto actual=ParseDisplayCommand(command);
        assert(actual.kind==DisplayCommandKind::Shift && !actual.valid);
    }
    for(int mode=0;mode<=4;++mode) {
        const auto camera=ParseDisplayCommand("SET_CAM_MODE "+std::to_string(mode));
        assert(camera.kind==DisplayCommandKind::Camera && camera.valid && camera.value==mode);
    }
    assert(ParseDisplayCommand("SET_CAM_MODE 5").value==4);
    assert(ParseDisplayCommand("SET_CAM_MODE -1").value==0);
    assert(!ParseDisplayCommand("SET_CAM_MODE 1extra").valid);
    assert(!ParseDisplayCommand("SET_CAM_MODE").valid);
    assert(ParseDisplayCommand("TOGGLE_CAM_MODE").kind==DisplayCommandKind::ToggleCamera);
    assert(ParseDisplayCommand("TOGGLE_CAM_MODE").valid);
    assert(ParseDisplayCommand("GET_STAT").kind==DisplayCommandKind::None);
    assert(ParseDisplayCommand("GET_DISPLAY_CONTROLS").kind==DisplayCommandKind::Query);
    assert(ParseDisplayCommand("GET_DISPLAY_CONTROLS").valid);
    assert(FormatDisplayControls(-100,0,true)=="DISPLAY_CONTROLS:SHIFT=-100;CAM_MODE=0;CAM_READY=0");
    assert(FormatDisplayControls(100,4,true)=="DISPLAY_CONTROLS:SHIFT=100;CAM_MODE=4;CAM_READY=1");
    assert(FormatDisplayControls(0,2,false)=="DISPLAY_CONTROLS:SHIFT=0;CAM_MODE=2;CAM_READY=0");
    for (int mode=0;mode<=4;++mode) {
        assert(CameraModeAvailable(mode,false,false)==(mode==0));
        assert(CameraModeAvailable(mode,true,false)==(mode==0 || mode==1 || mode==4));
        assert(CameraModeAvailable(mode,false,true)==(mode==0 || mode==2 || mode==3));
        assert(CameraModeAvailable(mode,true,true));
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
    testExactGpuEyeRegions();
    testDisplaySettingsCommand();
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
    // Verify CopyStereoRgba clears exposed strips completely without stale sentinel bytes.
    std::fill(dst.begin(), dst.end(), std::uint8_t{0xAB});
    CopyStereoRgba(dst.data(), src.data(), kStereoWidth, kStereoHeight, kStereoPitch, 60);
    for (int y = 0; y < kEyeHeight; ++y) {
        assert(pixel(dst, 0, y) == 17 && pixel(dst, kEyeWidth - 61, y) == 17);
        for (int x = kEyeWidth - 60; x < kEyeWidth + 60; ++x) assert(dst[std::size_t(y)*kStereoPitch + x*4] == 0 && dst[std::size_t(y)*kStereoPitch + x*4 + 3] == 0);
        assert(pixel(dst, kEyeWidth + 60, y) == 223 && pixel(dst, kStereoWidth - 1, y) == 223);
    }
    // Poison the whole frame and compare every RGBA byte against an
    // independent destination-to-source model, including padding and crop.
    const std::pair<int,int> sizes[] = {{1920,999}, {2400,1201}, {2,1}, {kStereoWidth,kStereoHeight}};
    for (const auto& size : sizes) {
        const int width=size.first, height=size.second, pitch=width*4+32;
        std::vector<std::uint8_t> padded(std::size_t(pitch)*height, 0xCD);
        fillEyes(padded,width,height,pitch);
        for (int shift : {-120,0,120}) {
            std::fill(dst.begin(),dst.end(),std::uint8_t{0xAB});
            CopyStereoRgba(dst.data(),padded.data(),width,height,pitch,shift);
            for (int y=0;y<kEyeHeight;++y) {
                const int sy=y-(kEyeHeight-height)/2;
                for (int x=0;x<kStereoWidth;++x) {
                    const int eye=x/kEyeWidth;
                    const int sx=x%kEyeWidth-(kEyeWidth-width/2)/2-(eye==0?-shift:shift);
                    const std::uint8_t expected=(sy>=0 && sy<height && sx>=0 && sx<width/2)
                        ? static_cast<std::uint8_t>(eye==0?17:223) : 0;
                    const auto offset=std::size_t(y)*kStereoPitch+x*4;
                    assert(dst[offset]==expected && dst[offset+1]==expected &&
                           dst[offset+2]==expected && dst[offset+3]==expected);
                }
            }
        }
    }
    // Verify DrawStereoCamera full-frame clears letterbox bands completely with opaque alpha inside.
    std::fill(dst.begin(), dst.end(), std::uint8_t{0xCD});
    std::vector<std::uint8_t> camAlpha(kCameraRgbaBytes, 50);
    for (std::size_t i = 3; i < camAlpha.size(); i += 4) camAlpha[i] = 17;
    DrawStereoCamera(dst.data(), camAlpha.data(), false);
    assert(pixel(dst, 0, 0) == 0 && dst[3] == 0 && pixel(dst, 2159, 1079) == 0);
    assert(pixel(dst, 540, kCameraFullY) == 50 && dst[std::size_t(kCameraFullY)*kStereoPitch + 540*4 + 3] == 255);
    assert(pixel(dst, 1620, kCameraFullY + kCameraFullHeight - 1) == 50);
    // Verify DrawStereoCamera PIP border on top, bottom, left, right edges and interior.
    CopyStereoRgba(dst.data(), src.data(), kStereoWidth, kStereoHeight, kStereoPitch, 0);
    DrawStereoCamera(dst.data(), camera.data(), true);
    assert(dst[std::size_t(kCameraPipY)*kStereoPitch + (kCameraPipX + 10)*4 + 1] == 242);
    assert(dst[std::size_t(kCameraPipY + kCameraPipHeight - 1)*kStereoPitch + (kCameraPipX + 10)*4 + 2] == 254);
    assert(dst[std::size_t(kCameraPipY + 10)*kStereoPitch + (kCameraPipX + kCameraPipWidth - 1)*4 + 1] == 242);
    assert(dst[std::size_t(kCameraPipY + 10)*kStereoPitch + (kCameraPipX + 10)*4 + 0] == 50);
    std::puts("square stereo: copy, pitch, padding, IPD and camera geometry pass");
}
