//! Control the existing local camera overlay without retaining a stale
//! presented frame across an enable epoch, clock discontinuity or GPU reset.
//! Times are local pipe-read completion receipts, not physical capture times.
use super::{camera_status::{self,MissingImage},radar::camera_frame_current,radar_texture::RadarTexture,texture_backend::TextureBackend,Canvas};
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
    // Synthetic status only; never keep camera frame bytes in this cache.
    shown_status:Option<MissingImage>,
    status_canvas:Option<(MissingImage,Canvas)>,
}

fn monotonic(last:&mut Option<Instant>,now:Instant)->bool{
    if last.is_some_and(|previous|now<previous){return false;}
    *last=Some(now);true
}

impl CameraTexture {
    pub(super) fn sync_generation(&mut self,vr:&impl TextureBackend,handle:u64)->bool{
        if !self.texture.generation_current(vr){self.accepted=None;self.shown_status=None;}
        self.texture.sync_generation(vr,handle)
    }

    fn retire(&mut self,vr:&impl TextureBackend,handle:u64){
        self.accepted=None;self.shown_status=None;self.texture.retire(vr,handle);
    }

    /// Retire real pixels or an obsolete synthetic status after late sibling
    /// backend work, without rebuilding a frame or changing receipt chronology.
    pub(super) fn finish_frame(&mut self,vr:&impl TextureBackend,handle:u64,scope:Option<Scope>,
                              mut clock:impl FnMut()->Instant)->bool{
        let owner=self.scope;let accepted=self.accepted;let status=self.shown_status;
        let receipt=self.high_received;let last=&mut self.last_now;
        let current=||{
            let now=clock();
            if !monotonic(last,now){return false;}
            let scope=scope.filter(|s|s.epoch&1!=0&&s.enabled<=now);
            if scope!=owner{return false;}
            match (scope,accepted,status){
                (Some(s),Some(received),None)=>camera_frame_current(received,s.enabled,now),
                (Some(s),None,Some(kind))=>MissingImage::observe(s.enabled,receipt,now)==Some(kind),
                // No owned presentation. If any backend pixels survived a
                // failure, retry suppression rather than trust them.
                _=>false,
            }
        };
        let visible=self.texture.finish_frame(vr,handle,current);
        if !visible{self.accepted=None;self.shown_status=None;}
        visible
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
            self.status_canvas=None;
        }
        let generation_ready=self.sync_generation(vr,handle);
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
            self.shown_status=None;self.status_canvas=None;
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
        }else{
            if !generation_ready{return;}
            // No current real image. A static card is allowed only after the
            // explicit enable grace. It uses the same owned surface; pending
            // Hide/Clear must succeed before any new pixels can be submitted.
            let Some(status)=MissingImage::observe(scope.enabled,self.high_received,now) else{
                self.retire(vr,handle);return;
            };
            if self.shown_status!=Some(status){self.texture.invalidate();}
            let last=&mut self.last_now;
            let receipt=self.high_received;
            let cache=&mut self.status_canvas;
            let current=||{let now=clock();monotonic(last,now)&&MissingImage::observe(scope.enabled,receipt,now)==Some(status)};
            self.shown_status=if self.texture.update_with(vr,handle,0.95,current,
                |backend,handle,current|{
                    if cache.as_ref().map(|(kind,_)|*kind)!=Some(status){
                        *cache=Some((status,camera_status::render(status)));
                    }
                    let (_,card)=cache.as_ref().expect("status rendered above");
                    current().then(||backend.upload(handle,&card.buf,card.w as u32,card.h as u32))
                }){Some(status)}else{None};
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::{cell::{Cell,RefCell},time::Duration};
    #[derive(Default)]
    struct Mock{
        gen:Cell<u64>,events:RefCell<Vec<&'static str>>,fail_clear:Cell<bool>,
        fail_on:Cell<Option<&'static str>>,last_upload:RefCell<Option<(u32,u32,Vec<u8>)>>,
        bump_on:Cell<Option<&'static str>>,delay_on:Cell<Option<&'static str>>,delay:Cell<u64>,
    }
    impl Mock{
        fn call(&self,name:&'static str)->i32{
            self.events.borrow_mut().push(name);
            if self.bump_on.get()==Some(name){self.bump_on.set(None);self.gen.set(self.gen.get()+1);}
            if self.delay_on.get()==Some(name){self.delay_on.set(None);self.delay.set(500);}
            if (name=="clear"&&self.fail_clear.get())||self.fail_on.get()==Some(name){1}else{0}
        }
        fn take(&self)->Vec<&'static str>{std::mem::take(&mut *self.events.borrow_mut())}
    }
    impl TextureBackend for Mock{
        fn generation(&self)->u64{self.gen.get()}
        fn upload(&self,_:u64,rgba:&[u8],w:u32,h:u32)->i32{
            *self.last_upload.borrow_mut()=Some((w,h,rgba.to_vec()));self.call("upload")
        }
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

    fn assert_status_upload(vr:&Mock,status:MissingImage){
        let expected=camera_status::render(status);
        let upload=vr.last_upload.borrow();
        let (w,h,pixels)=upload.as_ref().unwrap();
        assert_eq!((*w,*h),(expected.w as u32,expected.h as u32));
        assert_eq!(*pixels,expected.buf);
    }

    #[test]
    fn explicitly_enabled_card_waits_then_recovers_and_never_uses_old_pixels(){
        use MissingImage::*;
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let vr=Mock::default();let mut cam=CameraTexture::default();
        let a=Scope{epoch:1,enabled:t};
        cam.update(&vr,1,None,None,||t);assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(a),None,||at(499));assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(a),None,||at(500));
        assert_eq!(vr.take(),["upload","alpha","show"]);assert_status_upload(&vr,FirstFrame);
        assert!(cam.accepted.is_none());assert_eq!(cam.shown_status,Some(FirstFrame));
        cam.update(&vr,1,Some(a),None,||at(501));assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(a),Some(frame(1,1,at(510))),||at(510));
        assert_eq!(vr.take(),["upload"]);assert_eq!(cam.accepted,Some(at(510)));assert!(cam.shown_status.is_none());
        assert_eq!(vr.last_upload.borrow().as_ref().unwrap().2,[1,2,3,4]);
        cam.update(&vr,1,Some(a),None,||at(1009));assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(a),None,||at(1010));
        assert_eq!(vr.take(),["hide","clear"]);assert!(cam.accepted.is_none());
        cam.update(&vr,1,Some(a),None,||at(1011));
        assert_eq!(vr.take(),["upload","alpha","show"]);assert_status_upload(&vr,ExpiredReceipt);
        cam.update(&vr,1,Some(a),None,||at(1100));assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(a),Some(frame(1,1,at(1100))),||at(1100));
        assert_eq!(vr.take(),["hide","clear"]);assert!(cam.shown_status.is_none());
        cam.update(&vr,1,Some(a),Some(frame(1,2,at(1101))),||at(1101));
        assert_eq!(vr.take(),["upload","alpha","show"]);assert_eq!(cam.accepted,Some(at(1101)));
        cam.update(&vr,1,None,None,||at(1102));assert_eq!(vr.take(),["hide","clear"]);
        assert!(cam.status_canvas.is_none());assert!(cam.shown_status.is_none());
        let b=Scope{epoch:3,enabled:at(1103)};
        cam.update(&vr,1,Some(b),Some(frame(1,3,at(1103))),||at(1103));
        assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(b),None,||at(1602));assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(b),None,||at(1603));assert_status_upload(&vr,FirstFrame);
        assert_eq!(vr.take(),["upload","alpha","show"]);assert_eq!(cam.shown_status,Some(FirstFrame));
        cam.update(&vr,1,Some(Scope{epoch:4,enabled:at(1603)}),None,||at(1603));
        assert_eq!(vr.take(),["hide","clear"]);assert!(cam.shown_status.is_none());
    }

    #[test]
    fn generation_suppression_failure_does_not_skip_real_receipt_high_water(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let vr=Mock::default();let mut cam=CameraTexture::default();let scope=Scope{epoch:1,enabled:t};
        cam.update(&vr,1,Some(scope),Some(frame(1,1,at(100))),||at(100));vr.take();
        // Loss before a new observation, with persistent ClearOverlay failure.
        vr.gen.set(1);vr.fail_clear.set(true);
        cam.update(&vr,1,Some(scope),Some(frame(1,2,at(200))),||at(200));
        assert!(!vr.take().contains(&"upload"));assert!(cam.accepted.is_none());
        assert_eq!((cam.high_sequence,cam.high_received),(2,Some(at(200))));
        // Backend recovery cannot turn an older receipt into a newer image.
        vr.fail_clear.set(false);
        cam.update(&vr,1,Some(scope),Some(frame(1,3,at(150))),||at(201));
        assert!(!vr.take().contains(&"upload"));assert!(cam.accepted.is_none());
        cam.update(&vr,1,Some(scope),Some(frame(1,4,at(201))),||at(201));
        assert!(vr.take().contains(&"show"));assert_eq!(cam.accepted,Some(at(201)));
    }

    #[test]
    fn final_camera_receipt_expiry_retires_only_old_image_and_preserves_high_water(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let vr=Mock::default();let mut cam=CameraTexture::default();let scope=Scope{epoch:1,enabled:t};
        cam.update(&vr,1,Some(scope),Some(frame(1,1,t)),||t);vr.take();
        cam.finish_frame(&vr,1,Some(scope),||at(499));assert!(vr.take().is_empty());
        assert_eq!(cam.accepted,Some(t));
        cam.finish_frame(&vr,1,Some(scope),||at(500));assert_eq!(vr.take(),["hide","clear"]);
        assert!(cam.accepted.is_none()&&cam.shown_status.is_none());assert_eq!(cam.high_sequence,1);
        cam.finish_frame(&vr,1,Some(scope),||at(501));assert!(vr.take().is_empty());
        // Final sweep cannot upload stale or synthetic pixels; next update
        // may show the static reason or a truly new sample.
        cam.update(&vr,1,Some(scope),Some(frame(1,1,at(501))),||at(501));assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(scope),Some(frame(1,2,at(502))),||at(502));assert!(vr.take().contains(&"show"));
        cam.finish_frame(&vr,1,Some(scope),||at(501));assert_eq!(vr.take(),["hide","clear"]);
        assert_eq!(cam.high_sequence,2);assert!(cam.accepted.is_none());
    }

    #[test]
    fn final_static_card_is_scoped_and_reason_transition_never_uploads(){
        use MissingImage::*;
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let vr=Mock::default();let mut cam=CameraTexture::default();let a=Scope{epoch:1,enabled:t};
        cam.update(&vr,1,Some(a),None,||at(500));assert_eq!(cam.shown_status,Some(FirstFrame));vr.take();
        cam.finish_frame(&vr,1,Some(a),||at(2000));assert!(vr.take().is_empty());assert_eq!(cam.shown_status,Some(FirstFrame));
        // A new/disabled enable epoch cannot inherit any prior card, even
        // if the renderer hasn't processed a replacement frame.
        let b=Scope{epoch:3,enabled:at(2000)};
        cam.finish_frame(&vr,1,Some(b),||at(2000));assert_eq!(vr.take(),["hide","clear"]);assert!(cam.shown_status.is_none());
        cam.update(&vr,1,Some(b),Some(frame(3,1,at(2200))),||at(2200));vr.take();
        vr.gen.set(1);cam.sync_generation(&vr,1);vr.take();
        cam.update(&vr,1,Some(b),None,||at(2600));assert_eq!(cam.shown_status,Some(FreshFrame));vr.take();
        cam.finish_frame(&vr,1,Some(b),||at(2699));assert!(vr.take().is_empty());
        cam.finish_frame(&vr,1,Some(b),||at(2700));assert_eq!(vr.take(),["hide","clear"]);
        assert!(cam.shown_status.is_none());
        cam.update(&vr,1,Some(b),None,||at(2701));assert_status_upload(&vr,ExpiredReceipt);vr.take();
        cam.finish_frame(&vr,1,None,||at(2701));assert_eq!(vr.take(),["hide","clear"]);
    }

    #[test]
    fn final_camera_pending_clear_and_gpu_retirement_do_not_revive_pixels(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let vr=Mock::default();let mut cam=CameraTexture::default();let scope=Scope{epoch:1,enabled:t};
        cam.update(&vr,1,Some(scope),Some(frame(1,1,t)),||t);vr.take();
        vr.gen.set(1);vr.fail_clear.set(true);
        cam.finish_frame(&vr,1,Some(scope),||at(1));assert_eq!(vr.take(),["hide","clear"]);
        assert!(cam.accepted.is_none()&&!cam.texture.confirmed_visible(&vr));assert_eq!(cam.high_sequence,1);
        cam.finish_frame(&vr,1,Some(scope),||at(2));assert_eq!(vr.take(),["clear"]);
        vr.fail_clear.set(false);
        cam.finish_frame(&vr,1,Some(scope),||at(3));assert_eq!(vr.take(),["clear"]);
        cam.finish_frame(&vr,1,Some(scope),||at(4));assert!(vr.take().is_empty());
        cam.update(&vr,1,Some(scope),Some(frame(1,2,at(4))),||at(4));
        assert_eq!(vr.take(),["upload","alpha","show"]);
    }

    #[test]
    fn card_cannot_replace_real_texture_until_backend_suppression_succeeds(){
        use MissingImage::*;
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        for pending in ["hide","clear"] {
            let vr=Mock::default();let mut cam=CameraTexture::default();let scope=Scope{epoch:1,enabled:t};
            cam.update(&vr,1,Some(scope),Some(frame(1,1,t)),||t);vr.take();
            vr.fail_on.set(Some(pending));
            cam.update(&vr,1,Some(scope),None,||at(500));assert!(!vr.take().contains(&"upload"));
            cam.update(&vr,1,Some(scope),None,||at(501));assert!(!vr.take().contains(&"upload"));
            assert!(cam.shown_status.is_none());assert!(cam.accepted.is_none());
            assert!(!cam.texture.confirmed_visible(&vr));
            vr.fail_on.set(None);
            cam.update(&vr,1,Some(scope),None,||at(502));
            let calls=vr.take();assert!(calls.iter().position(|&x|x==pending).unwrap()<calls.iter().position(|&x|x=="upload").unwrap());
            assert_status_upload(&vr,ExpiredReceipt);assert_eq!(cam.shown_status,Some(ExpiredReceipt));
        }
    }

    #[test]
    fn card_presentation_failure_or_gpu_loss_rebuilds_only_synthetic_card(){
        use MissingImage::*;
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        for stage in ["upload","alpha","show"]{
            for generation in [false,true]{
                let vr=Mock::default();let mut cam=CameraTexture::default();let scope=Scope{epoch:1,enabled:t};
                if generation{vr.bump_on.set(Some(stage));}else{vr.fail_on.set(Some(stage));}
                cam.update(&vr,1,Some(scope),None,||at(500));
                assert!(cam.shown_status.is_none());assert!(!cam.texture.confirmed_visible(&vr));
                let calls=vr.take();assert!(calls.contains(&"hide")&&calls.contains(&"clear"));
                assert_status_upload(&vr,FirstFrame);
                vr.fail_on.set(None);
                cam.update(&vr,1,Some(scope),None,||at(501));
                assert!(vr.take().contains(&"show"));assert_eq!(cam.shown_status,Some(FirstFrame));
                assert_status_upload(&vr,FirstFrame);
                vr.gen.set(vr.gen.get()+1);
                assert!(cam.sync_generation(&vr,1));
                assert!(cam.shown_status.is_none());assert_eq!(vr.take(),["hide","clear"]);
                cam.update(&vr,1,Some(scope),None,||at(502));
                assert_eq!(vr.take(),["upload","alpha","show"]);assert_status_upload(&vr,FirstFrame);
            }
        }
    }

    #[test]
    fn card_clock_regression_and_reason_expiry_during_actuation_fail_closed(){
        use MissingImage::*;
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        for stage in ["upload","alpha","show"]{
            for regress in [false,true]{
                let vr=Mock::default();let mut cam=CameraTexture::default();let scope=Scope{epoch:1,enabled:t};
                cam.update(&vr,1,Some(scope),Some(frame(1,1,at(200))),||at(200));vr.take();
                vr.gen.set(1);cam.sync_generation(&vr,1);vr.take();
                vr.delay_on.set(Some(stage));
                cam.update(&vr,1,Some(scope),None,||if vr.delay.get()==0{at(600)}else if regress{at(599)}else{at(700)});
                assert!(cam.shown_status.is_none());assert!(cam.accepted.is_none());assert!(!cam.texture.confirmed_visible(&vr));
                let calls=vr.take();assert!(calls.contains(&"hide")&&calls.contains(&"clear"));
                assert_status_upload(&vr,FreshFrame);
                if regress{
                    cam.update(&vr,1,Some(scope),None,||at(599));
                    assert!(!vr.take().contains(&"upload"));assert!(cam.shown_status.is_none());
                }
                cam.update(&vr,1,Some(scope),None,||at(701));
                assert!(vr.take().contains(&"show"));assert_status_upload(&vr,ExpiredReceipt);
                cam.update(&vr,1,None,None,||at(702));assert_eq!(vr.take(),["hide","clear"]);
            }
        }
    }
}
