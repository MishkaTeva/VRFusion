//! A separate HMD-relative, view-only panel; no input method or action dispatch.
use super::{Canvas,HmdMatrix34,VrOverlayApi,TextureBackend,menu_client::{Client,Config}};
use super::{reading_lock::{Filter,panel_matrix},reading_pose::Source,companion_client::{self,Pointer}};
const W:usize=480;
const H:usize=192;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum PointerHint{Off,Waiting,Release,Ready,Offline}
impl PointerHint{
    fn text(self)->&'static str{match self{Self::Off=>"",Self::Waiting=>"PHONE POINTER: WAIT FOR LINK",Self::Release=>"PHONE POINTER: RELEASE TOUCH",Self::Ready=>"PHONE POINTER: READY",Self::Offline=>"PHONE POINTER: OFFLINE"}}
    fn observe(status:Option<&str>,neutral:bool)->Self{match status{None=>Self::Off,Some("retired")=>Self::Offline,Some("ready") if neutral=>Self::Ready,Some("ready")=>Self::Release,_=>Self::Waiting}}
}
fn render(reading:Option<bool>,pointer:Option<Pointer>,hint:PointerHint)->Canvas{
    let mut c=Canvas::new(W,H);
    c.clear(0,0,0,0);
    c.fill_rect(4,4,472,184,15,23,36,246);
    c.fill_rect(4,4,472,4,72,187,255,255);
    c.draw_text(24,22,"VRFUSION",4,156,217,255,255);
    c.draw_text(24,57,match reading{None=>"SESSION MENU",Some(true)=>"READING MENU",Some(false)=>"READ LOCK OFF"},3,245,249,255,255);
    c.fill_rect(24,84,432,2,70,91,117,255);
    c.draw_text(24,97,"VIEW ONLY - GAME INPUT PAUSED",2,245,249,255,255);
    c.draw_text(24,126,"RELEASE BOTH BUTTONS",2,160,185,208,255);
    c.draw_text(24,151,"HOLD BACK + START TO CLOSE",2,160,185,208,255);
    if hint!=PointerHint::Off{c.draw_text(24,170,hint.text(),2,255,219,92,255);}
    if let Some(p)=pointer{
        let x=12+(p.x as usize*(W-25)/65535) as isize;let y=12+(p.y as usize*(H-25)/65535) as isize;
        c.stroke_circle(x,y,8,2,255,219,92,255);c.fill_rect(x-2,y-2,5,5,255,219,92,255);
    }
    c
}
struct Reading{source:Source,filter:Filter,dirty:bool,window:bool}
impl Reading{
    fn update(&mut self,vr:&VrOverlayApi,h:u64,client:&Client,epoch:u64)->bool{
        self.window=true;
        let correction=if self.filter.retired(){None}else{let (sample,now)=self.source.sample();self.filter.update(sample,now)};
        // Never submit a sampled correction once the visible lease has gone.
        if client.visible_window()!=Some(epoch){return true;}
        if correction.is_some()||self.dirty{
            let transform=HmdMatrix34{m:panel_matrix(correction)};
            if unsafe{(vr.fn_set_transform_rel)(h,0,&transform)}!=0{return false;}
            self.dirty=correction.is_some();
        }
        true
    }
    fn window_closed(&mut self,vr:&VrOverlayApi,h:u64)->bool{
        if self.dirty{
            let exact=HmdMatrix34{m:panel_matrix(None)};
            if unsafe{(vr.fn_set_transform_rel)(h,0,&exact)}!=0{return false;}
            self.dirty=false;
        }
        if self.window{self.filter.reset_window();self.window=false;}
        true
    }
}
pub struct Panel{handle:u64,generation:u64,client:Client,shown:bool,reading:Option<Reading>,reading_retired_display:bool,companion:Option<companion_client::Client>,pointer_window:companion_client::Window,last_pointer:Option<Pointer>,last_hint:PointerHint,visible_epoch:Option<u64>}
impl Panel {
    pub fn start(vr:&VrOverlayApi,c:Config,token:Option<[u8;16]>)->Option<Self>{
        if c.companion_port.is_some()!=token.is_some(){return None;}
        let reading=if c.reading{Some(Reading{source:Source::load(vr)?,filter:Filter::default(),dirty:false,window:false})}else{None};
        let h=vr.create_overlay("vrfusion.c5.view_menu","VRFusion session menu (view only)")?;
        let transform=HmdMatrix34{m:panel_matrix(None)};
        let hint=if c.companion_port.is_some(){PointerHint::Waiting}else{PointerHint::Off};
        let pixels=render(c.reading.then_some(true),None,hint);let generation=vr.generation();
        let configured=vr.hide(h)==0&&unsafe{(vr.fn_set_width)(h,0.68)==0&&(vr.fn_set_transform_rel)(h,0,&transform)==0}&&
            vr.set_alpha(h,1.0)==0&&vr.upload(h,&pixels.buf,W as u32,H as u32)==0&&vr.generation()==generation;
        if !configured{vr.set_alpha(h,0.);vr.hide(h);vr.clear(h);vr.destroy_overlay(h);return None;}
        // Only a successfully configured hidden panel may acquire the driver lease.
        let companion=c.companion_port.zip(token).map(|(port,token)|companion_client::Client::start(port,token));
        Some(Self{handle:h,generation,client:Client::start(c),shown:false,reading,reading_retired_display:false,companion,pointer_window:companion_client::Window::default(),last_pointer:None,last_hint:hint,visible_epoch:None})
    }
    pub fn status(&self)->&'static str{if !self.client.healthy(){"retired"}else if self.client.armed(){"armed"}else{"pending"}}
    pub fn reading_status(&self)->&'static str{match &self.reading{None=>"off",Some(r) if r.filter.retired()=>"retired",Some(_)=>"ready"}}
    pub fn companion_status(&self)->&'static str{self.companion.as_ref().map_or("off",companion_client::Client::status)}
    fn sync_window(&mut self,vr:&VrOverlayApi,epoch:Option<u64>)->bool{
        if self.visible_epoch==epoch{return true;}
        self.visible_epoch=epoch;self.pointer_window.close();
        // A hidden lease can have ended and restarted while rendering was
        // blocked. Hide the former texture and restore exact pose first.
        if self.shown{if vr.hide(self.handle)!=0{return false;}self.shown=false;}
        if let Some(r)=&mut self.reading{if !r.window_closed(vr,self.handle){return false;}}
        true
    }
    fn finish_frame(&mut self,vr:&VrOverlayApi,epoch:Option<u64>)->bool{
        if self.client.visible_window()!=epoch&&!self.sync_window(vr,None){return false;}
        if !self.client.healthy()||self.generation!=vr.generation(){return false;}
        if !self.client.rendered(){
            // The heartbeat may expire between the window check and renewal.
            // Retire companion presentation and hide the panel before returning.
            self.sync_window(vr,None);
            return false;
        }
        true
    }
    pub fn tick(&mut self,vr:&VrOverlayApi)->bool{
        if !self.client.healthy()||self.generation!=vr.generation(){return false;}
        let epoch=self.client.visible_window();
        if !self.sync_window(vr,epoch){return false;}
        if let Some(id)=epoch{if let Some(r)=&mut self.reading{if !r.update(vr,self.handle,&self.client,id){return false;}}}
        if self.client.visible_window()!=epoch{return self.finish_frame(vr,epoch);}
        // The real request must start within this visible C5 window, and
        // verified neutral must precede any active pointer in that window.
        // No OS/game input path. Closing or loss retires presentation state.
        let pointer=self.companion.as_ref().and_then(|c|c.window_pointer(&mut self.pointer_window,epoch));
        let retired=self.reading.as_ref().is_some_and(|r|r.filter.retired());
        let hint=PointerHint::observe(self.companion.as_ref().map(companion_client::Client::status),self.pointer_window.neutral_ready());
        if (retired&&!self.reading_retired_display)||pointer!=self.last_pointer||hint!=self.last_hint{
            let pixels=render(self.reading.as_ref().map(|_|!retired),pointer,hint);
            if vr.upload(self.handle,&pixels.buf,W as u32,H as u32)!=0||vr.generation()!=self.generation{return false;}
            self.reading_retired_display=retired;self.last_pointer=pointer;self.last_hint=hint;
        }
        // Upload can block; never show that texture under a different lease.
        if self.client.visible_window()!=epoch{return self.finish_frame(vr,epoch);}
        if epoch.is_some()&&!self.shown{
            if vr.show(self.handle)!=0{return false;}
            self.shown=true;
        }
        self.finish_frame(vr,epoch)
    }
    pub fn close(mut self,vr:&VrOverlayApi)->bool{
        self.client.cancel();if let Some(c)=&self.companion{c.cancel();}
        // Hide/clear/destroy before joining the bounded pipe thread.
        let alpha=vr.set_alpha(self.handle,0.);let hide=vr.hide(self.handle);let clear=vr.clear(self.handle);
        let destroyed=unsafe{(vr.fn_destroy)(self.handle)};
        self.client.stop();alpha==0||hide==0||clear==0||destroyed==0
    }
}
#[cfg(test)] mod tests{use super::*;#[test]fn panel_dimensions_and_pixels(){let c=render(None,None,PointerHint::Off);assert_eq!((c.w,c.h,c.buf.len()),(W,H,W*H*4));assert_eq!(&c.buf[..4],&[0,0,0,0]);assert!(c.buf.chunks_exact(4).any(|p|p==[245,249,255,255]));assert!(c.buf.chunks_exact(4).any(|p|p==[72,187,255,255]));}
#[test]fn pointer_hint_reports_release_not_false_ready(){
    assert_eq!(PointerHint::observe(None,false),PointerHint::Off);assert_eq!(PointerHint::observe(Some("pending"),true),PointerHint::Waiting);
    assert_eq!(PointerHint::observe(Some("ready"),false),PointerHint::Release);assert_eq!(PointerHint::observe(Some("ready"),true),PointerHint::Ready);assert_eq!(PointerHint::observe(Some("retired"),true),PointerHint::Offline);
    let release=render(None,None,PointerHint::Release);let ready=render(None,None,PointerHint::Ready);let off=render(None,None,PointerHint::Off);
    let offset=W*4*170;assert_ne!(&release.buf[offset..],&ready.buf[offset..]);assert_ne!(&release.buf[offset..],&off.buf[offset..]);assert_eq!(&release.buf[..offset],&ready.buf[..offset]);
}}
