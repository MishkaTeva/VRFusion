package com.vrfusion.tracker;

/** Fixed numeric and enum whitelist. Never serializes raw text, device/route identity,
 * logs, clocks, frame IDs, PCM or user-selected paths. No I/O. */
final class LocalDiagnosticExport {
    private static final String PREFIX="{\"schema_version\":1,\"scope\":\"android_local\",";
    private LocalDiagnosticExport(){}
    /** A local observation, not an attestation of remote or hardware retirement. */
    static String handoff(LocalHandoffStatus.State state){
        if(state==null)return null;
        final String value;
        switch(state){
            case INACTIVE:value="inactive";break;
            case ACTIVE:value="active_or_requested";break;
            case SETTLING:value="settling";break;
            default:value="unknown";break;
        }
        return PREFIX+"\"kind\":\"local_session_occupancy\",\"state\":\""+value+"\",\"remote_retirement_proof\":false}";
    }
    static String power(PowerDiagnostics.Sample sample){
        if(sample==null)return null;
        Integer temp=sample.temperatureTenthsC,voltage=sample.voltageMv;
        if(temp!=null&&(temp==0||temp< -400||temp>1000)||voltage!=null&&(voltage<2000||voltage>6000))return null;
        if(temp==null&&voltage==null&&sample.plug==PowerDiagnostics.Plug.UNKNOWN&&sample.charge==PowerDiagnostics.Charge.UNKNOWN&&sample.thermal==PowerDiagnostics.Thermal.UNKNOWN)return null;
        return PREFIX+"\"kind\":\"power_snapshot\",\"temperature_tenths_c\":"+temp+",\"voltage_mv\":"+voltage+
                ",\"plug\":\""+sample.plug.name().toLowerCase(java.util.Locale.ROOT)+"\",\"charge\":\""+sample.charge.name().toLowerCase(java.util.Locale.ROOT)+"\",\"thermal\":\""+sample.thermal.name().toLowerCase(java.util.Locale.ROOT)+"\"}";
    }
    /** A historical Android AudioTrack route category only, never audible output proof. */
    static String playbackRoute(PlaybackRouteEvidence.Kind kind){
        if(kind==null||kind==PlaybackRouteEvidence.Kind.UNKNOWN)return null;
        return PREFIX+"\"kind\":\"playback_route_observation\",\"category\":\""+kind.name().toLowerCase(java.util.Locale.ROOT)+"\",\"audible_output_proof\":false}";
    }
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
    /** Aggregated local rest observation, not raw axes, physical stillness,
     * calibration, orientation, bias estimate or measured input latency. */
    static String gyroRest(GyroRestDiagnostic.Result r){
        if(r==null||r.pairCount<GyroRestDiagnostic.MIN_PAIRS||r.pairCount>GyroRestDiagnostic.MAX_SAMPLES||
                r.elapsedNs<GyroRestDiagnostic.MIN_SPAN_NS||r.elapsedNs>GyroRestDiagnostic.MAX_DURATION_NS||
                !bounded(r.gyroMeanNorm,0,GyroRestDiagnostic.MAX_GYRO_NORM)||
                !bounded(r.gyroRms,0,GyroRestDiagnostic.MAX_GYRO_RMS)||!bounded(r.accelRms,0,GyroRestDiagnostic.MAX_ACCEL_RMS))return null;
        return PREFIX+"\"kind\":\"gyro_rest_observation\",\"pair_count\":"+r.pairCount+
                ",\"span_ms\":"+Math.round(r.elapsedNs/1_000_000.0)+
                ",\"gyro_mean_norm_urad_s\":"+Math.round(r.gyroMeanNorm*1_000_000)+
                ",\"gyro_rms_urad_s\":"+Math.round(r.gyroRms*1_000_000)+
                ",\"accel_rms_mm_s2\":"+Math.round(r.accelRms*1000)+"}";
    }
    /** Only aggregate magnetic magnitude and reported sensor accuracy; no heading,
     * raw axes, location, calibration or proof of interference. */
    static String magnetic(MagneticFieldProbe.Reading r){
        if(r==null||r.state!=MagneticFieldProbe.State.MEASURED||r.samples<MagneticFieldProbe.MIN_SAMPLES||
                r.samples>MagneticFieldProbe.MAX_SAMPLES||r.spanNs<MagneticFieldProbe.MIN_SPAN||r.spanNs>=MagneticFieldProbe.DURATION||
                !bounded(r.mean,0,2000)||r.mean==0||!bounded(r.spread,0,2000)||r.lowestAccuracy<1||r.lowestAccuracy>3)return null;
        return PREFIX+"\"kind\":\"magnetic_magnitude_observation\",\"sample_count\":"+r.samples+
                ",\"span_ms\":"+Math.round(r.spanNs/1_000_000.0)+
                ",\"mean_nt\":"+Math.round(r.mean*1000)+",\"spread_nt\":"+Math.round(r.spread*1000)+
                ",\"lowest_accuracy\":"+r.lowestAccuracy+"}";
    }
    static TimedReceipt gyroRestReceipt(GyroRestDiagnostic.Result r,long at){return new TimedReceipt(gyroRest(r),at);}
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
        void clear(){value=null;}
        String current(long now,boolean eligible){
            if(!eligible||value==null||now<high||now<finished||
                    now-finished>=FrameTimelineSample.RESULT_TTL_NS){value=null;return null;}
            high=now;
            return value;
        }
    }
}
