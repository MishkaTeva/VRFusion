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
#[derive(Clone,Copy)] struct Receipt{at:Instant,pointer:Option<Pointer>}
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
    pub fn pointer_after(&self,opened:Instant)->Option<Pointer>{let r=self.current()?;if r.at<opened{return None;}r.pointer}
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
    let mut seq=1u64;
    while state.run.load(Ordering::Acquire){
        let mut b=[0;48];if exchange(&mut s,&request(token,seq),&mut b,state).is_none(){return;}
        let Some(pointer)=decode(&b,token,seq)else{return;};
        if !state.run.load(Ordering::Acquire){return;}if let Ok(mut latest)=state.latest.lock(){*latest=Some(Receipt{at:Instant::now(),pointer});}else{return;}
        if seq==i64::MAX as u64{return;}seq+=1;thread::sleep(Duration::from_millis(20));
    }
}
#[cfg(test)] mod tests{
    use super::*;use std::net::TcpListener;
    fn response(t:[u8;16],seq:u64,x:u32,y:u32,active:u32)->[u8;48]{let mut b=[0;48];b[..4].copy_from_slice(&REPLY_MAGIC.to_le_bytes());b[4..8].copy_from_slice(&1u32.to_le_bytes());b[8..24].copy_from_slice(&t);b[24..32].copy_from_slice(&seq.to_le_bytes());b[32..36].copy_from_slice(&x.to_le_bytes());b[36..40].copy_from_slice(&y.to_le_bytes());b[40..44].copy_from_slice(&active.to_le_bytes());b}
    #[test]fn exact_wire(){let t=challenge("0123456789abcdef0123456789abcdef").unwrap();assert_eq!(&request(t,1)[..4],b"F1Q1");assert!(challenge("0123456789ABCDEF0123456789abcdef").is_none());
        assert_eq!(decode(&response(t,1,16384,65535,1),t,1),Some(Some(Pointer{x:16384,y:65535})));assert_eq!(decode(&response(t,2,0,0,0),t,2),Some(None));
        assert!(decode(&response(t,1,65536,0,1),t,1).is_none());assert!(decode(&response(t,1,1,0,0),t,1).is_none());assert!(decode(&response(t,1,0,0,2),t,1).is_none());assert!(decode(&response(t,1,0,0,0),t,2).is_none());assert!(decode(&response(t,1,0,0,0),[2;16],1).is_none());}
    #[test]fn real_local_socket_lifecycle_and_open_ticket(){let t=[7;16];let l=TcpListener::bind(("127.0.0.1",0)).unwrap();let port=l.local_addr().unwrap().port();
        let server=thread::spawn(move||{let (mut s,_)=l.accept().unwrap();s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();let mut q=[0;32];
            for seq in 1..=4{s.read_exact(&mut q).unwrap();assert_eq!(q,request(t,seq));s.write_all(&response(t,seq,123,456,1)).unwrap();}
            // Wrong sequence retires the real client and no stale pointer survives.
            s.read_exact(&mut q).unwrap();s.write_all(&response(t,4,0,0,0)).unwrap();});
        let mut client=Client::start(port,t);let opened=Instant::now();let deadline=Instant::now()+Duration::from_secs(2);let mut seen=false;
        while Instant::now()<deadline&&client.status()!="retired"{if let Some(p)=client.pointer_after(opened){assert_eq!(p,Pointer{x:123,y:456});seen=true;assert!(client.pointer_after(Instant::now()+Duration::from_secs(1)).is_none());}thread::sleep(Duration::from_millis(2));}
        assert!(seen);assert_eq!(client.status(),"retired");assert!(client.pointer_after(opened).is_none());client.stop();server.join().unwrap();}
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
