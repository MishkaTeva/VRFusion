use super::Canvas;

pub(super) use super::texture_backend::TextureBackend;
const PRESENTATION_ABORTED:i32=0x8000_4004u32 as i32;

// Only report an uploaded texture/visibility after OpenVR acknowledges it.
// A failed upload must never leave the old safety information on display.
#[derive(Default)]
pub(super) struct RadarTexture {
    generation: u64,
    uploaded: bool,
    dirty: bool,
    sent_alpha: f32,
    hide_pending: bool,
    clear_pending: bool,
    pub(super) visible: bool,
    pub(super) uploads: u64,
    pub(super) upload_failures: u64,
    pub(super) last_error: i32,
}

impl RadarTexture {
    pub(super) fn invalidate(&mut self) { self.dirty = true; }

    pub(super) fn generation_current(&self,vr:&impl TextureBackend)->bool {
        self.generation==vr.generation()
    }

    // A false value is absence of confirmed current visibility, not proof
    // that the compositor physically hid a surface after a failed call.
    pub(super) fn confirmed_visible(&self,vr:&impl TextureBackend)->bool {
        self.visible&&self.uploaded&&!self.hide_pending&&!self.clear_pending&&self.generation_current(vr)
    }

    pub(super) fn sync_generation(&mut self, vr: &impl TextureBackend, handle: u64)->bool {
        let generation = vr.generation();
        if self.generation == generation { return true; }
        self.generation = generation;
        let had_texture = self.uploaded || self.visible || self.hide_pending || self.clear_pending;
        self.uploaded = false;
        self.dirty = true;
        self.sent_alpha = 0.0;
        if had_texture {
            self.hide_pending=true;self.clear_pending=true;
            return self.suppress_pending(vr,handle);
        }
        true
    }

    fn hide(&mut self, vr: &impl TextureBackend, handle: u64, force: bool) {
        if self.visible || self.hide_pending || force {
            let err = vr.hide(handle);
            if err == 0 && self.generation_current(vr) {
                self.visible = false;
                self.hide_pending = false;
            } else {
                self.last_error = if err!=0{err}else{PRESENTATION_ABORTED};
                self.hide_pending = true;
                // If HideOverlay failed, try alpha zero as a second way to
                // suppress stale content. Keep retrying HideOverlay.
                if vr.alpha(handle, 0.0) == 0 && self.generation_current(vr) { self.sent_alpha = 0.0; }
            }
        }
    }

    fn suppress_pending(&mut self,vr:&impl TextureBackend,handle:u64)->bool {
        if self.hide_pending {self.hide(vr,handle,true);}
        if self.clear_pending {
            let err=vr.clear(handle);
            self.clear_pending=err!=0||!self.generation_current(vr);
            if err!=0{self.last_error=err;}
        }
        if !self.generation_current(vr) {
            self.hide_pending=true;self.clear_pending=true;
            self.last_error=PRESENTATION_ABORTED;
        }
        !self.hide_pending&&!self.clear_pending
    }

    fn fail_closed(&mut self, vr: &impl TextureBackend, handle: u64, error: i32) {
        self.last_error = error;
        self.generation=vr.generation();
        self.uploaded = false;
        self.dirty = true;
        // Release the old texture even if hiding failed. The next update will
        // submit a new complete frame, not rely on an old OpenVR surface.
        self.hide_pending=true;self.clear_pending=true;
        self.suppress_pending(vr,handle);
        self.sent_alpha = 0.0;
    }

    pub(super) fn retire(&mut self,vr:&impl TextureBackend,handle:u64){
        if !self.sync_generation(vr,handle){return;}
        if self.uploaded||self.visible||self.hide_pending||self.clear_pending {
            self.fail_closed(vr,handle,PRESENTATION_ABORTED);
        }
    }

    /// Suppression-only check after the other overlays' potentially blocking
    /// backend work. Never renew a receipt, upload or show a texture here.
    /// False means no confirmed current visibility, not proof of compositor
    /// suppression when Hide/Clear fails.
    pub(super) fn finish_frame(&mut self,vr:&impl TextureBackend,handle:u64,current:impl FnOnce()->bool)->bool{
        if !self.sync_generation(vr,handle){return false;}
        if (self.hide_pending||self.clear_pending)&&!self.suppress_pending(vr,handle){return false;}
        // Sample freshness after any suppression calls; another layer or
        // deferred Hide/Clear may have consumed the remaining receipt time.
        if !current()||!self.generation_current(vr){
            self.retire(vr,handle);return false;
        }
        self.confirmed_visible(vr)
    }

