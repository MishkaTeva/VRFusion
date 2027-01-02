//! Control the existing local camera overlay without retaining a stale
//! presented frame across an enable epoch, clock discontinuity or GPU reset.
//! Times are local pipe-read completion receipts, not physical capture times.
use super::{radar::camera_frame_current,radar_texture::RadarTexture,texture_backend::TextureBackend};
use std::time::Instant;

#[derive(Clone,Copy,Eq,PartialEq)]
pub(super) struct Scope {pub epoch:u64,pub enabled:Instant}
pub(super) struct Frame<'a>{
    pub epoch:u64,
    pub sequence:u64,
    pub received:Instant,
    pub pixels:&'a [u8],
    pub width:u32,
    pub height:u32,
}

#[derive(Default)]
pub(super) struct CameraTexture {
    texture:RadarTexture,
    scope:Option<Scope>,
    accepted:Option<Instant>,
    high_sequence:u64,
    high_received:Option<Instant>,
    last_now:Option<Instant>,
}

fn monotonic(last:&mut Option<Instant>,now:Instant)->bool{
    if last.is_some_and(|previous|now<previous){return false;}
    *last=Some(now);true
}

impl CameraTexture {
    pub(super) fn sync_generation(&mut self,vr:&impl TextureBackend,handle:u64){
        if !self.texture.generation_current(vr){self.accepted=None;}
        self.texture.sync_generation(vr,handle);
    }

    fn retire(&mut self,vr:&impl TextureBackend,handle:u64){
        self.accepted=None;self.texture.retire(vr,handle);
    }

