package com.vrfusion.tracker;

import java.util.concurrent.CountDownLatch;
import java.util.function.LongSupplier;

/** Process-owned reaper. Neither worker nor reaper retains a window or Activity. */
final class CodecDoctorDiagnosticFlight {
    static final long MAX_AGE_MS=15_000;
    interface Launcher { void launch(Runnable task); }
    private final VideoSession.Gate gate;
    private final LongSupplier clock;
    private final Launcher launcher;
    private volatile Ticket active;

    static final class Ticket {
        final VideoSession.Gate.DiagnosticLease lease;
        final long startedAt;
        private final CountDownLatch attempted=new CountDownLatch(1);
        private volatile boolean cancelled;
        private volatile VideoSession.Gate.DiagnosticRelease release;
        private final CodecDoctorDiagnosticFlight flight;
        private long deliveryHighWater;
        private boolean deliveryRetired,completionTaken;
        private Ticket(CodecDoctorDiagnosticFlight flight,VideoSession.Gate.DiagnosticLease lease,long startedAt) {
            this.flight=flight;this.lease=lease;this.startedAt=startedAt;deliveryHighWater=startedAt;
        }
        boolean cancelled() { return cancelled || lease.cancelled(); }
        VideoSession.Gate.DiagnosticRelease release() { return release; }
        boolean fresh(long now) { return startedAt>=0 && now>=startedAt && now-startedAt<MAX_AGE_MS; }
        // Main-looper publication clock only. The reaper's independently
        // sampled clock must not race this high-water observation.
        synchronized boolean deliverable(long now) {
            if(deliveryRetired)return false;
            if(now<deliveryHighWater||!fresh(now)||cancelled()){
                deliveryRetired=true;return false;
            }
            deliveryHighWater=now;
            if(release!=VideoSession.Gate.DiagnosticRelease.RETIRED)return false;
            if(!flight.gate.diagnosticCompletionCurrent(lease)){deliveryRetired=true;return false;}
            return true;
        }
        synchronized Completion takeCompletion(long now) {
            if(completionTaken||!deliverable(now))return null;
            completionTaken=true;
            return new Completion(this);
        }
    }

    /** Exact, one-shot receipt of a terminated worker with confirmed cleanup.
     * It names the local run only, not a stream/cache key or any performance tier. */
    static final class Completion {
        private final Ticket ticket;
        private Completion(Ticket ticket){this.ticket=ticket;}
        boolean current(Ticket expected,long now){return expected==ticket&&ticket.deliverable(now);}
        boolean covers(VideoSession.Gate.DiagnosticLease lease,long now){
            return lease!=null&&ticket.lease==lease&&ticket.deliverable(now);
        }
    }

    CodecDoctorDiagnosticFlight(VideoSession.Gate gate,LongSupplier clock) {
        this(gate,clock,task -> {
            Thread reaper=new Thread(task,"VRFusion-CodecDiagnosticReaper");
            reaper.setDaemon(true);reaper.start();
        });
    }
    CodecDoctorDiagnosticFlight(VideoSession.Gate gate,LongSupplier clock,Launcher launcher) {
        this.gate=gate;this.clock=clock;this.launcher=launcher;
    }
    boolean busy() { return active!=null; }

    // Called on main looper. Start the independent reaper FIRST. An inability
    // to schedule it cannot leave a native worker without a retirement owner.
    synchronized Ticket begin(VideoSession.Requests requests,
            VideoSession.Requests.LocalStopReceipt receipt,VideoSession.Gate.DiagnosticWork work) {
        long now=clock.getAsLong();
        if (active!=null || now<0 || work==null) return null;
        VideoSession.Gate.DiagnosticLease lease=gate.tryReserveDiagnostic(requests,receipt);
        if (lease==null) return null;
        final Ticket ticket;
        try { ticket=new Ticket(this,lease,now); }
        catch (RuntimeException | Error unavailable) { gate.cancelDiagnostic(lease);return null; }
        active=ticket;
        try {
            launcher.launch(() -> reap(ticket));
        } catch (RuntimeException | Error unavailable) {
            cancel(ticket);active=null;ticket.attempted.countDown();return null;
        }
        try {
            if (!gate.startDiagnostic(lease,work)) { cancel(ticket);return null; }
            return ticket;
        } finally { ticket.attempted.countDown(); }
    }

    void cancelCurrent() { cancel(active); }
    void cancel(Ticket ticket) {
        if (ticket==null) return;
        ticket.cancelled=true;
        gate.cancelDiagnostic(ticket.lease);
    }

    private void reap(Ticket ticket) {
        // Interrupt requests cancellation but never abandons physical ownership.
        for (;;) {
            try { ticket.attempted.await();break; }
            catch (InterruptedException stopped) { cancel(ticket); }
        }
        long previous=ticket.startedAt;
        for (;;) {
            long now=clock.getAsLong();
            if (!ticket.fresh(now) || now<previous) cancel(ticket);
            previous=now;
            Thread.State state=ticket.lease.workerState();
            // No worker launched: Gate has retired the reservation itself.
            if (state==null || state==Thread.State.NEW || state==Thread.State.TERMINATED) break;
            try { ticket.lease.awaitWorkerTermination(200); }
            catch (InterruptedException stopped) { cancel(ticket); }
        }
        VideoSession.Gate.DiagnosticRelease outcome=gate.reapDiagnostic(ticket.lease);
        // PENDING is not release evidence: retain flight and ownership rather
        // than permit a second diagnostic. This state should be unreachable.
        if (outcome==VideoSession.Gate.DiagnosticRelease.PENDING) return;
        synchronized (this) {
            ticket.release=outcome;
            if (active==ticket) active=null;
        }
    }
}
