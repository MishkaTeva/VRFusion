package com.vrfusion.tracker;

public final class LocalHandoffStatusTest {
    private static void is(LocalHandoffStatus.State expected,LocalHandoffStatus.State actual){
        if(expected!=actual)throw new AssertionError(expected+" != "+actual);
    }
    public static void main(String[] args){
        for(LocalHandoffStatus.Tracking t:LocalHandoffStatus.Tracking.values()){
            for(VideoSession.Gate.LocalUse v:VideoSession.Gate.LocalUse.values()){
                for(int mask=0;mask<16;mask++){
                    boolean wants=(mask&1)!=0,stop=(mask&2)!=0,preview=(mask&4)!=0,companion=(mask&8)!=0;
                    LocalHandoffStatus.State actual=LocalHandoffStatus.observe(t,v,wants,stop,preview,companion);
                    boolean exactIdle=t==LocalHandoffStatus.Tracking.INACTIVE&&v==VideoSession.Gate.LocalUse.EMPTY&&mask==0;
                    if((actual==LocalHandoffStatus.State.INACTIVE)!=exactIdle)throw new AssertionError("false idle: "+t+" "+v+" "+mask);
                    if(t==LocalHandoffStatus.Tracking.UNKNOWN||v==VideoSession.Gate.LocalUse.UNKNOWN)is(LocalHandoffStatus.State.UNKNOWN,actual);
                    else if(stop||t==LocalHandoffStatus.Tracking.TRANSITION)is(LocalHandoffStatus.State.SETTLING,actual);
                    else if(t==LocalHandoffStatus.Tracking.ACTIVE||wants||preview||companion)is(LocalHandoffStatus.State.ACTIVE,actual);
                }
            }
        }
        is(LocalHandoffStatus.State.SETTLING,LocalHandoffStatus.observe(LocalHandoffStatus.Tracking.INACTIVE,VideoSession.Gate.LocalUse.BUSY,false,false,false,false));
        is(LocalHandoffStatus.State.UNKNOWN,LocalHandoffStatus.observe(null,VideoSession.Gate.LocalUse.EMPTY,false,false,false,false));
        if(new VideoSession.Gate().localUse()!=VideoSession.Gate.LocalUse.EMPTY)throw new AssertionError("new gate not empty");
    }
}