    pub(super) fn update(
        &mut self,vr:&impl TextureBackend,handle:u64,scope:Option<Scope>,
        frame:Option<Frame<'_>>,mut clock:impl FnMut()->Instant,
    ){
        let now=clock();
        if !monotonic(&mut self.last_now,now){self.retire(vr,handle);return;}
        let scope=scope.filter(|s|s.epoch&1!=0&&s.enabled<=now);
        if scope!=self.scope{
            self.retire(vr,handle);self.scope=scope;self.high_sequence=0;self.high_received=None;
        }
        self.sync_generation(vr,handle);
        let Some(scope)=scope else{self.retire(vr,handle);return;};
        if let Some(frame)=frame{
            let valid_layout=frame.width!=0&&frame.height!=0&&
                (frame.width as usize).checked_mul(frame.height as usize).and_then(|n|n.checked_mul(4))==Some(frame.pixels.len());
            if frame.epoch!=scope.epoch||frame.sequence==0||frame.sequence<=self.high_sequence||!valid_layout
                ||!camera_frame_current(frame.received,scope.enabled,now)
                ||self.high_received.is_some_and(|previous|frame.received<previous){
                self.retire(vr,handle);return;
            }
            // A valid observation advances both high-water marks even if
            // its texture never becomes visible. GPU reset/hide/clear/failed
            // upload only discard presentation, never receipt chronology.
            self.high_sequence=frame.sequence;
            self.high_received=Some(frame.received);
            self.texture.invalidate();
            let last=&mut self.last_now;
            let current=||{let now=clock();monotonic(last,now)&&camera_frame_current(frame.received,scope.enabled,now)};
            self.accepted=if self.texture.update_with(vr,handle,0.95,current,
                |backend,handle,current|current().then(||backend.upload(handle,frame.pixels,frame.width,frame.height))){
                    Some(frame.received)
                }else{None};
        }else if let Some(received)=self.accepted {
            let last=&mut self.last_now;
            let current=||{let now=clock();monotonic(last,now)&&camera_frame_current(received,scope.enabled,now)};
            // No new pixels are available. Never rebuild a lost camera texture
            // from implicitly retained bytes.
            if !self.texture.update_with(vr,handle,0.95,current,|_,_,_|None){
                self.accepted=None;
            }
        }else{self.retire(vr,handle);}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::{cell::{Cell,RefCell},time::Duration};
    #[derive(Default)]
    struct Mock{
        gen:Cell<u64>,events:RefCell<Vec<&'static str>>,fail_clear:Cell<bool>,
        bump_on:Cell<Option<&'static str>>,delay_on:Cell<Option<&'static str>>,delay:Cell<u64>,
    }
    impl Mock{
        fn call(&self,name:&'static str)->i32{
            self.events.borrow_mut().push(name);
            if self.bump_on.get()==Some(name){self.bump_on.set(None);self.gen.set(self.gen.get()+1);}
            if self.delay_on.get()==Some(name){self.delay_on.set(None);self.delay.set(500);}
            if name=="clear"&&self.fail_clear.get(){1}else{0}
        }
        fn take(&self)->Vec<&'static str>{std::mem::take(&mut *self.events.borrow_mut())}
    }
    impl TextureBackend for Mock{
        fn generation(&self)->u64{self.gen.get()}
        fn upload(&self,_:u64,_:&[u8],_:u32,_:u32)->i32{self.call("upload")}
        fn alpha(&self,_:u64,_:f32)->i32{self.call("alpha")}
        fn show(&self,_:u64)->i32{self.call("show")}
        fn hide(&self,_:u64)->i32{self.call("hide")}
        fn clear(&self,_:u64)->i32{self.call("clear")}
    }
    fn frame(epoch:u64,sequence:u64,received:Instant)->Frame<'static>{Frame{epoch,sequence,received,pixels:&[1,2,3,4],width:1,height:1}}
    #[test]
    fn same_tick_off_on_and_gpu_reset_never_reuse_camera_texture(){
        let t=Instant::now();let vr=Mock::default();let mut cam=CameraTexture::default();
        let a=Scope{epoch:1,enabled:t};
        cam.update(&vr,1,Some(a),Some(frame(1,1,t)),||t);
        assert_eq!(vr.take(),["upload","alpha","show"]);
        cam.update(&vr,1,Some(a),None,||t);assert!(vr.take().is_empty());
        let b=Scope{epoch:3,enabled:t};
        cam.update(&vr,1,Some(b),None,||t);
        assert_eq!(vr.take(),["hide","clear"]);assert!(cam.accepted.is_none());
        cam.update(&vr,1,Some(b),Some(frame(1,2,t)),||t);
        assert!(!vr.take().contains(&"upload")); // old epoch at identical receipt time
        cam.update(&vr,1,Some(b),Some(frame(3,2,t)),||t);
        assert_eq!(vr.take(),["upload","alpha","show"]);
        vr.gen.set(1);
        cam.update(&vr,1,Some(b),None,||t);
        assert_eq!(vr.take(),["hide","clear"]);assert!(cam.accepted.is_none());
        cam.update(&vr,1,Some(b),Some(frame(3,2,t)),||t);assert!(!vr.take().contains(&"upload"));
        cam.update(&vr,1,Some(b),Some(frame(3,3,t)),||t);assert!(vr.take().contains(&"show"));
    }
    #[test]
    fn expiry_or_generation_change_during_backend_call_suppresses(){
        for stage in ["upload","alpha","show"]{
            for change_generation in [false,true]{
                let t=Instant::now();let vr=Mock::default();let mut cam=CameraTexture::default();
                if change_generation{vr.bump_on.set(Some(stage));}else{vr.delay_on.set(Some(stage));}
                cam.update(&vr,1,Some(Scope{epoch:1,enabled:t}),Some(frame(1,1,t)),
                    ||t+Duration::from_millis(vr.delay.get()));
                let calls=vr.take();assert!(calls.contains(&"hide")&&calls.contains(&"clear"),"{calls:?}");
                assert!(cam.accepted.is_none());
            }
        }
    }
    #[test]
    fn receipt_time_high_water_survives_gpu_loss_failed_submission_and_retirement(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        for loss in ["after_show", "upload", "alpha", "show"] {
            let vr=Mock::default();let mut cam=CameraTexture::default();let scope=Scope{epoch:1,enabled:t};
            if loss!="after_show"{vr.bump_on.set(Some(loss));}
            cam.update(&vr,1,Some(scope),Some(frame(1,1,at(200))),||at(200));vr.take();
            if loss=="after_show"{vr.gen.set(vr.gen.get()+1);cam.sync_generation(&vr,1);vr.take();}
            assert!(cam.accepted.is_none());
            // A larger sequence is not permission to move the observation
            // clock backwards, even though the previous pixels are gone.
            cam.update(&vr,1,Some(scope),Some(frame(1,2,at(150))),||at(210));
            assert!(!vr.take().contains(&"upload"),"older receipt admitted after {loss}");
            assert!(cam.accepted.is_none());
            // A new sample from the same time/high-water is allowed when
            // sequence increases (clock granularity need not be unique).
            cam.update(&vr,1,Some(scope),Some(frame(1,3,at(200))),||at(210));
            assert!(vr.take().contains(&"show"));
            // Expiry retires pixels, not observation chronology. An old
            // frame is still rejected, a truly fresh one can recover.
            cam.update(&vr,1,Some(scope),Some(frame(1,4,at(300))),||at(310));vr.take();
            cam.update(&vr,1,Some(scope),None,||at(800));vr.take();
            assert!(cam.accepted.is_none());
            cam.update(&vr,1,Some(scope),Some(frame(1,5,at(299))),||at(801));
            assert!(!vr.take().contains(&"upload"));
            cam.update(&vr,1,Some(scope),Some(frame(1,6,at(801))),||at(801));
            assert!(vr.take().contains(&"show"));
            // A genuine new enable epoch starts with independent evidence.
            let new=Scope{epoch:3,enabled:at(810)};
            cam.update(&vr,1,Some(new),Some(frame(3,1,at(811))),||at(811));
            assert!(vr.take().contains(&"show"));
        }
    }
    #[test]
    fn cached_frame_expiry_and_failed_clear_cannot_be_revived(){
        let t=Instant::now();let vr=Mock::default();let mut cam=CameraTexture::default();
        let scope=Scope{epoch:1,enabled:t};
        cam.update(&vr,1,Some(scope),Some(frame(1,1,t)),||t);vr.take();
        vr.fail_clear.set(true);
        cam.update(&vr,1,Some(scope),None,||t+Duration::from_millis(500));
        assert_eq!(vr.take(),["hide","clear"]);
        let now=t+Duration::from_millis(501);
        cam.update(&vr,1,Some(scope),Some(frame(1,2,now)),||now);
        assert!(!vr.take().contains(&"upload"));assert!(cam.accepted.is_none());
        vr.fail_clear.set(false);
        cam.update(&vr,1,Some(scope),Some(frame(1,3,now)),||now);
        assert!(vr.take().contains(&"show"));
        cam.update(&vr,1,Some(scope),None,||t);assert!(vr.take().contains(&"hide"));
        cam.update(&vr,1,Some(scope),Some(frame(1,4,t)),||t);assert!(!vr.take().contains(&"upload"));
    }
}
