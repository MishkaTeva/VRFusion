#include "system_menu_chord.h"

// Keep test assertions active in optimized builds too.
#ifdef NDEBUG
#undef NDEBUG
#endif
#include <cassert>
#include <iostream>

int main() {
    using namespace vrfusion;

    // 1. Disabled never opens menu or suppresses ordinary connected input.
    {
        SystemMenuChord m;
        auto d = m.Evaluate({false, true, false, 100, true, true, true});
        assert(!d.menuOpen && !d.suppressGameInput && !d.entered);
        // Disconnected still fails closed.
        d = m.Evaluate({false, false, false, 200, false, false, false});
        assert(d.suppressGameInput);
    }

    // 2. Chord toggles only after >=600 ms hold, suppresses game input during hold/menu/exit-release.
    {
        SystemMenuChord m;
        auto d = m.Evaluate({true, true, false, 100, true, true, true});
        assert(!d.menuOpen && d.suppressGameInput && !d.entered);

        // Short release cancels without opening.
        d = m.Evaluate({true, true, false, 500, false, false, false});
        assert(!d.menuOpen && !d.suppressGameInput);

        // Full 600 ms hold opens menu once (holding longer must NOT immediately close it).
        m.Evaluate({true, true, false, 1000, true, true, false});
        assert(!m.Evaluate({true, true, false, 1300, true, true, false}).menuOpen);
        d = m.Evaluate({true, true, false, 1599, true, true, false});
        assert(!d.menuOpen && d.suppressGameInput);
        d = m.Evaluate({true, true, false, 1600, true, true, false});
        assert(d.menuOpen && d.entered && d.suppressGameInput);
        assert(m.Evaluate({true, true, false, 2000, true, true, true}).menuOpen);
        d = m.Evaluate({true, true, false, 2400, true, true, true});
        assert(d.menuOpen && !d.exited && d.suppressGameInput);

        // Release, then hold again for 600 ms to exit -> waits for clean neutral release!
        m.Evaluate({true, true, false, 2600, false, false, true});
        m.Evaluate({true, true, false, 2700, true, true, true});
        assert(m.Evaluate({true, true, false, 3000, true, true, true}).menuOpen);
        d = m.Evaluate({true, true, false, 3300, true, true, true});
        assert(!d.menuOpen && d.exited && d.waitingForRelease && d.suppressGameInput);

        // Still holding a game trigger -> stays suppressed!
        d = m.Evaluate({true, true, false, 3400, false, false, true});
        assert(!d.menuOpen && d.waitingForRelease && d.suppressGameInput);

        // Full neutral release clears barrier cleanly.
        d = m.Evaluate({true, true, false, 3500, false, false, false});
        assert(!d.menuOpen && !d.waitingForRelease && !d.suppressGameInput);
    }

    // 3. Disconnect, stop, stale gap, or backward clock close menu & require neutral frame.
    {
        SystemMenuChord m;
        m.Evaluate({true, true, false, 100, true, true, false});
        assert(!m.Evaluate({true, true, false, 400, true, true, false}).menuOpen);
        assert(m.Evaluate({true, true, false, 700, true, true, false}).menuOpen);
        auto dc = m.Evaluate({true, false, false, 750, false, false, false});
        assert(!dc.menuOpen && dc.exited && dc.waitingForRelease && dc.suppressGameInput);

        // Reconnect with held trigger remains suppressed until neutral.
        assert(m.Evaluate({true, true, false, 800, false, false, true}).suppressGameInput);
        assert(!m.Evaluate({true, true, false, 850, false, false, false}).suppressGameInput);

        // Stale gap (> 500 ms) also enforces neutral barrier.
        assert(m.Evaluate({true, true, false, 2000, false, false, true}).suppressGameInput);
        assert(!m.Evaluate({true, true, false, 2050, false, false, false}).suppressGameInput);
    }

    // 4. Codex 409/410: reconnect with held Back+Start must NOT reopen menu before neutral release.
    {
        SystemMenuChord m;
        m.Evaluate({true, true, false, 100, true, true, false});
        assert(!m.Evaluate({true, true, false, 400, true, true, false}).menuOpen);
        assert(m.Evaluate({true, true, false, 700, true, true, false}).menuOpen);
        auto dc = m.Evaluate({true, false, false, 750, true, true, false});
        assert(!dc.menuOpen && dc.exited && dc.waitingForRelease && dc.suppressGameInput);
        for (uint64_t ts : {800ULL, 1100ULL, 1400ULL}) {
            auto held = m.Evaluate({true, true, false, ts, true, true, false});
            assert(!held.menuOpen && !held.entered && held.waitingForRelease && held.suppressGameInput);
        }
        // Neutral frame clears barrier cleanly.
        auto clear = m.Evaluate({true, true, false, 1500, false, false, false});
        assert(!clear.menuOpen && !clear.waitingForRelease && !clear.suppressGameInput);
    }
    // 5. Codex 409/410: disabling enabled from open menu preserves barrier until release; then transparent.
    {
        SystemMenuChord m;
        m.Evaluate({true, true, false, 100, true, true, false});
        assert(!m.Evaluate({true, true, false, 400, true, true, false}).menuOpen);
        assert(m.Evaluate({true, true, false, 700, true, true, false}).menuOpen);
        auto d1 = m.Evaluate({false, true, false, 750, false, false, true});
        assert(!d1.menuOpen && d1.exited && d1.waitingForRelease && d1.suppressGameInput);
        auto d2 = m.Evaluate({false, true, false, 800, false, false, true});
        assert(!d2.menuOpen && !d2.exited && d2.waitingForRelease && d2.suppressGameInput);
        auto rel = m.Evaluate({false, true, false, 850, false, false, false});
        assert(!rel.menuOpen && !rel.waitingForRelease && !rel.suppressGameInput);
        // Once released, disabled mode stays completely transparent even on held trigger.
        auto pass = m.Evaluate({false, true, false, 900, false, false, true});
        assert(!pass.menuOpen && !pass.waitingForRelease && !pass.suppressGameInput);
    }
    // 6. A rollback or stale gap while disabling must not masquerade as clean release.
    for (uint64_t invalidTs : {600ULL, 1201ULL}) {
        SystemMenuChord m;
        m.Evaluate({true, true, false, 100, true, true, false});
        assert(!m.Evaluate({true, true, false, 400, true, true, false}).menuOpen);
        assert(m.Evaluate({true, true, false, 700, true, true, false}).menuOpen);
        auto invalid = m.Evaluate({false, true, false, invalidTs, false, false, false});
        assert(!invalid.menuOpen && invalid.exited && invalid.waitingForRelease && invalid.suppressGameInput);
        auto held = m.Evaluate({false, true, false, invalidTs + 1, false, false, true});
        assert(held.waitingForRelease && held.suppressGameInput);
        auto clean = m.Evaluate({false, true, false, invalidTs + 2, false, false, false});
        assert(!clean.waitingForRelease && !clean.suppressGameInput);
        assert(!m.Evaluate({false, true, false, invalidTs + 3, false, false, true}).suppressGameInput);
    }
    // 7. While disabled but blocked, validate against the latest valid held frame.
    for (uint64_t invalidTs : {799ULL, 1301ULL}) {
        SystemMenuChord m;
        m.Evaluate({true, true, false, 100, true, true, false});
        assert(!m.Evaluate({true, true, false, 400, true, true, false}).menuOpen);
        assert(m.Evaluate({true, true, false, 700, true, true, false}).menuOpen);
        assert(m.Evaluate({false, true, false, 750, false, false, true}).waitingForRelease);
        assert(m.Evaluate({false, true, false, 800, false, false, true}).waitingForRelease);
        const auto invalid = m.Evaluate({false, true, false, invalidTs, false, false, false});
        assert(!invalid.exited && invalid.waitingForRelease && invalid.suppressGameInput);
        assert(m.Evaluate({true, true, false, invalidTs + 1, true, true, true}).waitingForRelease);
        const auto clean = m.Evaluate({true, true, false, invalidTs + 2, false, false, false});
        assert(!clean.waitingForRelease && !clean.suppressGameInput);
        const auto start = invalidTs + 3;
        assert(!m.Evaluate({true, true, false, start, true, true, false}).menuOpen);
        assert(!m.Evaluate({true, true, false, start + 300, true, true, false}).menuOpen);
        assert(m.Evaluate({true, true, false, start + 600, true, true, false}).entered);
    }
    std::cout << "SYSTEM_MENU_CHORD_PASS\n";
    return 0;
}
