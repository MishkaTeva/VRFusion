//! A separate HMD-relative, view-only panel; no input method or action dispatch.
use super::{Canvas,HmdMatrix34,VrOverlayApi,TextureBackend,menu_client::{Client,Config}};
use super::{reading_lock::{Activity,Filter,panel_matrix},reading_pose::Source,companion_client::{self,Pointer}};
const W:usize=480;
const H:usize=192;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum PointerHint{Off,Waiting,Release,Ready,Active,Offline}
impl PointerHint{
    fn text(self)->&'static str{match self{Self::Off=>"",Self::Waiting=>"PHONE POINTER: WAIT FOR LINK",Self::Release=>"PHONE POINTER: RELEASE TOUCH",Self::Ready=>"PHONE POINTER: READY",Self::Active=>"PHONE POINTER: ACTIVE",Self::Offline=>"PHONE POINTER: OFFLINE"}}
    fn observe(status:Option<&str>,neutral:bool,active:bool)->Self{match status{
        None=>Self::Off,Some("retired")=>Self::Offline,Some("ready") if neutral&&active=>Self::Active,
        Some("ready") if neutral=>Self::Ready,Some("ready")=>Self::Release,_=>Self::Waiting}}
}
fn reading_label(reading:Option<Activity>)->(&'static str,[u8;3]){
    match reading{
        None=>("SESSION MENU",[245,249,255]),
        Some(Activity::Acquiring)=>("READ LOCK: WARMUP",[255,219,92]),
        Some(Activity::Following)=>("READ LOCK: FOLLOW",[156,217,255]),
        Some(Activity::Ready)=>("READ LOCK: READY",[245,249,255]),
        Some(Activity::Retired)=>("READ LOCK: OFF",[255,195,90]),
    }
}
fn render(reading:Option<Activity>,pointer:Option<Pointer>,hint:PointerHint)->Canvas{
    let mut c=Canvas::new(W,H);
    c.clear(0,0,0,0);
    c.fill_rect(4,4,472,184,15,23,36,246);
    c.fill_rect(4,4,472,4,72,187,255,255);
    c.draw_text(24,22,"VRFUSION",4,156,217,255,255);
    let (label,rgb)=reading_label(reading);
    c.draw_text(24,57,label,3,rgb[0],rgb[1],rgb[2],255);
    c.fill_rect(24,84,432,2,70,91,117,255);
    c.draw_text(24,97,"VIEW ONLY - GAME INPUT PAUSED",2,245,249,255,255);
    c.draw_text(24,126,"RELEASE BOTH BUTTONS",2,160,185,208,255);
    c.draw_text(24,151,"HOLD BACK + START TO CLOSE",2,160,185,208,255);
    if hint!=PointerHint::Off{c.draw_text(24,170,hint.text(),2,255,219,92,255);}
    // If connection/authority changed between samples, never present an
    // old coordinate alongside a waiting/release/offline label.
    if let Some(p)=pointer.filter(|_|hint==PointerHint::Active){
        let x=12+(p.x as usize*(W-25)/65535) as isize;let y=12+(p.y as usize*(H-25)/65535) as isize;
        // Dark outline and luminous inner mark remain discernible even over
        // the yellow status text or pale instructions, with the old bounds.
        c.stroke_circle(x,y,8,3,7,12,22,255);
        c.stroke_circle(x,y,7,1,255,235,150,255);
        c.fill_rect(x-3,y-3,7,7,7,12,22,255);
        c.fill_rect(x-2,y-2,5,5,255,235,150,255);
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
pub struct Panel{handle:u64,generation:u64,client:Client,shown:bool,reading:Option<Reading>,last_reading:Option<Activity>,companion:Option<companion_client::Client>,pointer_window:companion_client::Window,last_pointer:Option<Pointer>,last_hint:PointerHint,visible_epoch:Option<u64>}
impl Panel {
    pub fn start(vr:&VrOverlayApi,c:Config,token:Option<[u8;16]>)->Option<Self>{
        if c.companion_port.is_some()!=token.is_some(){return None;}
        let reading=if c.reading{Some(Reading{source:Source::load(vr)?,filter:Filter::default(),dirty:false,window:false})}else{None};
        let h=vr.create_overlay("vrfusion.c5.view_menu","VRFusion session menu (view only)")?;
        let transform=HmdMatrix34{m:panel_matrix(None)};
        let hint=if c.companion_port.is_some(){PointerHint::Waiting}else{PointerHint::Off};
        let reading_display=c.reading.then_some(Activity::Acquiring);let pixels=render(reading_display,None,hint);let generation=vr.generation();
        let configured=vr.hide(h)==0&&unsafe{(vr.fn_set_width)(h,0.68)==0&&(vr.fn_set_transform_rel)(h,0,&transform)==0}&&
            vr.set_alpha(h,1.0)==0&&vr.upload(h,&pixels.buf,W as u32,H as u32)==0&&vr.generation()==generation;
        if !configured{vr.set_alpha(h,0.);vr.hide(h);vr.clear(h);vr.destroy_overlay(h);return None;}
        // Only a successfully configured hidden panel may acquire the driver lease.
        let companion=c.companion_port.zip(token).map(|(port,token)|companion_client::Client::start(port,token));
        Some(Self{handle:h,generation,client:Client::start(c),shown:false,reading,last_reading:reading_display,companion,pointer_window:companion_client::Window::default(),last_pointer:None,last_hint:hint,visible_epoch:None})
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
        let reading=self.reading.as_ref().map(|r|r.filter.activity());
        let hint=PointerHint::observe(self.companion.as_ref().map(companion_client::Client::status),self.pointer_window.neutral_ready(),pointer.is_some());
        let pointer=pointer.filter(|_|hint==PointerHint::Active);
        if reading!=self.last_reading||pointer!=self.last_pointer||hint!=self.last_hint{
            let pixels=render(reading,pointer,hint);
            if vr.upload(self.handle,&pixels.buf,W as u32,H as u32)!=0||vr.generation()!=self.generation{return false;}
            self.last_reading=reading;self.last_pointer=pointer;self.last_hint=hint;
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
    assert_eq!(PointerHint::observe(None,false,false),PointerHint::Off);
    assert_eq!(PointerHint::observe(Some("pending"),true,true),PointerHint::Waiting);
    assert_eq!(PointerHint::observe(Some("ready"),false,true),PointerHint::Release);
    assert_eq!(PointerHint::observe(Some("ready"),true,false),PointerHint::Ready);
    assert_eq!(PointerHint::observe(Some("ready"),true,true),PointerHint::Active);
    assert_eq!(PointerHint::observe(Some("retired"),true,true),PointerHint::Offline);
    let release=render(None,None,PointerHint::Release);let ready=render(None,None,PointerHint::Ready);let off=render(None,None,PointerHint::Off);
    let offset=W*4*170;assert_ne!(&release.buf[offset..],&ready.buf[offset..]);assert_ne!(&release.buf[offset..],&off.buf[offset..]);assert_eq!(&release.buf[..offset],&ready.buf[..offset]);
}
#[test]fn reading_status_labels_fit_and_change_only_header(){
    let plain=render(None,None,PointerHint::Off);
    let start=W*4*57;let end=W*4*78;
    let mut previous=plain.buf[start..end].to_vec();
    for state in [Activity::Acquiring,Activity::Following,Activity::Ready,Activity::Retired]{
        let (label,_)=reading_label(Some(state));
        assert!(24+label.len()*6*3<=W-4);
        for ch in label.chars().filter(|ch|!ch.is_ascii_whitespace()){
            let mut glyph=Canvas::new(8,8);glyph.draw_text(0,0,&ch.to_string(),1,255,255,255,255);
            assert!(glyph.buf.chunks_exact(4).any(|p|p[3]>0));
        }
        let c=render(Some(state),None,PointerHint::Off);
        assert_eq!(&c.buf[..start],&plain.buf[..start]);
        assert_eq!(&c.buf[end..],&plain.buf[end..]);
        assert_ne!(&c.buf[start..end],previous.as_slice());
        previous=c.buf[start..end].to_vec();
    }
}
#[test]fn active_pointer_has_contrast_and_no_marker_on_lost_authority(){
    let active=render(None,None,PointerHint::Active);
    for hint in [PointerHint::Waiting,PointerHint::Release,PointerHint::Ready,PointerHint::Offline]{
        let with=render(None,Some(Pointer{x:0,y:0}),hint);
        let without=render(None,None,hint);assert_eq!(with.buf,without.buf);
    }
    for p in [Pointer{x:0,y:0},Pointer{x:65535,y:65535},Pointer{x:32768,y:32768}]{
        let c=render(None,Some(p),PointerHint::Active);
        assert_ne!(c.buf,active.buf);
        assert!(c.buf.chunks_exact(4).any(|v|v==[7,12,22,255]));
        assert!(c.buf.chunks_exact(4).any(|v|v==[255,235,150,255]));
        // Reticle stays on the opaque panel even at both extremes.
        for y in 0..H{for x in 0..W{if x<4||x>=W-4||y<4||y>=H-4{
            let i=(y*W+x)*4;assert_eq!(&c.buf[i..i+4],&active.buf[i..i+4]);
        }}}
    }
}
}
