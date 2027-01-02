package com.vrfusion.tracker;

public final class PlaybackRouteEvidenceTest {
    private static void check(boolean value,String what){if(!value)throw new AssertionError(what);}
    public static void main(String[] args){
        PlaybackRouteEvidence.Flight f=new PlaybackRouteEvidence.Flight();Object a=f.acquire();
        check(a!=null&&f.busy()&&f.acquire()==null,"one flight");f.release(new Object());check(f.busy(),"foreign completion cannot release");
        f.release(a);Object b=f.acquire();check(b!=null&&b!=a,"new lifetime");f.release(a);check(f.busy(),"late old completion cannot release");f.release(b);
        long[] time={20};boolean[] current={true};int[] calls={0};
        java.util.function.Supplier<PlaybackRouteEvidence.Kind> read=()->{calls[0]++;return PlaybackRouteEvidence.Kind.BLUETOOTH;};
        check(PlaybackRouteEvidence.observe(20,()->time[0],()->current[0],read)==PlaybackRouteEvidence.Kind.BLUETOOTH&&calls[0]==1,"current bounded read");
        current[0]=false;check(PlaybackRouteEvidence.observe(20,()->time[0],()->current[0],read)==PlaybackRouteEvidence.Kind.UNKNOWN&&calls[0]==1,"no read without owner");
        current[0]=true;check(PlaybackRouteEvidence.observe(20,()->time[0],()->current[0],()->{current[0]=false;return PlaybackRouteEvidence.Kind.USB;})==PlaybackRouteEvidence.Kind.UNKNOWN,"loss during read");
        current[0]=true;check(PlaybackRouteEvidence.observe(20,()->time[0],()->current[0],()->{time[0]=3020;return PlaybackRouteEvidence.Kind.WIRED;})==PlaybackRouteEvidence.Kind.UNKNOWN,"deadline during call");
        check(!PlaybackRouteEvidence.fresh(20,19)&&!PlaybackRouteEvidence.fresh(20,3020)&&PlaybackRouteEvidence.fresh(20,3019),"strict expiry and clock regression");
        time[0]=20;check(PlaybackRouteEvidence.observe(20,()->time[0],()->true,()->{throw new IllegalStateException();})==PlaybackRouteEvidence.Kind.UNKNOWN,"vendor failure");
        System.out.println("PlaybackRouteEvidenceTest PASS");
    }
}
