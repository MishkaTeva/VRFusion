package com.vrfusion.tracker;

import static com.vrfusion.tracker.HdrStatusTelemetry.Support.NO;
import static com.vrfusion.tracker.HdrStatusTelemetry.Support.UNKNOWN;
import static com.vrfusion.tracker.HdrStatusTelemetry.Support.YES;

public final class HdrStatusTelemetryTest {
    private static void equal(String expected, String actual) {
        if (!expected.equals(actual))
            throw new AssertionError("Expected [" + expected + "], got [" + actual + "]");
    }

    public static void main(String[] args) {
        HdrStatusTelemetry.DecoderCapabilities unknown = HdrStatusTelemetry.DecoderCapabilities.UNKNOWN;
        equal("", HdrStatusTelemetry.statusFields(null, unknown));
        equal(";HDR_TYPES=", HdrStatusTelemetry.statusFields(new int[0], unknown));
        equal("", HdrStatusTelemetry.statusFields(new int[] {0, -1}, unknown));
        equal(";HDR_TYPES=2,3,4", HdrStatusTelemetry.statusFields(new int[] {4,2,3,2}, unknown));
        equal(";HDR_TYPES=1,2,7", HdrStatusTelemetry.statusFields(new int[] {7,1,2,-1}, unknown));
        HdrStatusTelemetry.DecoderSurvey survey = new HdrStatusTelemetry.DecoderSurvey();
        equal(";HEVC_MAIN10=0;HDR10PLUS_DECODE=0", HdrStatusTelemetry.statusFields(null, survey.result()));
        survey.observe(UNKNOWN, UNKNOWN);
        equal("", HdrStatusTelemetry.statusFields(null, survey.result()));
        survey.observe(NO, NO);
        equal("", HdrStatusTelemetry.statusFields(null, survey.result()));
        survey.observe(YES, NO);
        equal(";HEVC_MAIN10=1", HdrStatusTelemetry.statusFields(null, survey.result()));
        survey.observe(UNKNOWN, YES);
        equal(";HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1",
                HdrStatusTelemetry.statusFields(new int[] {2,3,4}, survey.result()));
        HdrStatusTelemetry.DecoderSurvey mainOnly = new HdrStatusTelemetry.DecoderSurvey();
        mainOnly.observe(YES, NO);
        equal(";HDR_TYPES=2,3;HEVC_MAIN10=1;HDR10PLUS_DECODE=0",
                HdrStatusTelemetry.statusFields(new int[] {2,3}, mainOnly.result()));
        equal(";HEVC_MAIN10=1;HDR10PLUS_DECODE=1",
                HdrStatusTelemetry.statusFields(null, new HdrStatusTelemetry.DecoderCapabilities(NO, YES)));
        System.out.println("HDR telemetry: display types, unknown/none, hardware profile union and explicit HDR10+ passed");
    }
}
