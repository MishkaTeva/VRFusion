package com.vrfusion.tracker;

import java.nio.ByteBuffer;

/** One Surface generation: interruptible TCP input, and one exclusive decoder owner. */
abstract class VideoSession {
    static final String AVC = "video/avc", HEVC = "video/hevc";
    static final int CONNECT = -2, EOF = -1;
    private static final int EMPTY = -3;
    private static final long NO_CONFIGURE_FAILURE = Long.MIN_VALUE;
    private static final long CONFIGURE_RETRY_NANOS = 1_000_000_000L;

    /** A direct per-NAL codec lost bytes: do not continue its reference chain. */
    static final class PeerDiscontinuity extends RuntimeException {
        private static final long serialVersionUID = 1L;
        PeerDiscontinuity(String reason) { super(reason); }
    }

    /** Selector.select may wake without a key; an actual idle deadline is authoritative. */
    static long readIdleRemaining(long now, long lastData) {
        return Math.max(0L, 10_000L - Math.max(0L, now - lastData));
    }

    /** One accepted peer. Only an empty nonblocking read starts a selector wait. */
    static final class ReadIdle {
        private long lastDataMs;
        private boolean waiting;

        ReadIdle(long connectedMs) { lastDataMs = connectedMs; }

        long waitRemaining(long nowMs) {
            waiting = true;
            return readIdleRemaining(nowMs, lastDataMs);
        }

        boolean onRead(int count, long nowMs) {
            // A ready key doesn't prove that the read finished in time.
            // Without a wait, the delay may be local decoder backpressure.
            if (waiting && readIdleRemaining(nowMs, lastDataMs) == 0) return false;
            if (count == 0) return true;
            waiting = false;
            lastDataMs = nowMs;
            return true;
        }
    }

    /** A recenter request is acknowledged only after its valid pose is committed. */
    static final class RecenterRequest {
        private final java.util.concurrent.atomic.AtomicReference<Object> pending =
                new java.util.concurrent.atomic.AtomicReference<>(new Object());
        // Identity, not a boolean: a newer request can never be cleared by an older attempt.
        void request() { pending.set(new Object()); }
        static final class Attempt {
            final RecenterRequest local, remote;
            final Object localToken, remoteToken;
            Attempt(RecenterRequest local, RecenterRequest remote, Object localToken, Object remoteToken) {
                this.local = local; this.remote = remote;
                this.localToken = localToken; this.remoteToken = remoteToken;
            }
            private void acknowledge() {
                if (localToken != null) local.pending.compareAndSet(localToken, null);
                if (remoteToken != null) remote.pending.compareAndSet(remoteToken, null);
            }
        }
        static Attempt prepare(RecenterRequest local, RecenterRequest remote,
                               float horizontalCos2, boolean hasInitialYaw) {
            // A vertical forward direction has no reliable horizontal heading. Keep both
            // requests pending without changing either until the new pose can be committed.
            if (!Float.isFinite(horizontalCos2) || horizontalCos2 < 1e-4f) return null;
            Object a = local.pending.get(), b = remote.pending.get();
            return a != null || b != null || !hasInitialYaw ? new Attempt(local, remote, a, b) : null;
        }
        /** Called under the pose/session lock. Invalid quaternion leaves the pose, both
         * request tokens and the packet burst untouched. The pose is written before acknowledgement. */
        static boolean commitQuaternion(float[] current, float qw, float qx, float qy, float qz,
                                        Attempt attempt, PacketFlags burst) {
            float length = (float) Math.sqrt(qw * qw + qx * qx + qy * qy + qz * qz);
            if (!Float.isFinite(length) || length <= 0.0001f) return false;
            current[0] = qw / length; current[1] = qx / length;
            current[2] = qy / length; current[3] = qz / length;
            if (attempt != null) {
                attempt.acknowledge();
                burst.calibrated();
            }
            return true;
        }
        static boolean firstKeyPress(int repeatCount) { return repeatCount == 0; }

        /** Under the pose lock: retire in-flight work and reject old queued callbacks on restart. */
        static final class SensorEpoch {
            static final long INVALID = -1;
            private long generation, startedNanos;
            private boolean running;
            void start(long nanos) { ++generation; startedNanos = nanos; running = true; }
            void stop() { ++generation; running = false; }
            long capture(long timestamp) { return running && timestamp >= startedNanos ? generation : INVALID; }
            boolean current(long captured) { return running && generation == captured; }
        }

        /** Keep the existing ten packet KVRI flag burst tied to the new pose, not the request. */
        static final class PacketFlags {
            static final class Ticket {
                private final int remaining;
                private Ticket(int remaining){this.remaining=remaining;}
                short flags(){return remaining>0?(short)1:(short)0;}
            }
            private static final Ticket EMPTY=new Ticket(0);
            private Ticket pending=EMPTY;
            synchronized void calibrated(){pending=new Ticket(10);}
            synchronized void clear(){pending=EMPTY;}
            synchronized Ticket peek(){return pending;}
            // Failed/abandoned sends do not spend a pulse. A duplicate receipt,
            // old lifetime or newly calibrated burst cannot spend another pulse.
            synchronized void sent(Ticket captured){
                if(captured!=pending||captured==EMPTY)return;
                pending=captured.remaining==1?EMPTY:new Ticket(captured.remaining-1);
            }
        }
    }

    /** One automatic recenter per successful tracking lifetime, not per Surface or TCP peer.
     * A manual request wins over any pending automatic callback, including on another thread. */
    static final class AutoRecenter {
        static final class Epoch {
            final long startedAt;
            Epoch(long startedAt) { this.startedAt = startedAt; }
        }
        private Epoch epoch;
        private boolean consumed;
        synchronized void start(long now) { epoch = new Epoch(now); consumed = false; }
        synchronized void stop() { epoch = null; consumed = false; }
        synchronized Epoch eligible() { return consumed ? null : epoch; }
        // A real retarget may retain an old video TCP peer. Revoke this lifetime's
        // automation without moving the view; only an explicit recenter or new
        // tracking lifetime can resolve the ambiguous source.
        synchronized void suppress() { if (epoch != null) consumed = true; }
        synchronized void manualRequest(RecenterRequest request) {
            suppress();
            request.request();
        }
        synchronized boolean tryRequest(Epoch candidate, RecenterRequest request) {
            if (candidate == null || candidate != epoch || consumed) return false;
            consumed = true;
            request.request();
            return true;
        }

