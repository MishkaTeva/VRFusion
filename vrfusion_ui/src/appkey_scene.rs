//! One explicit, sampled scene comparison. No automatic profile application,
//! persistent identity, raw AppKey output, process enumeration or live scene
//! authorization. Two consistent API reads are a snapshot, not an epoch.
use crate::appkey_advice::{self,Field,Outcome,Rule};
use std::{sync::{Arc,Mutex,atomic::{AtomicBool,Ordering},mpsc},time::{Duration,Instant}};

const TTL:Duration=Duration::from_millis(1800);
pub(super) const KEY_CAPACITY:usize=128;

#[derive(Clone)]
pub(super) struct Scope{pub owner:Arc<AtomicBool>,pub revision:u64}
impl Scope{
    pub(super) fn active(&self)->bool{self.revision!=0&&!self.owner.load(Ordering::Acquire)}
    pub(super) fn matches(&self,other:&Self)->bool{
        self.active()&&Arc::ptr_eq(&self.owner,&other.owner)&&self.revision==other.revision
    }
}

pub(super) struct OwnedRule{pub key:String,pub fields:Vec<Field>}

struct Reply{completed:Instant,outcome:Outcome}

pub(super) struct Job{
    owner:Arc<AtomicBool>,
    requested:Instant,
    canceled:Arc<AtomicBool>,
    rules:Arc<Mutex<Option<Vec<OwnedRule>>>>,
    reply:mpsc::SyncSender<Reply>,
}

pub(super) struct Pending{
    scope:Scope,requested:Instant,last_now:Instant,canceled:Arc<AtomicBool>,rx:mpsc::Receiver<Reply>,
    rules:Arc<Mutex<Option<Vec<OwnedRule>>>>,
}
impl Drop for Pending{
    fn drop(&mut self){
        self.canceled.store(true,Ordering::Release);
        // Never hold this lock across native calls; a canceled owner can
        // discard rule strings even if the OpenVR read has not returned.
        self.rules.lock().unwrap_or_else(|e|e.into_inner()).take();
    }
}

pub(super) struct Receipt{scope:Scope,requested:Instant,last_now:Instant,outcome:Outcome}
pub(super) enum Poll{Waiting,Retired,Ready(Receipt)}

fn fresh(requested:Instant,now:Instant)->bool{
    now.checked_duration_since(requested).is_some_and(|age|age<TTL)
}

pub(super) fn begin(scope:Scope,requested:Instant,rules:Vec<OwnedRule>)->(Pending,Job){
    let (reply,rx)=mpsc::sync_channel(1);
    let canceled=Arc::new(AtomicBool::new(false));
    let owner=scope.owner.clone();
    let rules=Arc::new(Mutex::new(Some(rules)));
    (Pending{scope,requested,last_now:requested,canceled:canceled.clone(),rx,rules:rules.clone()},
        Job{owner,requested,canceled,rules,reply})
}

impl Pending{
    pub(super) fn poll(&mut self,scope:Option<&Scope>,now:Instant)->Poll{
        if !scope.is_some_and(|s|self.scope.matches(s))||now<self.last_now||!fresh(self.requested,now){
            return Poll::Retired;
        }
        self.last_now=now;
        match self.rx.try_recv(){
            Ok(r) if r.completed>=self.requested&&r.completed<=now&&fresh(self.requested,r.completed)=>
                Poll::Ready(Receipt{scope:self.scope.clone(),requested:self.requested,last_now:now,outcome:r.outcome}),
            Err(mpsc::TryRecvError::Empty)=>Poll::Waiting,
            _=>Poll::Retired,
        }
    }
}
impl Receipt{
    pub(super) fn reconcile(&mut self,scope:Option<&Scope>,now:Instant)->bool{
        if now<self.last_now||!fresh(self.requested,now)||!scope.is_some_and(|s|self.scope.matches(s)){return false;}
        self.last_now=now;true
    }
    pub(super) fn outcome(&self,now:Instant)->Option<Outcome>{
        (self.scope.active()&&now>=self.last_now&&fresh(self.requested,now)).then_some(self.outcome)
    }
}

