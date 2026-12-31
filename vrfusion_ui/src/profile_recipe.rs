//! Explicit portable optics recipe: no installation ID, profile name, network
//! target, file, orientation or automatic application. Only bounded geometry.
use crate::{AppState,profile_session::ProfilePermit,profile_store::Optics};
use std::time::{Duration,Instant};
pub(super) const MAX_BYTES:usize=96;
const PREFIX:&str="VRFUSION-OPTICS-1:";
const LOCAL_PREFIX:&str="VRFUSION-DISPLAY-1:";
const LEASE:Duration=Duration::from_secs(30);
pub(super) fn values(v:Optics)->[i16;7]{[v.ipd_mm_x10,v.neck_cm_x10,v.scale_x100,v.y,v.divider,v.ipd_shift,v.hud_x100]}
pub(super) fn encode(v:Optics)->Option<String>{
    let [a,b,c,d,e,f,g]=values(v.checked().ok()?);
    Some(format!("{PREFIX}{a},{b},{c},{d},{e},{f},{g}"))
}
pub(super) fn parse(text:&str,base:Optics)->Option<Optics>{
    if text.len()>MAX_BYTES{return None;}
    fn fields<const N:usize>(text:&str)->Option<[i16;N]>{
        let mut parts=text.split(',');let mut fields=[0i16;N];
        for value in &mut fields{let token=parts.next()?;let n=token.parse::<i16>().ok()?;if n.to_string()!=token{return None;}*value=n;}
        if parts.next().is_some(){return None;}Some(fields)
    }
    if let Some(local)=text.strip_prefix(LOCAL_PREFIX){
        let [scale_x100,y,divider,hud_x100]=fields(local)?;
        return Optics{scale_x100,y,divider,hud_x100,..base}.checked().ok();
    }
    let [ipd_mm_x10,neck_cm_x10,scale_x100,y,divider,ipd_shift,hud_x100]=fields(text.strip_prefix(PREFIX)?)?;
    Optics{ipd_mm_x10,neck_cm_x10,scale_x100,y,divider,ipd_shift,hud_x100,flip:base.flip,roll:base.roll}.checked().ok()
}
#[derive(Clone)]struct Scope{permit:ProfilePermit,opened:Instant,expires:Instant}
impl Scope{fn matches(&self,active:&ProfilePermit,now:Instant)->bool{
    now>=self.opened&&now<self.expires&&active.valid_now()&&Instant::now()<self.expires&&self.permit.selection()==active.selection()
        &&self.permit.send_permit().same_epoch(&active.send_permit())
}}
#[derive(Clone,Copy)]pub(super) struct Preview{pub before:Optics,pub after:Optics,pub phone_only:bool}
pub(super) struct Confirmed{scope:Scope,pub values:Preview}
impl Confirmed{pub(super) fn matches(&self,active:&ProfilePermit,base:Optics,now:Instant)->bool{
    self.scope.matches(active,now)&&self.values.before==base
}}
// Exact draft snapshot, not the rounded portable format. Undo restores bits,
 // including fields omitted by a phone recipe, only while the whole draft matches.
