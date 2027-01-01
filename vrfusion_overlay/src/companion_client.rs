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
#[derive(Clone,Copy)] struct Receipt{at:Instant,pointer:Option<Pointer>,continuity:u64}
// The worker, not the renderer, sees all completed exchanges. Carry a
// generation across publication so a skipped stale interval cannot look
// continuous merely because the newest receipt is fresh.
#[derive(Default)] struct Continuity{previous:Option<Instant>,generation:u64}
impl Continuity{
    fn publish(&mut self,at:Instant,pointer:Option<Pointer>)->Option<Receipt>{
        if let Some(previous)=self.previous{
            if at.checked_duration_since(previous)?>=FRESH{self.generation=self.generation.checked_add(1)?;}
        }else{self.generation=1;}
        self.previous=Some(at);
        Some(Receipt{at,pointer,continuity:self.generation})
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
        let Some(r)=receipt.filter(|r|r.continuity!=0&&r.at>opened&&now.checked_duration_since(r.at).is_some_and(|age|age<FRESH))else{
            // Fence the transition once, not every stale render. Repeated
            // old samples must not keep pushing the opening time forward.
            if self.last_receipt.is_some(){self.revoke(now);}else{self.neutral_seen=false;}
            return None;
        };
        if let Some(last)=self.last_receipt{
            if r.continuity<last.continuity||r.at<last.at||
                (r.at==last.at&&(r.continuity!=last.continuity||r.pointer!=last.pointer)){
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
    pub fn window_pointer(&self,window:&mut Window,epoch:Option<u64>)->Option<Pointer>{let receipt=self.current();window.observe(epoch,Instant::now(),receipt)}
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
        let Some(receipt)=continuity.publish(started,pointer)else{return;};
        if !state.run.load(Ordering::Acquire){return;}if let Ok(mut latest)=state.latest.lock(){*latest=Some(receipt);}else{return;}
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
        let r=|ms,pointer|Some(Receipt{at:at(ms),pointer,continuity:1});let mut w=Window::default();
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
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);let p=Pointer{x:123,y:456};let r=|ms,pointer|Some(Receipt{at:at(ms),pointer,continuity:1});let mut w=Window::default();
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
        let neutral=worker.publish(at(1),None).unwrap();
        assert_eq!(w.observe(Some(1),at(2),Some(neutral)),None);assert!(w.neutral_ready());
        let held=worker.publish(at(20),Some(p)).unwrap();
        assert_eq!(w.observe(Some(1),at(21),Some(held)),Some(p));
        // Renderer did observe the old sample repeatedly; no render gap.
        assert_eq!(w.observe(Some(1),at(90),Some(held)),Some(p));
        // The worker never published another sample for >=100ms, but a
        // fresh active arrives before the renderer observes any stale age.
        let after=worker.publish(at(120),Some(p)).unwrap();
        assert_ne!(after.continuity,held.continuity);
        assert_eq!(w.observe(Some(1),at(121),Some(after)),None);assert!(!w.neutral_ready());
        assert_eq!(w.observe(Some(1),at(130),worker.publish(at(129),None)),None);assert!(w.neutral_ready());
        assert_eq!(w.observe(Some(1),at(140),worker.publish(at(139),Some(p))),Some(p));
        assert!(worker.publish(at(138),None).is_none());
        let mut saturated=Continuity{previous:Some(at(1)),generation:u64::MAX};
        assert!(saturated.publish(at(101),None).is_none());
    }
    #[test]fn render_gap_and_replayed_receipt_require_fresh_neutral(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);let p=Pointer{x:123,y:456};
        let r=|ms,pointer|Some(Receipt{at:at(ms),pointer,continuity:1});let mut w=Window::default();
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
