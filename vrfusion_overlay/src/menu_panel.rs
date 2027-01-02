//! A separate HMD-relative, view-only panel; no input method or action dispatch.
use super::{Canvas,HmdMatrix34,VrOverlayApi,TextureBackend,menu_client::{Client,Config}};
use super::{reading_lock::{Activity,Filter,panel_matrix},reading_pose::Source,companion_client::{self,Pointer,WindowHint}};
mod reading_card;
const W:usize=480;
const H:usize=192;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum PointerHint{Off,Waiting,WaitingFrame,Release,Ready,Active,Offline}
impl PointerHint{
    fn text(self)->&'static str{match self{
        Self::Off=>"",Self::Waiting=>"PHONE POINTER: WAIT FOR LINK",Self::WaitingFrame=>"PHONE POINTER: WAIT FOR FRAME",
        Self::Release=>"PHONE POINTER: RELEASE TOUCH",Self::Ready=>"PHONE POINTER: READY - TOUCH PAD",
        Self::Active=>"PHONE POINTER: ACTIVE",Self::Offline=>"PHONE POINTER: OFFLINE - RESTART"}}
    fn color(self)->[u8;3]{match self{
        Self::Off|Self::Waiting|Self::WaitingFrame=>[160,185,208],
        Self::Release|Self::Offline=>[255,195,90],Self::Ready=>[153,240,184],Self::Active=>[156,217,255]}}
    fn observe(hint:Option<WindowHint>)->Self{match hint{
        None=>Self::Off,Some(WindowHint::Connecting)=>Self::Waiting,Some(WindowHint::WaitingFrame)=>Self::WaitingFrame,
        Some(WindowHint::Release)=>Self::Release,Some(WindowHint::Ready)=>Self::Ready,
        Some(WindowHint::Active)=>Self::Active,Some(WindowHint::Offline)=>Self::Offline}}
}
fn render_standard(hint:PointerHint)->Canvas{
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
    if hint!=PointerHint::Off{let[r,g,b]=hint.color();c.draw_text(24,170,hint.text(),2,r,g,b,255);}
    c
}
fn render(reading:Option<Activity>,pointer:Option<Pointer>,hint:PointerHint)->Canvas{
    // Only the existing explicit T5 selection changes the layout. The
    // ordinary menu and all presentation/authority handling stay unchanged.
    let mut c=match reading{Some(activity)=>reading_card::render(activity,hint),None=>render_standard(hint)};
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
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Content { reading:Option<Activity>, pointer:Option<Pointer>, hint:PointerHint }

// Own the exact last uploaded image and visible state. If an F1 receipt or
// C5 lease becomes invalid in a blocking render/backend call, hide the old
// image and invalidate the cache; a new observation can present the menu on
// the next tick without reconnecting the optional F1 link.
struct Surface { content:Option<Content>, shown:bool }
impl Surface {
    fn hide(&mut self,vr:&impl TextureBackend,h:u64)->bool {
        self.content=None;
        if self.shown {
            if vr.hide(h)!=0{return false;}
            self.shown=false;
        }
        true
    }
    fn abort(&mut self,vr:&impl TextureBackend,h:u64,generation:u64,current:&mut impl FnMut()->bool)->Option<bool> {
        if vr.generation()!=generation {
            let _=self.hide(vr,h);return Some(false);
        }
        let valid=current();
        if vr.generation()!=generation {let _=self.hide(vr,h);return Some(false);}
        if !valid{return Some(self.hide(vr,h));}
        None
    }
    fn recheck_after_heartbeat(&mut self,vr:&impl TextureBackend,h:u64,current:impl FnOnce()->bool)->bool{
        !self.shown||current()||self.hide(vr,h)
    }
    fn present(&mut self,vr:&impl TextureBackend,h:u64,generation:u64,content:Content,mut current:impl FnMut()->bool)->bool {
        if let Some(ok)=self.abort(vr,h,generation,&mut current){return ok;}
        if self.content!=Some(content) {
            let pixels=render(content.reading,content.pointer,content.hint);
            if let Some(ok)=self.abort(vr,h,generation,&mut current){return ok;}
            if vr.upload(h,&pixels.buf,W as u32,H as u32)!=0{return false;}
            if let Some(ok)=self.abort(vr,h,generation,&mut current){return ok;}
            self.content=Some(content);
        }
        if !self.shown {
            if let Some(ok)=self.abort(vr,h,generation,&mut current){return ok;}
            if vr.show(h)!=0{return false;}
            self.shown=true;
        }
        if let Some(ok)=self.abort(vr,h,generation,&mut current){return ok;}
        true
    }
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
pub struct Panel{handle:u64,generation:u64,client:Client,surface:Surface,reading:Option<Reading>,companion:Option<companion_client::Client>,pointer_window:companion_client::Window,visible_epoch:Option<u64>}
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
        Some(Self{handle:h,generation,client:Client::start(c),surface:Surface{content:Some(Content{reading:reading_display,pointer:None,hint}),shown:false},reading,companion,pointer_window:companion_client::Window::default(),visible_epoch:None})
    }
    pub fn status(&self)->&'static str{if !self.client.healthy(){"retired"}else if self.client.armed(){"armed"}else{"pending"}}
    pub fn reading_status(&self)->&'static str{match &self.reading{None=>"off",Some(r) if r.filter.retired()=>"retired",Some(_)=>"ready"}}
    pub fn companion_status(&self)->&'static str{self.companion.as_ref().map_or("off",companion_client::Client::status)}
    fn sync_window(&mut self,vr:&VrOverlayApi,epoch:Option<u64>)->bool{
        if self.visible_epoch==epoch{return true;}
        self.visible_epoch=epoch;self.pointer_window.close();
        // A hidden lease can have ended and restarted while rendering was
        // blocked. Hide the former texture and restore exact pose first.
        if !self.surface.hide(vr,self.handle){return false;}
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
        // Hidden windows need a heartbeat, not pointer samples and texture
        // redraws. Opening a new window resets pointer/reading authority.
        let Some(id)=epoch else{return self.finish_frame(vr,epoch);};
        if let Some(r)=&mut self.reading{if !r.update(vr,self.handle,&self.client,id){return false;}}
        if self.client.visible_window()!=epoch{return self.finish_frame(vr,epoch);}
        // Single F1 observation: pointer and actionable hint must agree with
        // an accepted in-window receipt; status cannot bypass its fence.
        let sample=self.companion.as_ref().map(|c|c.observe_window(&mut self.pointer_window,epoch));
        let active=sample.as_ref().and_then(|s|s.active);
        let hint=PointerHint::observe(sample.as_ref().map(|s|s.hint));
        let active=active.filter(|_|hint==PointerHint::Active);
        let advisory=sample.as_ref().and_then(|s|s.advisory);
        let content=Content{reading:self.reading.as_ref().map(|r|r.filter.activity()),pointer:active.map(|a|a.pointer),hint};
        let menu=&self.client;let companion=&self.companion;let window=&mut self.pointer_window;
        let current=||menu.visible_window()==epoch&&
            active.is_none_or(|a|companion.as_ref().is_some_and(|c|c.presentation_current(window,a)))&&
            advisory.is_none_or(|a|companion.as_ref().is_some_and(|c|c.advisory_current(window,a)));
        if !self.surface.present(vr,self.handle,self.generation,content,current){return false;}
        if !self.finish_frame(vr,epoch){return false;}
        // Recheck the presentation after renewing the render heartbeat as
        // well. An expired/changed F1 receipt suppresses the actionable
        // hint/coordinate until the next sample, without retiring C5.
        if self.client.visible_window()!=epoch{return self.sync_window(vr,None);}
        let companion=&self.companion;let window=&mut self.pointer_window;
        self.surface.recheck_after_heartbeat(vr,self.handle,||
            active.is_none_or(|a|companion.as_ref().is_some_and(|c|c.presentation_current(window,a)))&&
            advisory.is_none_or(|a|companion.as_ref().is_some_and(|c|c.advisory_current(window,a))))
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
#[test]fn default_menu_pixels_match_pre_large_print_baseline(){
    // Full bytes of all seven hint states, including active/no active and
    // extreme/center reticles; digest pinned from c6011f8 before layout edit.
    let mut hash=0xcbf29ce484222325u64;
    for hint in [PointerHint::Off,PointerHint::Waiting,PointerHint::WaitingFrame,PointerHint::Release,
                 PointerHint::Ready,PointerHint::Active,PointerHint::Offline]{
        for pointer in [None,Some(Pointer{x:0,y:0}),Some(Pointer{x:32768,y:32768}),Some(Pointer{x:65535,y:65535})]{
            let frame=render(None,pointer,hint);
            for b in frame.buf{hash=(hash^u64::from(b)).wrapping_mul(0x100000001b3);}
        }
    }
    assert_eq!(hash,0xdda663523413dac0);
}
#[test]fn pointer_hint_reports_release_not_false_ready(){
    assert_eq!(PointerHint::observe(None),PointerHint::Off);
    for (sample,expected) in [(WindowHint::Connecting,PointerHint::Waiting),(WindowHint::WaitingFrame,PointerHint::WaitingFrame),
        (WindowHint::Release,PointerHint::Release),(WindowHint::Ready,PointerHint::Ready),
        (WindowHint::Active,PointerHint::Active),(WindowHint::Offline,PointerHint::Offline)]{
        assert_eq!(PointerHint::observe(Some(sample)),expected);
        assert!(24+expected.text().len()*12<=W-4);
    }
    assert_ne!(PointerHint::WaitingFrame.text(),PointerHint::Release.text());
    assert_ne!(PointerHint::Ready.color(),PointerHint::Release.color());
    let release=render(None,None,PointerHint::Release);let ready=render(None,None,PointerHint::Ready);let off=render(None,None,PointerHint::Off);
    let offset=W*4*170;assert_ne!(&release.buf[offset..],&ready.buf[offset..]);assert_ne!(&release.buf[offset..],&off.buf[offset..]);assert_eq!(&release.buf[..offset],&ready.buf[..offset]);
}
#[test]fn explicit_reading_option_uses_new_layout_even_when_stabilizer_is_unavailable(){
    for state in [Activity::Acquiring,Activity::Following,Activity::Ready,Activity::Retired]{
        for hint in [PointerHint::Off,PointerHint::Waiting,PointerHint::WaitingFrame,PointerHint::Release,
                     PointerHint::Ready,PointerHint::Active,PointerHint::Offline]{
            let ordinary=render(None,None,hint);
            let selected=render(Some(state),None,hint);
            let expected=reading_card::render(state,hint);
            assert_eq!(selected.buf,expected.buf);
            assert_ne!(ordinary.buf,selected.buf);
        }
    }
}
#[test]fn active_pointer_has_contrast_and_no_marker_on_lost_authority(){
    for reading in [None,Some(Activity::Ready),Some(Activity::Retired)]{
        let active=render(reading,None,PointerHint::Active);
        for hint in [PointerHint::Waiting,PointerHint::WaitingFrame,PointerHint::Release,PointerHint::Ready,PointerHint::Offline]{
            let with=render(reading,Some(Pointer{x:0,y:0}),hint);
            let without=render(reading,None,hint);assert_eq!(with.buf,without.buf);
        }
        for p in [Pointer{x:0,y:0},Pointer{x:65535,y:65535},Pointer{x:32768,y:32768}]{
            let c=render(reading,Some(p),PointerHint::Active);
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

#[derive(Default)]struct MockSurface{
    calls:std::cell::RefCell<Vec<&'static str>>,fresh:std::cell::Cell<bool>,
    last_pixels:std::cell::RefCell<Vec<u8>>,
    invalidate_on:std::cell::Cell<Option<&'static str>>,gen:std::cell::Cell<u64>,
    bump_on:std::cell::Cell<Option<&'static str>>,fail_hide:std::cell::Cell<bool>,
}
impl MockSurface{
    fn healthy()->Self{Self{fresh:std::cell::Cell::new(true),..Self::default()}}
    fn call(&self,name:&'static str)->i32{
        self.calls.borrow_mut().push(name);
        if self.invalidate_on.get()==Some(name){self.invalidate_on.set(None);self.fresh.set(false);}
        if self.bump_on.get()==Some(name){self.bump_on.set(None);self.gen.set(self.gen.get()+1);}
        i32::from(name=="hide"&&self.fail_hide.get())
    }
    fn take(&self)->Vec<&'static str>{std::mem::take(&mut *self.calls.borrow_mut())}
}
impl TextureBackend for MockSurface{
    fn generation(&self)->u64{self.gen.get()}
    fn upload(&self,_:u64,pixels:&[u8],w:u32,h:u32)->i32{assert_eq!((w,h,pixels.len()),(W as u32,H as u32,W*H*4));*self.last_pixels.borrow_mut()=pixels.to_vec();self.call("upload")}
    fn alpha(&self,_:u64,_:f32)->i32{self.call("alpha")}
    fn show(&self,_:u64)->i32{self.call("show")}
    fn hide(&self,_:u64)->i32{self.call("hide")}
    fn clear(&self,_:u64)->i32{self.call("clear")}
}
fn active_content(x:u16)->Content{Content{reading:None,pointer:Some(Pointer{x,y:10}),hint:PointerHint::Active}}
fn waiting_content()->Content{Content{reading:None,pointer:None,hint:PointerHint::Waiting}}
#[test]fn surface_uploads_explicit_large_print_and_caches_only_current_content(){
    let vr=MockSurface::healthy();let mut surface=Surface{content:None,shown:false};
    let warmup=Content{reading:Some(Activity::Acquiring),pointer:None,hint:PointerHint::Waiting};
    assert!(surface.present(&vr,1,0,warmup,||true));assert_eq!(vr.take(),["upload","show"]);
    assert_eq!(*vr.last_pixels.borrow(),reading_card::render(Activity::Acquiring,PointerHint::Waiting).buf);
    assert!(surface.present(&vr,1,0,warmup,||true));assert!(vr.take().is_empty());
    let retired=Content{reading:Some(Activity::Retired),pointer:None,hint:PointerHint::Release};
    assert!(surface.present(&vr,1,0,retired,||true));assert_eq!(vr.take(),["upload"]);
    assert_eq!(*vr.last_pixels.borrow(),reading_card::render(Activity::Retired,PointerHint::Release).buf);
    // The existing receipt fence is still mandatory for the larger label.
    assert!(surface.present(&vr,1,0,retired,||false));assert_eq!(vr.take(),["hide"]);
    assert!(surface.content.is_none()&&!surface.shown);
}
#[test]fn expired_pointer_is_never_shown_after_blocked_upload_and_show(){
    for (stage,expected) in [("upload",vec!["upload"]),("show",vec!["upload","show","hide"])]{
        let vr=MockSurface::healthy();let mut surface=Surface{content:None,shown:false};
        vr.invalidate_on.set(Some(stage));assert!(surface.present(&vr,1,0,active_content(1),||vr.fresh.get()));
        assert_eq!(vr.take(),expected);assert!(!surface.shown&&surface.content.is_none());
        // Other menu functionality continues on the next verified frame;
        // stale uploaded coordinates cannot be shown from the cache.
        vr.fresh.set(true);assert!(surface.present(&vr,1,0,waiting_content(),||true));
        assert_eq!(vr.take(),["upload","show"]);assert!(surface.shown);
    }
}
#[test]fn actionable_label_suppression_at_upload_show_cache_and_heartbeat(){
    for hint in [PointerHint::Ready,PointerHint::Release]{
        let content=Content{reading:None,pointer:None,hint};
        for (stage,expected) in [("upload",vec!["upload"]),("show",vec!["upload","show","hide"])]{
            let vr=MockSurface::healthy();let mut surface=Surface{content:None,shown:false};
            vr.invalidate_on.set(Some(stage));
            assert!(surface.present(&vr,1,0,content,||vr.fresh.get()));
            assert_eq!(vr.take(),expected);assert!(surface.content.is_none()&&!surface.shown);
            // Recover only with a newly rendered non-actionable label.
            let waiting=Content{reading:None,pointer:None,hint:PointerHint::WaitingFrame};
            assert!(surface.present(&vr,1,0,waiting,||true));assert_eq!(vr.take(),["upload","show"]);
            assert_eq!(surface.content,Some(waiting));
        }
        let vr=MockSurface::healthy();let mut surface=Surface{content:None,shown:false};
        assert!(surface.present(&vr,1,0,content,||true));assert_eq!(vr.take(),["upload","show"]);
        // Same pixels don't skip the ticket guard even with no backend upload.
        let mut checks=0;
        assert!(surface.present(&vr,1,0,content,||{checks+=1;checks<2}));
        assert_eq!(vr.take(),["hide"]);assert!(surface.content.is_none()&&!surface.shown);
        assert!(surface.present(&vr,1,0,content,||true));vr.take();
        // Equivalent to expiry while renewing C5 heartbeat, after presentation
        // itself succeeded. Use the same final suppression function as Panel.
        assert!(surface.recheck_after_heartbeat(&vr,1,||false));
        assert_eq!(vr.take(),["hide"]);assert!(surface.content.is_none()&&!surface.shown);
        assert!(surface.present(&vr,1,0,content,||true));vr.take();
        vr.fail_hide.set(true);
        assert!(!surface.recheck_after_heartbeat(&vr,1,||false));
        assert!(surface.content.is_none()&&surface.shown);assert_eq!(vr.take(),["hide"]);
    }
}
#[test]fn already_visible_pointer_is_hidden_on_upload_or_cached_authority_loss(){
    let vr=MockSurface::healthy();let mut surface=Surface{content:None,shown:false};
    assert!(surface.present(&vr,1,0,active_content(1),||true));assert_eq!(vr.take(),["upload","show"]);
    assert!(surface.present(&vr,1,0,active_content(1),||true));assert!(vr.take().is_empty());
    // New pointer upload while the old texture is visible.
    vr.invalidate_on.set(Some("upload"));assert!(surface.present(&vr,1,0,active_content(2),||vr.fresh.get()));
    assert_eq!(vr.take(),["upload","hide"]);assert!(!surface.shown&&surface.content.is_none());
    vr.fresh.set(true);assert!(surface.present(&vr,1,0,active_content(2),||true));assert_eq!(vr.take(),["upload","show"]);
    // Cached coordinate, authority goes away without new pixels.
    let mut checks=0;
    assert!(surface.present(&vr,1,0,active_content(2),||{checks+=1;checks<2}));
    assert_eq!(vr.take(),["hide"]);assert!(!surface.shown&&surface.content.is_none());
}
#[test]fn render_expiry_prevents_submission_and_hide_failure_or_generation_change_retires(){
    let vr=MockSurface::healthy();let mut surface=Surface{content:None,shown:false};
    let mut checks=0;
    assert!(surface.present(&vr,1,0,active_content(1),||{checks+=1;checks<2}));
    assert!(vr.take().is_empty());assert!(!surface.shown&&surface.content.is_none());
    assert!(surface.present(&vr,1,0,active_content(1),||true));vr.take();
    vr.fail_hide.set(true);
    assert!(!surface.present(&vr,1,0,active_content(1),||false));assert_eq!(vr.take(),["hide"]);
    assert!(surface.content.is_none());assert!(surface.shown); // no false hide acknowledgement
    vr.fail_hide.set(false);assert!(surface.hide(&vr,1));assert_eq!(vr.take(),["hide"]);
    vr.bump_on.set(Some("show"));assert!(!surface.present(&vr,1,0,active_content(1),||true));
    assert_eq!(vr.take(),["upload","show","hide"]);assert!(!surface.shown&&surface.content.is_none());
}
}
