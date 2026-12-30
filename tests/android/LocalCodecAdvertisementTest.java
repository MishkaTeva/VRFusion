package com.vrfusion.tracker;

import static com.vrfusion.tracker.LocalCodecAdvertisement.Support.*;

public final class LocalCodecAdvertisementTest {
    private static void check(boolean value, String what) {
        if (!value) throw new AssertionError(what);
    }
    private static void metadata() {
        check(LocalCodecAdvertisement.codecSupport(null) == UNKNOWN, "null SDR");
        check(LocalCodecAdvertisement.codecSupport(CodecStatusTelemetry.Support.NO) == NO, "SDR no");
        check(LocalCodecAdvertisement.codecSupport(CodecStatusTelemetry.Support.YES) == YES, "SDR yes");
        check(LocalCodecAdvertisement.hdrSupport(null) == UNKNOWN, "null HDR");
        check(LocalCodecAdvertisement.hdrSupport(HdrStatusTelemetry.Support.NO) == NO, "HDR no");
        check(LocalCodecAdvertisement.hdrSupport(HdrStatusTelemetry.Support.YES) == YES, "HDR yes");
        for (double rate : new double[]{0, -1, Double.NaN, Double.POSITIVE_INFINITY,
                Double.NEGATIVE_INFINITY}) {
            check(new LocalCodecAdvertisement.Rate(YES, rate).maximumFps == null, "invalid rate");
        }
        for (LocalCodecAdvertisement.Support status : new LocalCodecAdvertisement.Support[]{UNKNOWN, NO, null}) {
            check(new LocalCodecAdvertisement.Rate(status, 120).maximumFps == null, "unproven rate");
        }
        CodecStatusTelemetry.Survey survey = new CodecStatusTelemetry.Survey();
        check(LocalCodecAdvertisement.Rate.fromSurvey(survey).support == NO, "complete negative survey");
        survey.observe(CodecStatusTelemetry.Support.UNKNOWN, 120);
        check(LocalCodecAdvertisement.Rate.fromSurvey(survey).support == UNKNOWN, "uncertain survey");
        survey.observe(CodecStatusTelemetry.Support.YES, 59.94);
        survey.observe(CodecStatusTelemetry.Support.YES, 30);
        survey.observe(CodecStatusTelemetry.Support.UNKNOWN, 240);
        LocalCodecAdvertisement.Rate rate = LocalCodecAdvertisement.Rate.fromSurvey(survey);
        check(rate.support == YES && rate.maximumFps == 59.94, "only supported maximum");
        check(survey.fields("HEVC", true).equals(";HEVC_4K_DECODE=1;HEVC_4K_MAX_FPS=59.94"), "wire parity");
        LocalCodecAdvertisement.Report preview = new LocalCodecAdvertisement.Report(null,null,null,null,null,null,null,null,
                new LocalCodecAdvertisement.Rate(YES,120),new LocalCodecAdvertisement.Rate(NO,120));
        check(preview.h264Preview.support==YES && preview.h264Preview.maximumFps==120 && preview.hevcPreview.support==NO
                && preview.hevcPreview.maximumFps==null && preview.h264Stream.support==UNKNOWN && preview.hevcStream.support==UNKNOWN,
                "downscale advertised rows independent from existing size and not an ACK");
        check(LocalCodecAdvertisement.Report.unknown().h264Preview.support==UNKNOWN && LocalCodecAdvertisement.Report.unknown().hevcPreview.support==UNKNOWN,
                "downscale unknown when unavailable");
        LocalCodecAdvertisement.Report report = new LocalCodecAdvertisement.Report(
                rate, null, null, null, NO, UNKNOWN, new LocalCodecAdvertisement.Rate(YES, 60), null);
        check(report.h264Stream == rate && report.hevcUhd.support == UNKNOWN && report.main10 == NO
                && report.hdr10Plus == UNKNOWN && report.p81.support == YES && report.display.dolbyVision == UNKNOWN,
                "independent typed rows");
    }
    private static void displays() {
        LocalCodecAdvertisement.DisplayTypes none = LocalCodecAdvertisement.DisplayTypes.fromReported(new int[0]);
        check(none.dolbyVision == NO && none.hdr10 == NO && none.hlg == NO && none.hdr10Plus == NO
                && none.other == NO, "known empty");
        LocalCodecAdvertisement.DisplayTypes unknown = LocalCodecAdvertisement.DisplayTypes.fromReported(null);
        check(unknown.dolbyVision == UNKNOWN && unknown.other == UNKNOWN, "null unknown");
        LocalCodecAdvertisement.DisplayTypes valid = LocalCodecAdvertisement.DisplayTypes.fromReported(
                new int[]{4, 1, 1, 2, 3});
        check(valid.dolbyVision == YES && valid.hdr10 == YES && valid.hlg == YES && valid.hdr10Plus == YES
                && valid.other == NO, "all fixed types with duplicate");
        LocalCodecAdvertisement.DisplayTypes future = LocalCodecAdvertisement.DisplayTypes.fromReported(
                new int[]{2, Integer.MAX_VALUE});
        check(future.hdr10 == YES && future.hlg == NO && future.other == YES, "future advertised, no raw type");
        LocalCodecAdvertisement.DisplayTypes mixed = LocalCodecAdvertisement.DisplayTypes.fromReported(
                new int[]{4, 0, -1, 999});
        check(mixed.hdr10Plus == YES && mixed.hdr10 == UNKNOWN && mixed.other == YES, "invalid mixed");
        LocalCodecAdvertisement.DisplayTypes invalid = LocalCodecAdvertisement.DisplayTypes.fromReported(new int[]{0});
        check(invalid.dolbyVision == UNKNOWN && invalid.other == UNKNOWN, "invalid not negative");
    }
    private static void flight() {
        LocalCodecAdvertisement.Flight gate = new LocalCodecAdvertisement.Flight();
        LocalCodecAdvertisement.Report report = LocalCodecAdvertisement.Report.unknown();
        Object a = new Object(), b = new Object();
        check(gate.begin(null, 0) == null && gate.begin(a, -1) == null, "invalid start");
        LocalCodecAdvertisement.Flight.Ticket first = gate.begin(a, 100);
        check(first != null && gate.busy() && gate.begin(b, 101) == null, "sole in-flight");
        check(gate.current(first, a, 5099, true) && gate.current(first, a, 5100, true), "age inclusive");
        check(gate.complete(first, a, 5099, 5100, true, report) == report && !gate.busy(), "valid handoff");

        LocalCodecAdvertisement.Flight.Ticket second = gate.begin(a, 5200);
        check(second != null && !gate.current(second, a, 10201, true), "expired");
        check(gate.busy() && gate.begin(b, 10202) == null, "expired occupies until worker returns");
        check(gate.complete(second, a, 5300, 10202, true, report) == null && !gate.busy(), "stale no publish");

        LocalCodecAdvertisement.Flight.Ticket third = gate.begin(a, 10300);
        gate.cancel(first); // ancient callback cannot touch current
        check(gate.complete(first, a, 101, 10301, true, report) == null && gate.busy(), "foreign completion");
        check(gate.current(third, a, 10301, true), "foreign no retirement");
        gate.cancel(third);
        check(gate.busy() && gate.begin(a, 10302) == null, "cancel retains flight");
        check(gate.complete(third, a, 10303, 10304, true, report) == null, "cancel no publish");

        LocalCodecAdvertisement.Flight.Ticket fourth = gate.begin(a, 10400);
        check(!gate.current(fourth, b, 10401, true), "owner change");
        check(!gate.current(fourth, a, 10402, true), "A B A cannot revive");
        check(gate.complete(fourth, a, 10403, 10404, true, report) == null, "owner revoked");
        LocalCodecAdvertisement.Flight.Ticket fifth = gate.begin(a, 10500);
        check(!gate.current(fifth, a, 10501, false) && !gate.current(fifth, a, 10502, true), "lifecycle sticky");
        check(gate.complete(fifth, a, 10503, 10504, true, report) == null, "lifecycle no publish");

        LocalCodecAdvertisement.Flight.Ticket sixth = gate.begin(a, 10600);
        check(gate.current(sixth, a, 10610, true) && !gate.current(sixth, a, 10609, true), "rollback");
        check(gate.complete(sixth, a, 10611, 10611, true, report) == null, "rollback no publish");
        check(gate.begin(a, 10610) == null, "between flight rollback");
        LocalCodecAdvertisement.Flight.Ticket seventh = gate.begin(a, 10620);
        check(gate.complete(seventh, a, 10619, 10621, true, report) == null, "worker before start");
        LocalCodecAdvertisement.Flight.Ticket eighth = gate.begin(a, 10630);
        check(gate.complete(eighth, a, 10633, 10632, true, report) == null, "worker future");
        LocalCodecAdvertisement.Flight.Ticket ninth = gate.begin(a, 10640);
        check(gate.complete(ninth, a, 10640, 10640, false, null) == null && !gate.busy(), "failed launch releases");
        LocalCodecAdvertisement.Flight.Ticket last = gate.begin(a, Long.MAX_VALUE - 5000);
        check(gate.complete(last, a, Long.MAX_VALUE, Long.MAX_VALUE, true, report) == report, "clock upper bound");
    }
    private static void rejectedBeginRollback() {
        LocalCodecAdvertisement.Flight gate = new LocalCodecAdvertisement.Flight();
        LocalCodecAdvertisement.Report report = LocalCodecAdvertisement.Report.unknown();
        Object a = new Object(), b = new Object();
        LocalCodecAdvertisement.Flight.Ticket first = gate.begin(a, 100);
        check(first != null && gate.begin(b, 99) == null && gate.busy(), "regressed busy begin");
        check(gate.complete(first, a, 101, 101, true, report) == null, "busy regression revokes");
        check(gate.begin(a, 100) == null && gate.begin(a, 99) == null, "highwater not lowered");
        LocalCodecAdvertisement.Flight.Ticket second = gate.begin(a, 102);
        check(second != null && gate.begin(null, 101) == null && gate.busy(), "invalid owner regression");
        check(gate.complete(second, a, 103, 103, true, report) == null, "invalid owner regression revokes");
        check(gate.begin(null, 200) == null, "invalid owner cannot start");
        check(gate.begin(a, 199) == null && gate.begin(a, -1) == null
                && gate.begin(a, 198) == null, "invalid-owner highwater retained");
        LocalCodecAdvertisement.Flight.Ticket third = gate.begin(a, 200);
        check(third != null && gate.complete(third, a, 201, 201, true, report) == report,
                "explicit valid begin at or after highwater");
    }
    public static void main(String[] args) {
        metadata();
        displays();
        flight();
        rejectedBeginRollback();
        System.out.println("Local codec advertisement metadata and worker ownership passed");
    }
}
