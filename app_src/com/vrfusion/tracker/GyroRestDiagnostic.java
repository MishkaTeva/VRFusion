package com.vrfusion.tracker;

/**
 * One explicit, bounded local diagnostic of observed gyro residual while the
 * user intends to keep the phone still. No sensor registration, pose/recenter,
 * correction, persistence or network. A constant slow rotation (especially
 * yaw around gravity) can be indistinguishable from gyro bias. Never treat a
 * successful observation as proof of stillness, absolute yaw or calibration.
 *
 * All timestamps supplied by the owner are actual nanoseconds in the same
 * monotonic boot clock. One instance belongs to one diagnostic lifetime and
 * must be retired on any observed scope/lifecycle change.
 */
final class GyroRestDiagnostic {
    static final long MIN_SPAN_NS = 1_500_000_000L;
    static final long MAX_DURATION_NS = 3_000_000_000L;
    static final long MAX_SAMPLE_AGE_NS = 100_000_000L;
    static final long MAX_PAIR_SKEW_NS = 25_000_000L;
    static final long MAX_GAP_NS = 100_000_000L;
    static final long MAX_FIRST_DELAY_NS = 250_000_000L;
    static final int MIN_PAIRS = 32, MAX_SAMPLES = 512;

    // Conservative prototype thresholds, NOT calibrated device specifications.
    // Gyro in rad/s, accelerometer in m/s² (including gravity).
    static final double GRAVITY = 9.80665;
    static final double MAX_GYRO_NORM = 0.015;
    static final double MAX_GYRO_RMS = 0.005;
    static final double MAX_GYRO_DRIFT = 0.004;
    static final double MAX_GRAVITY_ERROR = 0.5;
    static final double MAX_ACCEL_RMS = 0.12;
    static final double MAX_ACCEL_DEVIATION = 0.30;
    static final double MAX_ACCEL_DRIFT = 0.15;
    private static final double MAX_COMPONENT = 200.0;

    // MOTION means the prototype rest gate was violated, not proof of motion.
    enum Verdict { COLLECTING, MEASURED, UNKNOWN, MOTION }

    static final class Result {
        final double meanX, meanY, meanZ, gyroMeanNorm, gyroRms, accelRms;
        final long elapsedNs;
        final int pairCount;
        private Result(Stats gyro, Stats accel, long elapsedNs, int pairCount) {
            meanX = gyro.x; meanY = gyro.y; meanZ = gyro.z;
            gyroMeanNorm = norm(meanX, meanY, meanZ);
            gyroRms = gyro.rms; accelRms = accel.rms;
            this.elapsedNs = elapsedNs; this.pairCount = pairCount;
        }
    }

    static final class Outcome {
        final Verdict verdict;
        final Result result; // only MEASURED contains an aggregate
        private Outcome(Verdict verdict, Result result) {
            this.verdict = verdict; this.result = result;
        }
    }

    private static final Outcome COLLECTING = new Outcome(Verdict.COLLECTING, null);
    private static final Outcome UNKNOWN = new Outcome(Verdict.UNKNOWN, null);
    private static final Outcome MOTION = new Outcome(Verdict.MOTION, null);

    private static final class Sample {
        final long time;
        final double x, y, z;
        Sample(long time, double x, double y, double z) {
            this.time = time; this.x = x; this.y = y; this.z = z;
        }
    }

    private final long started;
    private long clock;
    private final Sample[] gyros = new Sample[MAX_SAMPLES], accels = new Sample[MAX_SAMPLES];
    private final int[] gyroPairs = new int[MAX_SAMPLES], accelPairs = new int[MAX_SAMPLES];
    private int gyroCount, accelCount, nextGyro, nextAccel, pairCount;
    private Outcome terminal;

    GyroRestDiagnostic(long startedAtNs) {
        started = clock = startedAtNs;
        if (startedAtNs < 0) terminal = UNKNOWN;
    }

    private static double norm(double x, double y, double z) {
        return Math.sqrt(x*x + y*y + z*z);
    }

