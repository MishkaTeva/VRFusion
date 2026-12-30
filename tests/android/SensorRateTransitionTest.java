package com.vrfusion.tracker;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** Fake registration APIs and actual pure SensorEpoch contract; no Android runtime. */
public final class SensorRateTransitionTest {
    private static void equal(Object expected, Object actual) {
        if (!expected.equals(actual)) throw new AssertionError("Expected " + expected + ", got " + actual);
    }
    private static final int OLD=0, NEW=1;
    private static final class Fake implements SensorRateTransition.Port {
        final List<String> operations = new ArrayList<>();
        final VideoSession.RecenterRequest.SensorEpoch epoch=new VideoSession.RecenterRequest.SensorEpoch();
        final Object owner=new Object();
        final String calibratedPose="old calibrated pose";
        boolean failFirstUnregister, failAllUnregister, failNew, throwNew, failRestore, throwRestore;
        int unregisters, registered=OLD; long currentTime=100;
        final long priorGeneration;
        Fake(){epoch.start(currentTime);priorGeneration=epoch.capture(currentTime);}
        public void retire(){operations.add("retire");epoch.stop();equal(false,epoch.current(priorGeneration));}
        public void unregister(){operations.add("unregister");equal(false,epoch.current(priorGeneration));unregisters++;
            if(failAllUnregister || failFirstUnregister&&unregisters==1)throw new SecurityException();
            registered=-1;}
        public boolean register(int delay){operations.add("register:"+delay);equal(-1,registered);equal(false,epoch.current(priorGeneration));
            // Fake partial registration even when the vendor returns failure/throws.
            registered=delay;
            if((delay==NEW&&throwNew)||(delay==OLD&&throwRestore))throw new IllegalStateException();
            return !(delay==NEW&&failNew)&&!(delay==OLD&&failRestore);}
        public void publish(){operations.add("publish");currentTime+=100;epoch.start(currentTime);}
        void assertFresh(){equal(VideoSession.RecenterRequest.SensorEpoch.INVALID,epoch.capture(currentTime-1));
            equal(false,epoch.current(priorGeneration));equal(true,epoch.current(epoch.capture(currentTime)));}
        void assertStopped(){equal(VideoSession.RecenterRequest.SensorEpoch.INVALID,epoch.capture(999));equal(false,epoch.current(priorGeneration));}
    }
    private static SensorRateTransition active(){SensorRateTransition rate=new SensorRateTransition();rate.started(OLD);return rate;}
    public static void main(String[] args) {
        Fake f=new Fake();SensorRateTransition rate=new SensorRateTransition();
        equal(SensorRateTransition.Result.INACTIVE,rate.transition(NEW,f));equal(0,f.operations.size());
        rate.started(OLD);equal(SensorRateTransition.Result.UNCHANGED,rate.transition(OLD,f));equal(0,f.operations.size());
        Object owner=f.owner;String pose=f.calibratedPose;
        equal(SensorRateTransition.Result.CHANGED,rate.transition(NEW,f));equal(NEW,rate.activeDelay());equal(NEW,f.registered);
        equal(Arrays.asList("retire","unregister","register:1","publish"),f.operations);f.assertFresh();equal(owner,f.owner);equal(pose,f.calibratedPose);
        equal(SensorRateTransition.Result.UNCHANGED,rate.transition(NEW,f));equal(4,f.operations.size());
        rate.stopped();equal(SensorRateTransition.Result.INACTIVE,rate.transition(OLD,f));
        for(int variant=0;variant<3;variant++){
            f=new Fake();rate=active();f.failNew=variant==0;f.throwNew=variant==1;f.failFirstUnregister=variant==2;
            equal(SensorRateTransition.Result.RESTORED,rate.transition(NEW,f));equal(OLD,rate.activeDelay());equal(OLD,f.registered);f.assertFresh();
            if(variant<2)equal(Arrays.asList("retire","unregister","register:1","unregister","register:0","publish"),f.operations);
            else equal(Arrays.asList("retire","unregister","unregister","register:0","publish"),f.operations);
            int afterRestore=f.operations.size();
            equal(SensorRateTransition.Result.UNCHANGED,rate.transition(NEW,f));
            equal(afterRestore,f.operations.size());
            long restoredGeneration=f.epoch.capture(f.currentTime);
            int unregisters=f.unregisters;
            equal(SensorRateTransition.Result.REFENCED,rate.transition(OLD,f));
            equal(Arrays.asList("retire","publish"),f.operations.subList(afterRestore,f.operations.size()));
            equal(unregisters,f.unregisters);equal(OLD,f.registered);
            equal(false,f.epoch.current(restoredGeneration));f.assertFresh();
            int afterFence=f.operations.size();
            equal(SensorRateTransition.Result.UNCHANGED,rate.transition(OLD,f));
            equal(afterFence,f.operations.size());
            f.failNew=f.throwNew=f.failFirstUnregister=false;
            equal(SensorRateTransition.Result.CHANGED,rate.transition(NEW,f));
            equal(NEW,rate.activeDelay());
        }
        for(int variant=0;variant<3;variant++){
            f=new Fake();rate=active();f.failNew=true;f.failRestore=variant==0;f.throwRestore=variant==1;f.failAllUnregister=variant==2;
            equal(SensorRateTransition.Result.FAILED,rate.transition(NEW,f));equal(-1,rate.activeDelay());f.assertStopped();
            equal(false,f.operations.contains("publish"));equal(2,f.unregisters);
            int prior=f.operations.size();equal(SensorRateTransition.Result.INACTIVE,rate.transition(NEW,f));equal(prior,f.operations.size());
        }
        System.out.println("SENSOR_RATE_TRANSITION_PASS");
    }
}
