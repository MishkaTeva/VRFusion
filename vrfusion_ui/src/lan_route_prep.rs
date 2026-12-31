//! Explicit one-shot, local-only PC source address for a selected LAN phone.
//! No route changes, ADB, service start, phone packet or implicit clipboard use.
use crate::{lan_discovery,text::Text};
use eframe::egui;
use std::{net::Ipv4Addr,thread::{self,JoinHandle},time::{Duration,Instant}};
const TTL:Duration=Duration::from_secs(30);

struct Pending {target:Ipv4Addr,requested:Instant,admissible:bool,worker:JoinHandle<Option<Ipv4Addr>>}
#[derive(Clone,Copy)]
struct Receipt {target:Ipv4Addr,requested:Instant,source:Option<Ipv4Addr>}
#[derive(Default)]
pub(super) struct Probe {pending:Option<Pending>,latest:Option<Receipt>,expired:bool,last:Option<Instant>}
fn fresh(requested:Instant,now:Instant)->bool{now.checked_duration_since(requested).is_some_and(|age|age<TTL)}
impl Probe {
    pub(super) fn clear(&mut self){
        self.latest=None;self.expired=false;
        if let Some(p)=self.pending.as_mut(){p.admissible=false;}
    }
    fn observe_time(&mut self,now:Instant)->bool{
        if self.last.is_some_and(|last|last>now){self.clear();return false;}
        self.last=Some(now);true
    }
    pub(super) fn reconcile(&mut self,target:Option<Ipv4Addr>,now:Instant){
        let current=self.observe_time(now);
        if target.is_none(){self.clear();}
        if let Some(p)=self.pending.as_mut(){
            if target!=Some(p.target)||!current{p.admissible=false;self.expired=false;}
            else if !fresh(p.requested,now)&&p.admissible{p.admissible=false;self.expired=true;}
        }
        if let Some(r)=self.latest{
            if target!=Some(r.target)||!current{self.latest=None;self.expired=false;}
            else if !fresh(r.requested,now){self.latest=None;self.expired=true;}
        }
        if self.pending.as_ref().is_some_and(|p|p.worker.is_finished()){
            let p=self.pending.take().expect("finished route worker");
            let source=p.worker.join().ok().flatten().filter(|s|s.is_private()&&*s!=p.target);
            // Releasing a stale worker never grants a replacement receipt.
            if current&&p.admissible&&target==Some(p.target)&&fresh(p.requested,now){
                self.latest=Some(Receipt{target:p.target,requested:p.requested,source});self.expired=false;
            }
        }
    }
    fn request_with(&mut self,target:Ipv4Addr,now:Instant,spawn:impl FnOnce(Ipv4Addr)->Option<JoinHandle<Option<Ipv4Addr>>>)->bool{
        self.reconcile(Some(target),now);
        if self.last!=Some(now)||!target.is_private()||self.pending.is_some(){return false;}
        self.latest=None;self.expired=false;
        if let Some(worker)=spawn(target){self.pending=Some(Pending{target,requested:now,admissible:true,worker});}
        else {self.latest=Some(Receipt{target,requested:now,source:None});}
        true
    }
    fn copy_candidate(&mut self,target:Option<Ipv4Addr>,now:Instant)->Option<Ipv4Addr>{
        self.reconcile(target,now);
        self.latest.filter(|r|Some(r.target)==target&&fresh(r.requested,now))?.source
    }
    pub(super) fn ui(&mut self,ui:&mut egui::Ui,target:Option<Ipv4Addr>,en:bool){
        let target=target.filter(|_|ui.is_enabled());
        self.reconcile(target,Instant::now());
        ui.small(Text::LanPcRouteHint.get(en));
        if ui.add_enabled(target.is_some()&&self.pending.is_none(),egui::Button::new(Text::LanPcRouteRead.get(en))).clicked(){
            if let Some(target)=target{
                self.request_with(target,Instant::now(),|ip|thread::Builder::new().name("vrfusion-lan-route-prep".into()).spawn(move||lan_discovery::direct_lan_source(ip)).ok());
            }
        }
        if self.pending.is_some(){ui.ctx().request_repaint_after(Duration::from_millis(100));}
        if self.pending.as_ref().is_some_and(|p|p.admissible){ui.small(Text::LanPcRouteReading.get(en));}
        else if self.expired{ui.weak(Text::LanPcRouteExpired.get(en));}
        else if let Some(r)=self.latest{
            ui.ctx().request_repaint_after(Duration::from_secs(1));
            if let Some(source)=r.source{
                ui.horizontal_wrapped(|ui|{
                    ui.label(Text::LanPcRouteAddress.get(en));ui.monospace(source.to_string());
                    if ui.button(Text::LanPcRouteCopy.get(en)).clicked(){
                        if let Some(current)=self.copy_candidate(target,Instant::now()){ui.ctx().copy_text(current.to_string());}
                    }
                });
            } else {ui.weak(Text::LanPcRouteUnknown.get(en));}
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use std::sync::mpsc;
    fn addr(s:&str)->Ipv4Addr{s.parse().unwrap()}
    fn worker()->(mpsc::Sender<Option<Ipv4Addr>>,JoinHandle<Option<Ipv4Addr>>){
        let (tx,rx)=mpsc::channel();(tx,thread::spawn(move||rx.recv().ok().flatten()))
    }
    fn finish(p:&Probe,tx:mpsc::Sender<Option<Ipv4Addr>>,value:Option<Ipv4Addr>){
        tx.send(value).unwrap();let deadline=Instant::now()+Duration::from_secs(2);
        while !p.pending.as_ref().unwrap().worker.is_finished(){assert!(Instant::now()<deadline);thread::yield_now();}
    }
    #[test]fn request_bound_expiry_and_stale_owner_never_copy(){
        let mut p=Probe::default();let a=addr("192.168.4.5");let b=addr("192.168.4.6");let source=addr("192.168.4.2");let now=Instant::now();
        let(tx,w)=worker();assert!(p.request_with(a,now,|_|Some(w)));
        p.reconcile(Some(b),now+Duration::from_secs(1));p.reconcile(Some(a),now+Duration::from_secs(2));
        assert!(!p.request_with(a,now+Duration::from_secs(2),|_|panic!("overlap")));
        finish(&p,tx,Some(source));assert!(p.copy_candidate(Some(a),now+Duration::from_secs(3)).is_none());
        let(tx,w)=worker();assert!(p.request_with(a,now+Duration::from_secs(4),|_|Some(w)));
        finish(&p,tx,Some(source));assert_eq!(p.copy_candidate(Some(a),now+Duration::from_secs(33)),Some(source));
        assert!(p.copy_candidate(Some(a),now+Duration::from_secs(34)).is_none());
        let(tx,w)=worker();assert!(p.request_with(a,now+Duration::from_secs(35),|_|Some(w)));
        p.clear();finish(&p,tx,Some(source));assert!(p.copy_candidate(Some(a),now+Duration::from_secs(36)).is_none());
    }
    #[test]fn delayed_completion_invalid_source_and_clock_rollback_fail_closed(){
        let mut p=Probe::default();let a=addr("192.168.4.5");let source=addr("192.168.4.2");let now=Instant::now();
        let(tx,w)=worker();assert!(p.request_with(a,now,|_|Some(w)));
        p.reconcile(Some(a),now+TTL);finish(&p,tx,Some(source));assert!(p.copy_candidate(Some(a),now+TTL).is_none());
        let(tx,w)=worker();assert!(p.request_with(a,now+TTL,|_|Some(w)));
        finish(&p,tx,Some(a));assert!(p.copy_candidate(Some(a),now+TTL).is_none());
        let(tx,w)=worker();assert!(p.request_with(a,now+TTL,|_|Some(w)));
        finish(&p,tx,Some(source));assert_eq!(p.copy_candidate(Some(a),now+TTL),Some(source));
        assert!(p.copy_candidate(Some(a),now).is_none());
        assert!(!p.request_with(a,now,|_|panic!("clock moved backwards")));
    }
}
