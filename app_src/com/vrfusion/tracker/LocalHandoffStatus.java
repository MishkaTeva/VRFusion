package com.vrfusion.tracker;

/** Local observation only; never certifies a PC, decoder hardware or remote retirement. */
final class LocalHandoffStatus {
    enum Tracking { INACTIVE, ACTIVE, TRANSITION, UNKNOWN }
    enum State { INACTIVE, ACTIVE, SETTLING, UNKNOWN }
    private LocalHandoffStatus() {}
    static State observe(Tracking tracking,VideoSession.Gate.LocalUse video,boolean wantsVideo,
                         boolean stopPending,boolean preview,boolean companion){
        if(tracking==null||video==null||tracking==Tracking.UNKNOWN||video==VideoSession.Gate.LocalUse.UNKNOWN)return State.UNKNOWN;
        if(stopPending||tracking==Tracking.TRANSITION)return State.SETTLING;
        if(tracking==Tracking.ACTIVE||wantsVideo||preview||companion)return State.ACTIVE;
        if(video==VideoSession.Gate.LocalUse.BUSY)return State.SETTLING;
        return State.INACTIVE;
    }
}
