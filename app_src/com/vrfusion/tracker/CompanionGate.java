package com.vrfusion.tracker;

/** Explicit phone-local one-shot consent. Actual Binder UID is supplied by
 * the provider, never by command data. No automatic reconnect or re-arm. */
final class CompanionGate {
    static final long ARM_MS=30_000L,CONNECT_MS=5_000L,FRESH_MS=100L;
    static final int SHELL=2000;
    enum State{OFF,WAITING,CLAIMED,CONNECTED,RETIRED}
    static final class Ticket{
        final Object owner;final byte[] challenge;
        private Ticket(Object owner,byte[] challenge){this.owner=owner;this.challenge=challenge;}
    }
    private final java.util.HashSet<String> used=new java.util.HashSet<>();
    private Ticket ticket;private State state=State.OFF;
    private long deadline,lastNow,lastPoll,lastTouch;
    private CompanionProtocol.Pointer pointer=CompanionProtocol.NEUTRAL;
    // A missed local heartbeat revokes a held gesture, even if the PC keeps polling.
    // Repeated active samples must not reactivate it after a UI stall.
    private boolean needsNeutral;
    synchronized Ticket arm(Object owner,String challenge,long now){
        byte[] token=CompanionProtocol.token(challenge);
        if(!CompanionRole.owns(owner)||ticket!=null||token==null||now<0||now>Long.MAX_VALUE-ARM_MS||used.size()>=256||!used.add(challenge))return null;
        ticket=new Ticket(owner,token);state=State.WAITING;deadline=now+ARM_MS;lastNow=now;lastPoll=lastTouch=0;pointer=CompanionProtocol.NEUTRAL;needsNeutral=false;return ticket;
    }
    private boolean current(Ticket t,long now){
        if(t==null||ticket!=t||state==State.RETIRED||state==State.OFF)return false;
        if(!CompanionRole.owns(t.owner)||now<lastNow||((state==State.WAITING||state==State.CLAIMED)&&now>=deadline)
                ||(state==State.CONNECTED&&now-lastPoll>=FRESH_MS)) {retireLocked();return false;}
        lastNow=now;return true;
    }
    synchronized Ticket claim(int uid,String code,long now){
        if(uid!=SHELL||state!=State.WAITING||!current(ticket,now)||!CompanionProtocol.same(ticket.challenge,CompanionProtocol.token(code))||now>Long.MAX_VALUE-CONNECT_MS)return null;
        state=State.CLAIMED;deadline=now+CONNECT_MS;return ticket;
    }
    synchronized boolean connected(Ticket t,long now){
        if(state!=State.CLAIMED||!current(t,now))return false;
        state=State.CONNECTED;lastPoll=now;pointer=CompanionProtocol.NEUTRAL;lastTouch=now;needsNeutral=false;return true;
    }
    synchronized boolean live(Ticket t,long now){return current(t,now);}
    synchronized CompanionProtocol.Pointer poll(Ticket t,long now){
        if(state!=State.CONNECTED||!current(t,now))return null;
        lastPoll=now;
        expireTouch(now);
        return pointer;
    }
    synchronized void localTouch(Object owner,double x,double y,boolean active,long now){
        if(ticket==null||ticket.owner!=owner||state!=State.CONNECTED||!current(ticket,now))return;
        expireTouch(now);
        if(!active)needsNeutral=false;
        pointer=needsNeutral?CompanionProtocol.NEUTRAL:CompanionProtocol.pointer(x,y,active);lastTouch=now;
    }
    private void expireTouch(long now){
        if(pointer.active&&now-lastTouch>=FRESH_MS){pointer=CompanionProtocol.NEUTRAL;needsNeutral=true;}
    }
    synchronized State status(Object owner,long now){
        if(ticket==null||ticket.owner!=owner)return State.OFF;
        current(ticket,now);return state;
    }
    synchronized void retire(Ticket exact){if(ticket==exact)retireLocked();}
    private void retireLocked(){state=State.RETIRED;pointer=CompanionProtocol.NEUTRAL;lastTouch=0;needsNeutral=false;}
    synchronized void cancel(Object owner){if(ticket!=null&&ticket.owner==owner){retireLocked();ticket=null;state=State.OFF;}}
}
