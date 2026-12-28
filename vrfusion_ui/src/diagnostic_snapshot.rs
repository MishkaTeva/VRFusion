//! H4 first bounded slice: a current, local-only diagnostic snapshot.
// No arbitrary string fields, IDs, timestamps, logs, pixels or raw transport data.
use crate::{decoder_activity::DecoderActivity,phone_hdr::RotationSource,session_control::{Operation,Outcome,Status},
    stage_telemetry,telemetry::{DriverSample,FrameDeliveryPath},text::Text};
use eframe::egui;
use std::time::Instant;

#[derive(Clone,Copy)]
struct SessionSummary{operation:Operation,status:Status,code:Option<crate::diagnostic::Code>}
pub(super) struct Snapshot{
    session:Option<SessionSummary>,
    path:Option<FrameDeliveryPath>,
    publication_rate_millifps:Option<u32>,
    stage:Option<stage_telemetry::Snapshot>,
    decoder:Option<DecoderActivity>,
    depth:Option<([u8;9],u8)>,
    rotation_source:Option<RotationSource>,
}
impl Snapshot{
    pub fn capture(outcome:Option<&Outcome>,driver:Option<DriverSample>,stages:Option<&stage_telemetry::Session>,
        decoder:Option<DecoderActivity>,rotation_source:Option<RotationSource>,now:Instant,pc_ticks:u64)->Self{
        let session=outcome.map(|o|SessionSummary{operation:o.operation,status:o.status,code:o.diagnostic});
        let owned=session.is_some_and(|s|s.operation==Operation::Start&&s.status==Status::Started)&&
            stages.is_some_and(|s|s.ended().is_none());
        let (path,rate)=driver.map(|s|s.frame_delivery_at_poll(now)).unwrap_or_default();
        let publication_rate_millifps=rate.filter(|v|v.is_finite()&&(0.0..=240.0).contains(v))
            .map(|v|(v*1000.0).round() as u32);
        let mut stage=if owned&&path==Some(FrameDeliveryPath::NativeGpu){
            stages.and_then(|s|s.snapshot(pc_ticks)).filter(|s|(1..=128).contains(&s.count)&&
                s.us.iter().all(|v|*v<=10_000_000)&&s.us[..3].iter().all(|v|*v<=s.us[3]))
        }else{None};
        let mut decoder=decoder.filter(|d|owned&&d.fresh_at(now));
        if stages.is_some_and(|s|s.ended().is_some()){stage=None;decoder=None;}
        let depth=driver.and_then(|s|s.depth_grid9(now)).filter(|(cells,bits)|cells.iter().all(|v|*v<=100)&&*bits<=15);
        Self{session,path,publication_rate_millifps,stage,decoder,depth,rotation_source}
    }
    pub fn json(&self)->String{
        fn opt<T>(v:Option<T>,f:impl FnOnce(T)->String)->String{v.map(f).unwrap_or_else(||"null".into())}
        let session=opt(self.session,|s|{
            let op=match s.operation{Operation::Start=>"start",Operation::Stop=>"stop"};
            let status=match s.status{
                Status::Started=>"accepted",Status::AlreadyRunning=>"already_running",Status::Stopped=>"stopped",
                Status::Idle=>"idle",Status::TimedOut=>"timed_out",Status::Failed=>"failed",
                Status::Ended=>"owned_launcher_ended",Status::EndedWithError=>"owned_launcher_error",
                Status::OwnerUnobserved=>"owned_launcher_exit_unconfirmed",
            };
            let code=opt(s.code,|v|format!("{{\"id\":{},\"symbol\":\"{}\"}}",v.id(),v.symbol()));
            format!("{{\"operation\":\"{op}\",\"status\":\"{status}\",\"diagnostic\":{code}}}")
        });
        let path=opt(self.path,|p|match p{FrameDeliveryPath::NativeGpu=>"\"native_gpu\"".into(),FrameDeliveryPath::FFmpeg=>"\"ffmpeg\"".into()});
        let rate=opt(self.publication_rate_millifps,|n|n.to_string());
        let stage=opt(self.stage,|s|format!("{{\"samples\":{},\"publication_to_encode_entry_p95_us\":{},\"encode_entry_to_lock_p95_us\":{},\"lock_to_local_tcp_send_p95_us\":{},\"pc_total_p95_us\":{}}}",s.count,s.us[0],s.us[1],s.us[2],s.us[3]));
        let decoder=opt(self.decoder,|d|format!("{{\"route\":\"{}\",\"interval_ms\":{},\"queued_unit\":\"{}\",\"queued\":{},\"input_timeouts\":{},\"input_too_large\":{},\"decoded_ready\":{},\"coalesced\":{},\"surface_submissions\":{}}}",
            if d.local_only{"loopback_sender_unverified"}else{"selected_lan_route"},d.interval.as_millis(),
            if d.complete_au{"access_unit"}else{"vcl_nal"},d.queued,d.timeouts,d.too_large,d.ready,d.coalesced,d.submitted));
        let depth=opt(self.depth,|(cells,edge)|format!("{{\"valid_percent_3x3\":[{}],\"edge_mask\":{},\"not_safety_boundary\":true}}",cells.iter().map(u8::to_string).collect::<Vec<_>>().join(","),edge));
        let rotation=match self.rotation_source {
            Some(RotationSource::Game)=>"\"game\"",
            Some(RotationSource::Fused)=>"\"fused\"",
            _=>"null",
        };
        format!("{{\"schema_version\":1,\"scope\":\"current_snapshot\",\"last_ui_outcome\":{session},\"pc\":{{\"delivery_path\":{path},\"publication_rate_millifps\":{rate},\"owned_native_stages\":{stage}}},\"phone_decoder_activity\":{decoder},\"depth_coverage\":{depth},\"phone_rotation_source_last_reported\":{rotation}}}")
    }
}
/// Only a deliberate click requests text for the local UI clipboard integration.
/// No clipboard read, disk/network IO, or polling side effects.
pub(super) fn copy_button(ui:&mut egui::Ui,enabled:bool,en:bool,capture:impl FnOnce()->String)->egui::Response{
    let response=ui.add_enabled(enabled,egui::Button::new(Text::DiagnosticSnapshotCopy.get(en)));
    if enabled&&response.clicked(){ui.output_mut(|o|o.copied_text=capture());}
    response.on_hover_text(Text::DiagnosticSnapshotHint.get(en))
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::{cell::Cell,time::Duration};
    #[test]fn whitelist_snapshot_current_owned_and_stale(){
        let now=Instant::now();
        let outcome=Outcome{operation:Operation::Start,status:Status::Started,
            detail:"private sentinel path IP usb serial token raw log".into(),diagnostic:None};
        let stage=stage_telemetry::Session::default();
        stage.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        stage.record("VRFUSION_STAGE_V1 ff 2 3 2 100 1 2 3 5",100);
        let driver=DriverSample::parse("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS=0;DEPTH_COV=90,80,70;DEPTH_AGE=0;DEPTH_GRID9=90,80,70,60,50,40,30,20,10;DEPTH_EDGE_BITS=6;PHONE_IP=192.0.2.3;SECRET=private sentinel",now);
        let phone=DecoderActivity::parse_modern("STAT:DEC_ACTIVITY_V1=4,1,100,2000,1,0,20,1,0,10,2,8",now,now);
        let text=Snapshot::capture(Some(&outcome),Some(driver),Some(&stage),phone,Some(RotationSource::Game),now,100).json();
        assert_eq!(text,concat!(
            "{\"schema_version\":1,\"scope\":\"current_snapshot\",\"last_ui_outcome\":{\"operation\":\"start\",\"status\":\"accepted\",\"diagnostic\":null},",
            "\"pc\":{\"delivery_path\":\"native_gpu\",\"publication_rate_millifps\":119150,\"owned_native_stages\":{\"samples\":2,\"publication_to_encode_entry_p95_us\":1,\"encode_entry_to_lock_p95_us\":2,\"lock_to_local_tcp_send_p95_us\":3,\"pc_total_p95_us\":5}},",
            "\"phone_decoder_activity\":{\"route\":\"loopback_sender_unverified\",\"interval_ms\":2000,\"queued_unit\":\"vcl_nal\",\"queued\":20,\"input_timeouts\":1,\"input_too_large\":0,\"decoded_ready\":10,\"coalesced\":2,\"surface_submissions\":8},",
            "\"depth_coverage\":{\"valid_percent_3x3\":[90,80,70,60,50,40,30,20,10],\"edge_mask\":6,\"not_safety_boundary\":true},\"phone_rotation_source_last_reported\":\"game\"}"));
        for forbidden in ["private sentinel","192.0.2.3","serial","token","PHONE_IP","generation","timestamp"]{
            assert!(!text.contains(forbidden));
        }
        let stale=Snapshot::capture(Some(&outcome),Some(driver),Some(&stage),phone,None,now+Duration::from_secs(5),5100).json();
        assert!(stale.contains("\"delivery_path\":null,\"publication_rate_millifps\":null,\"owned_native_stages\":null"));
        assert!(stale.contains("\"phone_decoder_activity\":null,\"depth_coverage\":null,\"phone_rotation_source_last_reported\":null"));
        stage.finish(stage_telemetry::OwnedExit::Clean);
        let ended=Snapshot::capture(Some(&outcome),Some(driver),Some(&stage),phone,Some(RotationSource::Unknown),now,100).json();
        assert!(ended.contains("\"owned_native_stages\":null")&&ended.contains("\"phone_decoder_activity\":null"));
        assert!(ended.contains("\"phone_rotation_source_last_reported\":null"));
        let failed=Outcome{operation:Operation::Stop,status:Status::TimedOut,detail:"secret raw output".into(),diagnostic:Some(crate::diagnostic::Code::AckTimeout)};
        let out=Snapshot::capture(Some(&failed),None,None,None,None,now,100).json();
        assert!(out.contains("\"diagnostic\":{\"id\":100,\"symbol\":\"ACK_TIMEOUT\"}"));
        assert!(!out.contains("secret raw output"));
    }
    #[test]fn fallback_and_unowned_snapshot_do_not_claim_native_data(){
        let now=Instant::now();
        let stage=stage_telemetry::Session::default();
        stage.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        stage.record("VRFUSION_STAGE_V1 ff 2 3 2 100 1 2 3 5",100);
        assert!(stage.snapshot(100).is_some());
        let phone=DecoderActivity::parse_modern("STAT:DEC_ACTIVITY_V1=4,1,100,2000,0,1,20,1,0,10,2,8",now,now);
        let accepted=Outcome{operation:Operation::Start,status:Status::Started,detail:String::new(),diagnostic:None};
        let raw_pipe=DriverSample::parse("GPU_NATIVE_ACTIVE=0;PIPE_SCENE_FPS_MILLI=60000;PIPE_AGE_MS=0",now);
        let fallback=Snapshot::capture(Some(&accepted),Some(raw_pipe),Some(&stage),phone,Some(RotationSource::Fused),now,100).json();
        assert!(fallback.contains("\"delivery_path\":\"ffmpeg\",\"publication_rate_millifps\":60000,\"owned_native_stages\":null"));
        assert!(fallback.contains("\"phone_decoder_activity\":{\"route\":\"selected_lan_route\",\"interval_ms\":2000"));
        assert!(fallback.contains("\"phone_rotation_source_last_reported\":\"fused\""));
        let external=Outcome{operation:Operation::Start,status:Status::AlreadyRunning,detail:String::new(),diagnostic:None};
        let impossible_rate=DriverSample::parse("GPU_NATIVE_ACTIVE=0;PIPE_SCENE_FPS_MILLI=241000;PIPE_AGE_MS=0",now);
        let unknown=Snapshot::capture(Some(&external),Some(impossible_rate),Some(&stage),phone,None,now,100).json();
        assert!(unknown.contains("\"status\":\"already_running\""));
        assert!(unknown.contains("\"delivery_path\":\"ffmpeg\",\"publication_rate_millifps\":null,\"owned_native_stages\":null"));
        assert!(unknown.contains("\"phone_decoder_activity\":null"));
    }
    #[test]fn clipboard_output_only_on_explicit_enabled_click(){
        let calls=Cell::new(0);
        let ctx=egui::Context::default();
        let mut center=egui::Pos2::ZERO;
        let mut frame=|enabled,events|{
            ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(400.,200.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    let response=copy_button(ui,enabled,true,||{calls.set(calls.get()+1);"{\"safe\":1}".into()});
                    center=response.rect.center();
                });
            })
        };
        let empty=frame(true,vec![]);assert!(empty.platform_output.copied_text.is_empty());
        drop(frame);
        let click=|pressed|egui::Event::PointerButton{pos:center,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let at=center;
        let press=vec![egui::Event::PointerMoved(at),click(true)];
        let release=vec![click(false)];
        let draw=|enabled,events|ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(400.,200.))),events,..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                copy_button(ui,enabled,true,||{calls.set(calls.get()+1);"{\"safe\":1}".into()});
            });
        });
        assert!(draw(false,press.clone()).platform_output.copied_text.is_empty());
        assert!(draw(false,release.clone()).platform_output.copied_text.is_empty());
        assert_eq!(calls.get(),0);
        // Refresh interaction geometry after the disabled frames.
        assert!(draw(true,vec![]).platform_output.copied_text.is_empty());
        assert!(draw(true,press).platform_output.copied_text.is_empty());
        assert_eq!(draw(true,release).platform_output.copied_text,"{\"safe\":1}");
        assert_eq!(calls.get(),1);
    }
}