        /** Main-looper, monotonic observation window. Never transfer elapsed
         * wait time to another worker, peer or tracking lifetime. */
        static final class Delay {
            static final long WAIT_MS = 1500L;
            private static final long MAX_POLL_GAP_MS = 500L;
            private Epoch epoch;
            private Object worker;
            private long peer, since, last;
            void clear() { epoch = null; worker = null; peer = since = last = 0L; }
            boolean ready(Epoch nextEpoch, Object nextWorker, long nextPeer, boolean fresh, long now) {
                if (nextEpoch == null || nextWorker == null || nextPeer == 0 || !fresh || now < 0L) {
                    clear();
                    return false;
                }
                if (epoch != nextEpoch || worker != nextWorker || peer != nextPeer ||
                        now < last || now - last > MAX_POLL_GAP_MS) {
                    epoch = nextEpoch;
                    worker = nextWorker;
                    peer = nextPeer;
                    since = last = now;
                    return false;
                }
                last = now;
                return now - since >= WAIT_MS;
            }
        }
    }

    interface Decoder {
        void feed(byte[] data, int offset, int length, int header);
        void drain();
        default void onPeerConnected() {}
        default void lostNal() {}
        default boolean requiresFreshPeerAfterDecoderError() { return false; }
        default long outputPollMillis() { return 2L; }
        void close();
    }

    static final long DIRECT_NORMAL_INPUT_NS = 20_000_000L;
    private static final long DIRECT_STARTUP_INPUT_NS = 250_000_000L;

    /** One startup window per codec, not a fresh 250 ms allowance for every NAL.
     * After the first actual output or after the window, use the normal wait. */
    static long directInputBudget(long firstInput, long now, boolean outputSeen) {
        long elapsed = now - firstInput;
        if (outputSeen || elapsed < 0 || elapsed >= DIRECT_STARTUP_INPUT_NS)
            return DIRECT_NORMAL_INPUT_NS;
        return Math.max(DIRECT_NORMAL_INPUT_NS, DIRECT_STARTUP_INPUT_NS - elapsed);
    }

    /** Native dequeue succeeded too late, or Stop revoked a held input.
     * Complete-AU recovery must flush this buffer rather than queue it. */
    static final int INPUT_HELD_REJECTED = -2;
    interface InputPoll { int dequeue(long timeoutUs, boolean retry); }
    /** Codec-thread-local receipt, reused by complete-AU callers. */
    static final class InputReceipt {
        private long observedAt;
        long observedAt(){return observedAt;}
    }
    static boolean inputBudgetCurrent(long started,long lastObserved,long now,long budget) {
        long elapsed=now-started;
        return now>=lastObserved&&elapsed>=0&&elapsed<budget;
    }

    /** One monotonic budget spans both native input waits and the intervening
     * output drain. Keep the 2-poll steady-state and 32-poll startup caps.
     * A native call already entered cannot be preempted. Report a late held
     * buffer separately so the caller can release it by its own recovery policy. */
    static int awaitInputAdmission(long started,long budget,InputPoll poll,
                                   Runnable drain,java.util.function.BooleanSupplier stopped,
                                   java.util.function.LongSupplier clock,InputReceipt receipt) {
        if(receipt!=null)receipt.observedAt=started;
        budget=Math.min(DIRECT_STARTUP_INPUT_NS,budget);
        int maxPolls=budget>DIRECT_NORMAL_INPUT_NS?32:2;
        long high=started;
        for(int attempt=0;attempt<maxPolls&&!stopped.getAsBoolean();attempt++) {
            long now=clock.getAsLong();
            if(!inputBudgetCurrent(started,high,now,budget))break;
            high=now;
            long remainingUs=(budget-(now-started))/1000L;
            if(remainingUs<=0||stopped.getAsBoolean())break;
            int index=poll.dequeue(Math.min(10_000L,remainingUs),attempt>0);
            // Index ownership remains real even if a vendor returned after
            // its timeout (or Stop won during the syscall).
            if(stopped.getAsBoolean())return index>=0?INPUT_HELD_REJECTED:-1;
            now=clock.getAsLong();
            if(!inputBudgetCurrent(started,high,now,budget))return index>=0?INPUT_HELD_REJECTED:-1;
            high=now;
            if(index>=0){if(receipt!=null)receipt.observedAt=now;return index;}
            if(attempt+1<maxPolls&&!stopped.getAsBoolean())drain.run();
        }
        return -1;
    }

    /** Direct per-NAL playback keeps its previous contract: any failed
     * admission retires the peer/codec, including a late-acquired slot. */
    static int awaitStartupInput(long budget,java.util.function.LongToIntFunction dequeue,
                                 Runnable drain,java.util.function.BooleanSupplier stopped,
                                 java.util.function.LongSupplier clock) {
        long started=clock.getAsLong();
        int index=awaitInputAdmission(started,budget,(timeout,retry)->dequeue.applyAsInt(timeout),drain,stopped,clock,null);
        return index>=0?index:-1;
    }
    /** Owns one direct NAL admission through the actual queue boundary. A late
     * held input is never fabricated into an empty buffer; the caller must
     * retire this peer/codec on TIMEOUT or CAPACITY (or on Stop as usual).
     * Reused per codec, with no additional allocations on the NAL hot path. */
    static final class DirectInputAdmission {
        enum Result { QUEUED, TIMEOUT, CAPACITY, STOPPED }
        interface Queue {
            void submit(int index, int length, long pts, int flags);
        }
        private final InputPoll poll;
        private final Runnable drain;
        private final java.util.function.BooleanSupplier stopped;
        private final java.util.function.LongSupplier clock, nextPts;
        private final java.util.function.IntFunction<ByteBuffer> getInput;
        private final Queue queue;
        private final InputReceipt receipt = new InputReceipt();

        DirectInputAdmission(InputPoll poll, Runnable drain,
                java.util.function.BooleanSupplier stopped,
                java.util.function.LongSupplier clock,
                java.util.function.IntFunction<ByteBuffer> getInput,
                java.util.function.LongSupplier nextPts, Queue queue) {
            this.poll=poll; this.drain=drain; this.stopped=stopped; this.clock=clock;
            this.getInput=getInput; this.nextPts=nextPts; this.queue=queue;
        }

