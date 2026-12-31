//! Explicit, local L3 firewall profile card. Separate from socket snapshots.
//! No automatic reads, network, automatic export or settings changes; an expired COM
//! worker still owns its slot until actual completion. Never join on UI.
use crate::firewall_preflight::{self, Display, Inbound, Profile, ProfileState, RequestState, Snapshot, Ticket, Toggle};
use crate::text::Text;
use eframe::egui;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// Keep the actual JoinHandle until its completion flag AND the terminal
// channel are observed. Dropping it on application close never joins/kills.
enum Completion {
    Thread(JoinHandle<()>),
    #[cfg(test)]
    Fake(std::sync::Arc<std::sync::atomic::AtomicBool>),
}
impl Completion {
    fn finished(&self) -> bool {
        match self {
            Self::Thread(handle) => handle.is_finished(),
            #[cfg(test)] Self::Fake(flag) => flag.load(std::sync::atomic::Ordering::Acquire),
        }
    }
}
struct Worker { result: Receiver<Snapshot>, completion: Completion }
impl Worker {
    fn terminal(&self) -> Option<Snapshot> {
        // A report may be queued before the worker has fully returned. It
        // must not free the slot or become visible merely because data arrived.
        if !self.completion.finished() { return None; }
        match self.result.try_recv() {
            Ok(value) => Some(value),
            Err(TryRecvError::Disconnected) => Some(Snapshot::Unknown),
            Err(TryRecvError::Empty) => None,
        }
    }
}
fn spawn_system() -> Option<Worker> {
    let (tx, rx) = mpsc::sync_channel(1);
    let handle = thread::Builder::new().name("vrfusion-firewall-profile".into()).spawn(move || {
        let local = firewall_preflight::system_snapshot(); // COM released on this worker before publication
        let _ = tx.send(local);
    }).ok()?;
    Some(Worker { result: rx, completion: Completion::Thread(handle) })
}

