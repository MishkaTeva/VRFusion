package com.vrfusion.tracker;

public class CodecDoctorCacheTest {
    public static void main(String[] args) {
        final int schema = CodecDoctorCache.PROBE_SCHEMA_VERSION;
        final CodecDoctorCache.CacheKey base = CodecDoctorCache.CacheKey.create(
                schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2",
                "mali-r44", "usb", "hevc-main10-hdr10", "p010", 2160, 1080, 120);
        if (base == null) throw new AssertionError("valid key rejected");

        // Invalid keys fail closed to null (including schema mismatch).
        if (CodecDoctorCache.CacheKey.create(schema + 1, "2.2.0", "fp", "c", "1", "g", "usb", "p", "nv12", 2160, 1080, 90) != null)
            throw new AssertionError("schema mismatch accepted");
        if (CodecDoctorCache.CacheKey.create(schema, "", "fp", "c", "1", "g", "usb", "p", "nv12", 2160, 1080, 90) != null)
            throw new AssertionError("blank appVersion accepted");
        if (CodecDoctorCache.CacheKey.create(schema, "2.2.0", "", "c", "1", "g", "usb", "p", "nv12", 2160, 1080, 90) != null)
            throw new AssertionError("blank fingerprint accepted");
        if (CodecDoctorCache.CacheKey.create(schema, "2.2.0", "fp", "c", "1", "g", "usb", "p", "nv12", 0, 1080, 90) != null)
            throw new AssertionError("zero width accepted");
        if (CodecDoctorCache.CacheKey.create(schema, "2.2.0", "fp", "c", "1", "g", "usb", "p", "nv12", 2160, 1080, -1) != null)
            throw new AssertionError("negative hz accepted");

        final long t0 = 1_000_000L;
        final long ttl = 60_000L;
        final CodecDoctorCache.Evidence advPass = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, t0);
        final CodecDoctorCache.Evidence irPass = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, t0);
        final CodecDoctorCache.Evidence svSkip = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.SKIPPED, CodecDoctorCache.SkipReason.BUSY_SESSION, t0);
        final CodecDoctorCache.Evidence svPass = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, t0);
        final CodecDoctorCache.Evidence recPass = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, t0);
        final CodecDoctorCache.Evidence recFail = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.ERROR, t0);
        final CodecDoctorCache.Evidence recStale = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, t0 - ttl);
        final CodecDoctorCache.Evidence contradictoryPass = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.BUSY_SESSION, t0);

        // Hard safeguard (022 + 026): PASS with non-NONE or null skipReason MUST fail closed.
        if (contradictoryPass.passedAt(t0 + 100L, ttl))
            throw new AssertionError("contradictory PASS+BUSY_SESSION must fail closed");
        if (new CodecDoctorCache.Evidence(CodecDoctorCache.Verdict.PASS, null, t0).passedAt(t0 + 100L, ttl))
            throw new AssertionError("null skipReason must fail closed");
        CodecDoctorCache.Record badSkip = new CodecDoctorCache.Record(base, advPass, irPass, contradictoryPass, recPass);
        if (badSkip.isSurfaceSpeedVerified(base, t0 + 100L, ttl) || badSkip.isProfileVerified(base, t0 + 100L, ttl))
            throw new AssertionError("contradictory SurfaceView evidence must not verify");

        // Hard F6/O4 invariant: advertised + ImageReader PASS alone do NOT prove SurfaceView speed.
        CodecDoctorCache.Record irOnly = new CodecDoctorCache.Record(base, advPass, irPass, svSkip, recPass);
        if (irOnly.isSurfaceSpeedVerified(base, t0 + 100L, ttl))
            throw new AssertionError("ImageReader PASS must NOT prove SurfaceView speed");
        if (irOnly.isProfileVerified(base, t0 + 100L, ttl))
            throw new AssertionError("ImageReader PASS alone must NOT verify profile");

        // Stale ImageReader + fresh SurfaceView MUST NOT merge into a verified profile.
        CodecDoctorCache.Evidence irStale = new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, t0 - ttl);
        CodecDoctorCache.Record staleIr = new CodecDoctorCache.Record(base, advPass, irStale, svPass, recPass);
        if (!staleIr.isSurfaceSpeedVerified(base, t0 + 100L, ttl))
            throw new AssertionError("fresh SurfaceView should still be valid independently");
        if (staleIr.isProfileVerified(base, t0 + 100L, ttl))
            throw new AssertionError("stale ImageReader must NOT merge with fresh SurfaceView");

        // Missing/failed/stale recovery blocks full verification.
        CodecDoctorCache.Record noRecovery = new CodecDoctorCache.Record(base, advPass, irPass, svPass, recFail);
        if (!noRecovery.isSurfaceSpeedVerified(base, t0 + 100L, ttl))
            throw new AssertionError("SurfaceView speed should be PASS");
        if (noRecovery.isProfileVerified(base, t0 + 100L, ttl))
            throw new AssertionError("failed recovery must block profile verification");
        CodecDoctorCache.Record staleRecovery = new CodecDoctorCache.Record(base, advPass, irPass, svPass, recStale);
        if (staleRecovery.isProfileVerified(base, t0 + 100L, ttl))
            throw new AssertionError("stale recovery must block profile verification");

        // Advertised FAIL / SKIPPED does not pretend to be correctness; full PASS checks TTL boundaries.
        CodecDoctorCache.Record ok = new CodecDoctorCache.Record(base, advPass, irPass, svPass, recPass);
        if (!ok.isProfileVerified(base, t0 + ttl - 1L, ttl))
            throw new AssertionError("valid at ttl-1");
        if (ok.isProfileVerified(base, t0 + ttl, ttl))
            throw new AssertionError("must expire at exact ttl");
        if (ok.isProfileVerified(base, t0 - 1L, ttl))
            throw new AssertionError("clock rollback must fail closed");

        // Every mutable key field change (including appVersion and height) invalidates cache entry.
        CodecDoctorCache.CacheKey[] changed = {
            CodecDoctorCache.CacheKey.create(schema, "2.2.1", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2", "mali-r44", "usb", "hevc-main10-hdr10", "p010", 2160, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-2", "c2.exynos.hevc.decoder", "1.0.2", "mali-r44", "usb", "hevc-main10-hdr10", "p010", 2160, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.qti.hevc.decoder", "1.0.2", "mali-r44", "usb", "hevc-main10-hdr10", "p010", 2160, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.3", "mali-r44", "usb", "hevc-main10-hdr10", "p010", 2160, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2", "mali-r45", "usb", "hevc-main10-hdr10", "p010", 2160, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2", "mali-r44", "wifi", "hevc-main10-hdr10", "p010", 2160, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2", "mali-r44", "usb", "hevc-main-sdr", "p010", 2160, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2", "mali-r44", "usb", "hevc-main10-hdr10", "nv12", 2160, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2", "mali-r44", "usb", "hevc-main10-hdr10", "p010", 1920, 1080, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2", "mali-r44", "usb", "hevc-main10-hdr10", "p010", 2160, 1200, 120),
            CodecDoctorCache.CacheKey.create(schema, "2.2.0", "android/14/build-1", "c2.exynos.hevc.decoder", "1.0.2", "mali-r44", "usb", "hevc-main10-hdr10", "p010", 2160, 1080, 90),
        };
        for (CodecDoctorCache.CacheKey k : changed) {
            if (ok.isProfileVerified(k, t0 + 100L, ttl))
                throw new AssertionError("changed cache key must invalidate record");
        }
        System.out.println("CODEC_DOCTOR_CACHE_PASS");
    }
}
