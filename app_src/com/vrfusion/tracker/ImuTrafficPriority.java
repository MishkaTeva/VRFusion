package com.vrfusion.tracker;

import java.net.InetAddress;
import java.util.UUID;

/** F8 optional local per-IMU-socket traffic class hint. Never changes the
 * system, routing, video/control sockets, packet bytes, or delivery policy. */
final class ImuTrafficPriority {
    static final int TRAFFIC_CLASS=184; // DSCP EF (46), ECN bits zero; advisory only
    static final long CONSENT_MS=30_000L;
    static final Consent LOCAL_CONSENT=new Consent();
    enum Readback { OFF, LOCAL_MATCH, NOT_CONFIRMED }
    interface SocketOptions { void set(int value) throws Exception; int get() throws Exception; }
    interface SocketRoute<T> { T fresh() throws Exception; void close(T socket); boolean closed(T socket); }
    private ImuTrafficPriority() {}

    static boolean privateV4(String target){
        InetAddress address=NumericIp.parseV4(target);
        if(address==null||!address.isSiteLocalAddress()||!address.getHostAddress().equals(target))return false;
        byte[] bytes=address.getAddress();
        int last=bytes[3]&255;
        return last!=0&&last!=255; // conservative: no ambiguous network/broadcast-like suffix
    }
    // Called at most once on an explicitly selected new socket. Even a failed
    // set/get may have changed a local socket option, so caller must retire the
    // attempted socket before republishing a different route.
    static Readback request(boolean enabled,SocketOptions options){
        if(!enabled)return Readback.OFF;
        if(options==null)return Readback.NOT_CONFIRMED;
        try{options.set(TRAFFIC_CLASS);return options.get()==TRAFFIC_CLASS?Readback.LOCAL_MATCH:Readback.NOT_CONFIRMED;}
        catch(Exception unavailable){return Readback.NOT_CONFIRMED;}
    }

    /** Prepare a fresh default socket and retire the attempted old one before
     * the caller publishes a new destination. A failed transfer must not expose
     * the candidate or silently reuse the attempted socket. */
    static <T> T unmarkedReplacement(T old,SocketRoute<T> sockets)throws Exception {
        if(old==null||sockets==null)throw new IllegalStateException("missing IMU route");
        T replacement=sockets.fresh();
        if(replacement==null||replacement==old)throw new IllegalStateException("fresh socket required");
        try{
            if(sockets.closed(replacement))throw new IllegalStateException("fresh socket closed");
            sockets.close(old);
            if(!sockets.closed(old))throw new IllegalStateException("IMU route not retired");
            return replacement;
        }catch(RuntimeException failure){
            try{sockets.close(replacement);}catch(RuntimeException ignored){}
            throw failure;
        }
    }

    /** Process-only explicit local gesture, exact destination and fixed deadline.
     * The exported Service must not treat a Boolean intent extra as consent. */
    static final class Consent {
        private Object owner;
        private String target,token;
        private long deadline,clockFloor;
        synchronized boolean arm(Object who,String destination,long now){
            clear();
            if(who==null||!privateV4(destination)||now<=0||now>Long.MAX_VALUE-CONSENT_MS)return false;
            owner=who;target=destination;clockFloor=now;deadline=now+CONSENT_MS;
            return true;
        }
        private boolean current(long now){
            if(owner==null||now<clockFloor||now>=deadline){clear();return false;}
            clockFloor=now;return true;
        }
        synchronized boolean armed(Object who,String destination,long now){
            if(who==null||owner!=who||!current(now))return false;
            if(!target.equals(destination)){clear();return false;}
            return token==null;
        }
        synchronized String issue(Object who,String destination,long now){
            if(!armed(who,destination,now))return null;
            token=UUID.randomUUID().toString();
            return token;
        }
        synchronized boolean take(String received,String destination,long now){
            if(!current(now)||token==null||!token.equals(received))return false;
            boolean accepted=target.equals(destination)&&privateV4(destination);
            clear(); // even a matching ticket on a changed target cannot retry
            return accepted;
        }
        synchronized void cancel(Object who){if(owner==who)clear();}
        synchronized void clear(){owner=null;target=null;token=null;deadline=clockFloor=0;}
    }
}