    private static boolean component(double value) {
        return Double.isFinite(value) && Math.abs(value) <= MAX_COMPONENT;
    }

    // Subtractions are only performed on ordered nonnegative timestamps, so
    // even a start near Long.MAX_VALUE cannot wrap a deadline or age.
    private boolean clockAt(long now) {
        if (started < 0 || now < started || now < clock || now - started > MAX_DURATION_NS) return false;
        clock = now;
        return true;
    }

    private Outcome retire(Outcome reason) {
        terminal = reason;
        java.util.Arrays.fill(gyros, null);
        java.util.Arrays.fill(accels, null);
        gyroCount = accelCount = nextGyro = nextAccel = pairCount = 0;
        return reason;
    }

    void cancel() { retire(UNKNOWN); }

    boolean gyro(long timestampNs, long receivedAtNs, double x, double y, double z) {
        return observe(true, timestampNs, receivedAtNs, x, y, z);
    }

    boolean accel(long timestampNs, long receivedAtNs, double x, double y, double z) {
        return observe(false, timestampNs, receivedAtNs, x, y, z);
    }

    private boolean observe(boolean gyro, long time, long received, double x, double y, double z) {
        if (terminal != null) return false;
        Sample[] samples = gyro ? gyros : accels;
        int count = gyro ? gyroCount : accelCount;
        if (!clockAt(received) || time < started || time > received || received - time > MAX_SAMPLE_AGE_NS
                || count == MAX_SAMPLES || !component(x) || !component(y) || !component(z)
                || (count == 0 ? time - started > MAX_FIRST_DELAY_NS
                    : time <= samples[count-1].time || time - samples[count-1].time > MAX_GAP_NS)) {
            retire(UNKNOWN);
            return false;
        }
        double magnitude = norm(x, y, z);
        if (gyro ? magnitude > MAX_GYRO_NORM : Math.abs(magnitude - GRAVITY) > MAX_GRAVITY_ERROR) {
            retire(MOTION);
            return false;
        }
        samples[count] = new Sample(time, x, y, z);
        if (gyro) gyroCount++; else accelCount++;
        pairAvailable();
        return terminal == null;
    }

    /**
     * Chronological greedy nearest unused accel. Wait for a real equal/later
     * accel sample before deciding each gyro, then permanently consume that
     * gyro and (if paired) that accel. No interpolation, reuse or rewriting
     * previously assigned pairs. A missing match cannot be manufactured by a
     * later observation outside the skew bound. Greedy is conservative, not
     * a claim to maximize all possible assignments at different sample rates.
     */
    private void pairAvailable() {
        while (nextGyro < gyroCount) {
            long time = gyros[nextGyro].time;
            while (nextAccel < accelCount && accels[nextAccel].time < time
                    && time - accels[nextAccel].time > MAX_PAIR_SKEW_NS) nextAccel++;
            int right = nextAccel;
            while (right < accelCount && accels[right].time < time) right++;
            if (right == accelCount) return; // still waiting for actual watermark

            int best = right;
            long skew = accels[right].time - time;
            if (right > nextAccel) {
                long before = time - accels[right-1].time;
                if (before <= skew) { best = right-1; skew = before; } // ties use earlier
            }
            int g = nextGyro++;
            if (skew > MAX_PAIR_SKEW_NS) continue;

            long aTime = accels[best].time;
            if (pairCount == 0 ? time - started > MAX_FIRST_DELAY_NS || aTime - started > MAX_FIRST_DELAY_NS
                    : time - gyros[gyroPairs[pairCount-1]].time > MAX_GAP_NS
                    || aTime - accels[accelPairs[pairCount-1]].time > MAX_GAP_NS) {
                retire(UNKNOWN); // do not hide an unpaired interval
                return;
            }
            gyroPairs[pairCount] = g;
            accelPairs[pairCount] = best;
            pairCount++;
            nextAccel = best+1;
        }
    }

    private static final class Stats {
        double x, y, z, rms, maxDeviation, drift;
    }

