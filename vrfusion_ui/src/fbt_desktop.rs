//! Local FBT desktop snapshot V2 wire/proof helpers and bounded worker. No fallback.
//! A proof is only a bounded observation; the driver must atomically validate
//! the immutable tuple on mutation. The UI caller still owns visibility and
//! current selector/STAT/consent checks, and must never retry a lock implicitly.
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex, mpsc::{self, Receiver, TryRecvError}};
use super::{AppState, FbtActions, DriverSample, kinect_select};

const MAX_REPLY: usize = 256;
const TTL: Duration = Duration::from_secs(2);

fn exact_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && value.bytes().any(|b| b != b'0')
}

fn positive(value: &str, max: u64) -> Option<u64> {
    if value.is_empty() || value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u64 = value.parse().ok()?;
    (n > 0 && n <= max).then_some(n)
}

fn bounded(text: &str) -> bool { text.len() < MAX_REPLY && text.is_ascii() }

#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    epoch: String,
    slot: u8,
    generation: u64,
    frozen_at: u64,
}
impl Key {
    fn parse<'a>(f: &mut impl Iterator<Item = &'a str>) -> Option<Self> {
        let epoch = f.next()?;
        if !exact_hex(epoch, 32) { return None; }
        Some(Self { epoch: epoch.into(), slot: positive(f.next()?, 8)? as u8,
            generation: positive(f.next()?, u64::MAX)?, frozen_at: positive(f.next()?, u64::MAX)? })
    }
    // Compare the parts observed in the existing selector and trusted STAT.
    // The generation is available only through the dedicated V2 observation.
    fn matches_observed(&self, epoch: &str, slot: u8, frozen_at: u64) -> bool {
        self.epoch == epoch && self.slot == slot && self.frozen_at == frozen_at
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Availability { Ready, Locked }
#[derive(Clone, Debug, Eq, PartialEq)]
struct Proof {
    key: Key,
    availability: Availability,
    observed: Instant,
    deadline: Instant,
}
impl Proof {
    fn current(&self, now: Instant) -> bool { now >= self.observed && now < self.deadline }
    fn allows_lock(&self, current: &Key, now: Instant) -> bool {
        self.availability == Availability::Ready && self.key == *current && self.current(now)
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
enum QueryReply { Unavailable, Present(Proof) }

fn query_command(nonce: &str) -> Option<String> {
    exact_hex(nonce, 16).then(|| format!("GET_FBT_DESKTOP_V2 {nonce}"))
}

fn parse_query(text: &str, nonce: &str, requested: Instant, received: Instant) -> Option<QueryReply> {
    if !bounded(text) || !exact_hex(nonce, 16) || received.checked_duration_since(requested)? >= TTL {
        return None;
    }
    let mut fields = text.strip_prefix("FBT_DESKTOP_V2:")?.split(',');
    if fields.next()? != nonce { return None; }
    let mut payload = fields.peekable();
    if payload.peek() == Some(&"UNAVAILABLE") {
        payload.next();
        return payload.next().is_none().then_some(QueryReply::Unavailable);
    }
    let key = Key::parse(&mut payload)?;
    let left = positive(payload.next()?, 300_000)?;
    let availability = match payload.next()? {
        "READY" => Availability::Ready, "LOCKED" => Availability::Locked, _ => return None,
    };
    if payload.next().is_some() { return None; }
    // Charge the full RTT against the reported remaining interval rather than
    // extending authority from receipt. No cross-device timestamp subtraction.
    let deadline = requested.checked_add(TTL.min(Duration::from_millis(left)))?;
    (received < deadline).then_some(QueryReply::Present(Proof { key, availability, observed: received, deadline }))
}

// One prepared click, not a reusable permission. The eventual network caller
// must gate final submission against its live visibility/current route and
// consume the click once; this pure value does not send or auto-retry anything.
#[derive(Debug)]
struct LockRequest { nonce: String, key: Key, prepared: Instant, deadline: Instant }
impl LockRequest {
    fn prepare(nonce: &str, proof: &Proof, current: &Key, now: Instant) -> Option<Self> {
        if !exact_hex(nonce, 16) || !proof.allows_lock(current, now) { return None; }
        Some(Self { nonce: nonce.into(), key: current.clone(), prepared: now, deadline: proof.deadline })
    }
    // Consume the prepared click when constructing the command. The returned
    // pending value can parse one ACK but cannot generate another command.
    fn into_command(self, current: &Key, now: Instant) -> Option<(String, PendingAck)> {
        if self.key != *current || now < self.prepared || now >= self.deadline { return None; }
        let key = &self.key;
        let command = format!("FBT_FREEZE_DESKTOP_V2 {} {} {} {} {} CONFIRM_HEADSET_REMOVED",
            self.nonce, key.epoch, key.slot, key.generation, key.frozen_at);
        Some((command, PendingAck { nonce: self.nonce, key: self.key, prepared: now, deadline: self.deadline }))
    }
}
#[derive(Debug)]
struct PendingAck { nonce: String, key: Key, prepared: Instant, deadline: Instant }
impl PendingAck {
    // Consume this request on the one response attempt, including malformed
    // or unknown responses. Actual send success is the caller's observation.
    // No ACK means no verified outcome, not failure to mutate.
    fn parse_ack(self, text: &str, current: &Key, sent: Instant, received: Instant) -> Option<Ack> {
        if self.key != *current || !bounded(text) || sent < self.prepared || sent >= self.deadline
            || received.checked_duration_since(sent)? >= TTL || received >= self.deadline { return None; }
        let mut f = text.strip_prefix("FBT_DESKTOP_ACK_V2:")?.split(',');
        if f.next()? != self.nonce || Key::parse(&mut f)? != self.key { return None; }
        let result = match f.next()? { "OK" => Ack::Ok, "STALE" => Ack::Stale,
            "UNAVAILABLE" => Ack::Unavailable, _ => return None };
        f.next().is_none().then_some(result)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Ack { Ok, Stale, Unavailable }

// Observed current selector and STAT scope. The deadline covers the selector
// and reported freeze lifetime; the final send additionally rechecks the
// latest shared DriverSample's strict TTL. No raw identity leaves this module.
#[derive(Clone, Debug)]
pub(super) struct Scope { epoch: String, slot: u8, frozen_at: u64, deadline: Instant }
impl Scope {
    pub(super) fn from_sample(sample: Option<DriverSample>, selector: Option<&kinect_select::Snapshot>, now: Instant) -> Option<Self> {
        let (epoch,slot,selector_deadline)=selector?.active_route(now)?;
        let frozen_at=FbtActions::at(sample,now,false,true).desktop_id?;
        let left=sample?.fbt_freeze_at_poll(now)?.left;
        let deadline=selector_deadline.min(now.checked_add(left)?);
        (now<deadline).then(||Self{epoch:epoch.into(),slot,frozen_at,deadline})
    }
    fn same(&self,other:&Self)->bool{self.epoch==other.epoch&&self.slot==other.slot&&self.frozen_at==other.frozen_at}
    fn matches(&self,key:&Key,now:Instant)->bool{now<self.deadline&&key.matches_observed(&self.epoch,self.slot,self.frozen_at)}
}

// One cancellation gate per work item; revoked gates cannot be rearmed even
// when the observed route later returns to the same tuple. Lock order is
// gate -> shared AppState, never reversed. Only the nonblocking send is inside
// the guard; a datagram already handed to the OS cannot be recalled.
#[derive(Clone)]
struct SendGate(Arc<Mutex<Option<Scope>>>);
impl SendGate {
    fn new(scope:Scope)->Self{Self(Arc::new(Mutex::new(Some(scope))))}
    fn revoke(&self){if let Ok(mut live)=self.0.lock(){*live=None;}}
    fn update(&self,scope:&Scope,now:Instant){
        if let Ok(mut live)=self.0.lock(){
            if live.as_ref().is_some_and(|old|old.same(scope)&&now<old.deadline&&now<scope.deadline){*live=Some(scope.clone());}else{*live=None;}
        }
    }
    fn active(&self,now:Instant)->bool{self.0.lock().ok().is_some_and(|live|live.as_ref().is_some_and(|s|now<s.deadline))}
    fn send<T>(&self,shared:&Arc<Mutex<AppState>>,expected:&Scope,op:impl FnOnce(Instant)->Option<T>)->Option<T>{
        let live=self.0.lock().ok()?;
        let current=live.as_ref()?;
        let state=shared.lock().ok()?;
        let now=Instant::now();
        if !current.same(expected)||now>=current.deadline||now>=expected.deadline
            ||FbtActions::at(state.driver_sample,now,false,true).desktop_id!=Some(expected.frozen_at){return None;}
        op(now)
    }
}
fn read_reply(socket:&std::net::UdpSocket)->Option<String>{
    let mut buffer=[0u8;MAX_REPLY+1];let n=socket.recv(&mut buffer).ok()?;
    if n>=MAX_REPLY{return None;}
    Some(std::str::from_utf8(&buffer[..n]).ok()?.to_owned())
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) enum Feedback { Accepted, Stale, Unavailable, Unknown }
enum ResultKind { Query(Option<QueryReply>), Lock(Option<Ack>) }
struct Work { rx:Receiver<ResultKind>, gate:SendGate, scope:Scope, lock:bool, deadline:Instant }
#[derive(Default)]
pub(super) struct Probe {
    scope:Option<Scope>, proof:Option<Proof>, consent:Option<Key>,
    work:Option<Work>, next_query:Option<Instant>, feedback:Option<Feedback>, retired:Option<Scope>,last_nonce:Option<String>,
}
impl Drop for Probe {fn drop(&mut self){self.cancel();}}
impl Probe {
    pub(super) fn cancel(&mut self){
        if let Some(work)=self.work.as_ref(){work.gate.revoke();}
        self.scope=None;self.proof=None;self.consent=None;self.feedback=None;
        // Keep the receiver until its bounded worker exits, so canceled work
        // cannot be replaced by a second simultaneous transaction.
    }
    pub(super) fn release(&mut self,scope:Option<Scope>){self.retired=scope.or_else(||self.scope.clone()).or(self.retired.take());self.cancel();}
    // Called as soon as the ordinary selector/STAT observation changes,
    // before waiting for layout to discover whether the card is visible.
    pub(super) fn check_route(&mut self,scope:Option<&Scope>,now:Instant){
        if self.scope.as_ref().is_some_and(|old|now>=old.deadline||scope.is_none_or(|s|!old.same(s)||now>=s.deadline)){
            self.cancel();
        }
    }
    pub(super) fn feedback(&self)->Option<Feedback>{self.feedback}
    pub(super) fn busy(&self)->bool{self.work.as_ref().is_some_and(|w|w.lock)}
    fn usable(&self,scope:&Scope,now:Instant)->Option<&Proof>{
        if self.busy()||self.retired.as_ref().is_some_and(|r|r.same(scope))
            ||self.scope.as_ref().is_none_or(|old|!old.same(scope)||now>=old.deadline){return None;}
        self.proof.as_ref().filter(|p|scope.matches(&p.key,now)&&p.allows_lock(&p.key,now))
    }
    pub(super) fn ready(&self,scope:Option<&Scope>,now:Instant)->bool{scope.and_then(|s|self.usable(s,now)).is_some()}
    pub(super) fn checked(&self,scope:Option<&Scope>,now:Instant)->bool{
        scope.and_then(|s|self.usable(s,now)).is_some_and(|p|self.consent.as_ref()==Some(&p.key))
    }
    pub(super) fn can_submit(&self,scope:Option<&Scope>,now:Instant)->bool{self.work.is_none()&&self.checked(scope,now)}
    // Checkbox changes apply only to the same proof drawn for that widget.
    pub(super) fn change_confirmation(&mut self,scope:&Scope,now:Instant,checked:bool){
        self.consent=if checked{self.usable(scope,now).map(|p|p.key.clone())}else{None};
    }
    fn accept_result(&mut self,work:Work,result:ResultKind,scope:&Scope,now:Instant){
        let live=work.gate.active(now)&&work.scope.same(scope)&&now<work.deadline&&now<scope.deadline;
        work.gate.revoke();
        if !live{if work.lock&&work.scope.same(scope){self.feedback=Some(Feedback::Unknown);}return;}
        match result{
            ResultKind::Query(Some(QueryReply::Present(p))) if p.current(now)&&scope.matches(&p.key,now)=>{
                if self.proof.as_ref().is_none_or(|old|old.key!=p.key)||p.availability!=Availability::Ready{self.consent=None;}
                self.proof=Some(p);self.feedback=None;
            }
            ResultKind::Query(_)=>{self.proof=None;self.consent=None;
                if self.feedback==Some(Feedback::Accepted){self.feedback=None;}}
            ResultKind::Lock(reply)=>{
                self.proof=None;self.consent=None;
                self.feedback=Some(match reply{Some(Ack::Ok)=>Feedback::Accepted,Some(Ack::Stale)=>Feedback::Stale,
                    Some(Ack::Unavailable)=>Feedback::Unavailable,None=>Feedback::Unknown});
            }
        }
    }
    fn fresh_nonce(&mut self)->Option<String>{
        let nonce=kinect_select::nonce()?;
        if self.last_nonce.as_ref()==Some(&nonce){return None;}
        self.last_nonce=Some(nonce.clone());Some(nonce)
    }
    pub(super) fn reconcile(&mut self,scope:Option<Scope>,port:u16,shared:&Arc<Mutex<AppState>>,now:Instant){
        let Some(scope)=scope.filter(|s|now<s.deadline) else{self.cancel();self.drain_canceled(now);return;};
        if self.retired.as_ref().is_some_and(|r|r.same(&scope)){self.cancel();self.drain_canceled(now);return;}
        self.retired=None;
        if self.scope.as_ref().is_none_or(|old|!old.same(&scope)||now>=old.deadline){self.cancel();}
        self.scope=Some(scope.clone());
        if self.proof.as_ref().is_some_and(|p|!p.current(now)||!scope.matches(&p.key,now)){
            self.proof=None;self.consent=None;
        }
        if let Some(work)=self.work.as_ref(){work.gate.update(&scope,now);}
        let result=self.work.as_ref().map(|w|w.rx.try_recv());
        match result{
            Some(Ok(reply))=>{let work=self.work.take().unwrap();self.delay_query(now);self.accept_result(work,reply,&scope,now);}
            Some(Err(TryRecvError::Disconnected))=>{let work=self.work.take().unwrap();self.delay_query(now);
                let result=if work.lock{ResultKind::Lock(None)}else{ResultKind::Query(None)};
                self.accept_result(work,result,&scope,now);}
            _=>{}
        }
        if self.work.is_some()||self.next_query.is_some_and(|at|now<at)||self.checked(Some(&scope),now){return;}
        self.delay_query(now);
        let Some(nonce)=self.fresh_nonce()else{self.proof=None;self.consent=None;return;};
        let gate=SendGate::new(scope.clone());let worker_gate=gate.clone();let expected=scope.clone();let shared=shared.clone();
        let (tx,rx)=mpsc::channel();
        let deadline=now.checked_add(TTL).unwrap_or(now).min(scope.deadline);
        let spawn=std::thread::Builder::new().name("fbt-desktop-query".into()).spawn(move||{
            let requested=Instant::now();
            let result=(||{
                let command=query_command(&nonce)?;
                let socket=super::connect_telemetry_udp(port,Duration::from_millis(250))?;
                socket.set_nonblocking(true).ok()?;
                worker_gate.send(&shared,&expected,|at|{if at>=deadline{return None;}socket.send(command.as_bytes()).ok().filter(|n|*n==command.len())})?;
                socket.set_nonblocking(false).ok()?;
                let reply=read_reply(&socket)?;
                parse_query(&reply,&nonce,requested,Instant::now())
            })();
            let _=tx.send(ResultKind::Query(result));
        });
        if spawn.is_ok(){self.work=Some(Work{rx,gate,scope,lock:false,deadline});}else{self.proof=None;self.consent=None;}
    }
    fn delay_query(&mut self,now:Instant){
        if let Some(at)=now.checked_add(Duration::from_secs(1)){self.next_query=Some(self.next_query.map_or(at,|old|old.max(at)));}
    }
    fn drain_canceled(&mut self,now:Instant){
        if self.work.as_ref().is_some_and(|w|!matches!(w.rx.try_recv(),Err(TryRecvError::Empty))){self.work=None;self.delay_query(now);}
    }
    pub(super) fn submit(&mut self,scope:&Scope,port:u16,shared:&Arc<Mutex<AppState>>,now:Instant){
        if self.work.is_some()||!self.checked(Some(scope),now){return;}
        self.consent=None;
        let Some(proof)=self.proof.take()else{return;};
        let Some(nonce)=self.fresh_nonce()else{self.feedback=Some(Feedback::Unknown);return;};
        let Some(request)=LockRequest::prepare(&nonce,&proof,&proof.key,now)else{self.feedback=Some(Feedback::Unknown);return;};
        let gate=SendGate::new(scope.clone());let worker_gate=gate.clone();let expected=scope.clone();let shared=shared.clone();
        let deadline=proof.deadline.min(scope.deadline);let key=proof.key;
        let (tx,rx)=mpsc::channel();self.feedback=None;
        let spawn=std::thread::Builder::new().name("fbt-desktop-lock".into()).spawn(move||{
            let result=(||{
                let socket=super::connect_telemetry_udp(port,Duration::from_millis(250))?;
                socket.set_nonblocking(true).ok()?;
                let (pending,sent)=worker_gate.send(&shared,&expected,|at|{
                    if at>=deadline{return None;}
                    let (command,pending)=request.into_command(&key,at)?;
                    socket.send(command.as_bytes()).ok().filter(|n|*n==command.len())?;
                    Some((pending,at))
                })?;
                socket.set_nonblocking(false).ok()?;
                let reply=read_reply(&socket)?;
                pending.parse_ack(&reply,&key,sent,Instant::now())
            })();
            let _=tx.send(ResultKind::Lock(result));
        });
        if spawn.is_ok(){self.work=Some(Work{rx,gate,scope:scope.clone(),lock:true,deadline});}
        else{self.feedback=Some(Feedback::Unknown);}
        // No automatic mutation retry. Bound the next read-only refresh too.
        self.delay_query(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NONCE: &str = "0123456789abcdef";
    const LOCK_NONCE: &str = "1123456789abcdef";
    const EPOCH: &str = "0123456789abcdef0123456789abcdef";
    fn query(left: u64, availability: &str) -> String {
        format!("FBT_DESKTOP_V2:{NONCE},{EPOCH},2,7,123,{left},{availability}")
    }
    fn proof(start: Instant, left: u64, availability: &str) -> Proof {
        let QueryReply::Present(p) = parse_query(&query(left, availability), NONCE, start, start).unwrap() else { panic!("missing proof") };
        p
    }
    fn ack(result: &str) -> String { format!("FBT_DESKTOP_ACK_V2:{LOCK_NONCE},{EPOCH},2,7,123,{result}") }

    #[test]
    fn query_grammar_and_observed_tuple() {
        let t = Instant::now();
        assert_eq!(query_command(NONCE), Some(format!("GET_FBT_DESKTOP_V2 {NONCE}")));
        for bad in ["", "0000000000000000", "0123456789ABCDEF", "0123456789abcdef "] { assert!(query_command(bad).is_none()); }
        assert_eq!(parse_query(&format!("FBT_DESKTOP_V2:{NONCE},UNAVAILABLE"), NONCE, t, t), Some(QueryReply::Unavailable));
        let p = proof(t, 300000, "READY");
        assert!(p.key.matches_observed(EPOCH, 2, 123));
        assert!(!p.key.matches_observed(EPOCH, 1, 123));
        assert!(!p.key.matches_observed(EPOCH, 2, 124));
        assert!(!p.key.matches_observed("1123456789abcdef0123456789abcdef", 2, 123));
        assert!(p.allows_lock(&p.key, t));
        assert!(!proof(t, 1000, "LOCKED").allows_lock(&p.key, t));
        let q = query(1000, "READY");
        let bad = [format!("{q},extra"), format!("{q}\n"), format!("{q} "), format!("{q}\0"),
            q.replace(NONCE, LOCK_NONCE), q.replace(EPOCH, &"0".repeat(32)), q.replace(EPOCH, &EPOCH.to_uppercase()),
            q.replace(",2,7,123,", ",0,7,123,"), q.replace(",2,7,123,", ",9,7,123,"),
            q.replace(",2,7,123,", ",02,7,123,"), q.replace(",2,7,123,", ",2,0,123,"),
            q.replace(",2,7,123,", ",2,07,123,"), q.replace(",2,7,123,", ",2,18446744073709551616,123,"),
            q.replace(",2,7,123,", ",2,7,0,"), q.replace(",2,7,123,", ",2,7,+123,"),
            q.replace(",1000,", ",0,"), q.replace(",1000,", ",300001,"), q.replace(",1000,", ",01000,"),
            q.replace("READY", "ready"), format!("FBT_DESKTOP_V2:{NONCE},UNAVAILABLE,extra"), "x".repeat(256)];
        for text in bad { assert!(parse_query(&text, NONCE, t, t).is_none(), "{text:?}"); }
        let max = q.replace(",7,123,", ",18446744073709551615,18446744073709551615,");
        assert!(parse_query(&max, NONCE, t, t).is_some());
    }

    #[test]
    fn request_start_ttl_and_remaining_time() {
        let t = Instant::now(); let q = query(300000, "READY");
        assert!(parse_query(&q, NONCE, t, t+TTL).is_none());
        assert!(parse_query(&q, NONCE, t, t-Duration::from_millis(1)).is_none());
        assert!(parse_query(&query(100, "READY"), NONCE, t, t+Duration::from_millis(100)).is_none());
        let QueryReply::Present(p) = parse_query(&query(100, "READY"), NONCE, t, t+Duration::from_millis(50)).unwrap() else { panic!() };
        assert!(!p.current(t+Duration::from_millis(49)));
        assert!(p.current(t+Duration::from_millis(99)));
        assert!(!p.current(t+Duration::from_millis(100)));
        let p = proof(t, 300000, "READY");
        assert!(p.current(t+TTL-Duration::from_millis(1)));
        assert!(!p.current(t+TTL));
    }

    fn scope(t:Instant)->Scope{Scope{epoch:EPOCH.into(),slot:2,frozen_at:123,deadline:t+TTL}}
    fn sample(t:Instant)->DriverSample{DriverSample::parse("FBT_PROFILE=10,20,30,40,50,60,70,80;FBT_CAL=ready;FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=1200;FBT_FREEZE_ID=123;FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=0",t)}
    #[test]
    fn observed_gate_cancel_and_latest_shared_stat_no_socket(){
        let t=Instant::now();let scope=scope(t);let gate=SendGate::new(scope.clone());
        let shared=Arc::new(Mutex::new(AppState{driver_sample:Some(sample(t)),..AppState::default()}));
        assert_eq!(gate.send(&shared,&scope,|_|Some(7)),Some(7));
        shared.lock().unwrap().driver_sample=None;
        assert_eq!(gate.send(&shared,&scope,|_|panic!("stale shared state sent")),None::<()>);
        shared.lock().unwrap().driver_sample=Some(sample(Instant::now()));
        gate.revoke();gate.update(&scope,Instant::now());
        assert_eq!(gate.send(&shared,&scope,|_|panic!("revoked gate sent")),None::<()>);
        let wrong=Scope{slot:1,..scope.clone()};let gate=SendGate::new(scope.clone());
        gate.update(&wrong,Instant::now());gate.update(&scope,Instant::now());
        assert_eq!(gate.send(&shared,&scope,|_|panic!("ABA gate sent")),None::<()>);
        // Actual worker paused immediately before the final guard. Revocation
        // wins without using a socket or invoking the synthetic send closure.
        let gate=SendGate::new(scope.clone());let worker_gate=gate.clone();let worker_scope=scope.clone();
        let barrier=Arc::new(std::sync::Barrier::new(2));let worker_barrier=barrier.clone();
        let worker=std::thread::spawn(move||{worker_barrier.wait();worker_gate.send(&shared,&worker_scope,|_|panic!("canceled worker sent"))});
        gate.revoke();barrier.wait();assert_eq!(worker.join().unwrap(),None::<()>);
    }
    fn fake_work(scope:&Scope,lock:bool)->(mpsc::Sender<ResultKind>,Work){
        let (tx,rx)=mpsc::channel();(tx,Work{rx,gate:SendGate::new(scope.clone()),scope:scope.clone(),lock,deadline:scope.deadline})
    }
    #[test]
    fn probe_current_consent_generation_cancel_and_unknown_ack_no_socket(){
        let t=Instant::now();let scope=scope(t);let shared=Arc::new(Mutex::new(AppState::default()));
        let mut p=Probe::default();p.next_query=Some(t+Duration::from_secs(10));
        p.reconcile(Some(scope.clone()),1,&shared,t);
        assert!(!p.ready(Some(&scope),t)); // old/unknown driver cannot use legacy path
        let (tx,w)=fake_work(&scope,false);p.work=Some(w);tx.send(ResultKind::Query(Some(QueryReply::Present(proof(t,1000,"READY"))))).unwrap();
        p.reconcile(Some(scope.clone()),1,&shared,t);assert!(p.ready(Some(&scope),t));
        p.change_confirmation(&scope,t,true);assert!(p.can_submit(Some(&scope),t));
        let (tx,w)=fake_work(&scope,false);p.work=Some(w);
        assert!(!p.can_submit(Some(&scope),t)); // no second transaction during a query
        let mut replacement=proof(t,1000,"READY");replacement.key.generation=8;
        tx.send(ResultKind::Query(Some(QueryReply::Present(replacement)))).unwrap();
        p.reconcile(Some(scope.clone()),1,&shared,t);assert!(!p.checked(Some(&scope),t));
        p.change_confirmation(&scope,t,true);assert!(p.checked(Some(&scope),t));
        let (tx,w)=fake_work(&scope,true);let gate=w.gate.clone();p.work=Some(w);p.proof=None;p.consent=None;
        p.cancel();assert!(!gate.active(t));
        tx.send(ResultKind::Lock(Some(Ack::Ok))).unwrap();
        p.reconcile(Some(scope.clone()),1,&shared,t);assert_ne!(p.feedback(),Some(Feedback::Accepted));
        assert!(!p.ready(Some(&scope),t));
        let (tx,w)=fake_work(&scope,true);p.work=Some(w);tx.send(ResultKind::Lock(None)).unwrap();
        p.reconcile(Some(scope.clone()),1,&shared,t);assert_eq!(p.feedback(),Some(Feedback::Unknown));
        assert!(!p.can_submit(Some(&scope),t));
        let (tx,w)=fake_work(&scope,false);p.work=Some(w);tx.send(ResultKind::Query(Some(QueryReply::Present(proof(t,1000,"READY"))))).unwrap();
        p.reconcile(Some(scope.clone()),1,&shared,t);assert!(p.ready(Some(&scope),t));
        p.change_confirmation(&scope,t,true);p.release(Some(scope.clone()));
        p.reconcile(Some(scope.clone()),1,&shared,t);assert!(!p.ready(Some(&scope),t));
        assert!(!p.checked(Some(&scope),t));
    }
    #[test]
    fn exact_lock_and_ack_no_fallback() {
        let t = Instant::now(); let p = proof(t, 1000, "READY");
        let request = || LockRequest::prepare(LOCK_NONCE, &p, &p.key, t).unwrap();
        let next = Key { generation: 8, ..p.key.clone() };
        assert!(LockRequest::prepare(LOCK_NONCE, &p, &next, t).is_none());
        assert!(LockRequest::prepare(LOCK_NONCE, &proof(t, 1000, "LOCKED"), &p.key, t).is_none());
        assert!(LockRequest::prepare(LOCK_NONCE, &p, &p.key, t+Duration::from_secs(1)).is_none());
        assert_eq!(request().into_command(&p.key, t).unwrap().0, format!("FBT_FREEZE_DESKTOP_V2 {LOCK_NONCE} {EPOCH} 2 7 123 CONFIRM_HEADSET_REMOVED"));
        assert!(request().into_command(&next, t).is_none());
        assert!(request().into_command(&p.key, t+Duration::from_secs(1)).is_none());
        let pending = || request().into_command(&p.key, t).unwrap().1;
        assert_eq!(pending().parse_ack(&ack("OK"), &p.key, t, t), Some(Ack::Ok));
        assert_eq!(pending().parse_ack(&ack("STALE"), &p.key, t, t), Some(Ack::Stale));
        assert_eq!(pending().parse_ack(&ack("UNAVAILABLE"), &p.key, t, t), Some(Ack::Unavailable));
        let ok = ack("OK");
        for bad in ["OK".into(), "FBT_FREEZE_DESKTOP:OK".into(), ack("UNKNOWN"), format!("{ok}\n"), format!("{ok},x"),
            ok.replace(LOCK_NONCE, NONCE), ok.replace(EPOCH, "1123456789abcdef0123456789abcdef"),
            ok.replace(",2,7,123,", ",1,7,123,"), ok.replace(",2,7,123,", ",2,8,123,"), ok.replace(",2,7,123,", ",2,7,124,")] {
            assert!(pending().parse_ack(&bad, &p.key, t, t).is_none(), "{bad:?}");
        }
        assert!(pending().parse_ack(&ok, &next, t, t).is_none());
        assert!(pending().parse_ack(&ok, &p.key, t, t+Duration::from_secs(1)).is_none());
        assert!(pending().parse_ack(&ok, &p.key, t, t-Duration::from_millis(1)).is_none());
    }
}
