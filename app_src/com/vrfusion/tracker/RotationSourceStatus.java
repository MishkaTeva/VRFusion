package com.vrfusion.tracker;

/** Actual accepted rotation callback source, not a sensor registration or magnetic quality claim.
 * Caller confines this diagnostic to the existing pose lock and SensorEpoch lifecycle.
 * The strict 2s sample-age limit matches KvriPacket.sensorStampUs; it is not live gyro proof. */
final class RotationSourceStatus {
    enum Source { GAME, FUSED, UNKNOWN }
    static final long FRESH_NS=2_000_000_000L;
    private long epoch,timestamp,lastNow;
    private Source source=Source.UNKNOWN;
    void start(long generation){epoch=generation>0?generation:0;timestamp=0;lastNow=0;source=Source.UNKNOWN;}
    void stop(){epoch=0;timestamp=0;lastNow=0;source=Source.UNKNOWN;}
    private boolean observeNow(long now){
        // A regressed observation cannot resurrect a previously expired sample.
        if(now<=0||now<lastNow){source=Source.UNKNOWN;return false;}
        lastNow=now;return true;
    }
    boolean accept(long generation,Source accepted,long sample,long now){
        if(epoch<=0||generation!=epoch||!observeNow(now)||accepted==null||accepted==Source.UNKNOWN
                ||sample<=0||sample<=timestamp||now<sample||now-sample>=FRESH_NS)return false;
        timestamp=sample;source=accepted;return true;
    }
    Source currentAt(long now){
        return epoch>0&&observeNow(now)&&timestamp>0&&now>=timestamp&&now-timestamp<FRESH_NS?source:Source.UNKNOWN;
    }
}
