package com.vrfusion.tracker;

/** B7: bounded count-only observation of the existing playback queue.
 * No PCM storage, microphone access, device clock inference, or rate control.
 * Call under the exact Connection monitor and retire on owner/mute/route loss. */
final class PlaybackQueueSample {
    static final long DURATION_MS=2000,RESULT_TTL_MS=10000;
    static final int CAPACITY_FRAMES=4*AudioWire.MAX_FRAMES;
    static final long MAX_COUNT=AudioWire.RATE*20L;
    enum State { COLLECTING, COMPLETE, UNKNOWN }
    static final class Result {
        final long offeredFrames,overflowFrames,writtenFrames;
        final int minQueueFrames,maxQueueFrames;
        Result(long offered,long dropped,long written,int min,int max){
            offeredFrames=offered;overflowFrames=dropped;writtenFrames=written;
            minQueueFrames=min;maxQueueFrames=max;
        }
    }
    private final long start;
    private long last,offered,dropped,written;
    private int min,max;
    private State state=State.COLLECTING;
    PlaybackQueueSample(long now,int initialQueue){
        start=now;last=now;min=initialQueue;max=initialQueue;
        if(now<0||now>Long.MAX_VALUE-DURATION_MS-RESULT_TTL_MS||!validQueue(initialQueue))state=State.UNKNOWN;
    }
    private static boolean validQueue(int n){return n>=0&&n<=CAPACITY_FRAMES;}
    void retire(){state=State.UNKNOWN;}
    State expire(long now){
        if(state==State.UNKNOWN)return state;
        if(now<last||now<start||now-start>=DURATION_MS+RESULT_TTL_MS){retire();return state;}
        last=now;
        if(state==State.COLLECTING&&now-start>=DURATION_MS)
            state=offered>0&&written>0?State.COMPLETE:State.UNKNOWN;
        return state;
    }
    private boolean event(long now,int queue){
        if(expire(now)!=State.COLLECTING)return false;
        if(!validQueue(queue)){retire();return false;}
        min=Math.min(min,queue);max=Math.max(max,queue);return true;
    }
    void queued(long now,int frames,int overflow,int queue){
        if(!event(now,queue))return;
        if(frames<1||frames>AudioWire.MAX_FRAMES||overflow<0||overflow>CAPACITY_FRAMES
                ||offered+frames>MAX_COUNT||dropped+overflow>MAX_COUNT){retire();return;}
        offered+=frames;dropped+=overflow;
    }
    void observedQueue(long now,int queue){event(now,queue);}
    void nativeWrite(long now,int frames,int queue){
        if(!event(now,queue))return;
        if(frames<1||frames>AudioWire.MAX_FRAMES||written+frames>MAX_COUNT){retire();return;}
        written+=frames;
    }
    Result result(long now){
        return expire(now)==State.COMPLETE?new Result(offered,dropped,written,min,max):null;
    }
}
