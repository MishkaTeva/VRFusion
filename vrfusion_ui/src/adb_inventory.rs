//! Explicit idle-only inventory from the already running local ADB daemon.
//! Selecting an entry edits the draft only; the existing Save action owns connection.
use eframe::egui;
use crate::{adb_client::{self,Cancel,Device,Error},phone_target::exact_adb_target,Text};
use std::{net::SocketAddr,sync::{Arc,mpsc::{self,Receiver,TryRecvError}},thread::{self,JoinHandle},time::{Duration,Instant}};

const MAX_AGE:Duration=Duration::from_secs(10);
const MAX_FILTER_CHARS:usize=64;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum TargetKind { Network, Serial, Other }

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
struct Counts { total:usize, visible:usize, ready:usize, offline:usize, unauthorized:usize, other:usize }

fn target_kind(serial:&str)->TargetKind{
    if serial.parse::<SocketAddr>().is_ok() || exact_adb_target(serial).is_some_and(|(_,ip)|ip.is_some()){
        TargetKind::Network
    }else if exact_adb_target(serial).is_some_and(|(t,ip)|t==serial && ip.is_none()){
        TargetKind::Serial
    }else{
        TargetKind::Other
    }
}
fn target_badge(kind:TargetKind,en:bool)->(&'static str,egui::Color32,&'static str){
    match kind {
        TargetKind::Network=>(
            if en{"[NET]"}else{"[СЕТЬ]"},
            egui::Color32::from_rgb(96,178,245),
            if en{"Exact network endpoint"}else{"Точный сетевой адрес"},
        ),
        TargetKind::Serial=>(
            "[ID]",
            egui::Color32::from_rgb(180,188,198),
            if en{"Exact serial (transport not inferred)"}else{"Точный serial (тип подключения не определяется)"},
        ),
        TargetKind::Other=>(
            "[?]",
            egui::Color32::from_rgb(140,132,120),
            if en{"Unsupported target format"}else{"Неподдерживаемый формат адреса"},
        ),
    }
}
fn matches_filter(serial:&str,filter:&str)->bool{
    let needle=filter.trim();
    if needle.is_empty(){return true;}
    serial.to_lowercase().contains(&needle.to_lowercase())
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Status { Idle, Scanning, Ready, Unavailable, Failed, Expired, Cancelled }
struct Pending {cancel:Arc<Cancel>,rx:Receiver<Result<Vec<Device>,Error>>}

pub(super) struct Inventory {
    status:Status,
    scope:Option<String>,
    start:Option<Instant>,
    last:Option<Instant>,
    pending:Option<Pending>,
    // Cancellation revokes publication immediately, but the worker still
    // occupies its slot until the local smartsocket query actually returns.
    worker:Option<JoinHandle<()>>,
    rows:Vec<Device>,
    filter:String,
}
impl Default for Inventory {
    fn default()->Self {Self{status:Status::Idle,scope:None,start:None,last:None,pending:None,worker:None,rows:Vec::new(),filter:String::new()}}
}
impl Drop for Inventory {fn drop(&mut self){self.clear();}}

fn selectable(row:&Device)->bool {
    row.state=="device" && exact_adb_target(&row.serial).is_some_and(|(target,ip)|
        target==row.serial && (ip.is_none() || row.serial.parse::<SocketAddr>().is_ok()))
}
fn row_state(row:&Device,en:bool)->&'static str {
    match row.state.as_str(){
        "device"=>if selectable(row){Text::AdbInventoryReady.get(en)}else{Text::AdbInventoryUnsupported.get(en)},
        "unauthorized"=>Text::AuthorizeOnPhone.get(en),
        "offline"=>Text::AdbInventoryOffline.get(en),
        _=>Text::AdbInventoryUnsupported.get(en),
    }
}
impl Inventory {
    fn retire(&mut self,status:Status){
        if let Some(p)=self.pending.take(){p.cancel.cancel();}
        self.status=status;self.start=None;self.rows.clear();self.filter.clear();
    }
    pub(super) fn clear(&mut self){
        self.retire(Status::Idle);self.scope=None;self.last=None;
    }
    fn remaining(&self,now:Instant)->Option<Duration>{
        self.start.and_then(|t|now.checked_duration_since(t))
            .and_then(|age|MAX_AGE.checked_sub(age)).filter(|left|!left.is_zero())
    }
    fn cancel_scan(&mut self,scope:Option<&str>,now:Instant)->bool{
        let scanning=self.status==Status::Scanning;
        self.reconcile(scope,now);
        // A result may arrive while the user is clicking Cancel. Discard that
        // same request as well; never cancel or retain a different scope.
        if scanning && matches!(self.status,Status::Scanning|Status::Ready|Status::Unavailable|Status::Failed){
            self.retire(Status::Cancelled);return true;
        }
        false
    }
    fn reserve(&mut self,scope:&str,now:Instant)->(Arc<Cancel>,mpsc::Sender<Result<Vec<Device>,Error>>){
        debug_assert!(self.worker.is_none(),"inventory worker still owns the slot");
        self.clear();let cancel=Arc::new(Cancel::default());let(tx,rx)=mpsc::channel();
        self.status=Status::Scanning;self.scope=Some(scope.to_owned());self.start=Some(now);self.last=Some(now);
        self.pending=Some(Pending{cancel:cancel.clone(),rx});(cancel,tx)
    }
    fn can_start(&self,scope:Option<&str>)->bool{
        scope.is_some() && self.status!=Status::Scanning && self.worker.is_none()
    }
    fn start_with(&mut self,scope:&str,now:Instant,spawn:impl FnOnce(Arc<Cancel>,mpsc::Sender<Result<Vec<Device>,Error>>)->Option<JoinHandle<()>>)->bool{
        self.reconcile(Some(scope),now);
        if !self.can_start(Some(scope)){return false;}
        let(cancel,tx)=self.reserve(scope,now);
        self.worker=spawn(cancel,tx);
        if self.worker.is_none(){self.pending=None;self.status=Status::Failed;}
        true
    }
    fn start(&mut self,scope:&str,now:Instant){
        self.start_with(scope,now,|cancel,tx|thread::Builder::new().name("vrfusion-adb-inventory".into()).spawn(move||{
            let result=if Instant::now().checked_duration_since(now).is_some_and(|age|age<MAX_AGE){adb_client::devices(&cancel)}else{Err(Error::Timeout)};
            let _=tx.send(result);
        }).ok());
    }
    pub(super) fn reconcile(&mut self,scope:Option<&str>,now:Instant){
        // Reap even when hidden or retired. An enqueued result is not proof
        // that the previous worker has finished; it cannot start another scan.
        if self.worker.as_ref().is_some_and(|worker|worker.is_finished()){
            let worker=self.worker.take().expect("finished inventory worker");
            if worker.join().is_err() && self.status==Status::Scanning{
                if let Some(p)=self.pending.take(){p.cancel.cancel();}
                self.status=Status::Failed;
            }
        }
        if self.status==Status::Idle{return;}
        if scope!=self.scope.as_deref() || scope.is_none() || self.last.is_none_or(|t|now<t){
            self.clear();return;
        }
        self.last=Some(now);
        if matches!(self.status,Status::Expired|Status::Cancelled){return;}
        if self.remaining(now).is_none(){self.retire(Status::Expired);return;}
        if self.worker.is_some(){return;}
        if let Some(p)=self.pending.as_ref(){
            let result=match p.rx.try_recv(){Ok(r)=>r,Err(TryRecvError::Empty)=>return,Err(TryRecvError::Disconnected)=>Err(Error::Protocol)};
            self.pending=None;
            match result{
                Ok(rows)=>{self.rows=rows;self.rows.sort_by(|a,b|selectable(b).cmp(&selectable(a)).then(a.serial.cmp(&b.serial)));self.status=Status::Ready;}
                Err(Error::Unavailable)=>self.status=Status::Unavailable,
                Err(_)=>self.status=Status::Failed,
            }
        }
    }
    fn visible_indices(&self)->Vec<usize>{
        self.rows.iter().enumerate().filter_map(|(i,r)|matches_filter(&r.serial,&self.filter).then_some(i)).collect()
    }
    fn counts(&self,visible:usize)->Counts{
        let mut c=Counts{total:self.rows.len(),visible,..Counts::default()};
        for r in &self.rows {
            match r.state.as_str() {
                "device" if selectable(r)=>c.ready+=1,
                "offline"=>c.offline+=1,
                "unauthorized"=>c.unauthorized+=1,
                _=>c.other+=1,
            }
        }
        c
    }
    #[cfg(test)]
    fn choose(&mut self,scope:Option<&str>,now:Instant,index:usize)->Option<String>{
        self.reconcile(scope,now);
        if self.status!=Status::Ready{return None;}
        let value=self.rows.get(index).filter(|r|selectable(r))?.serial.clone();
        self.clear();Some(value)
    }
    fn choose_filtered(&mut self,scope:Option<&str>,now:Instant,index:usize,expected_serial:&str)->Option<String>{
        self.reconcile(scope,now);
        if self.status!=Status::Ready{return None;}
        let row=self.rows.get(index)?;
        if !selectable(row) || row.serial!=expected_serial || !matches_filter(&row.serial,&self.filter){
            return None;
        }
        let value=row.serial.clone();
        self.clear();Some(value)
    }
    pub(super) fn button(&mut self,ui:&mut egui::Ui,en:bool,scope:Option<&str>,now:Instant){
        self.reconcile(scope,now);
        let enabled=self.can_start(scope);
        if ui.add_enabled(enabled,egui::Button::new(Text::AdbInventoryList.get(en))).on_hover_text(Text::AdbInventoryRefresh.get(en)).clicked(){
            if let Some(scope)=scope{self.start(scope,Instant::now());}
        }
    }
    pub(super) fn ui(&mut self,ui:&mut egui::Ui,en:bool,scope:Option<&str>,now:Instant)->Option<String>{
        self.reconcile(scope,now);
        if let Some(left)=self.remaining(now){ui.ctx().request_repaint_after(left);}
        if scope.is_some() && self.worker.is_some() && self.status!=Status::Scanning{
            ui.small(if en{"Finishing the previous ADB list request…"}else{"Завершается предыдущий запрос списка ADB…"});
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        match self.status{
            Status::Idle=>return None,
            Status::Scanning=>{
                ui.ctx().request_repaint_after(Duration::from_millis(100));
                let mut cancel=false;
                ui.horizontal_wrapped(|ui|{
                    ui.spinner();ui.label(Text::AdbInventoryScanning.get(en));
                    cancel=ui.button(Text::RecipeCancel.get(en)).clicked();
                });
                if cancel {self.cancel_scan(scope,Instant::now());ui.ctx().request_repaint();}
            }
            Status::Expired=>{ui.label(if en{"Device list expired. Refresh the ADB list."}else{"Список устарел. Обнови список ADB."});}
            Status::Cancelled=>{ui.label(if en{"Device list request canceled."}else{"Запрос списка отменён."});}
            Status::Unavailable=>{ui.label(Text::AdbInventoryUnavailable.get(en));}
            Status::Failed=>{ui.label(Text::AdbInventoryFailed.get(en));}
            Status::Ready=>{
                if let Some(left)=self.remaining(now){
                    let seconds=left.as_secs()+u64::from(left.subsec_nanos()!=0);
                    ui.label(if en{format!("List valid for {seconds} s")}else{format!("Список актуален ещё {seconds} с")});
                    // Repaint at each displayed second boundary, including the
                    // exact expiry, even without mouse input.
                    let step=if left.subsec_nanos()==0{Duration::from_secs(1)}else{Duration::from_nanos(u64::from(left.subsec_nanos()))};
                    ui.ctx().request_repaint_after(step.min(left));
                }
                if self.rows.is_empty(){self.filter.clear();ui.label(Text::AdbInventoryEmpty.get(en));return None;}
                ui.label(Text::AdbInventoryHint.get(en));
                ui.horizontal_wrapped(|ui|{
                    ui.add(egui::TextEdit::singleline(&mut self.filter)
                        .id_salt("adb-inventory-filter")
                        .desired_width(160.0)
                        .char_limit(MAX_FILTER_CHARS)
                        .hint_text(if en{"Filter exact serial…"}else{"Фильтр по serial…"}));
                    if !self.filter.is_empty() && ui.small_button(if en{"Clear"}else{"Сброс"}).clicked(){
                        self.filter.clear();
                    }
                });
                let visible=self.visible_indices();
                let c=self.counts(visible.len());
                let mut summary=if en{
                    format!("Shown: {}/{} · Ready: {} · Offline: {} · Unauth: {}",c.visible,c.total,c.ready,c.offline,c.unauthorized)
                }else{
                    format!("Показано: {}/{} · Готово: {} · Офлайн: {} · Без дост.: {}",c.visible,c.total,c.ready,c.offline,c.unauthorized)
                };
                if c.other>0{
                    summary.push_str(&if en{format!(" · Other: {}",c.other)}else{format!(" · Прочее: {}",c.other)});
                }
                ui.small(summary);
                let mut selected=None;
                if visible.is_empty(){
                    ui.small(if en{"No devices match filter."}else{"По фильтру ничего не найдено."});
                }else{
                    egui::ScrollArea::vertical().id_salt("adb-inventory-rows").max_height(150.0).show(ui,|ui|{
                        for i in visible{
                            let row=&self.rows[i];
                            let (badge,badge_color,badge_tip)=target_badge(target_kind(&row.serial),en);
                            ui.push_id((i,row.serial.as_str()),|ui|{
                                ui.horizontal_wrapped(|ui|{
                                    ui.label(egui::RichText::new(badge).monospace().color(badge_color)).on_hover_text(badge_tip);
                                    let btn=egui::Button::new(egui::RichText::new(row.serial.as_str()).monospace());
                                    if ui.add_enabled(scope.is_some()&&selectable(row),btn).clicked(){
                                        selected=Some((i,row.serial.clone()));
                                    }
                                    ui.label(row_state(row,en));
                                });
                            });
                        }
                    });
                }
                if let Some((index,serial))=selected{return self.choose_filtered(scope,Instant::now(),index,&serial);}
            }
        }
        None
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn row(serial:&str,state:&str)->Device{Device{serial:serial.into(),state:state.into()}}
    #[test]
    fn only_authorized_exact_targets_are_selectable(){
        for (serial,state,expected) in [("USB_1","device",true),("192.168.1.5:5555","device",true),("192.168.1.5","device",false),("-s","device",false),("USB_1","offline",false),("USB_2","unauthorized",false),("127.0.0.1:5555","device",false),("example.local:5555","device",false)]{
            assert_eq!(selectable(&row(serial,state)),expected, "fixture {serial}/{state}");
        }
    }
    #[test]
    fn result_is_scoped_fresh_and_one_shot(){
        let now=Instant::now();let mut probe=Inventory::default();
        let(_,tx)=probe.reserve("old",now);tx.send(Ok(vec![row("USB_2","offline"),row("USB_1","device")])).unwrap();
        probe.reconcile(Some("old"),now+Duration::from_millis(100));
        assert_eq!(probe.status,Status::Ready);assert_eq!(probe.rows[0].serial,"USB_1");
        assert_eq!(probe.choose(Some("old"),now+Duration::from_millis(200),1),None);
        assert_eq!(probe.choose(Some("old"),now+Duration::from_millis(300),0).as_deref(),Some("USB_1"));
        assert_eq!(probe.choose(Some("old"),now+Duration::from_millis(400),0),None);
    }
    #[test]
    fn lost_focus_changed_draft_and_clock_rollback_cancel_pending(){
        let now=Instant::now();
        for (scope,at) in [(None,now),(Some("different"),now),(Some("old"),now-Duration::from_millis(1))]{
            let mut probe=Inventory::default();let(cancel,tx)=probe.reserve("old",now);
            probe.reconcile(scope,at);assert!(cancel.canceled());assert!(tx.send(Ok(vec![row("USB_1","device")])).is_err());
            assert_eq!(probe.status,Status::Idle);assert!(probe.rows.is_empty());
        }
    }
    #[test]
    fn expiry_keeps_feedback_but_never_selection_authority(){
        let now=Instant::now();let mut probe=Inventory::default();
        let(cancel,tx)=probe.reserve("old",now);
        probe.reconcile(Some("old"),now+MAX_AGE);
        assert_eq!(probe.status,Status::Expired);assert!(cancel.canceled());assert!(probe.rows.is_empty());
        assert!(tx.send(Ok(vec![row("USB_1","device")])).is_err());
        assert_eq!(probe.choose(Some("old"),now+MAX_AGE,0),None);
        assert_eq!(probe.status,Status::Expired);
        let fresh=now+MAX_AGE+Duration::from_secs(1);
        let(_,tx)=probe.reserve("old",fresh);tx.send(Ok(vec![row("USB_1","device")])).unwrap();
        probe.reconcile(Some("old"),fresh+Duration::from_millis(1));
        assert_eq!(probe.status,Status::Ready);
        assert_eq!(probe.remaining(fresh+MAX_AGE-Duration::from_millis(1)),Some(Duration::from_millis(1)));
        assert_eq!(probe.choose(Some("old"),fresh+MAX_AGE,0),None);
        assert_eq!(probe.status,Status::Expired);assert!(probe.rows.is_empty());
        assert_eq!(probe.remaining(fresh+MAX_AGE),None);
        probe.reconcile(Some("different"),fresh+MAX_AGE);
        assert_eq!(probe.status,Status::Idle);
    }
    #[test]
    fn cancel_retires_pending_or_racing_result_and_refresh_recovers(){
        let now=Instant::now();let mut probe=Inventory::default();
        let(cancel,tx)=probe.reserve("old",now);
        assert!(probe.cancel_scan(Some("old"),now));assert!(cancel.canceled());
        assert!(tx.send(Ok(vec![row("USB_1","device")])).is_err());
        assert_eq!(probe.choose(Some("old"),now,0),None);assert_eq!(probe.status,Status::Cancelled);
        let(_,tx)=probe.reserve("old",now);tx.send(Ok(vec![row("USB_1","device")])).unwrap();
        assert!(probe.cancel_scan(Some("old"),now));assert_eq!(probe.status,Status::Cancelled);assert!(probe.rows.is_empty());
        let(_,tx)=probe.reserve("old",now);tx.send(Ok(vec![row("USB_2","device")])).unwrap();
        assert_eq!(probe.choose(Some("old"),now,0).as_deref(),Some("USB_2"));
        let(cancel,_tx)=probe.reserve("old",now);
        assert!(!probe.cancel_scan(Some("different"),now));assert!(cancel.canceled());assert_eq!(probe.status,Status::Idle);
    }
    #[test]
    fn synthetic_reserve_retires_old_receiver_and_does_not_mix_results(){
        let now=Instant::now();let mut probe=Inventory::default();
        let(old,old_tx)=probe.reserve("old",now);let(_,new_tx)=probe.reserve("old",now+Duration::from_millis(1));
        assert!(old.canceled());assert!(old_tx.send(Ok(vec![row("OLD","device")])).is_err());
        new_tx.send(Ok(vec![row("NEW","device")])).unwrap();
        assert_eq!(probe.choose(Some("old"),now+Duration::from_millis(2),0).as_deref(),Some("NEW"));
    }
    // No ADB daemon or sockets: a controlled fixture worker proves that a
    // queued reply and actual terminal thread are distinct events.
    fn paused_worker(probe:&mut Inventory,scope:&str,at:Instant,serial:&'static str,queued_first:bool)->(Arc<Cancel>,mpsc::Sender<()>) {
        let(release_tx,release_rx)=mpsc::channel();let(started_tx,started_rx)=mpsc::channel();
        let mut token=None;
        assert!(probe.start_with(scope,at,|cancel,tx|{
            token=Some(cancel);
            Some(thread::spawn(move||{
                if queued_first{let _=tx.send(Ok(vec![row(serial,"device")]));}
                let _=started_tx.send(());
                let _=release_rx.recv();
                if !queued_first{let _=tx.send(Ok(vec![row(serial,"device")]));}
            }))
        }));
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();(token.unwrap(),release_tx)
    }
    fn wait_terminal(probe:&Inventory){
        let deadline=Instant::now()+Duration::from_secs(2);
        while !probe.worker.as_ref().unwrap().is_finished(){assert!(Instant::now()<deadline);thread::yield_now();}
    }
    #[test]
    fn queued_reply_cannot_publish_or_release_slot_before_worker_terminal(){
        let now=Instant::now();let mut probe=Inventory::default();
        let(cancel,release)=paused_worker(&mut probe,"draft",now,"USB_FIXTURE",true);
        let later=now+Duration::from_millis(1);probe.reconcile(Some("draft"),later);
        assert_eq!(probe.status,Status::Scanning);assert!(probe.rows.is_empty());
        assert_eq!(probe.choose(Some("draft"),later,0),None);
        assert!(!probe.can_start(Some("draft")));
        assert!(!probe.start_with("draft",later,|_,_|panic!("overlapping inventory")));
        release.send(()).unwrap();wait_terminal(&probe);probe.reconcile(Some("draft"),later);
        assert!(!cancel.canceled());assert!(probe.worker.is_none());assert_eq!(probe.status,Status::Ready);
        assert_eq!(probe.choose(Some("draft"),later,0).as_deref(),Some("USB_FIXTURE"));
    }
    #[test]
    fn cancel_expiry_focus_scope_and_rollback_hold_slot_until_terminal(){
        for loss in 0..5{
            let now=Instant::now();let mut probe=Inventory::default();
            // Cancel races a queued success; other losses precede a late reply.
            let(cancel,release)=paused_worker(&mut probe,"old",now,"OLD_FIXTURE",loss==0);
            let at=if loss==1{now+MAX_AGE}else if loss==4{now-Duration::from_millis(1)}else{now+Duration::from_millis(1)};
            match loss{
                0=>{assert!(probe.cancel_scan(Some("old"),at));assert_eq!(probe.status,Status::Cancelled);}
                1=>{probe.reconcile(Some("old"),at);assert_eq!(probe.status,Status::Expired);}
                2=>{probe.reconcile(None,at);assert_eq!(probe.status,Status::Idle);}
                3=>{probe.reconcile(Some("new"),at);assert_eq!(probe.status,Status::Idle);}
                _=>{probe.reconcile(Some("old"),at);assert_eq!(probe.status,Status::Idle);}
            }
            assert!(cancel.canceled());assert!(probe.pending.is_none()&&probe.rows.is_empty());
            assert!(!probe.start_with("new",at,|_,_|panic!("retired worker still running")));
            assert!(!probe.can_start(Some("new")));assert!(probe.worker.is_some());
            // Retired worker cannot be selected, even if its answer was queued.
            assert_eq!(probe.choose(Some("new"),at,0),None);
            // Actual bilingual finishing feedback while explicit refresh is blocked.
            for en in [false,true]{
                let ctx=egui::Context::default();
                let out=ctx.run(egui::RawInput::default(),|ctx|{egui::CentralPanel::default().show(ctx,|ui|{
                    probe.button(ui,en,Some("new"),at);assert!(probe.ui(ui,en,Some("new"),at).is_none());
                });});
                let expected=if en{"Finishing the previous ADB list request…"}else{"Завершается предыдущий запрос списка ADB…"};
                assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==expected)));
            }
            release.send(()).unwrap();wait_terminal(&probe);probe.reconcile(Some("new"),at);
            assert!(probe.worker.is_none());assert!(probe.rows.is_empty());assert!(probe.can_start(Some("new")));
            // No automatic replacement; a new explicit start can now finish.
            let(_,release)=paused_worker(&mut probe,"new",at,"NEW_FIXTURE",true);
            release.send(()).unwrap();wait_terminal(&probe);
            assert_eq!(probe.choose(Some("new"),at,0).as_deref(),Some("NEW_FIXTURE"));
        }
    }
    #[test]
    fn panicked_worker_never_publishes_queued_success_and_preserves_retry(){
        let now=Instant::now();let mut probe=Inventory::default();
        assert!(probe.start_with("draft",now,|_,tx|Some(thread::spawn(move||{
            let _=tx.send(Ok(vec![row("OLD_FIXTURE","device")]));panic!("fixture worker failed after queue");
        }))));
        wait_terminal(&probe);probe.reconcile(Some("draft"),now);
        assert_eq!(probe.status,Status::Failed);assert!(probe.rows.is_empty());assert!(probe.can_start(Some("draft")));
        assert_eq!(probe.choose(Some("draft"),now,0),None);
        let(_,release)=paused_worker(&mut probe,"draft",now,"NEW_FIXTURE",true);
        release.send(()).unwrap();wait_terminal(&probe);
        assert_eq!(probe.choose(Some("draft"),now,0).as_deref(),Some("NEW_FIXTURE"));
    }
    #[test]
    fn target_kind_distinguishes_exact_network_from_serial_and_other(){
        assert_eq!(target_kind("192.168.1.5:5555"),TargetKind::Network);
        assert_eq!(target_kind("192.168.1.5"),TargetKind::Network);
        assert_eq!(target_kind("127.0.0.1:5555"),TargetKind::Network);
        assert_eq!(target_kind("USB_1"),TargetKind::Serial);
        assert_eq!(target_kind("R5CR1234ABC"),TargetKind::Serial);
        assert_eq!(target_kind("emulator-5554"),TargetKind::Serial);
        assert_eq!(target_kind("example.local:5555"),TargetKind::Other);
        assert_eq!(target_kind("-s"),TargetKind::Other);
    }
    #[test]
    fn filter_preserves_order_counts_and_blocks_hidden_or_wrong_selection(){
        let now=Instant::now();let mut probe=Inventory::default();
        let(_,tx)=probe.reserve("draft",now);
        tx.send(Ok(vec![
            row("192.168.31.7:43965","device"),
            row("192.168.31.5:42471","offline"),
            row("R5CR001","unauthorized"),
            row("192.168.31.6:40661","device"),
            row("example.local:5555","device"),
            row("R5CR002","device"),
        ])).unwrap();
        probe.reconcile(Some("draft"),now+Duration::from_millis(10));
        // Original sort order preserved: selectable sorted lexicographically first, then non-selectable.
        let ordered:Vec<&str>=probe.rows.iter().map(|r|r.serial.as_str()).collect();
        assert_eq!(ordered,vec![
            "192.168.31.6:40661",
            "192.168.31.7:43965",
            "R5CR002",
            "192.168.31.5:42471",
            "R5CR001",
            "example.local:5555",
        ]);
        assert_eq!(probe.counts(probe.visible_indices().len()),Counts{total:6,visible:6,ready:3,offline:1,unauthorized:1,other:1});

        // Filter case-insensitively without altering order or allowing hidden/wrong selection.
        probe.filter="  r5cr ".into();
        let vis=probe.visible_indices();
        assert_eq!(vis,vec![2,4]);
        assert_eq!(probe.counts(vis.len()),Counts{total:6,visible:2,ready:3,offline:1,unauthorized:1,other:1});
        // Hidden selectable row (index 0) and wrong expected serial must be refused.
        assert_eq!(probe.choose_filtered(Some("draft"),now+Duration::from_millis(20),0,"192.168.31.6:40661"),None);
        assert_eq!(probe.choose_filtered(Some("draft"),now+Duration::from_millis(20),2,"192.168.31.7:43965"),None);
        // Non-selectable visible row (index 4 unauthorized) refused.
        assert_eq!(probe.choose_filtered(Some("draft"),now+Duration::from_millis(20),4,"R5CR001"),None);
        // Exact visible selectable row succeeds and clears rows + filter.
        assert_eq!(probe.choose_filtered(Some("draft"),now+Duration::from_millis(30),2,"R5CR002").as_deref(),Some("R5CR002"));
        assert_eq!(probe.status,Status::Idle);
        assert!(probe.rows.is_empty() && probe.filter.is_empty());
    }
    #[test]
    fn filter_and_rows_clear_on_expiry_cancel_revoke_and_scope_change(){
        for case in 0..4 {
            let now=Instant::now();let mut probe=Inventory::default();
            let(_,tx)=probe.reserve("draft",now);
            tx.send(Ok(vec![row("R5CR001","device")])).unwrap();
            probe.reconcile(Some("draft"),now+Duration::from_millis(5));
            probe.filter="r5".into();
            match case {
                0=>{probe.reconcile(Some("draft"),now+MAX_AGE);assert_eq!(probe.status,Status::Expired);}
                1=>{probe.clear();assert_eq!(probe.status,Status::Idle);}
                2=>{probe.reconcile(None,now+Duration::from_millis(10));assert_eq!(probe.status,Status::Idle);}
                _=>{probe.reconcile(Some("other"),now+Duration::from_millis(10));assert_eq!(probe.status,Status::Idle);}
            }
            assert!(probe.rows.is_empty() && probe.filter.is_empty());
        }
    }
    #[test]
    fn narrow_ru_en_ui_renders_filter_counts_badges_and_clears_on_revoke(){
        let now=Instant::now();
        let collect=|out:&egui::FullOutput|{
            let mut texts=Vec::new();
            for s in &out.shapes {
                if let egui::Shape::Text(t)=&s.shape { texts.push(t.galley.text().to_owned()); }
            }
            texts.join("\n")
        };
        let mut probe=Inventory::default();
        let(_,tx)=probe.reserve("draft",now);
        // Include duplicate identical-looking labels, network endpoints, offline, unauthorized and unsupported.
        tx.send(Ok(vec![
            row("192.168.31.6:40661","device"),
            row("192.168.31.5:42471","offline"),
            row("DEV_DUP","device"),
            row("DEV_DUP","device"),
            row("R5CR_UA","unauthorized"),
            row("bad.local:5555","device"),
        ])).unwrap();
        probe.reconcile(Some("draft"),now);
        let ctx=egui::Context::default();
        let render=|p:&mut Inventory,en:bool,scope:Option<&str>,at:Instant|{
            let input=egui::RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(300.0,520.0))),
                ..Default::default()
            };
            ctx.run(input,|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{let _=p.ui(ui,en,scope,at);});
            })
        };
        for en in [false,true]{
            probe.filter.clear();
            let txt=collect(&render(&mut probe,en,Some("draft"),now));
            assert!(txt.contains(if en{"[NET]"}else{"[СЕТЬ]"}),"en={en} txt={txt}");
            assert!(txt.contains("[ID]") && txt.contains("[?]"),"en={en} txt={txt}");
            assert!(txt.contains(if en{"Shown: 6/6 · Ready: 3 · Offline: 1 · Unauth: 1 · Other: 1"}else{"Показано: 6/6 · Готово: 3 · Офлайн: 1 · Без дост.: 1 · Прочее: 1"}),"en={en} txt={txt}");
            assert_eq!(txt.matches("DEV_DUP").count(),2,"en={en} duplicate labels must both render");
            // Narrowed filter hides unrelated rows and shows honest visible/total count.
            probe.filter="31.6".into();
            let ftxt=collect(&render(&mut probe,en,Some("draft"),now));
            assert!(ftxt.contains(if en{"Shown: 1/6"}else{"Показано: 1/6"}),"en={en} txt={ftxt}");
            assert!(ftxt.contains("192.168.31.6:40661") && !ftxt.contains("DEV_DUP"),"en={en} txt={ftxt}");
            // Non-matching filter shows explicit empty state with 0/6.
            probe.filter="zzz-none".into();
            let etxt=collect(&render(&mut probe,en,Some("draft"),now));
            assert!(etxt.contains(if en{"Shown: 0/6"}else{"Показано: 0/6"}),"en={en} txt={etxt}");
            assert!(etxt.contains(if en{"No devices match filter."}else{"По фильтру ничего не найдено."}),"en={en} txt={etxt}");
        }
        // Scope change clears filter and rows with zero stale output.
        probe.filter="31.6".into();
        let revoked=collect(&render(&mut probe,true,Some("other"),now));
        assert!(probe.rows.is_empty() && probe.filter.is_empty());
        assert!(!revoked.contains("192.168.31.6:40661") && !revoked.contains("Shown:"));
    }
}
