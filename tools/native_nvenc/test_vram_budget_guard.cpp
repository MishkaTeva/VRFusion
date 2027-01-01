#include <cassert>
#include <cstdint>
#include <iostream>
#include "vram_budget_guard.h"

static void TestEpochBoundaries() {
    using namespace vrfusion_native;
    VramBudgetGuard guard;
    uint64_t tick = 0;
    auto observe = [&](uint64_t epoch, uint64_t usage, uint64_t budget = 1000) {
        tick += 1000;
        return guard.Observe({budget, usage, tick, VramQueryStatus::Ok, epoch});
    };

    // Scene -> black -> scene. Deadband usage cannot keep a previous
    // epoch's OverBudget warning alive, but a real excess is immediate.
    assert(observe(2, 1001).pressure == VramPressure::OverBudget);
    auto a = observe(3, 900);
    assert(a.pressure == VramPressure::Normal && !a.suggestLowerRenderScale && !a.suppressAutoNetworkBlame);
    assert(observe(3, 1001).pressure == VramPressure::OverBudget);
    assert(observe(4, 900).pressure == VramPressure::Normal);
    assert(observe(5, 1001).pressure == VramPressure::OverBudget);

    // No black sample between two scenes. Epoch identity, not parity,
    // determines whether consecutive observations belong together.
    for (uint64_t epoch : {6u, 8u}) {
        assert(observe(epoch, 950).pressure == VramPressure::Normal);
        assert(observe(epoch, 950).pressure == VramPressure::Normal);
    }
    assert(observe(8, 950).pressure == VramPressure::High);
    assert(observe(8, 900).pressure == VramPressure::High);

    // Keep the session peak budget across transitions, but build a fresh
    // shrink streak and ignore duplicate timestamps within each epoch.
    assert(observe(9, 100, 800).pressure == VramPressure::Normal);
    assert(observe(9, 100, 800).pressure == VramPressure::Normal);
    a = observe(10, 100, 800);
    assert(a.pressure == VramPressure::Normal && a.budgetShrinkPermille == 200);
    assert(guard.Observe({800, 100, tick, VramQueryStatus::Ok, 10}).pressure == VramPressure::Normal);
    assert(observe(10, 100, 800).pressure == VramPressure::Normal);
    assert(observe(10, 100, 800).pressure == VramPressure::Elevated);
    assert(observe(12, 100, 800).pressure == VramPressure::Normal);
}

