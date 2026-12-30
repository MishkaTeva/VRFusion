package com.vrfusion.tracker;

import java.math.BigDecimal;
import java.util.function.Supplier;
import java.util.function.LongSupplier;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Pure helpers for the display mode sample and locale-neutral GET_STAT protocol. */
final class DisplayRefreshTelemetry {
    private static final Pattern DRIVER_DISPLAY_STATE_PATTERN = Pattern.compile(
            "DISPLAY_CONTROLS:SHIFT=(0|-?(?:[1-9][0-9]?|100));CAM_MODE=([0-4]);CAM_READY=([01])");

    private DisplayRefreshTelemetry() {}

    /** Service-owned short-lived capability cache. Platform calls run outside the lock;
     * a display/power event invalidating an in-flight read prevents its publication. */
    static final class TimedCache<T> {
        private final long ttlMs;
        private long generation,sampledAt,nextRead,publishedRead,lastNow=-1;
        private T value;
        TimedCache(long ttlMs){if(ttlMs<=0)throw new IllegalArgumentException("TTL");this.ttlMs=ttlMs;}
        synchronized void invalidate(){generation++;value=null;}
        // Called only under this monitor. A clock discontinuity retires both
        // cached evidence and in-flight reads; a new observation can recover.
        private boolean observeNow(long now){
            if(now<0||(lastNow>=0&&now<lastNow)){
                invalidate();lastNow=now<0?-1:now;return false;
            }
            lastNow=now;return true;
        }
        private boolean fresh(long start,long now){return start>=0&&now>=start&&now-start<ttlMs;}
        T get(LongSupplier clock,Supplier<T> read){
            for(int attempt=0;attempt<2;attempt++){
                final long epoch,ticket,start;
                synchronized(this){
                    start=clock.getAsLong(); // sample again on an invalidation retry
                    if(!observeNow(start))return null;
                    if(value!=null&&fresh(sampledAt,start))return value;
                    epoch=generation;ticket=++nextRead;
                }
                T observed=read.get();
                synchronized(this){
                    final long finished=clock.getAsLong();
                    if(!observeNow(finished))return null;
                    if(epoch!=generation)continue; // one fresh read after an invalidation, never livelock
                    if(ticket<publishedRead)return fresh(sampledAt,finished)?value:null;
                    // Time spent in the vendor read consumes its own TTL. Even
                    // an expired newer completion fences any older read.
                    publishedRead=ticket;sampledAt=start;
                    value=fresh(start,finished)?observed:null;return value;
                }
            }
            return null;
        }
        // No registered display listener: do not reuse any cached capability.
        // Preserve the single vendor call, but fence invalidation and elapsed time.
        T getUncached(LongSupplier clock,Supplier<T> read){
            final long epoch,ticket,start;
            synchronized(this){
                start=clock.getAsLong();
                if(!observeNow(start))return null;
                epoch=generation;ticket=++nextRead;
            }
            T observed=read.get();
            synchronized(this){
                final long finished=clock.getAsLong();
                if(!observeNow(finished)||epoch!=generation||ticket<publishedRead)return null;
                publishedRead=ticket;sampledAt=start;value=null;
                return fresh(start,finished)?observed:null;
            }
        }
    }

    static float validHz(float sample) {
        return sample > 0f && !Float.isInfinite(sample) && !Float.isNaN(sample) ? sample : 0f;
    }

    static float includeMode(float maxHz, int activeWidth, int activeHeight,
                             int width, int height, float hz) {
        if (activeWidth <= 0 || activeHeight <= 0
                || width != activeWidth || height != activeHeight) return validHz(maxHz);
        return Math.max(validHz(maxHz), validHz(hz));
    }

    static String capabilityFields(Boolean powerSave, float maxHz) {
        StringBuilder result = new StringBuilder();
        if (powerSave != null) result.append(";POWER_SAVE=").append(powerSave ? 1 : 0);
        float max = validHz(maxHz);
        if (max > 0f) result.append(";DISPLAY_MAX_HZ=").append(decimalHz(max));
        return result.toString();
    }

