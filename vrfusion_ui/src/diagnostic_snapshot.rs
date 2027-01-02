//! H4 first bounded slice: a current, local-only diagnostic snapshot.
// No arbitrary string fields, IDs, timestamps, logs, pixels or raw transport data.
use crate::{decoder_activity::DecoderActivity,phone_hdr::RotationSource,session_control::{Operation,Outcome,Status},
    stage_telemetry,telemetry::{DriverSample,FrameDeliveryPath,PcObservation},text::Text};
use eframe::egui;
use std::{collections::VecDeque,time::{Duration,Instant}};

/// Fixed, identifier-free driver route observation. Not a phone liveness claim.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum BindingEvidence { Unknown, Bound, Unbound, Inconsistent }
impl BindingEvidence {
    pub(super) fn observe(driver_ok:bool,fault:bool,receipt:Option<(Instant,bool)>,now:Instant)->Self {
        if !driver_ok{return Self::Unknown;}
        if fault{return Self::Inconsistent;}
        match receipt {
            Some((at,bound)) if now.checked_duration_since(at).is_some_and(|age|age<=Duration::from_secs(2))=>
                if bound {Self::Bound}else{Self::Unbound},
            _=>Self::Unknown,
        }
    }
    fn name(self)->&'static str {match self{Self::Unknown=>"unknown",Self::Bound=>"bound",Self::Unbound=>"unbound",Self::Inconsistent=>"inconsistent"}}
}

#[derive(Clone,Copy)]
struct SessionSummary{operation:Operation,status:Status,code:Option<crate::diagnostic::Code>}
pub(super) struct Snapshot{
    session:Option<SessionSummary>,
    path:Option<FrameDeliveryPath>,
    publication_rate_millifps:Option<u32>,
    raw_stale_drops:Option<u64>,
    native_age_drops:Option<stage_telemetry::AgeDropsSnapshot>,
    native_rate:Option<stage_telemetry::RateSnapshot>,
    stage:Option<stage_telemetry::Snapshot>,
    adapter_failure:Option<crate::diagnostic::Code>,
    decoder:Option<DecoderActivity>,
    depth:Option<([u8;9],u8)>,
    rotation_source:Option<RotationSource>,
    binding_evidence:BindingEvidence,
    exclusive_handoff:crate::exclusive_retirement::HandoffView,
}
impl Snapshot{
    #[cfg(test)]
    pub fn capture(outcome:Option<&Outcome>,driver:Option<DriverSample>,stages:Option<&stage_telemetry::Session>,
        decoder:Option<DecoderActivity>,rotation_source:Option<RotationSource>,now:Instant,pc_ticks:u64)->Self{
        Self::capture_with_clock(outcome,driver,stages,decoder,rotation_source,now,||pc_ticks)
    }
    pub(super) fn capture_with_clock(outcome:Option<&Outcome>,driver:Option<DriverSample>,stages:Option<&stage_telemetry::Session>,
        decoder:Option<DecoderActivity>,rotation_source:Option<RotationSource>,now:Instant,pc_clock:impl FnOnce()->u64)->Self{
        let session=outcome.map(|o|SessionSummary{operation:o.operation,status:o.status,code:o.diagnostic});
        let owned=session.is_some_and(|s|s.operation==Operation::Start&&s.status==Status::Started)&&
            stages.is_some_and(|s|s.ended().is_none());
        let (path,rate)=driver.map(|s|s.frame_delivery_at_poll(now)).unwrap_or_default();
        let publication_rate_millifps=rate.filter(|v|v.is_finite()&&(0.0..=240.0).contains(v))
            .map(|v|(v*1000.0).round() as u32);
        let (stage,mut native_age_drops,mut native_rate)=if owned&&path==Some(FrameDeliveryPath::NativeGpu){
            stages.map(|s|s.video_metrics_with_clock(pc_clock)).unwrap_or_default()
        }else{(None,None,None)};
        let mut stage=stage.filter(|s|(1..=128).contains(&s.count)&&
            s.us.iter().all(|v|*v<=10_000_000)&&s.us[..3].iter().all(|v|*v<=s.us[3]));
        let mut decoder=decoder.filter(|d|owned&&d.fresh_at(now));
        let mut adapter_failure=if owned{stages.and_then(|s|s.adapter_failure())}else{None};
        if stages.is_some_and(|s|s.ended().is_some()){stage=None;native_age_drops=None;native_rate=None;decoder=None;adapter_failure=None;}
        let raw_stale_drops=driver.and_then(|s|s.pipe_stale_drops_at_poll(now));
        let depth=driver.and_then(|s|s.depth_grid9(now)).filter(|(cells,bits)|cells.iter().all(|v|*v<=100)&&*bits<=15);
        Self{session,path,publication_rate_millifps,raw_stale_drops,native_age_drops,native_rate,stage,adapter_failure,decoder,depth,rotation_source,binding_evidence:BindingEvidence::Unknown,exclusive_handoff:crate::exclusive_retirement::HandoffView::Idle}
    }
    pub(super) fn with_binding_evidence(mut self,evidence:BindingEvidence)->Self {self.binding_evidence=evidence;self}
    pub(super) fn with_exclusive_handoff(mut self,evidence:crate::exclusive_retirement::HandoffView)->Self{self.exclusive_handoff=evidence;self}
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
        let adapter=opt(self.adapter_failure,|code|format!("{{\"id\":{},\"symbol\":\"{}\"}}",code.id(),code.symbol()));
        let decoder=opt(self.decoder,|d|format!("{{\"route\":\"{}\",\"interval_ms\":{},\"queued_unit\":\"{}\",\"queued\":{},\"input_timeouts\":{},\"input_too_large\":{},\"decoded_ready\":{},\"coalesced\":{},\"surface_submissions\":{}{}{}}}",
            if d.local_only{"loopback_sender_unverified"}else{"selected_lan_route"},d.interval.as_millis(),
            if d.complete_au{"access_unit"}else{"vcl_nal"},d.queued,d.timeouts,d.too_large,d.ready,d.coalesced,d.submitted,
            d.stale_pts_dropped.map(|n|format!(",\"stale_pts_dropped\":{n}")).unwrap_or_default(),
            d.input_bytes.map(|n|format!(",\"input_payload_bytes\":{n}")).unwrap_or_default()));
        let depth=opt(self.depth,|(cells,edge)|format!("{{\"valid_percent_3x3\":[{}],\"edge_mask\":{},\"not_safety_boundary\":true}}",cells.iter().map(u8::to_string).collect::<Vec<_>>().join(","),edge));
        let rotation=match self.rotation_source {
            Some(RotationSource::Game)=>"\"game\"",
            Some(RotationSource::Fused)=>"\"fused\"",
            _=>"null",
        };
        let raw_drops=self.raw_stale_drops.map(|n|format!(",\"raw_stale_scene_drops\":{n}")).unwrap_or_default();
        let native_drops=self.native_age_drops.map(|d|format!(",\"native_source_age_drops\":{{\"before_encode\":{},\"before_send\":{}}}{}",d.before_encode,d.before_send,
            d.interval.map(|i|format!(",\"native_source_age_recent\":{{\"before_encode\":{},\"before_send\":{},\"interval_ms\":{}}}",i.before_encode,i.before_send,i.duration_ms)).unwrap_or_default())).unwrap_or_default();
        let native_rate=self.native_rate.map(|r|format!(",\"native_encoded_payload\":{{\"interval_ms\":{},\"complete_aus\":{},\"bytes\":{}}}",r.duration_ms,r.frames,r.bytes)).unwrap_or_default();
        let handoff=match self.exclusive_handoff{
            crate::exclusive_retirement::HandoffView::Idle=>"not_requested",
            crate::exclusive_retirement::HandoffView::Pending=>"pending",
            crate::exclusive_retirement::HandoffView::Verified=>"verified_retirement",
            crate::exclusive_retirement::HandoffView::Unconfirmed=>"unconfirmed",
            crate::exclusive_retirement::HandoffView::ManualAcknowledged=>"manual_acknowledged",
        };
        format!("{{\"schema_version\":1,\"scope\":\"current_snapshot\",\"last_ui_outcome\":{session},\"pc\":{{\"delivery_path\":{path},\"publication_rate_millifps\":{rate},\"owned_native_stages\":{stage},\"last_native_adapter_failure\":{adapter}{raw_drops}{native_drops}{native_rate}}},\"phone_decoder_activity\":{decoder},\"depth_coverage\":{depth},\"phone_rotation_source_last_reported\":{rotation},\"phone_binding_evidence\":\"{}\",\"exclusive_primary_retirement\":\"{handoff}\"}}",self.binding_evidence.name())
    }
}
/// Only a deliberate click requests text for the local UI clipboard integration.
/// No clipboard read, disk/network IO, or polling side effects.
pub(super) fn copy_button(ui:&mut egui::Ui,enabled:bool,en:bool,capture:impl FnOnce()->String)->egui::Response{
    let response=ui.add_enabled(enabled,egui::Button::new(Text::DiagnosticSnapshotCopy.get(en)));
    if enabled&&response.clicked(){ui.output_mut(|o|o.copied_text=capture());}
    response.on_hover_text(Text::DiagnosticSnapshotHint.get(en))
}
/// Preflight cards supply an exact current typed observation on click, not
/// the previously formatted UI text. Disabled/unfocused clicks never capture.
pub(super) fn copy_preflight_button(ui:&mut egui::Ui,enabled:bool,en:bool,capture:impl FnOnce()->Option<String>)->egui::Response{
    let allowed=enabled&&ui.is_enabled()&&ui.input(|i|i.focused);
    let response=ui.add_enabled(allowed,egui::Button::new(Text::PreflightCopy.get(en)));
    if allowed&&response.clicked()&&ui.input(|i|i.focused){
        if let Some(json)=capture(){ui.output_mut(|o|o.copied_text=json);}
    }
    response.on_hover_text(Text::PreflightCopyHint.get(en))
}
// H4 additive PC-only history. Nothing is retained until explicit opt-in.
const HISTORY_WINDOW: Duration = Duration::from_secs(60);
const HISTORY_INTERVAL: Duration = Duration::from_secs(1);
const HISTORY_CAP: usize = 60;

