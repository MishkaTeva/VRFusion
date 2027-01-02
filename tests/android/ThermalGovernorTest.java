package com.vrfusion.tracker;

public class ThermalGovernorTest {
    public static void main(String[] args) {
        ThermalGovernor g = new ThermalGovernor();

        // 1. Missing/invalid telemetry fails closed to UNKNOWN (never falsely NORMAL).
        ThermalGovernor.Decision d = g.observe(null);
        eq(d.level, ThermalGovernor.Level.UNKNOWN, "null -> UNKNOWN");
        d = g.observe(new ThermalGovernor.Sample(true, Float.NaN, true, 9999, true, 1000L));
        eq(d.level, ThermalGovernor.Level.UNKNOWN, "invalid sensors -> UNKNOWN");
        if (d.thermalLimited) throw new AssertionError("UNKNOWN must not claim thermalLimited");

        // 2. First valid cool sample initializes NORMAL.
        d = g.observe(new ThermalGovernor.Sample(true, 0.40f, true, 320, true, 2000L));
        eq(d.level, ThermalGovernor.Level.NORMAL, "cool -> NORMAL");
        eq(d.action, ThermalGovernor.Action.NONE, "cool -> NONE");

        // 3. Escalation to WARM requires 3 consecutive samples (hysteresis).
        eq(g.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 3000L)).level, ThermalGovernor.Level.NORMAL, "warm 1");
        eq(g.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 4000L)).level, ThermalGovernor.Level.NORMAL, "warm 2");
        d = g.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 5000L));
        eq(d.level, ThermalGovernor.Level.WARM, "warm 3");
        eq(d.action, ThermalGovernor.Action.ADVISORY_REDUCE_BITRATE, "warm action");

        // 4. Deadband (0.70 between 0.65 exit and 0.75 enter) holds WARM even after 5 samples.
        for (int i = 0; i < 5; i++) {
            eq(g.observe(new ThermalGovernor.Sample(true, 0.70f, true, 360, true, 6000L + i * 1000L)).level,
                    ThermalGovernor.Level.WARM, "deadband holds WARM");
        }

        // 5. Recovery to NORMAL depends strictly on thermal sensors; unstable codec surfaces separately.
        for (int i = 0; i < 3; i++) {
            eq(g.observe(new ThermalGovernor.Sample(true, 0.50f, true, 340, true, 12000L + i * 1000L)).level,
                    ThermalGovernor.Level.WARM, "recover " + (i + 1));
        }
        d = g.observe(new ThermalGovernor.Sample(true, 0.50f, true, 340, false, 15000L));
        eq(d.level, ThermalGovernor.Level.NORMAL, "cool sensor recovers even if codec unstable");
        eq(d.thermalLimited, false, "recovered NORMAL is not thermalLimited");
        eq(d.codecAdvisory, true, "unstable codec still surfaced as advisory");
        eq(d.action, ThermalGovernor.Action.ADVISORY_CHECK_CODEC, "NORMAL + unstable codec -> ADVISORY_CHECK_CODEC");

        // 6. Battery temperature alone escalates to HOT after 3 samples.
        eq(g.observe(new ThermalGovernor.Sample(false, 0.0f, true, 440, true, 20000L)).level, ThermalGovernor.Level.NORMAL, "hot temp 1");
        eq(g.observe(new ThermalGovernor.Sample(false, 0.0f, true, 440, true, 21000L)).level, ThermalGovernor.Level.NORMAL, "hot temp 2");
        d = g.observe(new ThermalGovernor.Sample(false, 0.0f, true, 440, true, 22000L));
        eq(d.level, ThermalGovernor.Level.HOT, "hot temp 3");
        eq(d.action, ThermalGovernor.Action.ADVISORY_LOWER_FPS_TIER, "hot action");
        eq(d.codecAdvisory, false, "stable codec -> no codec advisory");

        // 7. Critical headroom enters CRITICAL immediately; unstable codec keeps thermal priority + flag.
        d = g.observe(new ThermalGovernor.Sample(true, 1.05f, true, 440, false, 23000L));
        eq(d.level, ThermalGovernor.Level.CRITICAL, "immediate CRITICAL");
        eq(d.action, ThermalGovernor.Action.ADVISORY_PAUSE_OR_COOL, "critical action");
        eq(d.thermalLimited, true, "CRITICAL is thermalLimited");
        eq(d.codecAdvisory, true, "unstable codec flagged even during CRITICAL");

        // 8. Sensor loss after CRITICAL resets cleanly to UNKNOWN (no sticky stale lock).
        d = g.observe(new ThermalGovernor.Sample(false, 0.0f, false, 0, true, 24000L));
        eq(d.level, ThermalGovernor.Level.UNKNOWN, "lost sensors -> UNKNOWN");
        eq(d.codecAdvisory, false, "stable codec during sensor loss");

        // 9. Codex 122: duplicate timestamps MUST NOT advance streak; WARM,WARM,HOT -> WARM (not HOT)!
        ThermalGovernor g2 = new ThermalGovernor();
        eq(g2.observe(new ThermalGovernor.Sample(true, 0.40f, true, 320, true, 1000L)).level, ThermalGovernor.Level.NORMAL, "init NORMAL");
        eq(g2.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 2000L)).level, ThermalGovernor.Level.NORMAL, "dup warm 1");
        eq(g2.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 2000L)).level, ThermalGovernor.Level.NORMAL, "dup warm ignored");
        eq(g2.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 2000L)).level, ThermalGovernor.Level.NORMAL, "dup warm ignored 2");
        eq(g2.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 3000L)).level, ThermalGovernor.Level.NORMAL, "warm 2");
        // Single HOT after WARM,WARM escalates to WARM (3 warm+ samples), NEVER skips to HOT!
        eq(g2.observe(new ThermalGovernor.Sample(true, 0.95f, true, 360, true, 4000L)).level, ThermalGovernor.Level.WARM, "WARM,WARM,HOT -> WARM");
        eq(g2.observe(new ThermalGovernor.Sample(true, 0.95f, true, 360, true, 5000L)).level, ThermalGovernor.Level.WARM, "hot 2 holds WARM");
        eq(g2.observe(new ThermalGovernor.Sample(true, 0.95f, true, 360, true, 6000L)).level, ThermalGovernor.Level.HOT, "hot 3 enters HOT");

        // 10. GPT 124: codecStable=false alone with cool sensors (0.40, 32°C x3) MUST NOT claim thermalLimited/WARM.
        ThermalGovernor g3 = new ThermalGovernor();
        for (int i = 0; i < 4; i++) {
            d = g3.observe(new ThermalGovernor.Sample(true, 0.40f, true, 320, false, 1000L + i * 1000L));
            eq(d.level, ThermalGovernor.Level.NORMAL, "cool+unstable stays NORMAL #" + i);
            eq(d.thermalLimited, false, "cool+unstable not thermalLimited #" + i);
            eq(d.codecAdvisory, true, "cool+unstable sets codecAdvisory #" + i);
            eq(d.action, ThermalGovernor.Action.ADVISORY_CHECK_CODEC, "cool+unstable action #" + i);
        }

        // Duplicate timestamp must not flip codecAdvisory either.
        d = g3.observe(new ThermalGovernor.Sample(true, 0.40f, true, 320, true, 4000L));
        eq(d.codecAdvisory, true, "dup timestamp keeps previous codecAdvisory");

        // 11. GPT 124: negative and extreme timestamps fail closed / remain overflow-safe.
        eq(g3.observe(new ThermalGovernor.Sample(true, 0.40f, true, 320, true, -1L)).level, ThermalGovernor.Level.UNKNOWN, "negative ts -> UNKNOWN");
        eq(g3.observe(new ThermalGovernor.Sample(true, 0.40f, true, 320, true, Long.MIN_VALUE)).level, ThermalGovernor.Level.UNKNOWN, "MIN_VALUE ts -> UNKNOWN");
        eq(g3.observe(new ThermalGovernor.Sample(true, 0.40f, true, 320, true, 0L)).level, ThermalGovernor.Level.UNKNOWN, "rollback cannot reopen old time");
        g3.reset(); // new explicit observation owner
        eq(g3.observe(new ThermalGovernor.Sample(true, 0.40f, true, 320, true, 0L)).level, ThermalGovernor.Level.NORMAL, "new owner ts=0 -> NORMAL");
        eq(g3.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 1000L)).level, ThermalGovernor.Level.NORMAL, "warm 1 before huge gap");
        eq(g3.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, 2000L)).level, ThermalGovernor.Level.NORMAL, "warm 2 before huge gap");
        eq(g3.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, Long.MAX_VALUE)).level, ThermalGovernor.Level.NORMAL, "huge gap to MAX_VALUE resets streak");
        // Duplicate at MAX_VALUE stays ignored.
        eq(g3.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, Long.MAX_VALUE)).level, ThermalGovernor.Level.NORMAL, "dup MAX_VALUE ignored");
        // Near-MAX_VALUE 1000ms progression without overflow.
        ThermalGovernor g4 = new ThermalGovernor();
        eq(g4.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, Long.MAX_VALUE - 3000L)).level, ThermalGovernor.Level.NORMAL, "near max 1");
        eq(g4.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, Long.MAX_VALUE - 2000L)).level, ThermalGovernor.Level.NORMAL, "near max 2");
        eq(g4.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, Long.MAX_VALUE - 1000L)).level, ThermalGovernor.Level.WARM, "near max 3 enters WARM");
        eq(g4.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, Long.MAX_VALUE)).level, ThermalGovernor.Level.WARM, "near max 4 stays WARM");
        // Wraparound to negative fails closed to UNKNOWN.
        eq(g4.observe(new ThermalGovernor.Sample(true, 0.80f, true, 360, true, Long.MIN_VALUE)).level, ThermalGovernor.Level.UNKNOWN, "wraparound -> UNKNOWN");
        eq(g4.observe(new ThermalGovernor.Sample(true, 1.1f, true, 460, true, Long.MAX_VALUE-1)).level,
                ThermalGovernor.Level.UNKNOWN, "old critical must not revive evidence");
        eq(g4.observe(new ThermalGovernor.Sample(true, 1.1f, true, 460, true, Long.MAX_VALUE)).level,
                ThermalGovernor.Level.UNKNOWN, "duplicate cannot revive invalidated evidence");
        ThermalGovernor g5 = new ThermalGovernor();
        eq(g5.observe(new ThermalGovernor.Sample(false, 0f, false, 0, true, 1000)).level,
                ThermalGovernor.Level.UNKNOWN, "invalid sample consumed");
        eq(g5.observe(new ThermalGovernor.Sample(true, 1.1f, true, 460, true, 1000)).level,
                ThermalGovernor.Level.UNKNOWN, "replayed invalid sample cannot become critical");
        eq(g5.observe(new ThermalGovernor.Sample(true, 1.1f, true, 460, true, 1001)).level,
                ThermalGovernor.Level.CRITICAL, "fresh critical still immediate");

        // RED before this fix: one headroom CRITICAL followed by 12 cool
        // battery-only readings was interpreted as recovery all the way to NORMAL.
        ThermalGovernor lostH = new ThermalGovernor();
        eq(lostH.observe(new ThermalGovernor.Sample(true, 1.10f, true, 330, true, 1000)).level,
                ThermalGovernor.Level.CRITICAL, "headroom critical warning");
        long at = 1000;
        for (int i = 0; i < 12; i++) {
            at += 10000;
            eq(lostH.observe(new ThermalGovernor.Sample(false, 0f, true, 330, true, at)).level,
                    ThermalGovernor.Level.CRITICAL, "missing critical headroom cannot recover #" + i);
        }
        // The battery never contributed a warning. Fresh headroom alone
        // suffices to prove each step down even if battery now is unavailable.
        for (int i = 0; i < 12; i++) {
            at += 10000;
            ThermalGovernor.Level expected = i < 3 ? ThermalGovernor.Level.CRITICAL : i < 7 ?
                    ThermalGovernor.Level.HOT : i < 11 ? ThermalGovernor.Level.WARM : ThermalGovernor.Level.NORMAL;
            eq(lostH.observe(new ThermalGovernor.Sample(true, 0.4f, false, 0, true, at)).level,
                    expected, "headroom-only validated recovery #" + i);
        }

        // Mixed levels: battery was HOT, not CRITICAL, so its omission cannot
        // prevent the headroom source's CRITICAL -> HOT recovery. But the next
        // lower step must also have battery exit evidence.
        ThermalGovernor mixed = new ThermalGovernor();
        eq(mixed.observe(new ThermalGovernor.Sample(true, 1.10f, true, 440, true, 0)).level,
                ThermalGovernor.Level.CRITICAL, "critical H, hot battery");
        at = 0;
        for (int i = 0; i < 8; i++) {
            at += 10000;
            eq(mixed.observe(new ThermalGovernor.Sample(true, 0.4f, false, 0, true, at)).level,
                    i < 3 ? ThermalGovernor.Level.CRITICAL : ThermalGovernor.Level.HOT,
                    "lower contributor only blocks its own level #" + i);
        }
        for (int i = 0; i < 8; i++) {
            at += 10000;
            eq(mixed.observe(new ThermalGovernor.Sample(true, 0.4f, true, 330, true, at)).level,
                    i < 3 ? ThermalGovernor.Level.HOT : i < 7 ? ThermalGovernor.Level.WARM : ThermalGovernor.Level.NORMAL,
                    "both sources prove mixed recovery #" + i);
        }

        // A consecutive WARM enter streak can be assembled from more than
        // one source: alternately missing each later must not fake 4 cool reads.
        ThermalGovernor alternating = new ThermalGovernor();
        eq(alternating.observe(new ThermalGovernor.Sample(true, .8f, false, 0, true, 0)).level,
                ThermalGovernor.Level.NORMAL, "headroom warm streak 1");
        eq(alternating.observe(new ThermalGovernor.Sample(false, 0f, true, 420, true, 10000)).level,
                ThermalGovernor.Level.NORMAL, "battery warm streak 2");
        eq(alternating.observe(new ThermalGovernor.Sample(false, 0f, true, 420, true, 20000)).level,
                ThermalGovernor.Level.WARM, "mixed warm streak 3");
        at = 20000;
        for (int i = 0; i < 8; i++) {
            at += 10000;
            boolean hasH = i % 2 == 0;
            eq(alternating.observe(new ThermalGovernor.Sample(hasH, .4f, !hasH, 330, true, at)).level,
                    ThermalGovernor.Level.WARM, "alternating absent contributor #" + i);
        }
        for (int i = 0; i < 4; i++) {
            at += 10000;
            eq(alternating.observe(new ThermalGovernor.Sample(true, .4f, true, 330, true, at)).level,
                    i < 3 ? ThermalGovernor.Level.WARM : ThermalGovernor.Level.NORMAL, "mixed warm recovery #" + i);
        }
        // A cleared episode must not require a sensor that only contributed
        // to an older warning; battery-only operation still escalates/recovers.
        for (int i = 0; i < 3; i++) {
            at += 10000;
            eq(alternating.observe(new ThermalGovernor.Sample(false, 0f, true, 420, true, at)).level,
                    i < 2 ? ThermalGovernor.Level.NORMAL : ThermalGovernor.Level.WARM, "new battery warning #" + i);
        }
        for (int i = 0; i < 4; i++) {
            at += 10000;
            eq(alternating.observe(new ThermalGovernor.Sample(false, 0f, true, 330, true, at)).level,
                    i < 3 ? ThermalGovernor.Level.WARM : ThermalGovernor.Level.NORMAL, "battery-only recovery #" + i);
        }
        at += 10000;
        eq(alternating.observe(new ThermalGovernor.Sample(false, 0f, true, 460, true, at)).level,
                ThermalGovernor.Level.CRITICAL, "battery critical warning");
        for (int i = 0; i < 12; i++) {
            at += 10000;
            eq(alternating.observe(new ThermalGovernor.Sample(true, .4f, false, 0, true, at)).level,
                    ThermalGovernor.Level.CRITICAL, "missing battery cannot recover #" + i);
        }
        // Total sensor loss is still explicitly UNKNOWN (never a stale
        // critical claim); it empties the warning episode as before.
        at += 10000;
        eq(alternating.observe(new ThermalGovernor.Sample(false, 0f, false, 0, true, at)).level,
                ThermalGovernor.Level.UNKNOWN, "all sensors absent invalidates evidence");
        eq(alternating.observe(new ThermalGovernor.Sample(true, .4f, false, 0, true, at+10000)).level,
                ThermalGovernor.Level.NORMAL, "new valid headroom after invalidation");

        System.out.println("THERMAL_GOVERNOR_PASS");
    }

    private static void eq(Object a, Object b, String msg) {
        if (!java.util.Objects.equals(a, b)) throw new AssertionError(msg + ": " + a + " != " + b);
    }
}