        Result submit(long started, long budget, byte[] nal, int offset, int length, int flags) {
            budget = Math.min(DIRECT_STARTUP_INPUT_NS, budget);
            int index=awaitInputAdmission(started,budget,poll,drain,stopped,clock,receipt);
            if(stopped.getAsBoolean())return Result.STOPPED;
            if(index<0)return Result.TIMEOUT;
            long admitted=clock.getAsLong();
            if(!inputBudgetCurrent(started,receipt.observedAt(),admitted,budget))return Result.TIMEOUT;
            if(stopped.getAsBoolean())return Result.STOPPED;
            ByteBuffer input=getInput.apply(index);
            if(stopped.getAsBoolean())return Result.STOPPED;
            long copiedFrom=clock.getAsLong();
            // getInputBuffer is a vendor call too. Do not copy if it used the
            // remaining allowance, and keep the high-water clock after it.
            if(!inputBudgetCurrent(started,admitted,copiedFrom,budget))return Result.TIMEOUT;
            if(input!=null)input.clear();
            if(input==null||input.remaining()<length)return Result.CAPACITY;
            input.put(nal,offset,length);
            if(stopped.getAsBoolean())return Result.STOPPED;
            long pts=nextPts.getAsLong();
            if(!inputBudgetCurrent(started,copiedFrom,clock.getAsLong(),budget))return Result.TIMEOUT;
            if(stopped.getAsBoolean())return Result.STOPPED;
            queue.submit(index,length,pts,flags);
            return Result.QUEUED;
        }
    }

    /** Poll finished codec outputs four times per refresh, regardless of TCP chunk timing.
     * The floor avoids spinning; unknown display rates use the low-latency default. */
    static long outputPollMillis(float refreshHz) {
        if (!(refreshHz > 0f) || Float.isInfinite(refreshHz)) return 2L;
        return Math.max(1L, Math.min(8L, (long)(250.0 / refreshHz)));
    }

    /** Published atomically; a TCP peer owns one immutable preference for its lifetime. */
    static final class VideoPreference {
        final String mime;
        final boolean hdr10Plus;
        final DolbyP81Config dovi;
        VideoPreference(String mime, boolean hdr10Plus, DolbyP81Config dovi) {
            this.mime = dovi != null || HEVC.equals(mime) ? HEVC : AVC;
            this.hdr10Plus = dovi == null && HEVC.equals(this.mime) && hdr10Plus;
            this.dovi = dovi;
        }
    }

    static final class Preferences {
        private volatile VideoPreference value = new VideoPreference(AVC, false, null);
        private boolean initialized;
        VideoPreference get() { return value; }
        synchronized void restore(String mime) {
            if (!initialized) { value = new VideoPreference(mime, false, null); initialized = true; }
        }
        synchronized VideoPreference codec(String mime, boolean hdr) {
            VideoPreference previous = value;
            value = new VideoPreference(mime, hdr, null);
            initialized = true;
            return previous;
        }
        synchronized void dolby(DolbyP81Config dovi) {
            value = new VideoPreference(value.mime, false, dovi);
            initialized = true;
        }
    }

    /** Timestamp belongs to the decoder's peer, never to the next connected socket. */
    static final class PeerOutput {
        final long peer;
        private volatile long lastSubmitted = -1;
        PeerOutput(long peer) { this.peer = peer; }
        void submitted(long now) { lastSubmitted = now; }
        boolean current(long connected) { return peer != 0 && connected == peer; }
        /** Raw actual submission receipt, never inferred from packet arrival or UI polls. */
        long submittedAt(long connected) { return current(connected) ? lastSubmitted : -1L; }
        boolean recent(long connected, long now) {
            return recentAfter(connected, now, -1L);
        }
        /** Strictly newer than the tracking epoch: do not use prior-session output. */
        boolean recentAfter(long connected, long now, long after) {
            long at = submittedAt(connected);
            return at >= 0 && at > after && now >= at && now - at < 1500;
        }
    }

    /** A local diagnostic lease for one exact selected video peer. The source
     * is bound to one immutable worker; identities are process-local objects,
     * never route addresses or persisted/exported values. Snapshot reads are
     * observations, not an atomic lock with the transport/decoder threads. */
    static final class OutputLease {
        interface Source { Snapshot snapshot(); }
        static final class Snapshot {
            final Object accepted, binding;
            final PeerOutput output;
            final long connected;
            final boolean stopped;
            Snapshot(Object accepted, Object binding, PeerOutput output, long connected, boolean stopped) {
                this.accepted=accepted; this.binding=binding; this.output=output;
                this.connected=connected; this.stopped=stopped;
            }
        }
        static final class Observation {
            final boolean connected;
            final long submittedAtMs; // -1 when no current submission (including EOF)
            private Observation(boolean connected, long submittedAtMs) {
                this.connected=connected; this.submittedAtMs=submittedAtMs;
            }
        }
        private final Source source;
        private final Object accepted, binding;
        private final PeerOutput output;
        private final long peer;
        private final java.util.function.BooleanSupplier routeValid;

        OutputLease(Source source, Object accepted, Object binding, PeerOutput output, long peer,
                    java.util.function.BooleanSupplier routeValid) {
            this.source=source; this.accepted=accepted; this.binding=binding;
            this.output=output; this.peer=peer; this.routeValid=routeValid;
        }

        private boolean matches(Snapshot s) {
            if (s==null || s.stopped || s.accepted!=accepted || s.output!=output) return false;
            if (s.connected==peer) return s.binding==binding;
            // Reader publishes connected=0 before clearing StatsPeer on EOF.
            // Only the original accepted lifetime/output may observe this
            // disconnect; any subsequent accept changes the opaque token.
            return s.connected==0 && (s.binding==null || s.binding==binding);
        }

        /** Null means unknown/retired, not a confirmed output interruption.
         * Recheck the same worker's identity and selected-route proof around
         * the actual timestamp read. A new accepted peer cannot inherit it. */
        Observation observe() {
            if (source==null || accepted==null || binding==null || output==null || peer<=0
                    || !output.current(peer) || routeValid==null) return null;
            try {
                Snapshot before=source.snapshot();
                if (!matches(before) || !routeValid.getAsBoolean()) return null;
                Snapshot current=source.snapshot();
                if (!matches(current) || current.connected!=before.connected) return null;
                long stamp=current.connected==peer ? output.submittedAt(peer) : -1L;
                if (!routeValid.getAsBoolean()) return null;
                Snapshot after=source.snapshot();
                if (!matches(after) || after.connected!=current.connected) return null;
                return new Observation(current.connected==peer, stamp);
            } catch (RuntimeException unavailable) { return null; }
        }
    }

    /** G4/P1 local opt-in diagnostic: a short notice only after observed
     * actual peer submissions become unavailable. No claim about physical
     * display, cause, tracking/safety or an authenticated frame's contents. */
    static final class OutputNotice {
        static final long FRESH_MS=1500L, MAX_POLL_GAP_MS=500L, NOTICE_MS=3000L, COOLDOWN_MS=60000L;
        private Object lease;
        private long clock=-1L, scopeAt=-1L, lastPoll=-1L, lastStamp=-1L, shownAt=-1L, lastAlert=-1L;
        private int distinct;
        private boolean armed, invalidClock;

