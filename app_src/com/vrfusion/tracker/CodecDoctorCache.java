package com.vrfusion.tracker;

import java.util.Objects;

/**
 * Pure cache-key and three-tier evidence contract for pre-session "Codec Doctor" (F6 / O4 / K6).
 * Strictly separates:
 *   1) advertised  - static capability advertisement (NEVER proves correctness or speed)
 *   2) imageReader - synthetic decoded correctness (YUV/range/color/HDR metadata)
 *   3) surfaceView - live unique-frame display throughput on negotiated refresh rate
 * Each evidence tier carries its own timestamp and enum SkipReason (no raw strings).
 * No Android SDK dependency; safe to test with javac --release 8.
 */
final class CodecDoctorCache {
    static final int PROBE_SCHEMA_VERSION = 1;
    static final long DEFAULT_TTL_MS = 7L * 24L * 60L * 60L * 1000L; // 7 days

    enum Verdict { UNKNOWN, PASS, FAIL, SKIPPED }

    enum SkipReason {
        NONE,
        NO_HARDWARE,
        BUSY_SESSION,
        USER_DISABLED,
        UNSUPPORTED_PROFILE,
        ERROR
    }

    static final class Evidence {
        final Verdict verdict;
        final SkipReason skipReason;
        final long measuredAtMs;

        Evidence(Verdict verdict, SkipReason skipReason, long measuredAtMs) {
            this.verdict = verdict != null ? verdict : Verdict.UNKNOWN;
            this.skipReason = skipReason != null ? skipReason : SkipReason.ERROR;
            this.measuredAtMs = measuredAtMs;
        }

        boolean freshAt(long nowMs, long ttlMs) {
            return ttlMs > 0L && measuredAtMs >= 0L && nowMs >= measuredAtMs && (nowMs - measuredAtMs) < ttlMs;
        }

        boolean passedAt(long nowMs, long ttlMs) {
            return verdict == Verdict.PASS
                    && skipReason == SkipReason.NONE
                    && freshAt(nowMs, ttlMs);
        }
    }

    static final class CacheKey {
        final int probeSchemaVersion;
        final String appVersion;
        final String buildFingerprint;
        final String codecName;
        final String codecVersion;
        final String gpuDriver;
        final String transport;
        final String profile;
        final String colorFormat;
        final int width;
        final int height;
        final int targetHz;

        private CacheKey(int probeSchemaVersion, String appVersion,
                         String buildFingerprint, String codecName, String codecVersion,
                         String gpuDriver, String transport, String profile,
                         String colorFormat, int width, int height, int targetHz) {
            this.probeSchemaVersion = probeSchemaVersion;
            this.appVersion = appVersion;
            this.buildFingerprint = buildFingerprint;
            this.codecName = codecName;
            this.codecVersion = codecVersion;
            this.gpuDriver = gpuDriver;
            this.transport = transport;
            this.profile = profile;
            this.colorFormat = colorFormat;
            this.width = width;
            this.height = height;
            this.targetHz = targetHz;
        }

        static CacheKey create(int probeSchemaVersion, String appVersion,
                               String buildFingerprint, String codecName, String codecVersion,
                               String gpuDriver, String transport, String profile,
                               String colorFormat, int width, int height, int targetHz) {
            if (probeSchemaVersion != PROBE_SCHEMA_VERSION) return null;
            if (blank(appVersion) || blank(buildFingerprint) || blank(codecName) || blank(codecVersion)
                    || blank(gpuDriver) || blank(transport) || blank(profile) || blank(colorFormat)) {
                return null;
            }
            if (width <= 0 || height <= 0 || targetHz <= 0) {
                return null;
            }
            return new CacheKey(probeSchemaVersion, appVersion, buildFingerprint, codecName,
                    codecVersion, gpuDriver, transport, profile, colorFormat, width, height, targetHz);
        }

        private static boolean blank(String s) {
            return s == null || s.trim().isEmpty();
        }

        @Override
        public boolean equals(Object o) {
            if (this == o) return true;
            if (!(o instanceof CacheKey)) return false;
            CacheKey other = (CacheKey) o;
            return probeSchemaVersion == other.probeSchemaVersion
                    && width == other.width
                    && height == other.height
                    && targetHz == other.targetHz
                    && appVersion.equals(other.appVersion)
                    && buildFingerprint.equals(other.buildFingerprint)
                    && codecName.equals(other.codecName)
                    && codecVersion.equals(other.codecVersion)
                    && gpuDriver.equals(other.gpuDriver)
                    && transport.equals(other.transport)
                    && profile.equals(other.profile)
                    && colorFormat.equals(other.colorFormat);
        }

        @Override
        public int hashCode() {
            return Objects.hash(probeSchemaVersion, appVersion, buildFingerprint, codecName,
                    codecVersion, gpuDriver, transport, profile, colorFormat, width, height, targetHz);
        }
    }

    static final class Record {
        final CacheKey key;
        final Evidence advertised;
        final Evidence imageReader;
        final Evidence surfaceView;
        final Evidence recoveryAfterDrop;

        Record(CacheKey key, Evidence advertised, Evidence imageReader,
               Evidence surfaceView, Evidence recoveryAfterDrop) {
            this.key = Objects.requireNonNull(key, "key");
            this.advertised = Objects.requireNonNull(advertised, "advertised");
            this.imageReader = Objects.requireNonNull(imageReader, "imageReader");
            this.surfaceView = Objects.requireNonNull(surfaceView, "surfaceView");
            this.recoveryAfterDrop = Objects.requireNonNull(recoveryAfterDrop, "recoveryAfterDrop");
        }

        /** Advertised and ImageReader PASS never imply live SurfaceView throughput. */
        boolean isSurfaceSpeedVerified(CacheKey currentKey, long nowMs, long ttlMs) {
            return currentKey != null && key.equals(currentKey)
                    && surfaceView.passedAt(nowMs, ttlMs);
        }

        /** Requires matching key and fresh PASS+NONE for imageReader, surfaceView, and recovery. */
        boolean isProfileVerified(CacheKey currentKey, long nowMs, long ttlMs) {
            return currentKey != null && key.equals(currentKey)
                    && imageReader.passedAt(nowMs, ttlMs)
                    && surfaceView.passedAt(nowMs, ttlMs)
                    && recoveryAfterDrop.passedAt(nowMs, ttlMs);
        }
    }
}
