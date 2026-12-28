package com.vrfusion.tracker;

/** Optional, one-handle Wi-Fi performance hint. A held framework lock is not
 * proof of radio behavior, throughput or latency. No Android dependency here. */
final class BestEffortWifiLock {
    enum State { IDLE, HELD, UNAVAILABLE, UNCERTAIN }
    enum Observation { HELD, NOT_HELD, UNKNOWN }
    enum ServicePresence { ABSENT, CURRENT, UNKNOWN }
    private static final class View {
        final State lifecycle;final boolean busy;
        View(State lifecycle,boolean busy){this.lifecycle=lifecycle;this.busy=busy;}
    }
    static final class Snapshot {
        final ServicePresence service;
        final State lifecycle;
        final Observation framework;
        private final BestEffortWifiLock owner;
        private final View stamp;
        private Snapshot(ServicePresence service,State lifecycle,Observation framework,BestEffortWifiLock owner,View stamp){
            this.service=service;this.lifecycle=lifecycle;this.framework=framework;this.owner=owner;this.stamp=stamp;
        }
        static Snapshot noService(){return new Snapshot(ServicePresence.ABSENT,null,Observation.UNKNOWN,null,null);}
        static Snapshot unknown(){return new Snapshot(ServicePresence.UNKNOWN,null,Observation.UNKNOWN,null,null);}
        // Lock-free handoff fence; a stop/start ABA always publishes a new immutable view.
        boolean currentFor(BestEffortWifiLock lock){return owner!=null&&owner==lock&&stamp!=null&&!stamp.busy&&owner.view==stamp;}
    }
    interface Lock {
        void configure();
        boolean isHeld();
        void acquire();
        void release();
    }
    interface Factory { Lock create(); }

    private final Lock lock;
    private final boolean configured;
    private boolean started, mayBeHeld;
    private State state;
    private volatile View view;

    private BestEffortWifiLock(Lock lock, boolean configured) {
        this.lock = lock;
        this.configured = configured;
        state = configured ? State.IDLE : State.UNAVAILABLE;
        view=new View(state,false);
    }

    static BestEffortWifiLock create(Factory factory) {
        Lock lock = null;
        try {
            lock = factory.create();
            if (lock != null) {
                lock.configure();
                return new BestEffortWifiLock(lock, true);
            }
        } catch (RuntimeException unavailable) {
            // Retain a created handle, even if configuring it failed. Never
            // create a replacement or acquire without the non-ref-counted mode.
        }
        return new BestEffortWifiLock(lock, false);
    }

    /** Explicit local readback only: never acquire, release, reconfigure or
     * update the lifecycle state from a diagnostic query. */
    Snapshot snapshot(){
        View before=view;
        if(before.busy)return Snapshot.unknown();
        Observation observed=Observation.UNKNOWN;
        // Read outside the lifecycle monitor. If start/stop overlaps, discard
        // the observation instead of blocking lifecycle on this diagnostic lock.
        if(lock!=null){try{observed=lock.isHeld()?Observation.HELD:Observation.NOT_HELD;}
            catch(RuntimeException unavailable){}}
        return view==before?new Snapshot(ServicePresence.CURRENT,before.lifecycle,observed,this,before):Snapshot.unknown();
    }
    private State publishState(){view=new View(state,false);return state;}

    synchronized State start() {
        if (started) return state; // repeated starts never retry an OS failure
        view=new View(state,true);
        started = true;
        if (!configured) return publishState();
        mayBeHeld = true; // acquire or even an ownership query could partially fail
        try {
            if (!lock.isHeld()) lock.acquire();
            if (lock.isHeld()) state = State.HELD;
            else { mayBeHeld = false; state = State.UNAVAILABLE; }
        } catch (RuntimeException failure) {
            state = State.UNCERTAIN;
        }
        return publishState();
    }

    synchronized State stop() {
        view=new View(state,true);
        started = false;
        if (!mayBeHeld) {
            state = configured ? State.IDLE : State.UNAVAILABLE;
            return publishState();
        }
        // If ownership cannot be queried, conservatively try the same handle.
        // All platform failures stay local; later independent service cleanup
        // must continue even when the vendor's release behavior is uncertain.
        boolean release = true;
        try { release = lock.isHeld(); } catch (RuntimeException uncertain) { }
        try {
            if (release) lock.release();
            mayBeHeld = false;
            state = State.IDLE;
        } catch (RuntimeException failure) {
            state = State.UNCERTAIN;
        }
        return publishState();
    }
}
