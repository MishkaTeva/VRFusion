//! Explicit local compositor Present-callback sample. No display/codec/network
//! mutation and no claim that callback IDs are unique rendered or shown frames.
use crate::{appkey_scene::Scope,telemetry_udp,text::Text};
use eframe::egui;
use std::{net::SocketAddr,sync::mpsc::{self,Receiver,TryRecvError},time::{Duration,Instant}};
const TTL:Duration=Duration::from_secs(2);
#[derive(Clone,Copy,Debug,PartialEq,Eq)]struct Report{count:u64,total:u64,p50:u64,p95:u64,max:u64,repeated:u64,jumped:u64,reversed:u64,age:u64}
fn number(s:&str)->Option<u64>{if s.is_empty()||s.len()>16||(s.len()>1&&s.starts_with('0'))||!s.bytes().all(|b|b.is_ascii_digit()){return None;}s.parse().ok()}
fn parse(raw:&str)->Option<Report>{
    let mut it=raw.split(',');let mut v=[0;9];for n in &mut v{*n=number(it.next()?)?;}if it.next().is_some(){return None;}
    let [count,total,p50,p95,max,repeated,jumped,reversed,age]=v;
    if !(8..=128).contains(&count)||!(count..=2_000_000).contains(&total)||total>count*500_000||p50==0||p50>p95||p95>max||max>500_000||max+count-1>total||repeated.checked_add(jumped)?.checked_add(reversed)?>count||age>250_000{return None;}
    Some(Report{count,total,p50,p95,max,repeated,jumped,reversed,age})
}
struct Receipt{requested:Instant,report:Report}
impl Receipt{fn current(&self,now:Instant)->bool{now.checked_duration_since(self.requested).and_then(|d|d.checked_add(Duration::from_micros(self.report.age))).is_some_and(|age|age<TTL)}}
#[derive(Default)]pub(super) struct Probe{scope:Option<Scope>,pending:Option<(Instant,Receiver<Option<Receipt>>)>,latest:Option<Receipt>,attempted:bool}
impl Probe{
    pub(super) fn clear(&mut self){*self=Self::default();}
    pub(super) fn reconcile(&mut self,scope:Option<&Scope>,now:Instant){
        if !scope.is_some_and(|s|s.active())||self.scope.as_ref().is_some_and(|old|!scope.is_some_and(|s|old.matches(s))){self.clear();return;}
        if let Some((started,rx))=&self.pending{
            let started=*started;
            if now.checked_duration_since(started).is_none_or(|d|d>=TTL){self.pending=None;self.latest=None;}
            else{match rx.try_recv(){Ok(r)=>{self.pending=None;self.latest=r.filter(|r|r.requested>=started&&r.requested<=now).map(|mut r|{r.requested=started;r}).filter(|r|r.current(now));},Err(TryRecvError::Disconnected)=>{self.pending=None;self.latest=None;},Err(TryRecvError::Empty)=>{}}}
        }
        if self.latest.as_ref().is_some_and(|r|!r.current(now)){self.latest=None;}
    }
    fn request_with(&mut self,scope:&Scope,read:impl FnOnce()->Option<Receipt>+Send+'static){
        if !scope.active()||self.pending.is_some(){return;}self.clear();self.scope=Some(scope.clone());self.attempted=true;
        let started=Instant::now();let owner=scope.clone();let(tx,rx)=mpsc::channel();if std::thread::Builder::new().name("vrfusion-present-cadence".into()).spawn(move||{let r=if owner.active()&&started.elapsed()<TTL{read()}else{None};let _=tx.send(r);}).is_ok(){self.pending=Some((started,rx));}
    }
    fn request(&mut self,scope:&Scope){self.request_with(scope,||{
        let reply=telemetry_udp::query::<256>(SocketAddr::from(([127,0,0,1],super::DRIVER_PORT)),Duration::from_millis(250),b"GET_PRESENT_CADENCE","PRESENT_CADENCE_V1:")?;
        Some(Receipt{requested:reply.requested,report:parse(&reply.body)?})
    });}
    pub(super) fn draw(&mut self,ui:&mut egui::Ui,en:bool,scope:Option<&Scope>){
        self.reconcile(scope,Instant::now());let enabled=scope.is_some_and(|s|s.active());
        if ui.add_enabled(enabled&&self.pending.is_none(),egui::Button::new(Text::PresentCadenceRead.get(en))).clicked(){if let Some(s)=scope{self.request(s);}}
        if self.pending.is_some(){ui.label(Text::PresentCadencePending.get(en));}
        else if let Some(r)=&self.latest{let r=r.report;ui.label(format!("{:.1} {} · {} {} / {:.0} ms",r.count as f64*1_000_000./r.total as f64,Text::PresentCadenceCallbacks.get(en),r.count,Text::PresentCadenceIntervals.get(en),r.total as f64/1000.));
            ui.monospace(format!("P50 {:.2} ms · P95 {:.2} ms · max {:.2} ms",r.p50 as f64/1000.,r.p95 as f64/1000.,r.max as f64/1000.));
            ui.label(format!("{}: {} · {}: {} · {}: {}",Text::PresentCadenceRepeat.get(en),r.repeated,Text::PresentCadenceJump.get(en),r.jumped,Text::PresentCadenceReverse.get(en),r.reversed));}
        else if self.attempted{ui.weak(Text::PresentCadenceUnknown.get(en));}
        ui.small(Text::PresentCadenceLimits.get(en));
    }
}
#[cfg(test)]mod tests{
    use super::*;use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
    #[test]fn exact_counts_and_bounds(){let r=parse("8,64000,8000,8000,8000,1,2,1,0").unwrap();assert_eq!(r.total,64000);for bad in ["UNKNOWN","8,64000,8000,8000,8000,1,2,1,0,1","08,64000,8000,8000,8000,1,2,1,0","7,64000,8000,8000,8000,1,2,1,0","8,64000,9000,8000,8000,1,2,1,0","8,64000,8000,8000,8000,5,4,0,0","8,64000,8000,8000,8000,0,0,0,250001","8,6,1,1,1,0,0,0,0"]{assert!(parse(bad).is_none(),"{bad}");}}
    #[test]fn exact_scope_and_time_retirement(){let now=Instant::now();let s=Scope{owner:Arc::new(AtomicBool::new(false)),revision:1};let r=Receipt{requested:now,report:parse("8,64000,8000,8000,8000,0,0,0,250000").unwrap()};assert!(r.current(now+Duration::from_millis(1749)));assert!(!r.current(now+Duration::from_millis(1750)));let mut p=Probe::default();let(tx,rx)=mpsc::channel();p.scope=Some(s.clone());p.pending=Some((now,rx));tx.send(Some(r)).unwrap();p.reconcile(Some(&s),now);assert!(p.latest.is_some());let other=Scope{owner:s.owner.clone(),revision:2};p.reconcile(Some(&other),now);assert!(p.latest.is_none());p.scope=Some(s.clone());let(tx,rx)=mpsc::channel();p.pending=Some((now,rx));p.reconcile(Some(&s),now+TTL);assert!(p.pending.is_none()&&p.latest.is_none());assert!(tx.send(None).is_err());p.scope=Some(s.clone());s.owner.store(true,Ordering::Release);p.reconcile(Some(&s),now);assert!(p.scope.is_none());}
}
