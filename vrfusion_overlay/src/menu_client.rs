//! Explicit, connection-scoped C5 view-only menu transport. No command verbs.
use std::{ffi::c_void, ptr::null_mut, sync::{Arc,Mutex, atomic::{AtomicBool,AtomicU64,Ordering}}, thread, time::Duration};
const FRAME_MS:u64=100;
const REQUEST_MAGIC:u32=0x31513543;
const REPLY_MAGIC:u32=0x31523543;
const WAIT_TIMEOUT:u32=258;
type Handle=*mut c_void;
#[repr(C)] struct Overlapped { internal:usize, internal_high:usize, offset:u64, event:Handle }
#[repr(C)] #[derive(Default)] struct FileTime { low:u32, high:u32 }
#[link(name="kernel32")]
extern "system" {
    fn CreateFileW(name:*const u16,access:u32,share:u32,security:Handle,disposition:u32,flags:u32,template:Handle)->Handle;
    fn CloseHandle(h:Handle)->i32;
    fn CreateEventW(security:Handle,manual:i32,initial:i32,name:*const u16)->Handle;
    fn WaitForSingleObject(h:Handle,ms:u32)->u32;
    fn GetLastError()->u32;
    fn GetNamedPipeServerProcessId(pipe:Handle,pid:*mut u32)->i32;
    fn SetNamedPipeHandleState(pipe:Handle,mode:*const u32,max:*const u32,timeout:*const u32)->i32;
    fn OpenProcess(access:u32,inherit:i32,pid:u32)->Handle;
    fn GetProcessTimes(h:Handle,created:*mut FileTime,exit:*mut FileTime,kernel:*mut FileTime,user:*mut FileTime)->i32;
    fn ReadFile(h:Handle,buf:*mut u8,len:u32,actual:*mut u32,ol:*mut Overlapped)->i32;
    fn WriteFile(h:Handle,buf:*const u8,len:u32,actual:*mut u32,ol:*mut Overlapped)->i32;
    fn GetOverlappedResult(h:Handle,ol:*mut Overlapped,actual:*mut u32,wait:i32)->i32;
    fn CancelIoEx(h:Handle,ol:*mut Overlapped)->i32;
    fn GetTickCount64()->u64;
}
#[link(name="bcrypt")]
extern "system" {fn BCryptGenRandom(alg:Handle,buf:*mut u8,len:u32,flags:u32)->i32;}
struct Owned(Handle);
impl Owned {fn new(h:Handle)->Option<Self>{if h.is_null()||h as isize == -1 {None}else{Some(Self(h))}}}
impl Drop for Owned {fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Config{pub slot:u32,pub pid:u32,pub created:u64,pub reading:bool,pub companion_port:Option<u16>}
impl Config {
    pub fn parse(args:&[String])->Result<Option<Self>,()> {
        if args.is_empty(){return Ok(None);}
        if !matches!(args.len(),4|6)||!matches!(args[0].as_str(),"--view-menu"|"--view-menu-reading"){return Err(());}
        fn canonical<T:std::str::FromStr+ToString>(s:&str)->Result<T,()>{let n:T=s.parse().map_err(|_|())?;if n.to_string()!=s{return Err(());}Ok(n)}
        let companion_port=if args.len()==6{if args[4]!="--companion-port"{return Err(());}let p:u16=canonical(&args[5])?;if p==0{return Err(());}Some(p)}else{None};
        let c=Self{slot:canonical(&args[1])?,pid:canonical(&args[2])?,created:canonical(&args[3])?,reading:args[0]=="--view-menu-reading",companion_port};
        if c.slot>3||c.pid==0||c.created==0{return Err(());}Ok(Some(c))
    }
}
fn now()->u64{unsafe{GetTickCount64()}}
fn fresh(stamp:u64,at:u64,limit:u64)->bool{stamp!=0&&at.checked_sub(stamp).is_some_and(|age|age<limit)}
// An expired render heartbeat cannot be revived by the next frame, even
// if the pipe worker was blocked and did not observe the intervening gap.
fn renew_render(stamp:&AtomicU64,at:u64)->bool{
    let previous=stamp.load(Ordering::Acquire);
    fresh(previous,at,FRAME_MS)&&stamp.compare_exchange(previous,at,Ordering::AcqRel,Ordering::Acquire).is_ok()
}
fn put32(b:&mut [u8],i:usize,v:u32){b[i..i+4].copy_from_slice(&v.to_le_bytes());}
fn put64(b:&mut [u8],i:usize,v:u64){b[i..i+8].copy_from_slice(&v.to_le_bytes());}
fn u32at(b:&[u8],i:usize)->u32{u32::from_le_bytes(b[i..i+4].try_into().unwrap())}
fn u64at(b:&[u8],i:usize)->u64{u64::from_le_bytes(b[i..i+8].try_into().unwrap())}
fn request(c:Config,nonce:[u64;2],seq:u64)->[u8;56]{
    let mut b=[0;56];put32(&mut b,0,REQUEST_MAGIC);put32(&mut b,4,1);put32(&mut b,8,56);put32(&mut b,12,c.slot);put32(&mut b,16,c.pid);
    put64(&mut b,24,c.created);put64(&mut b,32,nonce[0]);put64(&mut b,40,nonce[1]);put64(&mut b,48,seq);b
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Receipt{state:u32,session:u64,observed:u64,visible:bool}
fn decode(b:&[u8;64],nonce:[u64;2],seq:u64,session:Option<u64>,at:u64)->Option<Receipt>{
    let state=u32at(b,12);let id=u64at(b,40);let stamp=u64at(b,48);let visible=u32at(b,56);
    if u32at(b,0)!=REPLY_MAGIC||u32at(b,4)!=1||u32at(b,8)!=64||!(1..=3).contains(&state)||
        u64at(b,16)!=nonce[0]||u64at(b,24)!=nonce[1]||u64at(b,32)!=seq||id==0||session.is_some_and(|v|v!=id)||visible>1||u32at(b,60)!=0||
        (visible!=0&&state!=2)||(state==2&&!fresh(stamp,at,FRAME_MS)){return None;}
    Some(Receipt{state,session:id,observed:stamp,visible:visible==1})
}
fn peer(pipe:&Owned,c:Config)->Option<Owned>{unsafe{
    let mut pid=0;if GetNamedPipeServerProcessId(pipe.0,&mut pid)==0||pid!=c.pid{return None;}
    let h=Owned::new(OpenProcess(0x0010_1000,0,pid))?; // SYNCHRONIZE | QUERY_LIMITED_INFORMATION
    let (mut created,mut exit,mut kernel,mut user)=(FileTime::default(),FileTime::default(),FileTime::default(),FileTime::default());
    if GetProcessTimes(h.0,&mut created,&mut exit,&mut kernel,&mut user)==0||((created.high as u64)<<32|created.low as u64)!=c.created||
        WaitForSingleObject(h.0,0)!=WAIT_TIMEOUT||GetNamedPipeServerProcessId(pipe.0,&mut pid)==0||pid!=c.pid{return None;}Some(h)
}}
fn transfer(pipe:&Owned,b:&mut [u8],write:bool)->bool{unsafe{
    let Some(event)=Owned::new(CreateEventW(null_mut(),1,0,std::ptr::null())) else{return false;};
    let mut ol=Overlapped{internal:0,internal_high:0,offset:0,event:event.0};let mut actual=0;
    let r=if write{WriteFile(pipe.0,b.as_ptr(),b.len() as u32,null_mut(),&mut ol)}else{ReadFile(pipe.0,b.as_mut_ptr(),b.len() as u32,null_mut(),&mut ol)};
    if r==0 {if GetLastError()!=997{return false;} // IO_PENDING, not MORE_DATA
        if WaitForSingleObject(event.0,60)!=0{CancelIoEx(pipe.0,&mut ol);GetOverlappedResult(pipe.0,&mut ol,&mut actual,1);return false;}}
    GetOverlappedResult(pipe.0,&mut ol,&mut actual,0)!=0&&actual==b.len() as u32
}}
// Only locally verified receipt windows. A close observed by the pipe worker
// is not lost when the render thread skips that intermediate frame.
#[derive(Default)]struct Visibility{stamp:u64,epoch:u64,last_observed:u64}
impl Visibility{
    fn close(&mut self){self.stamp=0;}
    fn observe(&mut self,r:Receipt,at:u64)->bool{
        if r.state!=2{self.close();return true;}
        if !fresh(r.observed,at,FRAME_MS)||r.observed<self.last_observed{self.close();return false;}
        self.last_observed=r.observed;
        if !r.visible{self.close();return true;}
        if !fresh(self.stamp,at,FRAME_MS){let Some(next)=self.epoch.checked_add(1)else{self.close();return false;};self.epoch=next;}
        self.stamp=r.observed;true
    }
    fn window(&self,at:u64)->Option<u64>{(self.epoch!=0&&fresh(self.stamp,at,FRAME_MS)).then_some(self.epoch)}
}
struct Shared{run:AtomicBool,armed:AtomicBool,render:AtomicU64,visible:Mutex<Visibility>}
pub struct Client{shared:Arc<Shared>,thread:Option<thread::JoinHandle<()>>}
impl Client {
    pub fn start(c:Config)->Self{Self::start_at(c,r"\\.\pipe\VRFusionC5ViewMenuV1".to_owned())}
    fn start_at(c:Config,name:String)->Self{
        let shared=Arc::new(Shared{run:AtomicBool::new(true),armed:AtomicBool::new(false),render:AtomicU64::new(now()),visible:Mutex::new(Visibility::default())});
        let state=shared.clone();let join=thread::Builder::new().name("vrfusion-c5-owner".into()).spawn(move||{run(c,&state,&name);state.run.store(false,Ordering::Release);if let Ok(mut v)=state.visible.lock(){v.close();}});
        if join.is_err(){shared.run.store(false,Ordering::Release);}
        Self{shared,thread:join.ok()}
    }
    pub fn healthy(&self)->bool{self.shared.run.load(Ordering::Acquire)}
    pub fn armed(&self)->bool{self.healthy()&&self.shared.armed.load(Ordering::Acquire)}
    pub fn rendered(&self)->bool{
        if !self.healthy(){return false;}
        if !renew_render(&self.shared.render,now()){self.cancel();return false;}
        self.healthy()
    }
    fn render_live(&self)->bool{self.healthy()&&fresh(self.shared.render.load(Ordering::Acquire),now(),FRAME_MS)}
    pub(super) fn visible_window(&self)->Option<u64>{
        if !self.render_live(){return None;}
        let window=self.shared.visible.lock().ok()?.window(now());
        if self.render_live(){window}else{None}
    }
    #[cfg(test)]pub fn visible(&self)->bool{self.visible_window().is_some()}
    pub fn cancel(&self){self.shared.run.store(false,Ordering::Release);if let Ok(mut v)=self.shared.visible.lock(){v.close();}}
    pub fn stop(&mut self){self.cancel();if let Some(t)=self.thread.take(){let _=t.join();}}
}
impl Drop for Client{fn drop(&mut self){self.stop();}}
fn run(c:Config,s:&Shared,name:&str){
    let name:Vec<u16>=name.encode_utf16().chain([0]).collect();
    // One open attempt: no reconnect/re-arm after any failure. Explicit new session required.
    let Some(pipe)=Owned::new(unsafe{CreateFileW(name.as_ptr(),0xc0000000,0,null_mut(),3,0x40110000,null_mut())}) else{return;}; // overlapped + identification SQOS
    let Some(process)=peer(&pipe,c) else{return;};
    if unsafe{SetNamedPipeHandleState(pipe.0,&2,std::ptr::null(),std::ptr::null())}==0{return;}
    let mut nonce=[0u64;2];if unsafe{BCryptGenRandom(null_mut(),nonce.as_mut_ptr().cast(),16,2)}<0||nonce.contains(&0){return;}
    let mut seq=1u64;let mut session=None;let pending_start=now();let mut armed=false;
    while s.run.load(Ordering::Acquire)&&fresh(s.render.load(Ordering::Acquire),now(),FRAME_MS)&&unsafe{WaitForSingleObject(process.0,0)}==WAIT_TIMEOUT{
        let mut q=request(c,nonce,seq);let mut reply=[0;64];
        if !transfer(&pipe,&mut q,true)||!transfer(&pipe,&mut reply,false)||unsafe{WaitForSingleObject(process.0,0)}!=WAIT_TIMEOUT{return;}
        let at=now();let Some(r)=decode(&reply,nonce,seq,session,at) else{return;};
        if r.state==3||(armed&&r.state!=2)||(r.state==1&&!fresh(pending_start,at,250)){return;}
        armed|=r.state==2;session=Some(r.session);
        if !s.run.load(Ordering::Acquire)||!fresh(s.render.load(Ordering::Acquire),at,FRAME_MS){return;}
        {let Ok(mut v)=s.visible.lock()else{return;};let publish=now();if !s.run.load(Ordering::Acquire)||!fresh(s.render.load(Ordering::Acquire),publish,FRAME_MS)||!v.observe(r,publish){return;}}
        s.armed.store(armed,Ordering::Release);
        let Some(next)=seq.checked_add(1)else{return;};seq=next;thread::sleep(Duration::from_millis(25));
    }
}
#[cfg(test)] mod tests{
    use super::*;
    #[test]fn config_and_wire(){let c=Config{slot:2,pid:11,created:22,reading:false,companion_port:None};let a=|v:&[&str]|v.iter().map(|x|x.to_string()).collect::<Vec<_>>();
        assert_eq!(Config::parse(&[]),Ok(None));assert_eq!(Config::parse(&a(&["--view-menu-reading","2","11","22"])),Ok(Some(Config{reading:true,..c})));assert_eq!(Config::parse(&a(&["--view-menu","2","11","22"])),Ok(Some(c)));
        for v in [["--view-menu","02","11","22"],["--view-menu","4","11","22"],["--view-menu","2","0","22"],["--view-menu","2","11","0"]]{assert!(Config::parse(&a(&v)).is_err());}
        let q=request(c,[7,9],1);assert_eq!(&q[..4],b"C5Q1");assert_eq!(u32at(&q,12),2);assert_eq!(u64at(&q,24),22);assert_eq!(u64at(&q,48),1);
    }
    #[test]fn expired_render_heartbeat_cannot_be_renewed(){
        let stamp=AtomicU64::new(1000);
        assert!(renew_render(&stamp,1099));assert_eq!(stamp.load(Ordering::Acquire),1099);
        assert!(!renew_render(&stamp,1199));assert_eq!(stamp.load(Ordering::Acquire),1099);
        assert!(!renew_render(&stamp,1200));assert_eq!(stamp.load(Ordering::Acquire),1099);
        let stamp=AtomicU64::new(2000);
        assert!(!renew_render(&stamp,1999));assert_eq!(stamp.load(Ordering::Acquire),2000);
        assert!(!renew_render(&AtomicU64::new(0),1));
    }
    #[test]fn receipt_windows_survive_skipped_close_and_expired_gap(){
        let r=|observed,visible|Receipt{state:2,session:1,observed,visible};let mut v=Visibility::default();
        assert!(v.observe(r(1000,true),1001));let first=v.window(1001).unwrap();
        assert!(v.observe(r(1020,true),1021));assert_eq!(v.window(1021),Some(first));
        // Both replies land before the next render: the next visible lease
        // must have a different identity even without a rendered false frame.
        assert!(v.observe(r(1040,false),1041));assert!(v.observe(r(1060,true),1061));let second=v.window(1061).unwrap();assert_ne!(first,second);
        assert_eq!(v.window(1160),None);assert!(v.observe(r(1160,true),1160));let third=v.window(1160).unwrap();assert_ne!(second,third);
        assert!(!v.observe(r(1159,true),1161));assert_eq!(v.window(1161),None);
        v.epoch=u64::MAX;assert!(!v.observe(r(1180,true),1181));assert_eq!(v.window(1181),None);
    }
    #[test]fn reply_exact_and_fresh(){let mut b=[0u8;64];for (i,v) in [(0,REPLY_MAGIC),(4,1),(8,64),(12,2),(56,1)]{put32(&mut b,i,v);}
        for(i,v)in[(16,7),(24,9),(32,1),(40,3),(48,1000)]{put64(&mut b,i,v);}
        assert!(decode(&b,[7,9],1,None,1099).unwrap().visible);assert!(decode(&b,[7,9],1,Some(3),1100).is_none());assert!(decode(&b,[7,9],1,None,999).is_none());
        assert!(decode(&b,[7,9],2,None,1001).is_none());assert!(decode(&b,[7,8],1,None,1001).is_none());assert!(decode(&b,[7,9],1,Some(4),1001).is_none());
        put32(&mut b,12,3);assert!(decode(&b,[7,9],1,None,1001).is_none());put32(&mut b,56,0);assert_eq!(decode(&b,[7,9],1,None,1100).unwrap().state,3);
    }
}

