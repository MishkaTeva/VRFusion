package com.vrfusion.tracker;

/** Actual accepted rotation callback source, not a sensor registration or magnetic quality claim.
 * Caller confines this diagnostic to the existing pose lock and SensorEpoch lifecycle.
 * New source evidence requires the live rotation budget; an accepted observation
 * remains visible for 2s. It is not live gyro or successful network-send proof. */
final class RotationSourceStatus {
    enum Source { GAME, FUSED, UNKNOWN }
    static final long FRESH_NS=2_000_000_000L;
    private long epoch,timestamp,lastNow;
    private Source source=Source.UNKNOWN;
    // Local observed pose only. No raw export, allocation in the callback,
    // or authority to alter the production quaternion. Token identity
    // distinguishes rate re-registration and even a repeated generation.
    private Object motionEpoch;
    private double motionW,motionX,motionY,motionZ;
    private boolean hasMotionPose;
    static final class MotionSample {
        final Object epoch;
        final Source source;
        final long timestamp;
        final double w,x,y,z;
        private MotionSample(Object epoch,Source source,long timestamp,double w,double x,double y,double z){
            this.epoch=epoch;this.source=source;this.timestamp=timestamp;this.w=w;this.x=x;this.y=y;this.z=z;
        }
    }
    void start(long generation){
        epoch=generation>0?generation:0;timestamp=0;lastNow=0;source=Source.UNKNOWN;
        motionEpoch=epoch>0?new Object():null;hasMotionPose=false;
    }
    void stop(){epoch=0;timestamp=0;lastNow=0;source=Source.UNKNOWN;motionEpoch=null;hasMotionPose=false;}
    private boolean observeNow(long now){
        // A regressed observation cannot resurrect a previously expired sample.
        if(now<=0||now<lastNow){source=Source.UNKNOWN;hasMotionPose=false;return false;}
        lastNow=now;return true;
    }
    boolean accept(long generation,Source accepted,long sample,long now){
        if(epoch<=0||generation!=epoch||!observeNow(now)||accepted==null||accepted==Source.UNKNOWN
                ||sample<=timestamp||!KvriPacket.rotationFresh(sample,now))return false;
        timestamp=sample;source=accepted;hasMotionPose=false;return true;
    }
    /** Record a copy only for the same accepted callback as the source/time.
     * Called under the existing pose lock, after normalized pose commit. A
     * rejected duplicate or invalid time never pairs a newer q with old time.
     * Source reporting retains its existing semantics independently. */
    boolean acceptPose(long generation,Source accepted,long sample,long now,float[] normalized){
        if(!accept(generation,accepted,sample,now))return false;
        if(normalized==null||normalized.length<4)return true;
        double w=normalized[0],x=normalized[1],y=normalized[2],z=normalized[3];
        double norm=w*w+x*x+y*y+z*z;
        if(!Double.isFinite(norm)||Math.abs(norm-1.0)>0.001)return true;
        double inv=1.0/Math.sqrt(norm);
        motionW=w*inv;motionX=x*inv;motionY=y*inv;motionZ=z*inv;hasMotionPose=true;
        return true;
    }
    /** Immutable local observation allocated only for a diagnostic read. */
    MotionSample motionAt(long now){
        Source current=currentAt(now);
        return current!=Source.UNKNOWN&&motionEpoch!=null&&hasMotionPose
                ?new MotionSample(motionEpoch,current,timestamp,motionW,motionX,motionY,motionZ):null;
    }
    Source currentAt(long now){
        return epoch>0&&observeNow(now)&&timestamp>0&&now>=timestamp&&now-timestamp<FRESH_NS?source:Source.UNKNOWN;
    }
}
