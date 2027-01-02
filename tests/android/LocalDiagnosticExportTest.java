package com.vrfusion.tracker;
public final class LocalDiagnosticExportTest {
    private static void check(boolean ok){if(!ok)throw new AssertionError("export contract");}
    public static void main(String[] args)throws Exception{
        java.util.List<String> shared=java.nio.file.Files.readAllLines(java.nio.file.Paths.get("tests/fixtures/android_local_report_v1.jsonl"),java.nio.charset.StandardCharsets.UTF_8);
        check(shared.size()==9);
        PlaybackQueueSample.Result p=new PlaybackQueueSample.Result(96000,480,95520,0,1920);
        String q=LocalDiagnosticExport.playback(p);
        check(q.equals(shared.get(0)));
        check(q.equals("{\"schema_version\":1,\"scope\":\"android_local\",\"kind\":\"playback_queue\",\"window_ms\":2000,\"sample_rate_hz\":48000,\"offered_frames\":96000,\"overflow_frames\":480,\"written_frames\":95520,\"min_queue_frames\":0,\"max_queue_frames\":1920}"));
        check(LocalDiagnosticExport.playback(null)==null);
        check(LocalDiagnosticExport.playback(new PlaybackQueueSample.Result(0,0,1,1,2))==null);
        check(LocalDiagnosticExport.playback(new PlaybackQueueSample.Result(1,-1,1,1,2))==null);
        check(LocalDiagnosticExport.playback(new PlaybackQueueSample.Result(1,0,Long.MAX_VALUE,1,2))==null);
        check(LocalDiagnosticExport.playback(new PlaybackQueueSample.Result(1,0,1,2,1))==null);
        check(LocalDiagnosticExport.playback(new PlaybackQueueSample.Result(1,0,1,0,1921))==null);
        FrameTimelineSample.Result t=new FrameTimelineSample.Result(-1.25,2.5,4.125,7);
        String value=LocalDiagnosticExport.timeline(t);
        check(value.equals(shared.get(1)));
        check(value.equals("{\"schema_version\":1,\"scope\":\"android_local\",\"kind\":\"software_frame_timeline\",\"callback_count\":60,\"min_slack_us\":-1250,\"median_slack_us\":2500,\"median_expected_gap_us\":4125,\"deadline_reached\":7}"));
        check(LocalDiagnosticExport.timeline(new FrameTimelineSample.Result(Double.NaN,0,1,0))==null);
        check(LocalDiagnosticExport.timeline(new FrameTimelineSample.Result(2,1,1,0))==null);
        check(LocalDiagnosticExport.timeline(new FrameTimelineSample.Result(1,2,-1,0))==null);
        check(LocalDiagnosticExport.timeline(new FrameTimelineSample.Result(1,2,1,61))==null);
        LocalDiagnosticExport.TimedReceipt r=LocalDiagnosticExport.timelineReceipt(t,100);
        check(value.equals(r.current(100,true)));check(value.equals(r.current(101,true)));
        check(r.current(100,true)==null&&r.current(102,true)==null);
        r=LocalDiagnosticExport.timelineReceipt(t,100);
        check(value.equals(r.current(100+FrameTimelineSample.RESULT_TTL_NS-1,true)));
        check(r.current(100+FrameTimelineSample.RESULT_TTL_NS,true)==null);
        r=LocalDiagnosticExport.timelineReceipt(t,100);
        check(r.current(100,false)==null&&r.current(101,true)==null);
        VsyncCallbackSample.Result v=new VsyncCallbackSample.Result(50,20,1.25);
        String vs=LocalDiagnosticExport.vsync(v);
        check(vs.equals(shared.get(2)));
        check(vs.equals("{\"schema_version\":1,\"scope\":\"android_local\",\"kind\":\"software_vsync_callbacks\",\"interval_count\":60,\"callback_millihz\":50000,\"median_interval_us\":20000,\"jitter_p95_us\":1250}"));
        check(LocalDiagnosticExport.vsync(new VsyncCallbackSample.Result(51,20,0))==null);
        check(LocalDiagnosticExport.vsync(new VsyncCallbackSample.Result(50,20,Double.POSITIVE_INFINITY))==null);
        r=LocalDiagnosticExport.vsyncReceipt(v,100);
        check(vs.equals(r.current(100,true))&&r.current(101,false)==null&&r.current(102,true)==null);
        check(LocalDiagnosticExport.handoff(null)==null);
        String handoff=LocalDiagnosticExport.handoff(LocalHandoffStatus.State.INACTIVE);
        check(handoff.equals(shared.get(3)));
        check(handoff.equals("{\"schema_version\":1,\"scope\":\"android_local\",\"kind\":\"local_session_occupancy\",\"state\":\"inactive\",\"remote_retirement_proof\":false}"));
        for(LocalHandoffStatus.State state:LocalHandoffStatus.State.values()){
            String report=LocalDiagnosticExport.handoff(state);
            check(report.contains("\"remote_retirement_proof\":false"));
            for(String forbidden:new String[]{"serial","nonce","token","timestamp","192.0.2."})check(!report.contains(forbidden));
        }
        GyroRestDiagnostic d=new GyroRestDiagnostic(0);
        for(int i=0;i<76;i++){
            long at=i*20_000_000L;double sign=(i&1)==0?1:-1;
            check(d.gyro(at,at,.003+sign*.001,-.002,.001));
            check(d.accel(at,at,0,0,GyroRestDiagnostic.GRAVITY+sign*.02));
        }
        GyroRestDiagnostic.Outcome outcome=d.evaluate(1_500_000_000L);
        check(outcome.verdict==GyroRestDiagnostic.Verdict.MEASURED&&outcome.result!=null);
        String gyro=LocalDiagnosticExport.gyroRest(outcome.result);check(gyro.equals(shared.get(6)));
        check(LocalDiagnosticExport.gyroRest(null)==null&&!gyro.contains("meanX")&&!gyro.contains("timestamp"));
        r=LocalDiagnosticExport.gyroRestReceipt(outcome.result,100);
        check(gyro.equals(r.current(100,true)));r.clear();check(r.current(101,true)==null);
        r=LocalDiagnosticExport.gyroRestReceipt(outcome.result,100);check(r.current(100,false)==null&&r.current(101,true)==null);
        r=LocalDiagnosticExport.gyroRestReceipt(outcome.result,100);check(gyro.equals(r.current(100+FrameTimelineSample.RESULT_TTL_NS-1,true))&&r.current(100+FrameTimelineSample.RESULT_TTL_NS,true)==null);
        String magnetic=LocalDiagnosticExport.magnetic(MagneticFieldProbeTest.measuredFixture());
        check(magnetic.equals(shared.get(7))&&LocalDiagnosticExport.magnetic(null)==null);
        for(String forbidden:new String[]{"heading","latitude","longitude","timestamp","raw_axis","calibration"})check(!magnetic.contains(forbidden));
        check(shared.get(8).equals(LocalDiagnosticExport.playbackRoute(PlaybackRouteEvidence.Kind.BLUETOOTH)));
        check(LocalDiagnosticExport.playbackRoute(null)==null&&LocalDiagnosticExport.playbackRoute(PlaybackRouteEvidence.Kind.UNKNOWN)==null);
        for(PlaybackRouteEvidence.Kind kind:PlaybackRouteEvidence.Kind.values())if(kind!=PlaybackRouteEvidence.Kind.UNKNOWN){
            String report=LocalDiagnosticExport.playbackRoute(kind);check(report.equals(shared.get(8).replace("bluetooth",kind.name().toLowerCase(java.util.Locale.ROOT))));
            for(String forbidden:new String[]{"device","address","serial","token","timestamp","192.0.2."})check(!report.contains(forbidden));
        }
        System.out.println("LOCAL_DIAGNOSTIC_EXPORT_PASS");
    }
}
