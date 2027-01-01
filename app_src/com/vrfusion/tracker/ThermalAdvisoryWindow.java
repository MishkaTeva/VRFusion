package com.vrfusion.tracker;

/** Per-dialog, explicitly sampled numerical or categorical Android thermal advice.
 * No hardware, settings or network access. */
final class ThermalAdvisoryWindow {
    enum Advice { UNKNOWN, WAIT, PENDING, NORMAL, WARM, HOT, OS_SEVERE, CRITICAL, OS_CRITICAL }
    private final ThermalGovernor governor = new ThermalGovernor();
    private long last = -1L;
    private long lastNow = -1L, lastSampled = -1L;
    private int observed;

    private void reset() {
        governor.reset();
        last = -1L;
        observed = 0;
    }

    Advice observe(PowerDiagnostics.Sample sample, long nowMs) {
        // Reset the numerical window, not the dialog's observation chronology.
        // A regressing clock must not let old numeric or OS evidence reappear.
        if (nowMs < 0L || nowMs < lastNow) {
            reset();
            return Advice.UNKNOWN;
        }
        lastNow = nowMs;
        if (sample == null || sample.sampledAtMs < 0L || nowMs < sample.sampledAtMs) {
            reset();
            return Advice.UNKNOWN;
        }
        final long at = sample.sampledAtMs;
        if (at < lastSampled) return Advice.UNKNOWN;
        if (nowMs - at > ThermalGovernor.MAX_SAMPLE_GAP_MS) {
            lastSampled = at;
            reset();
            return Advice.UNKNOWN;
        }
        if (at == lastSampled) return Advice.WAIT;
        lastSampled = at;
        // A genuine categorical OS critical status is separate evidence, not a fake numeric sensor.
        if (sample.thermal == PowerDiagnostics.Thermal.CRITICAL
                || sample.thermal == PowerDiagnostics.Thermal.EMERGENCY
                || sample.thermal == PowerDiagnostics.Thermal.SHUTDOWN) {
            reset();
            return Advice.OS_CRITICAL;
        }
        final boolean validH = sample.headroom != null;
        final boolean validT = sample.temperatureTenthsC != null
                && sample.temperatureTenthsC >= ThermalGovernor.MIN_TEMP_VALID_C10
                && sample.temperatureTenthsC <= ThermalGovernor.MAX_TEMP_VALID_C10;
        // The global read gate limits repeated headroom API calls; it does
        // not erase this explicit snapshot's independently read battery
        // temperature. Never tell the user to wait on a new critical value.
        // Headroom is already absent on samples that did not acquire the gate.
        final boolean critical = (validH && sample.headroom >= ThermalGovernor.ENTER_CRIT_HEADROOM)
                || (validT && sample.temperatureTenthsC >= ThermalGovernor.ENTER_CRIT_TEMP_C10);
        // A genuine OS SEVERE observation must not be hidden by the numeric
        // sampling cooldown (or contradicted by a previous NORMAL window).
        // Current numeric critical still outranks this categorical warning;
        // OS critical and higher were handled before any numeric evidence.
        if (!critical && sample.thermal == PowerDiagnostics.Thermal.SEVERE) {
            reset();
            return Advice.OS_SEVERE;
        }
        if (!critical && !sample.advisoryFresh) return Advice.WAIT;
        if (last >= 0L) {
            if (at - last > ThermalGovernor.MAX_SAMPLE_GAP_MS) reset();
            else if (!critical && at - last < PowerDiagnostics.ReadGate.MIN_INTERVAL_MS) return Advice.WAIT;
        }
        if (!validH && !validT) {
            reset();
            return Advice.UNKNOWN;
        }
        last = at;
        observed = Math.min(ThermalGovernor.CONSECUTIVE_ENTER, observed + 1);
        // No codec observation in the local power snapshot. Pass neutral to the thermal-only
        // helper and do not expose its codec field as evidence or claim codec stability.
        ThermalGovernor.Decision d = governor.observe(new ThermalGovernor.Sample(validH,
                validH ? sample.headroom : 0.0f, validT,
                validT ? sample.temperatureTenthsC : 0, true, at));
        if (d.level == ThermalGovernor.Level.CRITICAL) return Advice.CRITICAL;
        if (observed < ThermalGovernor.CONSECUTIVE_ENTER) return Advice.PENDING;
        switch (d.level) {
            case NORMAL: return Advice.NORMAL;
            case WARM: return Advice.WARM;
            case HOT: return Advice.HOT;
            default: return Advice.UNKNOWN;
        }
    }
}
