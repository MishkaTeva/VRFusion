package com.vrfusion.tracker;

/** Synthetic fake Android Wi-Fi lock: no device, radio, OS setting or network. */
public final class BestEffortWifiLockTest {
    private static void equal(Object expected, Object actual) {
        if (!expected.equals(actual)) throw new AssertionError("Expected " + expected + ", got " + actual);
    }
    private static final class Fake implements BestEffortWifiLock.Lock {
        int configure, queries, acquires, releases, creations;
        boolean held, failConfigure, failQuery, failAcquireBefore, failAcquireAfter, failReleaseBefore, failReleaseAfter, silentRelease;
        Runnable queryHook;
        BestEffortWifiLock create() {return BestEffortWifiLock.create(() -> {creations++; return this;});}
        public void configure() {configure++; if (failConfigure) throw new SecurityException();}
        public boolean isHeld() {queries++; if(queryHook!=null){Runnable hook=queryHook;queryHook=null;hook.run();} if (failQuery) throw new SecurityException(); return held;}
        public void acquire() {acquires++; if (failAcquireBefore) throw new SecurityException(); held=true; if(failAcquireAfter)throw new IllegalStateException();}
        public void release() {releases++; if(failReleaseBefore)throw new SecurityException(); if(!silentRelease)held=false; if(failReleaseAfter)throw new IllegalStateException();}
    }
    public static void main(String[] args) throws Exception {
        BestEffortWifiLock absent=BestEffortWifiLock.create(() -> null);
        equal(BestEffortWifiLock.State.UNAVAILABLE,absent.start());equal(BestEffortWifiLock.State.UNAVAILABLE,absent.stop());
        BestEffortWifiLock denied=BestEffortWifiLock.create(() -> {throw new SecurityException();});
        equal(BestEffortWifiLock.State.UNAVAILABLE,denied.start());equal(BestEffortWifiLock.State.UNAVAILABLE,denied.stop());
        Fake config=new Fake();config.failConfigure=true;BestEffortWifiLock unavailable=config.create();
        equal(BestEffortWifiLock.State.UNAVAILABLE,unavailable.start());unavailable.stop();unavailable.start();unavailable.stop();
        equal(1,config.creations);equal(1,config.configure);equal(0,config.acquires);equal(0,config.releases);
        Fake normal=new Fake();BestEffortWifiLock lock=normal.create();
        BestEffortWifiLock.Snapshot beforeRead=lock.snapshot();
        equal(BestEffortWifiLock.ServicePresence.CURRENT,beforeRead.service);
        equal(BestEffortWifiLock.State.IDLE,beforeRead.lifecycle);
        equal(BestEffortWifiLock.Observation.NOT_HELD,beforeRead.framework);
        equal(0,normal.acquires);equal(0,normal.releases);equal(1,normal.configure);
        equal(true,beforeRead.currentFor(lock));
        equal(BestEffortWifiLock.ServicePresence.ABSENT,BestEffortWifiLock.Snapshot.noService().service);
        equal(BestEffortWifiLock.ServicePresence.UNKNOWN,BestEffortWifiLock.Snapshot.unknown().service);
        equal(BestEffortWifiLock.Observation.UNKNOWN,absent.snapshot().framework);
        equal(BestEffortWifiLock.State.HELD,lock.start());equal(BestEffortWifiLock.State.HELD,lock.start());
        equal(1,normal.acquires);
        equal(false,beforeRead.currentFor(lock));
        BestEffortWifiLock.Snapshot heldRead=lock.snapshot();
        equal(BestEffortWifiLock.State.HELD,heldRead.lifecycle);equal(BestEffortWifiLock.Observation.HELD,heldRead.framework);
        normal.failQuery=true;BestEffortWifiLock.Snapshot failedRead=lock.snapshot();normal.failQuery=false;
        equal(BestEffortWifiLock.State.HELD,failedRead.lifecycle);equal(BestEffortWifiLock.Observation.UNKNOWN,failedRead.framework);
        equal(1,normal.acquires);equal(0,normal.releases);
        // A framework observation can disagree with cached lifecycle; do not rewrite it.
        normal.held=false;BestEffortWifiLock.Snapshot mismatch=lock.snapshot();normal.held=true;
        equal(BestEffortWifiLock.State.HELD,mismatch.lifecycle);equal(BestEffortWifiLock.Observation.NOT_HELD,mismatch.framework);
        equal(1,normal.acquires);equal(0,normal.releases);
        equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(false,heldRead.currentFor(lock));equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(1,normal.releases);
        equal(BestEffortWifiLock.State.HELD,lock.start());equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(2,normal.acquires);equal(2,normal.releases);equal(1,normal.creations);
        // Deterministic stop/start ABA during a diagnostic query, and in-flight
        // lifecycle readback. The diagnostic must not keep old evidence or mutate policy.
        Fake aba=new Fake();final BestEffortWifiLock abaLock=aba.create();abaLock.start();
        BestEffortWifiLock.Snapshot old=abaLock.snapshot();
        aba.queryHook=()->{abaLock.stop();abaLock.start();};
        BestEffortWifiLock.Snapshot crossed=abaLock.snapshot();
        equal(BestEffortWifiLock.ServicePresence.UNKNOWN,crossed.service);equal(false,old.currentFor(abaLock));
        equal(2,aba.acquires);equal(1,aba.releases);
        aba.queryHook=()->equal(BestEffortWifiLock.ServicePresence.UNKNOWN,abaLock.snapshot().service);
        abaLock.stop();equal(2,aba.releases);
        // A diagnostic query blocked in the fake vendor API must not hold the
        // wrapper lifecycle monitor: stop completes before the read is released.
        Fake blocked=new Fake();final BestEffortWifiLock blockedLock=blocked.create();blockedLock.start();
        java.util.concurrent.CountDownLatch entered=new java.util.concurrent.CountDownLatch(1),
                releaseRead=new java.util.concurrent.CountDownLatch(1),stopped=new java.util.concurrent.CountDownLatch(1);
        java.util.concurrent.atomic.AtomicReference<BestEffortWifiLock.Snapshot> delayed=new java.util.concurrent.atomic.AtomicReference<>();
        blocked.queryHook=()->{entered.countDown();try{releaseRead.await();}catch(InterruptedException e){Thread.currentThread().interrupt();}};
        Thread readThread=new Thread(()->delayed.set(blockedLock.snapshot())),stopThread=new Thread(()->{try{blockedLock.stop();}finally{stopped.countDown();}});
        readThread.start();boolean didEnter=entered.await(5,java.util.concurrent.TimeUnit.SECONDS);
        stopThread.start();boolean stoppedBeforeRead=stopped.await(5,java.util.concurrent.TimeUnit.SECONDS);
        releaseRead.countDown();readThread.join(5000);stopThread.join(5000);
        equal(true,didEnter);equal(true,stoppedBeforeRead);equal(false,readThread.isAlive());equal(false,stopThread.isAlive());
        equal(BestEffortWifiLock.ServicePresence.UNKNOWN,delayed.get().service);equal(1,blocked.acquires);equal(1,blocked.releases);
        Fake before=new Fake();before.failAcquireBefore=true;lock=before.create();
        equal(BestEffortWifiLock.State.UNCERTAIN,lock.start());equal(BestEffortWifiLock.State.UNCERTAIN,lock.start());equal(1,before.acquires);
        equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(0,before.releases);
        Fake after=new Fake();after.failAcquireAfter=true;lock=after.create();
        equal(BestEffortWifiLock.State.UNCERTAIN,lock.start());equal(true,after.held);equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(false,after.held);equal(1,after.releases);
        Fake query=new Fake();query.failQuery=true;lock=query.create();
        equal(BestEffortWifiLock.State.UNCERTAIN,lock.start());equal(0,query.acquires);equal(BestEffortWifiLock.State.UNCERTAIN,lock.stop());equal(1,query.releases);
        query.failQuery=false;equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(1,query.releases);
        Fake silent=new Fake();lock=silent.create();lock.start();silent.silentRelease=true;
        equal(BestEffortWifiLock.State.UNCERTAIN,lock.stop());equal(true,silent.held);
        silent.silentRelease=false;equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(2,silent.releases);equal(false,silent.held);
        Fake partial=new Fake();lock=partial.create();lock.start();partial.failQuery=true;partial.failReleaseBefore=true;
        equal(BestEffortWifiLock.State.UNCERTAIN,lock.stop());equal(true,partial.held);equal(1,partial.releases);
        // No new handle or automatic acquire while the original is uncertain.
        partial.failQuery=false;equal(BestEffortWifiLock.State.HELD,lock.start());equal(1,partial.acquires);
        equal(BestEffortWifiLock.State.UNCERTAIN,lock.stop());partial.failReleaseBefore=false;
        equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(false,partial.held);equal(1,partial.creations);
        Fake released=new Fake();released.failReleaseAfter=true;lock=released.create();lock.start();
        equal(BestEffortWifiLock.State.UNCERTAIN,lock.stop());equal(false,released.held);
        equal(BestEffortWifiLock.State.IDLE,lock.stop());equal(1,released.releases);
        // Existing framework lock state is adopted without a duplicate acquire.
        Fake held=new Fake();held.held=true;lock=held.create();equal(BestEffortWifiLock.State.HELD,lock.start());equal(0,held.acquires);lock.stop();equal(1,held.releases);
        // The same retirement path is used by the service's CPU wake lock.
        Fake wake=new Fake();wake.held=true;wake.failQuery=true;
        equal(false,BestEffortLockRelease.releaseAndVerify(wake));equal(1,wake.releases);equal(false,wake.held);
        wake.failQuery=false;equal(true,BestEffortLockRelease.releaseAndVerify(wake));equal(1,wake.releases);
        wake.held=true;wake.failQuery=true;wake.failReleaseBefore=true;
        equal(false,BestEffortLockRelease.releaseAndVerify(wake));equal(true,wake.held);equal(2,wake.releases);
        System.out.println("BEST_EFFORT_WIFI_LOCK_PASS");
    }
}
