package com.vrfusion.tracker;

public final class DisplayResetReviewTest {
    private static int checks;
    private static void check(boolean value,String what){checks++;if(!value)throw new AssertionError(what);}
    private static final DisplayResetReview.State BASE=new DisplayResetReview.State(.94f,1.15f,-34,22,-18,12,4,false,true,true,false);
    private static DisplayResetReview.Scope scope(Object generation,Object service){return new DisplayResetReview.Scope(generation,service,true,"192.0.2.1");}
    private static DisplayResetReview.Ticket open(DisplayResetReview r,Object owner,Object window,DisplayResetReview.Scope s,long now){
        DisplayResetReview.Ticket ticket=r.open(owner,window,s,BASE,true,now);check(ticket!=null&&ticket.before==BASE,"exact review snapshot");return ticket;
    }
    private static void time(){
        DisplayResetReview r=new DisplayResetReview();Object owner=new Object(),window=new Object(),generation=new Object(),service=new Object();DisplayResetReview.Scope s=scope(generation,service);
        DisplayResetReview.Ticket t=open(r,owner,window,s,100);
        check(r.open(owner,window,s,BASE,true,101)==null,"one modal at a time");
        check(r.current(t,owner,window,s,BASE,true,30_099),"29999ms current");
        check(r.consume(t,owner,window,s,BASE,true,30_099),"exact one consume");
        check(!r.consume(t,owner,window,s,BASE,true,30_099),"double click cannot reset twice");
        t=open(r,owner,window,s,31_000);
        check(!r.consume(t,owner,window,s,BASE,true,61_000),"30000ms expired");
        check(!r.consume(t,owner,window,s,BASE,true,31_001),"expired cannot resurrect");
        t=open(r,owner,window,s,62_000);
        check(r.current(t,owner,window,s,BASE,true,62_050),"advance high-water");
        check(!r.current(t,owner,window,s,BASE,true,62_049),"clock rewind retires");
        check(r.open(owner,window,s,BASE,true,62_049)==null,"rewind cannot reopen below high-water");
        t=open(r,owner,window,s,62_051);r.close(t);
        check(!r.consume(t,owner,window,s,BASE,true,62_052),"closed canceled");
        DisplayResetReview.Ticket newer=open(r,owner,window,s,62_051);
        r.close(t);check(!r.consume(t,owner,window,s,BASE,true,62_052),"old task cannot consume ABA");
        check(r.consume(newer,owner,window,s,BASE,true,62_052),"new exact ticket intact");
    }
    private static void ownership(){
        Object owner=new Object(),window=new Object(),generation=new Object(),service=new Object();
        DisplayResetReview.Scope s=scope(generation,service);DisplayResetReview r=new DisplayResetReview();long now=100;
        DisplayResetReview.Scope[] stale={scope(new Object(),service),scope(generation,new Object()),new DisplayResetReview.Scope(generation,service,true,"192.0.2.2"),new DisplayResetReview.Scope(generation,service,false,""),null,new DisplayResetReview.Scope(generation,null,true,"192.0.2.1")};
        for(DisplayResetReview.Scope changed:stale){
            DisplayResetReview.Ticket t=open(r,owner,window,s,now++);
            check(!r.consume(t,owner,window,changed,BASE,true,now++),"tracking/session/destination transition denied");
            check(!r.consume(t,owner,window,s,BASE,true,now++),"old scope cannot resurrect");
        }
        DisplayResetReview.Ticket t=open(r,owner,window,s,now++);
        check(!r.consume(t,new Object(),window,s,BASE,true,now++),"settings owner replaced");
        t=open(r,owner,window,s,now++);
        check(!r.consume(t,owner,new Object(),s,BASE,true,now++),"different confirmation window");
        t=open(r,owner,window,s,now++);
        check(!r.consume(t,owner,window,s,BASE,false,now++),"focus, lock, background, or invisible button revoked");
        DisplayResetReview.Scope idle=new DisplayResetReview.Scope(generation,null,false,"");
        t=open(r,owner,window,idle,now++);
        check(r.consume(t,owner,window,idle,BASE,true,now++),"idle review valid without PC");
        check(r.open(owner,window,new DisplayResetReview.Scope(generation,null,true,"192.0.2.1"),BASE,true,now++)==null,"ambiguous active owner refused");
    }
    private static void changed(){
        DisplayResetReview.State[] changes={
            new DisplayResetReview.State(Math.nextUp(BASE.picture),BASE.hud,BASE.vertical,BASE.divider,BASE.shift,BASE.shade,BASE.camera,BASE.link,BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,Math.nextDown(BASE.hud),BASE.vertical,BASE.divider,BASE.shift,BASE.shade,BASE.camera,BASE.link,BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,0,BASE.divider,BASE.shift,BASE.shade,BASE.camera,BASE.link,BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,BASE.vertical,0,BASE.shift,BASE.shade,BASE.camera,BASE.link,BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,BASE.vertical,BASE.divider,0,BASE.shade,BASE.camera,BASE.link,BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,BASE.vertical,BASE.divider,BASE.shift,0,BASE.camera,BASE.link,BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,BASE.vertical,BASE.divider,BASE.shift,BASE.shade,0,BASE.link,BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,BASE.vertical,BASE.divider,BASE.shift,BASE.shade,BASE.camera,!BASE.link,BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,BASE.vertical,BASE.divider,BASE.shift,BASE.shade,BASE.camera,BASE.link,!BASE.roll,BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,BASE.vertical,BASE.divider,BASE.shift,BASE.shade,BASE.camera,BASE.link,BASE.roll,!BASE.flip,BASE.auto),
            new DisplayResetReview.State(BASE.picture,BASE.hud,BASE.vertical,BASE.divider,BASE.shift,BASE.shade,BASE.camera,BASE.link,BASE.roll,BASE.flip,!BASE.auto)
        };
        Object owner=new Object(),window=new Object();DisplayResetReview.Scope s=scope(new Object(),new Object());DisplayResetReview r=new DisplayResetReview();long now=10;
        for(DisplayResetReview.State changed:changes){
            DisplayResetReview.Ticket t=open(r,owner,window,s,now++);
            check(changed.valid()&&!changed.same(BASE),"each field exact, including sub-display precision");
            check(!r.current(t,owner,window,s,changed,true,now++),"changed state retires");
            check(!r.consume(t,owner,window,s,BASE,true,now++),"observed ABA never revives");
        }
        check(DisplayResetReview.DEFAULTS.same(new DisplayResetReview.State(1f,1f,0,0,0,0,0,true,false,false,true)),"exact defaults review");
        DisplayResetReview.Ticket empty=r.open(owner,window,s,DisplayResetReview.DEFAULTS,true,now++);
        check(empty!=null&&r.consume(empty,owner,window,s,DisplayResetReview.DEFAULTS,true,now++),"all defaults still explicit due recenter and driver request");
        check(r.open(owner,window,s,new DisplayResetReview.State(Float.NaN,1f,0,0,0,0,0,true,false,false,true),true,now)==null,"nonfinite state rejected");
        check(r.open(owner,window,s,BASE,false,now)==null,"nonfocused open rejected");
    }
    public static void main(String[] args){time();ownership();changed();System.out.println("DisplayResetReviewTest PASS ("+checks+" checks)");}
}