        /** Retire observed evidence/visibility, but keep the Activity's cooldown.
         * No scope change, opt-out or higher-priority notice can replay loss. */
        void clear() {
            lease=null; scopeAt=lastPoll=lastStamp=shownAt=-1L;
            distinct=0; armed=false;
        }

        /** Caller supplies the same positively current opaque lease on each
         * observation; -1 is unavailable, while null/!eligible is unknown.
         * Suppression consumes a loss rather than delaying/replaying it. */
        boolean update(Object nextLease, long now, long submittedAt, boolean eligible, boolean suppressed) {
            if (now<0L) { clear(); invalidClock=true; return false; }
            if (invalidClock || (clock>=0L && now<clock)) {
                clear();
                // A prior alert's elapsed time is unknown after a clock break.
                if (lastAlert>=0L) lastAlert=now;
                invalidClock=false; clock=now; return false;
            }
            clock=now;
            if (!eligible || nextLease==null) { clear(); return false; }
            if (lease!=nextLease || lastPoll<0L || now-lastPoll>MAX_POLL_GAP_MS) {
                clear(); lease=nextLease; scopeAt=now;
            }
            lastPoll=now;
            if (submittedAt< -1L || submittedAt>now || (submittedAt>=0L && submittedAt<lastStamp)) {
                clear(); return false; // malformed or regressing receipt is not a loss
            }
            boolean fresh=submittedAt>=0L && now-submittedAt<FRESH_MS;
            if (fresh) {
                shownAt=-1L; // real observed recovery supersedes the notice immediately
                if (submittedAt>lastStamp) {
                    if (!armed && submittedAt>=scopeAt) {
                        // Three distinct actual receipts at/after this observed
                        // scope floor, with bounded cadence. Historical output
                        // is only a watermark; repeated reads create no evidence.
                        distinct=lastStamp>=scopeAt && submittedAt-lastStamp<=MAX_POLL_GAP_MS ? distinct+1 : 1;
                        if (distinct>=3) armed=true;
                    }
                    lastStamp=submittedAt;
                }
                return false;
            }
            if (submittedAt>=0L) lastStamp=submittedAt; // even a stale real receipt cannot regress later
            if (suppressed) shownAt=-1L;
            distinct=0; // partial arming cannot span unavailable evidence
            if (armed) {
                armed=false; // consume the transition even during cooldown/suppression
                if (!suppressed && (lastAlert<0L || now-lastAlert>=COOLDOWN_MS)) {
                    lastAlert=shownAt=now;
                }
            }
            if (shownAt>=0L && now-shownAt>=NOTICE_MS) shownAt=-1L;
            return shownAt>=0L;
        }
    }

    /** Main-looper intent order, independent of Surface churn or service "already active". */
    static final class Requests {
        enum ButtonAction { START, STOP, STOPPING }

        private boolean initialized, wanted = true;
        static final long STOP_TIMEOUT_MS = 5000;
        private long sequence, pendingStop, stopAt, candidateLocalStop;
        private LocalStopReceipt localStopReceipt;

        // Main-looper request ownership, never persisted. Only a distinct
        // confirmed local Stop can issue this opaque receipt. Its volatile
        // revocation is observable by a diagnostic worker without reading UI state.
        static final class LocalStopReceipt {
            private volatile boolean revoked;
            private LocalStopReceipt() {}
        }

        LocalStopReceipt localStopReceipt() {
            return !wanted && pendingStop==0 && localStopReceipt!=null && !localStopReceipt.revoked
                    ? localStopReceipt:null;
        }

        private void retireLocalStop() {
            candidateLocalStop=0;
            if (localStopReceipt!=null) localStopReceipt.revoked=true;
            localStopReceipt=null;
        }

        // An accepted tracking start invalidates diagnostic authority before
        // asynchronous resolution without changing existing video intent order.
        void revokeDiagnosticAuthority() { retireLocalStop(); }

        boolean wanted() { return wanted; }
        void restore(boolean saved) { if (!initialized) { wanted = saved; initialized = true; } }
        long manualStop(long now) {
            retireLocalStop(); // generic / PC stop does not grant local diagnostic authority
            initialized = true; wanted = false; stopAt = now;
            return pendingStop = ++sequence;
        }
        long localManualStop(long now) {
            long token=manualStop(now);
            candidateLocalStop=token;
            return token;
        }
        boolean pending(long token) { return token != 0 && pendingStop == token; }

        // Existing generic retirement (including dispatch failure) deliberately
        // cannot issue a receipt, even if a future caller uses localManualStop.
        void stopHandled(long token) {
            if (pending(token)) { pendingStop=0; retireLocalStop(); }
        }
        void stopDispatchFailed(long token) { stopHandled(token); }

        // Future service ACK adapter must call this only after the actual local
        // Stop is complete, using the same monotonic clock as localManualStop.
        // Do not depend on periodic expiry (the UI may be paused or delayed).
        boolean confirmLocalStop(long token,long now) {
            if (!pending(token) || candidateLocalStop!=token) return false;
            if (stopAt<0 || now<stopAt || now-stopAt>=STOP_TIMEOUT_MS) {
                stopHandled(token); // matching invalid ACK retires, never grants
                return false;
            }
            pendingStop=0;
            candidateLocalStop=0;
            localStopReceipt=new LocalStopReceipt();
            return true;
        }
        boolean expireStop(long now) {
            if (pendingStop == 0 || now < stopAt || now - stopAt < STOP_TIMEOUT_MS) return false;
            pendingStop = 0;
            retireLocalStop();
            return true; // wanted stays false; only a genuine later Start may revive video
        }

        ButtonAction buttonAction(boolean serviceActive) {
            if (pendingStop != 0) return ButtonAction.STOPPING;
            return serviceActive ? ButtonAction.STOP : ButtonAction.START;
        }

        ButtonAction clickAction(ButtonAction shown, boolean serviceActive) {
            // If an asynchronous service change made the displayed intent stale, refresh
            // the button without interpreting this tap as a request for the opposite action.
            return shown != ButtonAction.STOPPING && shown == buttonAction(serviceActive) ? shown : null;
        }

        boolean acceptedStart() {
            if (pendingStop != 0) return false; // an older queued start cannot undo a local Stop
            retireLocalStop();
            initialized = wanted = true;
            return true;
        }
    }

