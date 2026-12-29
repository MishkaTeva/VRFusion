package com.vrfusion.tracker;

/** Synthetic host-only checks: no Android, codec, UI, thread, settings or audio operations. */
public final class CodecDoctorRunTest {
    private static int checks;
    private static void check(boolean ok, String message) {
        checks++;
        if (!ok) throw new AssertionError(message);
    }

    private static CodecDoctorRun.Scope scope(Object owner, Object surface, long epoch, int hz) {
        return new CodecDoctorRun.Scope(owner, surface, epoch, CodecDoctorRun.Fixture.H264_SDR_8BIT,
                CodecDoctorCache.CacheKey.create(
                1, "app", "build", "codec", "version", "gpu", "local", "h264-sdr-8bit",
                "yuv420-8bit", 1280, 640, hz));
    }
    private static CodecDoctorRun.Ticket begin(CodecDoctorRun r, CodecDoctorRun.Scope s, long t) {
        CodecDoctorRun.Start start = r.begin(s, t, true, true, true, true);
        check(start.reason == CodecDoctorCache.SkipReason.NONE && start.ticket != null, "begin");
        return start.ticket;
    }

    private static void image(CodecDoctorRun r, CodecDoctorRun.Ticket t, CodecDoctorRun.Scope s, long at,
                              byte[] observed, boolean expectedMatch) {
        CodecDoctorRun.Stage image = r.startImage(t, s, at, true, 1);
        check(image != null, "image start");
        check(r.imageReadback(image, s, at + 1, true, 0,
                new byte[]{(byte) 240, 16, (byte) 128}, observed, 2, true, true, true)
                == expectedMatch, "unsigned bounded readback");
        check(r.finishImage(image, s, at + 2, true, false), "image finish");
    }

    private static CodecDoctorRun.Stage surface(CodecDoctorRun r, CodecDoctorRun.Ticket t,
                                                CodecDoctorRun.Scope s, long at) {
        CodecDoctorRun.Stage stage = r.startSurface(t, s, at, at * 1_000_000L, true, 240);
        check(stage != null, "surface start");
        return stage;
    }

    private static void frames(CodecDoctorRun r, CodecDoctorRun.Stage stage,
                               CodecDoctorRun.Scope s, long at, int submitted) {
        for (int i = 0; i < 240; i++) {
            long ms = at + i * 8L;
            check(r.surfaceAttempt(stage, s, ms, true, i), "attempt");
            check(r.surfaceOutcome(stage, s, ms, true, i, i < submitted), "outcome");
        }
    }

