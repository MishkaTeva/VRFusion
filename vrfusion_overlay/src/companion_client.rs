//! F1 pointer-only receiver through an owned, selected ADB loopback forward.
//! No OS pointer/game input, arbitrary commands, HMD/IMU/audio or reconnect.
use std::{io::{Read,Write},net::{TcpStream,SocketAddr},sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},thread,time::{Duration,Instant}};
const REQUEST_MAGIC:u32=0x31513146;
const REPLY_MAGIC:u32=0x31503146;
const FRESH:Duration=Duration::from_millis(100);
const IO:Duration=Duration::from_millis(80);
#[derive(Clone,Copy,Debug,PartialEq,Eq)] pub struct Pointer{pub x:u16,pub y:u16}
pub fn challenge(text:&str)->Option<[u8;16]>{
    let b=text.as_bytes();if b.len()!=32{return None;}
    let hex=|c|match c{b'0'..=b'9'=>Some(c-b'0'),b'a'..=b'f'=>Some(c-b'a'+10),_=>None};
    let mut out=[0;16];for i in 0..16{out[i]=hex(b[2*i])?*16+hex(b[2*i+1])?;}if out==[0;16]{None}else{Some(out)}
}
fn u32at(b:&[u8],i:usize)->u32{u32::from_le_bytes(b[i..i+4].try_into().unwrap())}
fn u64at(b:&[u8],i:usize)->u64{u64::from_le_bytes(b[i..i+8].try_into().unwrap())}
fn request(token:[u8;16],seq:u64)->[u8;32]{let mut b=[0;32];b[..4].copy_from_slice(&REQUEST_MAGIC.to_le_bytes());b[4..8].copy_from_slice(&1u32.to_le_bytes());b[8..24].copy_from_slice(&token);b[24..32].copy_from_slice(&seq.to_le_bytes());b}
fn decode(b:&[u8;48],token:[u8;16],seq:u64)->Option<Option<Pointer>>{
    let x=u32at(b,32);let y=u32at(b,36);let active=u32at(b,40);
    if u32at(b,0)!=REPLY_MAGIC||u32at(b,4)!=1||b[8..24]!=token||seq==0||seq>i64::MAX as u64||u64at(b,24)!=seq||x>65535||y>65535||active>1||u32at(b,44)!=0{return None;}
    if active==0{if x!=0||y!=0{return None;}return Some(None);}
    Some(Some(Pointer{x:x as u16,y:y as u16}))
}
// The beginning of the request is a conservative PC-local observation fence.
// A reply crossing a menu-open boundary cannot be made fresh by a slow read.
#[derive(Clone,Copy,PartialEq,Eq)] struct Receipt{at:Instant,pointer:Option<Pointer>,continuity:u64,contact:u64}
// The worker, not the renderer, sees all completed exchanges. Carry a
// generation across publication so a skipped stale interval cannot look
// continuous merely because the newest receipt is fresh.
#[derive(Default)] struct Continuity{
    // Previous request start and mailbox-ordered publication times.
    previous:Option<(Instant,Instant)>,generation:u64,previous_active:Option<bool>,contact:u64,
}
impl Continuity{
    fn publish(&mut self,at:Instant,published:Instant,pointer:Option<Pointer>)->Option<Receipt>{
        // Request-start age remains the authority, never the publication
        // timestamp. A replacement that is already stale cannot be issued.
        if published.checked_duration_since(at)?>=FRESH{return None;}
        if let Some((previous_start,previous_published))=self.previous{
            // Sequential exchange starts only after the previous publish.
            at.checked_duration_since(previous_published)?;
            // The old receipt had expired before the replacement became
            // available, even if the request-start interval was <100 ms.
            // Any skipped gap must demand a fresh in-window neutral.
            if published.checked_duration_since(previous_start)?>=FRESH{self.generation=self.generation.checked_add(1)?;}
        }else{self.generation=1;}
        let active=pointer.is_some();
        // A release/retouch can occur while OpenVR is blocking, and the
        // mailbox may skip both intermediate coordinates. Keep a contact
        // generation separate from continuity: ordinary movement is not a
        // new touch and neutral still establishes Window authority.
        if self.previous_active!=Some(active){self.contact=self.contact.checked_add(1)?;}
        self.previous_active=Some(active);self.previous=Some((at,published));
        Some(Receipt{at,pointer,continuity:self.generation,contact:self.contact})
    }
}
#[derive(Default)] pub struct Window{
    epoch:Option<u64>,opened:Option<Instant>,neutral_seen:bool,
    last_render:Option<Instant>,last_receipt:Option<Receipt>,
}
impl Window{
    pub fn close(&mut self){*self=Self::default();}
    pub(super) fn neutral_ready(&self)->bool{self.epoch.is_some()&&self.neutral_seen}
    fn revoke(&mut self,now:Instant){self.opened=Some(now);self.neutral_seen=false;self.last_receipt=None;}
    fn observe(&mut self,epoch:Option<u64>,now:Instant,receipt:Option<Receipt>)->Option<Pointer>{
        let Some(epoch)=epoch.filter(|e|*e!=0)else{self.close();return None;};
        if self.epoch!=Some(epoch){self.close();self.epoch=Some(epoch);}
        if self.last_render.is_some_and(|last|!now.checked_duration_since(last).is_some_and(|age|age<FRESH)){
            self.revoke(now);
        }
        self.last_render=Some(now);
        let opened=*self.opened.get_or_insert(now);
        let Some(r)=receipt.filter(|r|r.continuity!=0&&r.contact!=0&&r.at>opened&&now.checked_duration_since(r.at).is_some_and(|age|age<FRESH))else{
            // Fence the transition once, not every stale render. Repeated
            // old samples must not keep pushing the opening time forward.
            if self.last_receipt.is_some(){self.revoke(now);}else{self.neutral_seen=false;}
            return None;
        };
        if let Some(last)=self.last_receipt{
            if r.continuity<last.continuity||r.contact<last.contact||r.at<last.at||
                (r.at==last.at&&(r.continuity!=last.continuity||r.contact!=last.contact||r.pointer!=last.pointer)){
                self.revoke(now);return None;
            }
            if r.continuity!=last.continuity{self.neutral_seen=false;}
        }
        self.last_receipt=Some(r);
        // A held finger from another C5 window, a stalled render, or a gap
        // in worker receipts needs a new in-window verified neutral.
        match r.pointer{None=>{self.neutral_seen=true;None},Some(p) if self.neutral_seen=>Some(p),_=>None}
    }
}
// Local presentation authority only; never on the wire or in a game/input
// path. A selected active sample remains drawable for <100 ms, AND the
// worker must still report the same uninterrupted contact. New coordinates
// of that contact are allowed (otherwise moving fingers flicker every time
// the worker publishes during a draw). A release+retouch ABA is not allowed.
#[derive(Clone,Copy)] pub(super) struct Active {
    pub pointer:Pointer,epoch:u64,selected:Instant,receipt:Receipt,
}
impl Active {
    fn current(self,now:Instant,latest:Option<Receipt>)->bool {
        now.checked_duration_since(self.selected).is_some_and(|age|age<FRESH)&&
            now.checked_duration_since(self.receipt.at).is_some_and(|age|age<FRESH)&&
            latest.is_some_and(|r|r.continuity==self.receipt.continuity&&r.contact==self.receipt.contact&&r.pointer.is_some()&&
                r.at>=self.receipt.at&&now.checked_duration_since(r.at).is_some_and(|age|age<FRESH)&&
                (r.at!=self.receipt.at||r.pointer==self.receipt.pointer))
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum WindowHint { Connecting, WaitingFrame, Release, Ready, Active, Offline }

// The two actionable labels are observations, not optimistic link status.
// Only an accepted in-window receipt may authorize their presentation.
#[derive(Clone,Copy)]
pub(super) struct Advisory {epoch:u64,selected:Instant,receipt:Receipt,ready:bool}
impl Advisory{
    fn current(self,now:Instant,latest:Option<Receipt>)->bool{
        now.checked_duration_since(self.selected).is_some_and(|age|age<FRESH)&&
            now.checked_duration_since(self.receipt.at).is_some_and(|age|age<FRESH)&&
            latest.is_some_and(|r|r.continuity==self.receipt.continuity&&r.contact==self.receipt.contact&&
                r.pointer.is_none()==self.ready&&r.at>=self.receipt.at&&
                now.checked_duration_since(r.at).is_some_and(|age|age<FRESH)&&
                (r.at!=self.receipt.at||r.pointer==self.receipt.pointer))
    }
}
pub(super) struct Sample {pub hint:WindowHint,pub active:Option<Active>,pub advisory:Option<Advisory>}
impl Window {
    fn sample(&mut self,epoch:Option<u64>,now:Instant,live:bool,receipt:Option<Receipt>)->Sample {
        let receipt=receipt.filter(|r|live&&now.checked_duration_since(r.at).is_some_and(|age|age<FRESH));
        let pointer=self.observe(epoch,now,receipt);
        let accepted=self.last_receipt.zip(self.epoch);
        let active=pointer.zip(accepted).map(|(pointer,(receipt,epoch))|Active{pointer,epoch,selected:now,receipt});
        // A transport-fresh receipt can be rejected by Window (straddled
        // open, chronology, render fence). Never infer a held finger from it.
        let hint=if !live{WindowHint::Offline}else if receipt.is_none(){WindowHint::Connecting}
            else if active.is_some(){WindowHint::Active}
            else if let Some((r,_))=accepted{
                if r.pointer.is_some()&&!self.neutral_ready(){WindowHint::Release}
                else if r.pointer.is_none()&&self.neutral_ready(){WindowHint::Ready}
                else{WindowHint::WaitingFrame}
            }else{WindowHint::WaitingFrame};
        let advisory=accepted.filter(|_|matches!(hint,WindowHint::Ready|WindowHint::Release))
            .map(|(receipt,epoch)|Advisory{epoch,selected:now,receipt,ready:hint==WindowHint::Ready});
        Sample{hint,active,advisory}
    }
    fn validate_active(&mut self,active:Active,now:Instant,live:bool,receipt:Option<Receipt>)->bool {
        let receipt=receipt.filter(|r|live&&now.checked_duration_since(r.at).is_some_and(|age|age<FRESH));
        if self.epoch==Some(active.epoch)&&self.neutral_ready()&&active.current(now,receipt){return true;}
        // Apply the same existing Window fence to failures encountered
        // during rendering, not only to observations on the next tick.
        if self.epoch==Some(active.epoch){self.observe(Some(active.epoch),now,receipt);}
        false
    }
    fn validate_advisory(&mut self,ticket:Advisory,now:Instant,live:bool,receipt:Option<Receipt>)->bool{
        let receipt=receipt.filter(|r|live&&now.checked_duration_since(r.at).is_some_and(|age|age<FRESH));
        if self.epoch==Some(ticket.epoch)&&self.last_receipt==Some(ticket.receipt)&&
            self.neutral_ready()==ticket.ready&&ticket.current(now,receipt){return true;}
        if self.epoch==Some(ticket.epoch){self.observe(Some(ticket.epoch),now,receipt);}
        false
    }
}
struct Shared{run:AtomicBool,latest:Mutex<Option<Receipt>>}
pub struct Client{shared:Arc<Shared>,thread:Option<thread::JoinHandle<()>>}
impl Client{
    pub fn start(port:u16,token:[u8;16])->Self{
        let shared=Arc::new(Shared{run:AtomicBool::new(true),latest:Mutex::new(None)});let state=shared.clone();
        let thread=thread::Builder::new().name("vrfusion-f1-pointer".into()).spawn(move||{run(port,token,&state);state.run.store(false,Ordering::Release);if let Ok(mut r)=state.latest.lock(){*r=None;}});
        if thread.is_err(){shared.run.store(false,Ordering::Release);}Self{shared,thread:thread.ok()}
    }
    fn current(&self)->Option<Receipt>{if !self.shared.run.load(Ordering::Acquire){return None;}let r=(*self.shared.latest.lock().ok()?)?;
        (Instant::now().checked_duration_since(r.at).is_some_and(|age|age<FRESH)&&self.shared.run.load(Ordering::Acquire)).then_some(r)}
    pub fn status(&self)->&'static str{if !self.shared.run.load(Ordering::Acquire){"retired"}else if self.current().is_some(){"ready"}else{"pending"}}
    pub(super) fn observe_window(&self,window:&mut Window,epoch:Option<u64>)->Sample {
        let receipt=self.current();let now=Instant::now();let live=self.shared.run.load(Ordering::Acquire);
        window.sample(epoch,now,live,receipt)
    }
    pub(super) fn presentation_current(&self,window:&mut Window,active:Active)->bool {
        let receipt=self.current();let now=Instant::now();let live=self.shared.run.load(Ordering::Acquire);
        window.validate_active(active,now,live,receipt)
    }
    pub(super) fn advisory_current(&self,window:&mut Window,ticket:Advisory)->bool {
        let receipt=self.current();let now=Instant::now();let live=self.shared.run.load(Ordering::Acquire);
        window.validate_advisory(ticket,now,live,receipt)
    }
    #[cfg(test)]fn window_pointer(&self,window:&mut Window,epoch:Option<u64>)->Option<Pointer>{self.observe_window(window,epoch).active.map(|a|a.pointer)}
    #[cfg(test)]fn pointer_after(&self,opened:Instant)->Option<Pointer>{let r=self.current()?;if r.at<=opened{return None;}r.pointer}
    pub fn cancel(&self){self.shared.run.store(false,Ordering::Release);if let Ok(mut r)=self.shared.latest.lock(){*r=None;}}
    pub fn stop(&mut self){self.cancel();if let Some(t)=self.thread.take(){let _=t.join();}}
}
impl Drop for Client{fn drop(&mut self){self.stop();}}
fn remaining(at:Instant)->Option<Duration>{IO.checked_sub(at.elapsed()).filter(|d|!d.is_zero())}
fn exchange(stream:&mut TcpStream,req:&[u8],reply:&mut [u8],state:&Shared)->Option<()> {
    let start=Instant::now();let mut sent=0;let mut got=0;
    while sent<req.len(){if !state.run.load(Ordering::Acquire){return None;}stream.set_write_timeout(Some(remaining(start)?)).ok()?;let n=stream.write(&req[sent..]).ok()?;if n==0{return None;}sent+=n;}
    while got<reply.len(){if !state.run.load(Ordering::Acquire){return None;}stream.set_read_timeout(Some(remaining(start)?)).ok()?;let n=stream.read(&mut reply[got..]).ok()?;if n==0{return None;}got+=n;}
    remaining(start)?;Some(())
}
fn run(port:u16,token:[u8;16],state:&Shared){
    if port==0||token==[0;16]{return;}
    let Ok(mut s)=TcpStream::connect_timeout(&SocketAddr::from(([127,0,0,1],port)),Duration::from_millis(250))else{return;};
    if s.set_nodelay(true).is_err(){return;}
    let mut seq=1u64;let mut continuity=Continuity::default();
    while state.run.load(Ordering::Acquire){
        let started=Instant::now();let mut b=[0;48];if exchange(&mut s,&request(token,seq),&mut b,state).is_none(){return;}
        let Some(pointer)=decode(&b,token,seq)else{return;};
        {
            let Ok(mut latest)=state.latest.lock()else{return;};
            if !state.run.load(Ordering::Acquire){return;}
            // Timestamp the replacement under the mailbox monitor. A
            // preempted worker must not certify continuity at request
            // start (or before waiting for this publication lock).
            let Some(receipt)=continuity.publish(started,Instant::now(),pointer)else{return;};
            *latest=Some(receipt);
        }
        if seq==i64::MAX as u64{return;}seq+=1;thread::sleep(Duration::from_millis(20));
    }
}
#[cfg(test)] mod tests{
    use super::*;use std::net::TcpListener;
    fn response(t:[u8;16],seq:u64,x:u32,y:u32,active:u32)->[u8;48]{let mut b=[0;48];b[..4].copy_from_slice(&REPLY_MAGIC.to_le_bytes());b[4..8].copy_from_slice(&1u32.to_le_bytes());b[8..24].copy_from_slice(&t);b[24..32].copy_from_slice(&seq.to_le_bytes());b[32..36].copy_from_slice(&x.to_le_bytes());b[36..40].copy_from_slice(&y.to_le_bytes());b[40..44].copy_from_slice(&active.to_le_bytes());b}
    #[test]fn exact_wire(){let t=challenge("0123456789abcdef0123456789abcdef").unwrap();assert_eq!(&request(t,1)[..4],b"F1Q1");assert!(challenge("0123456789ABCDEF0123456789abcdef").is_none());
        assert_eq!(decode(&response(t,1,16384,65535,1),t,1),Some(Some(Pointer{x:16384,y:65535})));assert_eq!(decode(&response(t,2,0,0,0),t,2),Some(None));
        assert!(decode(&response(t,1,65536,0,1),t,1).is_none());assert!(decode(&response(t,1,1,0,0),t,1).is_none());assert!(decode(&response(t,1,0,0,2),t,1).is_none());assert!(decode(&response(t,1,0,0,0),t,2).is_none());assert!(decode(&response(t,1,0,0,0),[2;16],1).is_none());}
    #[test]fn window_rejects_straddled_replies_held_touch_and_missing_freshness(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);let p=Pointer{x:123,y:456};
        let r=|ms,pointer|Some(Receipt{at:at(ms),pointer,continuity:1,contact:1});let mut w=Window::default();
        // First menu opens after an old request went out; even its late
        // neutral reply is not a neutral observation in the new window.
        assert_eq!(w.observe(Some(1),at(10),r(5,None)),None);
        assert_eq!(w.observe(Some(1),at(20),r(15,Some(p))),None);
        assert_eq!(w.observe(Some(1),at(30),r(25,None)),None);
        assert_eq!(w.observe(Some(1),at(40),r(35,Some(p))),Some(p));
        // Invalid/stale gap needs a new in-window neutral before active.
        assert_eq!(w.observe(Some(1),at(135),r(35,Some(p))),None);
        assert_eq!(w.observe(Some(1),at(145),r(140,Some(p))),None);
        assert_eq!(w.observe(Some(1),at(150),r(146,None)),None);
        assert_eq!(w.observe(Some(1),at(155),r(151,Some(p))),Some(p));
        assert_eq!(w.observe(None,at(160),r(158,Some(p))),None);
        assert_eq!(w.observe(Some(1),at(170),r(169,None)),None);
        assert_eq!(w.observe(Some(1),at(175),r(173,Some(p))),None);
        assert_eq!(w.observe(Some(1),at(180),r(177,None)),None);
        assert_eq!(w.observe(Some(1),at(185),r(182,Some(p))),Some(p));
        assert_eq!(w.observe(Some(1),at(190),None),None);
        assert_eq!(w.observe(Some(1),at(195),r(194,Some(p))),None);
    }
    #[test]fn epoch_change_without_rendered_close_requires_new_neutral(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);let p=Pointer{x:123,y:456};let r=|ms,pointer|Some(Receipt{at:at(ms),pointer,continuity:1,contact:1});let mut w=Window::default();
        assert_eq!(w.observe(Some(1),at(10),None),None);assert_eq!(w.observe(Some(1),at(20),r(15,None)),None);
        assert_eq!(w.observe(Some(1),at(30),r(25,Some(p))),Some(p));
        assert_eq!(w.observe(Some(2),at(40),r(35,Some(p))),None);assert!(!w.neutral_ready());
        assert_eq!(w.observe(Some(2),at(50),r(45,Some(p))),None);
        assert_eq!(w.observe(Some(2),at(60),r(55,None)),None);assert!(w.neutral_ready());
        assert_eq!(w.observe(Some(2),at(70),r(65,Some(p))),Some(p));
    }
    #[test]fn worker_continuity_gap_survives_skipped_receipts(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);let p=Pointer{x:123,y:456};
        let mut worker=Continuity::default();let mut w=Window::default();
        assert_eq!(w.observe(Some(1),at(0),None),None);
        let neutral=worker.publish(at(1),at(1),None).unwrap();
        assert_eq!(w.observe(Some(1),at(2),Some(neutral)),None);assert!(w.neutral_ready());
        let held=worker.publish(at(20),at(20),Some(p)).unwrap();
        assert_eq!(w.observe(Some(1),at(21),Some(held)),Some(p));
        // Renderer did observe the old sample repeatedly; no render gap.
        assert_eq!(w.observe(Some(1),at(90),Some(held)),Some(p));
        // The worker never published another sample for >=100ms, but a
        // fresh active arrives before the renderer observes any stale age.
        let after=worker.publish(at(120),at(120),Some(p)).unwrap();
        assert_ne!(after.continuity,held.continuity);
        assert_eq!(w.observe(Some(1),at(121),Some(after)),None);assert!(!w.neutral_ready());
        assert_eq!(w.observe(Some(1),at(130),worker.publish(at(129),at(129),None)),None);assert!(w.neutral_ready());
        assert_eq!(w.observe(Some(1),at(140),worker.publish(at(139),at(139),Some(p))),Some(p));
        assert!(worker.publish(at(138),at(138),None).is_none());
        let mut saturated=Continuity{previous:Some((at(1),at(1))),generation:u64::MAX,..Default::default()};
        assert!(saturated.publish(at(101),at(101),None).is_none());
    }
    #[test]fn delayed_publication_cannot_hide_a_receipt_expiry_between_render_ticks(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let p=Pointer{x:123,y:456};let mut worker=Continuity::default();let mut w=Window::default();
        assert_eq!(w.observe(Some(1),at(0),None),None);
        let neutral=worker.publish(at(1),at(10),None).unwrap();
        assert_eq!(w.observe(Some(1),at(11),Some(neutral)),None);
        let held=worker.publish(at(20),at(70),Some(p)).unwrap();
        assert_eq!(w.observe(Some(1),at(110),Some(held)),Some(p));
        // Request starts at 90 (<100ms after previous start), replies at
        // 130 (<80ms I/O), but the old receipt lost authority at 120.
        // The renderer observed neither the intervening stale gap nor a
        // neutral, and its two render ticks were only 30ms apart.
        let delayed=worker.publish(at(90),at(130),Some(p)).unwrap();
        assert_eq!(w.observe(Some(1),at(140),Some(delayed)),None);
        assert!(!w.neutral_ready());
    }
    #[test]fn publication_overlap_boundary_and_clock_regression_are_strict(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);let p=Pointer{x:1,y:2};let mut worker=Continuity::default();
        let first=worker.publish(at(10),at(20),None).unwrap();
        // A sequential request cannot precede the previous publication;
        // a future request start or already-expired sample cannot publish.
        assert!(worker.publish(at(19),at(21),Some(p)).is_none());
        assert!(worker.publish(at(30),at(29),None).is_none());
        assert!(worker.publish(at(30),at(130),None).is_none());
        let overlap=worker.publish(at(50),at(109),Some(p)).unwrap();
        assert_eq!(overlap.continuity,first.continuity); // old receipt still valid at +99ms
        let exact=worker.publish(at(110),at(150),Some(p)).unwrap();
        assert_ne!(exact.continuity,overlap.continuity); // >=100ms publication gap
        assert_eq!(exact.contact,overlap.contact); // no observed touch release
        assert_eq!(exact.at,at(110)); // never use publication time as receipt age
    }
    #[test]fn render_gap_and_replayed_receipt_require_fresh_neutral(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);let p=Pointer{x:123,y:456};
        let r=|ms,pointer|Some(Receipt{at:at(ms),pointer,continuity:1,contact:1});let mut w=Window::default();
        assert_eq!(w.observe(Some(1),at(0),None),None);
        assert_eq!(w.observe(Some(1),at(2),r(1,None)),None);
        assert_eq!(w.observe(Some(1),at(20),r(19,Some(p))),Some(p));
        // Rendering stalls while worker receipts stay fresh.
        assert_eq!(w.observe(Some(1),at(120),r(119,Some(p))),None);
        assert_eq!(w.observe(Some(1),at(121),r(119,None)),None);assert!(!w.neutral_ready());
        assert_eq!(w.observe(Some(1),at(125),r(119,None)),None);
        // Request started before the last stale observation but after gap.
        assert_eq!(w.observe(Some(1),at(126),r(124,None)),None);assert!(w.neutral_ready());
        assert_eq!(w.observe(Some(1),at(131),r(130,Some(p))),Some(p));
        // Same immutable current receipt can appear in more than one frame.
        assert_eq!(w.observe(Some(1),at(132),r(130,Some(p))),Some(p));
        // An older neutral must not grant ownership after the active sample.
        assert_eq!(w.observe(Some(1),at(133),r(125,None)),None);assert!(!w.neutral_ready());
        assert_eq!(w.observe(Some(1),at(134),r(133,Some(p))),None);
        assert_eq!(w.observe(Some(1),at(136),r(135,None)),None);
        assert_eq!(w.observe(Some(1),at(137),r(136,Some(p))),Some(p));
    }
    #[test]fn active_presentation_ticket_fences_expiry_release_retouch_and_worker_gap(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let p=Pointer{x:123,y:456};let moved=Pointer{x:124,y:458};let mut worker=Continuity::default();
        let mut window=Window::default();
        window.observe(Some(1),at(0),None);
        let neutral=worker.publish(at(1),at(1),None).unwrap();
        assert_eq!(window.observe(Some(1),at(2),Some(neutral)),None);
        let held=worker.publish(at(20),at(20),Some(p)).unwrap();
        assert_eq!(window.observe(Some(1),at(21),Some(held)),Some(p));
        let ticket=Active{pointer:p,epoch:1,selected:at(21),receipt:held};
        assert!(ticket.current(at(21),Some(held)));
        let moving=worker.publish(at(40),at(40),Some(moved)).unwrap();
        // Continuous movement does not cause the texture to flicker at
        // every worker update while the selected coordinate is still fresh.
        assert_eq!(moving.contact,held.contact);
        assert!(ticket.current(at(41),Some(moving)));
        assert!(!ticket.current(at(20),Some(held))); // local time before selection
        assert!(!ticket.current(at(41),None));
        let release=worker.publish(at(60),at(60),None).unwrap();
        assert!(!ticket.current(at(61),Some(release)));
        let retouch=worker.publish(at(61),at(61),Some(p)).unwrap();
        assert_eq!(retouch.continuity,held.continuity);
        assert_ne!(retouch.contact,held.contact);
        // Release and retouch were not rendered at all, even the pointer
        // coordinate is identical. The old texture has lost its authority.
        assert!(!ticket.current(at(62),Some(retouch)));
        assert_eq!(window.observe(Some(1),at(62),Some(retouch)),Some(p));
        let replacement=Active{pointer:p,epoch:1,selected:at(62),receipt:retouch};
        let still_moving=worker.publish(at(150),at(150),Some(moved)).unwrap();
        assert!(replacement.current(at(160),Some(still_moving)));
        assert!(!replacement.current(at(161),Some(still_moving))); // exactly 100 ms old
        let after_gap=worker.publish(at(250),at(250),Some(p)).unwrap();
        assert_ne!(after_gap.continuity,retouch.continuity);
        let before_gap=Active{pointer:moved,epoch:1,selected:at(151),receipt:still_moving};
        assert!(!before_gap.current(at(251),Some(after_gap)));
        let mut overflow=Continuity{contact:u64::MAX,previous_active:Some(false),..Default::default()};
        assert!(overflow.publish(at(1),at(1),Some(p)).is_none());
    }
    #[test]fn same_snapshot_active_hint_and_ticket_invalidate_when_client_retires(){
        let now=Instant::now();let at=|ms|now+Duration::from_millis(ms);
        let p=Pointer{x:12,y:34};let mut window=Window::default();let mut worker=Continuity::default();
        window.observe(Some(4),at(0),None);
        let neutral=worker.publish(at(5),at(5),None).unwrap();window.observe(Some(4),at(6),Some(neutral));
        let active=worker.publish(at(20),at(20),Some(p)).unwrap();
        let sample=window.sample(Some(4),at(21),true,Some(active));
        assert_eq!(sample.hint,WindowHint::Active);assert!(sample.advisory.is_none());assert!(window.neutral_ready());let ticket=sample.active.unwrap();assert_eq!(ticket.pointer,p);
        assert!(window.validate_active(ticket,at(22),true,Some(active)));
        // Cancellation/retirement must suppress even a still-fresh cached receipt.
        assert!(!window.validate_active(ticket,at(23),false,Some(active)));assert!(!window.neutral_ready());
        let sample=window.sample(Some(4),at(24),false,Some(active));
        assert_eq!(sample.hint,WindowHint::Offline);assert!(!window.neutral_ready());assert!(sample.active.is_none()&&sample.advisory.is_none());
        // An expired sample cannot retain a ready hint just because the
        // worker thread is still running.
        let sample=window.sample(Some(4),at(120),true,Some(active));
        assert_eq!(sample.hint,WindowHint::Connecting);assert!(!window.neutral_ready());assert!(sample.active.is_none()&&sample.advisory.is_none());
    }
    #[test]fn actionable_hints_require_accepted_receipt_not_just_fresh_transport(){
        use WindowHint::*;
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let point=Pointer{x:123,y:456};let mut worker=Continuity::default();let mut w=Window::default();
        let pre=worker.publish(at(5),at(10),None).unwrap();
        let sample=w.sample(Some(1),at(10),true,Some(pre));
        assert_eq!(sample.hint,WaitingFrame);assert!(sample.advisory.is_none()&&sample.active.is_none());
        let held=worker.publish(at(15),at(16),Some(point)).unwrap();
        let sample=w.sample(Some(1),at(17),true,Some(held));
        assert_eq!(sample.hint,Release);assert!(!sample.advisory.unwrap().ready&&sample.active.is_none());
        let neutral=worker.publish(at(18),at(18),None).unwrap();
        let sample=w.sample(Some(1),at(19),true,Some(neutral));
        assert_eq!(sample.hint,Ready);assert!(sample.advisory.unwrap().ready&&sample.active.is_none());
        let active=worker.publish(at(20),at(20),Some(point)).unwrap();
        let sample=w.sample(Some(1),at(21),true,Some(active));
        assert_eq!(sample.hint,Active);assert!(sample.advisory.is_none());assert_eq!(sample.active.unwrap().pointer,point);
        // Old but transport-fresh neutral must not revive READY.
        let sample=w.sample(Some(1),at(22),true,Some(neutral));
        assert_eq!(sample.hint,WaitingFrame);assert!(sample.advisory.is_none()&&sample.active.is_none());
        let new_neutral=worker.publish(at(23),at(23),None).unwrap();
        let sample=w.sample(Some(1),at(24),true,Some(new_neutral));assert_eq!(sample.hint,Ready);
        // Menu-open boundary invalidates even that exact valid neutral.
        let sample=w.sample(Some(2),at(25),true,Some(new_neutral));
        assert_eq!(sample.hint,WaitingFrame);assert!(sample.advisory.is_none()&&sample.active.is_none());
        let sample=w.sample(Some(2),at(123),true,Some(new_neutral));assert_eq!(sample.hint,Connecting);
        let sample=w.sample(Some(2),at(124),false,Some(new_neutral));assert_eq!(sample.hint,Offline);
    }
    #[test]fn advisory_ticket_rejects_exact_expiry_regression_contact_aba_and_gap(){
        use WindowHint::*;
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let point=Pointer{x:123,y:456};let moving=Pointer{x:124,y:458};
        for ready in [true,false]{
            let mut worker=Continuity::default();let mut w=Window::default();
            let state=if ready{None}else{Some(point)};
            w.sample(Some(1),at(0),true,None);
            let accepted=worker.publish(at(10),at(10),state).unwrap();
            let sample=w.sample(Some(1),at(11),true,Some(accepted));
            assert_eq!(sample.hint,if ready{Ready}else{Release});
            let ticket=sample.advisory.unwrap();
            let continuation=worker.publish(at(20),at(21),if ready{None}else{Some(moving)}).unwrap();
            assert!(w.validate_advisory(ticket,at(22),true,Some(continuation)));
            assert!(!ticket.current(at(10),Some(accepted))); // local time prior to selection
            assert!(!ticket.current(at(22),Some(Receipt{at:at(9),..accepted})));
            assert!(!ticket.current(at(22),Some(Receipt{at:at(23),..continuation})));
            if !ready{assert!(!ticket.current(at(22),Some(Receipt{pointer:Some(moving),..accepted})));}
            // Skip the intervening opposite touch and return to same state.
            let opposite=if ready{Some(point)}else{None};
            let flip=worker.publish(at(25),at(25),opposite).unwrap();assert!(!ticket.current(at(26),Some(flip)));
            let aba=worker.publish(at(26),at(26),state).unwrap();
            assert_eq!(aba.continuity,accepted.continuity);assert_ne!(aba.contact,accepted.contact);
            assert!(!w.validate_advisory(ticket,at(27),true,Some(aba)));
            // A new accepted receipt can support a new advisory after loss.
            let sample=w.sample(Some(1),at(28),true,Some(aba));assert_eq!(sample.hint,if ready{Ready}else{Release});
            let renewed=sample.advisory.unwrap();
            let fresh=worker.publish(at(100),at(100),state).unwrap();
            assert!(renewed.current(at(125),Some(fresh))); // selected 26 receipt is 99ms old
            assert!(!renewed.current(at(126),Some(fresh))); // EXACT existing F1 limit
            assert!(!renewed.current(at(126),None));
            let new_gap=worker.publish(at(200),at(200),state).unwrap();
            let before_gap=Advisory{receipt:fresh,selected:at(101),..renewed};
            assert_ne!(new_gap.continuity,fresh.continuity);
            assert!(!before_gap.current(at(201),Some(new_gap)));
        }
    }
    #[test]fn advisory_validation_failure_does_not_authorize_another_window_or_retired_link(){
        use WindowHint::*;
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let point=Pointer{x:123,y:456};
        for ready in [true,false]{
            let mut worker=Continuity::default();let mut w=Window::default();
            let state=if ready{None}else{Some(point)};
            w.sample(Some(1),at(0),true,None);
            let first=worker.publish(at(1),at(1),state).unwrap();
            let old=w.sample(Some(1),at(2),true,Some(first)).advisory.unwrap();
            let sample=w.sample(Some(2),at(3),true,Some(first));assert_eq!(sample.hint,WaitingFrame);
            assert!(!w.validate_advisory(old,at(4),true,Some(first)));
            let new=worker.publish(at(5),at(6),state).unwrap();
            let sample=w.sample(Some(2),at(7),true,Some(new));assert_eq!(sample.hint,if ready{Ready}else{Release});
            let ticket=sample.advisory.unwrap();assert!(w.validate_advisory(ticket,at(8),true,Some(new)));
            assert!(!w.validate_advisory(old,at(8),true,Some(new)));
            assert!(w.validate_advisory(ticket,at(8),true,Some(new))); // old ticket never mutated second epoch
            assert!(!w.validate_advisory(ticket,at(9),false,Some(new)));
            let sample=w.sample(Some(2),at(10),false,Some(new));assert_eq!(sample.hint,Offline);
            assert!(sample.advisory.is_none()&&sample.active.is_none()&&!w.neutral_ready());
        }
    }
    #[test]fn real_local_socket_lifecycle_and_open_ticket(){let t=[7;16];let l=TcpListener::bind(("127.0.0.1",0)).unwrap();let port=l.local_addr().unwrap().port();
        let server=thread::spawn(move||{let (mut s,_)=l.accept().unwrap();s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();let mut q=[0;32];
            for seq in 1..=4{s.read_exact(&mut q).unwrap();assert_eq!(q,request(t,seq));s.write_all(&response(t,seq,123,456,1)).unwrap();}
            // Wrong sequence retires the real client and no stale pointer survives.
            s.read_exact(&mut q).unwrap();s.write_all(&response(t,4,0,0,0)).unwrap();});
        let mut client=Client::start(port,t);let opened=Instant::now();let deadline=Instant::now()+Duration::from_secs(2);let mut seen=false;
        while Instant::now()<deadline&&client.status()!="retired"{if let Some(p)=client.pointer_after(opened){assert_eq!(p,Pointer{x:123,y:456});seen=true;assert!(client.pointer_after(Instant::now()+Duration::from_secs(1)).is_none());}thread::sleep(Duration::from_millis(2));}
        assert!(seen);assert_eq!(client.status(),"retired");assert!(client.pointer_after(opened).is_none());client.stop();server.join().unwrap();}
    #[test]fn real_socket_window_requires_neutral_before_representing_held_pointer(){
        let t=[6;16];let l=TcpListener::bind(("127.0.0.1",0)).unwrap();let port=l.local_addr().unwrap().port();
        let server=thread::spawn(move||{let (mut s,_)=l.accept().unwrap();s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();let mut q=[0;32];
            // Old held pointer, then release, then a different pointer.
            for seq in 1..=12{s.read_exact(&mut q).unwrap();assert_eq!(q,request(t,seq));let(x,y,active)=if seq<=4{(9,8,1)}else if seq<=8{(0,0,0)}else{(123,456,1)};s.write_all(&response(t,seq,x,y,active)).unwrap();}
            s.read_exact(&mut q).unwrap();s.write_all(&response(t,12,0,0,0)).unwrap();});
        let mut c=Client::start(port,t);let mut window=Window::default();let limit=Instant::now()+Duration::from_secs(2);let mut accepted=false;
        while c.status()!="retired"&&Instant::now()<limit{
            if let Some(p)=c.window_pointer(&mut window,Some(1)){assert_eq!(p,Pointer{x:123,y:456});accepted=true;}
            thread::sleep(Duration::from_millis(2));
        }
        assert!(accepted);assert_eq!(c.status(),"retired");assert!(c.window_pointer(&mut window,Some(1)).is_none());c.stop();server.join().unwrap();
    }
    #[test]fn stale_receipt_and_dribbled_reply_timeout(){let t=[8;16];let l=TcpListener::bind(("127.0.0.1",0)).unwrap();let port=l.local_addr().unwrap().port();
        let server=thread::spawn(move||{let (mut s,_)=l.accept().unwrap();s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();let mut q=[0;32];s.read_exact(&mut q).unwrap();s.write_all(&response(t,1,1,2,1)).unwrap();s.read_exact(&mut q).unwrap();let b=response(t,2,1,2,1);for byte in b{if s.write_all(&[byte]).is_err(){break;}thread::sleep(Duration::from_millis(12));}});
        let mut c=Client::start(port,t);let opened=Instant::now();let deadline=opened+Duration::from_secs(2);while c.status()!="retired"&&Instant::now()<deadline{thread::sleep(Duration::from_millis(5));}assert_eq!(c.status(),"retired");assert!(c.pointer_after(opened).is_none());c.stop();server.join().unwrap();}
    #[test]
    #[ignore="requires compiled production Java wire fixture"]
    fn actual_java_companion_client(){
        use std::{io::{BufRead,BufReader},process::{Command,Stdio}};
        let classes=std::env::var("VRFUSION_F1_JVM_CLASSES").expect("compiled fixture class path");
        let mut child=Command::new("java").args(["-cp",&classes,"com.vrfusion.tracker.CompanionWireSessionTest","fixture"])
            .stdout(Stdio::piped()).spawn().expect("launch fixture");
        let mut line=String::new();let result=BufReader::new(child.stdout.take().unwrap()).read_line(&mut line);
        let port=result.ok().and_then(|_|line.trim().strip_prefix("PORT ")).and_then(|s|s.parse::<u16>().ok());
        let Some(port)=port else{let _=child.kill();let _=child.wait();panic!("fixture did not bind");};
        let mut c=Client::start(port,[7;16]);let opened=Instant::now();
        let limit=opened+Duration::from_secs(3);let(mut active,mut neutral_after)=(false,false);
        while Instant::now()<limit&&c.status()!="retired"{
            if let Some(p)=c.pointer_after(opened){assert_eq!(p,Pointer{x:16384,y:65535});active=true;}
            else if active&&c.status()=="ready"{neutral_after=true;}
            thread::sleep(Duration::from_millis(4));
        }
        let retired=c.status()=="retired"&&c.pointer_after(opened).is_none();c.stop();
        let status=child.wait().expect("fixture exit");
        assert!(status.success()&&active&&neutral_after&&retired);
    }
}
