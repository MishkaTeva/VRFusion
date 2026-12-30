//! Coherent local driver's controller route, not a physical XInput identity.
//! No fallback to a different local controller; no implicit remapping/retry.
use std::sync::{Arc,Mutex,mpsc::{self,Receiver,TryRecvError}};
use std::time::{Duration,Instant};
const TTL:Duration=Duration::from_millis(250);
const POLL:Duration=Duration::from_millis(100);
const IO:Duration=Duration::from_millis(120);

#[derive(Clone,PartialEq,Eq)]
pub(super) struct RouteKey { epoch:String, requested:i32, slot:i32 }
impl RouteKey { pub(super) fn slot(&self)->i32{self.slot} }
#[derive(Clone)]
pub(super) struct Sample { pub(super) key:RouteKey, received:Instant, deadline:Instant, _mask:u16 }
impl Sample {
    pub(super) fn current(&self,now:Instant,requested:i32)->bool{
        self.key.requested==requested && self.received<=now && now<self.deadline
    }
}
fn hex(s:&str,len:usize)->bool{s.len()==len&&s.bytes().all(|b|matches!(b,b'0'..=b'9'|b'a'..=b'f'))&&s.bytes().any(|b|b!=b'0')}
fn number(s:&str,min:i32,max:i32)->Option<i32>{
    let n=s.parse::<i32>().ok()?;(n>=min&&n<=max&&s==n.to_string()).then_some(n)
}
fn parse_route(text:&str,nonce:&str,requested:i32,started:Instant,received:Instant)->Option<Sample>{
    if text.len()>=256||!text.is_ascii()||!hex(nonce,16)||received<started{return None;}
    let mut fields=text.strip_prefix("PAD_ROUTE:")?.split(';');
    let mut field=|key|{let(k,v)=fields.next()?.split_once('=')?;(k==key).then_some(v)};
    if field("REQ")?!=nonce{return None;}
    let epoch=field("EPOCH")?;if !hex(epoch,32){return None;}
    let req=number(field("IDX")?,-1,3)?;
    let slot=number(field("SLOT")?,0,3)?;
    let mask=number(field("MASK")?,0,65535)? as u16;
    let age=number(field("AGE_MS")?,0,99999)? as u64;
    if fields.next().is_some()||requested!=req||req>=0&&req!=slot{return None;}
    let remaining=TTL.checked_sub(Duration::from_millis(age))?;
    let deadline=started.checked_add(remaining)?;
    if received>=deadline{return None;}
    Some(Sample{key:RouteKey{epoch:epoch.into(),requested:req,slot},received,deadline,_mask:mask})
}
#[derive(Default)]
pub(super) struct Probe { pending:Option<Receiver<Option<Sample>>>, latest:Option<Sample>, requested:Option<i32>, next:Option<Instant>,
    high_water:Option<Instant>, pending_retired:bool }