    /** I3/K4 local brightness-only policy. Observed quiet rotation is not
     * proof that the headset is off-head, nor a command to any producer.
     * Times are elapsed realtime nanoseconds from one local boot clock. */
    static final class StillnessDimmer {
        static final long FRESH_NS=500_000_000L, MAX_GAP_NS=500_000_000L, QUIET_NS=45_000_000_000L;
        private static final double MOVE_DOT=Math.cos(Math.PI/360.0); // 1 degree, quaternion half-angle
        private Object route, poseEpoch, poseSource;
        private long clock=-1L, floor=-1L, lastPoll=-1L, lastStamp=-1L, quietAt=-1L;
        private double aw,ax,ay,az,lw,lx,ly,lz;
        private boolean dimmed;

        /** Retire observed evidence. No prior quiet duration crosses a
         * touch, lifecycle or explicit opt-in transition. */
        void clear() {
            route=poseEpoch=poseSource=null;
            floor=lastPoll=lastStamp=quietAt=-1L;
            dimmed=false;
        }

        private void scope(Object nextRoute,Object nextEpoch,Object nextSource,long now) {
            clear(); route=nextRoute; poseEpoch=nextEpoch; poseSource=nextSource; floor=now;
        }

        boolean update(Object nextRoute,Object nextEpoch,Object nextSource,long now,long stamp,
                       double w,double x,double y,double z,boolean eligible) {
            if (now<=0L || (clock>=0L && now<clock)) {
                clear();clock=now>0L?now:-1L;return false;
            }
            clock=now;
            double norm=w*w+x*x+y*y+z*z;
            if (!eligible || nextRoute==null || nextEpoch==null || nextSource==null
                    || stamp<=0L || stamp>now || now-stamp>=FRESH_NS
                    || !Double.isFinite(norm) || Math.abs(norm-1.0)>0.001) {
                clear();return false;
            }
            double inverse=1.0/Math.sqrt(norm);
            w*=inverse;x*=inverse;y*=inverse;z*=inverse;
            if (route!=nextRoute || poseEpoch!=nextEpoch || poseSource!=nextSource
                    || lastPoll<0L || now-lastPoll>MAX_GAP_NS) {
                scope(nextRoute,nextEpoch,nextSource,now);
            }
            if (stamp<lastStamp) {clear();return false;}
            if (stamp==lastStamp) {
                // A duplicate must be the same observation, including its
                // quaternion up to its equivalent sign. It cannot arm or
                // extend a quiet interval.
                boolean same=(w==lw&&x==lx&&y==ly&&z==lz)||(w==-lw&&x==-lx&&y==-ly&&z==-lz);
                if (!same) {clear();return false;}
                lastPoll=now;return dimmed;
            }
            if (lastStamp>=0L && stamp-lastStamp>MAX_GAP_NS)
                scope(nextRoute,nextEpoch,nextSource,now);
            lastPoll=now;lastStamp=stamp;lw=w;lx=x;ly=y;lz=z;
            if (stamp<floor) return false; // historical fresh receipt is only a watermark
            // Compare to the quiet anchor, not only the previous sample;
            // slow cumulative movement is not hidden by small steps.
            if (quietAt<0L || Math.abs(aw*w+ax*x+ay*y+az*z)<=MOVE_DOT+1e-12) {
                aw=w;ax=x;ay=y;az=z;quietAt=stamp;dimmed=false;
            }
            dimmed=stamp-quietAt>=QUIET_NS;
            return dimmed;
        }
    }

    /** A visible owner may prevent normal display timeout only while an actual
     * tracking session or recent decoder submission exists. A request alone
     * (including the default listening state) confers no such permission. */
    // A resumed Activity alone is insufficient on a retained/show-when-locked
    // Surface. A fresh interactive display is required, while tracking intent
    // and audio/privacy authorization remain independent.
    static boolean mayStartVideo(boolean current, boolean resumed, boolean interactive,
                                 boolean wanted, boolean validSurface, boolean workerRunning) {
        return current && resumed && interactive && wanted && validSurface && !workerRunning;
    }

    static boolean keepScreenAwake(boolean visible, boolean wanted, boolean tracking, boolean decoded) {
        return visible && wanted && (tracking || decoded);
    }

    /** Main-looper ownership of the window override, separate from transport lifetime. */
    static final class Brightness {
        enum Mode { SYSTEM, VIDEO, DIM }
        private boolean dimmed;
        private Mode applied;

        boolean dimmed() { return dimmed; }
        void setDimmed(boolean dim) { dimmed = dim; }

        Mode desired(boolean visible, boolean receiving) {
            if (!visible) return Mode.SYSTEM;
            return dimmed ? Mode.DIM : receiving ? Mode.VIDEO : Mode.SYSTEM;
        }

        boolean needsApply(Mode desired) { return applied != desired; }
        void applied(Mode mode) { applied = mode; }
    }

    /** Process-wide in the Activity. Only the newest request survives a retiring session. */
    static final class Gate {
        private VideoSession active, wanted;
        private boolean quarantined;
        private DiagnosticLease diagnostic,completedDiagnostic;

        /**
         * A separately owned diagnostic may use the decoder slot only after a
         * matching acknowledged explicit local Stop and actual video retirement.
         * Neither a disconnected peer nor a cancelled-but-still-retiring worker
         * constitutes idle. Production Start always takes priority by revocation,
         * never by starting a second native decoder concurrently.
         */
        static final class DiagnosticLease {
            private final Requests.LocalStopReceipt stopReceipt;
            private volatile boolean cancelled;
            private volatile Thread worker;
            // Terminal evidence is published by the exact worker under Gate.
            private boolean terminal, cleanupConfirmed;
            private DiagnosticLease(Requests.LocalStopReceipt stopReceipt) {
                this.stopReceipt=stopReceipt;
            }
            boolean cancelled() { return cancelled || stopReceipt.revoked; }
            Thread.State workerState() {
                Thread current=worker;
                return current==null?null:current.getState();
            }
            /** For an owner-independent off-main reaper, never the main looper.
             * The actual Thread reference cannot escape this lease. */
            boolean awaitWorkerTermination(long timeoutMs) throws InterruptedException {
                Thread current=worker;
                if (current==null || current==Thread.currentThread() || timeoutMs<=0) return false;
                current.join(timeoutMs);
                return current.getState()==Thread.State.TERMINATED;
            }
        }

        interface DiagnosticWork {
            // Own every native resource on this worker. Return true only if
            // all attempted resources have confirmed retirement. Cancellation
            // is cooperative, not permission to release from another thread.
            boolean run(DiagnosticLease lease);
        }
        enum DiagnosticRelease { STALE, PENDING, RETIRED, QUARANTINED }

        synchronized boolean diagnosticAvailable() {
            return !quarantined && active==null && wanted==null && diagnostic==null;
        }

