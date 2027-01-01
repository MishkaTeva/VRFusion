//! Explicit idle-only inventory from the already running local ADB daemon.
//! Selecting an entry edits the draft only; the existing Save action owns connection.
use eframe::egui;
use crate::{adb_client::{self,Cancel,Device,Error},phone_target::exact_adb_target,Text};
use std::{net::SocketAddr,sync::{Arc,mpsc::{self,Receiver,TryRecvError}},thread,time::{Duration,Instant}};

const MAX_AGE:Duration=Duration::from_secs(10);

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Status { Idle, Scanning, Ready, Unavailable, Failed, Expired, Cancelled }
struct Pending {cancel:Arc<Cancel>,rx:Receiver<Result<Vec<Device>,Error>>}

pub(super) struct Inventory {
    status:Status,
    scope:Option<String>,
    start:Option<Instant>,
    last:Option<Instant>,
    pending:Option<Pending>,
    rows:Vec<Device>,
}
impl Default for Inventory {
    fn default()->Self {Self{status:Status::Idle,scope:None,start:None,last:None,pending:None,rows:Vec::new()}}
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
        self.status=status;self.start=None;self.rows.clear();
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
        self.clear();let cancel=Arc::new(Cancel::default());let(tx,rx)=mpsc::channel();
        self.status=Status::Scanning;self.scope=Some(scope.to_owned());self.start=Some(now);self.last=Some(now);
        self.pending=Some(Pending{cancel:cancel.clone(),rx});(cancel,tx)
    }
    fn start(&mut self,scope:&str,now:Instant){
        let(cancel,tx)=self.reserve(scope,now);
        let worker=thread::Builder::new().name("vrfusion-adb-inventory".into()).spawn(move||{
            let result=if Instant::now().checked_duration_since(now).is_some_and(|age|age<MAX_AGE){adb_client::devices(&cancel)}else{Err(Error::Timeout)};
            let _=tx.send(result);
        });
        if worker.is_err(){self.pending=None;self.status=Status::Failed;}
    }
    pub(super) fn reconcile(&mut self,scope:Option<&str>,now:Instant){
        if self.status==Status::Idle{return;}
        if scope!=self.scope.as_deref() || scope.is_none() || self.last.is_none_or(|t|now<t){
            self.clear();return;
        }
        self.last=Some(now);
        if matches!(self.status,Status::Expired|Status::Cancelled){return;}
        if self.remaining(now).is_none(){self.retire(Status::Expired);return;}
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
    fn choose(&mut self,scope:Option<&str>,now:Instant,index:usize)->Option<String>{
        self.reconcile(scope,now);
        if self.status!=Status::Ready{return None;}
        let value=self.rows.get(index).filter(|r|selectable(r))?.serial.clone();
        self.clear();Some(value)
    }
    pub(super) fn button(&mut self,ui:&mut egui::Ui,en:bool,scope:Option<&str>,now:Instant){
        self.reconcile(scope,now);
        let enabled=scope.is_some() && self.status!=Status::Scanning;
        if ui.add_enabled(enabled,egui::Button::new(Text::AdbInventoryList.get(en))).on_hover_text(Text::AdbInventoryRefresh.get(en)).clicked(){
            if let Some(scope)=scope{self.start(scope,Instant::now());}
        }
    }
    pub(super) fn ui(&mut self,ui:&mut egui::Ui,en:bool,scope:Option<&str>,now:Instant)->Option<String>{
        self.reconcile(scope,now);
        if let Some(left)=self.remaining(now){ui.ctx().request_repaint_after(left);}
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
                if self.rows.is_empty(){ui.label(Text::AdbInventoryEmpty.get(en));return None;}
                ui.label(Text::AdbInventoryHint.get(en));
                let mut selected=None;
                egui::ScrollArea::vertical().id_salt("adb-inventory-rows").max_height(150.0).show(ui,|ui|{
                    for (i,row) in self.rows.iter().enumerate(){
                        ui.horizontal_wrapped(|ui|{
                            if ui.add_enabled(scope.is_some()&&selectable(row),egui::Button::new(row.serial.as_str())).clicked(){selected=Some(i);}
                            ui.label(row_state(row,en));
                        });
                    }
                });
                if let Some(index)=selected{return self.choose(scope,Instant::now(),index);}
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
    fn refresh_retires_old_worker_and_does_not_mix_results(){
        let now=Instant::now();let mut probe=Inventory::default();
        let(old,old_tx)=probe.reserve("old",now);let(_,new_tx)=probe.reserve("old",now+Duration::from_millis(1));
        assert!(old.canceled());assert!(old_tx.send(Ok(vec![row("OLD","device")])).is_err());
        new_tx.send(Ok(vec![row("NEW","device")])).unwrap();
        assert_eq!(probe.choose(Some("old"),now+Duration::from_millis(2),0).as_deref(),Some("NEW"));
    }
}