#[derive(Default)]
pub(super) struct PcHistory {
    enabled: bool,
    retain_on_failure: bool,
    // Only a confirmed exit of the exact owned launcher; no raw exit detail.
    frozen_failure: Option<Option<crate::diagnostic::Code>>,
    // Internal revision only, never serialized or interpreted as identity.
    scope: Option<u64>,
    floor: Option<Instant>,
    last_now: Option<Instant>,
    last_seen: Option<Instant>,
    last_path: Option<FrameDeliveryPath>,
    samples: VecDeque<PcObservation>,
}
impl PcHistory {
    pub(super) fn enabled(&self) -> bool { self.enabled }
    pub(super) fn show_chart(&self,ui:&mut egui::Ui,en:bool,now:Instant){
        if self.enabled {crate::history_chart::show(ui,en,now,&self.samples);}
    }
    pub(super) fn retain_on_failure(&self) -> bool { self.enabled && self.retain_on_failure }
    pub(super) fn frozen(&self) -> bool { self.frozen_failure.is_some() && self.has_samples() }
    pub(super) fn has_samples(&self) -> bool { self.enabled && !self.samples.is_empty() }
    // Only the UI thread mutates this history; final reconciliation can prune
    // or clear, never append. Compare the oldest receipt and count so an
    // expired row cannot be published from an earlier formatted candidate.
    pub(super) fn copy_fence(&self) -> Option<(Instant, usize)> {
        if !self.enabled { return None; }
        Some((self.samples.front()?.received, self.samples.len()))
    }
    pub(super) fn reset_scope(&mut self, now: Instant) {
        self.scope = None;
        self.frozen_failure = None;
        // A regressed observation clock cannot resurrect an already seen
        // receipt when it later catches up; retain the highest prior floor.
        self.floor = Some(self.floor.into_iter().chain(self.last_now).fold(now, |latest,at| latest.max(at)));
        self.last_now = Some(now);
        self.last_seen = None;
        self.last_path = None;
        self.samples.clear();
    }
    pub(super) fn set_enabled(&mut self, enabled: bool, now: Instant) {
        if enabled != self.enabled {
            self.enabled = enabled;
            self.retain_on_failure = false;
            self.reset_scope(now);
        }
    }
    pub(super) fn set_retain_on_failure(&mut self, enabled: bool, now: Instant) {
        let enabled = self.enabled && enabled;
        if self.retain_on_failure != enabled {
            self.retain_on_failure = enabled;
            // No observations from before this separate consent are retained.
            self.reset_scope(now);
        }
    }
    pub(super) fn reconcile(&mut self, now: Instant, scope: Option<u64>) {
        if !self.enabled { return; }
        if self.scope != scope || self.last_now.is_some_and(|at| now < at) {
            self.reset_scope(now);
            self.scope = scope;
        }
        self.last_now = Some(now);
        self.samples.retain(|sample| now.checked_duration_since(sample.received)
            .is_some_and(|age| age < HISTORY_WINDOW));
        if self.samples.is_empty() { self.frozen_failure = None; }
    }
    // Called only for a confirmed error exit of the previously owned launcher,
    // before the caller drops that owner. Scope, path and age are revalidated;
    // never add a new observation, and never extend the original row lifetime.
    pub(super) fn freeze_confirmed_failure(&mut self, now: Instant, scope: u64,
        driver: Option<DriverSample>, code: Option<crate::diagnostic::Code>) {
        if !self.retain_on_failure() || self.scope != Some(scope) {
            self.reset_scope(now); return;
        }
        self.reconcile_for_copy(now,Some(scope),driver);
        if self.scope != Some(scope) || !self.has_samples() { self.reset_scope(now);return; }
        self.scope = None;
        self.frozen_failure = Some(code);
    }
    pub(super) fn observe(&mut self, now: Instant, scope: Option<u64>, driver: Option<DriverSample>) {
        self.reconcile(now, scope);
        if !self.enabled || scope.is_none() { return; }
        let Some(mut sample) = driver.and_then(|sample| sample.fresh_pc_observation_at(now,self.floor)) else { return; };
        // Never import a cached poll from before consent/owner/route change.
        if self.floor.is_some_and(|at| sample.received <= at)
            || self.last_seen.is_some_and(|at| sample.received <= at) { return; }
        self.last_seen = Some(sample.received);
        if let Some(path) = sample.path {
            if self.last_path.is_some_and(|old| old != path) {
                // Known native/fallback switch starts a new evidence segment.
                // Unknown path alone is not proof of a switch.
                self.samples.clear();
                // The new route itself is observed at receipt; its earlier
                // publication window is not proven to belong to the new segment.
                self.floor = Some(sample.received);
                sample.publication_rate_millifps = None;
            }
            self.last_path = Some(path);
        }
        if self.samples.back().is_some_and(|last| sample.received.duration_since(last.received) < HISTORY_INTERVAL) {
            return;
        }
        if self.samples.len() == HISTORY_CAP { self.samples.pop_front(); }
        self.samples.push_back(sample);
    }
    // A newer shared poll may have changed route between painting and copying.
    // Reconcile it without retaining another sample or renewing the cadence.
    pub(super) fn reconcile_for_copy(&mut self, now: Instant, scope: Option<u64>, driver: Option<DriverSample>) {
        self.reconcile(now, scope);
        if !self.enabled || scope.is_none() { return; }
        if let Some(sample) = driver.and_then(|sample| sample.fresh_pc_observation_at(now,self.floor)) {
            if self.last_seen.is_some_and(|at| sample.received > at)
                && self.last_path.zip(sample.path).is_some_and(|(old, new)| old != new) {
                self.reset_scope(now);
                self.scope = scope;
            }
        }
    }
    // Reconcile and expire on the deliberate click, without another capture.
    pub(super) fn json(&mut self, now: Instant, scope: Option<u64>, driver: Option<DriverSample>) -> Option<String> {
        self.reconcile_for_copy(now, scope, driver);
        if (scope.is_none() && !self.frozen()) || !self.has_samples() { return None; }
        let observations = self.samples.iter().map(|sample| {
            let age = now.saturating_duration_since(sample.received).as_millis();
            let path = match sample.path {
                Some(FrameDeliveryPath::NativeGpu) => "\"native_gpu\"",
                Some(FrameDeliveryPath::FFmpeg) => "\"ffmpeg\"",
                None => "null",
            };
            let rate = sample.publication_rate_millifps.map(|v| v.to_string()).unwrap_or_else(|| "null".into());
            format!("{{\"age_ms\":{age},\"delivery_path\":{path},\"publication_rate_millifps\":{rate}}}")
        }).collect::<Vec<_>>().join(",");
        if let Some(code)=self.frozen_failure {
            let diagnostic=code.map(|c|format!("{{\"id\":{},\"symbol\":\"{}\"}}",c.id(),c.symbol())).unwrap_or_else(||"null".into());
            Some(format!("{{\"schema_version\":1,\"scope\":\"pc_history_after_confirmed_failure\",\"max_window_ms\":60000,\"terminal_diagnostic\":{diagnostic},\"observations\":[{observations}]}}"))
        }else{
            Some(format!("{{\"schema_version\":1,\"scope\":\"pc_history\",\"max_window_ms\":60000,\"observations\":[{observations}]}}"))
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HistoryAction { None, SetEnabled(bool), SetRetainOnFailure(bool), Copy }
// Rendering does not collect or copy. The caller reconciles current scope and
// handles these explicit actions, rechecking it before clipboard output.
pub(super) fn history_controls(ui: &mut egui::Ui, allowed: bool, en: bool, history: &PcHistory) -> HistoryAction {
    let mut selected = history.enabled();
    let changed = ui.add_enabled(allowed, egui::Checkbox::new(&mut selected, Text::DiagnosticHistoryEnable.get(en)))
        .on_hover_text(Text::DiagnosticHistoryHint.get(en)).changed();
    let mut retain=history.retain_on_failure();
    let retain_changed=ui.add_enabled(allowed && !changed && history.enabled(),egui::Checkbox::new(&mut retain,Text::DiagnosticHistoryRetain.get(en)))
        .on_hover_text(Text::DiagnosticHistoryRetainHint.get(en)).changed();
    if history.frozen(){ui.label(Text::DiagnosticHistoryFrozen.get(en));}
    let copied = ui.add_enabled(allowed && !changed && !retain_changed && history.has_samples(),
        egui::Button::new(Text::DiagnosticHistoryCopy.get(en)))
        .on_hover_text(Text::DiagnosticHistoryHint.get(en)).clicked();
    if changed { HistoryAction::SetEnabled(selected) }
    else if retain_changed {HistoryAction::SetRetainOnFailure(retain)}
    else if copied { HistoryAction::Copy }
    else { HistoryAction::None }
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::{cell::Cell,time::Duration};
    const NATIVE:&str = "GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS=0;PHONE_IP=192.0.2.3;SECRET=private sentinel";
    const FALLBACK:&str = "GPU_NATIVE_ACTIVE=0;PIPE_SCENE_FPS_MILLI=60000;PIPE_AGE_MS=0";
    fn poll(at:Instant, fields:&str)->Option<DriverSample> { Some(DriverSample::parse(fields,at)) }

    #[test]fn binding_evidence_is_fresh_typed_and_identifier_free(){
        let at=Instant::now();let later=at+Duration::from_secs(2);
        assert_eq!(BindingEvidence::observe(true,false,Some((at,true)),at),BindingEvidence::Bound);
        assert_eq!(BindingEvidence::observe(true,false,Some((at,false)),later),BindingEvidence::Unbound);
        assert_eq!(BindingEvidence::observe(true,false,Some((at,true)),later+Duration::from_nanos(1)),BindingEvidence::Unknown);
        assert_eq!(BindingEvidence::observe(true,false,Some((later,true)),at),BindingEvidence::Unknown);
        assert_eq!(BindingEvidence::observe(false,true,Some((at,true)),at),BindingEvidence::Unknown);
        assert_eq!(BindingEvidence::observe(true,true,Some((at,true)),at),BindingEvidence::Inconsistent);
        assert_eq!(BindingEvidence::observe(true,false,None,at),BindingEvidence::Unknown);
        for evidence in [BindingEvidence::Unknown,BindingEvidence::Bound,BindingEvidence::Unbound,BindingEvidence::Inconsistent] {
            let json=Snapshot::capture(None,None,None,None,None,at,0).with_binding_evidence(evidence).json();
            assert!(json.contains(&format!("\"phone_binding_evidence\":\"{}\"",evidence.name())));
            for private in ["PHONE_IP","192.0.2.","serial","epoch","token","timestamp"] {assert!(!json.contains(private));}
        }
    }

    #[test]fn exclusive_handoff_export_is_typed_and_does_not_claim_manual_proof(){
        use crate::exclusive_retirement::HandoffView::*;
        for (view,name) in [(Idle,"not_requested"),(Pending,"pending"),(Verified,"verified_retirement"),(Unconfirmed,"unconfirmed"),(ManualAcknowledged,"manual_acknowledged")]{
            let json=Snapshot::capture(None,None,None,None,None,Instant::now(),0).with_exclusive_handoff(view).json();
            assert!(json.contains(&format!("\"exclusive_primary_retirement\":\"{name}\"")));
            for private in ["serial","nonce","token","timestamp"]{assert!(!json.contains(private));}
        }
    }

    #[test]fn history_opt_in_fresh_unique_poll_cadence_and_whitelist() {
        let base=Instant::now();let at=|ms|base+Duration::from_millis(ms);
        let mut h=PcHistory::default();
        h.observe(at(0),Some(17),poll(at(0),NATIVE));
        assert!(!h.enabled());assert!(h.json(at(0),Some(17),None).is_none());
        h.set_enabled(true,at(0));h.reconcile(at(0),Some(17));
        h.observe(at(1),Some(17),poll(at(0),NATIVE)); // pre-consent cached receipt
        h.observe(at(2),Some(17),poll(at(2),NATIVE));
        h.observe(at(500),Some(17),poll(at(2),NATIVE)); // cached render
        h.observe(at(800),Some(17),poll(at(799),NATIVE)); // too soon
        h.observe(at(1100),Some(17),poll(at(799),NATIVE)); // cached throttled poll
        h.observe(at(1200),Some(17),poll(at(1200),NATIVE));
        h.observe(at(3000),Some(17),poll(at(2000),NATIVE)); // exact stale boundary
        h.observe(at(3001),Some(17),poll(at(3002),NATIVE)); // future
        h.observe(at(3500),Some(17),None); // no reply, no invented reading
        h.observe(at(4000),Some(17),poll(at(4000),"GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=241000;GPU_NATIVE_AGE_MS=0"));
        h.observe(at(5000),Some(17),poll(at(5000),"SECRET=private sentinel"));
        let report=h.json(at(5100),Some(17),None).unwrap();
        assert_eq!(report,concat!(
            "{\"schema_version\":1,\"scope\":\"pc_history\",\"max_window_ms\":60000,\"observations\":[",
            "{\"age_ms\":5098,\"delivery_path\":\"native_gpu\",\"publication_rate_millifps\":119150},",
            "{\"age_ms\":3900,\"delivery_path\":\"native_gpu\",\"publication_rate_millifps\":119150},",
            "{\"age_ms\":1100,\"delivery_path\":\"native_gpu\",\"publication_rate_millifps\":null},",
            "{\"age_ms\":100,\"delivery_path\":null,\"publication_rate_millifps\":null}]}"));
        for forbidden in ["private sentinel","192.0.2.3","PHONE_IP","revision","timestamp","identity"] {
            assert!(!report.contains(forbidden));
        }
        assert_eq!(h.samples.len(),4);
        assert_eq!(h.json(at(5100),Some(17),poll(at(5100),NATIVE)),Some(report)); // click doesn't collect
    }