int main() {
    using namespace vrfusion_native;
    TestEpochBoundaries();

    VramBudgetGuard guard;
    constexpr uint64_t k8Gb = 8ULL * 1024 * 1024 * 1024;
    constexpr uint64_t k4Gb = 4ULL * 1024 * 1024 * 1024;

    // 1. Unavailable / zero budget MUST fail closed to Unknown (never Normal).
    auto a = guard.Observe({k8Gb, 100, 1000, VramQueryStatus::Unavailable});
    assert(a.pressure == VramPressure::Unknown && !a.suggestLowerRenderScale && !a.suppressAutoNetworkBlame);
    a = guard.Observe({0, 0, 2000, VramQueryStatus::Ok});
    assert(a.pressure == VramPressure::Unknown);

    // 2. Small static budget with low local usage is Normal (NOT false over-budget).
    a = guard.Observe({k4Gb, k4Gb / 4, 3000, VramQueryStatus::Ok});
    assert(a.pressure == VramPressure::Normal && a.usagePermille == 250 && a.budgetShrinkPermille == 0);
    assert(!a.suggestLowerRenderScale && !a.suppressAutoNetworkBlame);

    // 3. Dynamic budget shrink (>= 20%) requires 3 consecutive samples -> Elevated (suppress network blame only).
    guard.Reset();
    assert(guard.Observe({k8Gb, k8Gb / 4, 1000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    const uint64_t shrunk = (k8Gb * 75) / 100; // 25% drop
    assert(guard.Observe({shrunk, k8Gb / 4, 2000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(guard.Observe({shrunk, k8Gb / 4, 3000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    a = guard.Observe({shrunk, k8Gb / 4, 4000, VramQueryStatus::Ok});
    assert(a.pressure == VramPressure::Elevated && a.budgetShrinkPermille == 250);
    assert(a.suppressAutoNetworkBlame && !a.suggestLowerRenderScale);

    // Recovery hysteresis: 84% of baseline (16% shrink, inside deadband) stays Elevated.
    const uint64_t deadband = (k8Gb * 84) / 100;
    assert(guard.Observe({deadband, k8Gb / 4, 5000, VramQueryStatus::Ok}).pressure == VramPressure::Elevated);
    assert(guard.Observe({deadband, k8Gb / 4, 6000, VramQueryStatus::Ok}).pressure == VramPressure::Elevated);
    assert(guard.Observe({deadband, k8Gb / 4, 7000, VramQueryStatus::Ok}).pressure == VramPressure::Elevated);
    // Recover above 85% baseline for 3 consecutive samples -> Normal.
    assert(guard.Observe({k8Gb, k8Gb / 4, 8000, VramQueryStatus::Ok}).pressure == VramPressure::Elevated);
    assert(guard.Observe({k8Gb, k8Gb / 4, 9000, VramQueryStatus::Ok}).pressure == VramPressure::Elevated);
    assert(guard.Observe({k8Gb, k8Gb / 4, 10000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);

    // 4. Local high ratio (> 94%) requires 3 consecutive samples -> High (suggestLowerRenderScale).
    const uint64_t highUse = (k8Gb * 95) / 100;
    assert(guard.Observe({k8Gb, highUse, 11000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(guard.Observe({k8Gb, highUse, 12000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    a = guard.Observe({k8Gb, highUse, 13000, VramQueryStatus::Ok});
    assert(a.pressure == VramPressure::High && a.suggestLowerRenderScale && a.suppressAutoNetworkBlame);

    // Deadband (90% >= 88%) holds High.
    const uint64_t midUse = (k8Gb * 90) / 100;
    assert(guard.Observe({k8Gb, midUse, 14000, VramQueryStatus::Ok}).pressure == VramPressure::High);
    assert(guard.Observe({k8Gb, midUse, 15000, VramQueryStatus::Ok}).pressure == VramPressure::High);
    assert(guard.Observe({k8Gb, midUse, 16000, VramQueryStatus::Ok}).pressure == VramPressure::High);

    // 5. Local over-budget enters OverBudget immediately.
    a = guard.Observe({k8Gb, k8Gb + 1024, 17000, VramQueryStatus::Ok});
    assert(a.pressure == VramPressure::OverBudget && a.suggestLowerRenderScale && a.suppressAutoNetworkBlame);

    // 6. Query failure after pressure drops state cleanly back to Unknown.
    a = guard.Observe({0, 0, 18000, VramQueryStatus::Unavailable});
    assert(a.pressure == VramPressure::Unknown && !a.suggestLowerRenderScale && !a.suppressAutoNetworkBlame);

    // 7. Huge uint64 values do not overflow & RatioPermille doesn't prematurely saturate.
    assert(VramBudgetGuard::RatioPermille(4294967ULL, 1ULL) == 4294967000U);
    assert(VramBudgetGuard::RatioPermille(4294968ULL, 1ULL) == UINT32_MAX);
    // Exact boundary: 9400/10000 is NOT > 94%; 9401/10000 IS > 94%!
    static_assert(!VramBudgetGuard::RatioGt(9400, 10000, 940));
    static_assert(VramBudgetGuard::RatioGt(9401, 10000, 940));
    static_assert(!VramBudgetGuard::RatioGe(1999, 10000, 200));
    static_assert(VramBudgetGuard::RatioGe(2000, 10000, 200));
    static_assert(VramBudgetGuard::RatioLt(8799, 10000, 880));
    static_assert(!VramBudgetGuard::RatioLt(8800, 10000, 880));
    a = guard.Observe({UINT64_MAX - 1, UINT64_MAX, 19000, VramQueryStatus::Ok});
    assert(a.pressure == VramPressure::OverBudget && a.usagePermille >= 1000);

    // 8. Duplicate timestamp MUST NOT advance hysteresis streaks; 9401/10000 triggers High!
    VramBudgetGuard dupGuard;
    assert(dupGuard.Observe({10000, 9401, 5000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(dupGuard.Observe({10000, 9401, 5000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(dupGuard.Observe({10000, 9401, 5000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(dupGuard.Observe({10000, 9401, 6000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(dupGuard.Observe({10000, 9401, 7000, VramQueryStatus::Ok}).pressure == VramPressure::High);

    // 9. GPT 124 regressions:
    // (a) Interrupted shrink streak (1000/100 -> 750/100 -> 750/100 -> 1000/950 -> 750/100) stays Normal.
    VramBudgetGuard interruptGuard;
    assert(interruptGuard.Observe({1000, 100, 1000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(interruptGuard.Observe({750, 100, 2000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(interruptGuard.Observe({750, 100, 3000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(interruptGuard.Observe({1000, 950, 4000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(interruptGuard.Observe({750, 100, 5000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(interruptGuard.Observe({750, 100, 6000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(interruptGuard.Observe({750, 100, 7000, VramQueryStatus::Ok}).pressure == VramPressure::Elevated);

    // (b) High (and OverBudget) with shrunk budget requires 3 consecutive calm-usage samples to demote to Elevated.
    VramBudgetGuard demoteGuard;
    assert(demoteGuard.Observe({1000, 100, 1000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(demoteGuard.Observe({1000, 950, 2000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(demoteGuard.Observe({1000, 950, 3000, VramQueryStatus::Ok}).pressure == VramPressure::Normal);
    assert(demoteGuard.Observe({1000, 950, 4000, VramQueryStatus::Ok}).pressure == VramPressure::High);
    assert(demoteGuard.Observe({750, 100, 5000, VramQueryStatus::Ok}).pressure == VramPressure::High);
    assert(demoteGuard.Observe({750, 100, 6000, VramQueryStatus::Ok}).pressure == VramPressure::High);
    // Interrupted by deadband (88% of 750 = 660): resets demote streak!
    assert(demoteGuard.Observe({750, 660, 7000, VramQueryStatus::Ok}).pressure == VramPressure::High);
    assert(demoteGuard.Observe({750, 100, 8000, VramQueryStatus::Ok}).pressure == VramPressure::High);
    assert(demoteGuard.Observe({750, 100, 9000, VramQueryStatus::Ok}).pressure == VramPressure::High);
    assert(demoteGuard.Observe({750, 100, 10000, VramQueryStatus::Ok}).pressure == VramPressure::Elevated);

    // Same check from OverBudget with shrunk budget: 3 consecutive calm-usage samples.
    assert(demoteGuard.Observe({750, 751, 11000, VramQueryStatus::Ok}).pressure == VramPressure::OverBudget);
    assert(demoteGuard.Observe({750, 100, 12000, VramQueryStatus::Ok}).pressure == VramPressure::OverBudget);
    assert(demoteGuard.Observe({750, 100, 13000, VramQueryStatus::Ok}).pressure == VramPressure::OverBudget);
    assert(demoteGuard.Observe({750, 100, 14000, VramQueryStatus::Ok}).pressure == VramPressure::Elevated);

    // (c) Pure integer RatioPermille: (UINT64_MAX - 1) / UINT64_MAX truncates to 999 (never rounds to 1000).
    static_assert(VramBudgetGuard::RatioPermille(UINT64_MAX - 1, UINT64_MAX) == 999U);
    static_assert(VramBudgetGuard::RatioPermille(UINT64_MAX, UINT64_MAX) == 1000U);
    static_assert(VramBudgetGuard::RatioPermille(UINT64_MAX, UINT64_MAX - 1) == 1000U);
    static_assert(VramBudgetGuard::RatioPermille(UINT64_MAX - 1000, UINT64_MAX) == 999U);
    static_assert(VramBudgetGuard::RatioPermille(0, UINT64_MAX) == 0U);
    assert(VramBudgetGuard::RatioPermille(UINT64_MAX - 1, UINT64_MAX) == 999U);

    std::cout << "VRAM_BUDGET_GUARD_PASS\n";
    return 0;
}
