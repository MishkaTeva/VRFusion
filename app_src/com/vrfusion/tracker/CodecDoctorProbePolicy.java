package com.vrfusion.tracker;

import java.math.BigInteger;

/**
 * Pure, fail-closed preflight and raw-evidence classification policy for Codec Doctor (F6).
 * Strictly separates advertised capabilities from measured ImageReader, SurfaceView, and
 * drop-recovery evidence. Never accesses hardware, threads, timers, or settings.
 * No Android SDK dependency; safe to test with javac --release 8.
 */
final class CodecDoctorProbePolicy {
    private static final BigInteger NS_PER_SEC_X_PERMILLE = BigInteger.valueOf(1_000_000_000_000L);
    private static final BigInteger NS_PER_MS = BigInteger.valueOf(1_000_000L);

    private CodecDoctorProbePolicy() {}

    /** Explicit opt-in and session-safety gate evaluated before any probe starts. */
    static CodecDoctorCache.SkipReason checkPreflight(boolean userOptIn, boolean sessionIdle,
            boolean hasHardwareDecoder, boolean profileSupported) {
        if (!userOptIn) return CodecDoctorCache.SkipReason.USER_DISABLED;
        if (!sessionIdle) return CodecDoctorCache.SkipReason.BUSY_SESSION;
        if (!hasHardwareDecoder) return CodecDoctorCache.SkipReason.NO_HARDWARE;
        if (!profileSupported) return CodecDoctorCache.SkipReason.UNSUPPORTED_PROFILE;
        return CodecDoctorCache.SkipReason.NONE;
    }

    /** Overflow-safe monotonic interval check for a single bounded probe stage. */
    static boolean isIntervalValid(long startMs, long measuredAtMs, long maxDurationMs) {
        return startMs >= 0L && measuredAtMs >= startMs && maxDurationMs > 0L
                && (measuredAtMs - startMs) <= maxDurationMs;
    }

    /** Static capability advertisement only; cannot be used to prove decoded output or speed. */
    static CodecDoctorCache.Evidence classifyAdvertised(boolean advertisedSupported, long measuredAtMs) {
        if (measuredAtMs < 0L) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.UNKNOWN, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        return advertisedSupported
                ? new CodecDoctorCache.Evidence(
                        CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, measuredAtMs)
                : new CodecDoctorCache.Evidence(
                        CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.UNSUPPORTED_PROFILE, measuredAtMs);
    }

    /** Real ImageReader decoded correctness evidence (format, color range, and HDR metadata). */
    static CodecDoctorCache.Evidence classifyImageReader(long startMs, long measuredAtMs, long maxDurationMs,
            int decodedFrames, boolean formatMatched, boolean colorRangeMatched,
            boolean hdrMetadataMatched, boolean codecError) {
        if (startMs < 0L || measuredAtMs < startMs || maxDurationMs <= 0L) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.UNKNOWN, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        if (!isIntervalValid(startMs, measuredAtMs, maxDurationMs) || codecError || decodedFrames <= 0
                || !formatMatched || !colorRangeMatched || !hdrMetadataMatched) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        return new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, measuredAtMs);
    }

    /**
     * Real SurfaceView throughput-only evidence (NOT visual quality or loss-ratio certification)
     * over a caller-provided sustained monotonic window. Aggregates must come from real validated
     * unique submitted output; no production caller exists yet.
     * Enforces overflow-safe provenance: {@code attemptedFrames >= 0}, {@code uniqueSubmittedFrames >= 0},
     * {@code droppedFrames >= 0}, and {@code (long) uniqueSubmittedFrames + droppedFrames <= attemptedFrames}.
     * {@code minWindowNs} is caller-provided; {@code elapsedNs} must fit both {@code maxDurationMs}
     * and the actual observed stage duration {@code (measuredAtMs - startMs)} with at most 1 ms
     * truncation tolerance on the same monotonic clock source.
     */
    static CodecDoctorCache.Evidence classifySurfaceView(long startMs, long measuredAtMs, long maxDurationMs,
            long minWindowNs, long elapsedNs, int targetHz, int attemptedFrames, int uniqueSubmittedFrames,
            int droppedFrames, int minRatePermille, boolean codecError) {
        if (startMs < 0L || measuredAtMs < startMs || maxDurationMs <= 0L || minWindowNs <= 0L
                || targetHz <= 0 || minRatePermille <= 0 || minRatePermille > 1000
                || attemptedFrames < 0 || uniqueSubmittedFrames < 0 || droppedFrames < 0) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.UNKNOWN, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        if ((long) uniqueSubmittedFrames + (long) droppedFrames > (long) attemptedFrames) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        if (!isIntervalValid(startMs, measuredAtMs, maxDurationMs) || codecError || uniqueSubmittedFrames <= 0) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        if (elapsedNs < minWindowNs) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.UNKNOWN, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        BigInteger elapsed = BigInteger.valueOf(elapsedNs);
        BigInteger observedBoundNs = BigInteger.valueOf(measuredAtMs - startMs)
                .add(BigInteger.ONE)
                .multiply(NS_PER_MS);
        BigInteger maxBoundNs = BigInteger.valueOf(maxDurationMs).multiply(NS_PER_MS);
        if (elapsed.compareTo(observedBoundNs) > 0 || elapsed.compareTo(maxBoundNs) > 0) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        BigInteger lhs = BigInteger.valueOf(uniqueSubmittedFrames).multiply(NS_PER_SEC_X_PERMILLE);
        BigInteger rhs = BigInteger.valueOf(targetHz)
                .multiply(BigInteger.valueOf(minRatePermille))
                .multiply(elapsed);
        if (lhs.compareTo(rhs) < 0) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        return new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, measuredAtMs);
    }

    /** Recovery evidence requires an actual injected drop, bounded latency fitting the observed stage, and unique post-drop frames. */
    static CodecDoctorCache.Evidence classifyRecovery(long startMs, long measuredAtMs, long maxDurationMs,
            boolean dropInjected, boolean recoveredAfterDrop, long recoveryLatencyMs,
            long maxRecoveryLatencyMs, int postDropFrames, boolean codecError) {
        if (startMs < 0L || measuredAtMs < startMs || maxDurationMs <= 0L || maxRecoveryLatencyMs <= 0L) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.UNKNOWN, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        if (!isIntervalValid(startMs, measuredAtMs, maxDurationMs) || codecError) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        if (!dropInjected) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.UNKNOWN, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        long observedMs = measuredAtMs - startMs;
        if (!recoveredAfterDrop || recoveryLatencyMs < 0L || recoveryLatencyMs > maxRecoveryLatencyMs
                || recoveryLatencyMs > observedMs || postDropFrames <= 0) {
            return new CodecDoctorCache.Evidence(
                    CodecDoctorCache.Verdict.FAIL, CodecDoctorCache.SkipReason.ERROR, measuredAtMs);
        }
        return new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.PASS, CodecDoctorCache.SkipReason.NONE, measuredAtMs);
    }
}
