package com.vrfusion.tracker;

import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.hardware.display.DisplayManager;
import android.view.Display;
import android.os.BatteryManager;
import android.os.Build;
import android.os.PowerManager;
import android.os.SystemClock;

import com.vrfusion.tracker.PowerDiagnostics.Charge;
import com.vrfusion.tracker.PowerDiagnostics.Plug;
import com.vrfusion.tracker.PowerDiagnostics.Thermal;

/** Explicit local snapshot only; no receiver registration, periodic poll or policy writes. */
final class AndroidPowerDiagnostics {
    private static final int UNKNOWN = Integer.MIN_VALUE;
    private static final PowerDiagnostics.ReadGate ADVISORY_GATE = new PowerDiagnostics.ReadGate();

    static PowerDiagnostics.Sample read(Context context) {
        int temp = UNKNOWN, voltage = UNKNOWN, current = UNKNOWN;
        Plug plug = Plug.UNKNOWN;
        Charge charge = Charge.UNKNOWN;
        Thermal thermal = Thermal.UNKNOWN;
        Float headroom = null;
        final long startedAt = SystemClock.elapsedRealtime();
        try {
            // Null receiver reads the system's sticky battery broadcast once.
            Intent battery = context.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
            if (battery != null) {
                temp = battery.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, UNKNOWN);
                voltage = battery.getIntExtra(BatteryManager.EXTRA_VOLTAGE, UNKNOWN);
                plug = plug(battery.getIntExtra(BatteryManager.EXTRA_PLUGGED, UNKNOWN));
                charge = charge(battery.getIntExtra(BatteryManager.EXTRA_STATUS, UNKNOWN));
            }
        } catch (RuntimeException ignored) {}
        try {
            BatteryManager battery = context.getSystemService(BatteryManager.class);
            if (battery != null) current = battery.getIntProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_NOW);
        } catch (RuntimeException ignored) {}
        if (Build.VERSION.SDK_INT >= 29) {
            try {
                PowerManager power = context.getSystemService(PowerManager.class);
                if (power != null) thermal = thermal(power.getCurrentThermalStatus());
            } catch (RuntimeException ignored) {}
        }
        // The hardware API may return NaN when unsupported or polled too often.
        // Never reuse a cached headroom value as a fresh governor observation.
        final long sampledAt = SystemClock.elapsedRealtime();
        if (startedAt < 0L || sampledAt < startedAt) return unknownRead();
        final boolean advisoryFresh = ADVISORY_GATE.reserve(sampledAt);
        long finishedAt = sampledAt;
        if (advisoryFresh) {
            try {
                if (Build.VERSION.SDK_INT >= 30) {
                    PowerManager power = context.getSystemService(PowerManager.class);
                    if (power != null) headroom = power.getThermalHeadroom(0);
                }
            } catch (RuntimeException ignored) {
            } finally {
                finishedAt = SystemClock.elapsedRealtime();
                ADVISORY_GATE.complete(finishedAt);
            }
        }
        if (finishedAt < sampledAt) return unknownRead();
        final PowerDiagnostics.LocalEnvironment environment = readLocalEnvironment(context);
        final DisplayRefreshTelemetry.LocalSample display = readLocalDisplay(context);
        if (!PowerDiagnostics.coherentRead(startedAt,sampledAt,finishedAt,SystemClock.elapsedRealtime()))
            return unknownRead();
        // Keep the oldest read time: a slow system call or UI handoff cannot label stale data fresh.
        return new PowerDiagnostics.Sample(temp, voltage, current, plug, charge, thermal,
                headroom, startedAt, advisoryFresh, environment,display);
    }

    private static PowerDiagnostics.Sample unknownRead(){
        return new PowerDiagnostics.Sample(UNKNOWN,UNKNOWN,UNKNOWN,null,null,null);
    }

    /** Own app only, on the same explicit snapshot worker; no policy writes. */
    private static PowerDiagnostics.LocalEnvironment readLocalEnvironment(Context context){
        long started=SystemClock.elapsedRealtime();
        BestEffortWifiLock.Snapshot wifi=VRFusionService.localWifiLockSnapshot();
        PowerDiagnostics.Standby standby=PowerDiagnostics.Standby.UNKNOWN;
        PowerDiagnostics.BatteryExemption exemption=PowerDiagnostics.BatteryExemption.UNKNOWN;
        try {
            PowerManager power=context.getSystemService(PowerManager.class);
            if(power!=null)exemption=power.isIgnoringBatteryOptimizations(context.getPackageName())
                    ?PowerDiagnostics.BatteryExemption.EXEMPT:PowerDiagnostics.BatteryExemption.NOT_EXEMPT;
        }catch(RuntimeException unavailable){}
        if(Build.VERSION.SDK_INT>=28){
            try {
                android.app.usage.UsageStatsManager usage=context.getSystemService(android.app.usage.UsageStatsManager.class);
                if(usage!=null)standby=PowerDiagnostics.standbyBucket(usage.getAppStandbyBucket());
            }catch(RuntimeException unavailable){}
        }
        return new PowerDiagnostics.LocalEnvironment(wifi,standby,exemption,started);
    }

    /** Android default display mode only, sampled once on the same explicit worker.
     * Compare complete observations around support enumeration. No requested mode or UI px. */
    private static DisplayRefreshTelemetry.LocalSample readLocalDisplay(Context context){
        long start=SystemClock.elapsedRealtime();
        PowerManager power=null;DisplayManager manager=null;
        try{power=context.getSystemService(PowerManager.class);}catch(RuntimeException unavailable){}
        try{manager=context.getSystemService(DisplayManager.class);}catch(RuntimeException unavailable){}
        Boolean saverBefore=readSaver(power);
        DisplayRefreshTelemetry.LocalMode before=null,after=null;
        DisplayRefreshTelemetry.LocalMode[] modes=null;
        try{
            Display first=manager==null?null:manager.getDisplay(Display.DEFAULT_DISPLAY);
            int state=first==null?Display.STATE_UNKNOWN:first.getState();
            before=readActiveMode(first,power,state);
            if(before!=null){
                try{
                    Display.Mode[] supported=first.getSupportedModes();
                    if(supported!=null&&supported.length>0&&supported.length<=256){
                        modes=new DisplayRefreshTelemetry.LocalMode[supported.length];
                        for(int i=0;i<supported.length;i++)modes[i]=localMode(supported[i]);
                    }
                }catch(RuntimeException unavailable){modes=null;}
                Display last=manager.getDisplay(Display.DEFAULT_DISPLAY);
                if(last!=null&&last.getState()==state)after=readActiveMode(last,power,state);
            }
        }catch(RuntimeException unavailable){after=null;}
        Boolean saverAfter=readSaver(power);
        return DisplayRefreshTelemetry.LocalSample.observed(before,after,modes,saverBefore,saverAfter,
                start,SystemClock.elapsedRealtime());
    }
    private static Boolean readSaver(PowerManager power){
        try{return power==null?null:power.isPowerSaveMode();}catch(RuntimeException unavailable){return null;}
    }
    private static DisplayRefreshTelemetry.LocalMode localMode(Display.Mode mode){
        return mode==null?null:new DisplayRefreshTelemetry.LocalMode(mode.getModeId(),mode.getPhysicalWidth(),
                mode.getPhysicalHeight(),mode.getRefreshRate());
    }
    private static DisplayRefreshTelemetry.LocalMode readActiveMode(Display display,PowerManager power,int state){
        if(display==null||display.getDisplayId()!=Display.DEFAULT_DISPLAY||!display.isValid()||power==null
                ||!power.isInteractive()||(state!=Display.STATE_ON&&state!=Display.STATE_VR)||display.getState()!=state)return null;
        DisplayRefreshTelemetry.LocalMode mode=localMode(display.getMode());
        return mode!=null&&mode.valid()&&display.isValid()&&display.getState()==state&&power.isInteractive()?mode:null;
    }

    private static Plug plug(int value) {
        switch (value) {
            case 0: return Plug.UNPLUGGED;
            case BatteryManager.BATTERY_PLUGGED_AC: return Plug.AC;
            case BatteryManager.BATTERY_PLUGGED_USB: return Plug.USB;
            case BatteryManager.BATTERY_PLUGGED_WIRELESS: return Plug.WIRELESS;
            case BatteryManager.BATTERY_PLUGGED_DOCK: return Plug.DOCK;
            default: return Plug.UNKNOWN;
        }
    }
    private static Charge charge(int value) {
        switch (value) {
            case BatteryManager.BATTERY_STATUS_CHARGING: return Charge.CHARGING;
            case BatteryManager.BATTERY_STATUS_DISCHARGING: return Charge.DISCHARGING;
            case BatteryManager.BATTERY_STATUS_FULL: return Charge.FULL;
            case BatteryManager.BATTERY_STATUS_NOT_CHARGING: return Charge.NOT_CHARGING;
            default: return Charge.UNKNOWN;
        }
    }
    private static Thermal thermal(int value) {
        switch (value) {
            case PowerManager.THERMAL_STATUS_NONE: return Thermal.NONE;
            case PowerManager.THERMAL_STATUS_LIGHT: return Thermal.LIGHT;
            case PowerManager.THERMAL_STATUS_MODERATE: return Thermal.MODERATE;
            case PowerManager.THERMAL_STATUS_SEVERE: return Thermal.SEVERE;
            case PowerManager.THERMAL_STATUS_CRITICAL: return Thermal.CRITICAL;
            case PowerManager.THERMAL_STATUS_EMERGENCY: return Thermal.EMERGENCY;
            case PowerManager.THERMAL_STATUS_SHUTDOWN: return Thermal.SHUTDOWN;
            default: return Thermal.UNKNOWN;
        }
    }

    private AndroidPowerDiagnostics() {}
}