impl Probe {
    pub(super) fn reset(&mut self){*self=Self::default();}
    pub(super) fn current(&self,now:Instant,requested:i32)->Option<&Sample>{
        if self.high_water.is_some_and(|seen|now<seen){return None;}
        self.latest.as_ref().filter(|s|s.current(now,requested))
    }
    pub(super) fn tick(&mut self,enabled:bool,requested:i32,now:Instant,port:u16){
        if !enabled{self.reset();return;}
        if self.requested!=Some(requested){self.reset();self.requested=Some(requested);}
        let regressed=self.high_water.is_some_and(|seen|now<seen);
        if regressed {
            self.latest=None;
            // Keep the worker slot until actual completion, but its result
            // belongs to the retired observation timeline.
            self.pending_retired=self.pending.is_some();
        }else{self.high_water=Some(now);}
        if let Some(rx)=&self.pending {
            match rx.try_recv(){
                Ok(value)=>{
                    self.pending=None;
                    self.latest=if self.pending_retired {None}else{value.filter(|s|s.current(now,requested))};
                    self.pending_retired=false;
                }
                Err(TryRecvError::Disconnected)=>{self.pending=None;self.latest=None;self.pending_retired=false;}
                Err(TryRecvError::Empty)=>{}
            }
        }
        if regressed{return;}
        if self.latest.as_ref().is_some_and(|s|!s.current(now,requested)){self.latest=None;}
        if self.pending.is_some()||self.next.is_some_and(|at|now<at){return;}
        self.next=now.checked_add(POLL);
        let Some(nonce)=super::phone_target::binding_nonce() else {self.latest=None;return;};
        let (tx,rx)=mpsc::channel();
        if std::thread::Builder::new().name("vrfusion-pad-route".into()).spawn(move||{
            let read=||{
                let sock=super::connect_telemetry_udp(port,IO)?;
                let cmd=format!("GET_PAD_ROUTE {nonce}");let started=Instant::now();
                sock.send(cmd.as_bytes()).ok()?;let mut buf=[0u8;256];let n=sock.recv(&mut buf).ok()?;
                let received=Instant::now();if n>=buf.len(){return None;}
                parse_route(std::str::from_utf8(&buf[..n]).ok()?,&nonce,requested,started,received)
            };let _=tx.send(read());
        }).is_ok(){self.pending=Some(rx);}else{self.latest=None;}
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Plan { Button{physical:usize,action:i32},Axis{vr:usize,physical:usize,invert:i32} }
impl Plan {
    fn command(self,nonce:&str,key:&RouteKey)->Option<String>{
        if !hex(nonce,16)||!hex(&key.epoch,32){return None;}
        let args=format!("{nonce} {} {} {}",key.epoch,key.requested,key.slot);
        match self {
            Self::Button{physical,action} if physical<16&&(1..=12).contains(&action)=>Some(format!("MAP_BTN_ROUTE {args} {physical} {action}")),
            Self::Axis{vr,physical,invert} if vr<4&&physical<6&&matches!(invert,-1|1)=>Some(format!("MAP_AXIS_ROUTE {args} {vr} {physical} {invert}")),
            _=>None,
        }
    }
    // Readback after ambiguous/error ACK is informational only, never save authority.
    fn observed_match(self,text:&str)->Option<bool>{
        if text.len()>=512||!text.is_ascii(){return None;}
        let mut map=None;let mut axes=None;let mut inv=None;
        for f in text.strip_prefix("PAD:")?.split(';'){
            let(k,v)=f.split_once('=')?;let dest=match k{"MAP"=>&mut map,"AXES"=>&mut axes,"AINV"=>&mut inv,_=>continue};
            if dest.replace(v).is_some(){return None;}
        }
        fn array(s:&str,size:usize,min:i32,max:i32)->Option<Vec<i32>>{
            let vals=s.split(',').map(|x|number(x,min,max)).collect::<Option<Vec<_>>>()?;
            (vals.len()==size).then_some(vals)
        }
        match self {
            Self::Button{physical,action} if physical<16=>{
                let map=array(map?,16,0,12)?;
                Some(map[physical]==action&&map.iter().enumerate().all(|(i,a)|i==physical||*a!=action))
            }
            Self::Axis{vr,physical,invert} if vr<4=>{
                let axes=array(axes?,4,-1,5)?;let inv=array(inv?,4,-1,1)?;
                if inv.contains(&0){return None;}Some(axes[vr]==physical as i32&&inv[vr]==invert)
            }
            _=>None,
        }
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Feedback { Applied,AckNotSaved,Stale,Invalid,Unknown,ObservedMatch,ObservedDifferent,Cancelled }
fn parse_ack(text:&str,nonce:&str,key:&RouteKey)->Option<Feedback>{
    if text.len()>=256||!hex(nonce,16)||!hex(&key.epoch,32){return None;}
    let mut f=text.strip_prefix("PAD_MAP_ROUTE:")?.split(',');
    if f.next()?!=nonce||f.next()?!=key.epoch{return None;}
    let result=match f.next()?{"OK"=>Feedback::Applied,"STALE"=>Feedback::Stale,"INVALID"=>Feedback::Invalid,_=>return None};
    f.next().is_none().then_some(result)
}
#[derive(Clone)]
struct SendGate(Arc<Mutex<bool>>);
impl SendGate {
    fn new()->Self{Self(Arc::new(Mutex::new(true)))}
    fn cancel(&self){if let Ok(mut open)=self.0.lock(){*open=false;}}
    fn send<T>(&self,started:Instant,deadline:Instant,call:impl FnOnce(Instant)->Option<T>)->Option<T>{
        let open=self.0.lock().ok()?;
        let at=Instant::now();
        (*open&&started<=at&&at<deadline).then(||call(at)).flatten()
    }
}
struct Completion { feedback:Feedback, received:Instant }
pub(super) struct Work { pub(super) key:RouteKey,plan:Plan,started:Instant,last_poll:Instant,deadline:Instant,
    rx:Receiver<Completion>,gate:SendGate,cancelled:bool }
impl Work {
    #[cfg(test)]
    pub(super) fn fixture_ready_ack(now:Instant,plan:Plan)->(Sample,Self){
        let key=RouteKey{epoch:"0123456789abcdef0123456789abcdef".into(),requested:-1,slot:1};
        let deadline=now+TTL;
        let sample=Sample{key:key.clone(),received:now,deadline,_mask:0};
        let(tx,rx)=mpsc::channel();tx.send(Completion{feedback:Feedback::Applied,received:now}).unwrap();
        (sample,Self{key,plan,started:now,last_poll:now,deadline,rx,gate:SendGate::new(),cancelled:false})
    }
    pub(super) fn start(sample:&Sample,plan:Plan,now:Instant,port:u16)->Option<Self>{
        if !sample.current(now,sample.key.requested){return None;}
        let nonce=super::phone_target::binding_nonce()?;
        let key=sample.key.clone();let command=plan.command(&nonce,&key)?;let deadline=sample.deadline;
        let gate=SendGate::new();let worker_gate=gate.clone();let worker_key=key.clone();
        let(tx,rx)=mpsc::channel();
        std::thread::Builder::new().name("vrfusion-pad-map".into()).spawn(move||{
            let send=||->Option<(Feedback,Instant)>{
                let sock=super::connect_telemetry_udp(port,IO)?;
                sock.set_nonblocking(true).ok()?;
                let sent=worker_gate.send(now,deadline,|at|sock.send(command.as_bytes()).ok().filter(|n|*n==command.len()).map(|_|at))?;
                sock.set_nonblocking(false).ok()?;
                let mut buf=[0u8;256];let n=sock.recv(&mut buf).ok()?;let received=Instant::now();
                if n>=buf.len()||received<sent||received>=deadline{return None;}
                Some((parse_ack(std::str::from_utf8(&buf[..n]).ok()?,&nonce,&worker_key)?,received))
            };
            let (mut feedback,received)=send().unwrap_or((Feedback::Unknown,Instant::now()));
            if feedback!=Feedback::Applied {
                // A fresh socket; result is only current map observation, not an ACK.
                let observed=||{
                    let sock=super::connect_telemetry_udp(port,IO)?;sock.send(b"GET_PAD").ok()?;
                    let mut buf=[0u8;512];let n=sock.recv(&mut buf).ok()?;if n>=buf.len(){return None;}
                    plan.observed_match(std::str::from_utf8(&buf[..n]).ok()?)
                };
                if feedback==Feedback::Unknown { feedback=match observed(){Some(true)=>Feedback::ObservedMatch,Some(false)=>Feedback::ObservedDifferent,None=>Feedback::Unknown}; }
            }
            let _=tx.send(Completion{feedback,received});
        }).ok()?;
        Some(Self{key,plan,started:now,last_poll:now,deadline,rx,gate,cancelled:false})
    }
    pub(super) fn cancel(&mut self){self.cancelled=true;self.gate.cancel();}
    pub(super) fn poll(&mut self,current:Option<&Sample>,now:Instant)->Option<(Feedback,Option<Plan>)>{
        if now<self.last_poll||now>=self.deadline||!current.is_some_and(|s|s.key==self.key&&s.current(now,self.key.requested)){self.cancel();}
        if now>self.last_poll{self.last_poll=now;}
        match self.rx.try_recv(){
            Ok(done)=>{
                let saved=(!self.cancelled&&done.feedback==Feedback::Applied&&self.started<=done.received&&done.received<=now&&done.received<self.deadline&&now<self.deadline).then_some(self.plan);
                let feedback=if saved.is_some(){Feedback::Applied}else if done.feedback==Feedback::Applied{Feedback::AckNotSaved}else{done.feedback};
                Some((feedback,saved))
            }
            Err(TryRecvError::Disconnected)=>Some((Feedback::Unknown,None)),
            Err(TryRecvError::Empty)=>None,
        }
    }
}
impl Drop for Work {fn drop(&mut self){self.gate.cancel();}}

/// Shared pre-poll route boundary. A live driver with missing/stale proof
/// never uses Auto or a different XInput slot; offline preview is separate.
fn selected_slot(driver_current:bool,enabled:bool,requested:i32,sample:Option<&Sample>,now:Instant)->Option<i32>{
    if !enabled{return None;}
    if !driver_current{return Some(requested);}
    Some(sample.filter(|s|s.current(now,requested))?.key.slot())
}
pub(super) fn poll_selected(driver_current:bool,enabled:bool,requested:i32,sample:Option<&Sample>,now:Instant,
    mut poll:impl FnMut(i32)->(i32,u32,[f32;6]))->(i32,u32,[f32;6]){
    let empty=(-1,0,[0.0;6]);
    let Some(slot)=selected_slot(driver_current,enabled,requested,sample,now) else{return empty;};
    let actual=poll(slot);if !driver_current||actual.0==slot{actual}else{empty}
}

/// One local read with its original raw values. Offline ordinary preview is
/// unchanged; it does not by itself qualify for a route-bound diagnostic.
pub(super) fn poll_selected_raw(driver_current:bool,enabled:bool,requested:i32,sample:Option<&Sample>,now:Instant,
    mut poll:impl FnMut(i32)->Option<super::xinput::LocalPad>)->Option<super::xinput::LocalPad>{
    let slot=selected_slot(driver_current,enabled,requested,sample,now)?;
    let actual=poll(slot)?;
    (!driver_current||actual.slot==slot).then_some(actual)
}

/// Recheck observed route freshness after the existing poll, without another
/// local read or route query. Caller also fences route key/revision and owner
/// transitions across the poll. This is not a proof of physical identity.
pub(super) fn proven_raw(driver_current:bool,requested:i32,sample:Option<&Sample>,now:Instant,
    actual:&super::xinput::LocalPad)->bool{
    driver_current&&sample.is_some_and(|s|s.current(now,requested)&&s.key.slot()==actual.slot)
}

pub(super) fn axis_edge(neutral:&mut bool,axes:&[f32;6])->Option<usize>{
    if !axes.iter().all(|v|v.is_finite()){*neutral=false;return None;}
    if !*neutral{if axes.iter().all(|v|v.abs()<=0.2){*neutral=true;}return None;}
    axes.iter().enumerate().filter(|(_,v)|v.abs()>0.55).max_by(|(_,a),(_,b)|a.abs().total_cmp(&b.abs())).map(|(i,_)|i)
}
pub(super) fn button_edge(previous:&mut u32,mask:u32)->Option<usize>{
    let pressed=(mask&!(*previous))&0xffff;*previous=mask&0xffff;
    (pressed.count_ones()==1).then(||pressed.trailing_zeros() as usize)
}

#[cfg(test)]
mod tests{
    use super::*;
    const N:&str="0123456789abcdef";const E:&str="0123456789abcdef0123456789abcdef";
    fn route(at:Instant)->Sample{parse_route(&format!("PAD_ROUTE:REQ={N};EPOCH={E};IDX=-1;SLOT=1;MASK=16;AGE_MS=40"),N,-1,at,at+Duration::from_millis(10)).unwrap()}
    #[test]fn route_proof_matches_sticky_slot_and_captures_age(){
        let at=Instant::now();let s=route(at);assert_eq!(s.key.slot(),1);assert_eq!(s._mask,16);assert_eq!(s.deadline,at+Duration::from_millis(210));
        assert!(s.current(at+Duration::from_millis(10),-1));assert!(!s.current(s.deadline,-1));assert!(!s.current(at+Duration::from_millis(10),0));
        let base=format!("PAD_ROUTE:REQ={N};EPOCH={E};IDX=-1;SLOT=1;MASK=16;AGE_MS=40");
        for bad in [base.replace("SLOT=1","SLOT=-1"),base.replace("IDX=-1","IDX=0"),base.replace("AGE_MS=40","AGE_MS=250"),
            base.replace("MASK=16","MASK=65536"),base.replace("SLOT=1","SLOT=01"),format!("{base};SLOT=1"),base.replace(N,"1123456789abcdef"),base.replace(E,"")]{
            assert!(parse_route(&bad,N,-1,at,at).is_none());
        }
    }
    #[test]fn route_probe_never_revives_old_receipts_on_clock_regression(){
        let at=Instant::now();let (tx,rx)=mpsc::channel();
        let mut probe=Probe{pending:Some(rx),latest:Some(route(at)),requested:Some(-1),
            next:Some(at+Duration::from_secs(1)),..Probe::default()};
        let high=at+Duration::from_millis(100);
        probe.tick(true,-1,high,0);
        assert!(probe.current(high,-1).is_some());
        let backwards=at+Duration::from_millis(50);
        assert!(probe.current(backwards,-1).is_none());
        probe.tick(true,-1,backwards,0);
        assert!(probe.pending.is_some()); // actual worker still owns the slot
        assert!(probe.current(high,-1).is_none());
        tx.send(Some(route(at+Duration::from_millis(40)))).unwrap();
        probe.tick(true,-1,high+Duration::from_millis(1),0);
        assert!(probe.pending.is_none());
        assert!(probe.current(high+Duration::from_millis(1),-1).is_none());
        assert!(probe.current(backwards,-1).is_none());
        assert_eq!(probe.next,Some(at+Duration::from_secs(1)));
    }
    #[test]fn guard_ack_and_readback_exact(){
        let at=Instant::now();let s=route(at);let p=Plan::Button{physical:2,action:5};
        assert_eq!(p.command(N,&s.key).unwrap(),format!("MAP_BTN_ROUTE {N} {E} -1 1 2 5"));
        assert_eq!(parse_ack(&format!("PAD_MAP_ROUTE:{N},{E},OK"),N,&s.key),Some(Feedback::Applied));
        assert!(parse_ack(&format!("PAD_MAP_ROUTE:{N},{E},OK,extra"),N,&s.key).is_none());
        assert_eq!(p.observed_match("PAD:MAP=0,0,5,0,0,0,0,0,0,0,0,0,0,0,0,0"),Some(true));
        assert_eq!(p.observed_match("PAD:MAP=5,0,5,0,0,0,0,0,0,0,0,0,0,0,0,0"),Some(false));
        let a=Plan::Axis{vr:1,physical:3,invert:-1};assert_eq!(a.observed_match("PAD:AXES=0,3,2,1;AINV=1,-1,1,1"),Some(true));
        let gate=SendGate::new();gate.cancel();assert!(gate.send(at,at+TTL,|_|Some(1)).is_none());
    }
    #[test]fn actual_ui_poll_never_falls_back_to_first_local_pad(){
        let at=Instant::now();let sample=route(at);let now=at+Duration::from_millis(20);
        let mut calls=Vec::new();
        let value=poll_selected(true,true,-1,Some(&sample),now,|slot|{calls.push(slot);(slot,4,[0.0;6])});
        assert_eq!(calls,vec![1]);assert_eq!(value.0,1);
        assert_eq!(poll_selected(true,true,-1,Some(&sample),now,|_|(0,8,[0.8;6])),(-1,0,[0.0;6]));
        for (proof,time,req) in [(None,now,-1),(Some(&sample),sample.deadline,-1),(Some(&sample),now,0)]{
            assert_eq!(poll_selected(true,true,req,proof,time,|_|panic!("unknown online route cannot poll local")) ,(-1,0,[0.0;6]));
        }
        assert_eq!(poll_selected(false,true,-1,None,now,|slot|{assert_eq!(slot,-1);(0,4,[0.0;6])}).0,0);
    }
    #[test]fn raw_poll_reuses_one_exact_route_and_rechecks_at_completion(){
        let at=Instant::now();let sample=route(at);let now=at+Duration::from_millis(20);
        let raw=super::super::xinput::LocalPad{slot:1,mask:4,axes:[-1.0,0.0,0.0,0.0,0.0,0.0],left:[i16::MIN,0],right:[0,0]};
        let mut calls=Vec::new();
        let value=poll_selected_raw(true,true,-1,Some(&sample),now,|slot|{calls.push(slot);Some(raw)}).unwrap();
        assert_eq!(calls,vec![1]);assert_eq!(value,raw);assert_eq!(value.left[0],i16::MIN);
        assert!(proven_raw(true,-1,Some(&sample),now,&value));
        assert!(!proven_raw(true,-1,Some(&sample),sample.deadline,&value));
        assert!(!proven_raw(true,-1,Some(&sample),at,&value));
        assert!(!proven_raw(true,0,Some(&sample),now,&value));
        assert!(!proven_raw(false,-1,Some(&sample),now,&value));
        assert!(!proven_raw(true,-1,None,now,&value));
        for (proof,time,req) in [(None,now,-1),(Some(&sample),sample.deadline,-1),(Some(&sample),now,0),(Some(&sample),at,-1)]{
            assert!(poll_selected_raw(true,true,req,proof,time,|_|panic!("unknown online route cannot poll")).is_none());
        }
        assert!(poll_selected_raw(true,false,-1,Some(&sample),now,|_|panic!("disabled poll")).is_none());
        calls.clear();
        let mut wrong=raw;wrong.slot=0;
        assert!(poll_selected_raw(true,true,-1,Some(&sample),now,|slot|{calls.push(slot);Some(wrong)}).is_none());
        assert!(!proven_raw(true,-1,Some(&sample),now,&wrong));
        assert_eq!(calls,vec![1]);
        calls.clear();
        assert!(poll_selected_raw(true,true,-1,Some(&sample),now,|slot|{calls.push(slot);None}).is_none());
        assert_eq!(calls,vec![1]);
        assert_eq!(poll_selected_raw(false,true,-1,None,now,|slot|{assert_eq!(slot,-1);Some(wrong)}),Some(wrong));
        let explicit=parse_route(&format!("PAD_ROUTE:REQ={N};EPOCH={E};IDX=1;SLOT=1;MASK=0;AGE_MS=0"),N,1,at,now).unwrap();
        assert_eq!(poll_selected_raw(true,true,1,Some(&explicit),now,|slot|{assert_eq!(slot,1);Some(raw)}),Some(raw));
        assert!(proven_raw(true,1,Some(&explicit),now,&raw));
    }
    #[test]fn cancelled_worker_paused_before_send_is_fenced(){
        use std::sync::Barrier;
        let gate=SendGate::new();let worker=gate.clone();
        let ready=Arc::new(Barrier::new(2));let resume=Arc::new(Barrier::new(2));let r=ready.clone();let g=resume.clone();
        let task=std::thread::spawn(move||{r.wait();g.wait();{let at=Instant::now();worker.send(at,at+TTL,|_|Some(1))}});
        ready.wait();gate.cancel();resume.wait();assert_eq!(task.join().unwrap(),None);
    }
    #[test]fn mapping_send_gate_rejects_future_origin_and_expired_receipt(){
        let at=Instant::now();let gate=SendGate::new();
        assert!(gate.send(at+Duration::from_secs(5),at+Duration::from_secs(10),|_|Some(1)).is_none());
        assert!(gate.send(at-Duration::from_secs(5),at,|_|Some(1)).is_none());
        assert_eq!(gate.send(at,at+Duration::from_secs(5),|_|Some(1)),Some(1));
    }
    #[test]fn neutral_and_held_edges_are_not_captured(){
        let mut neutral=false;let mut axes=[0.0;6];axes[2]=0.8;
        assert!(axis_edge(&mut neutral,&axes).is_none());axes[2]=0.0;assert!(axis_edge(&mut neutral,&axes).is_none());
        axes[4]=0.7;assert_eq!(axis_edge(&mut neutral,&axes),Some(4));
        let mut prev=1;assert!(button_edge(&mut prev,1).is_none());assert!(button_edge(&mut prev,0).is_none());
        assert_eq!(button_edge(&mut prev,1),Some(0));assert!(button_edge(&mut prev,7).is_none());
    }
    #[test]fn ack_never_persists_on_route_change_or_expiry(){
        let at=Instant::now();let s=route(at);let now=at+Duration::from_millis(20);let plan=Plan::Button{physical:1,action:2};
        let make=|feedback,received|{let(tx,rx)=mpsc::channel();tx.send(Completion{feedback,received}).unwrap();Work{key:s.key.clone(),plan,started:now,last_poll:now,deadline:s.deadline,rx,gate:SendGate::new(),cancelled:false}};
        assert_eq!(make(Feedback::Applied,now).poll(Some(&s),now),Some((Feedback::Applied,Some(plan))));
        assert_eq!(make(Feedback::Applied,now+Duration::from_millis(1)).poll(Some(&s),now),Some((Feedback::AckNotSaved,None)));
        assert_eq!(make(Feedback::Applied,at).poll(Some(&s),now),Some((Feedback::AckNotSaved,None)));
        assert_eq!(make(Feedback::Applied,now).poll(None,now),Some((Feedback::AckNotSaved,None)));
        assert_eq!(make(Feedback::Applied,now).poll(Some(&s),s.deadline),Some((Feedback::AckNotSaved,None)));
        assert_eq!(make(Feedback::ObservedMatch,now).poll(Some(&s),now),Some((Feedback::ObservedMatch,None)));
        let mut changed=s.clone();changed.key.epoch="1123456789abcdef0123456789abcdef".into();
        assert_eq!(make(Feedback::Applied,now).poll(Some(&changed),now),Some((Feedback::AckNotSaved,None)));
    }

    #[test]
    fn pending_ack_cannot_survive_observed_route_aba_or_renew_original_deadline() {
        let at = Instant::now();
        let a = route(at);
        let mut b = route(at);
        b.key.epoch = "1123456789abcdef0123456789abcdef".into();
        b.key.slot = 2;
        // Detect comparisons that accidentally ignore one part of the route key.
        let mut epoch_only = a.clone();
        epoch_only.key.epoch = b.key.epoch.clone();
        let mut slot_only = a.clone();
        slot_only.key.slot = b.key.slot;
        let refreshed_a = route(at + Duration::from_millis(20));
        let before_loss = at + Duration::from_millis(20);
        let loss_at = before_loss + Duration::from_millis(1);
        let ack_at = at + Duration::from_millis(40);
        let plan = Plan::Axis { vr:1, physical:3, invert:-1 };
        let pending = || {
            let (tx, rx) = mpsc::channel();
            (tx, Work { key:a.key.clone(), plan, started:a.received,last_poll:a.received,deadline:a.deadline, rx,
                gate:SendGate::new(), cancelled:false })
        };
        assert!(b.current(loss_at, -1) && b.key != a.key);
        assert!(refreshed_a.current(ack_at, -1) && refreshed_a.key == a.key);
        // Same-key refreshed observations normally remain usable before the
        // original ACK deadline. This is not permission to forget an observed
        // change/loss while the ACK receiver is still empty.
        let (tx, mut work) = pending();
        assert_eq!(work.poll(Some(&a), before_loss), None);
        tx.send(Completion { feedback:Feedback::Applied, received:ack_at }).unwrap();
        assert_eq!(work.poll(Some(&refreshed_a), ack_at), Some((Feedback::Applied, Some(plan))));
        for missing_or_changed in [None, Some(&b), Some(&epoch_only), Some(&slot_only)] {
            let (tx, mut work) = pending();
            assert_eq!(work.poll(Some(&a), before_loss), None);
            assert_eq!(work.poll(missing_or_changed, loss_at), None);
            assert!(work.cancelled);
            tx.send(Completion { feedback:Feedback::Applied, received:ack_at }).unwrap();
            assert_eq!(work.poll(Some(&refreshed_a), ack_at), Some((Feedback::AckNotSaved, None)));
        }
        // A regressing UI clock is also an observed discontinuity. A later
        // same-key refreshed receipt cannot reinstate settings-save authority.
        let (tx, mut work)=pending();
        assert_eq!(work.poll(Some(&a),before_loss),None);
        assert_eq!(work.poll(Some(&a),before_loss-Duration::from_millis(1)),None);
        tx.send(Completion{feedback:Feedback::Applied,received:ack_at}).unwrap();
        assert_eq!(work.poll(Some(&refreshed_a),ack_at),Some((Feedback::AckNotSaved,None)));
        // Even uninterrupted same-key refresh cannot extend the operation's
        // own original deadline. An ACK received early but adopted too late
        // must not be persisted merely because the new route proof is fresh.
        let (tx, mut work) = pending();
        tx.send(Completion { feedback:Feedback::Applied, received:ack_at }).unwrap();
        let late_route = route(a.deadline - Duration::from_millis(20));
        assert!(late_route.current(a.deadline, -1));
        assert_eq!(work.poll(Some(&late_route), a.deadline), Some((Feedback::AckNotSaved, None)));
    }
}
