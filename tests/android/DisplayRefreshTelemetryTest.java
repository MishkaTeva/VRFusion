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
            equal(";DISPLAY_HZ=120.0", DisplayRefreshTelemetry.statusField(120f));
        } finally {
            Locale.setDefault(prior);
        }
        System.out.println("Display telemetry: dynamic values, fractional Hz, invalid/unknown and locale passed");
    }
}
