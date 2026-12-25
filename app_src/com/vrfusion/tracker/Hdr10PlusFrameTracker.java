package com.vrfusion.tracker;

import java.nio.ByteBuffer;
import java.util.Arrays;

/** Bounded PTS correspondence for complete HDR10+ access units. No image or metadata retained. */
final class Hdr10PlusFrameTracker {
    private final long[] pts = new long[128];
    private final int[] counts = new int[128];
    private int next;
    private long lastFingerprint;
    private int lastLength;
    private boolean havePrevious;

    Hdr10PlusFrameTracker() { clear(); }

    void record(long timestampUs, int metadataMessages) {
        pts[next] = timestampUs;
        counts[next] = metadataMessages;
        next = (next + 1) % pts.length;
    }

    /** Metadata count for this input picture, or -1 if unavailable/evicted. */
    int take(long timestampUs) {
        for (int i = 0; i < pts.length; i++) {
            if (counts[i] >= 0 && pts[i] == timestampUs) {
                int result = counts[i];
                counts[i] = -1;
                return result;
            }
        }
        return -1;
    }

    /** Does a new nonempty sampled output differ from the previous one? Never log hash or bytes. */
    boolean changed(ByteBuffer metadata) {
        if (metadata == null || metadata.remaining() <= 0 || metadata.remaining() > 16384) return false;
        int length = metadata.remaining();
        long fingerprint = 0xcbf29ce484222325L;
        for (int i = metadata.position(); i < metadata.limit(); i++) {
            fingerprint ^= metadata.get(i) & 255;
            fingerprint *= 0x100000001b3L;
        }
        boolean changed = havePrevious && (lastLength != length || lastFingerprint != fingerprint);
        havePrevious = true;
        lastLength = length;
        lastFingerprint = fingerprint;
        return changed;
    }

    void clear() {
        Arrays.fill(counts, -1);
        next = 0;
        havePrevious = false;
        lastFingerprint = 0;
        lastLength = 0;
    }
}