    #[cfg(test)]
    pub(super) fn update(
        &mut self,
        vr: &impl TextureBackend,
        handle: u64,
        alpha: f32,
        canvas: &mut Canvas,
        render: impl FnOnce(&mut Canvas),
    ) {
        self.update_guarded(vr,handle,alpha,canvas,||true,render);
    }

    pub(super) fn update_guarded(
        &mut self,vr:&impl TextureBackend,handle:u64,alpha:f32,canvas:&mut Canvas,
        current:impl FnMut()->bool,render:impl FnOnce(&mut Canvas),
    ){
        self.update_with(vr,handle,alpha,current,|backend,handle,current|{
            render(canvas);
            current().then(||backend.upload(handle,&canvas.buf,canvas.w as u32,canvas.h as u32))
        });
    }

    /// Upload is called only when a new full image is needed. The guard checks
    /// receipt/owner freshness around potentially blocking backend calls.
    pub(super) fn update_with<B:TextureBackend>(
        &mut self,vr:&B,handle:u64,alpha:f32,mut current:impl FnMut()->bool,
        upload:impl FnOnce(&B,u64,&mut dyn FnMut()->bool)->Option<i32>,
    )->bool {
        if !self.sync_generation(vr,handle){return false;}
        if !alpha.is_finite()||!current(){
            self.retire(vr,handle);return false;
        }
        if self.hide_pending||self.clear_pending {
            if !self.suppress_pending(vr,handle){return false;}
        }
        if alpha <= 0.03 {
            self.hide(vr, handle, false);
            if !self.generation_current(vr){self.fail_closed(vr,handle,PRESENTATION_ABORTED);}
            return false;
        }
        if !self.uploaded || self.dirty {
            if !current()||!self.generation_current(vr){self.fail_closed(vr,handle,PRESENTATION_ABORTED);return false;}
            let Some(error)=upload(vr,handle,&mut current) else {
                self.fail_closed(vr,handle,PRESENTATION_ABORTED);return false;
            };
            if error != 0 {
                self.upload_failures += 1;
                self.fail_closed(vr, handle, error);
                return false;
            }
            if !current()||!self.generation_current(vr){self.fail_closed(vr,handle,PRESENTATION_ABORTED);return false;}
            self.uploads += 1;
            self.uploaded = true;
            self.dirty = false;
        }
        if !self.visible || (alpha - self.sent_alpha).abs() >= 0.001 {
            if !current()||!self.generation_current(vr){self.fail_closed(vr,handle,PRESENTATION_ABORTED);return false;}
            let err = vr.alpha(handle, alpha);
            if err != 0 {
                self.fail_closed(vr, handle, err);
                return false;
            }
            if !current()||!self.generation_current(vr){self.fail_closed(vr,handle,PRESENTATION_ABORTED);return false;}
            self.sent_alpha = alpha;
        }
        if !self.visible {
            if !current()||!self.generation_current(vr){self.fail_closed(vr,handle,PRESENTATION_ABORTED);return false;}
            let err = vr.show(handle);
            if err != 0 {
                self.fail_closed(vr, handle, err);
                return false;
            }
            if !current()||!self.generation_current(vr){self.fail_closed(vr,handle,PRESENTATION_ABORTED);return false;}
            self.visible = true;
        }
        if !current()||!self.generation_current(vr){self.fail_closed(vr,handle,PRESENTATION_ABORTED);return false;}
        self.last_error = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Fake {
        events: RefCell<Vec<&'static str>>,
        generation: Cell<u64>,
        upload_error: Cell<i32>,
        hide_error: Cell<i32>,
        show_error: Cell<i32>,
        alpha_error: Cell<i32>,
        clear_error: Cell<i32>,
        bump_on: Cell<Option<&'static str>>,
    }
    impl Fake {
        fn event(&self,name:&'static str){
            self.events.borrow_mut().push(name);
            if self.bump_on.get()==Some(name){
                self.bump_on.set(None);
                self.generation.set(self.generation.get()+1);
            }
        }
    }
    impl TextureBackend for Fake {
        fn generation(&self) -> u64 { self.generation.get() }
        fn upload(&self, _: u64, _: &[u8], _: u32, _: u32) -> i32 {
            self.event("upload"); self.upload_error.get()
        }
        fn alpha(&self, _: u64, _: f32) -> i32 {
            self.event("alpha"); self.alpha_error.get()
        }
        fn show(&self, _: u64) -> i32 {
            self.event("show"); self.show_error.get()
        }
        fn hide(&self, _: u64) -> i32 {
            self.event("hide"); self.hide_error.get()
        }
        fn clear(&self, _: u64) -> i32 {
            self.event("clear"); self.clear_error.get()
        }
    }
    fn tick(s: &mut RadarTexture, fake: &Fake, alpha: f32) -> Vec<&'static str> {
        fake.events.borrow_mut().clear();
        s.update(fake, 1, alpha, &mut Canvas::new(1,1), |_| {});
        fake.events.borrow().clone()
    }

