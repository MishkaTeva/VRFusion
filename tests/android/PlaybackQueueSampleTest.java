package com.vrfusion.tracker;

public final class PlaybackQueueSampleTest {
    private static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    private static AudioWire.Packet packet(int frames,int seq){return new AudioWire.Packet(AudioWire.PLAYBACK,2,frames,seq,new byte[frames*4]);}
    public static void main(String[] args){
        int cap=PlaybackQueueSample.CAPACITY_FRAMES;
        AudioWire.FrameQueue queue=new AudioWire.FrameQueue(cap);
        for(int i=0;i<4;i++)check(queue.offerLatest(packet(480,i))==0,"initial fill");
        check(queue.offerLatest(packet(200,4))==480,"drop whole oldest packet");
        check(queue.frames()==1640&&queue.pollFirst().sequence==1,"drop only oldest");
        queue.clear();check(queue.frames()==0,"clear ledger");
        PlaybackQueueSample s=new PlaybackQueueSample(1000,480);
        s.queued(1100,480,0,960);s.observedQueue(1200,480);s.nativeWrite(1300,240,480);
        s.queued(1500,480,480,1920);s.observedQueue(1700,0);s.nativeWrite(2999,480,0);
        check(s.result(2999)==null,"no early receipt");
        PlaybackQueueSample.Result r=s.result(3000);
        check(r!=null&&r.offeredFrames==960&&r.overflowFrames==480&&r.writtenFrames==720&&r.minQueueFrames==0&&r.maxQueueFrames==1920,"exact counts and extrema");
        s.queued(3001,480,0,480);check(s.result(3001).offeredFrames==960,"immutable completed observation");
        check(s.result(12999)!=null&&s.result(13000)==null,"exact expiry");
        s=new PlaybackQueueSample(0,0);s.queued(1,1,0,1);check(s.expire(2000)==PlaybackQueueSample.State.UNKNOWN,"no write proof");
        s=new PlaybackQueueSample(0,480);s.nativeWrite(1,480,0);check(s.result(2000)==null,"no newly offered frames");
        s=new PlaybackQueueSample(100,0);s.queued(110,1,0,1);check(s.expire(109)==PlaybackQueueSample.State.UNKNOWN,"clock regression");
        s=new PlaybackQueueSample(0,cap+1);check(s.expire(1)==PlaybackQueueSample.State.UNKNOWN,"invalid initial queue");
        s=new PlaybackQueueSample(0,0);s.queued(1,481,0,0);check(s.expire(2)==PlaybackQueueSample.State.UNKNOWN,"invalid packet");
        s=new PlaybackQueueSample(0,0);s.nativeWrite(1,0,0);check(s.expire(2)==PlaybackQueueSample.State.UNKNOWN,"invalid write");
        s=new PlaybackQueueSample(0,0);s.queued(1,480,cap+1,0);check(s.expire(2)==PlaybackQueueSample.State.UNKNOWN,"invalid drop");
        s=new PlaybackQueueSample(0,0);for(int i=0;i<2001;i++)s.queued(1,480,0,0);check(s.expire(2)==PlaybackQueueSample.State.UNKNOWN,"bounded counter");
        s=new PlaybackQueueSample(0,0);s.queued(1,480,0,480);s.nativeWrite(2,480,0);check(s.result(2000)!=null,"complete");s.retire();check(s.result(2001)==null,"owner retirement revokes receipt");
        check(new PlaybackQueueSample(Long.MAX_VALUE,0).expire(Long.MAX_VALUE)==PlaybackQueueSample.State.UNKNOWN,"overflow safe");
        System.out.println("PlaybackQueueSampleTest PASS");
    }
}