    /** One explicit local display observation. No polling, preference, or panel FPS claim. */
    static final class LocalMode {
        final int id,width,height;
        final float hz;
        LocalMode(int id,int width,int height,float hz){this.id=id;this.width=width;this.height=height;this.hz=hz;}
        boolean valid(){return id>0&&width>0&&height>0&&width<=16384&&height<=16384&&validHz(hz)>0;}
        boolean same(LocalMode other){return other!=null&&id==other.id&&width==other.width&&height==other.height
                &&Float.floatToIntBits(hz)==Float.floatToIntBits(other.hz);}
    }
    static final class LocalSample {
        static final long MAX_AGE_MS=5000;
        final LocalMode mode;
        final Float maximumHz;
        final Boolean powerSave;
        final long startedAt,finishedAt;
        private LocalSample(LocalMode mode,Float maximumHz,Boolean powerSave,long startedAt,long finishedAt){
            this.mode=mode;this.maximumHz=maximumHz;this.powerSave=powerSave;this.startedAt=startedAt;this.finishedAt=finishedAt;
        }
        static LocalSample unknown(){return new LocalSample(null,null,null,-1,-1);}
        static LocalSample observed(LocalMode before,LocalMode after,LocalMode[] modes,
                                    Boolean saverBefore,Boolean saverAfter,long start,long finish){
            if(start<0||finish<start||finish-start>=MAX_AGE_MS)return unknown();
            Boolean saver=saverBefore!=null&&saverBefore.equals(saverAfter)?saverBefore:null;
            if(before==null||!before.valid()||!before.same(after))return new LocalSample(null,null,saver,start,finish);
            Float max=null;
            if(modes!=null&&modes.length>0&&modes.length<=256){
                boolean found=false,complete=true;float candidate=0f;
                for(int i=0;i<modes.length;i++){
                    LocalMode m=modes[i];
                    if(m==null||!m.valid()){complete=false;break;}
                    for(int j=0;j<i;j++)if(m.id==modes[j].id){complete=false;break;}
                    if(!complete)break;
                    if(m.same(before))found=true;
                    candidate=includeMode(candidate,before.width,before.height,m.width,m.height,m.hz);
                }
                if(found&&complete&&candidate>=before.hz)max=candidate;
            }
            return new LocalSample(before,max,saver,start,finish);
        }
        LocalSample currentAt(long now){return startedAt>=0&&now>=finishedAt&&now-startedAt<MAX_AGE_MS?this:unknown();}
        String actualHzText(){return mode==null?null:decimalHz(mode.hz);}
        String maximumHzText(){return maximumHz==null?null:decimalHz(maximumHz);}
        boolean saverAndBelowMax(){return mode!=null&&maximumHz!=null&&Boolean.TRUE.equals(powerSave)&&mode.hz<maximumHz;}
    }

    /** Report the active physical mode exactly as Android gives it, not logical UI dimensions.
     * Both fields are atomic: invalid or unavailable dimensions are omitted as a pair. */
    static String physicalSizeFields(int width, int height) {
        final int maxPhysicalDimension = 16384;
        if (width <= 0 || height <= 0 || width > maxPhysicalDimension || height > maxPhysicalDimension) return "";
        return ";DISPLAY_WIDTH=" + width + ";DISPLAY_HEIGHT=" + height;
    }

    /** Optical image scale may request a smaller recommendation on the next PC session.
     * This does not resize the encoded stereo transport; enlarging the displayed image
     * cannot increase the physical per-eye ceiling. Invalid saved values default to 100%. */
    static String renderScaleField(boolean linked, float imageScale) {
        int percent = 100;
        if (linked && !Float.isNaN(imageScale) && !Float.isInfinite(imageScale)
                && imageScale >= 0.5f && imageScale <= 1.5f) {
            percent = Math.min(100, Math.round(imageScale * 100f));
        }
        return ";RENDER_SCALE_PERCENT=" + percent;
    }

    static final class DriverDisplayState {
        final int shift, cameraMode;
        final boolean cameraReady;
        DriverDisplayState(int shift, int cameraMode, boolean cameraReady) {
            this.shift = shift;
            this.cameraMode = cameraMode;
            this.cameraReady = cameraReady;
        }
    }

    /** A single immutable response and its exact local session/peer fence.
     * Request time bounds freshness; a delayed or future receipt is not evidence. */
    static final class DriverDisplayReceipt {
        final DriverDisplayState state;
        final java.net.InetAddress peer;
        final long generation, requestedAt, receivedAt;
        DriverDisplayReceipt(DriverDisplayState state,java.net.InetAddress peer,long generation,long requestedAt,long receivedAt){
            this.state=state;this.peer=peer;this.generation=generation;
            this.requestedAt=requestedAt;this.receivedAt=receivedAt;
        }
        DriverDisplayState currentAt(java.net.InetAddress selected,long currentGeneration,long now){
            return state!=null&&peer!=null&&peer.equals(selected)&&generation==currentGeneration
                    &&requestedAt>=0&&receivedAt>=requestedAt&&now>=receivedAt&&now-requestedAt<=1500
                    ?state:null;
        }
    }

    /** Selected driver response: strict grammar, unknown on any malformed
     * field; a camera command acceptance is not evidence of fresh imagery. */
    static DriverDisplayState parseDriverDisplayState(String reply) {
        if (reply == null) return null;
        Matcher m = DRIVER_DISPLAY_STATE_PATTERN.matcher(reply);
        if (!m.matches()) return null;
        int shift = Integer.parseInt(m.group(1)), mode = Integer.parseInt(m.group(2));
        boolean ready = "1".equals(m.group(3));
        if (mode == 0 && ready) return null;
        return new DriverDisplayState(shift, mode, ready);
    }

    private static String decimalHz(float hz) {
        return new BigDecimal(Float.toString(hz)).toPlainString();
    }

    static String statusField(float sample) {
        // Preserve actual finite positive values, not a 60/90/120 whitelist.
        // The wire value is a plain decimal with a dot, independent of OS locale.
        float hz = validHz(sample);
        return ";DISPLAY_HZ=" + decimalHz(hz);
    }
}
