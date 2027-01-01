use super::telemetry::{FbtOffsets,FbtFreezeStatus,format_fbt_offsets,valid_fbt_offsets};
use super::{DriverSample,kinect_select};
use std::sync::{Arc,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,TryRecvError}};
use std::time::{Duration,Instant};

// A frozen snapshot ID alone does not identify a sensor/driver lifetime.
// New V2 carries exact public selector epoch and slot; no legacy fallback.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Route{epoch:[u8;32],slot:u8,id:u64}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Scope{pub route:Route,deadline:Instant}
impl Scope{
    pub fn from_sample(sample:Option<DriverSample>,selector:Option<&kinect_select::Snapshot>,now:Instant)->Option<Self>{
        let (epoch,slot,route_deadline)=selector?.active_route(now)?;
        let epoch:[u8;32]=epoch.as_bytes().try_into().ok()?;
        let f=sample?.fbt_freeze_at_poll(now)?;
        if f.status!=FbtFreezeStatus::Frozen||f.left.is_zero(){return None;}
        let id=f.id.filter(|id|*id!=0)?;
        let deadline=route_deadline.min(now.checked_add(f.left)?);
        (now<deadline&&slot!=0&&slot<=8).then_some(Self{route:Route{epoch,slot,id},deadline})
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Key {
    pub route:Route,
    pub saved:[u8;8],
    pub saved_xyz:FbtOffsets,
    pub draft:[u8;8],
    pub draft_xyz:FbtOffsets,
}
impl Key {
    fn valid(self)->bool {
        self.route.id>0&&(1..=8).contains(&self.route.slot)&&self.route.epoch.iter().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))&&self.route.epoch.iter().any(|b|*b!=b'0')
            &&self.saved.iter().chain(self.draft.iter()).all(|v|*v<=100)
            &&valid_fbt_offsets(&self.saved_xyz)&&valid_fbt_offsets(&self.draft_xyz)
    }
    fn request(self,nonce:u64)->String{
        let profile=|p:[u8;8]|p.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
        format!("GET_FBT_PREVIEW_V2 {} {} {} {} {} {} {} {}",std::str::from_utf8(&self.route.epoch).unwrap_or(""),self.route.slot,nonce,self.route.id,profile(self.saved),format_fbt_offsets(&self.saved_xyz),profile(self.draft),format_fbt_offsets(&self.draft_xyz))
    }
}
type Rows=[(u16,u16);8];
fn canonical<T:std::str::FromStr+ToString>(s:&str)->Option<T>{let n:T=s.parse().ok()?;(n.to_string()==s).then_some(n)}
fn parse(text:&str,nonce:u64,route:Route)->Option<Rows>{
    if text.len()>256||!text.is_ascii(){return None;}
    let mut fields=text.strip_prefix("FBT_PREVIEW_V2:")?.split(',');
    if fields.next()?.as_bytes()!=route.epoch||canonical::<u8>(fields.next()?)?!=route.slot{return None;}
    let n=canonical::<u64>(fields.next()?)?;let i=canonical::<u64>(fields.next()?)?;
    if n!=nonce||i!=route.id||n==0||i==0{return None;}
    let mut rows=[(0,0);8];
    for row in &mut rows{
        row.0=canonical::<u16>(fields.next()?).filter(|v|*v<=1351)?;
        row.1=canonical::<u16>(fields.next()?).filter(|v|*v<=1800)?;
    }
    fields.next().is_none().then_some(rows)
}
struct Reply{key:Key,requested:Instant,received:Instant,rows:Option<Rows>}
struct Pending{rx:Receiver<Reply>,key:Key,cancel:Arc<AtomicBool>}
#[derive(Default)]
pub(super) struct Preview{
    next:u64,scope:Option<Scope>,last_now:Option<Instant>,pending:Option<Pending>,result:Option<Reply>,
}
impl Preview {
    fn clear_work(&mut self){if let Some(p)=self.pending.take(){p.cancel.store(true,Ordering::Release);}self.result=None;}
    pub fn clear(&mut self){self.clear_work();self.scope=None;self.last_now=None;}
    pub fn reconcile(&mut self,scope:Option<Scope>,now:Instant){
        if self.last_now.is_some_and(|last|now<last){self.clear();self.last_now=Some(now);return;}
        self.last_now=Some(now);
        let scope=scope.filter(|s|now<s.deadline);
        if self.scope.is_none_or(|old|now>=old.deadline||scope.is_none_or(|new|old.route!=new.route)){self.clear_work();}
        self.scope=scope;
    }
    pub fn busy(&self)->bool{self.pending.is_some()}
    pub fn start(&mut self,key:Key,port:u16,now:Instant){
        let Some(scope)=self.scope.filter(|s|s.route==key.route&&now<s.deadline)else{return;};
        if self.busy()||!key.valid()||self.last_now.is_some_and(|last|now<last){return;}
        self.result=None;self.next=self.next.wrapping_add(1).max(1);let nonce=self.next;
        let (tx,rx)=mpsc::channel();let cancel=Arc::new(AtomicBool::new(false));let worker_cancel=cancel.clone();
        // Read-only, bounded V2 observation. A datagram already handed to the OS
        // cannot be recalled; a revoked worker can never publish its reply.
        if std::thread::Builder::new().name("fbt-preview".into()).spawn(move||{
            let requested=Instant::now();let eligible=||!worker_cancel.load(Ordering::Acquire)&&Instant::now()<scope.deadline;
            if !eligible(){return;}
            let rows=(||{
                let sock=super::connect_telemetry_udp(port,Duration::from_millis(250))?;
                if !eligible(){return None;}
                let req=key.request(nonce);if sock.send(req.as_bytes()).ok()?!=req.len(){return None;}
                let mut buf=[0;257];let n=sock.recv(&mut buf).ok()?;
                if !eligible(){return None;}
                parse(std::str::from_utf8(&buf[..n]).ok()?,nonce,key.route)
            })();
            let received=Instant::now();if !worker_cancel.load(Ordering::Acquire)&&received<scope.deadline{let _=tx.send(Reply{key,requested,received,rows});}
        }).is_ok(){self.pending=Some(Pending{rx,key,cancel});}
    }
    pub fn poll(&mut self,key:Option<Key>,now:Instant)->Option<Option<Rows>>{
        if self.last_now.is_some_and(|last|now<last){self.clear();return None;}
        self.last_now=Some(now);
        let Some(scope)=self.scope.filter(|s|now<s.deadline)else{self.clear();return None;};
        let key=key.filter(|k|k.route==scope.route);
        if key.is_none()||self.pending.as_ref().is_some_and(|p|Some(p.key)!=key)||self.result.as_ref().is_some_and(|r|Some(r.key)!=key){self.clear_work();return None;}
        if let Some(p)=&self.pending{
            match p.rx.try_recv(){
                Ok(reply)=>{self.pending=None;if Some(reply.key)==key&&reply.received.checked_duration_since(reply.requested).is_some_and(|age|age<Duration::from_secs(1))&&now.checked_duration_since(reply.requested).is_none_or(|age|age<Duration::from_secs(1)){self.result=Some(reply);}},
                Err(TryRecvError::Disconnected)=>self.pending=None,
                Err(TryRecvError::Empty)=>{},
            }
        }
        if self.result.as_ref().is_some_and(|r|now.checked_duration_since(r.requested).is_some_and(|age|age>=Duration::from_secs(10))){self.result=None;}
        self.result.as_ref().filter(|r|now>=r.received).map(|r|r.rows)
    }
}
impl Drop for Preview{fn drop(&mut self){self.clear_work();}}
#[cfg(test)]
mod tests{
    use super::*;
    fn route()->Route{Route{epoch:*b"0123456789abcdef0123456789abcdef",slot:1,id:2}}
    fn key()->Key{Key{route:route(),saved:[0;8],saved_xyz:[[0;3];8],draft:[1;8],draft_xyz:[[0;3];8]}}
    fn scope(now:Instant)->Scope{Scope{route:route(),deadline:now+Duration::from_secs(2)}}
    fn setup(now:Instant)->Preview{let mut p=Preview::default();p.reconcile(Some(scope(now)),now);p}
    fn pending(p:&mut Preview,k:Key)->mpsc::Sender<Reply>{let(tx,rx)=mpsc::channel();p.pending=Some(Pending{rx,key:k,cancel:Arc::new(AtomicBool::new(false))});tx}
    fn reply(k:Key,at:Instant)->Reply{Reply{key:k,requested:at,received:at,rows:Some([(1,2);8])}}
    #[test]fn future_preview_reply_waits_for_receipt_time_and_rollback_retires(){
        let k=key();let now=Instant::now();let received=now+Duration::from_millis(1);let mut p=setup(now);
        pending(&mut p,k).send(reply(k,received)).unwrap();assert!(p.poll(Some(k),now).is_none());
        assert_eq!(p.poll(Some(k),received),Some(Some([(1,2);8])));
        assert!(p.poll(Some(k),now).is_none());p.reconcile(Some(scope(received)),received);assert!(p.poll(Some(k),received).is_none());
    }
    #[test]fn strict_response_and_stale_result(){
        let r=route();let text=format!("FBT_PREVIEW_V2:{},1,1,2{}",std::str::from_utf8(&r.epoch).unwrap(),",5,1049".repeat(8));
        assert_eq!(parse(&text,1,r),Some([(5,1049);8]));assert!(parse(&text,2,r).is_none());
        let mut other=r;other.id=3;assert!(parse(&text,1,other).is_none());other=r;other.slot=2;assert!(parse(&text,1,other).is_none());other=r;other.epoch.fill(b'a');assert!(parse(&text,1,other).is_none());
        assert!(parse(&(text.clone()+",1"),1,r).is_none());assert!(parse(&text.replace("1049","1801"),1,r).is_none());assert!(parse(&text.replace(",5,",",1352,"),1,r).is_none());assert!(parse(&text.replace(",5,",",05,"),1,r).is_none());
        assert!(parse(&text.replace("FBT_PREVIEW_V2","FBT_PREVIEW_V1"),1,r).is_none());
        let k=key();let now=Instant::now();let mut p=setup(now);p.result=Some(reply(k,now));assert!(p.poll(Some(k),now).is_some());
        let mut changed=k;changed.draft[1]=7;assert!(p.poll(Some(changed),now).is_none());assert!(p.poll(Some(k),now).is_none());
        let tx=pending(&mut p,k);assert!(p.poll(Some(changed),now).is_none());assert!(tx.send(reply(k,now)).is_err());assert!(p.poll(Some(k),now).is_none());
        p.result=Some(reply(k,now));assert!(p.poll(Some(k),now+Duration::from_secs(10)).is_none());assert!(k.request(1).len()<511&&k.request(1).starts_with("GET_FBT_PREVIEW_V2 0123456789abcdef0123456789abcdef 1 1 2 "));
    }
    #[test]fn route_scope_aba_deadline_and_focus_retire_pending_or_cached(){
        let now=Instant::now();let k=key();let mut p=setup(now);let tx=pending(&mut p,k);
        let mut foreign=scope(now);foreign.route.epoch=*b"1123456789abcdef0123456789abcdef";
        p.reconcile(Some(foreign),now+Duration::from_millis(1));assert!(tx.send(reply(k,now)).is_err());
        p.reconcile(Some(scope(now)),now+Duration::from_millis(2));assert!(p.poll(Some(k),now+Duration::from_millis(2)).is_none());
        p.result=Some(reply(k,now+Duration::from_millis(2)));p.reconcile(None,now+Duration::from_millis(3));p.reconcile(Some(scope(now)),now+Duration::from_millis(4));assert!(p.poll(Some(k),now+Duration::from_millis(4)).is_none());
        p.result=Some(reply(k,now+Duration::from_millis(4)));let after=now+Duration::from_secs(2);p.reconcile(Some(scope(after)),after);assert!(p.poll(Some(k),after).is_none());
    }
}
