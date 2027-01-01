package com.vrfusion.tracker;

/** Local, bounded observation of calibrated magnetic-field magnitude. No
 * heading, location, bias estimate, calibration or tracking output. All
 * seams run on the main looper; a result is historical, not a live compass. */
final class MagneticFieldProbe {
    static final long DURATION=3_000_000_000L, MIN_SPAN=1_500_000_000L;
    static final long MAX_AGE=200_000_000L, MAX_GAP=250_000_000L, FIRST_DELAY=500_000_000L;
    static final int MIN_SAMPLES=16, MAX_SAMPLES=512;
    static final long EXPORT_TTL_NS=10_000_000_000L;
    enum Start { STARTED, BUSY, INELIGIBLE, UNAVAILABLE }
    enum State { COLLECTING, MEASURED, UNKNOWN }
    interface Clock { long nowNs(); }
    interface Scope { boolean current(); }
    interface Listener { void sample(long stamp,int accuracy,double x,double y,double z); }
    interface Source { boolean register(Listener listener); void unregister(Listener listener); }
    interface Timer { boolean schedule(Runnable task,long delayNs); void cancel(Runnable task); }
    static final class Reading {
        final State state;
        final double mean,spread;
        final int samples,lowestAccuracy;
        final long spanNs;
        private Reading(State state,double mean,double spread,int samples,int lowestAccuracy,long spanNs) {
            this.state=state;this.mean=mean;this.spread=spread;this.samples=samples;this.lowestAccuracy=lowestAccuracy;this.spanNs=spanNs;
        }
    }
    private static final Reading UNKNOWN=new Reading(State.UNKNOWN,0,0,0,0,0);
    private static final Reading COLLECTING=new Reading(State.COLLECTING,0,0,0,0,0);
    private final Clock clock; private final Source source; private final Timer timer;
    private Session active,starting,receipt;
    private boolean cleaning,broken;

    private final class Session {
        final Scope scope; final long start,deadline;
        final Listener listener; final Runnable timeout;
        long clockFloor,first,last,exportFinished,exportHigh;
        boolean exportSpent;
        double mean,min=Double.POSITIVE_INFINITY,max;
        int samples,accuracy=3;
        boolean registrationAttempted,timerAttempted,armed,retired,cleaned;
        Reading result=UNKNOWN;
        Session(Scope scope,long now) {
            this.scope=scope;start=clockFloor=now;deadline=now+DURATION;
            listener=(stamp,quality,x,y,z)->onSample(this,stamp,quality,x,y,z);
            timeout=()->{ if(owns(this)) finish(this,UNKNOWN); };
        }
    }
    MagneticFieldProbe(Clock clock,Source source,Timer timer) {this.clock=clock;this.source=source;this.timer=timer;}
    private long now() {try{return clock.nowNs();}catch(RuntimeException unavailable){return -1;}}
    private static boolean eligible(Scope scope) {try{return scope!=null&&scope.current();}catch(RuntimeException unavailable){return false;}}
    private boolean owns(Session s){return active==s&&!s.retired;}
    private boolean current(Session s) {
        if(!owns(s))return false;
        if(!eligible(s.scope)||!owns(s)){retire(s,false);return false;}
        return true;
    }
    private boolean clockCurrent(Session s,long t){
        if(t<s.start||t<s.clockFloor||t>=s.deadline)return false;
        s.clockFloor=t;return true;
    }
    boolean running(){return active!=null;}

