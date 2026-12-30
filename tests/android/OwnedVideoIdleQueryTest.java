package com.vrfusion.tracker;

import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicInteger;

public final class OwnedVideoIdleQueryTest {
    static final String TOKEN="0123456789abcdef0123456789abcdef";
    static final String OTHER="fedcba9876543210fedcba9876543210";
    static void equal(Object expected,Object actual){
        if(!java.util.Objects.equals(expected,actual))throw new AssertionError("Unexpected result: "+actual);
    }
    public static void main(String[] args){
        PcTrackingLease lease=new PcTrackingLease();
        equal(PcTrackingLease.Claim.OWNED,lease.claim(TOKEN,true,100));
        AtomicLong clock=new AtomicLong(100);
        AtomicBoolean current=new AtomicBoolean(true);
        AtomicInteger calls=new AtomicInteger();
        VideoSession.PeerIdleBarrier barrier=new VideoSession.PeerIdleBarrier();
        barrier.listenerReady();barrier.accepted();
        java.util.function.Function<String,String> query=command->OwnedVideoIdleQuery.read(command,lease,current::get,
                clock::get,()->{calls.incrementAndGet();return barrier.observed(false);});
        for(String invalid:new String[]{"PC_VIDEO_IDLE", "PC_VIDEO_IDLE "+OTHER,"PC_VIDEO_IDLE  "+TOKEN,
                "PC_VIDEO_IDLE "+TOKEN+" extra","pc_video_idle "+TOKEN}){
            equal("PC_VIDEO_IDLE:DENIED",query.apply(invalid));
        }
        equal(0,calls.get());
        equal("PC_VIDEO_IDLE:BUSY",query.apply("PC_VIDEO_IDLE "+TOKEN));
        barrier.retired(false,true);
        equal("PC_VIDEO_IDLE:UNKNOWN",query.apply("PC_VIDEO_IDLE "+TOKEN));
        barrier.retired(true,true);
        clock.set(100+PcTrackingLease.TTL_MS-1);
        equal("PC_VIDEO_IDLE:IDLE",query.apply("PC_VIDEO_IDLE "+TOKEN));
        clock.incrementAndGet(); // observations cannot renew the original lease
        equal("PC_VIDEO_IDLE:DENIED",query.apply("PC_VIDEO_IDLE "+TOKEN));
        equal(3,calls.get());
        lease.clear();equal(PcTrackingLease.Claim.OWNED,lease.claim(TOKEN,true,200));clock.set(200);
        equal("PC_VIDEO_IDLE:DENIED",OwnedVideoIdleQuery.read("PC_VIDEO_IDLE "+TOKEN,lease,current::get,clock::get,()->{
            current.set(false);return VideoSession.PeerIdleState.IDLE;
        }));
        current.set(true);clock.set(200+PcTrackingLease.TTL_MS-1);
        equal("PC_VIDEO_IDLE:DENIED",OwnedVideoIdleQuery.read("PC_VIDEO_IDLE "+TOKEN,lease,current::get,clock::get,()->{
            clock.incrementAndGet();return VideoSession.PeerIdleState.IDLE;
        }));
        lease.manualStart();equal("PC_VIDEO_IDLE:DENIED",query.apply("PC_VIDEO_IDLE "+TOKEN));
        System.out.println("OWNED_VIDEO_IDLE_QUERY_PASS");
    }
}
