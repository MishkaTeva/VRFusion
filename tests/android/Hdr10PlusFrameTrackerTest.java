package com.vrfusion.tracker;

import java.nio.ByteBuffer;

public final class Hdr10PlusFrameTrackerTest {
    private static void check(boolean ok) { if (!ok) throw new AssertionError(); }
    public static void main(String[] args) {
        Hdr10PlusFrameTracker t = new Hdr10PlusFrameTracker();
        t.record(10, 2); t.record(20, 0); t.record(30, 1);
        check(t.take(20)==0 && t.take(30)==1 && t.take(10)==2 && t.take(10)==-1);
        for (int i=0;i<129;i++) t.record(100+i,1);
        check(t.take(100)==-1 && t.take(101)==1 && t.take(228)==1);
        t.clear(); check(t.take(102)==-1);
        ByteBuffer data=ByteBuffer.wrap(new byte[]{1,2,3,4}); data.position(1);
        check(!t.changed(data) && data.position()==1 && !t.changed(data));
        check(t.changed(ByteBuffer.wrap(new byte[]{2,3,5})));
        check(!t.changed(null) && !t.changed(ByteBuffer.allocate(0)) && !t.changed(ByteBuffer.allocate(16385)));
        check(!t.changed(ByteBuffer.wrap(new byte[]{2,3,5})));
        t.clear(); check(!t.changed(ByteBuffer.wrap(new byte[]{7})));
        System.out.println("HDR10+ input/output PTS match, bounded eviction and payload-change detection passed");
    }
}
