package com.vrfusion.tracker;

/** Read-only UI receipt; never grants tracking authority. No host/token/IO. */
final class TrackingStartStatus {
    static final long ERROR_TTL_MS=10_000;
    enum Phase { IDLE, STARTING, RESOLVING, ACTIVE, INVALID_ADDRESS, RESOLUTION_FAILED, SETUP_FAILED }
    static final class Attempt { private Attempt(){} }
    private Object owner;
    private Attempt attempt;
    private long ticket,high=-1,errorAt=-1;
    private Phase phase=Phase.IDLE;
    private boolean bound;
    private boolean error(){return phase==Phase.INVALID_ADDRESS||phase==Phase.RESOLUTION_FAILED||phase==Phase.SETUP_FAILED;}
    private void reset(){attempt=null;ticket=0;bound=false;errorAt=-1;phase=Phase.IDLE;}
    private boolean advance(long now){
        if(now<0||now<high){reset();high=now;return false;}
        high=now;
        if(error()&&(errorAt<0||now-errorAt>=ERROR_TTL_MS))reset();
        return true;
    }
    synchronized void install(Object service,long now){
        owner=service;reset();high=now;
    }
    synchronized Attempt begin(Object service,long now){
        if(owner==null||owner!=service||!advance(now))return null;
        reset();attempt=new Attempt();phase=Phase.STARTING;return attempt;
    }
    private boolean same(Object service,Attempt a){return service!=null&&owner==service&&a!=null&&a==attempt;}
    synchronized void bind(Object service,Attempt a,long generation,boolean dns,long now){
        if(!same(service,a)||bound||!advance(now))return;
        bound=true;ticket=generation;phase=dns?Phase.RESOLVING:Phase.STARTING;
    }
    synchronized void installing(Object service,Attempt a,long generation,long now){
        if(same(service,a)&&bound&&ticket==generation&&advance(now)&&
                (phase==Phase.STARTING||phase==Phase.RESOLVING))phase=Phase.STARTING;
    }
    synchronized void failBeforeBind(Object service,Attempt a,long now){
        if(same(service,a)&&!bound&&advance(now)&&phase==Phase.STARTING)recordError(Phase.SETUP_FAILED,now);
    }
    synchronized void invalidIdle(Object service,long now){
        if(owner!=null&&owner==service&&advance(now)&&phase!=Phase.STARTING&&phase!=Phase.RESOLVING&&phase!=Phase.ACTIVE){
            reset();recordError(Phase.INVALID_ADDRESS,now);
        }
    }
    synchronized void failed(Object service,Attempt a,long generation,boolean resolution,long now){
        if(same(service,a)&&bound&&ticket==generation&&advance(now)&&
                phase==(resolution?Phase.RESOLVING:Phase.STARTING))
            recordError(resolution?Phase.RESOLUTION_FAILED:Phase.SETUP_FAILED,now);
    }
    private void recordError(Phase value,long now){phase=value;errorAt=now;attempt=null;bound=false;}
    synchronized void active(Object service,Attempt a,long generation,long now){
        if(same(service,a)&&bound&&ticket==generation&&advance(now)&&phase==Phase.STARTING){
            phase=Phase.ACTIVE;attempt=null;bound=false;
        }
    }
    synchronized void clear(Object service){if(owner!=null&&owner==service)reset();}
    // Normal cleanup never fabricates a failure. A failure recorded immediately
    // before cleanup may survive a bounded interval for the visible Activity.
    synchronized void stopResources(Object service){if(owner!=null&&owner==service&&!error())reset();}
    synchronized void destroyed(Object service,long now){
        if(owner==null||owner!=service)return;
        advance(now);if(!error())reset();owner=null;attempt=null;bound=false;
    }
    synchronized Phase read(Object service,boolean locallyRunning,long now){
        if(owner!=service||!advance(now))return Phase.IDLE;
        if(phase==Phase.ACTIVE&&!locallyRunning){reset();}
        if(phase==Phase.IDLE&&locallyRunning&&owner!=null)return Phase.ACTIVE;
        return phase;
    }
}
