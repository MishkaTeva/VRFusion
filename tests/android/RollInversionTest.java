package com.vrfusion.tracker;

public final class RollInversionTest {
    private static float[] multiply(float[] a, float[] b) {
        float[] r = new float[9];
        for (int i = 0; i < 3; i++)
            for (int j = 0; j < 3; j++)
                for (int k = 0; k < 3; k++) r[3*i+j] += a[3*i+k] * b[3*k+j];
        return r;
    }

    private static float[] axis(int axis, double angle) {
        float[] r = {1,0,0,0,1,0,0,0,1};
        int j = (axis + 1) % 3, k = (axis + 2) % 3;
        float c = (float) Math.cos(angle), s = (float) Math.sin(angle);
        r[j*3+j] = r[k*3+k] = c;
        r[j*3+k] = -s;
        r[k*3+j] = s;
        return r;
    }

    private static float[] pose(double yaw, double pitch, double roll) {
        return multiply(multiply(axis(1, yaw), axis(0, pitch)), axis(2, roll));
    }

    private static float[] corrected(float[] r) {
        float[] out = new float[9];
        RollInversion.correct(r, out, 0f);
        return out;
    }

    private static void equal(float[] a, float[] b, float epsilon) {
        for (int i = 0; i < a.length; i++) {
            if (!(Math.abs(a[i] - b[i]) < epsilon)) {
                throw new AssertionError(i + ": expected " + b[i] + ", got " + a[i]);
            }
        }
    }

    private static void testGyro(float[] r, float wx, float wy, float wz) {
        double dt = 0.0005;
        float[] ahead = multiply(r, multiply(multiply(axis(0, wx*dt), axis(1, wy*dt)), axis(2, wz*dt)));
        float[] behind = multiply(r, multiply(multiply(axis(0, -wx*dt), axis(1, -wy*dt)), axis(2, -wz*dt)));
        float[] before = corrected(behind), after = corrected(ahead), base = corrected(r);
        float[] wt = new float[9];
        for (int i = 0; i < 3; i++) {
            for (int j = 0; j < 3; j++) {
                for (int k = 0; k < 3; k++) {
                    wt[3*i+j] += (float) ((after[3*i+k]-before[3*i+k])/(2*dt))*base[3*j+k];
                }
            }
        }
        float[] omega = new float[3];
        RollInversion.worldGyro(r, wx, wy, wz, true, omega);
        equal(omega, new float[]{(wt[7]-wt[5])/2, (wt[2]-wt[6])/2, (wt[3]-wt[1])/2}, 0.002f);
        RollInversion.worldGyro(r, wx, wy, wz, false, omega);
        equal(omega, new float[]{r[0]*wx+r[1]*wy+r[2]*wz, r[3]*wx+r[4]*wy+r[5]*wz,
                r[6]*wx+r[7]*wy+r[8]*wz}, 1e-7f);
    }

