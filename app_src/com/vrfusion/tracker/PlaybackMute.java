package com.vrfusion.tracker;

/** Independent process-local playback preferences. Never authorizes playback or capture. */
final class PlaybackMute {
    static final class Snapshot {
        final boolean local,remote;
        /** Opaque effective mute transition identity; even mute/unmute ABA cannot revive old write proof. */
        final Object epoch;
        private Snapshot(boolean local,boolean remote,Object epoch){this.local=local;this.remote=remote;this.epoch=epoch;}
        boolean muted(){return local||remote;}
        boolean allows(Object expectedEpoch){return !muted()&&epoch==expectedEpoch;}
    }
    private volatile Snapshot state=new Snapshot(false,false,new Object());
    Snapshot snapshot(){return state;}
    synchronized boolean setLocal(boolean mute){return update(mute,state.remote);}
    synchronized boolean setRemote(boolean mute){return update(state.local,mute);}
    synchronized boolean toggleRemote(){return update(state.local,!state.remote);}
    private boolean update(boolean local,boolean remote){
        Snapshot prior=state;
        if(prior.local==local&&prior.remote==remote)return false;
        boolean effective=local||remote;
        state=new Snapshot(local,remote,effective!=prior.muted()?new Object():prior.epoch);
        return true;
    }
}
