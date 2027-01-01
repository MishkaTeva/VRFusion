//! A separate HMD-relative, view-only panel; no input method or action dispatch.
use super::{Canvas,HmdMatrix34,VrOverlayApi,TextureBackend,menu_client::{Client,Config}};
use super::{reading_lock::{Filter,panel_matrix},reading_pose::Source,companion_client::{self,Pointer}};
const W:usize=480;
const H:usize=192;
fn render(reading:Option<bool>,pointer:Option<Pointer>)->Canvas{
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
    if let Some(p)=pointer{
        let x=12+(p.x as usize*(W-25)/65535) as isize;let y=12+(p.y as usize*(H-25)/65535) as isize;
        c.stroke_circle(x,y,8,2,255,219,92,255);c.fill_rect(x-2,y-2,5,5,255,219,92,255);
    }
    c
}
struct Reading{source:Source,filter:Filter,dirty:bool,window:bool}
impl Reading{
    fn update(&mut self,vr:&VrOverlayApi,h:u64,client:&Client)->bool{
        self.window=true;
        let correction=if self.filter.retired(){None}else{let (sample,now)=self.source.sample();self.filter.update(sample,now)};
        // Never submit a sampled correction once the visible lease has gone.
        if !client.visible(){return true;}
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
pub struct Panel{handle:u64,generation:u64,client:Client,shown:bool,reading:Option<Reading>,reading_retired_display:bool,companion:Option<companion_client::Client>,pointer_window:companion_client::Window,last_pointer:Option<Pointer>}
impl Panel {
    pub fn start(vr:&VrOverlayApi,c:Config,token:Option<[u8;16]>)->Option<Self>{
        if c.companion_port.is_some()!=token.is_some(){return None;}
        let reading=if c.reading{Some(Reading{source:Source::load(vr)?,filter:Filter::default(),dirty:false,window:false})}else{None};
        let h=vr.create_overlay("vrfusion.c5.view_menu","VRFusion session menu (view only)")?;
        let transform=HmdMatrix34{m:panel_matrix(None)};
        let pixels=render(c.reading.then_some(true),None);let generation=vr.generation();
        let configured=vr.hide(h)==0&&unsafe{(vr.fn_set_width)(h,0.68)==0&&(vr.fn_set_transform_rel)(h,0,&transform)==0}&&
            vr.set_alpha(h,1.0)==0&&vr.upload(h,&pixels.buf,W as u32,H as u32)==0&&vr.generation()==generation;
        if !configured{vr.set_alpha(h,0.);vr.hide(h);vr.clear(h);vr.destroy_overlay(h);return None;}
        // Only a successfully configured hidden panel may acquire the driver lease.
        let companion=c.companion_port.zip(token).map(|(port,token)|companion_client::Client::start(port,token));
        Some(Self{handle:h,generation,client:Client::start(c),shown:false,reading,reading_retired_display:false,companion,pointer_window:companion_client::Window::default(),last_pointer:None})
    }
    pub fn status(&self)->&'static str{if !self.client.healthy(){"retired"}else if self.client.armed(){"armed"}else{"pending"}}
    pub fn reading_status(&self)->&'static str{match &self.reading{None=>"off",Some(r) if r.filter.retired()=>"retired",Some(_)=>"ready"}}
    pub fn companion_status(&self)->&'static str{self.companion.as_ref().map_or("off",companion_client::Client::status)}
    pub fn tick(&mut self,vr:&VrOverlayApi)->bool{
        if !self.client.healthy()||self.generation!=vr.generation(){return false;}
        if self.client.visible(){if let Some(r)=&mut self.reading{if !r.update(vr,self.handle,&self.client){return false;}}}
        let visible=self.client.visible();
        // The real request must start within this visible C5 window, and
        // verified neutral must precede any active pointer in that window.
        // No OS/game input path. Closing or loss retires presentation state.
        let pointer=self.companion.as_ref().and_then(|c|c.window_pointer(&mut self.pointer_window,visible));
        let retired=self.reading.as_ref().is_some_and(|r|r.filter.retired());
        if (retired&&!self.reading_retired_display)||pointer!=self.last_pointer{
            let pixels=render(self.reading.as_ref().map(|_|!retired),pointer);
            if vr.upload(self.handle,&pixels.buf,W as u32,H as u32)!=0||vr.generation()!=self.generation{return false;}
            self.reading_retired_display=retired;self.last_pointer=pointer;
        }
        if self.client.visible()&&!self.shown{
            if vr.show(self.handle)!=0{return false;}
            self.shown=true;
        }
        // Recheck the lease after any potentially blocking compositor call.
        if !self.client.visible(){
            self.pointer_window.close();
            if self.shown{if vr.hide(self.handle)!=0{return false;}self.shown=false;}
            if let Some(r)=&mut self.reading{if !r.window_closed(vr,self.handle){return false;}}
        }
        if !self.client.healthy(){return false;}
        self.client.rendered();true
    }
    pub fn close(mut self,vr:&VrOverlayApi)->bool{
        self.client.cancel();if let Some(c)=&self.companion{c.cancel();}
        // Hide/clear/destroy before joining the bounded pipe thread.
        let alpha=vr.set_alpha(self.handle,0.);let hide=vr.hide(self.handle);let clear=vr.clear(self.handle);
        let destroyed=unsafe{(vr.fn_destroy)(self.handle)};
        self.client.stop();alpha==0||hide==0||clear==0||destroyed==0
    }
}
#[cfg(test)] mod tests{use super::*;#[test]fn panel_dimensions_and_pixels(){let c=render(None,None);assert_eq!((c.w,c.h,c.buf.len()),(W,H,W*H*4));assert_eq!(&c.buf[..4],&[0,0,0,0]);assert!(c.buf.chunks_exact(4).any(|p|p==[245,249,255,255]));assert!(c.buf.chunks_exact(4).any(|p|p==[72,187,255,255]));}}
