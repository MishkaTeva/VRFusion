//! One-time, local companion selection. Never persisted; no auto-selection.
use std::time::{Duration,Instant};
const TTL:Duration=Duration::from_secs(60);
fn serial_ok(s:&str)->bool{let b=s.as_bytes();(1..=128).contains(&b.len())&&b[0].is_ascii_alphanumeric()&&b.iter().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'.'|b'_'|b':'|b'-'))}
fn nonce_ok(s:&str)->bool{s.len()==32&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))&&s.bytes().any(|b|b!=b'0')}
pub(crate) struct Request{pub serial:String,pub challenge:String,primary:String,slot:u8,issued:Instant}
impl Request{
    pub(crate) fn new(primary:&str,serial:&str,slot:u8,challenge:String,now:Instant)->Option<Self>{
        if !serial_ok(primary)||!serial_ok(serial)||primary.eq_ignore_ascii_case(serial)||slot>3||!nonce_ok(&challenge){return None;}
        Some(Self{serial:serial.to_owned(),challenge,primary:primary.to_owned(),slot,issued:now})
    }
    pub(crate) fn current(&self,primary:Option<&str>,slot:Option<u8>,now:Instant)->bool{
        primary==Some(self.primary.as_str())&&slot==Some(self.slot)&&now.checked_duration_since(self.issued).is_some_and(|age|age<TTL)
    }
}
#[derive(Default)] pub(crate) struct Draft{pub serial:String,prepared:Option<Request>}
impl Draft{
    pub fn clear(&mut self){self.prepared=None;}
    pub fn reconcile(&mut self,eligible:bool){if !eligible{self.clear();}}
    pub fn eligible(&self,primary:Option<&str>,slot:i32)->bool{primary.is_some_and(|p|serial_ok(p)&&serial_ok(&self.serial)&&!p.eq_ignore_ascii_case(&self.serial))&&(0..=3).contains(&slot)}
    pub fn prepare(&mut self,primary:Option<&str>,slot:i32,now:Instant,nonce:Option<String>){self.prepared=None;if self.eligible(primary,slot){self.prepared=nonce.and_then(|n|Request::new(primary.unwrap(),&self.serial,slot as u8,n,now));}}
    pub fn ready(&mut self,primary:Option<&str>,slot:i32,now:Instant)->Option<&str>{
        if !self.prepared.as_ref().is_some_and(|r|r.serial==self.serial&&(0..=3).contains(&slot)&&r.current(primary,Some(slot as u8),now)){self.clear();}
        self.prepared.as_ref().map(|r|r.challenge.as_str())
    }
    pub fn take(&mut self,primary:Option<&str>,slot:i32,now:Instant)->Option<Request>{self.ready(primary,slot,now)?;self.prepared.take()}
}
#[cfg(test)]mod tests{use super::*;#[test]fn one_shot_exact_role_and_expiry(){let t=Instant::now();let c="0123456789abcdef0123456789abcdef".to_string();let mut d=Draft{serial:"second".into(),..Default::default()};
    d.prepare(Some("primary"),2,t,Some(c.clone()));assert_eq!(d.ready(Some("primary"),2,t),Some(c.as_str()));assert!(d.take(Some("primary"),2,t).is_some());assert!(d.take(Some("primary"),2,t).is_none());
    d.prepare(Some("primary"),2,t,Some(c.clone()));assert!(d.ready(Some("other"),2,t).is_none());d.prepare(Some("primary"),2,t,Some(c.clone()));assert!(d.ready(Some("primary"),1,t).is_none());d.prepare(Some("primary"),2,t,Some(c));assert!(d.ready(Some("primary"),2,t+TTL).is_none());
    d.prepare(Some("primary"),2,t,Some("0123456789abcdef0123456789abcdef".into()));d.reconcile(false);d.reconcile(true);assert!(d.ready(Some("primary"),2,t).is_none());
    d.prepare(Some("primary"),2,t,Some("0123456789abcdef0123456789abcdef".into()));d.reconcile(true);assert!(d.take(Some("primary"),2,t).is_some());
    assert!(!d.eligible(Some("SECOND"),2));d.serial="-bad".into();assert!(!d.eligible(Some("primary"),2));}}