        /** Exact completed lease only; availability alone cannot detect an
         * intervening reservation/start which was already retired. */
        synchronized boolean diagnosticCompletionCurrent(DiagnosticLease lease) {
            return lease!=null&&completedDiagnostic==lease&&!lease.cancelled()&&diagnosticAvailable();
        }

        /** Main-looper caller validates visible/local scope separately. */
        synchronized DiagnosticLease tryReserveDiagnostic(Requests requests,Requests.LocalStopReceipt receipt) {
            if(CompanionRole.active())return null;
            if (!diagnosticAvailable() || requests==null || receipt==null || requests.localStopReceipt()!=receipt) return null;
            diagnostic=new DiagnosticLease(receipt);
            completedDiagnostic=null;
            return diagnostic;
        }

        /** Only Gate can start the exact reserved worker, once. Work runs on
         * its own thread, never as a callback under the Gate monitor. */
        synchronized boolean startDiagnostic(DiagnosticLease lease,DiagnosticWork work) {
            if (lease==null || diagnostic!=lease || lease.worker!=null) return false;
            if (lease.cancelled() || work==null) { cancelDiagnosticLocked(); return false; }
            try {
                Thread worker=new Thread(() -> runDiagnostic(lease,work),"VRFusion-CodecDiagnostic");
                worker.setDaemon(true);
                lease.worker=worker;
                worker.start();
                return true;
            } catch (RuntimeException | Error unavailable) {
                lease.cancelled=true;
                // Only Gate owns Thread.start. NEW means it never ran and no
                // diagnostic resource could have been acquired. Otherwise keep
                // ownership until that exact worker's termination is observed.
                if (lease.worker==null || lease.worker.getState()==Thread.State.NEW) {
                    diagnostic=null;
                    launch();
                }
                return false;
            }
        }

        private void runDiagnostic(DiagnosticLease lease,DiagnosticWork work) {
            boolean confirmed=false;
            try {
                // A revoked-before-entry worker has acquired nothing.
                confirmed=lease.cancelled() || work.run(lease);
            } catch (RuntimeException | Error unavailable) {
                // No affirmative cleanup receipt on exception.
            } finally {
                synchronized (this) {
                    if (diagnostic==lease && lease.worker==Thread.currentThread()) {
                        lease.terminal=true;
                        lease.cleanupConfirmed=confirmed;
                    }
                }
            }
        }

        synchronized boolean cancelDiagnostic(DiagnosticLease lease) {
            if(lease!=null&&completedDiagnostic==lease){
                completedDiagnostic=null;lease.cancelled=true;return true;
            }
            if (lease==null || diagnostic!=lease) return false;
            cancelDiagnosticLocked();
            return true;
        }

        private void cancelDiagnosticLocked() {
            diagnostic.cancelled=true;
            if (diagnostic.worker==null) {
                // Gate never launched a worker: no native resource exists.
                diagnostic=null;
                launch();
            }
        }

        /** Only actual worker termination releases the physical reservation.
         * A terminal boolean while still RUNNABLE is insufficient. */
        synchronized DiagnosticRelease reapDiagnostic(DiagnosticLease lease) {
            if (lease==null || diagnostic!=lease) return DiagnosticRelease.STALE;
            if (lease.worker==null || lease.worker.getState()!=Thread.State.TERMINATED)
                return DiagnosticRelease.PENDING;
            boolean confirmed=lease.terminal && lease.cleanupConfirmed;
            diagnostic=null;
            if (!confirmed) {
                quarantine();
                return DiagnosticRelease.QUARANTINED;
            }
            // The old diagnostic may retire in order to launch a pending
            // production worker. Even a failed/synchronously retired launch
            // is not a return to the diagnostic's completion epoch.
            boolean publish=active==null&&wanted==null&&!lease.cancelled();
            launch();
            if(publish&&diagnosticAvailable())completedDiagnostic=lease;
            return DiagnosticRelease.RETIRED;
        }

        synchronized void start(VideoSession next) {
            if(CompanionRole.active()){next.cancel();return;}
            if (next == wanted || next.stopped()) return;
            if (quarantined) {
                next.cancel();
                return;
            }
            completedDiagnostic=null;
            if (wanted != null && wanted != active) wanted.cancel();
            wanted = next;
            if (diagnostic!=null) {
                cancelDiagnosticLocked();
                return; // newest wanted survives until confirmed diagnostic retirement
            }
            if (active == null) launch();
            else active.cancel();
        }

        synchronized boolean isQuarantined() { return quarantined; }
        synchronized boolean isIdleForCompanion(){return !quarantined&&active==null&&wanted==null&&diagnostic==null;}
        enum LocalUse { EMPTY, BUSY, UNKNOWN }
        synchronized LocalUse localUse(){
            if(quarantined)return LocalUse.UNKNOWN;
            return active==null&&wanted==null&&diagnostic==null?LocalUse.EMPTY:LocalUse.BUSY;
        }

        synchronized void stop(VideoSession session) {
            if (wanted == session) wanted = null;
            session.cancel(); // never joins, closes a socket or calls a codec on this thread
        }

        private void launch() {
            if(CompanionRole.active()){if(wanted!=null){wanted.cancel();wanted=null;}return;}
            if (active!=null || diagnostic!=null || quarantined) return;
            active = wanted;
            if (active != null) active.launchWorkers(this);
        }

        private void quarantine() {
            completedDiagnostic=null;
            quarantined = true;
            if (wanted != null) wanted.cancel();
            wanted = null;
        }

        private synchronized void finished(VideoSession session) {
            if (active != session) return;
            if (wanted == session) wanted = null;
            active = null;
            if (session.releaseFailed) {
                // A failed native release is not proof that its resources are available again.
                quarantine();
            } else {
                launch();
            }
        }
    }

    private final String initialMime;
    // Exactly two transport chunks: one owned by the receiver and one by the parser,
    // or one published and one owned by the parser. No extra data queue.
    private final ByteBuffer[] chunks = { ByteBuffer.allocate(65536), ByteBuffer.allocate(65536) };
    private int writeIndex, queuedIndex = -1, processingIndex = -1;
    private int message = EMPTY;
    private boolean processing;

    /** Receiver thread only; previous successful deliver has reserved the writable slot. */
    final ByteBuffer receiveBuffer() { return chunks[writeIndex]; }
    private volatile boolean cancelled;
    private volatile boolean releaseFailed;
    private volatile String currentMime;
    private Thread receiver;
    private int remaining = 2;
    private Decoder decoder; // accessed only on the decoder thread
    private long avcConfigureFailedAt = NO_CONFIGURE_FAILURE;
    private long hevcConfigureFailedAt = NO_CONFIGURE_FAILURE;

