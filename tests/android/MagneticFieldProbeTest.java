package com.vrfusion.tracker;

public final class MagneticFieldProbeTest {
    private static final long MS=1_000_000L;
    private static void check(boolean value){if(!value)throw new AssertionError();}
    private static final class Fixture implements MagneticFieldProbe.Clock,MagneticFieldProbe.Source,MagneticFieldProbe.Timer,MagneticFieldProbe.Scope {
        long now=1000*MS; boolean eligible=true,registerOk=true,scheduleOk=true,unregisterThrows;
        int registrations,retirements,cancels;
        MagneticFieldProbe.Listener listener;
        Runnable task,duringRegister,duringUnregister,duringScope;
        final MagneticFieldProbe probe=new MagneticFieldProbe(this,this,this);
        public long nowNs(){return now;}
        public boolean current(){if(duringScope!=null)duringScope.run();return eligible;}
        public boolean register(MagneticFieldProbe.Listener l){registrations++;listener=l;if(duringRegister!=null)duringRegister.run();return registerOk;}
        public void unregister(MagneticFieldProbe.Listener l){check(l==listener);retirements++;if(duringUnregister!=null)duringUnregister.run();if(unregisterThrows)throw new IllegalStateException();}
        public boolean schedule(Runnable r,long delay){check(delay>0&&delay<=MagneticFieldProbe.DURATION);task=r;return scheduleOk;}
        public void cancel(Runnable r){check(r==task);cancels++;}
        void start(){check(probe.start(this)==MagneticFieldProbe.Start.STARTED);}
        void sample(double magnitude,int accuracy){now+=100*MS;listener.sample(now,accuracy,magnitude,0,0);}
        void measure(){for(int i=0;i<16;i++)sample(i%2==0?30:50,i==7?1:3);}
        void unknown(){check(probe.reading().state==MagneticFieldProbe.State.UNKNOWN);}
    }
    static MagneticFieldProbe.Reading measuredFixture(){Fixture f=new Fixture();f.start();f.measure();return f.probe.takeExportReading();}
    private static void exportLifetime(){
        Fixture live=new Fixture();live.start();check(!live.probe.exportReady()&&live.probe.takeExportReading()==null);
        live.measure();long finished=live.now;check(live.probe.exportReady());
        live.now=finished+MagneticFieldProbe.EXPORT_TTL_NS-1;check(live.probe.exportReady());
        MagneticFieldProbe.Reading taken=live.probe.takeExportReading();check(taken!=null&&taken.spanNs==1500*MS);
        check(!live.probe.exportReady()&&live.probe.takeExportReading()==null&&live.probe.reading().state==MagneticFieldProbe.State.MEASURED);
        Fixture stale=new Fixture();stale.start();stale.measure();stale.now+=MagneticFieldProbe.EXPORT_TTL_NS;
        check(stale.probe.reading().state==MagneticFieldProbe.State.MEASURED&&!stale.probe.exportReady());
        stale.now--;check(stale.probe.takeExportReading()==null);
        Fixture rollback=new Fixture();rollback.start();rollback.measure();rollback.now++;check(rollback.probe.exportReady());rollback.now--;
        check(!rollback.probe.exportReady());rollback.now++;check(rollback.probe.takeExportReading()==null);
        Fixture scope=new Fixture();scope.start();scope.measure();scope.eligible=false;check(!scope.probe.exportReady());scope.eligible=true;
        check(scope.probe.takeExportReading()==null);scope.start();scope.measure();check(scope.probe.exportReady());scope.probe.cancel();check(scope.probe.takeExportReading()==null);
        Fixture slowCleanup=new Fixture();slowCleanup.start();slowCleanup.duringUnregister=()->slowCleanup.now+=MagneticFieldProbe.EXPORT_TTL_NS;
        slowCleanup.measure();check(!slowCleanup.probe.exportReady()&&slowCleanup.probe.takeExportReading()==null);
        Fixture boundary=new Fixture();boundary.start();boundary.measure();long ended=boundary.now;
        boundary.now=ended+MagneticFieldProbe.EXPORT_TTL_NS-1;check(boundary.probe.exportReady());
        boundary.duringScope=()->boundary.now++;check(boundary.probe.takeExportReading()==null);
        boundary.duringScope=null;boundary.now--;check(!boundary.probe.exportReady());
        Fixture reentrant=new Fixture();reentrant.start();reentrant.measure();reentrant.duringScope=reentrant.probe::cancel;
        check(reentrant.probe.takeExportReading()==null);reentrant.duringScope=null;check(!reentrant.probe.exportReady());
    }
    public static void main(String[] args){
        exportLifetime();
        Fixture f=new Fixture();f.start();
        f.listener.sample(f.now-1,3,2000,0,0); // cached before consent
        check(f.probe.reading().state==MagneticFieldProbe.State.COLLECTING);
        check(f.probe.start(f)==MagneticFieldProbe.Start.BUSY);
        f.measure();MagneticFieldProbe.Reading r=f.probe.reading();
        check(r.state==MagneticFieldProbe.State.MEASURED&&r.samples==16&&r.lowestAccuracy==1);
        check(Math.abs(r.mean-40)<1e-10&&r.spread==20&&f.retirements==1&&f.cancels==1&&!f.probe.running());
        MagneticFieldProbe.Listener old=f.listener;Runnable oldTimer=f.task;
        f.eligible=false;f.unknown();f.eligible=true;f.unknown();
        f.start();old.sample(f.now,3,99,0,0);oldTimer.run();check(f.probe.running());
        f.probe.cancel();f.unknown();check(f.retirements==2);

        Fixture bad=new Fixture();bad.start();bad.sample(40,0);bad.unknown();check(bad.retirements==1);
        bad.start();bad.sample(Double.NaN,3);bad.unknown();check(bad.retirements==2);
        bad.start();bad.sample(2001,3);bad.unknown();
        bad.start();bad.sample(40,3);bad.listener.sample(bad.now,3,40,0,0);bad.unknown();
        bad.start();bad.now+=501*MS;bad.listener.sample(bad.now,3,40,0,0);bad.unknown();
        bad.start();bad.sample(40,3);bad.now+=251*MS;bad.listener.sample(bad.now,3,40,0,0);bad.unknown();
        bad.start();bad.now+=400*MS;bad.listener.sample(bad.now-201*MS,3,40,0,0);bad.unknown();
        bad.start();bad.listener.sample(bad.now+1,3,40,0,0);bad.unknown();
        bad.start();bad.sample(40,3);bad.now-=1;bad.unknown();
        bad.start();bad.now+=MagneticFieldProbe.DURATION;bad.unknown();
        bad.start();bad.task.run();bad.unknown();

        Fixture revoked=new Fixture();revoked.start();revoked.eligible=false;revoked.sample(45,3);revoked.unknown();check(revoked.retirements==1);
        revoked.eligible=true;revoked.start();revoked.duringUnregister=revoked.probe::cancel;revoked.measure();revoked.unknown();
        Fixture registration=new Fixture();registration.registerOk=false;
        check(registration.probe.start(registration)==MagneticFieldProbe.Start.UNAVAILABLE&&registration.retirements==1);
        registration.registerOk=true;registration.duringRegister=registration.probe::cancel;
        check(registration.probe.start(registration)==MagneticFieldProbe.Start.INELIGIBLE&&registration.retirements==2);
        Fixture schedule=new Fixture();schedule.scheduleOk=false;
        check(schedule.probe.start(schedule)==MagneticFieldProbe.Start.UNAVAILABLE&&schedule.retirements==1&&schedule.cancels==1);
        Fixture uncertain=new Fixture();uncertain.start();uncertain.unregisterThrows=true;uncertain.measure();uncertain.unknown();
        check(uncertain.probe.start(uncertain)==MagneticFieldProbe.Start.UNAVAILABLE&&uncertain.registrations==1);
        Fixture overflow=new Fixture();overflow.now=Long.MAX_VALUE-1;
        check(overflow.probe.start(overflow)==MagneticFieldProbe.Start.UNAVAILABLE&&overflow.registrations==0);
        System.out.println("MagneticFieldProbeTest PASS");
    }
}
