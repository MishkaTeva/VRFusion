package com.vrfusion.tracker;

/** Bounded Annex-B AU assembly for vendor HEVC decoders that require one picture per buffer. */
final class HevcAccessUnit {
    interface Sink {
        void complete(byte[] data, int length, boolean idr, boolean parameterSets, int hdrMessages);
        default void completeDolby(byte[] data, int length, boolean idr, boolean parameterSets, int hdrMessages, int rpuCount) {
            complete(data, length, idr, parameterSets, hdrMessages);
        }
        void lost();
    }

    /** After a discontinuity, only an original IDR with its complete config may restart decode. */
    static final class Recovery {
        private boolean awaiting = true;
        boolean awaiting() { return awaiting; }
        boolean accept(boolean idr, boolean parameterSets) { return !awaiting || idr && parameterSets; }
        boolean lost(boolean heldInput) {
            boolean flush = !awaiting || heldInput;
            awaiting = true;
            return flush;
        }
        void submitted() { awaiting = false; }
    }

    private final byte[] unit;
    private final Sink sink;
    private int size, headers, hdrMessages, rpuCount;
    private int pictureType = -1;
    private boolean invalidDolby;
    private boolean picture, idr, discarding, audSeen;

    HevcAccessUnit(int capacity, Sink sink) {
        unit = new byte[capacity];
        this.sink = sink;
    }

    void accept(byte[] nal, int offset, int length, int header, int metadata) {
        int end = offset + length;
        if (offset < 0 || length <= 0 || end < offset || end > nal.length || header < offset
                || header > end - 2 || (nal[header] & 0x80) != 0 || (nal[header + 1] & 7) == 0) {
            lostNal();
            return;
        }
        int type = (nal[header] >>> 1) & 63;
        boolean eosOrEob = type == 36 || type == 37;
        if (!eosOrEob && header > end - 3) {
            lostNal();
            return;
        }
        boolean vcl = type <= 31;
        boolean firstSlice = vcl && (nal[header + 2] & 0x80) != 0;
        boolean prefix = type >= 32 && type <= 35 || type == 39;
        boolean boundary = prefix || firstSlice;
        if (picture && boundary) emit();
        // A second AUD with no picture abandons its predecessor. Preserve
        // the legacy header-before-first-AUD order, but never pool two AUs.
        if (type == 35 && audSeen) lostNal();
        if (discarding) {
            if (!boundary) return;
            discarding = false;
        }
        if (vcl && !firstSlice && (!picture || type != pictureType)) {
            // A continuation must belong to the same picture type. In particular
            // a mixed IDR/non-IDR AU cannot serve as recovery evidence.
            lostNal();
            return;
        }
        if (type == 40 && !picture) return; // suffix belongs to a missing picture
        if (length > unit.length - size) {
            lostNal();
            return;
        }
        System.arraycopy(nal, offset, unit, size, length);
        size += length;
        if (type >= 32 && type <= 34) headers |= 1 << (type - 32);
        if (type == 35) audSeen = true;
        if (firstSlice) { picture = true; pictureType = type; idr = type == 19 || type == 20; }
        // P8.1 single layer: one original RPU after picture data, no enhancement layer.
        if (type == 62) {
            if (!picture || end - header < 4) invalidDolby = true;
            rpuCount++;
        }
        if (type == 63 || (nal[header] & 1) != 0 || (nal[header+1] & 0xF8) != 0) invalidDolby = true;
        hdrMessages += metadata;
        if (type == 36 || type == 37) {
            if (picture) emit();
            else resetUnit();
        }
    }

    void lostNal() {
        resetUnit();
        if (!discarding) sink.lost();
        discarding = true;
    }

    private void emit() {
        sink.completeDolby(unit, size, idr, headers == 7, hdrMessages, invalidDolby ? -1 : rpuCount);
        resetUnit();
    }

    /** No end-of-stream emission: a retired connection's incomplete access unit is discarded. */
    private void resetUnit() {
        size = headers = hdrMessages = rpuCount = 0;
        invalidDolby = false;
        picture = idr = audSeen = false;
        pictureType = -1;
    }
}
