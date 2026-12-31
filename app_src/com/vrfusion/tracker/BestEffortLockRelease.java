package com.vrfusion.tracker;

/** Local, best-effort retirement of the exact owned framework handle.
 * Neither a successful release call nor a failed query proves it is idle. */
final class BestEffortLockRelease {
    interface Handle {
        boolean isHeld();
        void release();
    }

    private BestEffortLockRelease() {}

    static boolean releaseAndVerify(Handle handle) {
        if (handle == null) return true;
        try { if (!handle.isHeld()) return true; }
        catch (RuntimeException uncertain) { /* try this same handle */ }
        try { handle.release(); }
        catch (RuntimeException uncertain) { return false; }
        try { return !handle.isHeld(); }
        catch (RuntimeException uncertain) { return false; }
    }
}
