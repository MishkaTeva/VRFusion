package com.vrfusion.tracker;

/** Process-only, local-consent rendezvous. Public certificate fingerprint is
 * entered by the phone operator, never learned from the incoming shell call.
 * One claim per gesture; cancellation/expiry is terminal even during keygen. */
final class H2PairingGate<T> {
    static final long TTL_MS=30_000L;
    static final int SHELL_UID=2000;
    enum Status { OFF, WAITING, PREPARING, EXCHANGED }
    static final class Ticket {
        final Object owner;
        final String pcPin;
        final long deadline;
        private Ticket(Object owner,String pin,long deadline){this.owner=owner;pcPin=pin;this.deadline=deadline;}
    }
    static final class Transfer<T> {
        final Ticket ticket; final T identity;
        private Transfer(Ticket ticket,T identity){this.ticket=ticket;this.identity=identity;}
    }
    private Ticket ticket;
    private boolean claimed,invalid;
    private long floor;
    private T identity;

    static String pin(String raw){
        if(raw==null||raw.length()!=64)return null;
        boolean nonzero=false;
        for(int i=0;i<64;i++){char c=raw.charAt(i);if(!(c>='0'&&c<='9'||c>='a'&&c<='f'))return null;nonzero|=c!='0';}
        return nonzero?raw:null;
    }
    synchronized Ticket arm(Object owner,String pin,long now){
        if(ticket!=null||owner==null||pin(pin)==null||now<0||now>Long.MAX_VALUE-TTL_MS)return null;
        ticket=new Ticket(owner,pin,now+TTL_MS);floor=now;return ticket;
    }
    private boolean current(Ticket t,long now){
        if(t==null||ticket!=t||invalid)return false;
        if(now<floor||now>=t.deadline){invalid=true;return false;}
        floor=now;return true;
    }
    synchronized Ticket claim(int uid,String pcPin,long now){
        if(uid!=SHELL_UID||claimed||!current(ticket,now)||!ticket.pcPin.equals(pcPin))return null;
        claimed=true;return ticket;
    }
    synchronized boolean publish(Ticket t,T value,long now){
        if(value==null||!claimed||identity!=null||!current(t,now))return false;
        identity=value;return true;
    }
    synchronized boolean active(Ticket t,long now){return current(t,now);}
    synchronized Status status(Object owner,long now){
        if(owner==null||ticket==null||ticket.owner!=owner||!current(ticket,now))return Status.OFF;
        return identity!=null?Status.EXCHANGED:claimed?Status.PREPARING:Status.WAITING;
    }
    synchronized T cancel(Object owner){return ticket!=null&&ticket.owner==owner?retire(ticket):null;}
    /** A second explicit local gesture transfers exactly the prepared key;
     * the original pairing expiry can never retire the new stream owner. */
    synchronized Transfer<T> transfer(Object owner,long now){
        if(ticket==null||owner==null||ticket.owner!=owner||identity==null||!current(ticket,now))return null;
        Ticket old=ticket;return new Transfer<>(old,retire(old));
    }
    synchronized T retire(Ticket t){
        if(t==null||ticket!=t)return null;
        T retired=identity;identity=null;ticket=null;claimed=false;invalid=false;floor=0;return retired;
    }
}
