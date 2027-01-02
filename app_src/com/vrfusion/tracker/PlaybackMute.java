package com.vrfusion.tracker;

/** Independent process-local playback preferences. Never authorizes playback or capture. */
final class PlaybackMute {
    static final class Snapshot {
        final boolean local,remote;
        final int gainPercent;
        /** Opaque effective mute transition identity; even mute/unmute ABA cannot revive old write proof. */
        final Object epoch;
        private Snapshot(boolean local,boolean remote,int gainPercent,Object epoch){
            this.local=local;this.remote=remote;this.gainPercent=gainPercent;this.epoch=epoch;
        }
        boolean muted(){return local||remote||gainPercent==0;}
        float gain(){return muted()?0f:gainPercent/100f;}
        boolean allows(Object expectedEpoch){return !muted()&&epoch==expectedEpoch;}
    }
    private volatile Snapshot state=new Snapshot(false,false,100,new Object());
    private boolean initialGainResolved;
    /** Resolve at most once before playback; a local edit permanently wins over late restoration. */
    synchronized boolean restoreGainOnce(boolean remember,int percent){
        if(initialGainResolved)return false;initialGainResolved=true;
        if(!remember||percent<0||percent>100)return false;
        return update(state.local,state.remote,percent);
    }
    Snapshot snapshot(){return state;}
    synchronized boolean setLocal(boolean mute){return update(mute,state.remote,state.gainPercent);}
    synchronized boolean setRemote(boolean mute){return update(state.local,mute,state.gainPercent);}
    synchronized boolean toggleRemote(){return update(state.local,!state.remote,state.gainPercent);}
    synchronized boolean setLocalGain(int percent){
        if(percent<0||percent>100)return false; // no amplification or malformed setting
        initialGainResolved=true;
        return update(state.local,state.remote,percent);
    }
    private boolean update(boolean local,boolean remote,int percent){
        Snapshot prior=state;
        if(prior.local==local&&prior.remote==remote&&prior.gainPercent==percent)return false;
        boolean effective=local||remote||percent==0;
        state=new Snapshot(local,remote,percent,effective!=prior.muted()?new Object():prior.epoch);
        return true;
    }
}
