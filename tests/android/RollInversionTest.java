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
        equal(corrected(pose(0, 0, .45)), pose(0, 0, -.45), 1e-6f);
        equal(corrected(pose(0, -.75, 0)), pose(0, -.75, 0), 1e-6f);
        equal(corrected(pose(.72, -.49, .85)), pose(.72, -.49, -.85), 1e-6f);
        testGyro(pose(0, 0, 0), 0, 0, 1);
        testGyro(pose(.72, -.49, .85), .21f, -.52f, .37f);
        testGyro(pose(-.6, .58, -.65), -.3f, .2f, -.7f);
        for (double near : new double[]{Math.PI/2, -Math.PI/2, 1.55}) {
            float[] output = new float[3], r = pose(.72, near, .85);
            RollInversion.worldGyro(r, 1, 2, 3, true, output);
            equal(output, new float[3], 1e-6f);
            float[] out = new float[9];
            float correction = RollInversion.correct(r, out, -1.7f);
            if (!Float.isFinite(correction)) throw new AssertionError("nonfinite correction");
            if (Math.abs(near) == Math.PI/2 && correction != -1.7f) throw new AssertionError("lost fallback roll");
        }
        System.out.println("Roll inversion: isolated/mixed axes, finite-difference gyro, and bounded singularity passed");
    }
}
