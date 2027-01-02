package com.vrfusion.tracker;

/** Deterministic production recognizer: no Android runtime or actual input. */
public final class HeadsetTapGestureTest {
    private static final HeadsetTapGesture.Action NONE=HeadsetTapGesture.Action.NONE;
    private static final HeadsetTapGesture.Action HUD=HeadsetTapGesture.Action.TOGGLE_HUD;
    private static final HeadsetTapGesture.Action RECENTER=HeadsetTapGesture.Action.RECENTER;
    private static int checks;
    private static void check(boolean value,String what){checks++;if(!value)throw new AssertionError(what);}
    private static boolean down(HeadsetTapGesture g,long t,float x,float y){return g.down(2,t,t,x,y,8,30,t,true);}
    private static HeadsetTapGesture.Action up(HeadsetTapGesture g,long start,long t,float x,float y){return g.up(2,start,t,x,y,t,true);}
    private static HeadsetTapGesture.Ticket tap(HeadsetTapGesture g,long start,long end,float x,float y){
        check(down(g,start,x,y),"down admitted");check(g.pending()==null,"down never publishes");
        check(up(g,start,end,x,y)==NONE,"single UP deferred");
        HeadsetTapGesture.Ticket ticket=g.pending();check(ticket!=null,"complete tap owns ticket");return ticket;
    }
    private static void single(){
        HeadsetTapGesture g=new HeadsetTapGesture();
        HeadsetTapGesture.Ticket t=tap(g,0,20,10,20);
        check(t.remaining(20)==350,"350 ms bounded delay");
        check(g.finish(t,369,true)==NONE&&g.pending()==t,"early callback leaves exact ticket");
        check(t.remaining(369)==1,"remaining exact");
        check(g.finish(t,370,true)==HUD&&g.pending()==null,"exact boundary single HUD only");
        check(g.finish(t,370,true)==NONE,"duplicate timeout inert");
        t=tap(g,400,410,10,20);
        check(g.finish(t,1109,true)==HUD,"latest permitted main-loop delivery");
        t=tap(g,1200,1210,10,20);
        check(g.finish(t,1910,true)==NONE&&g.pending()==null,"very late single dropped");
    }
    private static void doubles(){
        for(int separation:new int[]{1,100,349,350,351}){
            HeadsetTapGesture g=new HeadsetTapGesture();
            HeadsetTapGesture.Ticket first=tap(g,100,120,0,0);
            long secondStart=120+Math.max(1,separation-20),secondEnd=120+separation;
            check(down(g,secondStart,12,10),"near second down");
            check(g.finish(first,secondStart,true)==NONE,"first timeout cannot toggle during second press");
            HeadsetTapGesture.Action act=up(g,secondStart,secondEnd,12,10);
            if(separation<350){
                check(act==RECENTER&&g.pending()==null,"complete near double recenters once without HUD");
                check(g.finish(first,secondEnd+350,true)==NONE,"old timeout remains inert");
            }else{
                check(act==NONE,"expired first never recenters");
                HeadsetTapGesture.Ticket second=g.pending();check(second!=null&&second!=first,"late second is standalone");
                check(g.finish(second,secondEnd+350,true)==HUD,"standalone second toggles only after UP");
            }
        }
        HeadsetTapGesture g=new HeadsetTapGesture();
        HeadsetTapGesture.Ticket old=tap(g,100,110,0,0);
        check(down(g,120,31,0),"far second is independent");
        check(up(g,120,130,31,0)==NONE,"far second never recenters");
        check(g.finish(old,460,true)==NONE,"competing far touch revokes old single");
        check(g.finish(g.pending(),480,true)==HUD,"new single only");
    }
    private static void invalid(){
        HeadsetTapGesture g=new HeadsetTapGesture();
        check(down(g,0,0,0),"drag start");
        check(!g.move(2,0,1,9,0,1,true),"out of radius cancels");
        check(up(g,0,2,0,0)==NONE&&g.pending()==null,"return after drag cannot tap");
        check(down(g,10,0,0),"long press start");
        check(up(g,10,360,0,0)==NONE&&g.pending()==null,"held press at deadline invalid");
        check(down(g,370,0,0),"cancel start");g.cancel();
        check(up(g,370,380,0,0)==NONE&&g.pending()==null,"ACTION_CANCEL or multitouch invalidates");
        check(down(g,390,0,0),"wrong pointer start");
        check(g.up(3,390,400,0,0,400,true)==NONE,"wrong pointer cannot complete");
        check(down(g,410,0,0),"wrong down identity start");
        check(g.up(2,411,420,0,0,420,true)==NONE,"wrong event sequence cannot complete");
        check(down(g,430,0,0),"history starts");
        check(g.move(2,430,440,2,2,445,true),"valid coalesced history");
        check(!g.move(2,430,439,1,1,445,true),"regressed event history canceled");
        check(up(g,430,446,0,0)==NONE,"regressed history never completes");
        check(!g.down(2,447,447,Float.NaN,0,8,30,447,true),"NaN rejected");
        check(!g.down(2,448,448,0,0,8,Float.POSITIVE_INFINITY,448,true),"bad slop rejected");
        check(!g.down(2,450,450,0,0,8,30,800,true),"input backlog stale at 350ms rejected");
        check(!g.down(2,801,801,0,0,8,30,800,true),"future event rejected");
        check(down(g,801,0,0),"eligible after stale events");
        check(g.up(2,801,802,0,0,802,false)==NONE,"scope revoked before UP");
        check(g.pending()==null,"no action retained");
    }
    private static void ownership(){
        HeadsetTapGesture g=new HeadsetTapGesture();
        HeadsetTapGesture.Ticket old=tap(g,10,20,0,0);g.cancel();
        HeadsetTapGesture.Ticket newTicket=tap(g,20,20,0,0);
        check(newTicket!=old,"exact receipt identity despite equal time/position");
        check(g.finish(old,370,true)==NONE&&g.pending()==newTicket,"old callback cannot mutate new state");
        check(g.finish(newTicket,370,true)==HUD,"current receipt intact");
        newTicket=tap(g,400,410,0,0);
        check(g.finish(newTicket,760,false)==NONE&&g.pending()==null,"focus/owner/lock revoke before timer");
        newTicket=tap(g,800,810,0,0);
        check(g.finish(newTicket,809,true)==NONE&&g.pending()==null,"clock regression irreversible");
        check(!down(g,809,0,0),"new press below high water rejected");
        old=tap(g,820,830,0,0);
        check(down(g,840,0,0),"second started");g.cancel();
        check(up(g,840,850,0,0)==NONE&&g.pending()==null,"canceled double has neither action");
        check(g.finish(old,1180,true)==NONE,"canceled first callback inert");
        old=tap(g,1200,1210,0,0);
        check(!g.down(2,1220,1220,0,0,8,30,1220,false),"child/modal/lock down not admitted");
        check(g.finish(old,1560,true)==NONE,"child down revokes first");
        check(down(g,1600,0,0),"old owner press");g.cancel();
        HeadsetTapGesture replacement=new HeadsetTapGesture();
        check(up(replacement,1600,1601,0,0)==NONE,"Activity replacement cannot consume old UP");
    }
    public static void main(String[] args){single();doubles();invalid();ownership();System.out.println("HeadsetTapGestureTest PASS ("+checks+" checks)");}
}
