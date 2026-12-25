package com.vrfusion.tracker;

import java.util.Locale;
import static com.vrfusion.tracker.CodecStatusTelemetry.Support.*;

public final class CodecStatusTelemetryTest {
    static void expect(String expected, String actual) {
        if (!expected.equals(actual)) throw new AssertionError(expected + " != " + actual);
    }
    public static void main(String[] args) {
        Locale old = Locale.getDefault();
        try {
            Locale.setDefault(Locale.GERMANY);
            if (CodecStatusTelemetry.classify(true, false, true, true, true, 1, true) != YES
                    // Redmi Note 8T actual OMX decoder: valid formats, Surface color absent.
                    || CodecStatusTelemetry.classify(true, false, true, false, true, 1, true) != YES
                    || CodecStatusTelemetry.classify(true, false, true, false, false, 1, true) != UNKNOWN
                    || CodecStatusTelemetry.classify(true, false, true, true, true, 1, false) != UNKNOWN
                    || CodecStatusTelemetry.classify(true, false, true, true, true, 0, true) != UNKNOWN
                    || CodecStatusTelemetry.classify(false, false, true, true, true, 1, true) != UNKNOWN
                    || CodecStatusTelemetry.classify(true, false, null, true, true, 1, true) != UNKNOWN
                    || CodecStatusTelemetry.classify(true, false, false, true, true, 1, true) != NO
                    || CodecStatusTelemetry.classify(false, true, true, true, true, 1, true) != NO)
                throw new AssertionError("vendor classification must fail open for inconclusive metadata");
            CodecStatusTelemetry.Survey survey = new CodecStatusTelemetry.Survey();
            expect(";HEVC_4K_DECODE=0", survey.fields("HEVC", true));
            survey.observe(UNKNOWN, 0);
            expect("", survey.fields("HEVC", true));
            survey.observe(NO, 0);
            expect("", survey.fields("HEVC", true));
            survey.observe(YES, Double.NaN);
            expect(";HEVC_4K_DECODE=1", survey.fields("HEVC", true));
            survey.observe(YES, 59.94);
            survey.observe(YES, 30);
            survey.observe(UNKNOWN, 1000);
            survey.observe(YES, Double.POSITIVE_INFINITY);
            expect(";HEVC_4K_DECODE=1;HEVC_4K_MAX_FPS=59.94", survey.fields("HEVC", true));
            expect(";H264_DECODE=1;H264_2160X1080_MAX_FPS=59.94", survey.fields("H264", false));
        } finally { Locale.setDefault(old); }
        System.out.println("Codec telemetry: unknown/negative/positive, advertised maximum and locale passed");
    }
}
