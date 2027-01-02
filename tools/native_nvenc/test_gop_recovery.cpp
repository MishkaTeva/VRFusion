#include "gop_recovery.h"
#include <cassert>
#include <iostream>
#include <limits>
#include <vector>

using namespace vrfusion_native::gop;
using namespace std::chrono;

static void checkModes() {
    assert(Parse(L"baseline") == Mode::Baseline && Parse(L"long") == Mode::Long);
    for (auto invalid : {L"", L"0", L"off", L"LONG", L"long ", L"infinite", L"1"}) {
        bool refused = false;
        try { (void)Parse(invalid); }
        catch (const std::invalid_argument&) { refused = true; }
        assert(refused);
    }
    assert(!Allowed(Mode::Off, 50, 60));
    for (auto mode : {Mode::Baseline,Mode::Long}) {
        assert(Allowed(mode,5,30) && Allowed(mode,150,120));
        assert(!Allowed(mode,0,60) && !Allowed(mode,4,60) && !Allowed(mode,151,60));
        assert(!Allowed(mode,50,29.99) && !Allowed(mode,50,120.01));
        assert(!Allowed(mode,50,std::numeric_limits<double>::quiet_NaN()));
    }
    // Cover the complete old CLI range, including low rates and ties.
    for (unsigned i = 1000; i <= 120000; ++i) {
        const double fps = i / 1000.;
        const auto original = (std::max)(1u,static_cast<unsigned>(std::lround(fps/4)));
        assert(Frames(Mode::Off,fps) == original);
        if (fps >= 30) {
            assert(Frames(Mode::Baseline,fps) == original);
            assert(Frames(Mode::Long,fps) == i / 1000);
        }
    }
}

static void checkRecovery() {
    Recovery r(7);
    const steady_clock::time_point start{};
    assert(!r.Bind(8,2) && !r.Bind(7,0) && r.Bind(7,2));
    assert(!r.Idle(start + seconds(10)) && !r.Take(7,2));
    assert(r.Complete(7,2,1,start,120,-1,true,false));
    assert(!r.Idle(start + microseconds(499999)));
    assert(r.Idle(start + milliseconds(500)) && r.Idle(start + milliseconds(501)));
    assert(!r.Take(8,2) && !r.Take(7,4));
    const auto first = r.Take(7,2);
    assert(first && first->count == 1 && first->ages == 0);
    assert(first->p95AgeUs == -1 && first->p99AgeUs == -1 && !r.Take(7,2));
    const auto later = start + seconds(1);
    assert(!r.Complete(8,2,2,later,100,10,true,true));
    assert(!r.Complete(7,4,2,later,100,10,true,true));
    assert(!r.Complete(7,2,1,later,100,10,true,true));
    assert(!r.Complete(7,2,2,later,4,10,true,true));
    assert(!r.Complete(7,2,2,later,8388609,10,true,true));
    assert(!r.Take(7,2) && r.Idle(later));
    assert(r.Complete(7,2,2,later,8388608,0,true,true));
    assert(!r.Complete(7,2,3,start,100,20,false,false));
    assert(!r.Idle(later) && r.Idle(start)); // clock reversal cannot authorize a P frame
    assert(r.Bind(7,3) && !r.Bind(7,2));
    assert(!r.Complete(7,3,3,later,100,10,true,false));
    assert(!r.Idle(later + seconds(3)) && !r.Take(7,3));
    assert(r.Bind(7,4) && !r.Idle(later + seconds(3)));
    assert(r.Complete(7,4,4,later,5,1,true,false));
    const auto clean = r.Take(7,4);
    assert(clean && clean->count == 1 && clean->idleIdrs == 0 && clean->p99Bytes == 5);
}

static void checkRollingWindow() {
    Recovery r(9);
    assert(r.Bind(9,2));
    const steady_clock::time_point start{};
    for (unsigned i = 1; i <= 1801; ++i) {
        const auto size = [](unsigned v) { return 100u + (v * 739u) % 4099u; };
        const auto age = [](unsigned v) -> int64_t { return v % 7 ? static_cast<int64_t>((v * 31) % 97) : -1; };
        assert(r.Complete(9,2,i,start + milliseconds(i),size(i),age(i),i%13 == 0,i%26 == 0));
        assert(r.Bind(9,2)); // same-scene rebinding cannot clear the samples
        if (i > 110 && i % 100 != 0 && i != 601 && i != 1801) continue;
        const auto out = r.Take(9,2);
        assert(out && out->lastSeq == i);
        std::vector<uint32_t> bytes;
        std::vector<int64_t> ages;
        unsigned idrs = 0, idle = 0;
        for (auto j = i > 600 ? i - 599 : 1u; j <= i; ++j) {
            bytes.push_back(size(j));
            if (age(j) >= 0) ages.push_back(age(j));
            if (j % 13 == 0) ++idrs;
            if (j % 26 == 0) ++idle;
        }
        std::sort(bytes.begin(),bytes.end());
        std::sort(ages.begin(),ages.end());
        assert(out->count == bytes.size() && out->ages == ages.size());
        assert(out->encoderIdrs == idrs && out->idleIdrs == idle);
        assert(out->p95Bytes == bytes[bytes.size()-1-bytes.size()/20]);
        assert(out->p99Bytes == bytes[bytes.size()-1-bytes.size()/100]);
        assert(out->p95AgeUs == ages[ages.size()-1-ages.size()/20]);
        assert(out->p99AgeUs == ages[ages.size()-1-ages.size()/100]);
    }
}

int main() {
    checkModes();
    checkRecovery();
    checkRollingWindow();
    std::cout << "GOP default parity, idle boundaries, scene resets and 600-AU nearest ranks PASS\n";
}
