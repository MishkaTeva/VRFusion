package com.vrfusion.tracker;
public final class DecoderActivityTest {
    private static void check(boolean yes){if(!yes)throw new AssertionError();}
    public static void main(String[] args) {
        DecoderActivity.Window w=new DecoderActivity.Window(100,1,false);
        w.input(1000);w.timeout(1001);w.tooLarge(1002);
        w.outputs(1003,5,2,true,2);
        w.publish(2999);check(w.current()==null);
        w.publish(3000);DecoderActivity.Sample a=w.current();
        check(w.currentForPeer(2)==null&&w.currentForPeer(0)==null&&w.currentForPeer(1)==a);
        check(a!=null&&a.queued==1&&a.ready==5&&a.coalesced==2&&a.submitted==1&&a.stalePtsDropped==2);
        check(a.field(3100,true).equals(";DEC_ACTIVITY_V1=100,1,100,2000,1,0,1,1,1,5,2,1;DEC_STALE_PTS_V1=100,1,2"));
        check(a.field(2999,true).isEmpty()&&a.field(7000,true).isEmpty());
        w.invalidate();check(w.current()==null);
        w.outputs(4000,1,0,true,0);w.publish(6000);check(w.current().seq==2);
        check(w.current().stalePtsDropped==0&&w.current().field(6000,false).endsWith(";DEC_STALE_PTS_V1=100,2,0"));
        w.outputs(6100,2,0,false,2);w.publish(8100);check(w.current().stalePtsDropped==2&&w.current().submitted==0);
        w.outputs(8200,2,1,true,1);w.publish(10200);check(w.current()==null); // impossible disjoint counts
        w.invalidate();w.input(7000);w.publish(6999);check(w.current()==null);
        DecoderActivity.Window next=new DecoderActivity.Window(101,2,true);
        next.input(8000);next.outputs(8001,2,1,true,0);next.publish(10000);
        check(next.current().generation==101&&next.current().seq==1&&next.current().completeAu);
        check(next.current().field(10000,false).startsWith(";DEC_ACTIVITY_V1=101,1,0,2000,0,1,"));
        DecoderActivity.Window payload=new DecoderActivity.Window(110,4,true);
        payload.input(1000,125000);payload.timeout(1001);payload.tooLarge(1002);payload.input(1800,250000);payload.publish(3000);
        check(payload.current().queued==2&&payload.current().inputBytes==375000);
        check(payload.current().field(3000,false).endsWith(";DEC_INPUT_BYTES_V1=110,1,375000"));
        payload.input(3100,500);payload.input(3200);payload.publish(5100); // incomplete evidence
        check(payload.current().queued==2&&payload.current().inputBytes==-1&&!payload.current().field(5100,false).contains("DEC_INPUT_BYTES"));
        payload.input(5200,DecoderActivity.MAX_INPUT_BYTES+1);payload.input(5300,500);payload.publish(7200);
        check(payload.current().inputBytes==-1);
        payload.input(7300,1000);payload.invalidate();payload.input(7400,3000);payload.publish(9400);
        check(payload.current().inputBytes==3000&&payload.current().seq==4);
        payload.input(9500,2000);payload.input(9400,1000);payload.publish(11400);
        check(payload.current().inputBytes==1000&&payload.current().seq==5);
        // A resumed input starts a new interval rather than being discarded with
        // the old pending counters. Exact 10s still belongs to the old interval.
        DecoderActivity.Window resumed=new DecoderActivity.Window(102,3,true);
        resumed.input(1000);resumed.input(12000);
        resumed.outputs(13000,1,0,true,0);resumed.publish(14000);
        check(resumed.current()!=null&&resumed.current().interval==2000&&resumed.current().queued==1&&resumed.current().submitted==1);
        check(resumed.current().seq==1);
        resumed.input(15000);resumed.timeout(25000);resumed.publish(25000);
        check(resumed.current().interval==10000&&resumed.current().queued==1&&resumed.current().timeouts==1&&resumed.current().seq==2);
        // Old current is cleared before a fresh event on clock rollback, even when
        // no unfinished window exists; its sequence cannot restart.
        resumed.tooLarge(20000);check(resumed.current()==null);
        resumed.outputs(21000,1,0,true,0);resumed.publish(22000);
        check(resumed.current().seq==3&&resumed.current().interval==2000&&resumed.current().tooLarge==1&&resumed.current().queued==0);
        resumed.timeout(23000);resumed.outputs(34001,1,0,true,0);
        check(resumed.current()==null);
        resumed.publish(36001);
        check(resumed.current().seq==4&&resumed.current().timeouts==0&&resumed.current().submitted==1);
        // Rollback with an unfinished interval, and invalid negative uptime.
        resumed.input(37000);resumed.input(36500);resumed.publish(38500);
        check(resumed.current().seq==5&&resumed.current().queued==1&&resumed.current().interval==2000);
        resumed.input(-1);check(resumed.current()==null);
        resumed.input(40000);resumed.publish(42000);
        check(resumed.current().seq==6&&resumed.current().queued==1);
        DecoderActivity.Window invalid=new DecoderActivity.Window(1,0,false);
        invalid.input(1000);invalid.publish(3000);check(invalid.current()==null);
        // Gate classification precedence (first failing gate wins; no multi-gate masking).
        check(DecoderActivity.classifyBindGate(false,false,false,false,false)==DecoderActivity.GateReason.SERVICE_STOPPED);
        check(DecoderActivity.classifyBindGate(true,false,false,false,false)==DecoderActivity.GateReason.NO_SELECTED_PC);
        check(DecoderActivity.classifyBindGate(true,true,false,false,false)==DecoderActivity.GateReason.SOURCE_MISSING);
        check(DecoderActivity.classifyBindGate(true,true,true,false,false)==DecoderActivity.GateReason.ROUTE_CLASS_MISMATCH);
        check(DecoderActivity.classifyBindGate(true,true,true,true,false)==DecoderActivity.GateReason.EPOCH_UNBOUND);
        check(DecoderActivity.classifyBindGate(true,true,true,true,true)==DecoderActivity.GateReason.BOUND_OK);
        check(DecoderActivity.classifyWorkerGate(true,false,false,false,false,false,false)==DecoderActivity.GateReason.WORKER_STOPPED);
        check(DecoderActivity.classifyWorkerGate(false,false,false,false,false,false,false)==DecoderActivity.GateReason.NO_STATS_PEER);
        check(DecoderActivity.classifyWorkerGate(false,true,false,false,false,false,false)==DecoderActivity.GateReason.PEER_CHANGED);
        check(DecoderActivity.classifyWorkerGate(false,true,true,false,false,false,false)==DecoderActivity.GateReason.PEER_INVALID);
        check(DecoderActivity.classifyWorkerGate(false,true,true,true,false,false,false)==DecoderActivity.GateReason.NO_WINDOW);
        check(DecoderActivity.classifyWorkerGate(false,true,true,true,true,false,false)==DecoderActivity.GateReason.NO_SAMPLE_YET);
        check(DecoderActivity.classifyWorkerGate(false,true,true,true,true,true,false)==DecoderActivity.GateReason.SAMPLE_EXPIRED);
        check(DecoderActivity.classifyWorkerGate(false,true,true,true,true,true,true)==DecoderActivity.GateReason.PUBLISHED_OK);
        // Bounded once-per-reason deduplication (no alternating-reason spam).
        DecoderActivity.GateLog gate=new DecoderActivity.GateLog();
        check(!gate.shouldLog(null));
        check(!gate.shouldLog(DecoderActivity.GateReason.NONE));
        check(gate.shouldLog(DecoderActivity.GateReason.NO_STATS_PEER));
        check(!gate.shouldLog(DecoderActivity.GateReason.NO_STATS_PEER));
        check(gate.shouldLog(DecoderActivity.GateReason.PUBLISHED_OK));
        check(!gate.shouldLog(DecoderActivity.GateReason.PUBLISHED_OK));
        for (int i=0;i<100;i++) {
            check(!gate.shouldLog(DecoderActivity.GateReason.NO_STATS_PEER));
            check(!gate.shouldLog(DecoderActivity.GateReason.PUBLISHED_OK));
        }
        // Alternating bind mismatch vs BOUND_OK is bounded to at most 1 log per reason.
        DecoderActivity.GateLog bindGate=new DecoderActivity.GateLog();
        int logged=0;
        for (int i=0;i<100;i++) {
            if (bindGate.shouldLog(DecoderActivity.GateReason.BOUND_OK)) logged++;
            if (bindGate.shouldLog(DecoderActivity.GateReason.ROUTE_CLASS_MISMATCH)) logged++;
        }
        check(logged==2);
        // Concurrent racing threads log a given reason at most once.
        final DecoderActivity.GateLog raceGate=new DecoderActivity.GateLog();
        final java.util.concurrent.atomic.AtomicInteger wins=new java.util.concurrent.atomic.AtomicInteger();
        final java.util.concurrent.CountDownLatch start=new java.util.concurrent.CountDownLatch(1);
        Thread[] racers=new Thread[8];
        for (int i=0;i<racers.length;i++) {
            racers[i]=new Thread(()->{
                try { start.await(); } catch (InterruptedException ignored) { return; }
                if (raceGate.shouldLog(DecoderActivity.GateReason.ROUTE_CLASS_MISMATCH)) wins.incrementAndGet();
            });
            racers[i].start();
        }
        start.countDown();
        for (Thread t:racers) {
            try { t.join(2000L); } catch (InterruptedException e) { throw new AssertionError(e); }
            check(!t.isAlive());
        }
        check(wins.get()==1);
    }
}