    #[test]
    fn upload_failure_hides_and_retries_without_new_packet() {
        let fake = Fake::default();
        let mut s = RadarTexture::default();
        assert_eq!(tick(&mut s, &fake, 0.9), ["upload", "alpha", "show"]);
        assert!(s.visible);
        s.invalidate();
        fake.upload_error.set(23);
        assert_eq!(tick(&mut s, &fake, 0.9), ["upload", "hide", "clear"]);
        assert!(!s.visible);
        assert_eq!(s.last_error, 23);
        fake.upload_error.set(0);
        assert_eq!(tick(&mut s, &fake, 0.9), ["upload", "alpha", "show"]);
        assert!(s.visible);
        assert_eq!(s.uploads, 2);
        assert_eq!(s.upload_failures, 1);
    }

    #[test]
    fn failed_hide_suppresses_alpha_and_is_retried_before_upload() {
        let fake = Fake::default();
        let mut s = RadarTexture::default();
        tick(&mut s, &fake, 0.9);
        s.invalidate();
        fake.upload_error.set(23);
        fake.hide_error.set(24);
        assert_eq!(tick(&mut s, &fake, 0.9), ["upload", "hide", "alpha", "clear"]);
        assert!(!s.confirmed_visible(&fake));
        assert_eq!(tick(&mut s, &fake, 0.9), ["hide", "alpha"]);
        fake.upload_error.set(0);
        fake.hide_error.set(0);
        assert_eq!(tick(&mut s, &fake, 0.9), ["hide", "upload", "alpha", "show"]);
    }

    #[test]
    fn stale_transition_hidden_content_is_not_reused_when_reshown() {
        let fake = Fake::default();
        let mut s = RadarTexture::default();
        tick(&mut s, &fake, 0.9);
        s.invalidate();
        assert_eq!(tick(&mut s, &fake, 0.0), ["hide"]);
        assert_eq!(tick(&mut s, &fake, 0.9), ["upload", "alpha", "show"]);
        s.invalidate(); // fresh/no-data transition in always mode
        assert_eq!(tick(&mut s, &fake, 0.9), ["upload"]);
    }

    #[test]
    fn generation_reset_invalidates_static_surface_and_retries_after_backoff() {
        let fake = Fake::default();
        let mut first = RadarTexture::default();
        let mut static_hud = RadarTexture::default();
        assert_eq!(tick(&mut first, &fake, 0.9), ["upload", "alpha", "show"]);
        assert_eq!(tick(&mut static_hud, &fake, 0.9), ["upload", "alpha", "show"]);
        assert!(tick(&mut static_hud, &fake, 0.9).is_empty());

        // The first overlay discovers the removed device. The other surface
        // receives no new packet or invalidation, and upload is in backoff.
        fake.generation.set(1);
        fake.upload_error.set(0x887A_0005u32 as i32);
        first.invalidate();
        assert!(!tick(&mut first, &fake, 0.9).is_empty());
        fake.events.borrow_mut().clear();
        static_hud.sync_generation(&fake, 1);
        assert_eq!(*fake.events.borrow(), ["hide", "clear"]);
        assert!(!static_hud.visible);
        assert_eq!(tick(&mut static_hud, &fake, 0.9), ["upload", "hide", "clear"]);
        assert!(!static_hud.visible);

        // A recovered device must get the unchanged image.
        fake.upload_error.set(0);
        assert_eq!(tick(&mut static_hud, &fake, 0.9), ["upload", "alpha", "show"]);
        assert!(static_hud.visible);
        assert_eq!(static_hud.uploads, 2);
    }

    #[test]
    fn failing_show_does_not_confirm_visibility() {
        let fake = Fake::default();
        let mut s = RadarTexture::default();
        fake.show_error.set(12);
        assert_eq!(tick(&mut s, &fake, 0.9), ["upload", "alpha", "show", "hide", "clear"]);
        assert!(!s.visible);
        fake.show_error.set(0);
        assert_eq!(tick(&mut s, &fake, 0.9), ["upload", "alpha", "show"]);
    }

