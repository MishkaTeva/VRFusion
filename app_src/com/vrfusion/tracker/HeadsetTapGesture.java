package com.vrfusion.tracker;

/** Activity-local recognition of complete background taps. No UI, scheduler or I/O. */
final class HeadsetTapGesture {
    static final long WINDOW_MS = 350;
    // A very late main-loop callback must not perform an old gesture.
    static final long MAX_SINGLE_AGE_MS = 2 * WINDOW_MS;
    enum Action { NONE, TOGGLE_HUD, RECENTER }

    static final class Ticket {
        final long completed, eventTime;
        final float x, y;
        private Ticket(long completed, long eventTime, float x, float y) {
            this.completed=completed; this.eventTime=eventTime; this.x=x; this.y=y;
        }
        long remaining(long now) { return Math.max(0, WINDOW_MS-(now-completed)); }
    }
    private static final class Press {
        final int pointer;
        final long downTime;
        final float x,y,slop,doubleSlop;
        final Ticket first;
        long lastEvent;
        Press(int pointer,long downTime,float x,float y,float slop,float doubleSlop,Ticket first) {
            this.pointer=pointer; this.downTime=downTime; this.lastEvent=downTime;
            this.x=x; this.y=y; this.slop=slop; this.doubleSlop=doubleSlop; this.first=first;
        }
    }
    private Press press;
    private Ticket pending;
    private long highWater=-1;

    void cancel() { press=null; pending=null; }
    Ticket pending() { return pending; }
    private boolean clock(long now,boolean eligible) {
        if(now<0 || now<highWater) { cancel(); return false; }
        highWater=now;
        if(!eligible) { cancel(); return false; }
        return true;
    }
    private static boolean fresh(long event,long now) {
        return event>=0 && event<=now && now-event<WINDOW_MS;
    }
    private static boolean finite(float value) { return Float.isFinite(value); }
    private static boolean near(float x,float y,float ox,float oy,float slop) {
        if(!finite(x)||!finite(y)||!finite(ox)||!finite(oy)||!finite(slop)||slop<=0) return false;
        double dx=(double)x-ox,dy=(double)y-oy;
        return dx*dx+dy*dy<=(double)slop*slop;
    }

    /** A competing new touch cancels the previous deferred single. Only a near,
     * timely second completed background tap may use that ticket for recenter. */
    boolean down(int pointer,long downTime,long event,float x,float y,float slop,float doubleSlop,
                 long now,boolean eligible) {
        if(!clock(now,eligible) || press!=null || pointer<0 || downTime!=event || !fresh(event,now)
                || !finite(x)||!finite(y)||!finite(slop)||slop<=0||!finite(doubleSlop)||doubleSlop<slop) {
            cancel(); return false;
        }
        Ticket first=pending;
        pending=null;
        if(first!=null && (now-first.completed>=WINDOW_MS || event<first.eventTime
                || event-first.eventTime>=WINDOW_MS || !near(x,y,first.x,first.y,doubleSlop))) first=null;
        press=new Press(pointer,downTime,x,y,slop,doubleSlop,first);
        return true;
    }

    /** Each current/historical move must remain inside this original press.
     * Once canceled, a return to the start position cannot resurrect it. */
    boolean move(int pointer,long downTime,long event,float x,float y,long now,boolean eligible) {
        if(!clock(now,eligible) || press==null || pointer!=press.pointer || downTime!=press.downTime
                || !fresh(event,now) || event<press.lastEvent || event-downTime>=WINDOW_MS
                || !near(x,y,press.x,press.y,press.slop)) {
            cancel(); return false;
        }
        press.lastEvent=event;
        return true;
    }

    Action up(int pointer,long downTime,long event,float x,float y,long now,boolean eligible) {
        if(!move(pointer,downTime,event,x,y,now,eligible)) return Action.NONE;
        Press complete=press;
        press=null;
        Ticket first=complete.first;
        if(first!=null && now-first.completed<WINDOW_MS && event-first.eventTime<WINDOW_MS
                && near(x,y,first.x,first.y,complete.doubleSlop)) return Action.RECENTER;
        pending=new Ticket(now,event,x,y);
        return Action.NONE;
    }

    /** Exact pending receipt, once only. Old scheduled callbacks are inert even
     * if a new tap has the same coordinates and timestamps. */
    Action finish(Ticket ticket,long now,boolean eligible) {
        if(ticket==null || ticket!=pending) return Action.NONE;
        if(!clock(now,eligible)) return Action.NONE;
        long age=now-ticket.completed;
        if(age<WINDOW_MS) return Action.NONE;
        pending=null;
        return age<MAX_SINGLE_AGE_MS?Action.TOGGLE_HUD:Action.NONE;
    }
}
