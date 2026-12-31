//! Explicit H6 diagnostic card. A stale/retired read cannot display or free
//! its worker slot until actual completion. No automatic hardware query.
use crate::text::Text;
use crate::usb_topology::{self, Relation, Snapshot};
use eframe::egui;
use std::{sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,TryRecvError}},thread::{self,JoinHandle},time::{Duration,Instant}};

const TTL: Duration = Duration::from_secs(30);
enum Completion {
    Thread(JoinHandle<()>),
    #[cfg(test)]
    Fake(std::sync::Arc<std::sync::atomic::AtomicBool>),
}
impl Completion {
    fn finished(&self)->bool { match self {
        Self::Thread(handle)=>handle.is_finished(),
        #[cfg(test)] Self::Fake(flag)=>flag.load(std::sync::atomic::Ordering::Acquire),
    }}
}
pub(super) struct Worker { rx:Receiver<Snapshot>, cancel:Arc<AtomicBool>, completion:Completion }
impl Worker {
    fn terminal(&self)->Option<Snapshot> {
        if !self.completion.finished() { return None; }
        match self.rx.try_recv() {
            Ok(value)=>Some(value), Err(TryRecvError::Disconnected)=>Some(Snapshot::Unknown), Err(TryRecvError::Empty)=>None,
        }
    }
}
fn spawn_system()->Option<Worker> {
    let (tx,rx)=mpsc::sync_channel(1);
    let cancel=Arc::new(AtomicBool::new(false));
    let worker_cancel=Arc::clone(&cancel);
    let handle=thread::Builder::new().name("vrfusion-usb-topology".into()).spawn(move||{
        let local=usb_topology::system_snapshot(&worker_cancel);
        let _=tx.send(local);
    }).ok()?;
    Some(Worker{rx,cancel,completion:Completion::Thread(handle)})
}
struct Pending { requested:Instant, admissible:bool, worker:Worker }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Display { Idle, Reading, Expired, Ready(Snapshot) }
#[derive(Default)]
pub(super) struct Probe {
    pending:Option<Pending>,
    latest:Option<(Instant,Snapshot)>,
    highwater:Option<Instant>,
    expired:bool,
}
impl Drop for Probe {
    fn drop(&mut self) {
        if let Some(pending)=self.pending.as_ref(){ pending.worker.cancel.store(true,Ordering::Release); }
    }
}
impl Probe {
    fn fresh(requested:Instant,now:Instant)->bool {
        now.checked_duration_since(requested).is_some_and(|age|age<TTL)
    }
    pub(super) fn suppress(&mut self) {
        self.latest=None;
        self.expired=false;
        if let Some(pending)=self.pending.as_mut(){pending.admissible=false;pending.worker.cancel.store(true,Ordering::Release);}
    }
    fn busy(&self)->bool { self.pending.is_some() }
    fn observe_time(&mut self,now:Instant)->bool {
        if self.highwater.is_some_and(|last|now<last) {
            if let Some(pending)=self.pending.as_mut(){pending.admissible=false;pending.worker.cancel.store(true,Ordering::Release);}
            if self.latest.take().is_some()||self.busy(){self.expired=true;}
            return false;
        }
        self.highwater=Some(now);
        if let Some(pending)=self.pending.as_mut(){
            if !Self::fresh(pending.requested,now){ pending.admissible=false; pending.worker.cancel.store(true,Ordering::Release); self.expired=true; }
        }
        if self.latest.is_some_and(|(requested,_)|!Self::fresh(requested,now)) {
            self.latest=None; self.expired=true;
        }
        true
    }
    pub(super) fn reconcile(&mut self,enabled:bool,now:Instant) {
        let clock_current=self.observe_time(now);
        if !enabled { self.suppress(); }
        // Observe actual completion AND terminal channel state. A queued
        // result, expiry or hidden card cannot permit overlap with a read.
        if let Some(value)=self.pending.as_ref().and_then(|pending|pending.worker.terminal()) {
            let pending=self.pending.take().expect("observed exact worker");
            if enabled && clock_current && pending.admissible && Self::fresh(pending.requested,now) {
                self.latest=Some((pending.requested,value));self.expired=false;
            }
        }
    }
    fn request_with(&mut self,enabled:bool,now:Instant,spawn:impl FnOnce()->Option<Worker>)->bool {
        if !self.observe_time(now)||!enabled||self.busy(){return false;}
        self.latest=None;self.expired=false;
        if let Some(worker)=spawn(){self.pending=Some(Pending{requested:now,admissible:true,worker});}
        else{self.latest=Some((now,Snapshot::Unknown));}
        true
    }
    fn display(&mut self,enabled:bool,now:Instant)->Display {
        self.observe_time(now);
        if !enabled { return Display::Idle; }
        if self.expired { return Display::Expired; }
        if let Some((_,value))=self.latest { return Display::Ready(value); }
        if self.pending.as_ref().is_some_and(|pending|pending.admissible){Display::Reading}else{Display::Idle}
    }
    #[cfg(test)]
    pub(super) fn fake_worker()->(mpsc::SyncSender<Snapshot>,Arc<AtomicBool>,Arc<AtomicBool>,Worker) {
        let (tx,rx)=mpsc::sync_channel(1);let cancel=Arc::new(AtomicBool::new(false));let done=Arc::new(AtomicBool::new(false));
        (tx,Arc::clone(&cancel),Arc::clone(&done),Worker{rx,cancel,completion:Completion::Fake(done)})
    }
    #[cfg(test)]
    pub(super) fn start_fake_for_test(&mut self,enabled:bool,now:Instant,worker:Worker)->bool {
        self.request_with(enabled,now,||Some(worker))
    }
    #[cfg(test)]
    pub(super) fn is_busy_for_test(&self)->bool { self.busy() }
    #[cfg(test)]
    pub(super) fn is_admissible_for_test(&self)->bool { self.pending.as_ref().is_some_and(|p|p.admissible) }
    #[cfg(test)]
    pub(super) fn latest_for_test(&self)->Option<Snapshot> { self.latest.map(|(_,value)|value) }
    fn copy_candidate(&mut self,enabled:bool,now:Instant,shown:Snapshot)->Option<String>{
        self.reconcile(enabled,now);
        match self.display(enabled,now){
            Display::Ready(current) if current==shown=>current.sanitized_json(),
            _=>None,
        }
    }
    pub(super) fn ui(&mut self,ui:&mut egui::Ui,enabled:bool,en:bool,copy_guard:impl Fn()->bool) {
        let enabled=enabled&&ui.is_enabled();
        self.reconcile(enabled,Instant::now());
        self.body_with(ui,enabled,en,Instant::now(),spawn_system,copy_guard);
        if self.busy(){ui.ctx().request_repaint_after(Duration::from_millis(100));}
        else if matches!(self.display(enabled,Instant::now()),Display::Ready(_)){ui.ctx().request_repaint_after(Duration::from_secs(1));}
    }
    fn body_with(&mut self,ui:&mut egui::Ui,enabled:bool,en:bool,now:Instant,spawn:impl FnOnce()->Option<Worker>,copy_guard:impl Fn()->bool)->egui::Rect {
        let enabled=enabled&&ui.is_enabled();
        ui.label(Text::UsbTopologyHint.get(en));
        let button=ui.add_enabled(enabled&&!self.busy(),egui::Button::new(Text::UsbTopologyRead.get(en)));
        if enabled&&button.clicked(){self.request_with(true,now,spawn);}
        if !enabled{ui.label(Text::UsbTopologyIdleOnly.get(en));}
        match self.display(enabled,now){
            Display::Idle=>{},
            Display::Reading=>{ui.label(Text::UsbTopologyReading.get(en));},
            Display::Expired=>{ui.label(Text::UsbTopologyExpired.get(en));},
            Display::Ready(Snapshot::Unknown)=>{
                ui.label(Text::UsbTopologyUnknown.get(en));
                crate::diagnostic_snapshot::copy_preflight_button(ui,enabled,en,||self.copy_candidate(enabled&&copy_guard(),Instant::now(),Snapshot::Unknown));
            },
            Display::Ready(Snapshot::Observed{cameras,problem_cameras,problem_codes,relation,adb_interfaces})=>{
                ui.label(format!("{}: {}",Text::UsbTopologyCameras.get(en),cameras));
                ui.label(format!("{}: {}",Text::UsbTopologyProblems.get(en),problem_cameras.map(|n|n.to_string()).unwrap_or_else(||Text::UsbTopologyUnknown.get(en).into())));
                if let Some(codes)=problem_codes {
                    if codes.failed_start_10>0 { ui.label(format!("{}: {}",Text::UsbTopologyCode10.get(en),codes.failed_start_10)); }
                    if codes.disabled_22>0 { ui.label(format!("{}: {}",Text::UsbTopologyCode22.get(en),codes.disabled_22)); }
                    if codes.failed_post_start_43>0 { ui.label(format!("{}: {}",Text::UsbTopologyCode43.get(en),codes.failed_post_start_43)); }
                    if codes.other>0 { ui.label(format!("{}: {}",Text::UsbTopologyCodeOther.get(en),codes.other)); }
                }
                let relationship=match relation{
                    Relation::Unknown=>Text::UsbTopologyUnknown,
                    Relation::SameNearestHub=>Text::UsbTopologySameHub,
                    Relation::SharedUpstreamHub=>Text::UsbTopologyAncestor,
                    Relation::SharedController=>Text::UsbTopologyController,
                    Relation::DifferentControllers=>Text::UsbTopologySeparate,
                };
                ui.label(format!("{}: {}",Text::UsbTopologyPair.get(en),relationship.get(en)));
                ui.label(format!("{}: {}",Text::UsbTopologyAdbInterfaces.get(en),adb_interfaces.map(|n|n.to_string()).unwrap_or_else(||Text::UsbTopologyUnknown.get(en).into())));
                // No attempt to match a selected ADB transport to a USB
                // devnode by VID, friendly name, parsed serial or inventory.
                ui.label(Text::UsbTopologyPhoneUnknown.get(en));
                if matches!(relation,Relation::SameNearestHub|Relation::SharedUpstreamHub|Relation::SharedController){
                    ui.label(Text::UsbTopologySharedHint.get(en));
                }
                let shown=Snapshot::Observed{cameras,problem_cameras,problem_codes,relation,adb_interfaces};
                crate::diagnostic_snapshot::copy_preflight_button(ui,enabled,en,||self.copy_candidate(enabled&&copy_guard(),Instant::now(),shown));
            },
        }
        if self.busy() && !self.pending.as_ref().is_some_and(|p|p.admissible) {
            ui.label(Text::UsbTopologyPending.get(en));
        }
        button.rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn preflight_copy_is_exact_and_rejects_stale_or_invalid_counts(){
        let now=Instant::now();let value=observed();let json=value.sanitized_json().unwrap();
        assert_eq!(json,r#"{"schema_version":1,"scope":"pc_local_preflight","kind":"usb_topology","observation":{"camera_functions":2,"problem_cameras":1,"problem_codes":{"code_10":1,"code_22":0,"code_43":0,"other":0},"relationship":"shared_upstream_hub","adb_compatible_interfaces":1,"selected_phone_mapping":"unknown"}}"#);
        assert!(Snapshot::Observed{cameras:1,problem_cameras:Some(2),problem_codes:Some(usb_topology::ProblemCounts{failed_start_10:2,..Default::default()}),relation:Relation::Unknown,adb_interfaces:None}.sanitized_json().is_none());
        assert!(Snapshot::Observed{cameras:2,problem_cameras:Some(1),problem_codes:None,relation:Relation::Unknown,adb_interfaces:None}.sanitized_json().is_none());
        let mut probe=Probe::default();probe.latest=Some((now,value));
        assert_eq!(probe.copy_candidate(true,now,value),Some(json));
        assert!(probe.copy_candidate(true,now,Snapshot::Unknown).is_none());
        assert!(probe.copy_candidate(true,now+TTL,value).is_none());
        assert!(probe.copy_candidate(true,now,value).is_none());
        let mut probe=Probe::default();probe.latest=Some((now,value));
        assert!(probe.copy_candidate(false,now,value).is_none());
        assert!(probe.copy_candidate(true,now,value).is_none());
    }
    fn observed()->Snapshot{Snapshot::Observed{cameras:2,problem_cameras:Some(1),problem_codes:Some(usb_topology::ProblemCounts{failed_start_10:1,disabled_22:0,failed_post_start_43:0,other:0}),relation:Relation::SharedUpstreamHub,adb_interfaces:Some(1)}}
    fn fake()->(mpsc::SyncSender<Snapshot>,Arc<AtomicBool>,Arc<AtomicBool>,Worker){ Probe::fake_worker() }
    #[test]
    fn expired_or_retired_worker_keeps_slot_until_actual_completion(){
        let at=Instant::now();let mut probe=Probe::default();let(tx,cancel,done,worker)=fake();
        assert!(!probe.request_with(false,at,||panic!("disabled read")));
        assert!(probe.request_with(true,at,||Some(worker)));
        tx.send(observed()).unwrap();let expiry=at+TTL;
        probe.reconcile(true,at+TTL-Duration::from_millis(1));
        assert!(!cancel.load(Ordering::Acquire));
        assert_eq!(probe.display(true,at+TTL-Duration::from_millis(1)),Display::Reading);
        probe.reconcile(true,expiry);
        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(probe.display(true,expiry),Display::Expired);
        assert!(!probe.request_with(true,expiry,||panic!("overlap")));
        done.store(true,Ordering::Release);
        probe.reconcile(true,expiry);
        assert!(!probe.busy());assert_eq!(probe.display(true,expiry),Display::Expired);
        assert!(probe.request_with(true,expiry,||None));
        assert_eq!(probe.display(true,expiry),Display::Ready(Snapshot::Unknown));
    }
    #[test]
    fn suppression_rollback_and_terminal_failure_do_not_revive_observation(){
        let at=Instant::now();let mut probe=Probe::default();let(tx,cancel,done,worker)=fake();
        assert!(probe.request_with(true,at,||Some(worker)));
        probe.reconcile(false,at);
        assert!(cancel.load(Ordering::Acquire));
        tx.send(observed()).unwrap();done.store(true,Ordering::Release);
        probe.reconcile(true,at);
        assert_eq!(probe.display(true,at),Display::Idle);
        let(tx,cancel,done,worker)=fake();assert!(probe.request_with(true,at,||Some(worker)));
        let later=at+Duration::from_secs(1);
        probe.reconcile(true,later);
        assert!(!cancel.load(Ordering::Acquire));
        probe.reconcile(true,at); // observed clock rollback invalidates pending
        assert!(cancel.load(Ordering::Acquire));
        tx.send(observed()).unwrap();done.store(true,Ordering::Release);
        probe.reconcile(true,later);
        assert_eq!(probe.display(true,later),Display::Expired);
        let(tx,_cancel,done,worker)=fake();assert!(probe.request_with(true,later,||Some(worker)));
        drop(tx);probe.reconcile(true,later);assert!(probe.busy());
        done.store(true,Ordering::Release);probe.reconcile(true,later);
        assert_eq!(probe.display(true,later),Display::Ready(Snapshot::Unknown));
    }
    #[test]
    fn age_is_from_original_request_and_hidden_result_is_cleared(){
        let at=Instant::now();let mut probe=Probe::default();let(tx,_cancel,done,worker)=fake();
        assert!(probe.request_with(true,at,||Some(worker)));
        tx.send(observed()).unwrap();done.store(true,Ordering::Release);
        let end=at+TTL-Duration::from_millis(1);probe.reconcile(true,end);
        assert_eq!(probe.display(true,end),Display::Ready(observed()));
        probe.reconcile(true,at+TTL);
        assert_eq!(probe.display(true,at+TTL),Display::Expired);
        let next=at+TTL;let(tx,_cancel,done,worker)=fake();assert!(probe.request_with(true,next,||Some(worker)));
        tx.send(observed()).unwrap();done.store(true,Ordering::Release);
        probe.reconcile(true,next);probe.reconcile(false,next);
        assert_eq!(probe.display(true,next),Display::Idle);
        // Dropping Probe with an active worker sets cooperative cancel flag.
        let(_tx,drop_cancel,_done,worker)=fake();
        {
            let mut dropped=Probe::default();
            assert!(dropped.request_with(true,next,||Some(worker)));
            assert!(!drop_cancel.load(Ordering::Acquire));
        }
        assert!(drop_cancel.load(Ordering::Acquire));
    }
    fn paint(probe:&mut Probe,ctx:&egui::Context,enabled:bool,en:bool,now:Instant,
             events:Vec<egui::Event>,spawn:impl FnOnce()->Option<Worker>)->(egui::Rect,egui::FullOutput){
        let mut button=egui::Rect::NOTHING;let mut spawn=Some(spawn);
        let output=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(900.0,720.0))),events,..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                probe.reconcile(enabled,now);
                button=probe.body_with(ui,enabled,en,now,spawn.take().unwrap(),||true);
            });
        });
        (button,output)
    }
    fn pointer(pos:egui::Pos2,pressed:bool)->Vec<egui::Event>{vec![egui::Event::PointerMoved(pos),
        egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]}
    fn shown(output:&egui::FullOutput,value:&str)->bool{
        output.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t) if t.galley.text()==value))
    }
    #[test]
    fn actual_read_button_path_is_manual_bilingual_and_never_auto_exports(){
        for en in [false,true] {
            let now=Instant::now();let mut probe=Probe::default();let ctx=egui::Context::default();
            let (r,_)=paint(&mut probe,&ctx,false,en,now,vec![],||panic!("disabled render spawned"));
            paint(&mut probe,&ctx,false,en,now,pointer(r.center(),true),||panic!("disabled press spawned"));
            paint(&mut probe,&ctx,false,en,now,pointer(r.center(),false),||panic!("disabled release spawned"));
            assert!(!probe.busy());
            let (r,_)=paint(&mut probe,&ctx,true,en,now,vec![],||panic!("manual read only"));
            let (tx,_cancel,done,worker)=fake();
            paint(&mut probe,&ctx,true,en,now,pointer(r.center(),true),||panic!("press spawned before click"));
            paint(&mut probe,&ctx,true,en,now,pointer(r.center(),false),||Some(worker));
            assert!(probe.busy());
            tx.send(observed()).unwrap();
            paint(&mut probe,&ctx,true,en,now,pointer(r.center(),true),||panic!("pending press spawned"));
            let (_,out)=paint(&mut probe,&ctx,true,en,now,pointer(r.center(),false),||panic!("pending release spawned"));
            assert!(shown(&out,Text::UsbTopologyReading.get(en)));
            let pair=format!("{}: {}",Text::UsbTopologyPair.get(en),Text::UsbTopologyAncestor.get(en));
            assert!(!shown(&out,&pair));
            done.store(true,Ordering::Release);
            let (_,out)=paint(&mut probe,&ctx,true,en,now,vec![],||panic!("completion render spawned"));
            assert!(!probe.busy());
            for label in [pair.clone(),format!("{}: 2",Text::UsbTopologyCameras.get(en)),
                format!("{}: 1",Text::UsbTopologyProblems.get(en)),
                format!("{}: 1",Text::UsbTopologyCode10.get(en)),
                format!("{}: 1",Text::UsbTopologyAdbInterfaces.get(en)),
                Text::UsbTopologyPhoneUnknown.get(en).into()] {
                assert!(shown(&out,&label),"missing localized label: {label}");
            }
            assert!(out.platform_output.copied_text.is_empty());
            let (_,out)=paint(&mut probe,&ctx,false,en,now,vec![],||panic!("disabled spawned"));
            assert!(!shown(&out,&pair));
            let (_,out)=paint(&mut probe,&ctx,true,en,now,vec![],||panic!("reenable spawned"));
            assert!(!shown(&out,&pair));
        }
    }

    #[test]
    fn incomplete_topology_uses_unknown_not_zero_or_shared_advice(){
        for en in [false,true] {
            let now=Instant::now();let mut probe=Probe::default();let ctx=egui::Context::default();
            let (tx,_cancel,done,worker)=fake();
            assert!(probe.request_with(true,now,||Some(worker)));
            tx.send(Snapshot::Observed{cameras:2,problem_cameras:None,problem_codes:None,
                relation:Relation::Unknown,adb_interfaces:None}).unwrap();
            done.store(true,Ordering::Release);
            let (_,out)=paint(&mut probe,&ctx,true,en,now,vec![],||panic!("completion render spawned"));
            let unknown=Text::UsbTopologyUnknown.get(en);
            assert!(shown(&out,&format!("{}: 2",Text::UsbTopologyCameras.get(en))));
            for field in [Text::UsbTopologyProblems,Text::UsbTopologyPair,Text::UsbTopologyAdbInterfaces] {
                assert!(shown(&out,&format!("{}: {unknown}",field.get(en))));
                assert!(!shown(&out,&format!("{}: 0",field.get(en))));
            }
            for bucket in [Text::UsbTopologyCode10,Text::UsbTopologyCode22,Text::UsbTopologyCode43,Text::UsbTopologyCodeOther] {
                let prefix=format!("{}:",bucket.get(en));
                assert!(!out.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t) if t.galley.text().starts_with(&prefix))));
            }
            assert!(shown(&out,Text::UsbTopologyPhoneUnknown.get(en)));
            assert!(!shown(&out,Text::UsbTopologySharedHint.get(en)));
            assert!(out.platform_output.copied_text.is_empty());
        }
    }

}
