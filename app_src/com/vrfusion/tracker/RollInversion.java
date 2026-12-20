package com.vrfusion.tracker;

/** Y-X-Z local roll correction in the recentered headset basis. */
final class RollInversion {
    private static final float MIN_PREDICTION_COS2 = 0.01f;
    private static final double MAX_WORLD_SPEED2 = 30.0 * 30.0;

    static float correct(float[] r, float[] out, float previousCorrection) {
        float cosPitch2 = r[3] * r[3] + r[4] * r[4];
        // At exact gimbal lock yaw/roll are not separately identifiable.
        float correction = cosPitch2 > 1e-6f
                ? (float) (-2.0 * Math.atan2(r[3], r[4])) : previousCorrection;
        float c = (float) Math.cos(correction), s = (float) Math.sin(correction);
        for (int i = 0; i < 9; i += 3) {
            out[i] = c * r[i] + s * r[i + 1];
            out[i + 1] = -s * r[i] + c * r[i + 1];
            out[i + 2] = r[i + 2];
        }
        return correction;
    }

    static void worldGyro(float[] r, float wx, float wy, float wz, boolean invert, float[] out) {
        out[0] = r[0] * wx + r[1] * wy + r[2] * wz;
        out[1] = r[3] * wx + r[4] * wy + r[5] * wz;
        out[2] = r[6] * wx + r[7] * wy + r[8] * wz;
        if (!invert) return;
        float cosPitch2 = r[3] * r[3] + r[4] * r[4];
        if (cosPitch2 >= MIN_PREDICTION_COS2) {
            float rollRate = wz - r[5] * (r[4] * wy + r[3] * wx) / cosPitch2;
            out[0] -= 2f * rollRate * r[2];
            out[1] -= 2f * rollRate * r[5];
            out[2] -= 2f * rollRate * r[8];
            double speed2 = (double) out[0] * out[0] + (double) out[1] * out[1] + (double) out[2] * out[2];
            if (speed2 <= MAX_WORLD_SPEED2) return;
        }
        // Do not predict with an ill-conditioned or excessive Euler derivative.
        out[0] = out[1] = out[2] = 0f;
    }

    private RollInversion() {}
}
