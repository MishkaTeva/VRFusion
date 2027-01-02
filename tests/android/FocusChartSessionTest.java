package com.vrfusion.tracker;

public final class FocusChartSessionTest {
    private static void check(boolean value){if(!value)throw new AssertionError("focus chart lifecycle");}
    private static void state(FocusChartSession p,boolean allowed,long now,FocusChartSession.State expected){
        if(p.poll(allowed,now)!=expected)throw new AssertionError("unexpected chart state "+expected);
    }
    private static void geometry(){
        check(FocusChartSession.eyeSide(1919,1080,0)==959);
        check(FocusChartSession.eyeSide(1919,1080,8)==951);
        check(FocusChartSession.eyeSide(2341,1081,8)==1065);
        check(FocusChartSession.eyeSide(1,1080,0)==0);
        check(FocusChartSession.eyeSide(19,100,9)==0); // cannot make two eyes
        check(FocusChartSession.eyeSide(20,19,9)==1);
        check(FocusChartSession.eyeSide(100,16,8)==0);
        check(FocusChartSession.eyeSide(100,100,-1)==0);
        check(FocusChartSession.eyeSide(Integer.MAX_VALUE,Integer.MAX_VALUE,Integer.MAX_VALUE)==0);
        check(FocusChartSession.eyeSide(Integer.MAX_VALUE,Integer.MAX_VALUE,0)==Integer.MAX_VALUE/2);
        // Both independently clipped square eyes must fit the padded viewport
        // and begin at the same integer pixel phase for arbitrary odd dimensions.
        java.util.Random random=new java.util.Random(20270102L);
        for(int i=0;i<10000;i++){
            int w=1+random.nextInt(8192),h=1+random.nextInt(8192),pad=random.nextInt(101);
            int side=FocusChartSession.eyeSide(w,h,pad);
            int expected=Math.max(0,Math.min((w-2*pad)/2,h-2*pad));
            check(side==expected);
            if(side==0)continue;
            int left=FocusChartSession.centerOffset(w,2*side), top=FocusChartSession.centerOffset(h,side);
            int right=left+side;
            check(left>=pad&&top>=pad&&right+side<=w-pad&&top+side<=h-pad);
            check(Math.abs(left-(w-right-side))<=1&&Math.abs(top-(h-top-side))<=1);
            // Identical centers modulo integer pixels and identical 1080/720
            // source crops. Neither eye inherits a half-pixel from odd width.
            float cxL=left+side*.5f,cxR=right+side*.5f;
            check(cxR-cxL==side&&(cxR-(int)cxR)==(cxL-(int)cxL));
        }
    }
    public static void main(String[] args){
        geometry();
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
