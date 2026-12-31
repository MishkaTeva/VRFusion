//! Explicit local 15-second measured elbow experiment, exact selected sensor
//! route and one-use command token. Never saved or automatically rearmed.
use crate::{kinect_select::{self,Snapshot},stage_telemetry,text::Text};
use eframe::egui;
use std::{sync::{Arc,Mutex,mpsc::{self,Receiver,TryRecvError}},time::{Instant,Duration}};
// The driver expires 15 seconds after acceptance; command arrival may be up to 900ms after click.
const PREVIEW:Duration=Duration::from_millis(15900);
#[derive(Clone,Debug,PartialEq,Eq)]struct Key{epoch:String,slot:u8}
#[derive(Clone)]struct Token{key:Key,nonce:String,clicked:Instant}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum Feedback{Accepted,Cancelled,Stale,Busy,Refused,Replay,Unknown}
fn key(snapshot:Option<&Snapshot>,now:Instant)->Option<Key>{let(e,slot,_)=snapshot?.active_route(now)?;Some(Key{epoch:e.into(),slot})}
fn ack(raw:&str,t:&Token)->Option<Feedback>{
    if raw.len()>=128{return None;}
    let mut f=raw.strip_prefix("ELBOW_PREVIEW_V1:")?.split(',');if f.next()!=Some(t.nonce.as_str())||f.next()!=Some(t.key.epoch.as_str()){return None;}
    let r=match f.next()?{"ACCEPTED"=>Feedback::Accepted,"CANCELLED"=>Feedback::Cancelled,"STALE"=>Feedback::Stale,"BUSY"=>Feedback::Busy,"REFUSED"=>Feedback::Refused,"REPLAY"=>Feedback::Replay,_=>return None};
    f.next().is_none().then_some(r)
}
#[derive(Default)]pub(super) struct Panel{token:Option<Token>,pending:Option<(bool,Receiver<Option<Feedback>>)>,gate:Option<Arc<Mutex<bool>>>,feedback:Option<Feedback>}
impl Panel{
    pub(super) fn clear(&mut self){if let Some(g)=self.gate.take(){if let Ok(mut live)=g.lock(){*live=false;}}self.token=None;self.pending=None;self.feedback=None;}
    pub(super) fn tick(&mut self,snapshot:Option<&Snapshot>,now:Instant){
        if self.token.as_ref().is_some_and(|t|key(snapshot,now).as_ref()!=Some(&t.key)||now.checked_duration_since(t.clicked).is_none_or(|age|age>=PREVIEW)){self.clear();return;}
        if let Some((cancel,rx))=&self.pending{let cancel=*cancel;match rx.try_recv(){
            Ok(r)=>{self.pending=None;self.gate=None;
                let expected=if cancel{matches!(r,Some(Feedback::Cancelled|Feedback::Stale))}else{matches!(r,Some(Feedback::Accepted|Feedback::Stale|Feedback::Busy|Feedback::Refused))};
                self.feedback=Some(if expected{r.unwrap_or(Feedback::Unknown)}else{Feedback::Unknown});
                // Lost or replayed ack may have entered the driver; retain token for exact cancel/deadline.
                if matches!(r,Some(Feedback::Stale))||(cancel&&r==Some(Feedback::Cancelled))||(!cancel&&matches!(r,Some(Feedback::Busy|Feedback::Refused))){self.token=None;}},
            Err(TryRecvError::Disconnected)=>{self.pending=None;self.gate=None;self.feedback=Some(Feedback::Unknown);},Err(TryRecvError::Empty)=>{}}
        }
    }
    fn send(&mut self,t:Token,cancel:bool,expiry:Instant){
        if self.pending.is_some(){return;}
        let cmd=if cancel{format!("CANCEL_ELBOW_PREVIEW {} {} {}",t.nonce,t.key.epoch,t.key.slot)}else{
            let Some(d)=stage_telemetry::ticks().checked_add(900)else{return;};format!("PREVIEW_ELBOW_FILTER {} {} {} {}",t.nonce,t.key.epoch,t.key.slot,d)
        };
        let gate=Arc::new(Mutex::new(true));let g=gate.clone();let(c,rx)=mpsc::channel();let token=t.clone();
        if std::thread::Builder::new().name("vrfusion-elbow-preview".into()).spawn(move||{
            let result=(||{let sock=super::connect_telemetry_udp(super::DRIVER_PORT,Duration::from_millis(250))?;sock.set_nonblocking(true).ok()?;
                {let live=g.lock().ok()?;if !*live||Instant::now()>=expiry{return None;}if sock.send(cmd.as_bytes()).ok()?!=cmd.len(){return None;}}
                sock.set_nonblocking(false).ok()?;let mut buf=[0u8;129];let n=sock.recv(&mut buf).ok()?;if n>=128{return None;}
                ack(std::str::from_utf8(&buf[..n]).ok()?,&token)
            })();let _=c.send(result);
        }).is_ok(){self.token=Some(t);self.pending=Some((cancel,rx));self.gate=Some(gate);self.feedback=None;}
        else{self.feedback=Some(Feedback::Unknown);}
    }
    pub(super) fn draw(&mut self,ui:&mut egui::Ui,en:bool,snapshot:Option<&Snapshot>,now:Instant,eligible:bool){
        self.tick(snapshot,now);let current=key(snapshot,now);
        let available=eligible&&current.is_some()&&self.token.is_none()&&self.pending.is_none();
        if ui.add_enabled(available,egui::Button::new(Text::ElbowPreviewStart.get(en))).clicked(){
            if let(Some(k),Some(nonce),Some((_,_,expires)))=(current.clone(),kinect_select::nonce(),snapshot.and_then(|s|s.active_route(now))){self.send(Token{key:k,nonce,clicked:now},false,expires);}
        }
        if ui.add_enabled(current.is_some()&&self.token.is_some()&&self.pending.is_none(),egui::Button::new(Text::ElbowPreviewCancel.get(en))).clicked(){
            if let(Some(t),Some((_,_,expires)))=(self.token.clone(),snapshot.and_then(|s|s.active_route(now))){self.send(t,true,expires);}
        }
        if self.pending.is_some(){ui.label(Text::ElbowPreviewPending.get(en));}
        else if let Some(f)=self.feedback{ui.label(match f{Feedback::Accepted=>Text::ElbowPreviewAccepted,Feedback::Cancelled=>Text::ElbowPreviewCancelled,Feedback::Busy|Feedback::Refused=>Text::ElbowPreviewRefused,_=>Text::ElbowPreviewUnknown}.get(en));}
        if let Some(t)=&self.token{if let Some(left)=PREVIEW.checked_sub(now.saturating_duration_since(t.clicked)){ui.weak(format!("{}: {:.0} s",Text::ElbowPreviewLimit.get(en),left.as_secs_f64().ceil()));}}
        ui.small(Text::ElbowPreviewHint.get(en));
    }
}
#[cfg(test)]mod tests{
    use super::*;
    fn token()->Token{Token{key:Key{epoch:"0123456789abcdef0123456789abcdef".into(),slot:2},nonce:"abcdef0123456789".into(),clicked:Instant::now()}}
    #[test]fn exact_ack_scope_and_no_replay_as_success(){let t=token();assert_eq!(ack("ELBOW_PREVIEW_V1:abcdef0123456789,0123456789abcdef0123456789abcdef,ACCEPTED",&t),Some(Feedback::Accepted));for s in ["ELBOW_PREVIEW_V1:abcdef0123456780,0123456789abcdef0123456789abcdef,ACCEPTED","ELBOW_PREVIEW_V1:abcdef0123456789,0123456789abcdef0123456789abcdee,ACCEPTED","ELBOW_PREVIEW_V1:abcdef0123456789,0123456789abcdef0123456789abcdef,ACCEPTED,1"]{assert!(ack(s,&t).is_none());}assert_eq!(ack("ELBOW_PREVIEW_V1:abcdef0123456789,0123456789abcdef0123456789abcdef,REPLAY",&t),Some(Feedback::Replay));}
    #[test]fn route_loss_revokes_pending_send(){let t=token();let mut p=Panel::default();let gate=Arc::new(Mutex::new(true));p.token=Some(t);p.gate=Some(gate.clone());p.tick(None,Instant::now());assert!(!*gate.lock().unwrap()&&p.token.is_none());}
}
