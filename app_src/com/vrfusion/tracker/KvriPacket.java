package com.vrfusion.tracker;

/** Wire representation of the 64-byte little-endian BinaryIMUPacket used by the PC driver. */
final class KvriPacket {
    static final int SIZE = 64;
    // Live rotation sample freshness is a local sensor-to-send budget,
    // not the PC's separate held/stale pose display horizon.
    static final long ROTATION_MAX_AGE_NS=100_000_000L;
    static boolean rotationFresh(long eventNanos,long elapsedNow){
        return eventNanos>0&&elapsedNow>=eventNanos&&elapsedNow-eventNanos<ROTATION_MAX_AGE_NS;
    }

    // Very generous engineering fault ceiling (not a calibrated human/sensor
    // limit). A broken finite vector must not become an extreme predictor.
    static final double MAX_GYRO_RAD_S=100.0;
    static boolean gyroRateUsable(float x,float y,float z){
        double squared=(double)x*x+(double)y*y+(double)z*z;
        return Double.isFinite(squared)&&squared<=MAX_GYRO_RAD_S*MAX_GYRO_RAD_S;
    }

    private KvriPacket() {}

    // Preserve the previous uptime clock on the wire, but timestamp the actual
    // sensor sample (Android SensorEvent uses elapsedRealtimeNanos, including sleep).
    static long sensorStampUs(long eventNanos,long elapsedNow,long uptimeNow,long previousUs){
        if(!rotationFresh(eventNanos,elapsedNow)||uptimeNow<=0)return 0;
        long age=elapsedNow-eventNanos;
        if(uptimeNow<=age)return 0;
        long stamp=(uptimeNow-age)/1000L;
        return stamp>previousUs?stamp:0;
    }

    static void write(byte[] packet, short flags, long micros,
            float qw, float qx, float qy, float qz, float gx, float gy, float gz) {
        packet[0] = 'K';
        packet[1] = 'V';
        packet[2] = 'R';
        packet[3] = 'I';
        putShortLE(packet, 4, (short) 1);
        putShortLE(packet, 6, flags);
        putLongLE(packet, 8, micros);
        putFloatLE(packet, 16, qw);
        putFloatLE(packet, 20, qx);
        putFloatLE(packet, 24, qy);
        putFloatLE(packet, 28, qz);
        // Preserve the actual orientation/time/recenter when angular-rate proof
        // is invalid, including faults introduced by local coordinate mapping.
        if(!gyroRateUsable(gx,gy,gz))gx=gy=gz=0f;
        putFloatLE(packet, 32, gx);
        putFloatLE(packet, 36, gy);
        putFloatLE(packet, 40, gz);
        putFloatLE(packet, 44, 0f); // Accel
        putFloatLE(packet, 48, 0f);
        putFloatLE(packet, 52, 0f);
        putFloatLE(packet, 56, 30f); // Temp

        int checksum = 0;
        for (int i = 0; i < SIZE - Integer.BYTES; i++) {
            checksum = Integer.rotateLeft(checksum ^ (packet[i] & 0xFF), 1);
        }
        putIntLE(packet, 60, checksum);
    }

    private static void putShortLE(byte[] dst, int off, short v) {
        dst[off] = (byte) v;
        dst[off + 1] = (byte) (v >>> 8);
    }

    private static void putIntLE(byte[] dst, int off, int v) {
        dst[off] = (byte) v;
        dst[off + 1] = (byte) (v >>> 8);
        dst[off + 2] = (byte) (v >>> 16);
        dst[off + 3] = (byte) (v >>> 24);
    }

    private static void putLongLE(byte[] dst, int off, long v) {
        putIntLE(dst, off, (int) v);
        putIntLE(dst, off + 4, (int) (v >>> 32));
    }

    private static void putFloatLE(byte[] dst, int off, float v) {
        putIntLE(dst, off, Float.floatToRawIntBits(v));
    }
}