    #[test]
    fn generation_change_during_each_presentation_call_suppresses(){
        for stage in ["upload","alpha","show"]{
            let fake=Fake::default();let mut s=RadarTexture::default();
            fake.bump_on.set(Some(stage));
            let events=tick(&mut s,&fake,0.9);
            assert!(!s.visible,"generation changed in {stage}: {events:?}");
            assert!(events.contains(&"hide")&&events.contains(&"clear"));
            assert!(tick(&mut s,&fake,0.9).contains(&"upload"));
            assert!(s.visible);
        }
    }

    #[test]
    fn failed_clear_after_generation_change_blocks_new_presentation(){
        let fake=Fake::default();let mut s=RadarTexture::default();
        tick(&mut s,&fake,0.9);
        fake.generation.set(1);
        fake.clear_error.set(42);
        let calls=tick(&mut s,&fake,0.9);
        assert!(!calls.contains(&"upload")&&!s.visible);
        assert!(!tick(&mut s,&fake,0.9).contains(&"upload"));
        fake.clear_error.set(0);
        assert!(tick(&mut s,&fake,0.9).contains(&"upload"));
        assert!(s.visible);
    }

    #[test]
    fn final_suppression_retries_pending_hide_clear_without_upload_even_if_current(){
        let fake=Fake::default();let mut s=RadarTexture::default();
        assert_eq!(tick(&mut s,&fake,0.9),["upload","alpha","show"]);
        fake.events.borrow_mut().clear();
        fake.hide_error.set(23);fake.clear_error.set(24);
        assert!(!s.finish_frame(&fake,1,||false));
        assert_eq!(*fake.events.borrow(),["hide","alpha","clear"]);assert!(!s.confirmed_visible(&fake));
        fake.events.borrow_mut().clear();
        // Rechecking a fault is not permission to rebuild an otherwise
        // fresh or static image on this suppression-only path.
        assert!(!s.finish_frame(&fake,1,||true));
        assert_eq!(*fake.events.borrow(),["hide","alpha","clear"]);
        fake.hide_error.set(0);fake.events.borrow_mut().clear();
        assert!(!s.finish_frame(&fake,1,||true));
        assert_eq!(*fake.events.borrow(),["hide","clear"]);
        fake.clear_error.set(0);fake.events.borrow_mut().clear();
        assert!(!s.finish_frame(&fake,1,||true));
        assert_eq!(*fake.events.borrow(),["clear"]);
        fake.events.borrow_mut().clear();
        assert!(!s.finish_frame(&fake,1,||true));assert!(fake.events.borrow().is_empty());
        assert_eq!(s.uploads,1);
        assert_eq!(tick(&mut s,&fake,0.9),["upload","alpha","show"]);
    }

    #[test]
    fn final_generation_change_during_suppression_is_retried_without_confirmation(){
        let fake=Fake::default();let mut s=RadarTexture::default();tick(&mut s,&fake,0.9);
        fake.events.borrow_mut().clear();fake.generation.set(1);fake.bump_on.set(Some("hide"));
        assert!(!s.finish_frame(&fake,1,||true));
        assert_eq!(*fake.events.borrow(),["hide","alpha","clear"]);assert!(!s.confirmed_visible(&fake));
        fake.events.borrow_mut().clear();
        assert!(!s.finish_frame(&fake,1,||true));assert_eq!(*fake.events.borrow(),["hide","clear"]);
        fake.events.borrow_mut().clear();
        assert!(!s.finish_frame(&fake,1,||true));assert!(fake.events.borrow().is_empty());
        assert_eq!(tick(&mut s,&fake,0.9),["upload","alpha","show"]);
    }

    #[test]
    fn stale_radar_after_render_or_backend_call_never_confirms_visibility(){
        let fake=Fake::default();let mut s=RadarTexture::default();
        let current=Cell::new(true);
        s.update_guarded(&fake,1,0.9,&mut Canvas::new(1,1),||current.get(),|_|current.set(false));
        assert_eq!(*fake.events.borrow(),["hide","clear"]); // no stale native upload
        assert!(!s.visible);
        for stage in ["upload","alpha","show"]{
            let fake=Fake::default();let mut s=RadarTexture::default();
            s.update_guarded(&fake,1,0.9,&mut Canvas::new(1,1),
                ||!fake.events.borrow().contains(&stage),|_|{});
            let events=fake.events.borrow();
            assert!(events.contains(&"hide")&&events.contains(&"clear"));
            assert!(!s.visible);
        }
    }
}