#[cfg(test)] mod pipe_fixture{
    use super::*;
    use std::{io::{BufRead,BufReader},process::{Child,Command,Stdio},time::Instant};
    struct OwnedChild(Child);
    impl Drop for OwnedChild{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    #[test]
    #[ignore="requires separately built Windows C5 synthetic driver fixture"]
    fn actual_cpp_pipe_owner_client(){
        let exe=std::env::var_os("VRFUSION_C5_FIXTURE").expect("fixture executable");
        let mut child=OwnedChild(Command::new(exe).stdout(Stdio::piped()).spawn().expect("start fixture"));
        let mut first=String::new();BufReader::new(child.0.stdout.take().unwrap()).read_line(&mut first).unwrap();
        let parts:Vec<_>=first.split_whitespace().collect();assert_eq!(parts.len(),3);
        let c=Config{slot:2,pid:parts[0].parse().unwrap(),created:parts[1].parse().unwrap(),reading:false,companion_port:None};let name=parts[2].to_owned();
        let mut wrong=Client::start_at(Config{created:c.created+1,..c},name.clone());
        let deadline=Instant::now()+Duration::from_secs(1);while wrong.healthy()&&Instant::now()<deadline{wrong.rendered();thread::sleep(Duration::from_millis(10));}
        assert!(!wrong.healthy());assert!(!wrong.visible());wrong.stop();thread::sleep(Duration::from_millis(100));
        // Bypass only the fixture client validator, not the real worker: the
        // actual server must reject oversized messages and wrong target IDs.
        for malformed in [true,false]{
            let wide:Vec<u16>=name.encode_utf16().chain([0]).collect();
            let pipe=Owned::new(unsafe{CreateFileW(wide.as_ptr(),0xc0000000,0,null_mut(),3,0x40110000,null_mut())}).expect("fixture pipe");
            assert!(peer(&pipe,c).is_some());assert_ne!(unsafe{SetNamedPipeHandleState(pipe.0,&2,std::ptr::null(),std::ptr::null())},0);
            let wire=request(if malformed{c}else{Config{pid:c.pid+1,..c}},[11,22],1);
            let mut q=wire.to_vec();if malformed{q.push(0);}
            assert!(transfer(&pipe,&mut q,true));let mut response=[0u8;64];assert!(!transfer(&pipe,&mut response,false));
            drop(pipe);thread::sleep(Duration::from_millis(100));
        }
        let mut client=Client::start_at(c,name);let deadline=Instant::now()+Duration::from_secs(2);let mut seen=false;
        while client.healthy()&&Instant::now()<deadline{client.rendered();seen|=client.visible();thread::sleep(Duration::from_millis(10));}
        assert!(seen,"actual C++ server receipt not observed");assert!(!client.healthy(),"route change did not revoke client");assert!(!client.visible());client.stop();
        assert!(child.0.wait().unwrap().success());
    }
}