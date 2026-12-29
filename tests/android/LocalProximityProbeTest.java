package com.vrfusion.tracker;

/** Production session logic with independently controlled sensor/clock/timer seams. */
public final class LocalProximityProbeTest {
    private static void check(boolean value,String detail) {
        if (!value) throw new AssertionError(detail);
    }

    private static final class Fixture implements LocalProximityProbe.Clock,LocalProximityProbe.Source,
            LocalProximityProbe.Scope,LocalProximityProbe.Timer {
        final LocalProximityProbe probe=new LocalProximityProbe(this,this,this);
        long now=10_000_000_000L,delay;
        boolean allowed=true,registerOk=true,timerOk=true,registerThrows,timerThrows,unregisterThrows;
        boolean cancelInRegister, revokeInRegister, sampleInRegister, startInCleanup;
        int registers,unregisters,schedules,cancels;
        LocalProximityProbe.Listener listener;
        Runnable timeout;
        @Override public long nowNs(){return now;}
        @Override public boolean current(){return allowed;}
        @Override public boolean register(LocalProximityProbe.Listener target){
            ++registers;listener=target;
            if(sampleInRegister){
                listener.sample(now,1.0,5.0);
                state(LocalProximityProbe.State.UNKNOWN,-1L);
            }
            if(cancelInRegister)probe.cancel();
            if(revokeInRegister)allowed=false;
            if(registerThrows)throw new IllegalStateException();
            return registerOk;
        }
        @Override public void unregister(LocalProximityProbe.Listener target){
            check(target==listener,"exact retiring listener");
            ++unregisters;
            if(startInCleanup)check(start()==LocalProximityProbe.Start.BUSY,"cleanup fences reentry");
            target.sample(now,5.0,5.0); // reentrant callback must not become evidence
            if(unregisterThrows)throw new IllegalStateException();
            listener=null;
        }
        @Override public boolean schedule(Runnable task,long waitNs){
            ++schedules;timeout=task;delay=waitNs;
            if(timerThrows)throw new IllegalStateException();
            return timerOk;
        }
        @Override public void cancel(Runnable task){
            check(timeout==task,"exact timer");
            ++cancels;timeout=null;
        }
        LocalProximityProbe.Start start(){return probe.start(this);}
        void sample(long stamp,double distance,double maximum){listener.sample(stamp,distance,maximum);}
        void sample(double distance,double maximum){sample(++now,distance,maximum);}
        void state(LocalProximityProbe.State expected,long age){
            LocalProximityProbe.Reading reading=probe.reading();
            check(reading.state==expected && reading.ageNs==age,"state/age "+expected+" "+age
                    +" got "+reading.state+" "+reading.ageNs);
        }
        void unknown(){state(LocalProximityProbe.State.UNKNOWN,-1L);}
        void stopped(){unknown();check(!probe.running(),"retired");}
    }

    private static void evidence(){
        Fixture f=new Fixture();
        f.allowed=false;
        check(f.start()==LocalProximityProbe.Start.INELIGIBLE && f.registers==0,"explicit scope");
        f.allowed=true;
        check(f.start()==LocalProximityProbe.Start.STARTED,"explicit start");
        check(f.delay==LocalProximityProbe.MAX_DURATION_NS,"bounded timer");
        check(f.start()==LocalProximityProbe.Start.BUSY && f.registers==1,"one listener");
        f.unknown(); // missing initial event is not FAR
        long stamp=f.now;
        f.sample(stamp,0.0,5.0);f.state(LocalProximityProbe.State.NEAR,0L);
        f.now=stamp+LocalProximityProbe.FRESH_NS-1;
        f.sample(stamp,0.0,5.0); // duplicate must not refresh age
        f.state(LocalProximityProbe.State.NEAR,LocalProximityProbe.FRESH_NS-1);
        ++f.now;f.unknown();
        f.sample(stamp,0.0,5.0);f.unknown();
        f.sample(5.0,5.0);f.state(LocalProximityProbe.State.FAR,0L);
        f.sample(4.99,5.0);f.state(LocalProximityProbe.State.NEAR,0L);
        f.probe.cancel();f.stopped();
        check(f.unregisters==1 && f.cancels==1,"clean retirement");
    }

    private static void malformed(){
        Fixture f=new Fixture();
        check(f.start()==LocalProximityProbe.Start.STARTED,"start");
        f.sample(1.0,5.0);f.state(LocalProximityProbe.State.NEAR,0L);
        for(double[] bad:new double[][]{{-1.0,5.0},{5.1,5.0},{Double.NaN,5.0},
                {Double.POSITIVE_INFINITY,5.0},{0.0,Double.NaN},{0.0,Double.POSITIVE_INFINITY},
                {0.0,0.0},{0.0,-1.0}}){
            f.sample(bad[0],bad[1]);f.unknown();
            f.sample(1.0,5.0);f.state(LocalProximityProbe.State.NEAR,0L);
        }
        long accepted=f.now;
        f.sample(accepted,5.0,5.0);f.unknown(); // conflicting duplicate
        f.sample(accepted,1.0,5.0);f.unknown(); // cannot restore revoked same frame
        f.sample(1.0,5.0);f.state(LocalProximityProbe.State.NEAR,0L);
        accepted=f.now;
        f.sample(accepted-1,5.0,5.0);f.unknown();
        f.sample(accepted,1.0,5.0);f.unknown(); // regressed watermark unchanged
        f.sample(0L,5.0,5.0);f.unknown();
        f.sample(f.now+1,5.0,5.0);f.unknown(); // future receipt
        f.sample(5.0,5.0);f.state(LocalProximityProbe.State.FAR,0L);
        f.sample(1.0,6.0);f.stopped(); // changed metadata cannot mix sources
        check(f.unregisters==1,"changed source retired");
        check(f.start()==LocalProximityProbe.Start.STARTED,"new explicit read");
        f.sample(f.now-1,1.0,5.0);f.unknown(); // cached before consent
        f.now+=LocalProximityProbe.FRESH_NS;
        f.sample(f.now-LocalProximityProbe.FRESH_NS,5.0,5.0);f.unknown(); // stale at receipt
        f.probe.cancel();f.stopped();
    }

