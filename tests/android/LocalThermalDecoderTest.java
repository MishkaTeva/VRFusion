package com.vrfusion.tracker;

public final class LocalThermalDecoderTest {
    private static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    public static void main(String[] args){
        DecoderActivity.Window w=new DecoderActivity.Window(1,7,true);
        final boolean[] owner={true};
        DecoderActivity.LocalObservation scope=new DecoderActivity.LocalObservation(w,()->owner[0],1000);
        w.input(500);w.timeout(1000);w.publish(2500);
        scope.powerRead(1001,1002);
        check(scope.observe(2500)==null,"pre-click window rejected");
        w.input(2600);w.timeout(2601);w.tooLarge(2700);w.publish(4600);
        DecoderActivity.Sample s=scope.observe(4600);
        check(s!=null&&s.timeouts==1&&s.tooLarge==1&&s.interval==2000,"complete fresh fault counters");
        check(scope.observe(8599)!=null,"fresh boundary");
        check(scope.observe(8600)==null,"expired boundary");
        w.input(8700);w.publish(10700);
        check(scope.observe(10700)==null,"bounded scope, no resurrection");
        DecoderActivity.LocalObservation lost=new DecoderActivity.LocalObservation(w,()->owner[0],10800);
        lost.powerRead(10800,10801);owner[0]=false;
        check(!lost.current(10802),"owner lost");owner[0]=true;
        check(!lost.current(10803),"observed loss irreversible");
        DecoderActivity.LocalObservation invalid=new DecoderActivity.LocalObservation(w,()->true,11000);
        invalid.powerRead(10999,11001);
        check(!invalid.current(11002),"power timestamp before click invalid");
        DecoderActivity.LocalObservation valid=new DecoderActivity.LocalObservation(w,()->true,11000);
        w.input(11000);w.publish(13000);
        check(valid.observe(13000)==null,"no power callback yet");
        valid.powerRead(11000,13000);
        check(valid.observe(13000)!=null&&valid.observe(13000).timeouts==0,"counts only, no stability conclusion");
        w.invalidate();check(valid.observe(13001)==null,"flush revoked sample");
        check(!valid.current(13000),"clock regression retires scope");
        DecoderActivity.LocalObservation failed=new DecoderActivity.LocalObservation(w,()->{throw new IllegalStateException();},14000);
        check(!failed.current(14000),"unavailable owner predicate fails closed");
        final int[] queries={0};
        DecoderActivity.LocalObservation race=new DecoderActivity.LocalObservation(w,()->++queries[0]<3,15000);
        race.powerRead(15000,15000);w.input(15000);w.publish(17000);
        check(race.observe(17000)==null&&!race.current(17001),"owner revoked between sample reads");
        System.out.println("LOCAL_THERMAL_DECODER_PASS");
    }
}
