package com.vrfusion.tracker;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/** Wire representation of the 64-byte little-endian BinaryIMUPacket used by the PC driver. */
final class KvriPacket {
    static final int SIZE = 64;

    private KvriPacket() {}

    static void write(byte[] packet, short flags, long micros,
            float qw, float qx, float qy, float qz, float gx, float gy, float gz) {
        ByteBuffer out = ByteBuffer.wrap(packet).order(ByteOrder.LITTLE_ENDIAN);
        out.put((byte) 'K').put((byte) 'V').put((byte) 'R').put((byte) 'I');
        out.putShort((short) 1).putShort(flags).putLong(micros);
        out.putFloat(qw).putFloat(qx).putFloat(qy).putFloat(qz);
        out.putFloat(gx).putFloat(gy).putFloat(gz);
        out.putFloat(0f).putFloat(0f).putFloat(0f); // Accel
        out.putFloat(30f); // Temp

        int checksum = 0;
        for (int i = 0; i < SIZE - Integer.BYTES; i++) {
            checksum = Integer.rotateLeft(checksum ^ (packet[i] & 0xFF), 1);
        }
        out.putInt(checksum);
    }
}
