//! Session-local Kinect inventory. No device ID, preference persistence or automatic restart.
use std::sync::mpsc::{self,Receiver,TryRecvError};
use std::sync::{Arc,Mutex};
use std::time::{Duration,Instant};
const TTL:Duration=Duration::from_secs(2);
const POLL:Duration=Duration::from_millis(750);
const PENDING:Duration=Duration::from_secs(8);
const MAX_REPLY:usize=256;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum State { Waiting,Initializing,Active,Unavailable,Failed,Disconnected,Stopped }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum Feedback { Queued,Stale,Locked,Invalid,Unavailable,Unknown }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum SensorStatus { Ready,Unavailable,Initializing,Bandwidth,NotConnected,NotReady,NotPowered,InUse,NotGenuine,NotSupported }
impl SensorStatus {
    pub fn ready(self)->bool{self==Self::Ready}
    fn parse(token:&str,detailed:bool)->Option<Self>{
        Some(match token {
            "READY"=>Self::Ready,"UNAVAILABLE"=>Self::Unavailable,
            "INITIALIZING" if detailed=>Self::Initializing,"BANDWIDTH" if detailed=>Self::Bandwidth,
            "NOT_CONNECTED" if detailed=>Self::NotConnected,"NOT_READY" if detailed=>Self::NotReady,
            "NOT_POWERED" if detailed=>Self::NotPowered,"IN_USE" if detailed=>Self::InUse,
            "NOT_GENUINE" if detailed=>Self::NotGenuine,"NOT_SUPPORTED" if detailed=>Self::NotSupported,
            _=>return None,
        })
    }
    pub fn label(self)->crate::text::Text{
        use crate::text::Text;
        match self {Self::Ready=>Text::KinectSensorReady,Self::Unavailable=>Text::KinectSensorNotReady,
            Self::Initializing=>Text::KinectSensorInitializing,Self::Bandwidth=>Text::KinectSensorBandwidth,
            Self::NotConnected=>Text::KinectSensorNotConnected,Self::NotReady=>Text::KinectSensorSdkNotReady,
            Self::NotPowered=>Text::KinectSensorNotPowered,Self::InUse=>Text::KinectSensorInUse,
            Self::NotGenuine=>Text::KinectSensorNotGenuine,Self::NotSupported=>Text::KinectSensorNotSupported}
    }
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub(super) struct Snapshot { pub state:State,pub selected:u8,pub slots:Vec<SensorStatus>,epoch:String,at:Instant }
#[derive(Clone,Debug,Eq,PartialEq)]
struct Choice { epoch:String,slot:u8 }
fn exact_hex(s:&str,n:usize)->bool {s.len()==n&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))&&s.bytes().any(|b|b!=b'0')}
fn number(s:&str,max:u8)->Option<u8>{let v=s.parse::<u8>().ok()?;(v<=max&&s==v.to_string()).then_some(v)}
fn fresh(at:Instant,now:Instant,ttl:Duration)->bool {now.checked_duration_since(at).is_some_and(|age|age<ttl)}
impl Snapshot {
    // Diagnostics are read-only and bound to the observed sensor lifetime;
    // a routine new poll time is not a lifetime transition.
    pub(super) fn same_lifetime(&self,other:&Self)->bool {
        self.epoch==other.epoch && self.state==other.state && self.selected==other.selected
    }
    fn current(&self,now:Instant)->bool{fresh(self.at,now,TTL)}
    // Opaque local selection proof, never a persisted or physical device ID.
    pub(super) fn active_route(&self,now:Instant)->Option<(&str,u8,Instant)>{
        if !self.current(now)||self.state!=State::Active||self.selected==0{return None;}
        Some((&self.epoch,self.selected,self.at.checked_add(TTL)?))
    }
    fn choice(&self,slot:u8,now:Instant)->Option<Choice>{
        (self.current(now)&&self.state==State::Waiting&&self.selected==0&&slot>0&&self.slots.get(usize::from(slot)-1)==Some(&SensorStatus::Ready)).then(||Choice{epoch:self.epoch.clone(),slot})
    }
}
fn parse_list(text:&str,nonce:&str,at:Instant)->Option<Snapshot>{parse_list_version(text,nonce,at,false)}
fn parse_list_version(text:&str,nonce:&str,at:Instant,detailed:bool)->Option<Snapshot>{
    if text.len()>=MAX_REPLY||!exact_hex(nonce,16){return None;}
    let mut f=text.strip_prefix(if detailed{"KINECT_SENSORS_V2:"}else{"KINECT_SENSORS_V1:"})?.split(',');
    if f.next()?!=nonce{return None;}
    let epoch=f.next()?;if !exact_hex(epoch,32){return None;}
    let state=match f.next()? {"WAITING"=>State::Waiting,"INITIALIZING"=>State::Initializing,"ACTIVE"=>State::Active,"UNAVAILABLE"=>State::Unavailable,"FAILED"=>State::Failed,"DISCONNECTED"=>State::Disconnected,"STOPPED"=>State::Stopped,_=>return None};
    let selected=number(f.next()?,8)?;let count=number(f.next()?,8)?;
    if state!=State::Stopped&&selected>count{return None;}
    if !match state {State::Waiting=>selected==0&&count>0,State::Unavailable=>selected==0&&count==0,State::Initializing|State::Active|State::Failed|State::Disconnected=>selected>0,State::Stopped=>true}{return None;}
    let mut slots=Vec::with_capacity(usize::from(count));
    for i in 1..=count{let (slot,ready)=f.next()?.split_once(':')?;if number(slot,8)?!=i{return None;}slots.push(SensorStatus::parse(ready,detailed)?);}
    if f.next().is_some()||state==State::Active&&slots.get(usize::from(selected)-1)!=Some(&SensorStatus::Ready){return None;}
    Some(Snapshot{state,selected,slots,epoch:epoch.into(),at})
}
fn parse_ack(text:&str,nonce:&str,epoch:&str)->Option<Feedback>{
    if text.len()>=MAX_REPLY||!exact_hex(nonce,16)||!exact_hex(epoch,32){return None;}
    let mut f=text.strip_prefix("KINECT_SELECT_V1:")?.split(',');if f.next()?!=nonce||f.next()?!=epoch{return None;}
    let result=match f.next()?{"QUEUED"=>Feedback::Queued,"STALE"=>Feedback::Stale,"LOCKED"=>Feedback::Locked,"INVALID"=>Feedback::Invalid,"UNAVAILABLE"=>Feedback::Unavailable,_=>return None};
    f.next().is_none().then_some(result)
}
#[cfg(windows)]
pub(super) fn nonce()->Option<String>{
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom,BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut bytes=[0u8;8];let status=unsafe{BCryptGenRandom(std::ptr::null_mut(),bytes.as_mut_ptr(),bytes.len() as u32,BCRYPT_USE_SYSTEM_PREFERRED_RNG)};
    (status==0&&bytes.iter().any(|v|*v!=0)).then(||bytes.iter().map(|b|format!("{b:02x}")).collect())
}
#[cfg(not(windows))] pub(super) fn nonce()->Option<String>{None}
fn request(port:u16,command:&str)->Option<String>{
    let sock=super::connect_telemetry_udp(port,Duration::from_millis(250))?;
    sock.send(command.as_bytes()).ok()?;let mut buf=[0u8;MAX_REPLY+1];let n=sock.recv(&mut buf).ok()?;if n>=MAX_REPLY{return None;}
    Some(std::str::from_utf8(&buf[..n]).ok()?.to_owned())
}
// Prefer detailed metadata; an older driver returns invalid-command, or may
// not answer. Fall back only via an independent V1 request with a fresh nonce.
// A malformed/wrong-nonce V2 response is not evidence of old protocol support.
fn query_list(n:String,mut next_nonce:impl FnMut()->Option<String>,mut send:impl FnMut(&str)->Option<String>)->Option<Snapshot>{
    let at=Instant::now();
    match send(&format!("GET_KINECT_SENSORS_V2 {n}")) {
        None=>{},Some(ref v) if v=="ERROR:invalid-command"=>{},
        Some(v)=>return parse_list_version(&v,&n,at,true),
    }
    let legacy=next_nonce()?;if legacy==n||!exact_hex(&legacy,16){return None;}
    let at=Instant::now();send(&format!("GET_KINECT_SENSORS {legacy}")).as_deref().and_then(|v|parse_list(v,&legacy,at))
}
// A request owns its cancellation gate. Reset/cancel and the final nonblocking
// socket send are serialized; a datagram already handed to the OS cannot be recalled.
#[derive(Clone)]
struct SendGate(Arc<Mutex<bool>>);
impl SendGate {
    fn new()->Self{Self(Arc::new(Mutex::new(true)))}
    fn revoke(&self){if let Ok(mut live)=self.0.lock(){*live=false;}}
    fn send<T>(&self,at:Instant,op:impl FnOnce()->Option<T>)->Option<T>{
        let live=self.0.lock().ok()?;
        if !*live||!fresh(at,Instant::now(),TTL){return None;}
        op()
    }
}
fn select_request(port:u16,command:&str,gate:&SendGate,at:Instant)->Option<String>{
    let sock=super::connect_telemetry_udp(port,Duration::from_millis(250))?;
    // Do not hold the cancellation gate over socket setup or response wait.
    // Nonblocking UDP send is the only external operation inside the gate.
    sock.set_nonblocking(true).ok()?;
    gate.send(at,||sock.send(command.as_bytes()).ok().filter(|n|*n==command.len()))?;
    sock.set_nonblocking(false).ok()?;
    let mut buf=[0u8;MAX_REPLY+1];let n=sock.recv(&mut buf).ok()?;if n>=MAX_REPLY{return None;}
    Some(std::str::from_utf8(&buf[..n]).ok()?.to_owned())
}
enum Reply { List(Option<Snapshot>),Select(Choice,Instant,Option<Feedback>) }
struct Await { choice:Choice,at:Instant }
#[derive(Default)]
pub(super) struct Probe { snapshot:Option<Snapshot>,confirm:Option<Choice>,awaiting:Option<Await>,work:Option<Receiver<Reply>>,send_gate:Option<SendGate>,next_poll:Option<Instant>,feedback:Option<Feedback> }
impl Probe {
    pub fn snapshot(&self,now:Instant)->Option<&Snapshot>{self.snapshot.as_ref().filter(|s|s.current(now))}
    pub fn feedback(&self)->Option<Feedback>{self.feedback}
    pub fn busy(&self)->bool{self.awaiting.is_some()}
    pub fn confirm_slot(&self,now:Instant)->Option<u8>{let c=self.confirm.as_ref()?;(self.snapshot(now)?.choice(c.slot,now).as_ref()==Some(c)).then_some(c.slot)}
    pub fn choose(&mut self,slot:u8,now:Instant){if !self.busy(){self.confirm=self.snapshot(now).and_then(|s|s.choice(slot,now));self.feedback=None;}}
    pub fn cancel(&mut self){self.confirm=None;if let Some(gate)=self.send_gate.take(){gate.revoke();self.work=None;self.awaiting=None;self.snapshot=None;self.feedback=Some(Feedback::Unknown);self.next_poll=None;}}
    pub fn hardware_allowed(&self,now:Instant)->bool{self.snapshot(now).is_some_and(|s|s.state==State::Active)}
    fn reconcile(&mut self,now:Instant){
        if self.confirm_slot(now).is_none(){self.confirm=None;}
        if let Some(a)=self.awaiting.as_ref(){
            if let Some(s)=self.snapshot(now){
                if s.epoch!=a.choice.epoch {self.awaiting=None;self.feedback=Some(Feedback::Stale);}
                else if s.state==State::Active&&s.selected==a.choice.slot{self.awaiting=None;self.feedback=None;}
                else if matches!(s.state,State::Failed|State::Disconnected|State::Stopped|State::Unavailable)||s.selected!=0&&s.selected!=a.choice.slot{self.awaiting=None;self.feedback=Some(Feedback::Unavailable);}
            }
            if self.awaiting.as_ref().is_some_and(|p|!fresh(p.at,now,PENDING)){self.awaiting=None;self.feedback=Some(Feedback::Unknown);}
        }
    }
    fn finish_select(&mut self,choice:Choice,at:Instant,result:Option<Feedback>,now:Instant){
        if self.awaiting.as_ref().is_some_and(|p|p.choice==choice)&&fresh(at,now,TTL)&&self.snapshot(now).is_some_and(|s|s.epoch==choice.epoch){
            self.feedback=Some(result.unwrap_or(Feedback::Unknown));if self.feedback!=Some(Feedback::Queued){self.awaiting=None;self.snapshot=None;}
        }else{self.awaiting=None;self.snapshot=None;self.feedback=Some(Feedback::Unknown);}
        self.next_poll=None;
    }
    pub fn tick(&mut self,driver_current:bool,port:u16,now:Instant){
        if !driver_current {self.cancel();self.snapshot=None;self.confirm=None;self.awaiting=None;self.work=None;self.next_poll=None;self.feedback=None;return;}
        if let Some(rx)=self.work.as_ref(){match rx.try_recv(){
            Ok(reply)=>{self.work=None;if let Some(gate)=self.send_gate.take(){gate.revoke();}match reply{
                Reply::List(v)=>{self.snapshot=v.filter(|s|s.current(now));},
                Reply::Select(choice,at,result)=>{
                    self.finish_select(choice,at,result,now);
                }
            }},Err(TryRecvError::Disconnected)=>{if let Some(gate)=self.send_gate.take(){gate.revoke();}self.work=None;self.snapshot=None;self.awaiting=None;self.feedback=Some(Feedback::Unknown);},Err(TryRecvError::Empty)=>{}}
        }
        self.reconcile(now);
        if self.work.is_some()||self.next_poll.is_some_and(|t|now<t){return;}
        self.next_poll=now.checked_add(POLL);
        let Some(n)=nonce() else {self.snapshot=None;return;};let (tx,rx)=mpsc::channel();
        if std::thread::Builder::new().name("kinect-list".into()).spawn(move||{
            let _=tx.send(Reply::List(query_list(n,nonce,|cmd|request(port,cmd))));
        }).is_ok(){self.work=Some(rx);}else{self.snapshot=None;}
    }
    pub fn submit(&mut self,port:u16,now:Instant){
        if self.busy()||self.work.is_some(){return;}
        let Some(slot)=self.confirm_slot(now)else{self.confirm=None;return;};let Some(s)=self.snapshot(now)else{return;};let at=s.at;let Some(choice)=s.choice(slot,now)else{return;};
        self.confirm=None;let Some(n)=nonce()else{self.feedback=Some(Feedback::Unavailable);return;};let (tx,rx)=mpsc::channel();let send_choice=choice.clone();let gate=SendGate::new();let worker_gate=gate.clone();
        if std::thread::Builder::new().name("kinect-select".into()).spawn(move||{
            let sent=Instant::now();let result=if fresh(at,sent,TTL){select_request(port,&format!("SELECT_KINECT {n} {} {}",send_choice.epoch,send_choice.slot),&worker_gate,at).as_deref().and_then(|v|parse_ack(v,&n,&send_choice.epoch))}else{Some(Feedback::Stale)};
            let _=tx.send(Reply::Select(send_choice,sent,result));
        }).is_ok(){self.work=Some(rx);self.send_gate=Some(gate);self.awaiting=Some(Await{choice,at:now});self.feedback=None;}else{self.feedback=Some(Feedback::Unavailable);}
    }
    pub fn can_submit(&self,now:Instant)->bool{!self.busy()&&self.work.is_none()&&self.confirm_slot(now).is_some()}
}
impl Drop for Probe {fn drop(&mut self){if let Some(gate)=self.send_gate.take(){gate.revoke();}}}
#[cfg(test)]
mod tests{
 use super::*;
 const N:&str="0123456789abcdef";const E:&str="1234567890abcdef1234567890abcdef";const E2:&str="2234567890abcdef1234567890abcdef";
 fn list(epoch:&str,body:&str,at:Instant)->Option<Snapshot>{parse_list(&format!("KINECT_SENSORS_V1:{N},{epoch},{body}"),N,at)}
 #[test]fn diagnostic_lifetime_fences_late_worker_without_routine_poll_churn(){
    let at=Instant::now();
    let a=list(E,"INITIALIZING,1,2,1:READY,2:READY",at).unwrap();
    let same=list(E,"INITIALIZING,1,2,1:READY,2:READY",at+Duration::from_millis(100)).unwrap();
    let changed=list(E,"ACTIVE,1,2,1:READY,2:READY",at).unwrap();
    let restarted=list(E2,"INITIALIZING,1,2,1:READY,2:READY",at).unwrap();
    assert!(a.same_lifetime(&same));assert!(!a.same_lifetime(&changed));assert!(!a.same_lifetime(&restarted));
    let mut probe=crate::KinectDiagProbe::default();
    probe.reconcile(true,Some(&a),at);
    let (tx,rx)=mpsc::channel();probe.pending=Some(rx);
    probe.reconcile(true,Some(&same),at+Duration::from_millis(100));assert!(probe.pending.is_some());
    probe.reconcile(true,Some(&restarted),at+Duration::from_millis(100));assert!(probe.pending.is_none());assert!(tx.send(None).is_err());
 }
 #[test]fn detailed_statuses_are_not_selection_authority(){
    let at=Instant::now();let body="WAITING,0,8,1:INITIALIZING,2:BANDWIDTH,3:NOT_CONNECTED,4:NOT_READY,5:NOT_POWERED,6:IN_USE,7:NOT_GENUINE,8:NOT_SUPPORTED";
    let detailed=format!("KINECT_SENSORS_V2:{N},{E},{body}");let s=parse_list_version(&detailed,N,at,true).unwrap();
    assert_eq!(s.slots,[SensorStatus::Initializing,SensorStatus::Bandwidth,SensorStatus::NotConnected,SensorStatus::NotReady,SensorStatus::NotPowered,SensorStatus::InUse,SensorStatus::NotGenuine,SensorStatus::NotSupported]);
    for (i,status) in s.slots.iter().enumerate(){assert!(!status.ready());assert!(s.choice((i+1) as u8,at).is_none());assert!(!status.label().get(true).is_empty());assert!(!status.label().get(false).is_empty());}
    assert!(parse_list(&detailed,N,at).is_none());assert!(parse_list(&detailed.replace("V2:","V1:"),N,at).is_none());
    for b in ["WAITING,0,1,1:UNKNOWN","ACTIVE,1,1,1:BANDWIDTH","WAITING,0,2,1:READY,1:IN_USE","WAITING,0,1,1:private-A"] {assert!(parse_list_version(&format!("KINECT_SENSORS_V2:{N},{E},{b}"),N,at,true).is_none(),"{b}");}
    let ready=parse_list_version(&format!("KINECT_SENSORS_V2:{N},{E},WAITING,0,2,1:READY,2:NOT_POWERED"),N,at,true).unwrap();assert!(ready.choice(1,at).is_some());assert!(ready.choice(2,at).is_none());assert!(ready.choice(1,at+TTL).is_none());
 }
 #[test]fn version_fallback_uses_new_nonce_and_does_not_accept_malformed_v2(){
    const ALT:&str="1123456789abcdef";let mut commands=Vec::new();
    let s=query_list(N.into(),||Some(ALT.into()),|cmd|{commands.push(cmd.to_owned());if commands.len()==1{Some("ERROR:invalid-command".into())}else{Some(format!("KINECT_SENSORS_V1:{ALT},{E},WAITING,0,2,1:READY,2:UNAVAILABLE"))}}).unwrap();
    assert_eq!(commands,[format!("GET_KINECT_SENSORS_V2 {N}"),format!("GET_KINECT_SENSORS {ALT}")]);assert_eq!(s.slots,[SensorStatus::Ready,SensorStatus::Unavailable]);
    let v=query_list(N.into(),||panic!("modern reply must not downgrade"),|_|Some(format!("KINECT_SENSORS_V2:{N},{E},WAITING,0,1,1:BANDWIDTH"))).unwrap();assert_eq!(v.slots,[SensorStatus::Bandwidth]);
    for malformed in [format!("KINECT_SENSORS_V2:{ALT},{E},WAITING,0,1,1:READY"),format!("KINECT_SENSORS_V2:{N},{E},WAITING,0,1,1:BOGUS"),format!("KINECT_SENSORS_V1:{N},{E},WAITING,0,1,1:READY"),"ERROR:kinect-unavailable".into()]{assert!(query_list(N.into(),||panic!("malformed V2 must not downgrade"),|_|Some(malformed.clone())).is_none());}
    let mut calls=0;assert!(query_list(N.into(),||Some(N.into()),|_|{calls+=1;None}).is_none());assert_eq!(calls,1);
    let mut calls=0;assert!(query_list(N.into(),||Some(ALT.into()),|_|{calls+=1;if calls==1{None}else{Some(format!("KINECT_SENSORS_V1:{N},{E},WAITING,0,1,1:READY"))}}).is_none());assert_eq!(calls,2);
 }
 #[test]fn actual_loopback_legacy_fallback_uses_new_request(){
    use std::net::UdpSocket;
    const ALT:&str="1123456789abcdef";
    let server=UdpSocket::bind("127.0.0.1:0").unwrap();server.set_read_timeout(Some(Duration::from_secs(1))).unwrap();let port=server.local_addr().unwrap().port();
    let worker=std::thread::spawn(move||{
        let mut buf=[0u8;256];let (n,peer)=server.recv_from(&mut buf).unwrap();assert_eq!(&buf[..n],format!("GET_KINECT_SENSORS_V2 {N}").as_bytes());
        server.send_to(b"ERROR:invalid-command",peer).unwrap();
        let (n,legacy_peer)=server.recv_from(&mut buf).unwrap();assert_eq!(&buf[..n],format!("GET_KINECT_SENSORS {ALT}").as_bytes());
        server.send_to(format!("KINECT_SENSORS_V1:{ALT},{E},WAITING,0,2,1:READY,2:UNAVAILABLE").as_bytes(),legacy_peer).unwrap();
    });
    let actual=query_list(N.into(),||Some(ALT.into()),|cmd|request(port,cmd));worker.join().unwrap();let s=actual.unwrap();
    assert_eq!(s.slots,[SensorStatus::Ready,SensorStatus::Unavailable]);assert!(s.choice(1,Instant::now()).is_some());assert!(s.choice(2,Instant::now()).is_none());
 }
 #[test]fn exact_list_grammar_and_one_multiple(){let at=Instant::now();let s=list(E,"WAITING,0,2,1:READY,2:UNAVAILABLE",at).unwrap();assert!(s.choice(1,at).is_some());assert!(s.choice(2,at).is_none());assert!(list(E,"WAITING,0,1,1:READY",at).unwrap().choice(1,at).is_some());assert!(list(E,"ACTIVE,1,1,1:READY",at).unwrap().choice(1,at).is_none());assert!(list(E,"UNAVAILABLE,0,0",at).is_some());assert!(list(E,"FAILED,2,2,1:READY,2:UNAVAILABLE",at).is_some());}
 #[test]fn rejects_malformed_duplicate_reorder_or_extra(){let at=Instant::now();for b in ["WAITING,0,2,1:READY,1:READY","WAITING,0,2,2:READY,1:READY","WAITING,0,1,1:READY,2:READY","WAITING,0,01,1:READY","waiting,0,1,1:READY","ACTIVE,0,1,1:READY","UNAVAILABLE,0,1,1:READY","WAITING,0,0","WAITING,0,9","WAITING,0,1,1:ready"]{assert!(list(E,b,at).is_none(),"{b}");}assert!(list("00000000000000000000000000000000","WAITING,0,1,1:READY",at).is_none());}
 #[test]fn stale_epoch_and_confirmation_cannot_rebind(){let at=Instant::now();let mut p=Probe::default();p.snapshot=list(E,"WAITING,0,2,1:READY,2:READY",at);p.choose(2,at);assert_eq!(p.confirm_slot(at),Some(2));assert_eq!(p.confirm_slot(at+TTL),None);p.snapshot=list(E2,"WAITING,0,2,1:READY,2:READY",at);p.reconcile(at);assert_eq!(p.confirm_slot(at),None);}
 #[test]fn ack_exact_and_only_actual_active_clears_pending(){let at=Instant::now();let a=format!("KINECT_SELECT_V1:{N},{E},QUEUED");assert_eq!(parse_ack(&a,N,E),Some(Feedback::Queued));assert!(parse_ack(&a,N,E2).is_none());assert!(parse_ack(&(a+",extra"),N,E).is_none());let mut p=Probe::default();p.snapshot=list(E,"WAITING,0,2,1:READY,2:READY",at);p.awaiting=Some(Await{choice:p.snapshot.as_ref().unwrap().choice(2,at).unwrap(),at});p.reconcile(at);assert!(p.busy());p.snapshot=list(E,"INITIALIZING,2,2,1:READY,2:READY",at);p.reconcile(at);assert!(p.busy());p.snapshot=list(E,"ACTIVE,2,2,1:READY,2:READY",at);p.reconcile(at);assert!(!p.busy());assert!(p.hardware_allowed(at));}
 #[test]fn lost_or_late_ack_never_proves_active(){let at=Instant::now();let mut p=Probe::default();p.snapshot=list(E,"WAITING,0,1,1:READY",at);let c=p.snapshot.as_ref().unwrap().choice(1,at).unwrap();p.awaiting=Some(Await{choice:c.clone(),at});p.finish_select(c.clone(),at,None,at);assert_eq!(p.feedback(),Some(Feedback::Unknown));assert!(!p.busy());assert!(p.snapshot(at).is_none());p.awaiting=Some(Await{choice:c.clone(),at});p.snapshot=list(E2,"WAITING,0,1,1:READY",at);p.finish_select(c.clone(),at,Some(Feedback::Queued),at);assert_eq!(p.feedback(),Some(Feedback::Unknown));assert!(!p.busy());p.snapshot=list(E,"WAITING,0,1,1:READY",at);p.awaiting=Some(Await{choice:c.clone(),at});p.finish_select(c,at,Some(Feedback::Queued),at+TTL);assert_eq!(p.feedback(),Some(Feedback::Unknown));assert!(!p.busy());assert!(p.snapshot(at+TTL).is_none());}
 #[test]fn desktop_v2_active_scope_requires_trusted_current_stat(){
    let at=Instant::now();let active=list(E,"ACTIVE,1,1,1:READY",at).unwrap();
    assert_eq!(active.active_route(at),Some((E,1,at+TTL)));
    assert!(active.active_route(at+TTL).is_none());
    let waiting=list(E,"WAITING,0,1,1:READY",at).unwrap();assert!(waiting.active_route(at).is_none());
    let text="FBT_PROFILE=10,20,30,40,50,60,70,80;FBT_CAL=ready;FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=1200;FBT_FREEZE_ID=7;FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=0";
    let sample=crate::DriverSample::parse(text,at);
    assert!(crate::fbt_desktop::Scope::from_sample(Some(sample),Some(&active),at).is_some());
    assert!(crate::fbt_desktop::Scope::from_sample(Some(sample),Some(&waiting),at).is_none());
    assert!(crate::fbt_desktop::Scope::from_sample(Some(sample),Some(&active),at+Duration::from_millis(1200)).is_none());
    let legacy=crate::DriverSample::parse(&text.replace(";FBT_FREEZE_ID=7",""),at);
    assert!(crate::fbt_desktop::Scope::from_sample(Some(legacy),Some(&active),at).is_none());
 }
 #[test]fn hardware_controls_require_current_active(){let at=Instant::now();let mut p=Probe::default();assert!(!p.hardware_allowed(at));p.snapshot=list(E,"WAITING,0,1,1:READY",at);assert!(!p.hardware_allowed(at));p.snapshot=list(E,"INITIALIZING,1,1,1:READY",at);assert!(!p.hardware_allowed(at));p.snapshot=list(E,"ACTIVE,1,1,1:READY",at);assert!(p.hardware_allowed(at));assert!(!p.hardware_allowed(at+TTL));p.tick(false,0,at);assert!(!p.hardware_allowed(at));}
 #[test]fn list_timeout_and_explicit_cancel_fail_closed(){let at=Instant::now();let mut p=Probe::default();p.snapshot=list(E,"ACTIVE,1,1,1:READY",at);let (tx,rx)=mpsc::channel();tx.send(Reply::List(None)).unwrap();p.work=Some(rx);p.next_poll=at.checked_add(POLL);p.tick(true,0,at);assert!(!p.hardware_allowed(at));assert!(p.snapshot(at).is_none());let g=SendGate::new();p.send_gate=Some(g.clone());p.cancel();assert_eq!(g.send(at,||Some(1)),None);assert_eq!(p.feedback(),Some(Feedback::Unknown));}
 #[test]fn reset_revokes_worker_paused_before_final_send(){use std::sync::Barrier;use std::sync::atomic::{AtomicUsize,Ordering};let at=Instant::now();let gate=SendGate::new();let ready=Arc::new(Barrier::new(2));let go=Arc::new(Barrier::new(2));let sends=Arc::new(AtomicUsize::new(0));let (r,g,w,c)=(ready.clone(),go.clone(),gate.clone(),sends.clone());let worker=std::thread::spawn(move||{r.wait();g.wait();w.send(at,||{c.fetch_add(1,Ordering::SeqCst);Some(())})});ready.wait();let mut p=Probe::default();p.send_gate=Some(gate);p.tick(false,0,at);go.wait();assert_eq!(worker.join().unwrap(),None);assert_eq!(sends.load(Ordering::SeqCst),0);assert!(!p.hardware_allowed(at));}
 #[test]fn pending_epoch_change_and_timeout(){let at=Instant::now();let mut p=Probe::default();p.snapshot=list(E,"WAITING,0,1,1:READY",at);p.awaiting=Some(Await{choice:p.snapshot.as_ref().unwrap().choice(1,at).unwrap(),at});p.snapshot=list(E2,"WAITING,0,1,1:READY",at);p.reconcile(at);assert_eq!(p.feedback(),Some(Feedback::Stale));assert!(!p.busy());p.snapshot=list(E,"WAITING,0,1,1:READY",at);p.awaiting=Some(Await{choice:p.snapshot.as_ref().unwrap().choice(1,at).unwrap(),at});p.reconcile(at+PENDING);assert_eq!(p.feedback(),Some(Feedback::Unknown));assert!(!p.busy());}
}