    public static void main(String[] args) {
        Object owner = new Object(), screen = new Object();
        CodecDoctorRun.Scope a = scope(owner, screen, 1, 120);
        CodecDoctorRun r = new CodecDoctorRun();
        check(r.begin(a, 0, false, true, true, true).reason == CodecDoctorCache.SkipReason.USER_DISABLED,
                "explicit request only");
        check(r.begin(a, 0, true, false, true, true).reason == CodecDoctorCache.SkipReason.BUSY_SESSION, "idle only");
        check(r.begin(a, 0, true, true, false, true).reason == CodecDoctorCache.SkipReason.NO_HARDWARE, "known hardware");
        check(r.begin(a, 0, true, true, true, false).reason == CodecDoctorCache.SkipReason.UNSUPPORTED_PROFILE, "known profile");
        check(r.begin(scope(owner, screen, 1, 144), 0, true, true, true, true).ticket == null, "bounded target rate");
        check(r.begin(a, -1, true, true, true, true).ticket == null, "nonnegative clock");
        check(r.begin(new CodecDoctorRun.Scope(owner, screen, 1, null, a.key), 0,
                true, true, true, true).ticket == null, "non-SDR fixture rejected");
        check(r.begin(new CodecDoctorRun.Scope(owner, screen, 1, CodecDoctorRun.Fixture.HEVC_SDR_8BIT, a.key),
                0, true, true, true, true).ticket == null, "fixture and key mismatch rejected");
        for (String[] badKey : new String[][]{{"hevc-main10-hdr10", "p010"},
                {"h264-sdr-8bit", "p010"}, {"hevc-main10-hdr10", "yuv420-8bit"}}) {
            CodecDoctorCache.CacheKey key = CodecDoctorCache.CacheKey.create(1, "app", "build", "codec",
                    "version", "gpu", "local", badKey[0], badKey[1], 1280, 640, 120);
            check(r.begin(new CodecDoctorRun.Scope(owner, screen, 1, CodecDoctorRun.Fixture.H264_SDR_8BIT, key),
                    0, true, true, true, true).ticket == null, "noncanonical metadata rejected");
        }

        // Distinct image correctness and exact 95% surface throughput, one result only.
        CodecDoctorRun.Ticket t = begin(r, a, 100);
        check(r.startSurface(t, a, 100, 100_000_000, true, 240) == null, "ordered stages");
        image(r, t, a, 101, new byte[]{(byte) 239, 18, (byte) 128}, true);
        CodecDoctorRun.Stage stage = surface(r, t, a, 200);
        frames(r, stage, a, 200, 228);
        check(r.finishSurface(stage, a, 2200, 2_200_000_000L, true, false), "surface finish");
        CodecDoctorRun.Result good = r.workerFinished(t, a, 2201, true);
        check(good != null && good.imageReader.verdict == CodecDoctorCache.Verdict.PASS
                && good.surfaceView.verdict == CodecDoctorCache.Verdict.PASS, "both stage verdicts");
        check(good.readbackFrames == 1 && good.attemptedFrames == 240
                && good.uniqueSubmittedFrames == 228 && good.droppedFrames == 12, "exact aggregate");
        check(good.matchesScope(a) && !good.matchesScope(scope(owner, screen, 2, 120)), "bound snapshot");
        check(r.workerFinished(t, a, 2202, true) == null, "consume once");
        check(r.begin(a, 2199, true, true, true, true).ticket == null, "clock high-water across runs");

        // Passing pixels cannot prove throughput; a failing image does not invent surface failure.
        t = begin(r, a, 3000);
        image(r, t, a, 3001, new byte[]{(byte) 240, 16, (byte) 128}, true);
        stage = surface(r, t, a, 3010);
        frames(r, stage, a, 3010, 227);
        check(r.finishSurface(stage, a, 5010, 5_010_000_000L, true, false), "below threshold finish");
        CodecDoctorRun.Result result = r.workerFinished(t, a, 5010, true);
        check(result.imageReader.verdict == CodecDoctorCache.Verdict.PASS
                && result.surfaceView.verdict == CodecDoctorCache.Verdict.FAIL, "image != speed");

        t = begin(r, a, 6000);
        image(r, t, a, 6001, null, false);
        stage = surface(r, t, a, 6010);
        frames(r, stage, a, 6010, 240);
        check(r.finishSurface(stage, a, 8010, 8_010_000_000L, true, false), "surface independent");
        result = r.workerFinished(t, a, 8010, true);
        check(result.imageReader.verdict == CodecDoctorCache.Verdict.FAIL
                && result.surfaceView.verdict == CodecDoctorCache.Verdict.PASS, "missing readback fails only image");

        // Duplicate/conflicting outcomes and unattempted output cannot inflate counts.
        t = begin(r, a, 9000);
        image(r, t, a, 9001, new byte[]{(byte) 240, 16, (byte) 128}, true);
        stage = surface(r, t, a, 9010);
        check(!r.surfaceOutcome(stage, a, 9010, true, 0, true), "unattempted output rejected");
        frames(r, stage, a, 9010, 240);
        check(!r.surfaceOutcome(stage, a, 10_930, true, 0, false), "conflicting duplicate rejected");
        check(!r.surfaceAttempt(stage, a, 10_930, true, 240), "ID cap");
        check(r.finishSurface(stage, a, 11_010, 11_010_000_000L, true, false), "malformed surface completes");
        result = r.workerFinished(t, a, 11_010, true);
        check(result.surfaceView.verdict == CodecDoctorCache.Verdict.FAIL
                && result.uniqueSubmittedFrames == 240 && result.droppedFrames == 0, "no inflated counters");

        // Owner/surface/epoch/key changes, ABA and busy/cancelled worker retention.
        long base = 12_000;
        for (CodecDoctorRun.Scope changed : new CodecDoctorRun.Scope[]{
                scope(new Object(), screen, 1, 120), scope(owner, new Object(), 1, 120),
                scope(owner, screen, 2, 120), scope(owner, screen, 1, 90)}) {
            t = begin(r, a, base);
            CodecDoctorRun.Stage stale = r.startImage(t, a, base + 1, true, 1);
            check(!r.observeScope(changed, base + 2, true), "retire on scope change");
            check(!r.observeScope(a, base + 3, true), "ABA cannot revive");
            check(r.begin(a, base + 4, true, true, true, true).reason == CodecDoctorCache.SkipReason.BUSY_SESSION,
                    "cancelled worker retains slot");
            check(r.workerFinished(t, a, base + 5, true) == null, "no cancelled report");
            CodecDoctorRun.Ticket current = begin(r, a, base + 6);
            CodecDoctorRun.Stage fresh = r.startImage(current, a, base + 7, true, 1);
            check(!r.imageReadback(stale, changed, 1, false, 0, null, null, 0, false, false, false),
                    "stale callbacks cannot retire new run");
            check(r.workerFinished(t, a, 1, false) == null, "stale ticket cannot release");
            check(r.imageReadback(fresh, a, base + 8, true, 0, new byte[]{1}, new byte[]{1}, 0, true, true, true),
                    "new stage unaffected");
            check(r.cancel(current), "explicit cancel");
            check(r.workerFinished(current, a, base + 9, true) == null, "cancel result absent");
            base += 100;
        }

        // Clock rollback, stage expiry, oversized frame cap, elapsed-ns provenance.
        t = begin(r, a, 20_000);
        stage = r.startImage(t, a, 20_001, true, 1);
        check(!r.imageReadback(stage, a, 20_000, true, 0, new byte[]{1}, new byte[]{1}, 0, true, true, true),
                "rollback retires");
        check(r.workerFinished(t, a, 20_002, true) == null, "rollback no report");
        t = begin(r, a, 21_000);
        check(r.startImage(t, a, 21_000, true, CodecDoctorRun.MAX_FRAMES + 1) == null, "allocation cap");
        check(r.workerFinished(t, a, 21_000, true) == null, "invalid cap no report");
        t = begin(r, a, 22_000);
        image(r, t, a, 22_001, new byte[]{(byte) 240, 16, (byte) 128}, true);
        stage = surface(r, t, a, 22_010);
        check(r.surfaceAttempt(stage, a, 22_011, true, 0), "one attempt");
        check(r.surfaceOutcome(stage, a, 22_011, true, 0, true), "one submitted");
        check(r.finishSurface(stage, a, 22_011, 24_010_000_000L, true, false), "unproven elapsed handed to classifier");
        result = r.workerFinished(t, a, 22_011, true);
        check(result.surfaceView.verdict == CodecDoctorCache.Verdict.FAIL, "1ms cannot claim 2s");
        // Invalid sample bounds, duplicate and incomplete image readback cannot PASS.
        t = begin(r, a, 23_000);
        stage = r.startImage(t, a, 23_000, true, 3);
        check(!r.imageReadback(stage, a, 23_001, true, 0,
                new byte[CodecDoctorRun.MAX_READBACK_SAMPLES + 1],
                new byte[CodecDoctorRun.MAX_READBACK_SAMPLES + 1], 0, true, true, true), "readback cap");
        check(!r.imageReadback(stage, a, 23_001, true, 0, new byte[]{1}, new byte[]{1},
                0, true, true, true), "duplicate image");
        check(!r.imageReadback(stage, a, 23_002, true, 1, new byte[]{0}, new byte[]{(byte) 255},
                CodecDoctorRun.MAX_SAMPLE_TOLERANCE, true, true, true), "actual pixel mismatch");
        check(r.finishImage(stage, a, 23_003, true, false), "incomplete image finish");
        stage = surface(r, t, a, 23_010);
        check(r.surfaceAttempt(stage, a, 23_011, true, 0), "short attempt");
        check(r.surfaceOutcome(stage, a, 23_011, true, 0, true), "short submitted");
        check(r.finishSurface(stage, a, 23_011, 23_011_000_000L, true, false), "short window");
        result = r.workerFinished(t, a, 23_011, true);
        check(result.imageReader.verdict == CodecDoctorCache.Verdict.FAIL
                && result.surfaceView.verdict == CodecDoctorCache.Verdict.UNKNOWN, "incomplete image and short speed");

        t = begin(r, a, 24_000);
        check(!r.observeScope(a, 24_001, false), "active session retires");
        check(r.workerFinished(t, a, 24_002, true) == null, "no busy report");
        t = begin(r, a, 25_000);
        check(!r.observeScope(a, 37_001, true), "total run cap");
        check(r.workerFinished(t, a, 37_002, true) == null, "no expired run report");

        // A 5-second stage must not claim a 2-second nanosecond window to inflate FPS.
        t = begin(r, a, 38_000);
        image(r, t, a, 38_001, new byte[]{(byte) 240, 16, (byte) 128}, true);
        stage = surface(r, t, a, 38_010);
        frames(r, stage, a, 38_010, 228);
        check(r.finishSurface(stage, a, 43_010, 40_010_000_000L, true, false), "underreported window");
        result = r.workerFinished(t, a, 43_010, true);
        check(result.surfaceView.verdict == CodecDoctorCache.Verdict.FAIL, "5s cannot claim 2s");

        // Quantization tolerance is symmetric; >1ms skew in either direction fails.
        long clockAt = 44_000;
        for (long skewNs : new long[]{-1_000_001L, -1_000_000L, 0L, 1_000_000L, 1_000_001L}) {
            t = begin(r, a, clockAt);
            image(r, t, a, clockAt + 1, new byte[]{(byte) 240, 16, (byte) 128}, true);
            long surfaceAt = clockAt + 10;
            stage = surface(r, t, a, surfaceAt);
            frames(r, stage, a, surfaceAt, 240);
            long finishMs = surfaceAt + 2100;
            check(r.finishSurface(stage, a, finishMs, finishMs * 1_000_000L + skewNs, true, false),
                    "clock precision boundary");
            result = r.workerFinished(t, a, finishMs, true);
            boolean valid = Math.abs(skewNs) <= 1_000_000L;
            check(result.surfaceView.verdict == (valid ? CodecDoctorCache.Verdict.PASS
                    : CodecDoctorCache.Verdict.FAIL), "both directions exact clock tolerance");
            clockAt += 3000;
        }

        t = begin(r, a, Long.MAX_VALUE - 5001);
        stage = r.startImage(t, a, Long.MAX_VALUE - 5001, true, 1);
        check(!r.finishImage(stage, a, Long.MAX_VALUE, true, false), "stage cap near max clock");
        check(r.workerFinished(t, a, Long.MAX_VALUE, true) == null, "expired no report");
        check(r.begin(a, Long.MAX_VALUE - 1, true, true, true, true).ticket == null, "cannot lower high-water");
        System.out.println("CODEC_DOCTOR_RUN_PASS checks=" + checks);
    }
}
