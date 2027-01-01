package com.vrfusion.tracker;
public final class LocalVideoAgeTest {
    private static void check(boolean b){if(!b)throw new AssertionError();}
    public static void main(String[] args){
        check(LocalVideoAge.fresh(100,100));
        check(LocalVideoAge.fresh(100,100099));
        check(!LocalVideoAge.fresh(100,100100));
        check(!LocalVideoAge.fresh(100,99));
        check(!LocalVideoAge.fresh(0,100));
        check(!LocalVideoAge.fresh(-1,100));
        check(!LocalVideoAge.fresh(1,Long.MAX_VALUE));
        check(LocalVideoAge.fresh(Long.MAX_VALUE-1,Long.MAX_VALUE));
        System.out.println("LOCAL_VIDEO_AGE_PASS");
    }
}
