package com.vrfusion.tracker;

import java.io.ByteArrayOutputStream;
import java.util.Arrays;

public final class Hdr10PlusSeiProbeTest {
    private static final Hdr10PlusSeiProbe probe = new Hdr10PlusSeiProbe();

    private static byte[] payload(int size) {
        byte[] bytes = new byte[size];
        int[] header = {0xB5, 0, 0x3C, 0, 1, 4, 1, 0x40};
        for (int i = 0; i < header.length; i++) bytes[i] = (byte) header[i];
        return bytes;
    }

    private static void extended(ByteArrayOutputStream output, int value) {
        while (value >= 255) { output.write(255); value -= 255; }
        output.write(value);
    }

    private static byte[] message(int type, byte[] payload) {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        extended(bytes, type);
        extended(bytes, payload.length);
        bytes.write(payload, 0, payload.length);
        return bytes.toByteArray();
    }

    private static byte[] nal(int type, boolean trailing, byte[]... messages) {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        bytes.write(0); bytes.write(0); bytes.write(1); // start code
        bytes.write(type << 1); bytes.write(1);
        ByteArrayOutputStream rbsp = new ByteArrayOutputStream();
        for (byte[] message : messages) rbsp.write(message, 0, message.length);
        if (trailing) rbsp.write(0x80);
        int zeros = 0;
        for (byte b : rbsp.toByteArray()) {
            int value = b & 255;
            if (zeros == 2 && value <= 3) { bytes.write(3); zeros = 0; }
            bytes.write(value);
            zeros = value == 0 ? zeros + 1 : 0;
        }
        return bytes.toByteArray();
    }

    private static void expect(int expected, byte[] nal) {
        int count = probe.count(nal, 3, nal.length);
        if (count != expected) throw new AssertionError("Expected " + expected + ", got " + count);
    }

    public static void main(String[] args) {
        byte[] hdr = payload(35);
        byte[] registered = message(4, hdr);
        expect(1, nal(39, true, registered));
        expect(1, nal(40, true, registered));
        expect(0, nal(1, true, registered));
        expect(2, nal(39, true, registered, message(5, hdr), registered));
        expect(1, nal(39, true, message(510, new byte[260]), message(4, payload(300))));
        expect(0, nal(39, true, message(4, payload(21))));
        expect(0, nal(39, false, registered)); // missing trailing marker
        byte[] truncated = Arrays.copyOf(registered, registered.length - 2);
        expect(0, nal(39, true, truncated));
        byte[] wrongApp = hdr.clone(); wrongApp[5] = 3;
        expect(0, nal(39, true, message(4, wrongApp)));
        byte[] wrongProvider = hdr.clone(); wrongProvider[2] = 0x31;
        expect(0, nal(39, true, message(4, wrongProvider)));
        byte[] wrongVersion = hdr.clone(); wrongVersion[6] = 2;
        expect(0, nal(39, true, message(4, wrongVersion)));
        byte[] invalidWindows = hdr.clone(); invalidWindows[7] = 0;
        expect(0, nal(39, true, message(4, invalidWindows)));
        expect(0, nal(39, true, message(5, hdr)));
        byte[] badTemporal = nal(39, true, registered); badTemporal[4] = 0;
        expect(0, badTemporal);
        byte[] tooBig = nal(39, true, message(4, payload(17000)));
        expect(0, tooBig);
        byte[] valid = nal(39, true, registered);
        byte[] padded = new byte[valid.length + 20];
        System.arraycopy(valid, 0, padded, 10, valid.length);
        if (probe.count(padded, 13, 10 + valid.length) != 1)
            throw new AssertionError("Nonzero offset NAL not recognized");
        expect(1, valid); // probe re-use after rejected/truncated input
        System.out.println("HDR10+ SEI probe: escaped, multiple/extended, truncated and unrelated messages passed");
    }
}