    private static Sample sample(Sample[] values, int[] indices, int i) {
        return values[indices == null ? i : indices[i]];
    }

    // Two-pass centered vector RMS and temporal half-window mean drift. The
    // bounded finite input makes all arithmetic safe; no raw values escape.
    private static Stats stats(Sample[] values, int[] indices, int count) {
        Stats result = new Stats();
        long first = sample(values, indices, 0).time, last = sample(values, indices, count-1).time;
        long midpoint = first + (last-first)/2;
        double ax=0, ay=0, az=0, bx=0, by=0, bz=0;
        int nA=0, nB=0;
        for (int i=0; i<count; i++) {
            Sample s = sample(values, indices, i);
            result.x += s.x; result.y += s.y; result.z += s.z;
            if (s.time <= midpoint) { ax+=s.x; ay+=s.y; az+=s.z; nA++; }
            else { bx+=s.x; by+=s.y; bz+=s.z; nB++; }
        }
        result.x/=count; result.y/=count; result.z/=count;
        double squared=0;
        for (int i=0; i<count; i++) {
            Sample s = sample(values, indices, i);
            double distance = norm(s.x-result.x, s.y-result.y, s.z-result.z);
            squared += distance*distance;
            result.maxDeviation = Math.max(result.maxDeviation, distance);
        }
        result.rms = Math.sqrt(squared/count);
        result.drift = nA==0 || nB==0 ? Double.POSITIVE_INFINITY : norm(ax/nA-bx/nB, ay/nA-by/nB, az/nA-bz/nB);
        return result;
    }

    private static boolean rest(Stats gyro, Stats accel) {
        return gyro.rms <= MAX_GYRO_RMS && gyro.drift <= MAX_GYRO_DRIFT
                && accel.rms <= MAX_ACCEL_RMS && accel.maxDeviation <= MAX_ACCEL_DEVIATION
                && accel.drift <= MAX_ACCEL_DRIFT;
    }

    private boolean streamCurrent(Sample[] values, int count, long now) {
        return count == 0 ? now-started <= MAX_FIRST_DELAY_NS
                : now-values[count-1].time <= MAX_SAMPLE_AGE_NS;
    }

    /**
     * Check actual evidence at the caller's current clock, not callback count
     * or a guessed sampling rate. Missing/stale evidence is not a measurement.
     * MEASURED is returned once and retires all raw samples; the owner may
     * retain only this historical aggregate for the same explicit scope.
     */
    Outcome evaluate(long nowNs) {
        if (terminal != null) return terminal;
        if (!clockAt(nowNs) || !streamCurrent(gyros, gyroCount, nowNs)
                || !streamCurrent(accels, accelCount, nowNs)) return retire(UNKNOWN);

        if (pairCount >= MIN_PAIRS) {
            long firstG = gyros[gyroPairs[0]].time, lastG = gyros[gyroPairs[pairCount-1]].time;
            long firstA = accels[accelPairs[0]].time, lastA = accels[accelPairs[pairCount-1]].time;
            // Use the measured interval common to both paired streams,
            // not two independent spans or their later receipt times.
            long span = Math.min(lastG,lastA)-Math.max(firstG,firstA);
            if (span >= MIN_SPAN_NS && nowNs-lastG <= MAX_SAMPLE_AGE_NS && nowNs-lastA <= MAX_SAMPLE_AGE_NS) {
                // Even unpaired input participates in the rest gate. Dropping
                // a sample for pairing must not discard evidence of movement.
                Stats allG = stats(gyros, null, gyroCount), allA = stats(accels, null, accelCount);
                Stats pairedG = stats(gyros, gyroPairs, pairCount), pairedA = stats(accels, accelPairs, pairCount);
                if (!rest(allG, allA) || !rest(pairedG, pairedA)) return retire(MOTION);
                Result result = new Result(pairedG, pairedA, span, pairCount);
                retire(UNKNOWN);
                return new Outcome(Verdict.MEASURED, result);
            }
        }
        return nowNs-started >= MAX_DURATION_NS ? retire(UNKNOWN) : COLLECTING;
    }
}