#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) struct Draft {
    floats:[u32;4], ints:[i32;3], flip:bool, roll:bool,
}
impl Draft {
    pub(super) fn capture(s:&AppState)->Self {
        Self{floats:[s.ipd_mm.to_bits(),s.neck_offset_cm.to_bits(),s.lens_scale.to_bits(),s.hud_scale.to_bits()],
            ints:[s.offset_y,s.divider_px,s.ipd_shift],flip:s.flip_180,roll:s.roll_inv}
    }
    pub(super) fn restore(self,s:&mut AppState) {
        [s.ipd_mm,s.neck_offset_cm,s.lens_scale,s.hud_scale]=self.floats.map(f32::from_bits);
        [s.offset_y,s.divider_px,s.ipd_shift]=self.ints;
        s.flip_180=self.flip;s.roll_inv=self.roll;
    }
}
const UNDO_LEASE:Duration=Duration::from_secs(60);
struct Undo{scope:Scope,before:Draft,after:Draft,revision:u64}
#[derive(Default)]pub(super) struct Panel{
    scope:Option<Scope>,undo:Option<Undo>,pub(super) text:String,pub(super) preview:Option<Preview>,pub(super) invalid:bool,pub(super) purge:bool,
}
impl Panel{
    pub(super) fn is_open(&self)->bool{self.scope.is_some()}
    pub(super) fn clear(&mut self){self.scope=None;self.undo=None;self.text.clear();self.preview=None;self.invalid=false;self.purge=true;}
    pub(super) fn open(&mut self,active:&ProfilePermit,now:Instant)->bool{
        self.clear();let Some(expires)=now.checked_add(LEASE)else{return false;};if !active.valid_now(){return false;}
        self.scope=Some(Scope{permit:active.clone(),opened:now,expires});true
    }
    pub(super) fn reconcile(&mut self,active:Option<&ProfilePermit>,base:Optics,now:Instant){
        if self.scope.as_ref().is_some_and(|s|!active.is_some_and(|p|s.matches(p,now))){self.clear();return;}
        if self.preview.is_some_and(|p|p.before!=base){self.preview=None;}
    }
    pub(super) fn retire_undo(&mut self){self.undo=None;}
    pub(super) fn remember_undo(&mut self,active:&ProfilePermit,before:Draft,after:Draft,revision:u64,now:Instant){
        self.undo=None;
        if before==after||!active.valid_now(){return;}
        if let Some(expires)=now.checked_add(UNDO_LEASE){
            self.undo=Some(Undo{scope:Scope{permit:active.clone(),opened:now,expires},before,after,revision});
        }
    }
    pub(super) fn undo_available(&mut self,active:Option<&ProfilePermit>,base:Draft,revision:u64,now:Instant)->bool{
        if !self.undo.as_ref().is_some_and(|u|active.is_some_and(|p|u.scope.matches(p,now))
            &&u.after==base&&u.revision==revision){self.undo=None;}
        self.undo.is_some()
    }
    pub(super) fn take_undo(&mut self,active:&ProfilePermit,base:Draft,revision:u64,now:Instant)->Option<Draft>{
        self.undo_available(Some(active),base,revision,now).then(||self.undo.take().map(|u|u.before)).flatten()
    }
    pub(super) fn edited(&mut self){self.preview=None;self.invalid=false;}
    pub(super) fn reject_input(&mut self){self.text.clear();self.preview=None;self.invalid=true;self.purge=true;}
    pub(super) fn prepare(&mut self,active:&ProfilePermit,base:Optics,now:Instant){
        self.preview=None;
        if !self.scope.as_ref().is_some_and(|s|s.matches(active,now)){self.clear();return;}
        self.preview=parse(&self.text,base).filter(|_|base.checked().is_ok()).map(|after|Preview{before:base,after,phone_only:self.text.starts_with(LOCAL_PREFIX)});
        self.invalid=self.preview.is_none();self.text.clear();self.purge=true;
    }
    pub(super) fn confirm(&mut self,active:&ProfilePermit,base:Optics,now:Instant)->Option<Confirmed>{
        let result=self.scope.take().zip(self.preview.take()).map(|(scope,values)|Confirmed{scope,values});
        self.clear();result.filter(|c|c.matches(active,base,now))
    }
}
#[cfg(test)]mod tests{
    use super::*;use crate::{profile_store::Pair,profile_session::ProfileSession};
    fn base()->Optics{Optics{ipd_mm_x10:640,neck_cm_x10:88,scale_x100:105,y:-20,divider:8,ipd_shift:12,hud_x100:110,flip:true,roll:false}}
    #[test]fn exact_bounded_recipe_excludes_identity_and_orientation(){
        let v=base();let raw=encode(v).unwrap();assert_eq!(raw,"VRFUSION-OPTICS-1:640,88,105,-20,8,12,110");
        let mut dest=v;dest.flip=false;dest.roll=true;assert!(parse(&raw,dest)==Some(dest));
        for bad in ["VRFUSION-OPTICS-1:0640,88,105,-20,8,12,110","VRFUSION-OPTICS-1:640,88,105,-0,8,12,110","VRFUSION-OPTICS-1:801,88,105,-20,8,12,110","VRFUSION-OPTICS-1:640,88,105,-20,8,12,161","VRFUSION-OPTICS-1:640,88,105,-20,8,12,110,1","VRFUSION-OPTICS-1:640,88,105,-20,8,12,110\n","VRFUSION-OPTICS-2:640,88,105,-20,8,12,110"," VRFUSION-OPTICS-1:640,88,105,-20,8,12,110","VRFUSION-OPTICS-1:640,88,105,-20,8,12,１１０"]{assert!(parse(bad,dest).is_none(),"{bad}");}
        assert!(parse(&"x".repeat(97),dest).is_none());
    }
    #[test]fn local_display_recipe_retains_non_phone_fields(){
        let base=base();
        let raw="VRFUSION-DISPLAY-1:120,25,4,125";
        let result=parse(raw,base).unwrap();
        assert!(result==Optics{scale_x100:120,y:25,divider:4,hud_x100:125,..base});
        for bad in ["VRFUSION-DISPLAY-1:120,25,4,125,1","VRFUSION-DISPLAY-1:120,25,4","VRFUSION-DISPLAY-1:120,025,4,125","VRFUSION-DISPLAY-1:120,-0,4,125","VRFUSION-DISPLAY-1:151,25,4,125","VRFUSION-DISPLAY-1:120,401,4,125","VRFUSION-DISPLAY-1:120,25,201,125","VRFUSION-DISPLAY-1:120,25,4,161","VRFUSION-DISPLAY-1:120,25,4,125\n"]{
            assert!(parse(bad,base).is_none(),"{bad}");
        }
        let now=Instant::now();let pair=Pair::new("01234567-89ab-4cde-8f01-23456789abcd","headset").unwrap();
        let mut session=ProfileSession::default();
        session.observe(Some((1,now+Duration::from_secs(60))),Some((pair,now+Duration::from_secs(60))),now);
        let permit=session.profile_permit(now).unwrap();let mut panel=Panel::default();assert!(panel.open(&permit,now));
        panel.text=raw.into();panel.prepare(&permit,base,now);
        let confirmed=panel.confirm(&permit,base,now).unwrap();
        assert!(confirmed.values.phone_only&&confirmed.values.after==result);
    }
    #[test]fn preview_consumed_by_scope_base_or_edit_and_never_renewed(){
        let now=Instant::now();let pair=Pair::new("01234567-89ab-4cde-8f01-23456789abcd","headset").unwrap();let mut session=ProfileSession::default();
        session.observe(Some((1,now+Duration::from_secs(60))),Some((pair.clone(),now+Duration::from_secs(60))),now);
        let permit=session.profile_permit(now).unwrap();let mut panel=Panel::default();let v=base();assert!(panel.open(&permit,now));
        panel.text=encode(v).unwrap();panel.prepare(&permit,v,now);assert!(panel.text.is_empty()&&panel.preview.is_some());
        let mut changed=v;changed.y+=1;panel.reconcile(Some(&permit),changed,now);assert!(panel.preview.is_none());
        panel.text=encode(v).unwrap();panel.prepare(&permit,v,now);panel.edited();assert!(panel.preview.is_none());
        panel.text=encode(v).unwrap();panel.prepare(&permit,v,now);let success=panel.confirm(&permit,v,now).unwrap();assert!(success.matches(&permit,v,now)&&!panel.is_open());assert!(panel.confirm(&permit,v,now).is_none());
        assert!(panel.open(&permit,now));panel.text=encode(v).unwrap();panel.prepare(&permit,v,now);
        assert!(panel.confirm(&permit,v,now+LEASE).is_none());
        assert!(panel.open(&permit,now));panel.text=encode(v).unwrap();panel.prepare(&permit,v,now);session.revoke();
        session.observe(Some((1,now+Duration::from_secs(60))),Some((pair,now+Duration::from_secs(60))),now);let new=session.profile_permit(now).unwrap();
        panel.reconcile(Some(&new),v,now);assert!(!panel.is_open()&&panel.text.is_empty()&&panel.preview.is_none());assert!(!success.matches(&new,v,now));
    }
}