    Start start(Scope scope) {
        if(active!=null||starting!=null||cleaning)return Start.BUSY;
        receipt=null;
        if(broken||clock==null||source==null||timer==null)return Start.UNAVAILABLE;
        if(scope==null)return Start.INELIGIBLE;
        long t=now();if(t<=0||t>Long.MAX_VALUE-DURATION)return Start.UNAVAILABLE;
        Session s=new Session(scope,t);active=starting=s;
        try {
            if(!current(s))return Start.INELIGIBLE;
            s.registrationAttempted=true;
            if(!source.register(s.listener)){retire(s,false);return Start.UNAVAILABLE;}
            if(!current(s))return Start.INELIGIBLE;
            long checked=now();if(!clockCurrent(s,checked)){retire(s,false);return Start.UNAVAILABLE;}
            s.armed=true;s.timerAttempted=true;
            if(!timer.schedule(s.timeout,s.deadline-checked)){retire(s,false);return Start.UNAVAILABLE;}
            return current(s)?Start.STARTED:Start.INELIGIBLE;
        } catch(RuntimeException unavailable){retire(s,false);return Start.UNAVAILABLE;}
        finally {starting=null;if(!owns(s))cleanup(s);}
    }
    void cancel(){receipt=null;Session s=active;if(s!=null)retire(s,false);}
    Reading reading(){
        if(starting!=null||cleaning)return UNKNOWN;
        Session s=active;
        if(s!=null&&starting==null&&current(s)){
            if(clockCurrent(s,now()))return COLLECTING;
            finish(s,UNKNOWN);
        }
        s=receipt;
        if(s==null||cleaning)return UNKNOWN;
        if(!eligible(s.scope)||receipt!=s){if(receipt==s)receipt=null;return UNKNOWN;}
        return s.result;
    }
    /** Export authority uses the actual accepted observation time, never a UI refresh. */
    private Reading freshExport(boolean consume){
        Session s=receipt;
        if(starting!=null||cleaning||s==null||s.exportSpent||s.result.state!=State.MEASURED)return null;
        if(!eligible(s.scope)||receipt!=s){s.exportSpent=true;return null;}
        long t=now();
        if(receipt!=s||s.exportSpent||t<s.exportHigh||t<s.exportFinished||t-s.exportFinished>=EXPORT_TTL_NS){s.exportSpent=true;return null;}
        s.exportHigh=t;
        if(consume)s.exportSpent=true;
        return s.result;
    }
    boolean exportReady(){return freshExport(false)!=null;}
    Reading takeExportReading(){return freshExport(true);}
    private void onSample(Session s,long stamp,int quality,double x,double y,double z){
        if(!owns(s)||!s.armed)return;
        long t=now();if(!current(s))return;
        if(!clockCurrent(s,t)){finish(s,UNKNOWN);return;}
        // A pre-consent cached value cannot start a measurement.
        if(stamp>0&&stamp<s.start)return;
        if(stamp<=0||stamp>t||t-stamp>MAX_AGE||stamp<=s.last||
                (s.samples==0?stamp-s.start>FIRST_DELAY:stamp-s.last>MAX_GAP)||
                quality<1||quality>3||!Double.isFinite(x)||!Double.isFinite(y)||!Double.isFinite(z)){
            finish(s,UNKNOWN);return;
        }
        double norm=Math.hypot(Math.hypot(x,y),z);
        // Wide numeric guard, NOT a geomagnetic location or interference test.
        if(!Double.isFinite(norm)||norm<=0||norm>2000||s.samples>=MAX_SAMPLES){finish(s,UNKNOWN);return;}
        if(s.samples==0)s.first=stamp;
        s.last=stamp;s.samples++;s.mean+=(norm-s.mean)/s.samples;
        s.min=Math.min(s.min,norm);s.max=Math.max(s.max,norm);s.accuracy=Math.min(s.accuracy,quality);
        if(s.samples>=MIN_SAMPLES&&stamp-s.first>=MIN_SPAN)
            finish(s,new Reading(State.MEASURED,s.mean,s.max-s.min,s.samples,s.accuracy,stamp-s.first));
    }
    private void finish(Session s,Reading result){if(current(s)){s.result=result;if(result.state==State.MEASURED)s.exportFinished=s.exportHigh=s.clockFloor;retire(s,true);}}
    private void retire(Session s,boolean publish){
        if(s.retired)return;
        s.retired=true;
        if(active==s)active=null;
        if(publish)receipt=s;
        if(starting!=s)cleanup(s);
    }
    private void cleanup(Session s){
        if(s.cleaned)return;
        s.cleaned=true;cleaning=true;
        try {
            if(s.timerAttempted)try{timer.cancel(s.timeout);}catch(RuntimeException ignored){/* revoked timer */}
            if(s.registrationAttempted)try{source.unregister(s.listener);}catch(RuntimeException uncertain){broken=true;s.result=UNKNOWN;}
        } finally {cleaning=false;}
    }
}
