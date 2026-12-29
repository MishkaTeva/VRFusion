#include "reading_aid_policy.h"

#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <cmath>
#include <iostream>
#include <limits>

namespace {
bool near(double a, double b, double eps = 1e-6) {
    return std::fabs(a - b) <= eps;
}
} // namespace

int main() {
    using namespace vrfusion;

    // 1. FocusZoom: disabled, non-SDR (HDR/DV), disconnected, or invalid tracking stays exact 1.0x.
    {
        FocusZoomPolicy p;
        FocusZoomInput base{true, true, true, true, true, 100, 1.6, 0.1};
        auto off = base; off.enabled = false;
        assert(p.Evaluate(off).zoom == 1.0 && !p.IsActive());
        auto hdr = base; hdr.sdrActive = false;
        assert(p.Evaluate(hdr).zoom == 1.0 && !p.IsActive());
        auto dc = base; dc.connected = false;
        assert(p.Evaluate(dc).zoom == 1.0 && !p.IsActive());
        auto lost = base; lost.trackingValid = false;
        assert(p.Evaluate(lost).zoom == 1.0 && !p.IsActive());
    }

    // 2. FocusZoom: clamps zoom to [1.3, 1.8], releases cleanly on button up.
    {
        FocusZoomPolicy p;
        assert(near(p.Evaluate({true, true, true, true, true, 100, 0.5, 0.0}).zoom, 1.3));
        assert(near(p.Evaluate({true, true, true, true, true, 200, 3.0, 0.0}).zoom, 1.8));
        assert(p.IsActive());
        auto rel = p.Evaluate({true, false, true, true, true, 300, 1.5, 0.0});
        assert(rel.zoom == 1.0 && !rel.active && !p.IsActive());
    }

    // 3. FocusZoom: fast head motion or 10 s timeout cancels & latches out until release + re-press.
    {
        FocusZoomPolicy p;
        assert(p.Evaluate({true, true, true, true, true, 100, 1.5, 0.1}).active);
        auto fast = p.Evaluate({true, true, true, true, true, 150, 1.5, 1.5});
        assert(fast.zoom == 1.0 && !fast.active && fast.releasedBySafety);
        // Holding still pressed after cancel must NOT re-enable zoom.
        assert(!p.Evaluate({true, true, true, true, true, 200, 1.5, 0.0}).active);
        // Release then press re-enables cleanly.
        assert(!p.Evaluate({true, false, true, true, true, 250, 1.5, 0.0}).active);
        assert(p.Evaluate({true, true, true, true, true, 300, 1.5, 0.0}).active);
        auto timedOut = p.Evaluate({true, true, true, true, true, 300 + FocusZoomPolicy::kMaxHoldMs, 1.5, 0.0});
        assert(!timedOut.active && timedOut.releasedBySafety && timedOut.zoom == 1.0);
        assert(!p.Evaluate({true, true, true, true, true, 400 + FocusZoomPolicy::kMaxHoldMs, 1.5, 0.0}).active);
    }

    // Neither a held button nor a synthetic release may rearm after cancellation.
    for (int reason = 0; reason < 6; ++reason) {
        FocusZoomPolicy p;
        FocusZoomInput in{true, true, true, true, true, 100, 1.5, 0.0};
        assert(p.Evaluate(in).active);
        auto bad = in;
        switch (reason) {
        case 0: bad.trackingValid = false; break;
        case 1: bad.connected = false; bad.holdPressed = false; break;
        case 2: bad.sdrActive = false; break;
        case 3: bad.timestampMs = 90; break;
        case 4: bad.headAngularSpeedRadS = std::numeric_limits<double>::quiet_NaN(); break;
        case 5: bad.enabled = false; break;
        }
        const auto cancelled = p.Evaluate(bad);
        assert(cancelled.releasedBySafety && !cancelled.active && cancelled.zoom == 1.0);
        bad.connected = false;
        bad.holdPressed = false;
        assert(!p.Evaluate(bad).releasedBySafety);
        in.timestampMs = 120;
        assert(!p.Evaluate(in).active && !p.IsActive());
        in.holdPressed = false;
        ++in.timestampMs;
        assert(!p.Evaluate(in).active);
        in.holdPressed = true;
        ++in.timestampMs;
        assert(p.Evaluate(in).active);
    }

    // 4. ReadingLock: opt-in flat-reading only, holds micro-jitter, tapers smoothly, releases on turn.
    {
        ReadingLockPolicy r;
        assert(!r.Evaluate({false, true, true, 0.2, 1.0}).holdAnchor);
        assert(!r.Evaluate({true, false, true, 0.2, 1.0}).holdAnchor);
        assert(!r.Evaluate({true, true, false, 0.2, 1.0}).holdAnchor);

        auto hold = r.Evaluate({true, true, true, 0.3, 1.0});
        assert(hold.holdAnchor && near(hold.damping, 1.0) && r.IsLocked());

        // Mid-transition band (0.6..1.8 deg): releases anchor with smooth damping.
        auto mid = r.Evaluate({true, true, true, 1.2, 1.0});
        assert(!mid.holdAnchor && near(mid.damping, 0.5, 1e-6) && r.IsLocked());

        // Deliberate turn (>= 1.8 deg or > 6 deg/s) drops lock immediately.
        auto turn = r.Evaluate({true, true, true, 2.0, 1.0});
        assert(!turn.holdAnchor && turn.damping == 0.0 && !r.IsLocked());

        assert(r.Evaluate({true, true, true, 0.2, 0.5}).holdAnchor);
        auto fast = r.Evaluate({true, true, true, 0.2, 8.0});
        assert(!fast.holdAnchor && !r.IsLocked());

        assert(!r.Evaluate({true, true, true, std::numeric_limits<double>::quiet_NaN(), 0.0}).holdAnchor);
    }

    std::cout << "READING_AID_POLICY_PASS\n";
    return 0;
}
