//! One owned PC updater job. No network, filesystem or process authority here.
//! Cancellation and irreversible installer handoff share one linearization lock.
use std::sync::Mutex;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Phase{Preparing,Downloading(u8),Verifying,HandingOff,Cancelled}
struct State{phase:Phase,bytes:u64}
pub(super) struct Job{total:u64,state:Mutex<State>}
impl Job{
    pub(super) fn new(total:u64)->Option<Self>{if total==0||total>200*1024*1024{return None;}Some(Self{total,state:Mutex::new(State{phase:Phase::Preparing,bytes:0})})}
    pub(super) fn phase(&self)->Phase{self.state.lock().map_or(Phase::Cancelled,|s|s.phase)}
    pub(super) fn cancellable(&self)->bool{matches!(self.phase(),Phase::Preparing|Phase::Downloading(_)|Phase::Verifying)}
    pub(super) fn current(&self)->bool{self.cancellable()}
    pub(super) fn cancel(&self)->bool{let Ok(mut s)=self.state.lock()else{return false;};if matches!(s.phase,Phase::Preparing|Phase::Downloading(_)|Phase::Verifying){s.phase=Phase::Cancelled;true}else{false}}
    pub(super) fn begin_download(&self)->bool{let Ok(mut s)=self.state.lock()else{return false;};if s.phase!=Phase::Preparing{return false;}s.phase=Phase::Downloading(0);true}
    pub(super) fn report(&self,bytes:u64)->bool{let Ok(mut s)=self.state.lock()else{return false;};if !matches!(s.phase,Phase::Downloading(_))||bytes<s.bytes||bytes>self.total{return false;}s.bytes=bytes;s.phase=Phase::Downloading((bytes*100/self.total).min(99) as u8);true}
    pub(super) fn verify(&self)->bool{let Ok(mut s)=self.state.lock()else{return false;};if !matches!(s.phase,Phase::Downloading(_))||s.bytes!=self.total{return false;}s.phase=Phase::Verifying;true}
    // The final potentially slow session/identity check stays outside the
    // mutex: cancel must remain responsive until the true point of no return.
    pub(super) fn claim_handoff_after(&self,guard:impl FnOnce()->bool)->bool{
        self.phase()==Phase::Verifying&&guard()&&self.claim_handoff()
    }
    pub(super) fn claim_handoff(&self)->bool{let Ok(mut s)=self.state.lock()else{return false;};if s.phase!=Phase::Verifying{return false;}s.phase=Phase::HandingOff;true}
}
#[cfg(test)]mod tests{
    use super::*;use std::{sync::{Arc,Barrier},thread};
    #[test]fn progress_is_bounded_and_not_handoff(){let j=Job::new(1000).unwrap();assert!(Job::new(0).is_none()&&Job::new(u64::MAX).is_none());
        assert_eq!(j.phase(),Phase::Preparing);assert!(!j.claim_handoff());assert!(j.begin_download());assert!(!j.verify());assert!(j.report(500));assert_eq!(j.phase(),Phase::Downloading(50));assert!(!j.report(499)&&!j.report(1001));
        assert!(j.report(1000));assert_eq!(j.phase(),Phase::Downloading(99));assert!(!j.claim_handoff());assert!(j.verify());assert_eq!(j.phase(),Phase::Verifying);assert!(j.claim_handoff());assert!(!j.cancel()&&!j.report(1000)&&!j.claim_handoff());}
    #[test]fn cancellation_is_terminal_at_each_pre_handoff_phase(){for phase in 0..3{let j=Job::new(1).unwrap();if phase>0{assert!(j.begin_download()&&j.report(1));}if phase>1{assert!(j.verify());}assert!(j.cancel());assert_eq!(j.phase(),Phase::Cancelled);assert!(!j.current()&&!j.report(1)&&!j.begin_download()&&!j.verify()&&!j.claim_handoff());}}
    #[test]fn final_guard_rejection_or_cancellation_never_hands_off(){
        let j=Job::new(1).unwrap();
        assert!(!j.claim_handoff_after(||panic!("guard before verification")));
        assert!(j.begin_download()&&j.report(1)&&j.verify());
        assert!(!j.claim_handoff_after(||false));assert_eq!(j.phase(),Phase::Verifying);
        // A cancelling callback represents a concurrent cancellation while
        // the external final check is running; proves no lock is held there.
        assert!(!j.claim_handoff_after(||{assert!(j.cancel());true}));
        assert_eq!(j.phase(),Phase::Cancelled);
        assert!(!j.claim_handoff_after(||panic!("cancelled guard")));
        let next=Job::new(1).unwrap();assert!(next.begin_download()&&next.report(1)&&next.verify());
        assert!(next.claim_handoff_after(||true));assert_eq!(next.phase(),Phase::HandingOff);
    }
    #[test]fn cancel_and_handoff_have_exactly_one_winner(){for _ in 0..64{let j=Arc::new(Job::new(1).unwrap());assert!(j.begin_download()&&j.report(1)&&j.verify());let b=Arc::new(Barrier::new(2));let t={let j=j.clone();let b=b.clone();thread::spawn(move||{b.wait();j.cancel()})};b.wait();let handoff=j.claim_handoff();let cancel=t.join().unwrap();assert_ne!(handoff,cancel);assert_eq!(j.phase(),if handoff{Phase::HandingOff}else{Phase::Cancelled});}}
}
