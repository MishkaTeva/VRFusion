package com.vrfusion.tracker;

import java.nio.ByteBuffer;
import java.util.Arrays;

/** Coalesce ready decoded outputs; never move the submitted presentation time backwards. */
final class DecodedOutputDrain {
    static final int TRY_AGAIN = -1;
    static final int FORMAT_CHANGED = -2;
    static final int BUFFERS_CHANGED = -3;
    private static final int MAX_POLLS = 8;
    private static final int MAX_METADATA_EVENTS = 16;

    /** Codec-thread static output-format signature. Dynamic HDR metadata is deliberately excluded. */
    static final class FormatSignature {
        private final int[] previous;
        private boolean initialized;
        private int hdrStaticSize;
        private long hdrStaticHash;

        FormatSignature(int fieldCount) { previous = new int[fieldCount]; }

        boolean changed(int[] values, ByteBuffer hdrStaticInfo) {
            int size = hdrStaticInfo == null ? 0 : hdrStaticInfo.remaining();
            long hash = 0xcbf29ce484222325L;
            // CTA-861.3 static metadata is small. A bounded diagnostic never walks large vendor data.
            if (hdrStaticInfo != null) {
                int end = hdrStaticInfo.position() + Math.min(size, 256);
                for (int i = hdrStaticInfo.position(); i < end; i++) {
                    hash ^= hdrStaticInfo.get(i) & 255;
                    hash *= 0x100000001b3L;
                }
            }
            boolean changed = !initialized || !Arrays.equals(previous, values)
                    || size != hdrStaticSize || hash != hdrStaticHash;
            if (changed) {
                System.arraycopy(values, 0, previous, 0, previous.length);
                hdrStaticSize = size;
                hdrStaticHash = hash;
                initialized = true;
            }
            return changed;
        }
    }

    enum ReleaseResult { RENDERED, DROPPED, EXPIRED }
    interface CodecOutput {
        int pollOutput();
        long presentationTimeUs();
        boolean displayable();
        void formatChanged();
        boolean stopped();
        boolean canRender();
        // Return true only if this exact buffer was successfully submitted to the Surface.
        // The adapter can revoke rendering at its final peer/surface check.
        boolean releaseOutput(int id, boolean render);
        default boolean presentationFresh(long pts){return true;}
        default ReleaseResult releaseSelected(int id,boolean render,long pts,boolean enforceAge){
            boolean expired=render&&enforceAge&&!presentationFresh(pts);
            boolean actual=releaseOutput(id,render&&!expired);
            return expired?ReleaseResult.EXPIRED:actual&&render?ReleaseResult.RENDERED:ReleaseResult.DROPPED;
        }
    }

    private final int[] acquired = new int[MAX_POLLS];
    private int readyFrames;
    private int coalescedFrames;
    private int staleFrames;
    // One instance per decoder lifetime. Input PTS continues monotonically even
    // through legacy codec.flush(), so the fence must survive recovery too.
    private boolean hasSubmitted;
    private long submittedPts;

    // Codec thread only. Snapshots of the most recent drain, including empty polls.
    int readyFrames() { return readyFrames; }
    int coalescedFrames() { return coalescedFrames; }
    int staleFrames() { return staleFrames; }

    boolean drain(CodecOutput codec) {
        readyFrames = coalescedFrames = staleFrames = 0;
        int count = 0, newest = -1;
        long newestTime = Long.MIN_VALUE;
        boolean rendered = false, collected = false;
        RuntimeException failure = null;
        try {
            int dataPolls = 0, metadataEvents = 0;
            while (dataPolls < MAX_POLLS && !codec.stopped()) {
                int id = codec.pollOutput();
                if (id >= 0) {
                    dataPolls++;
                    acquired[count++] = id;
                    long time = codec.presentationTimeUs();
                    if (codec.displayable()) {
                        readyFrames++;
                        if (hasSubmitted && (time <= submittedPts || !codec.presentationFresh(time))) {
                            // Reordered or duplicate PTS is never fresher than the Surface submission.
                            staleFrames++;
                        } else if (time >= newestTime) {
                            newestTime = time;
                            newest = count - 1;
                        }
                    }
                } else if (id == FORMAT_CHANGED) {
                    if (!codec.stopped()) codec.formatChanged();
                    if (++metadataEvents >= MAX_METADATA_EVENTS) break;
                } else if (id == BUFFERS_CHANGED) {
                    if (++metadataEvents >= MAX_METADATA_EVENTS) break;
                } else {
                    break;
                }
            }
            collected = true;
        } catch (RuntimeException e) {
            failure = e;
        } finally {
            // Release other buffers first, even those dequeued after the highest PTS.
            // If releasing one fails, attempt the rest once but suppress rendering.
            for (int i = 0; i < count; i++) {
                if (i == newest) continue;
                try { codec.releaseOutput(acquired[i], false); }
                catch (RuntimeException e) { failure = remember(failure, e); }
            }
            if (newest >= 0) {
                boolean requestRender = false;
                try { requestRender = collected && failure == null && !codec.stopped() && codec.canRender() && !codec.stopped(); }
                catch (RuntimeException e) { failure = remember(failure, e); }
                try {
                    ReleaseResult result=codec.releaseSelected(acquired[newest],requestRender,newestTime,hasSubmitted);
                    rendered=requestRender&&result==ReleaseResult.RENDERED;
                    if(result==ReleaseResult.EXPIRED)staleFrames++;
                }
                catch (RuntimeException e) { failure = remember(failure, e); }
            }
        }
        if (failure != null) throw failure;
        if (rendered) {
            submittedPts = newestTime;
            hasSubmitted = true;
            coalescedFrames = readyFrames - staleFrames - 1;
        }
        return rendered;
    }

    private static RuntimeException remember(RuntimeException first, RuntimeException next) {
        if (first == null) return next;
        if (first != next) first.addSuppressed(next);
        return first;
    }
}
