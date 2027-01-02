package com.vrfusion.tracker;

import java.util.concurrent.atomic.AtomicInteger;

/** Per-decoder interval counters, no pixels, PTS or inferred display FPS. Decoder thread writes;
 * immutable snapshot is published to the current selected persistent status reader. */
final class DecoderActivity {
    static final long INTERVAL_MS = 2000, MAX_AGE_MS = 4000, MAX_INTERVAL_MS = 10000;
    static final int CAP = 100000;
    static final int MAX_INPUT_BYTES = 16 * 1024 * 1024;
    /** Coarse, fixed-vocabulary local diagnostic reasons (no IPs, IDs, or payloads). */
    enum GateReason {
        NONE,
        SERVICE_STOPPED, NO_SELECTED_PC, SOURCE_MISSING, ROUTE_CLASS_MISMATCH, EPOCH_UNBOUND, BOUND_OK,
        WORKER_STOPPED, NO_STATS_PEER, PEER_CHANGED, PEER_INVALID, NO_WINDOW, NO_SAMPLE_YET, SAMPLE_EXPIRED,
        NO_ACTIVITY_FROM_UI, PUBLISHED_OK
    }
    /** Hard-bounded once-per-reason logger per active service/worker lifetime.
     * Prevents alternating-reason reconnect/anonymous spam; steady path is one volatile read. */
    static final class GateLog {
        private final AtomicInteger seenMask = new AtomicInteger();
        boolean shouldLog(GateReason next) {
            if (next == null || next == GateReason.NONE || next.ordinal() >= 31) return false;
            int bit = 1 << next.ordinal();
            if ((seenMask.get() & bit) != 0) return false;
            for (;;) {
                int prev = seenMask.get();
                if ((prev & bit) != 0) return false;
                if (seenMask.compareAndSet(prev, prev | bit)) return true;
            }
        }
    }
    static GateReason classifyBindGate(boolean serviceRunning, boolean hasSelectedPc,
            boolean hasSource, boolean routeClassAllowed, boolean epochBound) {
        if (!serviceRunning) return GateReason.SERVICE_STOPPED;
        if (!hasSelectedPc) return GateReason.NO_SELECTED_PC;
        if (!hasSource) return GateReason.SOURCE_MISSING;
        if (!routeClassAllowed) return GateReason.ROUTE_CLASS_MISMATCH;
        if (!epochBound) return GateReason.EPOCH_UNBOUND;
        return GateReason.BOUND_OK;
    }
    static GateReason classifyWorkerGate(boolean workerStopped, boolean hasStatsPeer,
            boolean peerMatchesConnected, boolean peerValid, boolean hasWindowForPeer,
            boolean hasSample, boolean sampleFresh) {
        if (workerStopped) return GateReason.WORKER_STOPPED;
        if (!hasStatsPeer) return GateReason.NO_STATS_PEER;
        if (!peerMatchesConnected) return GateReason.PEER_CHANGED;
        if (!peerValid) return GateReason.PEER_INVALID;
        if (!hasWindowForPeer) return GateReason.NO_WINDOW;
        if (!hasSample) return GateReason.NO_SAMPLE_YET;
        if (!sampleFresh) return GateReason.SAMPLE_EXPIRED;
        return GateReason.PUBLISHED_OK;
    }
    static final class Sample {
        final long generation, seq, at, interval;
        final boolean completeAu;
        final int queued, timeouts, tooLarge, ready, coalesced, submitted, stalePtsDropped;
        final long inputBytes; // -1 means unavailable; no payload content retained
        Sample(long generation,long seq,long at,long interval,boolean completeAu,
                int queued,int timeouts,int tooLarge,int ready,int coalesced,int submitted,int stalePtsDropped,long inputBytes) {
            this.generation=generation;this.seq=seq;this.at=at;this.interval=interval;this.completeAu=completeAu;
            this.queued=queued;this.timeouts=timeouts;this.tooLarge=tooLarge;this.ready=ready;
            this.coalesced=coalesced;this.submitted=submitted;this.stalePtsDropped=stalePtsDropped;this.inputBytes=inputBytes;
        }
        String field(long now,boolean localOnly) {
            if(now<at||now-at>=MAX_AGE_MS)return "";
            return ";DEC_ACTIVITY_V1="+generation+","+seq+","+(now-at)+","+interval+","+
                    (localOnly?1:0)+","+(completeAu?1:0)+","+queued+","+timeouts+","+tooLarge+","+ready+","+coalesced+","+submitted
                    +";DEC_STALE_PTS_V1="+generation+","+seq+","+stalePtsDropped
                    +(inputBytes>=0?";DEC_INPUT_BYTES_V1="+generation+","+seq+","+inputBytes:"");
        }
    }
    static final class Window {
        final long generation,peer;
        final boolean completeAu;
        private long from=-1,seq;
        private int queued,timeouts,tooLarge,ready,coalesced,submitted,stalePtsDropped;
        private long inputBytes;
        private boolean bytesValid=true;
        private volatile Sample current;
        Window(long generation,long peer,boolean completeAu){this.generation=generation;this.peer=peer;this.completeAu=completeAu;}
        private static int add(int old,int n){return Math.min(CAP,old+Math.max(0,Math.min(CAP,n)));}
        private boolean begin(long now){
            if(now<0){invalidate();return false;}
            // A resumed decoder must not mix a fresh event into an expired unfinished
            // interval. Keep the sequence monotonic, but revoke old pending/current data.
            if(from>=0&&(now<from||now-from>MAX_INTERVAL_MS))invalidate();
            Sample old=current;
            if(old!=null){
                if(now<old.at)invalidate();
                else if(now-old.at>=MAX_AGE_MS)current=null;
            }
            if(from<0)from=now;
            return true;
        }
        void input(long now){input(now,-1);} // legacy/test input without length
        void input(long now,int length){
            if(!begin(now))return;
            if(length<1||length>MAX_INPUT_BYTES||queued>=CAP)bytesValid=false;
            else if(bytesValid)inputBytes+=length;
            queued=add(queued,1);
        }
        void timeout(long now){if(begin(now))timeouts=add(timeouts,1);}
        void tooLarge(long now){if(begin(now))tooLarge=add(tooLarge,1);}
        void outputs(long now,int ready,int coalesced,boolean submitted,int stalePtsDropped){
            if((ready>0||coalesced>0||submitted||stalePtsDropped>0)&&!begin(now))return;
            this.ready=add(this.ready,ready);
            this.coalesced=add(this.coalesced,coalesced);
            this.stalePtsDropped=add(this.stalePtsDropped,stalePtsDropped);
            if(submitted)this.submitted=add(this.submitted,1);
        }
        private void resetCounts(){from=-1;queued=timeouts=tooLarge=ready=coalesced=submitted=stalePtsDropped=0;inputBytes=0;bytesValid=true;}
        void invalidate(){current=null;resetCounts();}
        void publish(long now){
            if(from<0)return;
            if(now<from){invalidate();return;}
            if(now-from<INTERVAL_MS)return;
            final long duration=now-from;
            if(duration<=MAX_INTERVAL_MS&&generation>0&&peer>0&&
                    (queued>0||timeouts>0||tooLarge>0||ready>0||submitted>0)&&
                    coalesced<=ready&&submitted<=ready-coalesced&&stalePtsDropped<=ready-coalesced-submitted) {
                current=new Sample(generation,++seq,now,duration,completeAu,queued,timeouts,tooLarge,ready,coalesced,submitted,stalePtsDropped,bytesValid&&queued>0?inputBytes:-1);
            } else current=null;
            resetCounts();
        }
        Sample current(){return current;}
        Sample currentForPeer(long connected){return connected>0&&connected==peer?current:null;}
    }
    /** Explicit local power-read scope: only complete post-click windows from one
     * positively current worker/peer/window. No polling of codec or thermal sensors. */
    static final class LocalObservation {
        static final long MAX_SCOPE_MS=8000;
        private final Window window;
        private final java.util.function.BooleanSupplier valid;
        private final long started;
        private boolean retired;
        private long powerAt=-1,lastNow=-1;
        LocalObservation(Window window,java.util.function.BooleanSupplier valid,long started){
            this.window=window;this.valid=valid;this.started=started;
        }
        boolean current(long now){
            if(retired)return false;
            if(window==null||valid==null||started<0||now<started||now<lastNow||now-started>=MAX_SCOPE_MS){
                retired=true;return false;
            }
            try{if(!valid.getAsBoolean()){retired=true;return false;}}
            catch(RuntimeException unavailable){retired=true;return false;}
            lastNow=now;return true;
        }
        void powerRead(long at,long now){
            if(!current(now)||powerAt>=0||at<started||at>now){retired=true;return;}
            powerAt=at;
        }
        Sample observe(long now){
            if(!current(now)||powerAt<0)return null;
            Sample s=window.current();
            if(s==null||s.generation!=window.generation||s.seq<=0||s.interval<INTERVAL_MS
                    ||s.interval>MAX_INTERVAL_MS||s.at<s.interval||s.at-s.interval<started
                    ||s.at<powerAt||now<s.at||now-s.at>=MAX_AGE_MS)return null;
            return current(now)&&window.current()==s?s:null;
        }
    }
    private DecoderActivity(){}
}