    private static void deadlinesAndScope(){
        Fixture f=new Fixture();
        check(f.start()==LocalProximityProbe.Start.STARTED,"start");
        long start=f.now;
        f.now=start+LocalProximityProbe.MAX_DURATION_NS-1;
        f.sample(f.now,5.0,5.0);f.state(LocalProximityProbe.State.FAR,0L);
        ++f.now;f.stopped(); // exact deadline enforced even without timer callback
        check(f.unregisters==1 && f.cancels==1,"deadline retires");
        check(f.start()==LocalProximityProbe.Start.STARTED,"new start");
        f.timeout.run();f.stopped(); // early timer also retires, never extends
        check(f.start()==LocalProximityProbe.Start.STARTED,"new start");
        LocalProximityProbe.Listener old=f.listener;
        Runnable oldTimer=f.timeout;
        f.allowed=false;f.sample(1.0,5.0);f.stopped(); // scope loss in callback
        f.allowed=true;check(f.start()==LocalProximityProbe.Start.STARTED,"new authorized scope");
        f.sample(5.0,5.0);f.state(LocalProximityProbe.State.FAR,0L);
        old.sample(f.now,1.0,5.0);oldTimer.run();
        f.state(LocalProximityProbe.State.FAR,0L);
        f.allowed=false;f.stopped(); // scope loss without sensor event
        check(f.unregisters==4,"each generation retired once");
        f.allowed=true;check(f.start()==LocalProximityProbe.Start.STARTED,"new read");
        f.sample(1.0,5.0);--f.now;f.stopped(); // clock rollback retires
        f.now=0;check(f.start()==LocalProximityProbe.Start.UNAVAILABLE,"zero clock");
        f.now=Long.MAX_VALUE-LocalProximityProbe.MAX_DURATION_NS+1;
        check(f.start()==LocalProximityProbe.Start.UNAVAILABLE,"overflow");
        f.now=Long.MAX_VALUE-LocalProximityProbe.MAX_DURATION_NS;
        check(f.start()==LocalProximityProbe.Start.STARTED,"max exact deadline");
        f.now=Long.MAX_VALUE;f.stopped();
    }

    private static void failuresAndReentry(){
        Fixture f=new Fixture();
        f.registerOk=false;
        check(f.start()==LocalProximityProbe.Start.UNAVAILABLE && f.unregisters==1,"partial register false");
        f.stopped();
        f.registerOk=true;f.registerThrows=true;
        check(f.start()==LocalProximityProbe.Start.UNAVAILABLE && f.unregisters==2,"register exception");
        f.registerThrows=false;f.timerOk=false;
        check(f.start()==LocalProximityProbe.Start.UNAVAILABLE && f.unregisters==3 && f.cancels==1,"timer false");
        f.timerOk=true;f.timerThrows=true;
        check(f.start()==LocalProximityProbe.Start.UNAVAILABLE && f.unregisters==4 && f.cancels==2,"timer exception");
        f.timerThrows=false;f.cancelInRegister=true;
        check(f.start()==LocalProximityProbe.Start.INELIGIBLE && f.unregisters==5,"cancel during registration");
        f.cancelInRegister=false;f.revokeInRegister=true;
        check(f.start()==LocalProximityProbe.Start.INELIGIBLE && f.unregisters==6,"scope lost during registration");
        f.revokeInRegister=false;f.allowed=true;f.sampleInRegister=true;
        check(f.start()==LocalProximityProbe.Start.STARTED,"synchronous initial event only after successful register");
        f.state(LocalProximityProbe.State.NEAR,0L);
        f.startInCleanup=true;f.unregisterThrows=true;
        f.probe.cancel();f.stopped();
        check(f.start()==LocalProximityProbe.Start.UNAVAILABLE && f.registers==7,"source quarantined");
        LocalProximityProbe.ProcessGate gate=new LocalProximityProbe.ProcessGate();
        Object first=new Object(),second=new Object();
        check(gate.acquire(first) && !gate.acquire(second),"process single owner");
        gate.release(second,true);
        check(!gate.acquire(second),"foreign release ignored");
        gate.release(first,true);
        check(gate.acquire(second),"confirmed retirement allows new owner");
        gate.release(second,false);
        check(!gate.acquire(first),"uncertain retirement quarantines process");
    }

    public static void main(String[] args){
        evidence();malformed();deadlinesAndScope();failuresAndReentry();
        System.out.println("LOCAL_PROXIMITY_PROBE_PASS");
    }
}
