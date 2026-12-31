package com.vrfusion.tracker;

/** Main-thread-owned one-use callback tickets. Late or reentrant callbacks cannot rearm. */
final class FrameTimelineFlight {
    static final class Ticket {private Ticket(){}}
    private boolean started,retired;
    private Ticket pending,entered;
    Ticket start(){if(started||retired)return null;started=true;return pending=new Ticket();}
    boolean enter(Ticket ticket){
        if(retired||ticket==null||pending!=ticket||entered!=null)return false;
        pending=null;entered=ticket;return true;
    }
    Ticket finish(Ticket ticket,boolean again){
        if(retired||ticket==null||entered!=ticket)return null;
        entered=null;
        if(!again){retire();return null;}
        return pending=new Ticket();
    }
    void retire(){retired=true;pending=null;entered=null;}
}
