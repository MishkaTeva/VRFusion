package com.vrfusion.tracker;

public final class FullPanelAlignmentSessionTest {
    private static void check(boolean value){if(!value)throw new AssertionError("full panel optical lease");}
    private static FullPanelAlignmentSession.Scope scope(Object s,Object h,int w,int x,float scale,int shift,int cam){
        return new FullPanelAlignmentSession.Scope(s,h,w,1080,x,0,2160,1080,scale,0,20,shift,cam);
    }
    public static void main(String[] args){
        Object s=new Object(),h=new Object();FullPanelAlignmentSession p=new FullPanelAlignmentSession();
        FullPanelAlignmentSession.Scope a=scope(s,h,2160,0,1f,12,0);
        check(a.matchesWindow(2160,1080,0,0)&&!a.matchesWindow(2160,1080,1,0));
        check(p.open(a,false,0)==null&&p.open(scope(s,h,0,0,1,0,0),true,1)==null);
        check(p.open(scope(s,h,2160,0,Float.NaN,0,0),true,1)==null);
        check(p.open(new FullPanelAlignmentSession.Scope(s,h,2160,1080,0,0,1280,720,1,0,20,0,0),true,1)==null);
        FullPanelAlignmentSession.Ticket t=p.open(a,true,10);check(t!=null&&p.open(a,true,11)==null);
        check(p.current(t,scope(s,h,2160,0,1,12,0),true,11));
        check(p.current(t,a,true,30009)&&!p.current(t,a,true,30010)&&!p.current(t,a,true,30011));
        FullPanelAlignmentSession.Ticket newer=p.open(a,true,30011);check(newer!=null);p.close(t);check(p.current(newer,a,true,30012));
        check(!p.current(newer,scope(s,h,2160,1,1,12,0),true,30013));
        FullPanelAlignmentSession.Scope[] changes={scope(new Object(),h,2160,0,1,12,0),scope(s,new Object(),2160,0,1,12,0),scope(s,h,2159,0,1,12,0),scope(s,h,2160,0,1.1f,12,0),scope(s,h,2160,0,1,13,0),scope(s,h,2160,0,1,12,1),new FullPanelAlignmentSession.Scope(s,h,2160,1080,0,0,1440,720,1,0,20,12,0),new FullPanelAlignmentSession.Scope(s,h,2160,1080,0,0,2160,1080,1,10,20,12,0),new FullPanelAlignmentSession.Scope(s,h,2160,1080,0,0,2160,1080,1,0,22,12,0)};
        long n=30014;for(FullPanelAlignmentSession.Scope b:changes){FullPanelAlignmentSession.Ticket q=p.open(a,true,n++);check(q!=null&&!p.current(q,b,true,n++)&&!p.current(q,a,true,n++));}
        t=p.open(a,true,n++);check(t!=null&&!p.current(t,a,false,n++)&&!p.current(t,a,true,n++));
        t=p.open(a,true,n++);check(t!=null&&!p.current(t,a,true,n-2));
        StereoGeometry.Placement normal=a.placement(),camera=scope(s,h,2160,0,1,12,1).placement();
        check(normal.leftCenterX<camera.leftCenterX&&normal.rightCenterX>camera.rightCenterX);
        FullPanelAlignmentSession end=new FullPanelAlignmentSession();t=end.open(a,true,Long.MAX_VALUE-30000);check(t!=null&&end.current(t,a,true,Long.MAX_VALUE-1)&&!end.current(t,a,true,Long.MAX_VALUE));
        System.out.println("FULL_PANEL_ALIGNMENT_PASS");
    }
}
