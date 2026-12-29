package com.vrfusion.tracker;

/** Read-only snapshot. Null is unknown; never infer OEM units or charger power. */
final class PowerDiagnostics {
    enum Plug { UNKNOWN, UNPLUGGED, AC, USB, WIRELESS, DOCK }
    enum Charge { UNKNOWN, CHARGING, DISCHARGING, FULL, NOT_CHARGING }
    enum Thermal { UNKNOWN, NONE, LIGHT, MODERATE, SEVERE, CRITICAL, EMERGENCY, SHUTDOWN }
    enum Standby { UNKNOWN, ACTIVE, WORKING_SET, FREQUENT, RARE, RESTRICTED }
    enum BatteryExemption { UNKNOWN, EXEMPT, NOT_EXEMPT }

    /** Public Android SDK standby constants; unknown/vendor/private buckets stay unknown. */
    static Standby standbyBucket(int bucket){
        switch(bucket){
            case 10:return Standby.ACTIVE;
            case 20:return Standby.WORKING_SET;
            case 30:return Standby.FREQUENT;
            case 40:return Standby.RARE;
            case 45:return Standby.RESTRICTED;
            default:return Standby.UNKNOWN;
        }
    }
    static final class LocalEnvironment {
        static final long MAX_AGE_MS=5_000;
        final BestEffortWifiLock.Snapshot wifi;
        final Standby standby;
        final BatteryExemption exemption;
        final long sampledAtMs;
        LocalEnvironment(BestEffortWifiLock.Snapshot wifi,Standby standby,BatteryExemption exemption,long sampledAtMs){
            this.wifi=wifi!=null?wifi:BestEffortWifiLock.Snapshot.unknown();
            this.standby=standby!=null?standby:Standby.UNKNOWN;
            this.exemption=exemption!=null?exemption:BatteryExemption.UNKNOWN;
            this.sampledAtMs=sampledAtMs;
        }
        static LocalEnvironment unknown(){return new LocalEnvironment(null,null,null,-1);}
        LocalEnvironment currentAt(long now){
            return sampledAtMs>=0&&now>=sampledAtMs&&now-sampledAtMs<MAX_AGE_MS?this:unknown();
        }
    }

    static final class Sample {
        final Integer temperatureTenthsC, voltageMv, currentRaw;
        final Plug plug;
        final Charge charge;
        final Thermal thermal;
        final Float headroom;
        final long sampledAtMs;
        final boolean advisoryFresh;
        final LocalEnvironment environment;
        final DisplayRefreshTelemetry.LocalSample display;

        Sample(int temperatureTenthsC, int voltageMv, int currentRaw,
               Plug plug, Charge charge, Thermal thermal) {
            this(temperatureTenthsC, voltageMv, currentRaw, plug, charge, thermal, null, -1L, false);
        }

        Sample(int temperatureTenthsC, int voltageMv, int currentRaw,
               Plug plug, Charge charge, Thermal thermal, Float headroom,
               long sampledAtMs, boolean advisoryFresh) {
            this(temperatureTenthsC,voltageMv,currentRaw,plug,charge,thermal,headroom,sampledAtMs,advisoryFresh,null);
        }
        Sample(int temperatureTenthsC,int voltageMv,int currentRaw,Plug plug,Charge charge,Thermal thermal,
               Float headroom,long sampledAtMs,boolean advisoryFresh,LocalEnvironment environment){
            this(temperatureTenthsC,voltageMv,currentRaw,plug,charge,thermal,headroom,sampledAtMs,advisoryFresh,environment,null);
        }
        Sample(int temperatureTenthsC,int voltageMv,int currentRaw,Plug plug,Charge charge,Thermal thermal,
               Float headroom,long sampledAtMs,boolean advisoryFresh,LocalEnvironment environment,
               DisplayRefreshTelemetry.LocalSample display){
            this.environment=environment!=null?environment:LocalEnvironment.unknown();
            this.display=display!=null?display:DisplayRefreshTelemetry.LocalSample.unknown();
            this.sampledAtMs = sampledAtMs;
            this.advisoryFresh = advisoryFresh && sampledAtMs >= 0L;
            this.headroom = this.advisoryFresh && headroom != null && Float.isFinite(headroom)
                    && headroom >= 0.0f && headroom <= 5.0f ? headroom : null;
            // Zero temperature and current may be real or an OEM sentinel:
            // omit instead of guessing. Bounds are sanity guards, not safe limits.
            this.temperatureTenthsC = temperatureTenthsC != 0
                    && temperatureTenthsC >= -400 && temperatureTenthsC <= 1000 ? temperatureTenthsC : null;
            this.voltageMv = voltageMv >= 2000 && voltageMv <= 6000 ? voltageMv : null;
            // Keep the accepted raw signed API value; the physical unit scale
            // is not validated on this handset. Bounds are nominal sanity only.
            this.currentRaw = currentRaw != 0 && currentRaw >= -30000000 && currentRaw <= 30000000 ? currentRaw : null;
            this.plug = plug != null ? plug : Plug.UNKNOWN;
            this.charge = charge != null ? charge : Charge.UNKNOWN;
            this.thermal = thermal != null ? thermal : Thermal.UNKNOWN;
        }
    }

    /** Process-wide reservation for explicit advisory readings; no timer or cached sensor values. */
    static final class ReadGate {
        static final long MIN_INTERVAL_MS = 10_000L;
        private long last = -1L;
        private boolean reserved;

        synchronized boolean reserve(long nowMs) {
            if (reserved || nowMs < 0L || (last >= 0L && (nowMs < last || nowMs - last < MIN_INTERVAL_MS))) {
                return false;
            }
            last = nowMs;
            reserved = true;
            return true;
        }

        // Measure the quiet period from completion, even if the API call was slow or failed.
        synchronized void complete(long nowMs) {
            if (!reserved) return;
            if (nowMs >= last) last = nowMs;
            reserved = false;
        }
    }

    private PowerDiagnostics() {}
}
