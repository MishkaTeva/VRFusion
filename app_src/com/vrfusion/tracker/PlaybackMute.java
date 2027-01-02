package com.vrfusion.tracker;

/** Independent process-local playback preferences. Never authorizes playback or capture. */
final class PlaybackMute {
    enum QuickState { UNMUTED,LOCAL_MUTED,REMOTE_MUTED,BOTH_MUTED,ZERO_GAIN }
    static final class Snapshot {
        final boolean local,remote;
        final int gainPercent;
        /** Opaque effective mute transition identity; even mute/unmute ABA cannot revive old write proof. */
        final Object epoch;
        /** The displayed local toggle can become stale even while effective
         * mute (e.g. PC or zero gain) remains unchanged. */
        final Object localRevision;
        private Snapshot(boolean local,boolean remote,int gainPercent,Object epoch,Object localRevision){
            this.local=local;this.remote=remote;this.gainPercent=gainPercent;this.epoch=epoch;this.localRevision=localRevision;
        }
        QuickState quickState(){
            return local?(remote?QuickState.BOTH_MUTED:QuickState.LOCAL_MUTED)
                    :remote?QuickState.REMOTE_MUTED:gainPercent==0?QuickState.ZERO_GAIN:QuickState.UNMUTED;
        }
        boolean muted(){return local||remote||gainPercent==0;}
        float gain(){return muted()?0f:gainPercent/100f;}
        boolean allows(Object expectedEpoch){return !muted()&&epoch==expectedEpoch;}
    }
    private volatile Snapshot state=new Snapshot(false,false,100,new Object(),new Object());
    private boolean initialGainResolved;
    /** Resolve at most once before playback; a local edit permanently wins over late restoration. */
    synchronized boolean restoreGainOnce(boolean remember,int percent){
        if(initialGainResolved)return false;initialGainResolved=true;
        if(!remember||percent<0||percent>100)return false;
        return update(state.local,state.remote,percent);
    }
    Snapshot snapshot(){return state;}
    synchronized boolean setLocal(boolean mute){return update(mute,state.remote,state.gainPercent);}
    /** Apply only the local action actually rendered to the user. Remote/gain
     * changes do not change its meaning; a local ABA cannot revive it. */
    synchronized boolean toggleLocalIf(Object displayedRevision){
        if(state.localRevision!=displayedRevision)return false;
        return update(!state.local,state.remote,state.gainPercent);
    }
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
        state=new Snapshot(local,remote,percent,effective!=prior.muted()?new Object():prior.epoch,
                local!=prior.local?new Object():prior.localRevision);
        return true;
    }
}
