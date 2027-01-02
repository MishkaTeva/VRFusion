package com.vrfusion.tracker;

public final class ThermalAdvisoryWindowTest {
    private static void eq(ThermalAdvisoryWindow.Advice actual, ThermalAdvisoryWindow.Advice expected) {
        if (actual != expected) throw new AssertionError(actual + " != " + expected);
    }
    private static PowerDiagnostics.Sample s(long at, boolean fresh, Float h, int temp, PowerDiagnostics.Thermal os) {
        return new PowerDiagnostics.Sample(temp, 4000, 1, null, null, os, h, at, fresh);
    }
    public static void main(String[] args) {
        final PowerDiagnostics.Thermal none = PowerDiagnostics.Thermal.NONE;
        final int absent = Integer.MIN_VALUE;
        final ThermalAdvisoryWindow.Advice pending = ThermalAdvisoryWindow.Advice.PENDING;
        ThermalAdvisoryWindow g = new ThermalAdvisoryWindow();
        eq(g.observe(s(0, true, 0.8f, 410, none), 0), pending);
        eq(g.observe(s(1000, false, 1.1f, 410, none), 1000), ThermalAdvisoryWindow.Advice.WAIT);
        eq(g.observe(s(0, true, 0.8f, 410, none), 1000), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(9999, true, 0.8f, 410, none), 9999), ThermalAdvisoryWindow.Advice.WAIT);
        eq(g.observe(s(10000, true, 0.8f, 410, none), 10000), pending);
        eq(g.observe(s(20000, true, 0.8f, 410, none), 20000), ThermalAdvisoryWindow.Advice.WARM);
        // Missing and stale evidence must never fabricate a new healthy/critical sensor observation.
        eq(g.observe(s(30000, true, Float.NaN, absent, none), 30000), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(40000, true, null, 440, none), 40000), pending);
        eq(g.observe(s(50000, true, null, 440, none), 50000), pending);
        eq(g.observe(s(60000, true, null, 440, none), 60000), ThermalAdvisoryWindow.Advice.HOT);
        eq(g.observe(s(70000, true, 0.2f, 320, none), 85001), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(80000, true, 0.2f, 320, none), 80000), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(95001, true, 0.2f, 320, none), 95001), pending);
        eq(g.observe(s(95000, true, 0.2f, 320, none), 95000), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(105000, true, 0.2f, 320, none), 105000), pending);
        eq(g.observe(s(115000, true, 0.2f, 320, none), 115000), pending);
        // Critical numeric and explicit OS categorical warnings are immediate and separate.
        eq(g.observe(s(125000, true, 1.1f, 320, none), 125000), ThermalAdvisoryWindow.Advice.CRITICAL);
        eq(g.observe(s(125001, false, null, absent, PowerDiagnostics.Thermal.EMERGENCY), 125001),
                ThermalAdvisoryWindow.Advice.OS_CRITICAL);
        eq(g.observe(s(135000, true, 0.2f, 320, none), 135000), pending);
        eq(g.observe(s(145000, true, null, 0, none), 145000), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(155000, true, null, -400, none), 155000), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(-1, true, 1.2f, 460, none), 0), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(10, true, 1.2f, 460, none), 9), ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(g.observe(s(Long.MAX_VALUE, true, null, 460, none), Long.MAX_VALUE), ThermalAdvisoryWindow.Advice.CRITICAL);
        // A current categorical or numeric warning cannot come from an older
        // or already consumed snapshot, even after a reset of the numeric window.
        ThermalAdvisoryWindow replay = new ThermalAdvisoryWindow();
        eq(replay.observe(s(100000, true, .4f, 320, none), 100000), pending);
        eq(replay.observe(s(101000, false, null, absent, PowerDiagnostics.Thermal.EMERGENCY), 101000),
                ThermalAdvisoryWindow.Advice.OS_CRITICAL);
        eq(replay.observe(s(101000, false, null, absent, PowerDiagnostics.Thermal.EMERGENCY), 101001),
                ThermalAdvisoryWindow.Advice.WAIT);
        eq(replay.observe(s(100500, true, 1.1f, 460, none), 101002),
                ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(replay.observe(s(102000, true, 1.1f, 460, none), 102000),
                ThermalAdvisoryWindow.Advice.CRITICAL);
        // A throttled headroom API read must not suppress a critical battery
        // value independently sampled by the same explicit snapshot.
        ThermalAdvisoryWindow criticalAtCooldown = new ThermalAdvisoryWindow();
        eq(criticalAtCooldown.observe(s(10000, true, .4f, 320, none), 10000), pending);
        eq(criticalAtCooldown.observe(s(10001, false, 1.2f, 459, none), 10001),
                ThermalAdvisoryWindow.Advice.WAIT); // gated out headroom; temperature below critical
        eq(criticalAtCooldown.observe(s(10002, false, null, 460, none), 10002),
                ThermalAdvisoryWindow.Advice.CRITICAL); // immediate numerical warning
        eq(criticalAtCooldown.observe(s(10002, false, null, 460, none), 10003),
                ThermalAdvisoryWindow.Advice.WAIT); // duplicate does not advance evidence
        eq(criticalAtCooldown.observe(s(10003, false, null, 320, none), 10004),
                ThermalAdvisoryWindow.Advice.WAIT); // no rapid recovery on noncritical reads
        eq(criticalAtCooldown.observe(s(10004, false, null, 460, none), 25005),
                ThermalAdvisoryWindow.Advice.UNKNOWN); // stale critical cannot bypass age
        eq(criticalAtCooldown.observe(s(10003, false, null, 460, none), 25006),
                ThermalAdvisoryWindow.Advice.UNKNOWN); // old timestamp cannot resurrect it
        eq(criticalAtCooldown.observe(s(25007, false, null, 460, none), 25007),
                ThermalAdvisoryWindow.Advice.CRITICAL);
        ThermalAdvisoryWindow earlyHeadroom=new ThermalAdvisoryWindow();
        eq(earlyHeadroom.observe(s(1000, true, .4f, 320, none), 1000), pending);
        eq(earlyHeadroom.observe(s(9999, true, 1.0f, absent, none), 9999),
                ThermalAdvisoryWindow.Advice.CRITICAL); // valid headroom at threshold
        eq(earlyHeadroom.observe(s(10000, true, .9f, absent, PowerDiagnostics.Thermal.CRITICAL), 10000),
                ThermalAdvisoryWindow.Advice.OS_CRITICAL); // categorical status still takes precedence
        final PowerDiagnostics.Thermal osSevere=PowerDiagnostics.Thermal.SEVERE;
        final ThermalAdvisoryWindow.Advice severe=ThermalAdvisoryWindow.Advice.OS_SEVERE;
        ThermalAdvisoryWindow categorical=new ThermalAdvisoryWindow();
        eq(categorical.observe(s(0,true,.2f,320,none),0),pending);
        eq(categorical.observe(s(10_000,true,.2f,320,none),10_000),pending);
        eq(categorical.observe(s(20_000,true,.2f,320,none),20_000),ThermalAdvisoryWindow.Advice.NORMAL);
        // A newly sampled OS warning supersedes numerical NORMAL immediately,
        // even during the headroom cooldown and with no numeric sensors.
        eq(categorical.observe(s(20_001,false,null,absent,osSevere),20_001),severe);
        eq(categorical.observe(s(20_001,false,null,absent,osSevere),20_002),ThermalAdvisoryWindow.Advice.WAIT);
        eq(categorical.observe(s(20_000,true,.2f,320,osSevere),20_003),ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(categorical.observe(s(20_004,true,.2f,320,osSevere),20_004),severe);
        eq(categorical.observe(s(20_003,false,null,absent,osSevere),20_003),ThermalAdvisoryWindow.Advice.UNKNOWN);
        // Leaving SEVERE cannot resurrect the previously collected NORMAL window.
        eq(categorical.observe(s(30_004,true,.2f,320,none),30_004),pending);
        eq(categorical.observe(s(40_004,true,.2f,320,none),40_004),pending);
        eq(categorical.observe(s(50_004,true,.2f,320,none),50_004),ThermalAdvisoryWindow.Advice.NORMAL);
        eq(categorical.observe(s(50_005,false,null,absent,osSevere),65_006),ThermalAdvisoryWindow.Advice.UNKNOWN);
        // Stale critical numerical evidence must not revive that aged OS receipt.
        eq(categorical.observe(s(50_005,true,1.2f,460,osSevere),65_007),ThermalAdvisoryWindow.Advice.UNKNOWN);
        // A current numeric critical warning is more urgent, and an OS critical
        // status remains the strongest distinct categorical warning.
        eq(categorical.observe(s(65_008,false,null,460,osSevere),65_008),ThermalAdvisoryWindow.Advice.CRITICAL);
        eq(categorical.observe(s(65_009,true,1.2f,320,osSevere),65_009),ThermalAdvisoryWindow.Advice.CRITICAL);
        eq(categorical.observe(s(65_010,true,1.2f,460,PowerDiagnostics.Thermal.SHUTDOWN),65_010),ThermalAdvisoryWindow.Advice.OS_CRITICAL);
        // Actual dialog observer: missing headroom must not turn a verified
        // headroom critical result into NORMAL based on a cool battery alone.
        ThermalAdvisoryWindow sourceLoss = new ThermalAdvisoryWindow();
        eq(sourceLoss.observe(s(0,true,1.1f,330,none),0),ThermalAdvisoryWindow.Advice.CRITICAL);
        long at=0;
        for(int i=0;i<12;i++){
            at+=10000;
            eq(sourceLoss.observe(s(at,true,Float.NaN,330,none),at),ThermalAdvisoryWindow.Advice.CRITICAL);
        }
        // Once the original source is available, real consecutive recovery
        // reads can lower the advice. No extra sample/poll is requested.
        for(int i=0;i<12;i++){
            at+=10000;
            ThermalAdvisoryWindow.Advice expected=i<3?ThermalAdvisoryWindow.Advice.CRITICAL:i<7?
                    ThermalAdvisoryWindow.Advice.HOT:i<11?ThermalAdvisoryWindow.Advice.WARM:ThermalAdvisoryWindow.Advice.NORMAL;
            eq(sourceLoss.observe(s(at,true,.4f,absent,none),at),expected);
        }
        eq(sourceLoss.observe(s(at+10000,true,null,460,none),at+10000),ThermalAdvisoryWindow.Advice.CRITICAL);
        eq(sourceLoss.observe(s(at+20000,true,null,absent,none),at+20000),ThermalAdvisoryWindow.Advice.UNKNOWN);
        eq(sourceLoss.observe(s(at+50000,true,.4f,absent,none),at+50000),pending);
        System.out.println("THERMAL_ADVISORY_WINDOW_PASS");
    }
}
