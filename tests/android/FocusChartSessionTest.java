package com.vrfusion.tracker;

public final class FocusChartSessionTest {
    private static void check(boolean value){if(!value)throw new AssertionError("focus chart lifecycle");}
    private static void state(FocusChartSession p,boolean allowed,long now,FocusChartSession.State expected){
        if(p.poll(allowed,now)!=expected)throw new AssertionError("unexpected chart state "+expected);
    }
    public static void main(String[] args){
        FocusChartSession p=new FocusChartSession();
        final FocusChartSession.State hidden=FocusChartSession.State.HIDDEN,base=FocusChartSession.State.BASE,zoom=FocusChartSession.State.ZOOM;
        state(p,true,0,hidden);
        check(!p.press(0,true,0)&&!p.show(false,0));
        check(p.show(true,1));state(p,true,1,base);
        check(p.press(7,true,2));state(p,true,2,zoom);
        check(!p.press(8,true,3)&&!p.show(true,3));
        state(p,true,10_001,zoom);state(p,true,10_002,base);
        check(!p.press(7,true,10_003)); // held gesture cannot rearm after timeout
        p.release();check(p.press(7,true,10_004));
        p.move(7,false);state(p,true,10_005,base);
        p.move(7,true);state(p,true,10_006,base);
        check(!p.press(7,true,10_007));
        p.release();check(p.press(8,true,10_008));
        state(p,false,10_009,hidden);check(!p.press(8,true,10_009));
        check(p.show(true,10_010)&&p.press(9,true,10_011));
        state(p,true,10_010,hidden);check(!p.show(true,10_010));
        check(p.show(true,10_012)&&p.press(9,true,10_012));p.release();state(p,true,10_012,base);
        p.hide();state(p,true,10_013,hidden);
        check(FocusChartSession.cropSide(base)==1080f&&FocusChartSession.cropSide(zoom)==720f);
        check(FocusChartSession.cropSide(hidden)==1080f);
        FocusChartSession end=new FocusChartSession();
        check(end.show(true,Long.MAX_VALUE-10_000)&&end.press(1,true,Long.MAX_VALUE-10_000));
        state(end,true,Long.MAX_VALUE-1,zoom);state(end,true,Long.MAX_VALUE,base);
        System.out.println("FOCUS_CHART_SESSION_PASS");
    }
}
