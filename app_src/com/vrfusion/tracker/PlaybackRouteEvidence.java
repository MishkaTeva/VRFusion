package com.vrfusion.tracker;

import java.util.function.BooleanSupplier;
import java.util.function.LongSupplier;
import java.util.function.Supplier;

/** One local read-only observation; no route, address, name or device identity is retained. */
final class PlaybackRouteEvidence {
    enum Kind { SPEAKER, EARPIECE, WIRED, BLUETOOTH, USB, HDMI, OTHER, UNKNOWN }
    static final long READ_TTL_MS=3000,RESULT_TTL_MS=10000;
    static boolean fresh(long requested,long now){return requested>=0&&now>=requested&&now-requested<READ_TTL_MS;}
    static final class Flight {
        private Object active;
        synchronized Object acquire(){if(active!=null)return null;return active=new Object();}
        synchronized void release(Object token){if(active==token)active=null;}
        synchronized boolean busy(){return active!=null;}
    }
    static final Flight LOCAL=new Flight();
    /** One native read, then a short-lived historical receipt. The read's
     * actual completion (not queued UI delivery) starts the result lifetime.
     * Any observed clock regression, scope loss or cancellation is terminal. */
    static final class Request {
        private final long requested;
        private long high,completed=-1;
        private boolean reading,retired;
        Request(long requested){this.requested=requested;high=requested;retired=requested<0;}
        synchronized void cancel(){retired=true;reading=false;}
        private boolean currentAt(long now,boolean eligible){
            long from=completed>=0?completed:requested;
            long ttl=completed>=0?RESULT_TTL_MS:READ_TTL_MS;
            if(retired||!eligible||now<high||now<from||now-from>=ttl){cancel();return false;}
            high=now;return true;
        }
        synchronized boolean current(LongSupplier clock,boolean eligible){return currentAt(clock.getAsLong(),eligible);}
        Kind read(LongSupplier clock,BooleanSupplier eligible,Supplier<Kind> read){
            try{
                boolean allowed=eligible.getAsBoolean();
                final long started;
                synchronized(this){
                    if(!currentAt(clock.getAsLong(),allowed)||reading||completed>=0)return Kind.UNKNOWN;
                    started=high;reading=true;
                }
                // No request/owner monitor across the vendor call. An entered
                // read may return after cancellation, but cannot publish then.
                Kind observed=read.get();long ended=clock.getAsLong();
                allowed=eligible.getAsBoolean();
                synchronized(this){
                    long acceptedAt=clock.getAsLong();
                    if(!reading||observed==null||observed==Kind.UNKNOWN||ended<started||ended>acceptedAt
                            ||!fresh(requested,ended)||!currentAt(acceptedAt,allowed)){
                        cancel();return Kind.UNKNOWN;
                    }
                    completed=ended;reading=false;return observed;
                }
            }catch(RuntimeException ignored){cancel();return Kind.UNKNOWN;}
        }
    }
}
