package com.vrfusion.tracker;

import java.util.function.BooleanSupplier;
import java.util.function.LongSupplier;
import java.util.function.Supplier;

/** One local read-only observation; no route, address, name or device identity is retained. */
final class PlaybackRouteEvidence {
    enum Kind { SPEAKER, EARPIECE, WIRED, BLUETOOTH, USB, HDMI, OTHER, UNKNOWN }
    private static final long TTL_MS=3000;
    static boolean fresh(long requested,long now){return requested>=0&&now>=requested&&now-requested<TTL_MS;}
    static final class Flight {
        private Object active;
        synchronized Object acquire(){if(active!=null)return null;return active=new Object();}
        synchronized void release(Object token){if(active==token)active=null;}
        synchronized boolean busy(){return active!=null;}
    }
    static final Flight LOCAL=new Flight();
    static Kind observe(long requested,LongSupplier clock,BooleanSupplier current,Supplier<Kind> read){
        if(!fresh(requested,clock.getAsLong())||!current.getAsBoolean())return Kind.UNKNOWN;
        Kind observed;
        try{observed=read.get();}catch(RuntimeException ignored){return Kind.UNKNOWN;}
        return observed!=null&&fresh(requested,clock.getAsLong())&&current.getAsBoolean()?observed:Kind.UNKNOWN;
    }
}
