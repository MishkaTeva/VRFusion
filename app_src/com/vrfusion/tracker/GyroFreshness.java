package com.vrfusion.tracker;

/** Sensor-event freshness only, confined to the pose lock and reset per sensor epoch.
 * Matches the PC HMD's strict <50ms gyro hold horizon. Both sensors and now use
 * elapsedRealtimeNanos, including sleep; packet send time cannot refresh a gyro sample. */
final class GyroFreshness {
    static final long HOLD_NS = 50_000_000L;
    private long timestamp,observedTimestamp;

    /** Immutable local coordinate frame. Identity, not its boolean value,
     * distinguishes a 90 -> 270 -> 90 display change from the original basis. */
    static final class LandscapeStamp {
        final boolean flipped;
        private final long boundary;
        private LandscapeStamp(boolean flipped,long boundary){this.flipped=flipped;this.boundary=boundary;}
        float localX(float deviceY){return flipped?deviceY:-deviceY;}
        float localY(float deviceX){return flipped?-deviceX:deviceX;}
    }
    private LandscapeStamp landscape;
    private long landscapeReceiptFloor;
    GyroFreshness(){this(false);}
    GyroFreshness(boolean flipped){landscape=new LandscapeStamp(flipped,0L);}
    void reset() { timestamp = observedTimestamp = 0L; }

    // Caller holds the pose lock. Retire the transformed rate together with
    // the old coordinate frame; even pre-boundary sensor events delivered later
    // cannot regain authority. A duplicate display notification is harmless.
    boolean changeLandscape(boolean flipped,long now){
        if(landscape.flipped==flipped)return false;
        long boundary=Math.max(landscapeReceiptFloor,Math.max(landscape.boundary,Math.max(observedTimestamp,now)));
        landscapeReceiptFloor=boundary;
        landscape=new LandscapeStamp(flipped,boundary);
        reset();return true;
    }
    LandscapeStamp landscapeAt(long sample){return sample>landscape.boundary?landscape:null;}
    LandscapeStamp captureLandscape(long sample,long receipt){
        // Observe the trusted callback clock, not a possibly future sensor
        // timestamp. Different sensor streams may have reordered timestamps.
        if(receipt<0L||receipt<landscapeReceiptFloor)return null;
        landscapeReceiptFloor=receipt;
        return sample<=receipt?landscapeAt(sample):null;
    }
    boolean currentLandscape(LandscapeStamp stamp){return stamp!=null&&stamp==landscape;}

    /** A fresh invalid vector retires the old rate proof; a duplicate/older
     * callback cannot retire newer proof or restore a pre-fault vector. */
    boolean accept(long sample,long now,float x,float y,float z){return accept(landscapeAt(sample),sample,now,x,y,z);}
    boolean accept(LandscapeStamp stamp,long sample,long now,float x,float y,float z) {
        if(!currentLandscape(stamp)||sample<=stamp.boundary||sample<=0L||sample<=observedTimestamp
                ||now<landscapeReceiptFloor||now<sample||now-sample>=HOLD_NS)return false;
        observedTimestamp=sample;
        if(!KvriPacket.gyroRateUsable(x,y,z)){timestamp=0L;return false;}
        timestamp=sample;return true;
    }

    /** Reject look-ahead and old pose pairings, including out-of-order callbacks.
     * A fresh quaternion without a fresh gyro remains valid with zero angular velocity. */
    boolean usableAt(long rotation, long now) {
        return timestamp > 0L && rotation >= timestamp && now >= rotation
                && rotation - timestamp < HOLD_NS && now - timestamp < HOLD_NS;
    }

    /** Immutable proof for the angular vector captured with a specific rotation. */
    long captureAt(long rotation, long now) { return usableAt(rotation, now) ? timestamp : 0L; }

    /** Recheck immediately before the native send. A newer gyro cannot validate
     * an older vector. Rewrite only angular velocity (and derived checksum);
     * preserve the exact already-captured flags, wire timestamp and quaternion.
     * Caller still fences the same sensor epoch and must not hold its lock across send. */
    boolean clearExpiredPacket(byte[] packet, long captured, long rotation, long now,
            short flags, long stampUs, float qw, float qx, float qy, float qz,
            float gx, float gy, float gz) {
        if (gx == 0f && gy == 0f && gz == 0f) return false;
        if (captured != 0L && captured == timestamp && usableAt(rotation, now)) return false;
        KvriPacket.write(packet, flags, stampUs, qw, qx, qy, qz, 0f, 0f, 0f);
        return true;
    }
}
