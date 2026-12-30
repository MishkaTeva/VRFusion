package com.vrfusion.tracker;

/** Incremental Annex B NAL reader. The callback consumes the reused buffer synchronously. */
final class AnnexBReader {
    interface Consumer {
        void accept(byte[] nal, int offset, int length);
    }

    enum CodecMarker { NONE, AVC, HEVC }

    static int headerOffset(byte[] data, int offset, int length) {
        if (length < 4 || data[offset] != 0 || data[offset + 1] != 0) return -1;
        if (data[offset + 2] == 1) return offset + 3;
        if (length >= 5 && data[offset + 2] == 0 && data[offset + 3] == 1) return offset + 4;
        return -1;
    }

    static CodecMarker codecMarker(byte[] data, int header, int end) {
        if (header < 0 || header >= end || end > data.length) return CodecMarker.NONE;
        int first = data[header] & 0xFF;
        // HEVC VPS: nal_unit_type=32, nuh_layer_id=0 and temporal_id_plus1=1.
        if (first == 0x40 && header + 1 < end
                && (data[header + 1] & 0xF8) == 0 && (data[header + 1] & 0x07) == 1) {
            return CodecMarker.HEVC;
        }
        // AVC SPS: nal_unit_type=7, nonzero nal_ref_idc and profile_idc byte present.
        if ((first == 0x27 || first == 0x47 || first == 0x67) && header + 1 < end) return CodecMarker.AVC;
        return CodecMarker.NONE;
    }

    /** Exact H.264 AUD: nal_ref_idc=0, type 9, three-bit primary_pic_type
     * and rbsp_trailing_bits. Its boundary was already consumed by the reader.
     * This two-byte NAL is not a valid HEVC picture, even before codec detection. */
    static boolean isAvcAccessUnitDelimiter(byte[] data, int header, int end) {
        return end >= 2 && end <= data.length && header == end - 2
                && (data[header] & 0xFF) == 0x09 && (data[header + 1] & 0x1F) == 0x10;
    }
    private final byte[] pending;
    private final int maxNalSize;
    private final Consumer consumer;
    private final Runnable dropped;
    private int size;
    private int prefixSize;
    private int zeroRun;

    AnnexBReader(int maxNalSize, Consumer consumer) {
        this(maxNalSize, consumer, () -> {});
    }

    AnnexBReader(int maxNalSize, Consumer consumer, Runnable dropped) {
        this.dropped = dropped;
        this.maxNalSize = maxNalSize;
        // Room to distinguish a NAL filling the buffer from its next start code.
        pending = new byte[maxNalSize + 3];
        this.consumer = consumer;
    }

    void append(byte[] chunk, int length) {
        int i = 0;
        while (i < length) {
            if (prefixSize == 0) {
                while (i < length) {
                    byte value = chunk[i++];
                    if (value == 0) {
                        if (zeroRun < 3) zeroRun++;
                    } else if (value == 1 && zeroRun >= 2) {
                        startNal(zeroRun + 1);
                        zeroRun = 0;
                        break;
                    } else {
                        zeroRun = 0;
                        while (i < length && chunk[i] != 0) i++;
                    }
                }
                continue;
            }
            int runStart = i;
            int maxEnd = Math.min(length, runStart + (pending.length - size));
            int z = zeroRun;
            int found = -1;
            while (i < maxEnd) {
                byte value = chunk[i];
                if (value == 0) {
                    if (z < 3) z++;
                    i++;
                } else if (value == 1 && z >= 2) {
                    found = i;
                    break;
                } else {
                    z = 0;
                    i++;
                    while (i < maxEnd && chunk[i] != 0) i++;
                }
            }
            int copyLen = i - runStart;
            if (copyLen > 0) {
                System.arraycopy(chunk, runStart, pending, size, copyLen);
                size += copyLen;
            }
            if (found >= 0) {
                int nextPrefixSize = z + 1;
                emit(size - z);
                startNal(nextPrefixSize);
                zeroRun = 0;
                i = found + 1;
            } else {
                zeroRun = z;
                if (i < length) {
                    byte value = chunk[i++];
                    if (value == 1 && zeroRun >= 2) {
                        int nextPrefixSize = zeroRun + 1;
                        emit(size - zeroRun);
                        startNal(nextPrefixSize);
                        zeroRun = 0;
                    } else {
                        // Ignore a too-large unit until a new start code. Retain the zero run.
                        dropped.run();
                        prefixSize = 0;
                        size = 0;
                        zeroRun = value == 0 ? Math.min(zeroRun + 1, 3) : 0;
                    }
                }
            }
        }
    }

    private void startNal(int nextPrefixSize) {
        prefixSize = nextPrefixSize;
        size = nextPrefixSize;
        pending[0] = 0;
        pending[1] = 0;
        if (nextPrefixSize == 4) pending[2] = 0;
        pending[nextPrefixSize - 1] = 1;
    }

    void finish() {
        emit(size);
        reset();
    }

    void reset() {
        size = 0;
        prefixSize = 0;
        zeroRun = 0;
    }

    private void emit(int length) {
        if (prefixSize != 0 && length > maxNalSize) dropped.run();
        else if (prefixSize != 0 && length > prefixSize) {
            consumer.accept(pending, 0, length);
        }
    }
}