#[derive(Default)]
pub(super) struct Probe {
    state: RequestState,
    worker: Option<(Ticket, Worker)>,
    // Any observed preview/close/disabled scope suppresses old output until
    // a new explicit request. Retained worker still owns its original slot.
    publish: bool,
}
impl Probe {
    pub(super) fn suppress(&mut self) { self.publish = false; }
    fn pending(&self) -> bool { self.worker.is_some() || self.state.has_pending() }
    fn begin_frame(&mut self, enabled: bool, now: Instant) {
        if !enabled { self.suppress(); }
        if let Some(result) = self.worker.as_ref().and_then(|(_, worker)| worker.terminal()) {
            let (ticket, _worker) = self.worker.take().expect("observed exact worker");
            let admitted = if self.publish && enabled { result } else { Snapshot::Unknown };
            self.state.complete(ticket, admitted, now);
        }
        self.state.display(now); // expire even while collapsed/disabled, no OS read
    }
    fn request_with(&mut self, enabled: bool, now: Instant, spawn: impl FnOnce() -> Option<Worker>) -> bool {
        if !enabled || self.pending() { return false; }
        let Some(ticket) = self.state.begin(enabled, now) else { return false; };
        self.publish = true;
        match spawn() {
            Some(worker) => self.worker = Some((ticket, worker)),
            None => { self.state.complete(ticket, Snapshot::Unknown, now); }
        }
        true
    }
    fn display(&mut self, enabled: bool, now: Instant) -> Display {
        let value = self.state.display(now);
        if !enabled || (!self.publish && !self.pending()) { Display::Idle } else { value }
    }
    fn copy_candidate(&mut self,enabled:bool,now:Instant,shown:Snapshot)->Option<String>{
        self.begin_frame(enabled,now);
        match self.display(enabled,now){
            Display::Ready(current) if current==shown=>Some(current.sanitized_json()),
            _=>None,
        }
    }
    pub(super) fn ui(&mut self, ui: &mut egui::Ui, enabled: bool, en: bool) {
        let enabled = enabled && ui.is_enabled();
        self.begin_frame(enabled, Instant::now());
        ui.collapsing(Text::FirewallTitle.get(en), |ui| {
            self.body_with(ui, enabled, en, Instant::now(), spawn_system);
        });
        // Expiration and worker completion continue to be reconciled while
        // collapsed, without starting another read or polling OS state.
        if self.pending() { ui.ctx().request_repaint_after(Duration::from_millis(100)); }
        else if matches!(self.display(enabled, Instant::now()), Display::Ready(_)) { ui.ctx().request_repaint_after(Duration::from_secs(1)); }
    }
    // Same button/render path for actual UI and synthetic egui clicks.
    fn body_with(&mut self, ui: &mut egui::Ui, enabled: bool, en: bool, now: Instant,
                 spawn: impl FnOnce() -> Option<Worker>) -> egui::Rect {
        let enabled = enabled && ui.is_enabled();
        ui.label(Text::FirewallHint.get(en));
        let response = ui.add_enabled(enabled && !self.pending(), egui::Button::new(Text::FirewallRead.get(en)));
        if enabled && response.clicked() { self.request_with(true, now, spawn); }
        match self.display(enabled, now) {
            Display::Idle => {},
            Display::Reading => { ui.label(Text::FirewallReading.get(en)); },
            Display::Expired => {
                ui.label(Text::FirewallExpired.get(en));
                if self.pending() { ui.label(Text::FirewallStillPending.get(en)); }
            },
            Display::Ready(Snapshot::Unknown) => {
                ui.label(Text::FirewallUnknown.get(en));
                crate::diagnostic_snapshot::copy_preflight_button(ui,enabled,en,||self.copy_candidate(enabled,Instant::now(),Snapshot::Unknown));
            },
            Display::Ready(Snapshot::Observed(profiles)) => {
                for (profile, state) in Profile::ALL.into_iter().zip(profiles) {
                    let label = match profile {
                        Profile::Domain => Text::FirewallDomain,
                        Profile::Private => Text::FirewallPrivate,
                        Profile::Public => Text::FirewallPublic,
                    };
                    match state {
                        ProfileState::Inactive => { ui.label(format!("{}: {}", label.get(en), Text::FirewallInactive.get(en))); },
                        ProfileState::Active(settings) => {
                            ui.label(format!("{}: {}", label.get(en), Text::FirewallActive.get(en)));
                            ui.label(field(Text::FirewallEnabled, toggle_label(settings.enabled), en));
                            ui.label(field(Text::FirewallDefaultInbound, inbound_label(settings.default_inbound), en));
                            ui.label(field(Text::FirewallBlockAllInbound, toggle_label(settings.block_all_inbound), en));
                        }
                    }
                }
                let shown=Snapshot::Observed(profiles);
                crate::diagnostic_snapshot::copy_preflight_button(ui,enabled,en,||self.copy_candidate(enabled,Instant::now(),shown));
            }
        }
        response.rect
    }
}
fn field(name: Text, value: Text, en: bool) -> String { format!("{}: {}", name.get(en), value.get(en)) }
fn toggle_label(value: Toggle) -> Text { match value {
    Toggle::On => Text::FirewallOn, Toggle::Off => Text::FirewallOff, Toggle::Unknown => Text::FirewallUnknown,
} }
fn inbound_label(value: Inbound) -> Text { match value {
    Inbound::Allow => Text::FirewallAllow, Inbound::Block => Text::FirewallBlock, Inbound::Unknown => Text::FirewallUnknown,
} }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firewall_preflight::Settings;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    #[test] fn preflight_copy_reconciles_age_and_scope(){
        let now=Instant::now();let mut probe=Probe::default();let value=observed();
        let ticket=probe.state.begin(true,now).unwrap();probe.publish=true;
        assert!(probe.state.complete(ticket,value,now));
        assert_eq!(probe.copy_candidate(true,now,value),Some(value.sanitized_json()));
        assert!(probe.copy_candidate(true,now,Snapshot::Unknown).is_none());
        assert!(probe.copy_candidate(true,now+Duration::from_secs(30),value).is_none());
        assert!(probe.copy_candidate(true,now,value).is_none());
        let mut probe=Probe::default();let ticket=probe.state.begin(true,now).unwrap();probe.publish=true;
        assert!(probe.state.complete(ticket,value,now));
        assert!(probe.copy_candidate(false,now,value).is_none());
        assert!(probe.copy_candidate(true,now,value).is_none());
    }
    fn observed() -> Snapshot { Snapshot::Observed([
        ProfileState::Inactive,
        ProfileState::Active(Settings { enabled: Toggle::On, default_inbound: Inbound::Block, block_all_inbound: Toggle::Unknown }),
        ProfileState::Active(Settings { enabled: Toggle::Off, default_inbound: Inbound::Allow, block_all_inbound: Toggle::On }),
    ]) }
    fn fake_worker() -> (mpsc::SyncSender<Snapshot>, Arc<AtomicBool>, Worker) {
        let (tx, rx) = mpsc::sync_channel(1);
        let done = Arc::new(AtomicBool::new(false));
        (tx, done.clone(), Worker { result: rx, completion: Completion::Fake(done) })
    }
    #[test]
    fn queued_value_does_not_finish_worker_and_expired_worker_never_overlaps() {
        let start = Instant::now(); let mut probe = Probe::default();
        let (tx, done, worker) = fake_worker();
        assert!(probe.request_with(true, start, || Some(worker)));
        tx.send(observed()).unwrap();
        probe.begin_frame(true, start + Duration::from_secs(29));
        assert!(probe.pending());
        assert_eq!(probe.display(true, start + Duration::from_secs(29)), Display::Reading);
        let expiry = start + Duration::from_secs(30);
        probe.begin_frame(true, expiry);
        assert_eq!(probe.display(true, expiry), Display::Expired);
        assert!(!probe.request_with(true, expiry, || panic!("overlapping worker")));
        done.store(true, Ordering::Release);
        probe.begin_frame(true, expiry);
        assert!(!probe.pending());
        assert_eq!(probe.display(true, expiry), Display::Expired);
        assert!(probe.request_with(true, expiry, || None));
        assert_eq!(probe.display(true, expiry), Display::Ready(Snapshot::Unknown));
    }
    #[test]
    fn terminal_completion_requires_channel_and_failed_worker_is_unknown() {
        let now = Instant::now(); let mut probe = Probe::default();
        let (tx, done, worker) = fake_worker();
        assert!(probe.request_with(true, now, || Some(worker)));
        done.store(true, Ordering::Release);
        probe.begin_frame(true, now);
        assert!(probe.pending(), "no terminal channel state yet");
        drop(tx);
        probe.begin_frame(true, now);
        assert!(!probe.pending());
        assert_eq!(probe.display(true, now), Display::Ready(Snapshot::Unknown));
        let (tx, done, worker) = fake_worker();
        assert!(probe.request_with(true, now, || Some(worker)));
        drop(tx);
        probe.begin_frame(true, now);
        assert!(probe.pending(), "disconnect alone does not establish worker completion");
        done.store(true, Ordering::Release);
        probe.begin_frame(true, now);
        assert!(!probe.pending());
        assert_eq!(probe.display(true, now), Display::Ready(Snapshot::Unknown));
    }
    #[test]
    fn observed_preview_or_close_suppresses_old_output_until_new_click() {
        let now=Instant::now(); let mut probe=Probe::default();
        assert!(!probe.request_with(false,now,||panic!("preview spawn")));
        let (tx,done,worker)=fake_worker();
        assert!(probe.request_with(true,now,||Some(worker)));
        tx.send(observed()).unwrap();
        probe.begin_frame(false,now);
        assert_eq!(probe.display(false,now),Display::Idle);
        assert!(probe.pending());
        probe.begin_frame(true,now);
        assert!(!probe.request_with(true,now,||panic!("old worker still active")));
        done.store(true,Ordering::Release);
        probe.begin_frame(true,now);
        assert_eq!(probe.display(true,now),Display::Idle);
        let (tx,done,worker)=fake_worker();
        assert!(probe.request_with(true,now,||Some(worker)));
        tx.send(observed()).unwrap(); done.store(true,Ordering::Release);
        probe.begin_frame(true,now);
        assert_eq!(probe.display(true,now),Display::Ready(observed()));
        probe.begin_frame(false,now);
        probe.begin_frame(true,now);
        assert_eq!(probe.display(true,now),Display::Idle);
        let (tx,_done,worker)=fake_worker();
        assert!(probe.request_with(true,now,||Some(worker)));
        drop(probe);
        assert!(tx.send(observed()).is_err(),"closed app has no result receiver");
    }

    fn paint(probe: &mut Probe, ctx: &egui::Context, enabled: bool, en: bool, now: Instant,
             events: Vec<egui::Event>, spawn: impl FnOnce() -> Option<Worker>) -> (egui::Rect, egui::FullOutput) {
        let mut button = egui::Rect::NOTHING; let mut spawn = Some(spawn);
        let output = ctx.run(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(860.0,580.0))), events, ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                probe.begin_frame(enabled, now);
                button = probe.body_with(ui,enabled,en,now,spawn.take().unwrap());
            });
        });
        (button,output)
    }
    fn pointer(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> { vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton { pos, button:egui::PointerButton::Primary, pressed, modifiers:egui::Modifiers::NONE },
    ] }
    fn shown(output: &egui::FullOutput, value: &str) -> bool { output.shapes.iter().any(|entry| matches!(&entry.shape,egui::Shape::Text(t) if t.galley.text()==value)) }
    #[test]
    fn actual_button_pointer_click_only_enabled_once_and_bilingual_result() {
        for en in [false,true] {
            let now=Instant::now(); let mut probe=Probe::default(); let ctx=egui::Context::default();
            let (r,_)=paint(&mut probe,&ctx,false,en,now,vec![],||panic!("preview render spawned"));
            let pos=r.center();
            paint(&mut probe,&ctx,false,en,now,pointer(pos,true),||panic!("disabled press spawned"));
            paint(&mut probe,&ctx,false,en,now,pointer(pos,false),||panic!("disabled release spawned"));
            assert!(!probe.pending());
            let (r,_)=paint(&mut probe,&ctx,true,en,now,vec![],||panic!("enabled render spawned"));
            let pos=r.center();
            let (tx,done,worker)=fake_worker();
            paint(&mut probe,&ctx,true,en,now,pointer(pos,true),||panic!("press spawned before click"));
            paint(&mut probe,&ctx,true,en,now,pointer(pos,false),||Some(worker));
            assert!(probe.pending());
            tx.send(observed()).unwrap();
            paint(&mut probe,&ctx,true,en,now,pointer(pos,true),||panic!("pending press spawned"));
            let (_,out)=paint(&mut probe,&ctx,true,en,now,pointer(pos,false),||panic!("pending release spawned"));
            assert!(probe.pending());
            assert!(shown(&out,Text::FirewallReading.get(en)));
            let active=format!("{}: {}",Text::FirewallPrivate.get(en),Text::FirewallActive.get(en));
            assert!(!shown(&out,&active));
            done.store(true,Ordering::Release);
            let (_,out)=paint(&mut probe,&ctx,true,en,now,vec![],||panic!("completion render spawned"));
            assert!(!probe.pending());
            for label in [active, format!("{}: {}",Text::FirewallDomain.get(en),Text::FirewallInactive.get(en)),
                          field(Text::FirewallEnabled,Text::FirewallOn,en),
                          field(Text::FirewallDefaultInbound,Text::FirewallBlock,en),
                          field(Text::FirewallBlockAllInbound,Text::FirewallUnknown,en)] {
                assert!(shown(&out,&label),"missing localized label: {label}");
            }
            assert!(out.platform_output.copied_text.is_empty());
            let (_,out)=paint(&mut probe,&ctx,false,en,now,vec![],||panic!("preview spawned"));
            assert!(!shown(&out,&field(Text::FirewallEnabled,Text::FirewallOn,en)));
            let (_,out)=paint(&mut probe,&ctx,true,en,now,vec![],||panic!("reenable spawned"));
            assert!(!shown(&out,&field(Text::FirewallEnabled,Text::FirewallOn,en)));
        }
    }
}
