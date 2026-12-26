use super::Canvas;

pub(super) trait TextureBackend {
    fn generation(&self) -> u64 { 0 }
    fn upload(&self, handle: u64, rgba: &[u8], w: u32, h: u32) -> i32;
    fn alpha(&self, handle: u64, value: f32) -> i32;
    fn show(&self, handle: u64) -> i32;
    fn hide(&self, handle: u64) -> i32;
    fn clear(&self, handle: u64) -> i32;
}

// Only report an uploaded texture/visibility after OpenVR acknowledges it.
// A failed upload must never leave the old safety information on display.
#[derive(Default)]
pub(super) struct RadarTexture {
    generation: u64,
    uploaded: bool,
    dirty: bool,
    sent_alpha: f32,
    hide_pending: bool,
    pub(super) visible: bool,
    pub(super) uploads: u64,
    pub(super) upload_failures: u64,
    pub(super) last_error: i32,
}

impl RadarTexture {
    pub(super) fn invalidate(&mut self) { self.dirty = true; }

    pub(super) fn sync_generation(&mut self, vr: &impl TextureBackend, handle: u64) {
        let generation = vr.generation();
        if self.generation == generation { return; }
        self.generation = generation;
        let had_texture = self.uploaded || self.visible || self.hide_pending;
        self.uploaded = false;
        self.dirty = true;
        self.sent_alpha = 0.0;
        if had_texture {
            self.hide(vr, handle, true);
            let error = vr.clear(handle);
            if error != 0 { self.last_error = error; }
        }
    }

    fn hide(&mut self, vr: &impl TextureBackend, handle: u64, force: bool) {
        if self.visible || self.hide_pending || force {
            let err = vr.hide(handle);
            if err == 0 {
                self.visible = false;
                self.hide_pending = false;
            } else {
                self.last_error = err;
                self.hide_pending = true;
                // If HideOverlay failed, try alpha zero as a second way to
                // suppress stale content. Keep retrying HideOverlay.
                if vr.alpha(handle, 0.0) == 0 { self.sent_alpha = 0.0; }
            }
        }
    }

    fn fail_closed(&mut self, vr: &impl TextureBackend, handle: u64, error: i32) {
        self.last_error = error;
        self.uploaded = false;
        self.dirty = true;
        self.hide(vr, handle, true);
        // Release the old texture even if hiding failed. The next update will
        // submit a new complete frame, not rely on an old OpenVR surface.
        let err = vr.clear(handle);
        if err != 0 { self.last_error = err; }
        self.sent_alpha = 0.0;
    }

    pub(super) fn update(
        &mut self,
        vr: &impl TextureBackend,
        handle: u64,
        alpha: f32,
        canvas: &mut Canvas,
        render: impl FnOnce(&mut Canvas),
    ) {
        self.sync_generation(vr, handle);
        if alpha <= 0.03 {
            self.hide(vr, handle, false);
            return;
        }

        if self.hide_pending {
            self.hide(vr, handle, false);
            if self.hide_pending { return; }
        }

        if !self.uploaded || self.dirty {
            render(canvas);
            let error = vr.upload(handle, &canvas.buf, canvas.w as u32, canvas.h as u32);
            if error != 0 {
                self.upload_failures += 1;
                self.generation = vr.generation();
                self.fail_closed(vr, handle, error);
                return;
            }
            self.uploads += 1;
            self.uploaded = true;
            self.dirty = false;
        }
        if !self.visible || (alpha - self.sent_alpha).abs() >= 0.001 {
            let err = vr.alpha(handle, alpha);
            if err != 0 {
                self.fail_closed(vr, handle, err);
                return;
            }
            self.sent_alpha = alpha;
        }
        if !self.visible {
            let err = vr.show(handle);
            if err != 0 {
                self.fail_closed(vr, handle, err);
                return;
            }
            self.visible = true;
        }
        self.last_error = 0;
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
    }
    impl TextureBackend for Fake {
        fn generation(&self) -> u64 { self.generation.get() }
        fn upload(&self, _: u64, _: &[u8], _: u32, _: u32) -> i32 {
            self.events.borrow_mut().push("upload"); self.upload_error.get()
        }
        fn alpha(&self, _: u64, _: f32) -> i32 {
            self.events.borrow_mut().push("alpha"); self.alpha_error.get()
        }
        fn show(&self, _: u64) -> i32 {
            self.events.borrow_mut().push("show"); self.show_error.get()
        }
        fn hide(&self, _: u64) -> i32 {
            self.events.borrow_mut().push("hide"); self.hide_error.get()
        }
        fn clear(&self, _: u64) -> i32 {
            self.events.borrow_mut().push("clear"); 0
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
}
