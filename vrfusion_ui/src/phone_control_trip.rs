//! Local timing of already existing negotiated GET_STAT replies; no extra
//! phone queries, clock offset, one-way latency, transport or profile changes.
use crate::{appkey_scene::Scope,phone_hdr::PhoneKey,text::Text};
use eframe::egui;
use std::{collections::VecDeque,time::{Duration,Instant}};
const SAMPLE_TTL:Duration=Duration::from_secs(3);
const HISTORY_TTL:Duration=Duration::from_secs(10);
const CAPACITY:usize=8;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate) struct Trip{request:Instant,received:Instant}
impl Trip{
    pub(crate) fn new(request:Instant,received:Instant)->Option<Self>{
        let elapsed=received.checked_duration_since(request)?;
        (elapsed<=Duration::from_millis(350)).then_some(Self{request,received})
    }
    pub(crate) fn current_after(self,now:Instant,floor:Instant)->Option<Self>{
        (self.request>=floor&&now>=self.received&&now.checked_duration_since(self.request).is_some_and(|age|age<SAMPLE_TTL)).then_some(self)
    }
    fn us(self)->u64{self.received.duration_since(self.request).as_micros() as u64}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]struct Summary{count:usize,latest:u64,min:u64,median:u64,max:u64}
#[derive(Default)]struct Window{armed:Option<Instant>,samples:VecDeque<Trip>}
impl Window{
    fn start(&mut self,now:Instant){self.armed=Some(now);self.samples.clear();}
    fn observe(&mut self,now:Instant,sample:Option<Trip>){
        let Some(armed)=self.armed else{return;};
        if now<armed{*self=Self::default();return;}
        let Some(trip)=sample.and_then(|s|s.current_after(now,armed)) else{self.samples.clear();return;};
        if let Some(last)=self.samples.back(){
            if trip.request<last.request||trip.received<last.received||(trip.request==last.request&&trip!=*last){self.samples.clear();self.armed=Some(now);return;}
        }
        while self.samples.front().is_some_and(|x|now.checked_duration_since(x.request).is_none_or(|age|age>=HISTORY_TTL)){self.samples.pop_front();}
        if self.samples.back()!=Some(&trip){if self.samples.len()==CAPACITY{self.samples.pop_front();}self.samples.push_back(trip);}
    }
    fn summary(&self)->Option<Summary>{let latest=self.samples.back()?.us();let mut values=[0;CAPACITY];let n=self.samples.len();for(i,s)in self.samples.iter().enumerate(){values[i]=s.us();}values[..n].sort_unstable();Some(Summary{count:n,latest,min:values[0],median:values[(n-1)/2],max:values[n-1]})}
}
#[derive(Default)]pub(super) struct Panel{scope:Option<Scope>,key:Option<PhoneKey>,window:Window}
impl Panel{
    pub(super) fn clear(&mut self){*self=Self::default();}
    fn reconcile(&mut self,scope:Option<&Scope>,key:Option<&PhoneKey>){
        if !scope.is_some_and(|s|s.active())||key.is_none()||self.scope.as_ref().is_some_and(|old|!scope.is_some_and(|s|old.matches(s)))||self.key.as_ref().is_some_and(|old|Some(old)!=key){self.clear();}
    }
    pub(super) fn draw(&mut self,ui:&mut egui::Ui,en:bool,scope:Option<&Scope>,key:Option<&PhoneKey>,trip:Option<Trip>,now:Instant){
        self.reconcile(scope,key);let enabled=scope.is_some_and(|s|s.active())&&key.is_some();
        let label=if self.window.armed.is_some(){Text::PhoneTripOff}else{Text::PhoneTripRead};
        if ui.add_enabled(enabled,egui::Button::new(label.get(en))).clicked(){
            if self.window.armed.is_some(){self.clear();}else if let(Some(s),Some(k))=(scope,key){self.scope=Some(s.clone());self.key=Some(k.clone());self.window.start(now);}
        }
        if self.window.armed.is_some(){
            self.window.observe(now,trip);
            let route=match key{Some(PhoneKey::Wifi{..})=>Text::PhoneTripLan,Some(PhoneKey::Usb{..}|PhoneKey::UsbLan{..})=>Text::PhoneTripAdb,None=>Text::PhoneTripUnknown};
            if let Some(s)=self.window.summary(){ui.label(format!("{} · {}: {:.2} ms · n={}",route.get(en),Text::PhoneTripLast.get(en),s.latest as f64/1000.,s.count));
                if s.count>=3{ui.monospace(format!("min {:.2} · P50 {:.2} · max {:.2} ms",s.min as f64/1000.,s.median as f64/1000.,s.max as f64/1000.));}}
            else{ui.weak(Text::PhoneTripUnknown.get(en));}
        }
        ui.small(Text::PhoneTripLimits.get(en));
    }
}
#[cfg(test)]mod tests{
    use super::*;use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
    fn trip(at:Instant,ms:u64)->Trip{Trip::new(at,at+Duration::from_millis(ms)).unwrap()}
    #[test]fn no_old_repeated_stale_or_failed_evidence(){let t=Instant::now();let mut w=Window::default();w.start(t+Duration::from_millis(1));w.observe(t+Duration::from_millis(5),Some(trip(t,1)));assert!(w.summary().is_none());
        let a=trip(t+Duration::from_millis(2),4);let b=trip(t+Duration::from_millis(10),8);let c=trip(t+Duration::from_millis(20),2);
        for q in [a,a,b,c,c]{w.observe(t+Duration::from_millis(30),Some(q));}assert_eq!(w.summary(),Some(Summary{count:3,latest:2000,min:2000,median:4000,max:8000}));
        w.observe(t+Duration::from_secs(4),Some(c));assert!(w.summary().is_none());w.observe(t+Duration::from_secs(5),None);assert!(w.summary().is_none());
        assert!(Trip::new(t,t+Duration::from_millis(351)).is_none());assert!(Trip::new(t+Duration::from_millis(1),t).is_none());}
    #[test]fn exact_owner_scope_and_bounded_history(){let t=Instant::now();let mut p=Panel::default();let s=Scope{owner:Arc::new(AtomicBool::new(false)),revision:1};let k=PhoneKey::Usb{serial:"synthetic".into()};p.scope=Some(s.clone());p.key=Some(k.clone());p.window.start(t);
        for i in 1..=12_u64{let at=t+Duration::from_millis(i*100);p.window.observe(at+Duration::from_millis(i),Some(trip(at,i)));}assert_eq!(p.window.summary().unwrap().count,8);
        let newer=Scope{owner:s.owner.clone(),revision:2};p.reconcile(Some(&newer),Some(&k));assert!(p.window.armed.is_none());p.scope=Some(s.clone());p.key=Some(k.clone());p.window.start(t);s.owner.store(true,Ordering::Release);p.reconcile(Some(&s),Some(&k));assert!(p.scope.is_none());}
}