    VideoSession(String initialMime) { this.initialMime = initialMime; }
    final boolean stopped() { return cancelled; }
    final String mime() { return currentMime; }

    abstract void receive() throws Exception;
    abstract Decoder openDecoder(String mime) throws Exception;
    abstract void error(String where, Exception failure);
    // Alternate authenticated framing can run on the SAME gated decoder owner.
    // Legacy sessions retain the existing Annex-B loop unchanged.
    void decodeOwned() throws Exception { decode(); }
    void switched(String mime) {}
    boolean newPeerPreferenceChanged() { return false; }
    String preferredMime() { return initialMime; }
    boolean isTransientDecoderError(Exception failure) { return false; }
    // Production closes only the current accepted socket and wakes its reader.
    // If an adapter cannot do that, stop rather than continue a corrupt stream.
    void retirePeerAfterInputLoss(PeerDiscontinuity failure) { cancel(); }
    /** Close only the supplied accepted channel; promptly unblock its selector. */
    static void closeAcceptedPeer(java.nio.channels.SocketChannel client,
            java.nio.channels.Selector selector) throws java.io.IOException {
        try { client.close(); }
        finally { selector.wakeup(); }
    }
    long nowNanos() { return System.nanoTime(); }

    // Factory seam for deterministic startup-failure tests; production still
    // creates the same pair of ordinary Java threads.
    Thread newWorkerThread(Runnable task, String name) { return new Thread(task, name); }

    private static boolean unstarted(Thread worker) {
        return worker == null || worker.getState() == Thread.State.NEW;
    }

    private void launchWorkers(Gate gate) {
        Thread codec = null;
        try {
            receiver = newWorkerThread(() -> runWorker(gate, true), "VRFusion-VideoReceiver");
            codec = newWorkerThread(() -> runWorker(gate, false), "VRFusion-Decoder");
            codec.setPriority(Thread.MAX_PRIORITY);
            receiver.start();
            codec.start();
        } catch (RuntimeException | Error failure) {
            // A published Gate session must retire even when one worker never
            // existed or Thread.start failed. Revoke the session first; a worker
            // that actually started still owns its cleanup and finally receipt.
            // NEW/null alone proves that no such worker can issue that receipt.
            Error fatal = failure instanceof Error ? (Error)failure : null;
            try {
                cancel();
            } catch (RuntimeException interruptRejected) {
                // cancel already revoked the session and notified its waiters.
                // A receiver that cannot be interrupted still owns its slot.
            } catch (Error interruptFatal) {
                if (fatal == null) fatal = interruptFatal;
            } finally {
                int neverStarted = (unstarted(receiver) ? 1 : 0) + (unstarted(codec) ? 1 : 0);
                if (neverStarted != 0) workersRetired(gate, neverStarted);
            }
            // Recover from ordinary launch rejection without an abstract callback
            // under Gate; do not hide fatal VM errors.
            if (fatal != null) throw fatal;
        }
    }

    private void workersRetired(Gate gate, int count) {
        boolean finished;
        synchronized (this) { remaining -= count; finished = remaining == 0; }
        if (finished) gate.finished(this); // do not hold the session monitor
    }

    private void runWorker(Gate gate, boolean read) {
        try {
            if (!stopped()) {
                if (read) receive();
                else decodeOwned();
            }
        } catch (Exception e) {
            if (!stopped()) error(read ? "receiver" : "decoder", e);
        } finally {
            try { cancel(); }
            finally { workersRetired(gate, 1); }
        }
    }

    private void cancel() {
        Thread toInterrupt;
        synchronized (this) {
            if (cancelled) return;
            cancelled = true;
            notifyAll();
            toInterrupt = receiver;
        }
        // Interrupt directly outside the monitor to avoid spawning an OS thread per stop/reconnect.
        if (toInterrupt != null && toInterrupt != Thread.currentThread()) {
            toInterrupt.interrupt();
        }
    }

    final void releaseUncertain() {
        releaseFailed = true;
        cancel();
    }

    /** Receiver-owned, read-only observation of the accept/EOF barrier.
     * IDLE says an old accepted socket was closed and its EOF handoff drained;
     * it is not a reservation against a future accept or proof of rendering. */
    enum PeerIdleState { UNKNOWN, BUSY, IDLE }
    static final class PeerIdleBarrier {
        private volatile PeerIdleState state=PeerIdleState.UNKNOWN;
        void listenerReady(){state=PeerIdleState.IDLE;}
        void accepted(){state=PeerIdleState.BUSY;}
        void retired(boolean eofDrained,boolean listenerOpen){
            state=eofDrained&&listenerOpen?PeerIdleState.IDLE:PeerIdleState.UNKNOWN;
        }
        void unavailable(){state=PeerIdleState.UNKNOWN;}
        PeerIdleState observed(boolean stopped){return stopped?PeerIdleState.UNKNOWN:state;}
    }

    /** Wait for all published work. Control marks use the same barrier across peers. */
    final synchronized boolean awaitDrained() throws InterruptedException {
        while (!cancelled && (message != EMPTY || processing)) wait();
        return !cancelled;
    }

    /** Publish one complete byte chunk; never drop arbitrary encoded data. */
    final synchronized boolean deliver(int size) throws InterruptedException {
        if (cancelled) return false;
        if (size == CONNECT || size == EOF) {
            if (!awaitDrained()) return false;
            message = size;
            notifyAll();
            // Old peer is fully retired before another socket can send bytes.
            return awaitDrained();
        }
        if (size <= 0 || size > chunks[writeIndex].capacity()) throw new IllegalArgumentException("chunk size");
        while (!cancelled && message != EMPTY) wait();
        if (cancelled) return false;
        queuedIndex = writeIndex;
        message = size;
        writeIndex ^= 1;
        notifyAll();
        // If both slots are occupied, block before the next socket read. The parser
        // keeps exclusive ownership until append returns (even when MediaCodec stalls).
        while (!cancelled && (processingIndex == writeIndex || queuedIndex == writeIndex)) wait();
        return !cancelled;
    }

