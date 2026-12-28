package com.vrfusion.tracker;

/** Pure deterministic boundary and negative tests for CodecDoctorProbePolicy. */
public final class CodecDoctorProbePolicyTest {
    private static void check(boolean ok, String msg) {
        if (!ok) throw new AssertionError(msg);
    }

    public static void main(String[] args) {
        // Preflight precedence: opt-in > session idle > hardware > profile.
        check(CodecDoctorProbePolicy.checkPreflight(false, false, false, false)
                == CodecDoctorCache.SkipReason.USER_DISABLED, "opt-in must win");
        check(CodecDoctorProbePolicy.checkPreflight(true, false, false, false)
                == CodecDoctorCache.SkipReason.BUSY_SESSION, "busy session must win");
        check(CodecDoctorProbePolicy.checkPreflight(true, true, false, false)
                == CodecDoctorCache.SkipReason.NO_HARDWARE, "no hardware must win");
        check(CodecDoctorProbePolicy.checkPreflight(true, true, true, false)
                == CodecDoctorCache.SkipReason.UNSUPPORTED_PROFILE, "unsupported profile must win");
        check(CodecDoctorProbePolicy.checkPreflight(true, true, true, true)
                == CodecDoctorCache.SkipReason.NONE, "valid preflight must pass");

        // Monotonic interval bounds.
        check(CodecDoctorProbePolicy.isIntervalValid(100L, 100L, 1L), "zero elapsed valid");
        check(CodecDoctorProbePolicy.isIntervalValid(100L, 1100L, 1000L), "exact deadline valid");
        check(!CodecDoctorProbePolicy.isIntervalValid(100L, 1101L, 1000L), "past deadline rejected");
        check(!CodecDoctorProbePolicy.isIntervalValid(100L, 99L, 1000L), "rollback rejected");
        check(!CodecDoctorProbePolicy.isIntervalValid(-1L, 0L, 1000L), "negative start rejected");
        check(!CodecDoctorProbePolicy.isIntervalValid(0L, 0L, 0L), "zero budget rejected");

        // Advertised tier stays strictly isolated.
        CodecDoctorCache.Evidence advOk = CodecDoctorProbePolicy.classifyAdvertised(true, 100L);
        check(advOk.passedAt(100L, 1000L), "advertised supported should be PASS");
        CodecDoctorCache.Evidence advNo = CodecDoctorProbePolicy.classifyAdvertised(false, 100L);
        check(advNo.verdict == CodecDoctorCache.Verdict.FAIL
                && advNo.skipReason == CodecDoctorCache.SkipReason.UNSUPPORTED_PROFILE, "advertised unsupported");
        CodecDoctorCache.Evidence advNeg = CodecDoctorProbePolicy.classifyAdvertised(true, -1L);
        check(advNeg.verdict == CodecDoctorCache.Verdict.UNKNOWN
                && advNeg.skipReason == CodecDoctorCache.SkipReason.ERROR, "negative timestamp unknown");

        // ImageReader correctness: real frames + format + range + HDR + deadline.
        check(CodecDoctorProbePolicy.classifyImageReader(100L, 600L, 1000L, 5, true, true, true, false)
                .passedAt(600L, 1000L), "valid ImageReader PASS");
        check(CodecDoctorProbePolicy.classifyImageReader(100L, 600L, 1000L, 0, true, true, true, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "zero decoded frames FAIL");
        check(CodecDoctorProbePolicy.classifyImageReader(100L, 600L, 1000L, 5, false, true, true, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "format mismatch FAIL");
        check(CodecDoctorProbePolicy.classifyImageReader(100L, 600L, 1000L, 5, true, false, true, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "color range mismatch FAIL");
        check(CodecDoctorProbePolicy.classifyImageReader(100L, 600L, 1000L, 5, true, true, false, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "HDR metadata mismatch FAIL");
        check(CodecDoctorProbePolicy.classifyImageReader(100L, 600L, 1000L, 5, true, true, true, true)
                .verdict == CodecDoctorCache.Verdict.FAIL, "codec error FAIL");
        check(CodecDoctorProbePolicy.classifyImageReader(100L, 1101L, 1000L, 5, true, true, true, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "deadline exceeded FAIL");
        check(CodecDoctorProbePolicy.classifyImageReader(100L, 99L, 1000L, 5, true, true, true, false)
                .verdict == CodecDoctorCache.Verdict.UNKNOWN, "clock rollback UNKNOWN");

        // SurfaceView throughput: sustained window, coherent attempted/unique/dropped, exact integer rate, no overflow.
        long twoSecNs = 2_000_000_000L;
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, 240, 228, 12, 950, false)
                .passedAt(2100L, 1000L), "exact 95% of 120Hz over 2s PASS");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, 240, 227, 13, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "below 95% of 120Hz FAIL");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2099L, 5000L, twoSecNs, twoSecNs - 1L, 120, 240, 240, 0, 950, false)
                .verdict == CodecDoctorCache.Verdict.UNKNOWN, "window too short UNKNOWN");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, 0, 0, 0, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "zero unique frames FAIL");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, 240, 240, -1, 950, false)
                .verdict == CodecDoctorCache.Verdict.UNKNOWN, "negative dropped counter UNKNOWN");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, -1, 240, 0, 950, false)
                .verdict == CodecDoctorCache.Verdict.UNKNOWN, "negative attempted counter UNKNOWN");
        // Impossible counter provenance (overflow-safe unique + dropped > attempted).
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, 240, 240, Integer.MAX_VALUE, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "dropped=INT_MAX with 240 attempted FAIL");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, 240, 240, 1, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "unique+dropped>attempted FAIL");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, 240, 240, 0, 1001, false)
                .verdict == CodecDoctorCache.Verdict.UNKNOWN, "invalid permille UNKNOWN");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, 5_000_000_001L, 120, 600, 600, 0, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "elapsedNs exceeding maxDurationMs FAIL");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2100L, 5000L, twoSecNs, twoSecNs, 120, 240, 240, 0, 950, true)
                .verdict == CodecDoctorCache.Verdict.FAIL, "SurfaceView codec error FAIL");
        // Overflow safety on large elapsedNs (no silent wrap to PASS).
        check(CodecDoctorProbePolicy.classifySurfaceView(
                0L, 1L, Long.MAX_VALUE, 1L, Long.MAX_VALUE, 120, 1, 1, 0, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "huge elapsedNs overflow-safe FAIL");
        // Adversarial: 1 ms actual observed stage cannot claim 2 s / 240 frames PASS.
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 101L, 5000L, twoSecNs, twoSecNs, 120, 240, 240, 0, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "1ms observed stage with 2s elapsedNs FAIL");
        // Exact <=1 ms ms-truncation tolerance on same monotonic source.
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2099L, 5000L, twoSecNs, twoSecNs, 120, 240, 240, 0, 950, false)
                .passedAt(2099L, 1000L), "1999ms observed with 2000ms elapsedNs PASS");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2098L, 5000L, twoSecNs, twoSecNs, 120, 240, 240, 0, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "1998ms observed with 2000ms elapsedNs FAIL");
        // Overflow safety when observedMs == Long.MAX_VALUE (must not wrap observedBoundNs negative).
        check(CodecDoctorProbePolicy.classifySurfaceView(
                0L, Long.MAX_VALUE, Long.MAX_VALUE, twoSecNs, twoSecNs, 120, 240, 240, 0, 950, false)
                .passedAt(Long.MAX_VALUE, 1000L), "Long.MAX_VALUE observedMs valid rate PASS");
        check(CodecDoctorProbePolicy.classifySurfaceView(
                0L, Long.MAX_VALUE, Long.MAX_VALUE, twoSecNs, twoSecNs, 120, 240, 227, 13, 950, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "Long.MAX_VALUE observedMs low rate FAIL");

        // Recovery requires actual drop injection + bounded latency fitting observed stage + post-drop frames.
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 800L, 2000L, true, true, 500L, 500L, 1, false)
                .passedAt(800L, 1000L), "valid exact-latency recovery PASS");
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 600L, 2000L, true, true, 500L, 500L, 1, false)
                .passedAt(600L, 1000L), "latency equal to observedMs PASS");
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 599L, 2000L, true, true, 500L, 500L, 1, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "latency exceeding observedMs by 1ms FAIL");
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 101L, 2000L, true, true, 500L, 500L, 5, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "1ms observed stage with 500ms latency FAIL");
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 800L, 2000L, false, true, 100L, 500L, 5, false)
                .verdict == CodecDoctorCache.Verdict.UNKNOWN, "no injected drop UNKNOWN");
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 800L, 2000L, true, false, 100L, 500L, 5, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "unrecovered FAIL");
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 800L, 2000L, true, true, 501L, 500L, 5, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "late recovery FAIL");
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 800L, 2000L, true, true, 100L, 500L, 0, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "zero post-drop frames FAIL");
        check(CodecDoctorProbePolicy.classifyRecovery(100L, 800L, 2000L, true, true, -1L, 500L, 5, false)
                .verdict == CodecDoctorCache.Verdict.FAIL, "negative latency FAIL");

        // Integration check with existing Cache/Store: advertised PASS alone never verifies profile.
        CodecDoctorCache.CacheKey key = CodecDoctorCache.CacheKey.create(
                CodecDoctorCache.PROBE_SCHEMA_VERSION, "2.2.0", "fp", "codec", "1", "gpu",
                "usb", "hevc-main10", "p010", 1920, 1080, 120);
        check(key != null, "valid key");
        CodecDoctorStore store = new CodecDoctorStore();
        CodecDoctorStore.Ticket ticket = store.begin(key, 100L);
        CodecDoctorCache.Evidence svShort = CodecDoctorProbePolicy.classifySurfaceView(
                100L, 2000L, 5000L, twoSecNs, twoSecNs - 1L, 120, 240, 240, 0, 950, false);
        CodecDoctorCache.Record incomplete = new CodecDoctorCache.Record(
                key,
                CodecDoctorProbePolicy.classifyAdvertised(true, 100L),
                CodecDoctorProbePolicy.classifyImageReader(100L, 500L, 1000L, 5, true, true, true, false),
                svShort,
                CodecDoctorProbePolicy.classifyRecovery(100L, 800L, 2000L, true, true, 100L, 500L, 5, false));
        check(store.complete(ticket, incomplete, 2000L), "store accepts valid interval record");
        check(!store.isSurfaceSpeedVerified(key, 2000L), "short window must not verify surface speed");
        check(!store.isProfileVerified(key, 2000L), "short window must not verify profile");

        System.out.println("CODEC_DOCTOR_PROBE_POLICY_PASS");
    }
}
