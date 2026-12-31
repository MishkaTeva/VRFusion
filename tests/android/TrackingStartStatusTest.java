package com.vrfusion.tracker;
public final class TrackingStartStatusTest {
    private static void is(TrackingStartStatus.Phase expected,TrackingStartStatus.Phase actual){
        if(expected!=actual)throw new AssertionError(expected+" != "+actual);
    }
    public static void main(String[] args){
        TrackingStartStatus s=new TrackingStartStatus();Object one=new Object(),two=new Object();
        s.install(one,100);TrackingStartStatus.Attempt a=s.begin(one,101);
        s.bind(one,a,10,true,102);is(TrackingStartStatus.Phase.RESOLVING,s.read(one,false,103));
        s.failed(one,a,11,true,104);is(TrackingStartStatus.Phase.RESOLVING,s.read(one,false,105));
        TrackingStartStatus.Attempt b=s.begin(one,106);s.bind(one,b,11,false,107);
        s.failed(one,a,10,true,108);is(TrackingStartStatus.Phase.STARTING,s.read(one,false,109));
        s.active(one,b,11,110);is(TrackingStartStatus.Phase.ACTIVE,s.read(one,true,111));
        TrackingStartStatus.Attempt c=s.begin(one,112);s.bind(one,c,12,true,113);
        s.failed(one,c,12,true,114);is(TrackingStartStatus.Phase.RESOLUTION_FAILED,s.read(one,true,115));
        s.stopResources(one);s.destroyed(one,116);
        is(TrackingStartStatus.Phase.RESOLUTION_FAILED,s.read(null,false,117));
        is(TrackingStartStatus.Phase.IDLE,s.read(null,false,10114));
        s.install(two,20000);a=s.begin(two,20001);s.bind(two,a,1,true,20002);
        s.destroyed(one,20003);s.failed(one,c,12,true,20004);
        is(TrackingStartStatus.Phase.RESOLVING,s.read(two,false,20005));
        s.clear(two);s.failed(two,a,1,true,20006);is(TrackingStartStatus.Phase.IDLE,s.read(two,false,20007));
        b=s.begin(two,20008);s.failBeforeBind(two,b,20009);s.stopResources(two);
        is(TrackingStartStatus.Phase.SETUP_FAILED,s.read(two,false,20010));
        s.install(one,20011);is(TrackingStartStatus.Phase.IDLE,s.read(one,false,20012));
        s.invalidIdle(one,20013);is(TrackingStartStatus.Phase.INVALID_ADDRESS,s.read(one,false,20014));
        a=s.begin(one,20015);s.bind(one,a,2,true,20016);s.invalidIdle(one,20017);
        is(TrackingStartStatus.Phase.RESOLVING,s.read(one,false,20018));
        s.installing(one,a,2,20019);s.failed(one,a,2,false,20020);
        is(TrackingStartStatus.Phase.SETUP_FAILED,s.read(one,false,20021));
        is(TrackingStartStatus.Phase.IDLE,s.read(one,false,20020));
        System.out.println("TRACKING_START_STATUS_PASS");
    }
}