    #[test]fn history_source_rate_must_follow_current_consent_and_route_floor() {
        let base=Instant::now();let at=|ms|base+Duration::from_millis(ms);
        let mut h=PcHistory::default();h.set_enabled(true,at(100));h.reconcile(at(100),Some(1));
        // Fresh STAT, but reported publication source predates the opt-in floor.
        h.observe(at(200),Some(1),poll(at(200),"GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS=100"));
        assert_eq!(h.samples[0].path,Some(FrameDeliveryPath::NativeGpu));
        assert_eq!(h.samples[0].publication_rate_millifps,None);
        h.observe(at(1200),Some(1),poll(at(1200),NATIVE));assert_eq!(h.samples[1].publication_rate_millifps,Some(119150));
        h.observe(at(1300),Some(1),poll(at(1300),FALLBACK));assert_eq!(h.samples.len(),1);
        h.observe(at(2300),Some(1),poll(at(2300),"GPU_NATIVE_ACTIVE=0;PIPE_SCENE_FPS_MILLI=60000;PIPE_AGE_MS=999"));
        assert_eq!(h.samples[1].publication_rate_millifps,None); // quantization fence exactly equals floor
        h.observe(at(3300),Some(1),poll(at(3300),FALLBACK));assert_eq!(h.samples[2].publication_rate_millifps,Some(60000));
    }

    #[test]fn history_cap_and_exact_expiry_without_backfill() {
        let base=Instant::now();let at=|s|base+Duration::from_secs(s);
        let mut h=PcHistory::default();h.set_enabled(true,base);h.reconcile(base,Some(1));
        for second in 1..=61 {
            h.observe(at(second),Some(1),poll(at(second),NATIVE));
            assert!(h.samples.len()<=HISTORY_CAP);
        }
        assert_eq!(h.samples.len(),60);assert_eq!(h.samples.front().unwrap().received,at(2));
        h.reconcile(at(62),Some(1));assert_eq!(h.samples.len(),59);assert_eq!(h.samples.front().unwrap().received,at(3));
        assert!(h.json(at(121),Some(1),None).is_none());
        h.observe(at(150),Some(1),poll(at(150),NATIVE));assert_eq!(h.samples.len(),1);
    }

    #[test]fn history_final_copy_fence_rejects_partially_expired_candidate() {
        let base=Instant::now();let at=|ms|base+Duration::from_millis(ms);
        let mut h=PcHistory::default();h.set_enabled(true,base);h.reconcile(base,Some(1));
        h.observe(at(1000),Some(1),poll(at(1000),NATIVE));
        h.observe(at(2000),Some(1),poll(at(2000),NATIVE));
        let candidate=h.json(at(60999),Some(1),None).unwrap();
        assert_eq!(candidate.matches("age_ms").count(),2);
        let fence=h.copy_fence();assert_eq!(fence,Some((at(1000),2)));
        h.reconcile_for_copy(at(61000),Some(1),None); // first row exactly expires
        assert!(h.has_samples());assert_ne!(h.copy_fence(),fence);
        let retry=h.json(at(61000),Some(1),None).unwrap();
        assert_eq!(retry.matches("age_ms").count(),1);
        assert_eq!(h.copy_fence(),Some((at(2000),1)));
        h.reconcile_for_copy(at(61001),Some(1),None);assert_eq!(h.copy_fence(),Some((at(2000),1)));
    }

    #[test]fn history_owner_revision_route_copy_fence_regression_and_opt_out() {
        let base=Instant::now();let at=|ms|base+Duration::from_millis(ms);
        let mut h=PcHistory::default();h.set_enabled(true,base);h.reconcile(base,Some(1));
        h.observe(at(1),Some(1),poll(at(1),NATIVE));
        h.observe(at(500),Some(1),poll(at(500),FALLBACK));
        assert_eq!(h.samples.len(),1);assert_eq!(h.samples[0].path,Some(FrameDeliveryPath::FFmpeg));
        assert_eq!(h.samples[0].publication_rate_millifps,None); // new route's earlier window unknown
        h.observe(at(1500),Some(1),poll(at(1500),"")); // unknown not a route switch
        assert_eq!(h.samples.len(),2);
        // A newer observed route at click clears old evidence without collecting it.
        assert!(h.json(at(1600),Some(1),poll(at(1600),NATIVE)).is_none());
        h.observe(at(1700),Some(1),poll(at(1700),NATIVE));assert_eq!(h.samples.len(),1);
        h.observe(at(1800),Some(2),poll(at(1700),NATIVE));assert!(!h.has_samples());
        h.observe(at(1900),Some(2),poll(at(1900),NATIVE));assert!(h.has_samples());
        // Simulate owner ending between candidate serialization and the final
        // publication check: the final scope is None and no samples remain.
        assert!(h.json(at(1950),Some(2),None).is_some());
        h.reconcile_for_copy(at(2000),None,None);assert!(!h.has_samples());
        assert!(h.json(at(2000),None,None).is_none());assert!(h.enabled());
        h.observe(at(2100),Some(2),poll(at(1900),NATIVE));assert!(!h.has_samples());
        h.observe(at(2200),Some(2),poll(at(2200),NATIVE));assert!(h.has_samples());
        h.reset_scope(at(2300)); // explicit new owner even same revision
        h.observe(at(2400),Some(2),poll(at(2200),NATIVE));assert!(!h.has_samples());
        h.observe(at(2500),Some(2),poll(at(2500),NATIVE));assert!(h.has_samples());
        h.reconcile(at(2000),Some(2));assert!(!h.has_samples()); // clock regression
        h.observe(at(2500),Some(2),poll(at(2500),NATIVE));assert!(!h.has_samples()); // old receipt cannot revive
        h.observe(at(2600),Some(2),poll(at(2600),NATIVE));assert!(h.has_samples());
        h.set_enabled(false,at(2700));assert!(!h.enabled());assert!(h.samples.is_empty());
        h.observe(at(2800),Some(2),poll(at(2800),NATIVE));assert!(h.json(at(2800),Some(2),None).is_none());
    }

    #[test]fn separately_enabled_confirmed_failure_retains_only_current_redacted_rows() {
        use crate::diagnostic::Code;
        let base=Instant::now();let at=|ms|base+Duration::from_millis(ms);
        let mut h=PcHistory::default();h.set_enabled(true,base);h.reconcile(base,Some(7));
        h.observe(at(100),Some(7),poll(at(100),NATIVE));
        h.freeze_confirmed_failure(at(200),7,None,Some(Code::DeviceRemoved));
        assert!(!h.has_samples()); // basic PC history never freezes
        h.reconcile(at(300),Some(7));h.observe(at(400),Some(7),poll(at(400),NATIVE));
        h.set_retain_on_failure(true,at(500));h.reconcile(at(500),Some(7));
        assert!(!h.has_samples()); // separate consent discards earlier observations
        h.observe(at(600),Some(7),poll(at(600),NATIVE));
        h.observe(at(1600),Some(7),poll(at(1600),NATIVE));
        h.freeze_confirmed_failure(at(1700),7,None,Some(Code::DeviceRemoved));
        assert!(h.frozen());
        h.observe(at(2000),None,poll(at(2000),FALLBACK)); // no new owner/collection
        let json=h.json(at(2000),None,None).unwrap();
        assert!(json.contains("\"scope\":\"pc_history_after_confirmed_failure\""));
        assert!(json.contains("\"terminal_diagnostic\":{\"id\":202,\"symbol\":\"DEVICE_REMOVED\"}"));
        assert_eq!(json.matches("age_ms").count(),2);
        assert!(!json.contains("private sentinel")&&!json.contains("192.0.2.3"));
        assert!(h.json(at(60600),None,None).unwrap().matches("age_ms").count()==1);
        assert!(h.json(at(61600),None,None).is_none()); // exact original row expiry
        h.reconcile(at(62000),Some(8));h.observe(at(62100),Some(8),poll(at(62100),NATIVE));
        h.freeze_confirmed_failure(at(62200),9,None,None);assert!(!h.has_samples()); // wrong revision
        h.reconcile(at(62300),Some(8));h.observe(at(62400),Some(8),poll(at(62400),NATIVE));
        h.freeze_confirmed_failure(at(62500),8,poll(at(62500),FALLBACK),None);assert!(!h.has_samples()); // route changed
        h.reconcile(at(62600),Some(8));h.observe(at(62700),Some(8),poll(at(62700),NATIVE));
        h.freeze_confirmed_failure(at(62800),8,None,None);assert!(h.frozen());
        assert!(h.json(at(62799),None,None).is_none()); // rollback retires frozen evidence
        h.reconcile(at(63000),Some(8));h.observe(at(63100),Some(8),poll(at(63100),NATIVE));
        h.freeze_confirmed_failure(at(63200),8,None,None);assert!(h.frozen());
        h.reconcile(at(63300),Some(9));assert!(!h.has_samples()); // new owner
        h.observe(at(63400),Some(9),poll(at(63400),NATIVE));h.freeze_confirmed_failure(at(63500),9,None,None);assert!(h.frozen());
        h.set_retain_on_failure(false,at(63600));assert!(!h.has_samples());
    }

    #[test]fn history_controls_require_enabled_explicit_clicks() {
        let ctx=egui::Context::default();let action=Cell::new(HistoryAction::None);
        let mut h=PcHistory::default();let base=Instant::now();
        let draw=|allowed,history:&PcHistory,events|{
            let out=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(400.,200.))),events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|action.set(history_controls(ui,allowed,true,history)));
            });
            assert!(out.platform_output.copied_text.is_empty()); // no clipboard inside rendering
            (out,action.get())
        };
        let position=|out:&egui::FullOutput,label:Text|out.shapes.iter().find_map(|s|match &s.shape{
            egui::Shape::Text(text) if text.galley.text()==label.get(true)=>Some(text.visual_bounding_rect().center()),
            _=>None,
        }).expect("history control visible");
        let click=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let (out,act)=draw(false,&h,vec![]);assert_eq!(act,HistoryAction::None);
        let pos=position(&out,Text::DiagnosticHistoryEnable);
        assert_eq!(draw(false,&h,vec![egui::Event::PointerMoved(pos),click(pos,true)]).1,HistoryAction::None);
        assert_eq!(draw(false,&h,vec![click(pos,false)]).1,HistoryAction::None);
        let (out,_)=draw(true,&h,vec![]);let pos=position(&out,Text::DiagnosticHistoryEnable);
        assert_eq!(draw(true,&h,vec![egui::Event::PointerMoved(pos),click(pos,true)]).1,HistoryAction::None);
        assert_eq!(draw(true,&h,vec![click(pos,false)]).1,HistoryAction::SetEnabled(true));
        h.set_enabled(true,base);h.reconcile(base,Some(1));
        let (out,_)=draw(true,&h,vec![]);let pos=position(&out,Text::DiagnosticHistoryCopy);
        assert_eq!(draw(true,&h,vec![egui::Event::PointerMoved(pos),click(pos,true)]).1,HistoryAction::None);
        assert_eq!(draw(true,&h,vec![click(pos,false)]).1,HistoryAction::None); // empty disabled
        let now=base+Duration::from_millis(1);h.observe(now,Some(1),poll(now,NATIVE));
        let (out,_)=draw(true,&h,vec![]);let pos=position(&out,Text::DiagnosticHistoryCopy);
        assert_eq!(draw(true,&h,vec![egui::Event::PointerMoved(pos),click(pos,true)]).1,HistoryAction::None);
        assert_eq!(draw(true,&h,vec![click(pos,false)]).1,HistoryAction::Copy);
        assert!(h.json(now,Some(1),None).is_some());
    }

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
            "\"pc\":{\"delivery_path\":\"native_gpu\",\"publication_rate_millifps\":119150,\"owned_native_stages\":{\"samples\":2,\"publication_to_encode_entry_p95_us\":1,\"encode_entry_to_lock_p95_us\":2,\"lock_to_local_tcp_send_p95_us\":3,\"pc_total_p95_us\":5},\"last_native_adapter_failure\":null},",
            "\"phone_decoder_activity\":{\"route\":\"loopback_sender_unverified\",\"interval_ms\":2000,\"queued_unit\":\"vcl_nal\",\"queued\":20,\"input_timeouts\":1,\"input_too_large\":0,\"decoded_ready\":10,\"coalesced\":2,\"surface_submissions\":8},",
            "\"depth_coverage\":{\"valid_percent_3x3\":[90,80,70,60,50,40,30,20,10],\"edge_mask\":6,\"not_safety_boundary\":true},\"phone_rotation_source_last_reported\":\"game\",\"phone_binding_evidence\":\"unknown\",\"exclusive_primary_retirement\":\"not_requested\"}"));
        stage.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 100 3 4 END_DROPS",100);
        let extended=DecoderActivity::parse_modern("STAT:DEC_ACTIVITY_V1=4,2,100,2000,1,0,20,1,0,12,2,8;DEC_STALE_PTS_V1=4,2,2",now,now);
        let extended_text=Snapshot::capture(Some(&outcome),Some(driver),Some(&stage),extended,Some(RotationSource::Game),now,100).json();
        assert!(extended_text.contains("\"surface_submissions\":8,\"stale_pts_dropped\":2}"));
        assert!(extended_text.contains("\"native_source_age_drops\":{\"before_encode\":3,\"before_send\":4}"));
        assert!(!extended_text.contains("native_source_age_recent"));
        stage.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 2 1100 6 7 END_DROPS",1100);
        let recent=Snapshot::capture(Some(&outcome),Some(driver),Some(&stage),extended,None,now,1100).json();
        assert!(recent.contains("\"native_source_age_recent\":{\"before_encode\":3,\"before_send\":3,\"interval_ms\":1000}"));
        assert!(!text.contains("stale_pts_dropped")&&!recent.contains("generation")&&!recent.contains("timestamp"));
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
    #[test]fn payload_snapshot_keeps_only_owned_current_aggregates(){
        let now=Instant::now();let owner=stage_telemetry::Session::default();
        let outcome=Outcome{operation:Operation::Start,status:Status::Started,detail:"private raw message".into(),diagnostic:None};
        let driver=DriverSample::parse("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=60000;GPU_NATIVE_AGE_MS=0",now);
        let fallback=DriverSample::parse("GPU_NATIVE_ACTIVE=0;PIPE_SCENE_FPS_MILLI=60000;PIPE_AGE_MS=0",now);
        owner.record("VRFUSION_STAGE_OWNER_V1 ff 2",2000);
        owner.record("VRFUSION_STAGE_RATE_V1 ff 2 1 2000 1000 2 250000 END_RATE",2000);
        let phone=DecoderActivity::parse_modern("STAT:DEC_ACTIVITY_V1=4,1,100,2000,0,1,20,1,0,12,2,8;DEC_INPUT_BYTES_V1=4,1,375000",now,now);
        let current=Snapshot::capture(Some(&outcome),Some(driver),Some(&owner),phone,None,now,2000).json();
        assert!(current.contains("\"native_encoded_payload\":{\"interval_ms\":1000,\"complete_aus\":2,\"bytes\":250000}"));
        assert!(current.contains("\"input_payload_bytes\":375000"));
        for forbidden in ["generation","timestamp","private raw message","DEC_INPUT_BYTES","END_RATE"]{assert!(!current.contains(forbidden));}
        let raw=Snapshot::capture(Some(&outcome),Some(fallback),Some(&owner),phone,None,now,2000).json();
        assert!(!raw.contains("native_encoded_payload")&&raw.contains("input_payload_bytes"));
        let unowned=Snapshot::capture(None,Some(driver),Some(&owner),phone,None,now,2000).json();
        assert!(!unowned.contains("native_encoded_payload")&&!unowned.contains("input_payload_bytes"));
        let stale=Snapshot::capture(Some(&outcome),Some(driver),Some(&owner),phone,None,now+Duration::from_secs(5),7000).json();
        assert!(!stale.contains("native_encoded_payload")&&!stale.contains("input_payload_bytes"));
        owner.finish(stage_telemetry::OwnedExit::Clean);
        let ended=Snapshot::capture(Some(&outcome),Some(driver),Some(&owner),phone,None,now,7000).json();
        assert!(!ended.contains("native_encoded_payload")&&!ended.contains("input_payload_bytes"));
    }
    #[test]fn diagnostic_copy_cannot_revive_retired_native_stage_on_clock_rollback(){
        let now=Instant::now();let owner=stage_telemetry::Session::default();
        let outcome=Outcome{operation:Operation::Start,status:Status::Started,detail:"private raw message".into(),diagnostic:None};
        let driver=DriverSample::parse("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=60000;GPU_NATIVE_AGE_MS=0",now);
        owner.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        owner.record("VRFUSION_STAGE_V1 ff 2 1 1 100 1 2 3 6",100);
        let copy=|clock|Snapshot::capture_with_clock(Some(&outcome),Some(driver),Some(&owner),None,None,now,||clock).json();
        assert!(copy(100).contains("\"owned_native_stages\":{\"samples\":1"));
        assert!(copy(2600).contains("\"owned_native_stages\":null"));
        let rollback=copy(101);
        assert!(rollback.contains("\"owned_native_stages\":null"));
        assert!(rollback.contains("\"delivery_path\":\"native_gpu\""));
        assert!(!rollback.contains("private raw message"));
    }
    #[test]fn adapter_failure_is_fixed_enum_and_owned_independent_of_path(){
        let now=Instant::now();
        let outcome=Outcome{operation:Operation::Start,status:Status::Started,detail:"private".into(),diagnostic:None};
        let owner=stage_telemetry::Session::default();
        owner.record("VRFUSION_ADAPTER_V1 1 0 END_ADAPTER",100);
        owner.record("VRFUSION_ADAPTER_V1 2 201 END_ADAPTER",100);
        let text=Snapshot::capture(Some(&outcome),None,Some(&owner),None,None,now,100).json();
        assert!(text.contains("\"delivery_path\":null"));
        assert!(text.contains("\"last_native_adapter_failure\":{\"id\":201,\"symbol\":\"ADAPTER_LUID_MISMATCH\"}"));
        assert!(!text.contains("private"));
        let unowned=Snapshot::capture(None,None,Some(&owner),None,None,now,100).json();
        assert!(unowned.contains("\"last_native_adapter_failure\":null"));
        owner.retire_stdout();
        let retired=Snapshot::capture(Some(&outcome),None,Some(&owner),None,None,now,100).json();
        assert!(retired.contains("\"last_native_adapter_failure\":null"));
    }
    #[test]fn fallback_and_unowned_snapshot_do_not_claim_native_data(){
        let now=Instant::now();
        let stage=stage_telemetry::Session::default();
        stage.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        stage.record("VRFUSION_STAGE_V1 ff 2 3 2 100 1 2 3 5",100);
        assert!(stage.snapshot(100).is_some());
        let phone=DecoderActivity::parse_modern("STAT:DEC_ACTIVITY_V1=4,1,100,2000,0,1,20,1,0,10,2,8",now,now);
        let accepted=Outcome{operation:Operation::Start,status:Status::Started,detail:String::new(),diagnostic:None};
        let raw_pipe=DriverSample::parse("GPU_NATIVE_ACTIVE=0;PIPE_SCENE_FPS_MILLI=60000;PIPE_AGE_MS=0;PIPE_STALE_DROPS=3",now);
        let fallback=Snapshot::capture(Some(&accepted),Some(raw_pipe),Some(&stage),phone,Some(RotationSource::Fused),now,100).json();
        assert!(fallback.contains("\"delivery_path\":\"ffmpeg\",\"publication_rate_millifps\":60000,\"owned_native_stages\":null"));
        assert!(fallback.contains("\"phone_decoder_activity\":{\"route\":\"selected_lan_route\",\"interval_ms\":2000"));
        assert!(fallback.contains("\"raw_stale_scene_drops\":3"));
        assert!(fallback.contains("\"phone_rotation_source_last_reported\":\"fused\""));
        let external=Outcome{operation:Operation::Start,status:Status::AlreadyRunning,detail:String::new(),diagnostic:None};
        let impossible_rate=DriverSample::parse("GPU_NATIVE_ACTIVE=0;PIPE_SCENE_FPS_MILLI=241000;PIPE_AGE_MS=0",now);
        let unknown=Snapshot::capture(Some(&external),Some(impossible_rate),Some(&stage),phone,None,now,100).json();
        assert!(unknown.contains("\"status\":\"already_running\""));
        assert!(unknown.contains("\"delivery_path\":\"ffmpeg\",\"publication_rate_millifps\":null,\"owned_native_stages\":null"));
        assert!(unknown.contains("\"phone_decoder_activity\":null"));
    }
    #[test] fn preflight_copy_requires_focus_and_current_click_receipt(){
        let ctx=egui::Context::default();let calls=Cell::new(0);
        let at=Cell::new(egui::Pos2::ZERO);
        let draw=|enabled,focused,events,available|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(400.,200.))),
            focused,events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    let response=copy_preflight_button(ui,enabled,true,||{
                        calls.set(calls.get()+1);
                        if available{Some(r#"{"schema_version":1}"#.into())}else{None}
                    });
                    at.set(response.rect.center());
                });
            });
        assert!(draw(true,true,vec![],true).platform_output.copied_text.is_empty());
        let pos=at.get();let click=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let press=vec![egui::Event::PointerMoved(pos),click(true)];let release=vec![click(false)];
        assert!(draw(false,true,press.clone(),true).platform_output.copied_text.is_empty());
        assert!(draw(false,true,release.clone(),true).platform_output.copied_text.is_empty());
        assert!(draw(true,false,press.clone(),true).platform_output.copied_text.is_empty());
        assert!(draw(true,false,release.clone(),true).platform_output.copied_text.is_empty());
        assert_eq!(calls.get(),0);
        draw(true,true,vec![],true);
        assert!(draw(true,true,press.clone(),true).platform_output.copied_text.is_empty());
        assert!(draw(true,true,release.clone(),false).platform_output.copied_text.is_empty()); // stale at click
        assert_eq!(calls.get(),1);
        draw(true,true,vec![],true);
        assert!(draw(true,true,press,true).platform_output.copied_text.is_empty());
        assert_eq!(draw(true,true,release,true).platform_output.copied_text,r#"{"schema_version":1}"#);
        assert_eq!(calls.get(),2);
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
