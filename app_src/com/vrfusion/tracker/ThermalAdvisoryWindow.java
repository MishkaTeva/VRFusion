package com.vrfusion.tracker;

/** Per-dialog, explicitly sampled numerical thermal advice. No hardware, settings or network access. */
final class ThermalAdvisoryWindow {
    enum Advice { UNKNOWN, WAIT, PENDING, NORMAL, WARM, HOT, CRITICAL, OS_CRITICAL }
    private final ThermalGovernor governor = new ThermalGovernor();
    private long last = -1L;
    private int observed;

    private void reset() {
        governor.reset();
        last = -1L;
        observed = 0;
    }

    Advice observe(PowerDiagnostics.Sample sample, long nowMs) {
        if (sample == null || sample.sampledAtMs < 0L || nowMs < sample.sampledAtMs
                || nowMs - sample.sampledAtMs > ThermalGovernor.MAX_SAMPLE_GAP_MS) {
            reset();
            return Advice.UNKNOWN;
        }
        // A genuine categorical OS critical status is separate evidence, not a fake numeric sensor.
        if (sample.thermal == PowerDiagnostics.Thermal.CRITICAL
                || sample.thermal == PowerDiagnostics.Thermal.EMERGENCY
                || sample.thermal == PowerDiagnostics.Thermal.SHUTDOWN) {
            reset();
            return Advice.OS_CRITICAL;
        }
        if (!sample.advisoryFresh) return Advice.WAIT;
        final long at = sample.sampledAtMs;
        if (last >= 0L) {
            if (at == last) return Advice.WAIT;
            if (at < last || at - last > ThermalGovernor.MAX_SAMPLE_GAP_MS) reset();
            else if (at - last < PowerDiagnostics.ReadGate.MIN_INTERVAL_MS) return Advice.WAIT;
        }
        final boolean validH = sample.headroom != null;
        final boolean validT = sample.temperatureTenthsC != null
                && sample.temperatureTenthsC >= ThermalGovernor.MIN_TEMP_VALID_C10
                && sample.temperatureTenthsC <= ThermalGovernor.MAX_TEMP_VALID_C10;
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
