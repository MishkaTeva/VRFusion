package com.vrfusion.tracker;

/** Main-thread bookkeeping for accepted explicit adjustment values only.
 * Touch drags commit once; a keyboard/accessibility progress event or +/-
 * action commits immediately. No value calculation, I/O or authority. */
final class AdjustmentInputSession {
    private boolean touching,dirty;
    /** A repeated DOWN must not discard an already accepted dirty value
     * or issue an extra save before the drag ends. */
    void beginTouch(){touching=true;}
    /** Caller supplies whether an actual value change was accepted. */
    boolean changed(boolean changed){
        if(!changed)return false;
        if(touching){dirty=true;return false;}
        return true;
    }
    /** A changed +/- action saves the current snapshot, including any
     * accepted value in the same row. The same drag can continue afterward. */
    boolean discrete(boolean changed){if(changed)dirty=false;return changed;}
    /** Stop, focus loss or panel retirement consumes the pending save once. */
    boolean finishTouch(){
        boolean persist=dirty;touching=false;dirty=false;return persist;
    }
}
