package com.vrfusion.tracker;

import java.util.LinkedHashMap;

/**
 * Bounded, process-local store of complete Codec Doctor probe records.
 * Static capability advertisement cannot manufacture ImageReader or SurfaceView
 * evidence. No hardware access, persistence, logging, export, or merged tiers.
 * One active probe ticket; a late completion cannot cross a selection/invalidation.
 */
final class CodecDoctorStore {
    static final int MAX_RECORDS=8, MAX_KEY_FIELD_CHARS=512;

    static final class Ticket {
        private final CodecDoctorCache.CacheKey key;
        private final long startedAt;
        private Ticket(CodecDoctorCache.CacheKey key,long startedAt){
            this.key=key;this.startedAt=startedAt;
        }
    }

    // Insertion order: evict oldest completed record, never retain a ninth.
    private final LinkedHashMap<CodecDoctorCache.CacheKey,CodecDoctorCache.Record> records=
            new LinkedHashMap<>();
    private Ticket active;
    private long lastNow=-1;

    private static boolean bounded(String value){
        return value!=null&&value.length()<=MAX_KEY_FIELD_CHARS&&!value.trim().isEmpty();
    }
    private static boolean bounded(CodecDoctorCache.CacheKey key){
        return key!=null&&key.probeSchemaVersion==CodecDoctorCache.PROBE_SCHEMA_VERSION
                &&key.width>0&&key.height>0&&key.targetHz>0
                &&bounded(key.appVersion)&&bounded(key.buildFingerprint)&&bounded(key.codecName)
                &&bounded(key.codecVersion)&&bounded(key.gpuDriver)&&bounded(key.transport)
                &&bounded(key.profile)&&bounded(key.colorFormat);
    }

    private void clear(){records.clear();active=null;}

    // All times belong to one nonnegative monotonic clock. A discontinuity
    // invalidates cached evidence and the active ticket, not merely this lookup.
    private boolean observeNow(long now){
        if(now<0||(lastNow>=0&&now<lastNow)){
            clear();lastNow=now<0?-1:now;return false;
        }
        lastNow=now;return true;
    }

    synchronized Ticket begin(CodecDoctorCache.CacheKey key,long now){
        active=null; // even an invalid/aborted selection revokes the old ticket
        if(!observeNow(now)||!bounded(key))return null;
        records.remove(key); // while re-probing, never substitute prior PASS
        active=new Ticket(key,now);
        return active;
    }

    private static boolean inProbe(CodecDoctorCache.Evidence evidence,long start,long now){
        return evidence.measuredAtMs>=start&&evidence.measuredAtMs<=now;
    }

    /** Consume the exact outstanding ticket, accepting only one complete record
     * from this probe's interval and exact key. A stale foreign ticket cannot
     * consume the newer ticket, even for an identical A -> B -> A selection.
     */
    synchronized boolean complete(Ticket ticket,CodecDoctorCache.Record record,long now){
        if(ticket==null||ticket!=active)return false;
        active=null;
        if(!observeNow(now)||record==null||!ticket.key.equals(record.key)
                ||!inProbe(record.advertised,ticket.startedAt,now)
                ||!inProbe(record.imageReader,ticket.startedAt,now)
                ||!inProbe(record.surfaceView,ticket.startedAt,now)
                ||!inProbe(record.recoveryAfterDrop,ticket.startedAt,now))return false;
        if(records.size()>=MAX_RECORDS)records.remove(records.keySet().iterator().next());
        records.put(ticket.key,record);
        return true;
    }

    /** A configuration/driver update revokes every record and in-flight probe. */
    synchronized void invalidateAll(){clear();}

    synchronized boolean isSurfaceSpeedVerified(CodecDoctorCache.CacheKey key,long now){
        if(!observeNow(now)||!bounded(key))return false;
        CodecDoctorCache.Record record=records.get(key);
        return record!=null&&record.isSurfaceSpeedVerified(key,now,CodecDoctorCache.DEFAULT_TTL_MS);
    }
    synchronized boolean isProfileVerified(CodecDoctorCache.CacheKey key,long now){
        if(!observeNow(now)||!bounded(key))return false;
        CodecDoctorCache.Record record=records.get(key);
        return record!=null&&record.isProfileVerified(key,now,CodecDoctorCache.DEFAULT_TTL_MS);
    }
}
