//! Windows selected ADB H2 opaque native session, serialized on one owner
//! thread. Public certificate pin only; Rust owns all identity material.
use crate::{
    selected_adb::{self, Candidate, OwnedSelection, SelectedVideo, Selection},
    video_scope::VideoScope,
    windows_adb_owner::DaemonOwner,
    Identity,
};
use std::{
    ffi::{c_void, OsString},
    io::Write,
    os::windows::ffi::OsStringExt,
    panic::{catch_unwind, AssertUnwindSafe},
    path::PathBuf,
    ptr,
    rc::Rc,
    slice,
    time::Duration,
};

const MAX_IO: usize = 2 * 1024 * 1024 + 16;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SelectedScope {
    attempt: i64,
    revision: i64,
    generation: u64,
    epoch: i64,
    codec: u32,
    width: u32,
    height: u32,
    fps_milli: u32,
}
impl From<SelectedScope> for VideoScope {
    fn from(s: SelectedScope) -> Self {
        Self {
            attempt: s.attempt,
            revision: s.revision,
            generation: s.generation,
            epoch: s.epoch,
            codec: s.codec,
            width: s.width,
            height: s.height,
            fps_milli: s.fps_milli,
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SelectedRoute {
    serial: *const u8,
    serial_len: usize,
    usb: *const u8,
    usb_len: usize,
    transport_id: u64,
    selection_epoch: u64,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SelectedCallbacks {
    context: *mut c_void,
    current: Option<unsafe extern "C" fn(*mut c_void, u64, u64, *const SelectedScope) -> i32>,
    close: Option<unsafe extern "C" fn(*mut c_void)>,
}
struct Owner(SelectedCallbacks);
impl Owner {
    fn valid(c: SelectedCallbacks) -> bool {
        !c.context.is_null() && c.current.is_some() && c.close.is_some()
    }
    fn live(&self, epoch: u64, id: u64, scope: Option<&SelectedScope>) -> bool {
        self.0.current.is_some_and(|f| unsafe {
            f(self.0.context, epoch, id, scope.map_or(ptr::null(), |s| s)) == 1
        })
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        if let Some(close) = self.0.close {
            unsafe { close(self.0.context) }
        }
    }
}

pub struct SelectedHandle {
    daemon: Rc<DaemonOwner>,
    selection: OwnedSelection,
    owner: Rc<Owner>,
    identity: Option<Identity>,
    candidate: Option<Candidate>,
    video: Option<SelectedVideo<'static>>,
    terminal: bool,
}
impl SelectedHandle {
    fn retire(&mut self) {
        self.terminal = true;
        self.identity.take();
        self.candidate.take();
        if let Some(mut v) = self.video.take() {
            v.retire();
        }
    }
    fn prepare(&mut self, ms: u32) -> bool {
        if self.terminal || ms == 0 || self.candidate.is_some() || self.video.is_some() {
            self.retire();
            return false;
        }
        let Some(pc) = self.identity.take() else {
            self.retire();
            return false;
        };
        let selected = self.selection.view();
        let result = selected_adb::prepare_selected_windows(
            pc,
            selected,
            &self.daemon,
            || {
                self.owner
                    .live(selected.selection_epoch, selected.transport_id, None)
                    .then_some(selected)
            },
            Duration::from_millis(u64::from(ms)),
        );
        if let Some(candidate) = result {
            self.candidate = Some(candidate);
            true
        } else {
            self.retire();
            false
        }
    }
    fn open(&mut self, scope: SelectedScope, ms: u32) -> bool {
        if self.terminal || ms == 0 || self.video.is_some() || !VideoScope::from(scope).valid() {
            self.retire();
            return false;
        }
        let Some(candidate) = self.candidate.take() else {
            self.retire();
            return false;
        };
        let selected = self.selection.view();
        let epoch = selected.selection_epoch;
        let id = selected.transport_id;
        let owner = self.owner.clone();
        let current = Rc::new(move || owner.live(epoch, id, Some(&scope)));
        let result = selected_adb::open_selected_video_owned_windows(
            candidate,
            scope.into(),
            self.daemon.clone(),
            current,
            Duration::from_millis(u64::from(ms)),
        );
        if let Some(video) = result {
            self.video = Some(video);
            true
        } else {
            self.retire();
            false
        }
    }
}
fn guarded<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}
fn dec_bytes<'a>(p: *const u8, n: usize) -> Option<&'a str> {
    if p.is_null() || n == 0 || n > 128 {
        return None;
    }
    std::str::from_utf8(unsafe { slice::from_raw_parts(p, n) }).ok()
}

/// Complete callback ownership transfers on entry even if route or
/// executable validation fails. No real ADB command is sent by begin.
#[no_mangle]
pub extern "C" fn h2_selected_begin(
    path: *const u16,
    path_len: usize,
    route: SelectedRoute,
    callbacks: SelectedCallbacks,
) -> *mut SelectedHandle {
    guarded(ptr::null_mut(), || {
        if !Owner::valid(callbacks) {
            return ptr::null_mut();
        }
        let owner = Rc::new(Owner(callbacks));
        if path.is_null() || path_len == 0 || path_len > 32767 {
            return ptr::null_mut();
        }
        let Some(serial) = dec_bytes(route.serial, route.serial_len) else {
            return ptr::null_mut();
        };
        let Some(usb_path) = dec_bytes(route.usb, route.usb_len) else {
            return ptr::null_mut();
        };
        let provisional = Selection {
            serial,
            usb_path,
            transport_id: route.transport_id,
            selection_epoch: route.selection_epoch,
            daemon_epoch: 1,
        };
        if !provisional.valid() || !owner.live(route.selection_epoch, route.transport_id, None) {
            return ptr::null_mut();
        }
        let expected = PathBuf::from(OsString::from_wide(unsafe {
            slice::from_raw_parts(path, path_len)
        }));
        let Some(daemon) = DaemonOwner::acquire(&expected) else {
            return ptr::null_mut();
        };
        let Some(epoch) = daemon.verify(None) else {
            return ptr::null_mut();
        };
        let selected = OwnedSelection::from_selection(Selection {
            daemon_epoch: epoch,
            ..provisional
        });
        let Ok(identity) = Identity::new() else {
            return ptr::null_mut();
        };
        if !owner.live(route.selection_epoch, route.transport_id, None) {
            return ptr::null_mut();
        }
        Box::into_raw(Box::new(SelectedHandle {
            daemon: Rc::new(daemon),
            selection: selected,
            owner,
            identity: Some(identity),
            candidate: None,
            video: None,
            terminal: false,
        }))
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_free(handle: *mut SelectedHandle) {
    guarded((), || {
        if !handle.is_null() {
            let mut h = unsafe { Box::from_raw(handle) };
            h.retire();
        }
    });
}
#[no_mangle]
pub extern "C" fn h2_selected_pin(handle: *const SelectedHandle, out: *mut u8, len: usize) -> i32 {
    guarded(0, || {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return 0;
        };
        if h.terminal || out.is_null() || len != 32 {
            return 0;
        }
        let Some(pin) = h
            .identity
            .as_ref()
            .map(Identity::pin)
            .or_else(|| h.candidate.as_ref().map(Candidate::public_pc_pin))
        else {
            return 0;
        };
        unsafe { ptr::copy_nonoverlapping(pin.as_ptr(), out, 32) };
        1
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_prepare(handle: *mut SelectedHandle, ms: u32) -> i32 {
    guarded(0, || {
        unsafe { handle.as_mut() }.is_some_and(|h| h.prepare(ms)) as i32
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_open(
    handle: *mut SelectedHandle,
    scope: SelectedScope,
    ms: u32,
) -> i32 {
    guarded(0, || {
        unsafe { handle.as_mut() }.is_some_and(|h| h.open(scope, ms)) as i32
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_challenge(
    handle: *const SelectedHandle,
    out: *mut u8,
    len: usize,
) -> i32 {
    guarded(0, || {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return 0;
        };
        let Some(v) = h.video.as_ref() else {
            return 0;
        };
        if h.terminal || out.is_null() || len != 16 {
            return 0;
        }
        unsafe { ptr::copy_nonoverlapping(v.challenge().as_ptr(), out, 16) };
        1
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_current(handle: *mut SelectedHandle) -> i32 {
    guarded(0, || {
        unsafe { handle.as_mut() }
            .and_then(|h| h.video.as_mut())
            .is_some_and(SelectedVideo::is_current) as i32
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_window(handle: *mut SelectedHandle, ms: u32) -> i32 {
    guarded(0, || {
        unsafe { handle.as_mut() }
            .and_then(|h| h.video.as_mut())
            .is_some_and(|v| v.begin_io_window(Duration::from_millis(u64::from(ms)))) as i32
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_write(
    handle: *mut SelectedHandle,
    data: *const u8,
    len: usize,
) -> isize {
    guarded(-1, || {
        if data.is_null() || len == 0 || len > MAX_IO {
            return -1;
        }
        let Some(v) = unsafe { handle.as_mut() }.and_then(|h| h.video.as_mut()) else {
            return -1;
        };
        v.write(unsafe { slice::from_raw_parts(data, len) })
            .ok()
            .filter(|n| *n > 0)
            .map_or(-1, |n| n as isize)
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_poll(
    handle: *mut SelectedHandle,
    data: *mut u8,
    len: usize,
) -> isize {
    guarded(-1, || {
        if data.is_null() || len == 0 || len > MAX_IO {
            return -1;
        }
        let Some(v) = unsafe { handle.as_mut() }.and_then(|h| h.video.as_mut()) else {
            return -1;
        };
        match v.poll_read(unsafe { slice::from_raw_parts_mut(data, len) }) {
            Ok(None) => 0,
            Ok(Some(n)) if n > 0 => n as isize,
            _ => -1,
        }
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_flush(handle: *mut SelectedHandle) -> i32 {
    guarded(0, || {
        unsafe { handle.as_mut() }
            .and_then(|h| h.video.as_mut())
            .is_some_and(|v| v.flush().is_ok()) as i32
    })
}
#[no_mangle]
pub extern "C" fn h2_selected_retire(handle: *mut SelectedHandle) {
    guarded((), || {
        if let Some(h) = unsafe { handle.as_mut() } {
            h.retire();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_begin_never_touches_adb_and_releases_owned_callback() {
        let mut closed = 0u32;
        unsafe extern "C" fn close(ctx: *mut c_void) {
            *ctx.cast::<u32>() += 1;
        }
        unsafe extern "C" fn live(_: *mut c_void, _: u64, _: u64, _: *const SelectedScope) -> i32 {
            panic!("invalid route must not query owner")
        }
        let cb = SelectedCallbacks {
            context: (&mut closed as *mut u32).cast(),
            current: Some(live),
            close: Some(close),
        };
        let route = SelectedRoute {
            serial: ptr::null(),
            serial_len: 0,
            usb: ptr::null(),
            usb_len: 0,
            transport_id: 0,
            selection_epoch: 0,
        };
        assert!(h2_selected_begin(ptr::null(), 0, route, cb).is_null());
        assert_eq!(closed, 1);
        assert_eq!(h2_selected_prepare(ptr::null_mut(), 10), 0);
        assert_eq!(h2_selected_poll(ptr::null_mut(), ptr::null_mut(), 0), -1);
        h2_selected_free(ptr::null_mut());
    }
}