fn key_text(buf:&[u8;KEY_CAPACITY])->Option<&str>{
    let end=buf.iter().position(|&b|b==0)?;
    let key=std::str::from_utf8(&buf[..end]).ok()?;
    (!key.is_empty()&&key.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'))).then_some(key)
}

// Neither PID nor key leaves this comparison. Recheck PID and exact keys
// around each bounded accessor; a detected mismatch is ambiguous, not a match.
fn sample(mut current:impl FnMut()->bool,mut pid:impl FnMut()->u32,
    mut key:impl FnMut(u32)->Option<[u8;KEY_CAPACITY]>,matching:impl FnOnce(&str)->Option<Outcome>)->Option<Outcome>{
    if !current(){return None;}
    let first=pid();
    if !current(){return None;}
    if first==0{return Some(Outcome::MissingScene);}
    let a=key(first);
    if !current(){return None;}
    let middle=pid();
    if !current(){return None;}
    if middle!=first{return Some(Outcome::AmbiguousScene);}
    let b=key(first);
    if !current(){return None;}
    let last=pid();
    if !current(){return None;}
    if last!=first{return Some(Outcome::AmbiguousScene);}
    let (Some(a),Some(b))=(a,b)else{return Some(Outcome::MissingObservation);};
    let (Some(a),Some(b))=(key_text(&a),key_text(&b))else{return Some(Outcome::InvalidSceneKey);};
    if a!=b{return Some(Outcome::AmbiguousScene);}
    matching(a)
}

impl Job{
    pub(super) fn current(&self,now:Instant)->bool{
        !self.canceled.load(Ordering::Acquire)&&!self.owner.load(Ordering::Acquire)&&fresh(self.requested,now)
    }
    fn send(self,outcome:Outcome,not_before:Instant){
        let completed=Instant::now();
        if completed>=not_before&&self.current(completed){let _=self.reply.try_send(Reply{completed,outcome});}
    }
    pub(super) fn unavailable(self){let requested=self.requested;self.send(Outcome::MissingObservation,requested);}
    pub(super) fn run(self,pid:impl FnMut()->u32,key:impl FnMut(u32)->Option<[u8;KEY_CAPACITY]>){
        let mut last=self.requested;
        let outcome=sample(||{
            let now=Instant::now();
            if now<last||!self.current(now){return false;}
            last=now;true
        },pid,key,|candidate|{
            if !self.current(Instant::now()){return None;}
            let rules=self.rules.lock().unwrap_or_else(|e|e.into_inner()).take()?;
            if !self.current(Instant::now()){return None;}
            let borrowed:Vec<_>=rules.iter().map(|r|Rule{app_key:&r.key,fields:&r.fields}).collect();
            Some(appkey_advice::preview_manual(&borrowed,candidate))
        });
        if let Some(result)=outcome{self.send(result,last);}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn compare(rules:&[Rule<'_>],current:impl FnMut()->bool,pid:impl FnMut()->u32,
        key:impl FnMut(u32)->Option<[u8;KEY_CAPACITY]>)->Option<Outcome>{
        sample(current,pid,key,|candidate|Some(appkey_advice::preview_manual(rules,candidate)))
    }
    fn key(s:&str)->[u8;KEY_CAPACITY]{let mut b=[0xff;KEY_CAPACITY];b[..s.len()].copy_from_slice(s.as_bytes());b[s.len()]=0;b}
    #[test]
    fn exact_sample_never_exports_pid_or_key_and_change_is_unknown(){
        let f=[Field::HudScaleX100(125)];
        let rules=[Rule{app_key:"fixture.A",fields:&f}];
        let result=compare(&rules,||true,||7,|_|Some(key("fixture.A"))).unwrap();
        assert!(matches!(result,Outcome::Proposed(_)));
        assert!(!format!("{result:?}").contains("fixture.A"));
        assert_eq!(compare(&rules,||true,||7,|_|Some(key("fixture.a"))),Some(Outcome::NoRule));
        let mut p=[7,8,7].into_iter();
        assert_eq!(compare(&rules,||true,||p.next().unwrap(),|_|Some(key("fixture.A"))),Some(Outcome::AmbiguousScene));
        let mut k=["fixture.A","fixture.B"].into_iter();
        assert_eq!(compare(&rules,||true,||7,|_|Some(key(k.next().unwrap()))),Some(Outcome::AmbiguousScene));
        assert_eq!(compare(&rules,||true,||0,|_|panic!("missing PID must not read key")),Some(Outcome::MissingScene));
        assert_eq!(compare(&rules,||true,||7,|_|None),Some(Outcome::MissingObservation));
        assert_eq!(compare(&rules,||true,||7,|_|Some([b'a';KEY_CAPACITY])),Some(Outcome::InvalidSceneKey));
        let mut checks=0;
        assert_eq!(compare(&rules,||{checks+=1;checks<2},||7,|_|panic!("canceled before key")),None);
    }
    #[test]
    fn owner_scope_and_clock_fence_cancel_late_receipts(){
        let t=Instant::now();let scope=Scope{owner:Arc::new(AtomicBool::new(false)),revision:1};
        let (mut pending,job)=begin(scope.clone(),t,vec![]);
        let foreign=Scope{owner:Arc::new(AtomicBool::new(false)),revision:1};
        assert!(matches!(pending.poll(Some(&foreign),t),Poll::Retired));drop(pending);assert!(!job.current(t));
        assert!(job.rules.lock().unwrap().is_none());
        let (mut pending,job)=begin(scope.clone(),t,vec![]);
        assert!(matches!(pending.poll(Some(&scope),t+Duration::from_millis(1)),Poll::Waiting));
        assert!(matches!(pending.poll(Some(&scope),t),Poll::Retired));drop(pending);assert!(!job.current(t));
        let (mut pending,job)=begin(scope.clone(),t,vec![]);
        job.reply.try_send(Reply{completed:t,outcome:Outcome::NoRule}).unwrap();
        let Poll::Ready(mut receipt)=pending.poll(Some(&scope),t)else{panic!("sample expected");};
        assert_eq!(receipt.outcome(t),Some(Outcome::NoRule));
        assert!(!receipt.reconcile(Some(&scope),t+TTL));
        let (mut pending,job)=begin(scope.clone(),t,vec![]);
        scope.owner.store(true,Ordering::Release);
        assert!(!job.current(t));
        assert!(matches!(pending.poll(Some(&scope),t),Poll::Retired));
    }
}
