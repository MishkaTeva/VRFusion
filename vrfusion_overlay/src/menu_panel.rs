//! A separate HMD-relative, view-only panel; no input method or action dispatch.
use super::{Canvas,HmdMatrix34,VrOverlayApi,TextureBackend,menu_client::{Client,Config}};
const W:usize=480;
const H:usize=192;
fn render()->Canvas{
    let mut c=Canvas::new(W,H);
    c.clear(0,0,0,0);
    c.fill_rect(4,4,472,184,15,23,36,246);
    c.fill_rect(4,4,472,4,72,187,255,255);
    c.draw_text(24,22,"VRFUSION",4,156,217,255,255);
    c.draw_text(24,57,"SESSION MENU",3,245,249,255,255);
    c.fill_rect(24,84,432,2,70,91,117,255);
    c.draw_text(24,97,"VIEW ONLY - GAME INPUT PAUSED",2,245,249,255,255);
    c.draw_text(24,126,"RELEASE BOTH BUTTONS",2,160,185,208,255);
    c.draw_text(24,151,"HOLD BACK + START TO CLOSE",2,160,185,208,255);
    c
}
pub struct Panel{handle:u64,generation:u64,client:Client,shown:bool}
impl Panel {
    pub fn start(vr:&VrOverlayApi,c:Config)->Option<Self>{
        let h=vr.create_overlay("vrfusion.c5.view_menu","VRFusion session menu (view only)")?;
        let transform=HmdMatrix34{m:[[1.,0.,0.,0.],[0.,1.,0.,0.],[0.,0.,1.,-1.10]]};
        let pixels=render();let generation=vr.generation();
        let configured=vr.hide(h)==0&&unsafe{(vr.fn_set_width)(h,0.68)==0&&(vr.fn_set_transform_rel)(h,0,&transform)==0}&&
            vr.set_alpha(h,1.0)==0&&vr.upload(h,&pixels.buf,W as u32,H as u32)==0&&vr.generation()==generation;
        if !configured{vr.set_alpha(h,0.);vr.hide(h);vr.clear(h);vr.destroy_overlay(h);return None;}
        // Only a successfully configured hidden panel may acquire the driver lease.
        Some(Self{handle:h,generation,client:Client::start(c),shown:false})
    }
    pub fn status(&self)->&'static str{if !self.client.healthy(){"retired"}else if self.client.armed(){"armed"}else{"pending"}}
    pub fn tick(&mut self,vr:&VrOverlayApi)->bool{
        if !self.client.healthy()||self.generation!=vr.generation(){return false;}
        let visible=self.client.visible();
        if visible&&!self.shown{
            if vr.show(self.handle)!=0{return false;}
            self.shown=true;
        }
        // Recheck the lease after any potentially blocking compositor call.
        if self.shown&&!self.client.visible(){if vr.hide(self.handle)!=0{return false;}self.shown=false;}
        if !self.client.healthy(){return false;}
        self.client.rendered();true
    }
    pub fn close(mut self,vr:&VrOverlayApi)->bool{
        self.client.cancel();
        // Hide/clear/destroy before joining the bounded pipe thread.
        let alpha=vr.set_alpha(self.handle,0.);let hide=vr.hide(self.handle);let clear=vr.clear(self.handle);
        let destroyed=unsafe{(vr.fn_destroy)(self.handle)};
        self.client.stop();alpha==0||hide==0||clear==0||destroyed==0
    }
}
#[cfg(test)] mod tests{use super::*;#[test]fn panel_dimensions_and_pixels(){let c=render();assert_eq!((c.w,c.h,c.buf.len()),(W,H,W*H*4));assert_eq!(&c.buf[..4],&[0,0,0,0]);assert!(c.buf.chunks_exact(4).any(|p|p==[245,249,255,255]));assert!(c.buf.chunks_exact(4).any(|p|p==[72,187,255,255]));}}