    public static void main(String[] args) {
        for (double p : new double[]{0, .45, Math.PI/2, -Math.PI/2, 1.65, -1.65}) {
            if (!RollInversion.validRotationMatrix(pose(.72,p,.85))) throw new AssertionError("valid SO(3) rejected: " + p);
        }
        for (float[] bad : new float[][]{new float[9], {1,0,0, 1,0,0, 0,0,1},
                {1,0,0,0,1,0,0,0,-1}, {1,0,0,0,1,0,0,0,0.2f},
                {1,0,0,0,Float.NaN,0,0,0,1}, {Float.MAX_VALUE,0,0,0,1,0,0,0,1}}) {
            if (RollInversion.validRotationMatrix(bad)) throw new AssertionError("malformed rotation basis accepted");
        }
        equal(corrected(pose(0, 0, .45)), pose(0, 0, -.45), 1e-6f);
        equal(corrected(pose(0, -.75, 0)), pose(0, -.75, 0), 1e-6f);
        equal(corrected(pose(.72, -.49, .85)), pose(.72, -.49, -.85), 1e-6f);
        testGyro(pose(0, 0, 0), 0, 0, 1);
        testGyro(pose(.72, -.49, .85), .21f, -.52f, .37f);
        testGyro(pose(-.6, .58, -.65), -.3f, .2f, -.7f);
        for (double near : new double[]{Math.PI/2, -Math.PI/2, 1.55}) {
            float[] output = new float[3], r = pose(.72, near, .85);
            float[] baseline = new float[3];
            RollInversion.worldGyro(r, 1, 2, 3, false, baseline);
            RollInversion.worldGyro(r, 1, 2, 3, true, output);
            equal(output, baseline, 1e-6f);
            float[] out = new float[9];
            float correction = RollInversion.correct(r, out, -1.7f);
            if (!Float.isFinite(correction)) throw new AssertionError("nonfinite correction");
            if (Math.abs(near) == Math.PI/2 && correction != -1.7f) throw new AssertionError("lost fallback roll");
        }
        // Verify smooth ramp fade across [0.005, 0.04] cosPitch^2 (no cliff at 0.01).
        float[] rampPose = pose(0.3, Math.acos(Math.sqrt(0.02)), 0.2);
        float[] rampGyro = new float[3];
        RollInversion.worldGyro(rampPose, 0.5f, 0.5f, 0.1f, true, rampGyro);
        double rampSpeed = Math.sqrt(rampGyro[0]*rampGyro[0]+rampGyro[1]*rampGyro[1]+rampGyro[2]*rampGyro[2]);
        if (!(rampSpeed > 0.1 && rampSpeed <= 30.001)) throw new AssertionError("unexpected ramp speed: " + rampSpeed);
        // The faded correction must meet the unreflected gyro continuously at the lower cutoff.
        for (int sign : new int[]{1, -1}) {
            float[] previous = null;
            double largestStep = 0;
            int stepPitch = 0;
            for (int tenth = 750; tenth <= 899; tenth++) {
                float[] r = pose(.72, Math.toRadians(sign * tenth / 10.0), .85);
                float[] output = new float[3];
                RollInversion.worldGyro(r, .21f, -.52f, .37f, true, output);
                if (previous != null) {
                    double dx = output[0]-previous[0], dy = output[1]-previous[1], dz = output[2]-previous[2];
                    double step = Math.sqrt(dx*dx+dy*dy+dz*dz);
                    if (step > largestStep) { largestStep = step; stepPitch = tenth; }
                    if (!(step < 0.1)) throw new AssertionError("gyro cliff at pitch " + sign*tenth/10.0 + ": " + step);
                }
                previous = output;
            }
            System.out.printf(java.util.Locale.ROOT, "pitch %s75..89.9: maximum gyro step %.9f rad/s at %.1f deg%n",
                    sign < 0 ? "-" : "+", largestStep, sign * stepPitch / 10.0);
        }
        float[] pole = pose(.72, Math.PI/2, .85), bounded = new float[3], base = new float[3];
        RollInversion.worldGyro(pole, 100, -200, 300, false, base);
        RollInversion.worldGyro(pole, 100, -200, 300, true, bounded);
        double norm = Math.sqrt((double)base[0]*base[0]+(double)base[1]*base[1]+(double)base[2]*base[2]);
        for(int i=0;i<3;i++) base[i] *= 30.0/norm;
        equal(bounded, base, 1e-5f);
        RollInversion.worldGyro(pole, Float.MAX_VALUE, Float.MAX_VALUE, Float.MAX_VALUE, true, bounded);
        double speed = Math.sqrt((double)bounded[0]*bounded[0]+(double)bounded[1]*bounded[1]+(double)bounded[2]*bounded[2]);
        if (!(Math.abs(speed-30.0)<1e-5)) throw new AssertionError("finite huge gyro should be bounded: " + speed);
        RollInversion.worldGyro(pole, Float.NaN, 0, 0, true, bounded);
        equal(bounded, new float[3], 1e-6f);
        RollInversion.worldGyro(pole, 0, Float.POSITIVE_INFINITY, 0, true, bounded);
        equal(bounded, new float[3], 1e-6f);
        System.out.println("Roll inversion: isolated/mixed axes, finite-difference gyro, smooth ramp, bounded polar gyro and nonfinite rejection passed");
    }
}