    private void decode() throws InterruptedException {
        AnnexBReader reader = new AnnexBReader(2 * 1024 * 1024, this::feed, () -> {
            if (!stopped() && decoder != null) decoder.lostNal();
        });
        try {
            selectCodec(initialMime, false);
            boolean hasPeer = false, peerActive = false;
            String preferredMime = initialMime;
            String lastRequestedMime = initialMime;
            long lastRecoverAt = NO_CONFIGURE_FAILURE;
            while (!stopped()) {
                int next, chunkIndex = -1;
                synchronized (this) {
                    if (!cancelled && message == EMPTY)
                        wait(peerActive && decoder != null ? decoder.outputPollMillis() : 0L);
                    if (cancelled) break;
                    next = message;
                    if (next != EMPTY) {
                        chunkIndex = queuedIndex;
                        processingIndex = chunkIndex;
                        queuedIndex = -1;
                        processing = true;
                        message = EMPTY;
                        notifyAll();
                    }
                }
                if (next == CONNECT) {
                    reader.reset();
                    avcConfigureFailedAt = hevcConfigureFailedAt = NO_CONFIGURE_FAILURE;
                    lastRecoverAt = NO_CONFIGURE_FAILURE;
                    boolean profileChanged = newPeerPreferenceChanged();
                    String requestedMime = preferredMime();
                    boolean mimeChanged = requestedMime != null && !requestedMime.equals(lastRequestedMime);
                    if (requestedMime != null) lastRequestedMime = requestedMime;
                    if (hasPeer || profileChanged || mimeChanged) {
                        if (profileChanged || mimeChanged) {
                            preferredMime = requestedMime != null ? requestedMime : initialMime;
                        } else if (currentMime != null) {
                            preferredMime = currentMime;
                        }
                        closeDecoder(); // no delayed output from a superseded peer
                        if (!stopped()) selectCodec(preferredMime, false);
                    }
                    if (!stopped() && decoder != null) decoder.onPeerConnected();
                    hasPeer = true;
                    peerActive = true;
                } else if (next == EOF) {
                    peerActive = false;
                    // Retire this whole generation, including its undelimited tail.
                    // Do not feed or drain the retired stream into the active Surface.
                    reader.reset();
                    if (currentMime != null) preferredMime = currentMime;
                    closeDecoder();
                } else if (next > 0 && peerActive) {
                    try {
                        reader.append(chunks[chunkIndex].array(), next);
                    } catch (PeerDiscontinuity loss) {
                        // Abort this peer, including the rest of this chunk and
                        // any queued old-peer chunk; wait for CONNECT before
                        // reopening. The owner's close releases held codec input.
                        peerActive = false;
                        reader.reset();
                        if (currentMime != null) preferredMime = currentMime;
                        retirePeerAfterInputLoss(loss);
                        closeDecoder();
                    } catch (RuntimeException e) {
                        long now = nowNanos();
                        String restartMime = currentMime != null ? currentMime : preferredMime;
                        peerActive = recoverOrRethrow(e, reader, restartMime, lastRecoverAt, now);
                        if (!peerActive) preferredMime = restartMime;
                        lastRecoverAt = now;
                    }
                }
                if (next != EMPTY) {
                    synchronized (this) { processingIndex = -1; processing = false; notifyAll(); }
                }
                // Drain also between chunks; don't add a 10 ms stall per NAL.
                if (!stopped() && peerActive && decoder != null) {
                    try {
                        decoder.drain();
                    } catch (RuntimeException e) {
                        long now = nowNanos();
                        String restartMime = currentMime != null ? currentMime : preferredMime;
                        peerActive = recoverOrRethrow(e, reader, restartMime, lastRecoverAt, now);
                        if (!peerActive) preferredMime = restartMime;
                        lastRecoverAt = now;
                    }
                }
            }
        } finally {
            closeDecoder();
        }
    }

    private void feed(byte[] nal, int offset, int length) {
        if (stopped()) return;
        int header = AnnexBReader.headerOffset(nal, offset, length);
        if (header < 0) return;
        switch (AnnexBReader.codecMarker(nal, header, offset + length)) {
            case AVC: selectCodec(AVC, true); break;
            case HEVC: selectCodec(HEVC, true); break;
            default: break;
        }
        if (!stopped() && decoder != null) {
            decoder.drain(); // one TCP chunk can contain many NALs, even on a small codec pool
            if (!stopped()) decoder.feed(nal, offset, length, header);
        }
    }

    private void selectCodec(String mime, boolean notify) {
        if (stopped() || mime.equals(currentMime)) return;
        closeDecoder();
        if (stopped()) return;
        // A startup preference is speculative; let the first real SPS/VPS try again.
        // If that fails too, discard input until a later header instead of configuring
        // on every repeated header. A different codec or a new peer can try immediately.
        boolean avc = AVC.equals(mime);
        long failedAt = avc ? avcConfigureFailedAt : hevcConfigureFailedAt;
        if (notify && failedAt != NO_CONFIGURE_FAILURE && nowNanos() - failedAt < CONFIGURE_RETRY_NANOS) return;
        try {
            decoder = openDecoder(mime);
        } catch (Exception e) {
            if (!stopped()) {
                if (notify) {
                    if (avc) avcConfigureFailedAt = nowNanos();
                    else hevcConfigureFailedAt = nowNanos();
                }
                error("configure", e);
            }
            return;
        }
        if (decoder == null) {
            // The Surface adapter only skips opening when its Surface is gone
            // or Stop already won. Don't leave a listener attached to a dead Surface.
            cancel();
            return;
        }
        if (stopped()) return;
        if (avc) avcConfigureFailedAt = NO_CONFIGURE_FAILURE;
        else hevcConfigureFailedAt = NO_CONFIGURE_FAILURE;
        currentMime = mime;
        if (notify) switched(mime);
    }

    /** True only when the current transport may continue after codec recreation. */
    private boolean recoverOrRethrow(RuntimeException failure, AnnexBReader reader,
            String restartMime, long lastRecoverAt, long now) {
        if (stopped() || !isTransientDecoderError(failure)
                || (lastRecoverAt != NO_CONFIGURE_FAILURE && now - lastRecoverAt < CONFIGURE_RETRY_NANOS)) {
            throw failure;
        }
        error("decoder (recovering)", failure);
        reader.reset();
        if (decoder != null && decoder.requiresFreshPeerAfterDecoderError()) {
            // A new per-NAL codec cannot use the old reference chain or an
            // arbitrary tail of this TCP stream. Retire the exact transport
            // before closing the codec, then wait for the next CONNECT.
            retirePeerAfterInputLoss(new PeerDiscontinuity("direct decoder error"));
            closeDecoder();
            return false;
        }
        closeDecoder();
        if (!stopped() && restartMime != null) selectCodec(restartMime, false);
        return true;
    }

    private void closeDecoder() {
        Decoder old = decoder;
        decoder = null;
        currentMime = null;
        if (old == null) return;
        boolean released = false;
        try {
            old.close();
            released = true;
        } finally {
            if (!released) releaseUncertain();
        }
    }
}
