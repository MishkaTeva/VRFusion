package com.vrfusion.tracker;

/**
 * Bounded, allocation-free probe for complete HEVC SEI messages containing the
 * HDR10+ ITU-T T.35 registration (SMPTE ST 2094-40, application 4).
 * Counts structurally present messages, not validation of every tone-map field.
 */
final class Hdr10PlusSeiProbe {
    // Actual ST 2094-40 metadata is well below this; never walk giant user data.
    private static final int MAX_NAL_BYTES = 16 * 1024;
    private static final int MIN_HDR_PAYLOAD_BYTES = 22;
    private byte[] data;
    private int pos, end, zeroRun;

    /** header = HEVC two-byte NAL header; end is exclusive, including RBSP. */
    int count(byte[] nal, int header, int end) {
        if (nal == null || header < 0 || header >= end || end > nal.length || end - header < 3
                || end - header > MAX_NAL_BYTES) return 0;
        int first = nal[header] & 0xFF;
        int type = (first >>> 1) & 0x3F;
        if ((first & 0x80) != 0 || (type != 39 && type != 40)
                || (nal[header + 1] & 7) == 0) return 0;
        data = nal;
        pos = header + 2;
        this.end = end;
        zeroRun = 0;
        try {
            int count = 0;
            for (;;) {
                int firstTypeByte = read();
                if (firstTypeByte < 0) return 0; // Missing rbsp_trailing_bits.
                if (firstTypeByte == 0x80 && onlyTrailingZeros()) return count;
                int payloadType = extended(firstTypeByte);
                int size = extended(read());
                if (payloadType < 0 || size < 0) return 0;
                // T.35 header: country B5, provider 003C, oriented 0001,
                // application 04; version 0/1 and 1..3 windows.
                boolean hdr = payloadType == 4 && size >= MIN_HDR_PAYLOAD_BYTES;
                for (int i = 0; i < size; i++) {
                    int value = read();
                    if (value < 0) return 0; // Truncated or malformed EBSP.
                    if (hdr) {
                        switch (i) {
                            case 0: hdr = value == 0xB5; break;
                            case 1: hdr = value == 0; break;
                            case 2: hdr = value == 0x3C; break;
                            case 3: hdr = value == 0; break;
                            case 4: hdr = value == 1; break;
                            case 5: hdr = value == 4; break;
                            case 6: hdr = value <= 1; break;
                            case 7: hdr = (value >>> 6) != 0; break;
                            default: break;
                        }
                    }
                }
                if (hdr) count++;
            }
        } finally {
            // The AnnexBReader owns and reuses the NAL bytes.
            data = null;
        }
    }

    private boolean onlyTrailingZeros() {
        for (int i = pos; i < end; i++) {
            if (data[i] != 0) return false;
        }
        return true;
    }

    private int extended(int value) {
        if (value < 0) return -1;
        int result = 0;
        while (value == 255) {
            result += 255;
            if (result > MAX_NAL_BYTES) return -1;
            value = read();
            if (value < 0) return -1;
        }
        result += value;
        return result <= MAX_NAL_BYTES ? result : -1;
    }

    private int read() {
        if (pos >= end) return -1;
        int value = data[pos++] & 0xFF;
        if (zeroRun == 2 && value < 3) return -1; // Unescaped start-code-danger byte.
        if (zeroRun == 2 && value == 3) {
            if (pos >= end || (data[pos] & 0xFF) > 3) return -1;
            zeroRun = 0;
            value = data[pos++] & 0xFF;
        }
        zeroRun = value == 0 ? Math.min(zeroRun + 1, 2) : 0;
        return value;
    }
}
