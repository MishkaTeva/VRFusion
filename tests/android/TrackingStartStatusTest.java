package com.vrfusion.tracker;
public final class TrackingStartStatusTest {
    private static void is(TrackingStartStatus.Phase expected,TrackingStartStatus.Phase actual){
        if(expected!=actual)throw new AssertionError(expected+" != "+actual);
    }
    private static void dispatch(TrackingStartStatus.DispatchFailure expected,TrackingStartStatus.DispatchFailure actual){
        if(expected!=actual)throw new AssertionError("local dispatch: "+actual+" != "+expected);
    }
    private static void localDispatchFeedback(){
        TrackingStartStatus.LocalDispatchFeedback f=new TrackingStartStatus.LocalDispatchFeedback();
        TrackingStartStatus.DispatchFailure none=TrackingStartStatus.DispatchFailure.NONE,start=TrackingStartStatus.DispatchFailure.START,stop=TrackingStartStatus.DispatchFailure.STOP;
        TrackingStartStatus.Phase idle=TrackingStartStatus.Phase.IDLE,active=TrackingStartStatus.Phase.ACTIVE;
        dispatch(none,f.current(idle,false,0));
        f.failed(start,idle,100);dispatch(start,f.current(idle,false,100));dispatch(start,f.current(idle,false,10099));
        dispatch(none,f.current(idle,false,10100));dispatch(none,f.current(idle,false,10099));
        f.failed(start,idle,11000);f.clearStart();dispatch(none,f.current(idle,false,11001));
        f.failed(stop,active,11002);f.clearStart();dispatch(stop,f.current(active,true,11003));
        dispatch(none,f.current(idle,false,11004));dispatch(none,f.current(active,true,11005));
        for(TrackingStartStatus.Phase superseding:new TrackingStartStatus.Phase[]{TrackingStartStatus.Phase.STARTING,TrackingStartStatus.Phase.RESOLVING,active,TrackingStartStatus.Phase.SETUP_FAILED}){
            f.failed(start,idle,12000);dispatch(none,f.current(superseding,false,12000));
            dispatch(none,f.current(idle,false,12000));
        }
        // A prior genuine service failure can expire to IDLE without hiding the
        // user's newer rejected dispatch. A distinct actual outcome supersedes it.
        f.failed(start,TrackingStartStatus.Phase.RESOLUTION_FAILED,12001);
        dispatch(start,f.current(TrackingStartStatus.Phase.RESOLUTION_FAILED,false,12002));
        dispatch(start,f.current(idle,false,12003));
        dispatch(none,f.current(TrackingStartStatus.Phase.SETUP_FAILED,false,12004));
        f.failed(start,idle,12005);dispatch(none,f.current(idle,true,12006));
        f.failed(stop,active,12007);dispatch(stop,f.current(TrackingStartStatus.Phase.RESOLVING,true,12008));
        dispatch(stop,f.current(active,true,22006));dispatch(none,f.current(active,true,22007));
        f.failed(stop,active,22008);f.clear();dispatch(none,f.current(active,true,22009));
        f.failed(start,idle,22010);dispatch(start,f.current(idle,false,22012));
        dispatch(none,f.current(idle,false,22011));f.failed(start,idle,22011);dispatch(none,f.current(idle,false,22012));
        f.failed(start,idle,22013);dispatch(start,f.current(idle,false,22013));
        dispatch(none,f.current(null,false,22014));f.failed(none,idle,22015);dispatch(none,f.current(idle,false,22015));
        f.failed(start,idle,-1);dispatch(none,f.current(idle,false,22016));
    }
    public static void main(String[] args){
        localDispatchFeedback();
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
