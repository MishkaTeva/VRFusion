package com.vrfusion.tracker;

/** Y-X-Z local roll correction in the recentered headset basis. */
final class RollInversion {
    private static final float MIN_PREDICTION_COS2 = 0.005f;
    private static final float FULL_PREDICTION_COS2 = 0.04f;
    private static final double MAX_WORLD_SPEED = 30.0;
    private static final double MAX_WORLD_SPEED2 = MAX_WORLD_SPEED * MAX_WORLD_SPEED;

    /** SensorManager rotation vectors must produce a proper orthonormal basis.
     * A finite singular/reflected input can otherwise normalize to a misleading quaternion. */
    static boolean validRotationMatrix(float[] r) {
        final double tolerance = 0.02;
        for (int i = 0; i < 9; i++) if (!Float.isFinite(r[i])) return false;
        for (int i = 0; i < 3; i++) {
            for (int j = i; j < 3; j++) {
                double dot = 0.0;
                for (int k = 0; k < 3; k++) dot += (double) r[3*i+k] * r[3*j+k];
                if (Math.abs(dot - (i == j ? 1.0 : 0.0)) > tolerance) return false;
            }
        }
        double det = (double) r[0] * (r[4]*(double)r[8]-r[5]*(double)r[7])
                - (double) r[1] * (r[3]*(double)r[8]-r[5]*(double)r[6])
                + (double) r[2] * (r[3]*(double)r[7]-r[4]*(double)r[6]);
        return Math.abs(det - 1.0) <= tolerance;
    }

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
        if (!invert) {
            out[0] = r[0] * wx + r[1] * wy + r[2] * wz;
            out[1] = r[3] * wx + r[4] * wy + r[5] * wz;
            out[2] = r[6] * wx + r[7] * wy + r[8] * wz;
            return;
        }
        // Preserve the finite unreflected gyro at the pole. Only the ill-conditioned
        // roll derivative fades out; normalizing in double avoids float overflow before the cap.
        double x = (double) r[0] * wx + (double) r[1] * wy + (double) r[2] * wz;
        double y = (double) r[3] * wx + (double) r[4] * wy + (double) r[5] * wz;
        double z = (double) r[6] * wx + (double) r[7] * wy + (double) r[8] * wz;
        float cosPitch2 = r[3] * r[3] + r[4] * r[4];
        if (cosPitch2 > MIN_PREDICTION_COS2) {
            double rollRate = wz - r[5] * ((double) r[4] * wy + (double) r[3] * wx) / cosPitch2;
            float fade = cosPitch2 >= FULL_PREDICTION_COS2 ? 1f
                    : (cosPitch2 - MIN_PREDICTION_COS2) / (FULL_PREDICTION_COS2 - MIN_PREDICTION_COS2);
            double corr = 2.0 * rollRate * fade;
            x -= corr * r[2];
            y -= corr * r[5];
            z -= corr * r[8];
        }
        double speed2 = x * x + y * y + z * z;
        if (!Double.isFinite(speed2)) {
            out[0] = out[1] = out[2] = 0f;
            return;
        }
        double scale = speed2 > MAX_WORLD_SPEED2 ? MAX_WORLD_SPEED / Math.sqrt(speed2) : 1.0;
        out[0] = (float) (x * scale);
        out[1] = (float) (y * scale);
        out[2] = (float) (z * scale);
    }

    private RollInversion() {}
}
