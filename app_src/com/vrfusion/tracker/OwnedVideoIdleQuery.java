package com.vrfusion.tracker;

import java.util.function.BooleanSupplier;
import java.util.function.LongSupplier;
import java.util.function.Supplier;

/** Read-only selected-PC readiness observation. Pure host-testable seam; the
 * service still owns its monitor and supplies the actual service/peer checks. */
final class OwnedVideoIdleQuery {
    private static final String DENIED = "PC_VIDEO_IDLE:DENIED";
    static String read(String command, PcTrackingLease lease, BooleanSupplier current,
                       LongSupplier now, Supplier<VideoSession.PeerIdleState> observer) {
        if(command==null||lease==null||current==null||now==null||observer==null)return DENIED;
        String[] parts=command.split(" ",-1);
        if(parts.length!=2||!"PC_VIDEO_IDLE".equals(parts[0])||!PcTrackingLease.validToken(parts[1])
                ||!current.getAsBoolean()||!lease.liveOwner(parts[1],now.getAsLong()))return DENIED;
        VideoSession.PeerIdleState state=observer.get();
        if(!current.getAsBoolean()||!lease.liveOwner(parts[1],now.getAsLong()))return DENIED;
        return "PC_VIDEO_IDLE:"+(state==null?VideoSession.PeerIdleState.UNKNOWN:state).name();
    }
    private OwnedVideoIdleQuery() {}
}
