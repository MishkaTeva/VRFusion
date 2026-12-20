package com.vrfusion.tracker;

/** Coalesce only outputs that have already been decoded and are ready now. */
final class DecodedOutputDrain {
    static final int TRY_AGAIN = -1;
    static final int FORMAT_CHANGED = -2;
    static final int BUFFERS_CHANGED = -3;
    private static final int MAX_POLLS = 8;

    interface CodecOutput {
        int pollOutput();
        long presentationTimeUs();
        boolean displayable();
        void formatChanged();
        boolean stopped();
        boolean canRender();
        void releaseOutput(int id, boolean render);
    }

    private final int[] acquired = new int[MAX_POLLS];
    private int readyFrames;
    private int coalescedFrames;

    // Codec thread only. Snapshots of the most recent drain, including empty polls.
    int readyFrames() { return readyFrames; }
    int coalescedFrames() { return coalescedFrames; }

    boolean drain(CodecOutput codec) {
        readyFrames = coalescedFrames = 0;
        int count = 0, newest = -1;
        long newestTime = Long.MIN_VALUE;
        boolean rendered = false, collected = false;
        RuntimeException failure = null;
        try {
            for (int i = 0; i < MAX_POLLS && !codec.stopped(); i++) {
                int id = codec.pollOutput();
                if (id >= 0) {
                    acquired[count++] = id;
                    long time = codec.presentationTimeUs();
                    if (codec.displayable()) {
                        readyFrames++;
                        if (time >= newestTime) {
                            newestTime = time;
                            newest = count - 1;
                        }
                    }
                } else if (id == FORMAT_CHANGED) {
                    if (!codec.stopped()) codec.formatChanged();
                } else if (id != BUFFERS_CHANGED) {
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
                try { rendered = collected && failure == null && !codec.stopped() && codec.canRender() && !codec.stopped(); }
                catch (RuntimeException e) { failure = remember(failure, e); }
                try { codec.releaseOutput(acquired[newest], rendered); }
                catch (RuntimeException e) { failure = remember(failure, e); }
            }
        }
        if (failure != null) throw failure;
        if (rendered) coalescedFrames = readyFrames - 1;
        return rendered;
    }

    private static RuntimeException remember(RuntimeException first, RuntimeException next) {
        if (first == null) return next;
        if (first != next) first.addSuppressed(next);
        return first;
    }
}
