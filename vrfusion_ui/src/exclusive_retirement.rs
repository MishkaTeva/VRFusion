//! Exact terminal evidence for a one-session exclusive-primary handover.
use crate::stage_telemetry::Session;
use std::time::{Duration,Instant};

const NAMESPACE:&str="VRFUSION_EXCLUSIVE_RETIRE_";
pub(super) fn reserved(line:&str)->bool{line.contains(NAMESPACE)}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Evidence{Verified,Unconfirmed}

#[derive(Default)]
pub(super) struct Receipt{
    requested:bool,nonce:Option<String>,accepted:bool,seen:bool,invalid:bool,eof:bool,
}
impl Receipt{
    pub(super) fn new(requested:bool,nonce:Option<&str>)->Self{
        Self{requested,nonce:nonce.filter(|n|n.len()==32&&n.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))&&n.bytes().any(|b|b!=b'0')).map(str::to_owned),..Self::default()}
    }
    pub(super) fn record(&mut self,stdout:bool,line:&str,terminated:bool,oversized:bool)->bool{
        let private=reserved(line);
        if !self.requested{return private;}
        if stdout&&self.seen&&(!line.trim().is_empty()||oversized){self.invalid=true;}
        if stdout&&terminated&&!oversized&&line=="VRFUSION_START status=accepted"{if self.accepted{self.invalid=true;}self.accepted=true;}
        if stdout&&(line=="VRFUSION_START status=already_running"||line.starts_with("VRFUSION_DIAG_V1 ")){self.invalid=true;}
        if private{
            let exact=self.nonce.as_ref().is_some_and(|n|line==format!("VRFUSION_EXCLUSIVE_RETIRE_V1 {n} OK"));
            if stdout&&terminated&&!oversized&&self.accepted&&!self.seen&&!self.eof&&exact{self.seen=true;}
            else{self.invalid=true;}
        }
        private
    }
    pub(super) fn stdout_eof(&mut self){self.eof=true;}
    pub(super) fn stdout_failed(&mut self){self.invalid=true;}
    pub(super) fn finish(&self,clean_exit:bool)->Option<Evidence>{
        self.requested.then_some(if clean_exit&&self.eof&&self.accepted&&self.seen&&!self.invalid{Evidence::Verified}else{Evidence::Unconfirmed})
    }
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(super) enum HandoffView{#[default] Idle,Pending,Verified,Unconfirmed,ManualAcknowledged}
#[derive(Default)]
pub(super) struct Handoff{
    owner:Option<Session>,view:HandoffView,deadline:Option<Instant>,
}
impl Handoff{
    pub(super) fn begin(&mut self,owner:Session){self.owner=Some(owner);self.view=HandoffView::Pending;self.deadline=None;}
    pub(super) fn start_failed(&mut self){if self.view==HandoffView::Pending{self.owner=None;self.view=HandoffView::Unconfirmed;self.deadline=None;}}
    pub(super) fn stop_observed(&mut self,now:Instant){if self.view==HandoffView::Pending&&self.deadline.is_none(){self.deadline=Some(now+Duration::from_secs(3));}}
    pub(super) fn poll(&mut self,now:Instant){
        if let Some(result)=self.owner.as_ref().and_then(Session::exclusive_retirement){
            self.view=match result{Evidence::Verified=>HandoffView::Verified,Evidence::Unconfirmed=>HandoffView::Unconfirmed};
            self.owner=None;self.deadline=None;
        }else if self.view==HandoffView::Pending&&self.deadline.is_some_and(|d|now>=d){
            self.view=HandoffView::Unconfirmed;self.deadline=None;
        }
    }
    pub(super) fn blocks_start(&self)->bool{matches!(self.view,HandoffView::Pending|HandoffView::Unconfirmed)}
    pub(super) fn view(&self)->HandoffView{self.view}
    pub(super) fn current_view(&self)->HandoffView{
        match self.owner.as_ref().and_then(Session::exclusive_retirement){
            Some(Evidence::Verified)=>HandoffView::Verified,
            Some(Evidence::Unconfirmed)=>HandoffView::Unconfirmed,
            None=>self.view,
        }
    }
    pub(super) fn acknowledge_manual(&mut self,safe_ui:bool)->bool{
        if !safe_ui||self.view!=HandoffView::Unconfirmed{return false;}
        self.owner=None;self.deadline=None;self.view=HandoffView::ManualAcknowledged;true
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    const NONCE:&str="0123456789abcdef0123456789abcdef";
    fn start()->Receipt{let mut r=Receipt::new(true,Some(NONCE));r.record(true,"VRFUSION_START status=accepted",true,false);r}
    #[test]
    fn only_exact_terminal_stdout_and_clean_exit_verify(){
        let marker=format!("VRFUSION_EXCLUSIVE_RETIRE_V1 {NONCE} OK");
        let mut r=start();assert!(r.record(true,&marker,true,false));assert_eq!(r.finish(true),Some(Evidence::Unconfirmed));r.stdout_eof();assert_eq!(r.finish(true),Some(Evidence::Verified));assert_eq!(r.finish(false),Some(Evidence::Unconfirmed));
        for (stdout,complete,oversize) in [(false,true,false),(true,false,false),(true,true,true)]{let mut r=start();r.record(stdout,&marker,complete,oversize);r.stdout_eof();assert_eq!(r.finish(true),Some(Evidence::Unconfirmed));}
        let mut r=start();r.record(true,&marker,true,false);r.record(true,&marker,true,false);r.stdout_eof();assert_eq!(r.finish(true),Some(Evidence::Unconfirmed));
        let mut r=start();r.record(true,&marker,true,false);r.record(true,"late output",true,false);r.stdout_eof();assert_eq!(r.finish(true),Some(Evidence::Unconfirmed));
        let mut r=start();r.record(true,&marker,true,false);r.stdout_failed();r.stdout_eof();assert_eq!(r.finish(true),Some(Evidence::Unconfirmed));
    }
    #[test]
    fn stale_nonce_and_before_acceptance_rejected(){
        let mut r=start();r.record(true,"VRFUSION_EXCLUSIVE_RETIRE_V1 11111111111111111111111111111111 OK",true,false);r.stdout_eof();assert_eq!(r.finish(true),Some(Evidence::Unconfirmed));
        let mut r=Receipt::new(true,Some(NONCE));r.record(true,&format!("VRFUSION_EXCLUSIVE_RETIRE_V1 {NONCE} OK"),true,false);r.stdout_eof();assert_eq!(r.finish(true),Some(Evidence::Unconfirmed));
        let r=Receipt::new(false,Some(NONCE));assert_eq!(r.finish(true),None);
    }
    #[test]
    fn handoff_holds_until_exact_proof_or_explicit_manual_ack(){
        let now=Instant::now();let mut h=Handoff::default();let owner=Session::default();h.begin(owner.clone());assert!(h.blocks_start());h.stop_observed(now);h.poll(now+Duration::from_secs(4));assert_eq!(h.view(),HandoffView::Unconfirmed);assert!(h.blocks_start());assert!(!h.acknowledge_manual(false));assert!(h.acknowledge_manual(true));assert!(!h.blocks_start());
        owner.finish_with_retirement(crate::stage_telemetry::OwnedExit::Clean,None,Some(Evidence::Verified));h.poll(now+Duration::from_secs(5));assert_eq!(h.view(),HandoffView::ManualAcknowledged);
        let newer=Session::default();h.begin(newer.clone());h.poll(now);assert!(h.blocks_start());newer.finish_with_retirement(crate::stage_telemetry::OwnedExit::Clean,None,Some(Evidence::Verified));h.poll(now);assert_eq!(h.view(),HandoffView::Verified);assert!(!h.blocks_start());
    }
}
