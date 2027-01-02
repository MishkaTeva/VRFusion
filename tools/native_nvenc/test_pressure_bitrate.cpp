#include "pressure_bitrate.h"
#include <cassert>
#include <iostream>
#include <limits>
#include <string>

using namespace vrfusion_native::pressure;

// Each synthetic trace is wall-clock time in microseconds, not a sleep.
struct Trace {
    SendWindow window;
    int64_t tick = 0;
    uint64_t seq = 0;
    unsigned Run(unsigned count, int64_t writeUs, uint64_t epoch = 2,
                 int64_t step = 40000, double fps = 60) {
        unsigned triggers = 0;
        for (unsigned i = 0; i < count; ++i) {
            if (window.Observe(epoch, ++seq, fps, {tick, tick + step, writeUs})) ++triggers;
            tick += step;
        }
        return triggers;
    }
};

int main() {
    for (const auto* invalid : {L"", L"0", L"4", L"05", L"150", L"154", L"1000",
                                L"5 ", L" 5", L"+5", L"-5", L"5.0", L"1e1", L"5x"})
        assert(!ParseTarget(invalid));
    for (unsigned i = 5; i < 150; ++i) assert(ParseTarget(std::to_wstring(i)) == i);
    assert(Allowed(6,5,30) && Allowed(150,149,120));
    assert(!Allowed(0,5,60) && !Allowed(5,5,60) && !Allowed(10,11,60));
    assert(!Allowed(151,5,60) && !Allowed(10,0,60) && !Allowed(10,4,60));
    assert(!Allowed(10,5,29.99) && !Allowed(10,5,120.01));
    assert(!Allowed(10,5,std::numeric_limits<double>::quiet_NaN()));

    // Same AU cadence. Changing only the portion spent inside send() must
    // distinguish an overloaded encoder/guard from sustained write stalls.
    Trace normal, slow, edge;
    assert(!normal.Run(200, 200));
    assert(!slow.Run(49, 20000) && slow.Run(1, 20000) == 1);
    assert(!edge.Run(100, 19999)); // just below 50% duty cycle
    Trace withinBudget;
    assert(!withinBudget.Run(100, 25000, 2, 40000, 30)); // no frame-budget overrun
    for (double fps : {30., 59.94, 60., 90., 120.}) {
        Trace pressure;
        assert(pressure.Run(50, 35000, 2, 40000, fps) == 1);
    }
    Trace burst;
    for (int i = 0; i < 4; ++i) {
        // A single large AU every second, followed by fast writes.
        assert(!burst.Run(1, 400000, 2, 400000));
        assert(!burst.Run(15, 10000));
    }
    Trace intermittent;
    assert(!intermittent.Run(25, 30000));
    assert(!intermittent.Run(25, 10));
    assert(!intermittent.Run(25, 30000));
    assert(intermittent.Run(25, 30000) == 1);

    Trace switched;
    assert(!switched.Run(49, 30000));
    assert(!switched.Run(49, 30000, 4));
    assert(!switched.Run(100, 30000, 5));
    assert(!switched.Run(49, 30000, 6));
    switched.tick += 250001;
    assert(!switched.Run(49, 30000, 6));
    assert(switched.Run(1, 30000, 6) == 1);

    // Invalid timing, duplicate/reversed sequence and standby interrupt
    // continuity. Even the next full window alone cannot activate a change.
    for (int test = 0; test < 10; ++test) {
        Trace t;
        assert(!t.Run(25, 30000));
        WriteSample sample{t.tick, t.tick + 40000, 30000};
        auto seq = ++t.seq;
        uint64_t epoch = 2;
        switch (test) {
        case 0: --seq; break;
        case 1: seq = 1; break;
        case 2: seq = 0; break;
        case 3: epoch = 0; break;
        case 4: sample.startUs = -1; break;
        case 5: --sample.startUs; break;
        case 6: sample.endUs = t.tick - 1; break;
        case 7: sample.writeUs = 40001; break;
        case 8: sample.writeUs = -1; break;
        case 9: sample.endUs = t.tick + 500000; break;
        }
        assert(!t.window.Observe(epoch, seq, 60, sample));
        t.tick += 40000;
        assert(!t.Run(49, 30000));
        assert(t.Run(1, 30000) == 1);
    }
    std::cout << "Pressure bitrate CPU traces: thresholds, A/B, epoch, gaps and invalid evidence PASS\n";
}
