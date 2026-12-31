//! One explicit, read-only compositor evidence query. Counts only; not a pose,
//! frame identity, display-latency measurement or permission to apply ATW.
use crate::{appkey_scene::Scope,telemetry_udp,text::Text};
use eframe::egui;
use std::{net::SocketAddr,sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,TryRecvError}},time::{Duration,Instant}};
const TTL:Duration=Duration::from_secs(2);
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Report{presents:u64,timings:u64,poses:u64,ids:u64,times:u64,both:u64,flagged:u64,multiple:u64,age:u64}
fn parse(raw:&str)->Option<Report>{
    let mut it=raw.split(',');let mut v=[0u64;9];
    for n in &mut v{let s=it.next()?;if s.is_empty()||s.len()>6||(s.len()>1&&s.starts_with('0'))||!s.bytes().all(|b|b.is_ascii_digit()){return None;}*n=s.parse().ok()?;}
    if it.next().is_some(){return None;}
    let [presents,timings,poses,ids,times,both,flagged,multiple,age]=v;
    if !(1..=32).contains(&presents)||!(1..=8).contains(&timings)||poses>timings||ids>poses.min(presents)||times>poses.min(presents)||both>ids.min(times)||flagged>timings||multiple>timings||age>=250_000{return None;}
    Some(Report{presents,timings,poses,ids,times,both,flagged,multiple,age})
}
struct Receipt{started:Instant,report:Report}
impl Receipt{fn current(&self,now:Instant)->bool{now.checked_duration_since(self.started).and_then(|d|d.checked_add(Duration::from_micros(self.report.age))).is_some_and(|d|d<TTL)}}
#[derive(Default)]pub(super) struct Probe{scope:Option<Scope>,pending:Option<(Instant,Arc<AtomicBool>,Receiver<Option<Receipt>>)>,latest:Option<Receipt>,attempted:bool}
impl Probe{
    pub(super) fn clear(&mut self){if let Some((_,cancel,_))=&self.pending{cancel.store(true,Ordering::Release);}*self=Self::default();}
    pub(super) fn reconcile(&mut self,scope:Option<&Scope>,now:Instant){
        if !scope.is_some_and(|s|s.active())||self.scope.as_ref().is_some_and(|old|!scope.is_some_and(|s|old.matches(s))){self.clear();return;}
        if let Some((started,cancel,rx))=&self.pending{
            let started=*started;
            if now.checked_duration_since(started).is_none_or(|d|d>=TTL){cancel.store(true,Ordering::Release);self.pending=None;self.latest=None;}
            else{match rx.try_recv(){
                Ok(r)=>{self.pending=None;self.latest=r.filter(|r|r.started==started&&r.current(now));},
                Err(TryRecvError::Disconnected)=>{self.pending=None;self.latest=None;},
                Err(TryRecvError::Empty)=>{}
            }}
        }
        if self.latest.as_ref().is_some_and(|r|!r.current(now)){self.latest=None;}
    }
    fn request_with(&mut self,scope:&Scope,read:impl FnOnce(Instant,Scope,Arc<AtomicBool>)->Option<Receipt>+Send+'static){
        if !scope.active()||self.pending.is_some(){return;}self.clear();self.scope=Some(scope.clone());self.attempted=true;
        let started=Instant::now();let owner=scope.clone();let cancel=Arc::new(AtomicBool::new(false));let worker_cancel=cancel.clone();let(tx,rx)=mpsc::channel();
        if std::thread::Builder::new().name("vrfusion-render-timing-evidence".into()).spawn(move||{let r=if owner.active(){read(started,owner,worker_cancel)}else{None};let _=tx.send(r);}).is_ok(){self.pending=Some((started,cancel,rx));}
    }
    fn request(&mut self,scope:&Scope){self.request_with(scope,|started,owner,cancel|{
        sample(SocketAddr::from(([127,0,0,1],super::DRIVER_PORT)),started,&owner,&cancel)
    });}
    pub(super) fn draw(&mut self,ui:&mut egui::Ui,en:bool,scope:Option<&Scope>){
        self.reconcile(scope,Instant::now());
        if ui.add_enabled(scope.is_some_and(|s|s.active())&&self.pending.is_none(),egui::Button::new(Text::RenderTimingRead.get(en))).clicked(){if let Some(s)=scope{self.request(s);}}
        if self.pending.is_some(){ui.label(Text::PresentCadencePending.get(en));}
        else if let Some(r)=&self.latest{
            let p=r.report;
            ui.label(format!("{}: {} · {}: {} · {}: {}",Text::RenderTimingPresents.get(en),p.presents,Text::RenderTimingRecords.get(en),p.timings,Text::RenderTimingPoses.get(en),p.poses));
            ui.label(format!("{}: {} · {}: {} · {}: {}",Text::RenderTimingIds.get(en),p.ids,Text::RenderTimingTimes.get(en),p.times,Text::RenderTimingBoth.get(en),p.both));
            ui.small(format!("{}: {} · {}: {}",Text::RenderTimingFlags.get(en),p.flagged,Text::RenderTimingMulti.get(en),p.multiple));
        }else if self.attempted{ui.weak(Text::PresentCadenceUnknown.get(en));}
        ui.small(Text::RenderTimingLimits.get(en));
    }
}
fn sample(endpoint:SocketAddr,started:Instant,owner:&Scope,cancel:&AtomicBool)->Option<Receipt>{
    for _ in 0..4{
        if cancel.load(Ordering::Acquire)||!owner.active()||started.elapsed()>=Duration::from_millis(650){return None;}
        let r=telemetry_udp::query::<256>(endpoint,Duration::from_millis(100),b"GET_RENDER_TIMING_EVIDENCE","RENDER_TIMING_V1:")?;
        if cancel.load(Ordering::Acquire)||!owner.active(){return None;}
        if r.body=="PENDING"{std::thread::sleep(Duration::from_millis(30));continue;}
        return Some(Receipt{started,report:parse(&r.body)?});
    }
    None
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn bounds_and_ambiguity_counts_only(){
        let r=parse("32,8,7,6,5,4,3,2,100").unwrap();assert_eq!(r.both,4);
        for bad in ["PENDING","UNKNOWN","33,8,7,6,5,4,3,2,100","32,0,0,0,0,0,0,0,100","1,8,7,6,5,4,3,2,100","32,8,9,6,5,4,3,2,100","32,8,7,6,5,6,3,2,100","32,8,7,6,5,4,9,2,100","32,8,7,6,5,4,3,2,250000","032,8,7,6,5,4,3,2,100","32,8,7,6,5,4,3,2,100,9"]{assert!(parse(bad).is_none(),"{bad}");}
    }
    #[test]fn scope_change_cancel_and_age(){
        let now=Instant::now();let s=Scope{owner:Arc::new(AtomicBool::new(false)),revision:1};
        let r=Receipt{started:now,report:parse("8,8,8,8,8,8,0,0,249999").unwrap()};assert!(r.current(now));assert!(!r.current(now+TTL));
        let mut p=Probe::default();let(tx,rx)=mpsc::channel();p.scope=Some(s.clone());p.pending=Some((now,Arc::new(AtomicBool::new(false)),rx));tx.send(Some(r)).unwrap();p.reconcile(Some(&s),now);assert!(p.latest.is_some());
        p.reconcile(Some(&Scope{owner:s.owner.clone(),revision:2}),now);assert!(p.latest.is_none());
        p.scope=Some(s.clone());s.owner.store(true,Ordering::Release);p.reconcile(Some(&s),now);assert!(p.scope.is_none());
    }
    #[test]fn real_local_query_pending_then_data_and_canceled(){
        use std::net::UdpSocket;
        let sock=UdpSocket::bind("127.0.0.1:0").unwrap();sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let endpoint=sock.local_addr().unwrap();
        let worker=std::thread::spawn(move||{
            let mut q=[0u8;64];for body in [b"RENDER_TIMING_V1:PENDING".as_slice(),b"RENDER_TIMING_V1:8,8,7,6,5,4,0,0,3".as_slice()]{
                let(n,addr)=sock.recv_from(&mut q).unwrap();assert_eq!(&q[..n],b"GET_RENDER_TIMING_EVIDENCE");sock.send_to(body,addr).unwrap();
            }
        });
        let owner=Scope{owner:Arc::new(AtomicBool::new(false)),revision:1};let cancel=AtomicBool::new(false);
        let r=sample(endpoint,Instant::now(),&owner,&cancel).unwrap();assert_eq!(r.report.both,4);worker.join().unwrap();
        cancel.store(true,Ordering::Release);assert!(sample(endpoint,Instant::now(),&owner,&cancel).is_none());
    }
}
