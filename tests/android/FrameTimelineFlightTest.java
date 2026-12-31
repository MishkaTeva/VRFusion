package com.vrfusion.tracker;
public final class FrameTimelineFlightTest {
    static void check(boolean yes){if(!yes)throw new AssertionError();}
    public static void main(String[] args){
        FrameTimelineFlight f=new FrameTimelineFlight();FrameTimelineFlight.Ticket a=f.start();check(a!=null&&f.start()==null);
        check(f.enter(a));check(!f.enter(a));FrameTimelineFlight.Ticket b=f.finish(a,true);check(b!=null&&b!=a);
        check(!f.enter(a));check(f.finish(a,true)==null);check(f.enter(b));
        f.retire();check(f.finish(b,true)==null&&f.start()==null&&!f.enter(b));
        f=new FrameTimelineFlight();a=f.start();f.retire();check(!f.enter(a)&&f.finish(a,true)==null&&f.start()==null);
        f=new FrameTimelineFlight();a=f.start();check(f.enter(a));check(f.finish(a,false)==null&&f.start()==null&&!f.enter(a));
        f=new FrameTimelineFlight();f.retire();check(f.start()==null);
        f=new FrameTimelineFlight();a=f.start();for(int i=0;i<60;i++){check(f.enter(a));FrameTimelineFlight.Ticket next=f.finish(a,i<59);check(!f.enter(a));a=next;}check(a==null&&f.start()==null);
        System.out.println("FrameTimelineFlightTest PASS");
    }
}
