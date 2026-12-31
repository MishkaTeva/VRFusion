package com.vrfusion.tracker;

/** Fixed numeric whitelist. Never serializes raw text, device/route identity,
 * logs, clocks, frame IDs, PCM or user-selected paths. No I/O. */
final class LocalDiagnosticExport {
    private static final String PREFIX="{\"schema_version\":1,\"scope\":\"android_local\",";
    private LocalDiagnosticExport(){}
    static String playback(PlaybackQueueSample.Result r){
        if(r==null||r.offeredFrames<=0||r.offeredFrames>PlaybackQueueSample.MAX_COUNT||
                r.writtenFrames<=0||r.writtenFrames>PlaybackQueueSample.MAX_COUNT||
                r.overflowFrames<0||r.overflowFrames>PlaybackQueueSample.MAX_COUNT||
                r.minQueueFrames<0||r.maxQueueFrames<r.minQueueFrames||
                r.maxQueueFrames>PlaybackQueueSample.CAPACITY_FRAMES)return null;
        return PREFIX+"\"kind\":\"playback_queue\",\"window_ms\":"+PlaybackQueueSample.DURATION_MS+
                ",\"sample_rate_hz\":"+AudioWire.RATE+
                ",\"offered_frames\":"+r.offeredFrames+",\"overflow_frames\":"+r.overflowFrames+
                ",\"written_frames\":"+r.writtenFrames+",\"min_queue_frames\":"+r.minQueueFrames+
                ",\"max_queue_frames\":"+r.maxQueueFrames+"}";
    }
    private static boolean bounded(double n,double lo,double hi){return Double.isFinite(n)&&n>=lo&&n<=hi;}
    static String timeline(FrameTimelineSample.Result r){
        if(r==null||!bounded(r.minSlackMs,-250,250)||!bounded(r.medianSlackMs,r.minSlackMs,250)||
                !bounded(r.medianExpectedGapMs,0,250)||r.deadlineReached<0||
                r.deadlineReached>FrameTimelineSample.COUNT)return null;
        return PREFIX+"\"kind\":\"software_frame_timeline\",\"callback_count\":"+FrameTimelineSample.COUNT+
                ",\"min_slack_us\":"+Math.round(r.minSlackMs*1000)+
                ",\"median_slack_us\":"+Math.round(r.medianSlackMs*1000)+
                ",\"median_expected_gap_us\":"+Math.round(r.medianExpectedGapMs*1000)+
                ",\"deadline_reached\":"+r.deadlineReached+"}";
    }
    static String vsync(VsyncCallbackSample.Result r){
        if(r==null||!bounded(r.callbackHz,4,1000)||!bounded(r.medianMs,1,250)||
                !bounded(r.jitterP95Ms,0,249)||Math.abs(r.callbackHz-1000/r.medianMs)>1e-6)return null;
        return PREFIX+"\"kind\":\"software_vsync_callbacks\",\"interval_count\":"+VsyncCallbackSample.INTERVALS+
                ",\"callback_millihz\":"+Math.round(r.callbackHz*1000)+
                ",\"median_interval_us\":"+Math.round(r.medianMs*1000)+
                ",\"jitter_p95_us\":"+Math.round(r.jitterP95Ms*1000)+"}";
    }
    static TimedReceipt timelineReceipt(FrameTimelineSample.Result r,long at){return new TimedReceipt(timeline(r),at);}
    static TimedReceipt vsyncReceipt(VsyncCallbackSample.Result r,long at){return new TimedReceipt(vsync(r),at);}

    /** The caller must fence the actual Settings window/scope on each access.
     * Invalid, expired, regressing or lost scope permanently retires the receipt. */
    static final class TimedReceipt {
        private String value;
        private final long finished;
        private long high;
        private TimedReceipt(String value,long finished){
            this.finished=finished;high=finished;
            this.value=finished>=0?value:null;
        }
        String current(long now,boolean eligible){
            if(!eligible||value==null||now<high||now<finished||
                    now-finished>=FrameTimelineSample.RESULT_TTL_NS){value=null;return null;}
            high=now;
            return value;
        }
    }
}
