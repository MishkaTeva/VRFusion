package com.vrfusion.tracker;

import java.util.Locale;

public final class DisplayRefreshTelemetryTest {
    private static void equal(String expected, String actual) {
        if (!expected.equals(actual))
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    public static void main(String[] args) {
        Locale prior = Locale.getDefault();
        try {
            Locale.setDefault(Locale.GERMANY);
            // Simulate each on-demand observation of the device as policies change.
            equal(";DISPLAY_HZ=120.0", DisplayRefreshTelemetry.statusField(120f));
            equal(";DISPLAY_HZ=60.0", DisplayRefreshTelemetry.statusField(60f));
            equal(";DISPLAY_HZ=90.0", DisplayRefreshTelemetry.statusField(90f));
            equal(";DISPLAY_HZ=119.88", DisplayRefreshTelemetry.statusField(119.88f));
            equal(";DISPLAY_HZ=48.25", DisplayRefreshTelemetry.statusField(48.25f));
            equal(";DISPLAY_HZ=144.0", DisplayRefreshTelemetry.statusField(144f));
            equal(";DISPLAY_HZ=0.0", DisplayRefreshTelemetry.statusField(0f));
            equal(";DISPLAY_HZ=0.0", DisplayRefreshTelemetry.statusField(Float.NaN));
            equal(";DISPLAY_HZ=0.0", DisplayRefreshTelemetry.statusField(Float.POSITIVE_INFINITY));
            equal(";DISPLAY_HZ=0.0", DisplayRefreshTelemetry.statusField(-1f));
            // Battery saver and display capability are independent, with unknown omitted.
            equal(";POWER_SAVE=1;DISPLAY_MAX_HZ=120.0", DisplayRefreshTelemetry.capabilityFields(true, 120f));
            equal(";POWER_SAVE=0;DISPLAY_MAX_HZ=119.88", DisplayRefreshTelemetry.capabilityFields(false, 119.88f));
            equal(";DISPLAY_MAX_HZ=144.0", DisplayRefreshTelemetry.capabilityFields(null, 144f));
            equal(";POWER_SAVE=0", DisplayRefreshTelemetry.capabilityFields(false, Float.NaN));
            equal(";POWER_SAVE=1", DisplayRefreshTelemetry.capabilityFields(true, Float.POSITIVE_INFINITY));
            equal("", DisplayRefreshTelemetry.capabilityFields(null, -1f));
            // The PC normalizes landscape; never swap or infer logical dimensions on Android.
            equal(";DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=2400", DisplayRefreshTelemetry.physicalSizeFields(1080, 2400));
            equal(";DISPLAY_WIDTH=2400;DISPLAY_HEIGHT=1080", DisplayRefreshTelemetry.physicalSizeFields(2400, 1080));
            equal(";DISPLAY_WIDTH=1440;DISPLAY_HEIGHT=3200", DisplayRefreshTelemetry.physicalSizeFields(1440, 3200));
            equal("", DisplayRefreshTelemetry.physicalSizeFields(0, 1080));
            equal("", DisplayRefreshTelemetry.physicalSizeFields(1080, -1));
            equal("", DisplayRefreshTelemetry.physicalSizeFields(16385, 1080));
            equal("", DisplayRefreshTelemetry.physicalSizeFields(1080, Integer.MAX_VALUE));
            equal(";DISPLAY_WIDTH=16384;DISPLAY_HEIGHT=16384", DisplayRefreshTelemetry.physicalSizeFields(16384, 16384));
            // Higher refresh at another physical resolution cannot raise the same-res maximum.
            float max = 0f;
            max = DisplayRefreshTelemetry.includeMode(max, 2160, 1080, 2160, 1080, 60f);
            max = DisplayRefreshTelemetry.includeMode(max, 2160, 1080, 1920, 1080, 165f);
            max = DisplayRefreshTelemetry.includeMode(max, 2160, 1080, 2160, 1080, 119.88f);
            max = DisplayRefreshTelemetry.includeMode(max, 2160, 1080, 2160, 1080, Float.NaN);
            equal(";DISPLAY_MAX_HZ=119.88", DisplayRefreshTelemetry.capabilityFields(null, max));
            equal(";DISPLAY_HZ=120.0", DisplayRefreshTelemetry.statusField(120f));
        } finally {
            Locale.setDefault(prior);
        }
        System.out.println("Display telemetry: dynamic values, fractional Hz, invalid/unknown and locale passed");
    }
}
