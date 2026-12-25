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
        int first = data[header] & 0xFF;
        // HEVC VPS: nal_unit_type=32 and temporal_id_plus1=1.
        if (first == 0x40 && header + 1 < end && (data[header + 1] & 0x07) == 1) {
            return CodecMarker.HEVC;
        }
        // AVC SPS: nal_unit_type=7 and nonzero nal_ref_idc.
        if (first == 0x27 || first == 0x47 || first == 0x67) return CodecMarker.AVC;
        return CodecMarker.NONE;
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
        for (int i = 0; i < length; i++) {
            byte value = chunk[i];
            if (value == 1 && zeroRun >= 2) {
                int nextPrefixSize = zeroRun + 1;
                emit(size - zeroRun);
                prefixSize = nextPrefixSize;
                size = nextPrefixSize;
                for (int j = 0; j < nextPrefixSize - 1; j++) pending[j] = 0;
                pending[nextPrefixSize - 1] = 1;
            } else if (prefixSize != 0) {
                if (size < pending.length) {
                    pending[size++] = value;
                } else {
                    // Ignore a too-large unit until a new start code. Retain the zero run.
                    dropped.run();
                    prefixSize = 0;
                    size = 0;
                }
            }
            zeroRun = value == 0 ? Math.min(zeroRun + 1, 3) : 0;
        }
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
