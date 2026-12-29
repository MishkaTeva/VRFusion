#include "system_menu_chord.h"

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

    std::cout << "SYSTEM_MENU_CHORD_PASS\n";
    return 0;
}
