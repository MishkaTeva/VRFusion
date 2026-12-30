using System;
using System.Runtime.InteropServices;

// Read-only Windows clock observations. No power-state or timer settings,
// no runtime handles, and no global state. Same bounds as native_power_fence.h.
public enum VrfusionSessionPowerObservation { Stable, SleepBiasIncreased, ClockRegressed, Unavailable }
public sealed class VrfusionSessionPowerFence {
    public const ulong MaxBracketMs=50, QuantizationAllowanceMs=32, SleepBiasThresholdMs=250;
    private bool initialized, retired;
    private ulong baselineHigh, lastAfter, lastUnbiased;
    private VrfusionSessionPowerObservation terminal=VrfusionSessionPowerObservation.Stable;

    [DllImport("kernel32.dll")] private static extern ulong GetTickCount64();
    [DllImport("kernel32.dll")] [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool QueryUnbiasedInterruptTime(out ulong time);

    // Exposed for deterministic host tests; the launcher calls Check only.
    public VrfusionSessionPowerObservation Observe(ulong before, ulong unbiased, ulong after, bool available) {
        if (retired) return terminal;
        if (!available || after<before || after-before>MaxBracketMs ||
            (unbiased>after && unbiased-after>QuantizationAllowanceMs))
            return VrfusionSessionPowerObservation.Unavailable;
        ulong lower=before>unbiased ? before-unbiased : 0;
        ulong upper=after>unbiased ? after-unbiased : 0;
        if (!initialized) {
            initialized=true;baselineHigh=upper;lastAfter=after;lastUnbiased=unbiased;
            return VrfusionSessionPowerObservation.Stable;
        }
        if (before<lastAfter || unbiased<lastUnbiased) {
            retired=true;terminal=VrfusionSessionPowerObservation.ClockRegressed;return terminal;
        }
        lastAfter=after;lastUnbiased=unbiased;
        if (lower>baselineHigh && lower-baselineHigh>SleepBiasThresholdMs) {
            retired=true;terminal=VrfusionSessionPowerObservation.SleepBiasIncreased;return terminal;
        }
        return VrfusionSessionPowerObservation.Stable;
    }

    public VrfusionSessionPowerObservation Check() {
        for (int attempt=0;attempt<3;attempt++) {
            ulong awake,before=GetTickCount64();
            bool valid=QueryUnbiasedInterruptTime(out awake);
            ulong after=GetTickCount64();
            var value=Observe(before,awake/10000,after,valid);
            if(value!=VrfusionSessionPowerObservation.Unavailable) return value;
        }
        return VrfusionSessionPowerObservation.Unavailable;
    }
}
