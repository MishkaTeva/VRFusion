use std::ffi::{c_void, CString};
use std::net::UdpSocket;
use std::thread;
use std::time::{Duration, Instant};

mod software_blend;
mod hud_text;
mod hud_notice;
mod hud_evidence;
mod radar_status;
mod radar;
mod texture_backend;
mod radar_texture;
mod camera_texture;
mod camera_status;
mod menu_client;
mod menu_panel;
mod companion_client;
mod reading_lock;
mod reading_pose;
// No capture/receipt transport exists yet. The preview adapter only accepts
// explicit in-process evidence from a future authorized calibration caller.
#[allow(dead_code)]
mod silhouette_preview;
// H5 integration seam (remains inactive until openvr_capi.h sort-order slots,
// authenticated turn/session inputs, and live SteamVR draw-order proof exist).
#[allow(dead_code)]
mod comfort_vignette;
mod gpu_texture;
use gpu_texture::{is_device_removed_hr, GpuTextures};
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use radar_texture::{RadarTexture, TextureBackend};
use radar::{decode_vfrd, VFRadarPacket, camera_frame_current, floor_ring, has_current_radar, lowest_hand, map_grid_pixel, measured_hands, nearest_obstacle_cell, tracked_radar_head, read_current_camera_frame, set_camera_enabled, current_frame_grid, RADAR_MAX_AGE};

const HUD_W: usize = 340;
const HUD_H: usize = 260;
const CAM_W: usize = 640;
const CAM_H: usize = 480;
const CAM_FRAME_BYTES: usize = CAM_W * CAM_H * 4;
const GPU_RETRY_BACKOFF: Duration = Duration::from_secs(2);
const E_FAIL_HR: i32 = 0x8000_4005u32 as i32;

fn smooth_alpha(current: f32, target: f32) -> f32 {
    let next = current + (target - current) * 0.22;
    if (target - next).abs() < 0.005 { target } else { next }
}

// Bound each drain independently so a busy local sender cannot keep the
// render/camera/freshness loop stuck in recv_from indefinitely.
const MAX_COMMAND_DATAGRAMS_PER_FRAME: usize=32;
const MAX_RADAR_DATAGRAMS_PER_FRAME: usize=64;
const COMMAND_DATAGRAM_CAPACITY: usize=256;

fn control_datagram(bytes:&[u8])->Option<&str>{
    // A full receive buffer may be truncated on some platforms; never accept
    // it as an ordinary short command. Keep existing surrounding whitespace.
    if bytes.is_empty()||bytes.len()>=COMMAND_DATAGRAM_CAPACITY{return None;}
    let cmd=std::str::from_utf8(bytes).ok()?.trim();
    (!cmd.is_empty()).then_some(cmd)
}
fn frame_drain_budget(limit:usize)->std::ops::Range<usize>{0..limit}

fn parse_alert_distance(value: &str) -> Option<f32> {
    let distance = value.parse::<f32>().ok()?;
    distance.is_finite().then(|| distance.clamp(0.10, 2.00))
}

// ─────────────────────────────────────────────────────────────────────
//  Windows Dynamic Loading FFI (kernel32.dll) -> openvr_api.dll
// ─────────────────────────────────────────────────────────────────────
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryA(lpLibFileName: *const u8) -> *mut c_void;
    fn LoadLibraryExW(lpLibFileName: *const u16, hFile: *mut c_void, dwFlags: u32) -> *mut c_void;
    fn GetProcAddress(hModule: *mut c_void, lpProcName: *const u8) -> *mut c_void;
    fn FreeLibrary(hModule: *mut c_void) -> i32;
}

struct Dll(*mut c_void);

impl Dll {
    fn load_path(path: &Path) -> Option<Self> {
        if !path.is_absolute() || !path.is_file() { return None; }
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // Search only this absolute DLL's directory and System32 for dependencies.
        let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800) };
        (!module.is_null()).then_some(Self(module))
    }

    fn load_fallback() -> Option<Self> {
        let module = unsafe { LoadLibraryA(c"openvr_api.dll".as_ptr().cast()) };
        (!module.is_null()).then_some(Self(module))
    }

    unsafe fn symbol<T: Copy>(&self, name: &[u8]) -> Option<T> {
        address_as(GetProcAddress(self.0, name.as_ptr()))
    }
}

impl Drop for Dll {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0); }
    }
}

unsafe fn address_as<T: Copy>(ptr: *const c_void) -> Option<T> {
    (!ptr.is_null() && std::mem::size_of::<T>() == std::mem::size_of_val(&ptr))
        .then(|| std::mem::transmute_copy(&ptr))
}

unsafe fn vtable_slot<T: Copy>(table: *const *mut c_void, idx: usize) -> Option<T> {
    address_as(*table.add(idx))
}

fn load_openvr_dll() -> Option<Dll> {
    let mut registered = String::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if let Ok(file) = std::fs::File::open(PathBuf::from(local).join(r"openvr\openvrpaths.vrpath")) {
            let _ = file.take(16 * 1024).read_to_string(&mut registered);
        }
    }
    let from_paths = runtime_roots(&registered)
        .into_iter()
        .chain(std::env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join(r"Steam\steamapps\common\SteamVR")))
        .find_map(|root| {
            Dll::load_path(&root.join(r"bin\win64\openvr_api.dll"))
                .or_else(|| Dll::load_path(&root.join(r"bin\vrwebhelper\win64\openvr_api.dll")))
        });
    from_paths.or_else(Dll::load_fallback)
}

// Only Valve's runtime array, never app registrations, user profiles, or other fields.
fn runtime_roots(json: &str) -> Vec<PathBuf> {
    let Some(mut array) = json.split_once(r#""runtime""#).and_then(|(_, s)| {
        s.trim_start().strip_prefix(':')?.trim_start().strip_prefix('[')
    }) else { return Vec::new() };
    let mut roots = Vec::new();
    for _ in 0..16 {
        let Some((value, tail)) = quoted_path(array.trim_start()) else { break };
        let bytes = value.as_bytes();
        // OpenVR runtime is local; don't load from UNC/pipes or search a relative path.
        if bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':') {
            let path = PathBuf::from(value);
            if path.is_absolute() { roots.push(path); }
        }
        let Some(next) = tail.trim_start().strip_prefix(',') else { break };
        array = next;
    }
    roots
}

fn quoted_path(text: &str) -> Option<(String, &str)> {
    let text = text.strip_prefix('"')?;
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((value, &text[i + 1..])),
            '\\' => match chars.next()?.1 {
                c @ ('\\' | '"' | '/') => value.push(c),
                _ => return None,
            },
            c if !c.is_control() => value.push(c),
            _ => return None,
        }
    }
    None
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HmdMatrix34 {
    m: [[f32; 4]; 3],
}

type FnVRInitInternal = unsafe extern "C" fn(*mut i32, i32) -> usize;
type FnVRShutdownInternal = unsafe extern "C" fn();
type FnVRGetGenericInterface = unsafe extern "C" fn(*const u8, *mut i32) -> *const *mut c_void;

// Exact FnTable:IVROverlay_028 slots (verified from openvr_capi.h)
type FnCreateOverlay = unsafe extern "C" fn(*const u8, *const u8, *mut u64) -> i32;
type FnDestroyOverlay = unsafe extern "C" fn(u64) -> i32;
type FnSetOverlayAlpha = unsafe extern "C" fn(u64, f32) -> i32;
type FnSetOverlayWidthInMeters = unsafe extern "C" fn(u64, f32) -> i32;
type FnSetOverlayTransformAbsolute = unsafe extern "C" fn(u64, i32, *const HmdMatrix34) -> i32;
type FnSetOverlayTransformTrackedDeviceRelative = unsafe extern "C" fn(u64, u32, *const HmdMatrix34) -> i32;
type FnShowOverlay = unsafe extern "C" fn(u64) -> i32;
type FnHideOverlay = unsafe extern "C" fn(u64) -> i32;
type FnClearOverlayTexture = unsafe extern "C" fn(u64) -> i32;
// OpenVR's Texture_t, matching the bundled IVROverlay_028 header.
#[repr(C)]
struct VrTexture {
    handle: *mut c_void,
    texture_type: i32,
    color_space: i32,
}
type FnSetOverlayTexture = unsafe extern "C" fn(u64, *const VrTexture) -> i32;

struct VrOverlayApi {
    _dll: Dll,
    shutdown: FnVRShutdownInternal,
    fn_create: FnCreateOverlay,
    fn_destroy: FnDestroyOverlay,
    fn_set_alpha: FnSetOverlayAlpha,
    fn_set_width: FnSetOverlayWidthInMeters,
    fn_set_transform_abs: FnSetOverlayTransformAbsolute,
    fn_set_transform_rel: FnSetOverlayTransformTrackedDeviceRelative,
    fn_show: FnShowOverlay,
    fn_hide: FnHideOverlay,
    fn_set_texture: FnSetOverlayTexture,
    fn_clear_texture: FnClearOverlayTexture,
    gpu: RefCell<Option<GpuTextures>>,
    gpu_retry_at: Cell<Option<Instant>>,
    gpu_last_error: Cell<i32>,
    gpu_generation: Cell<u64>,
}

impl VrOverlayApi {
    fn init() -> Option<Self> {
        let dll = load_openvr_dll()?;
        unsafe {
            let vr_init: FnVRInitInternal = dll.symbol(b"VR_InitInternal\0")?;
            let vr_shut: FnVRShutdownInternal = dll.symbol(b"VR_ShutdownInternal\0")?;
            let vr_get: FnVRGetGenericInterface = dll.symbol(b"VR_GetGenericInterface\0")?;

            let mut err = 0i32;
            // VRApplication_Overlay = 2
            let _token = vr_init(&mut err, 2);
            if err != 0 {
                return None;
            }

            let iface = vr_get(c"FnTable:IVROverlay_028".as_ptr().cast(), &mut err);
            let slots = if !iface.is_null() && err == 0 {
                (|| {
                    Some((
                        vtable_slot(iface, 1)?,
                        vtable_slot(iface, 3)?,
                        vtable_slot(iface, 16)?,
                        vtable_slot(iface, 22)?,
                        vtable_slot(iface, 33)?,
                        vtable_slot(iface, 35)?,
                        vtable_slot(iface, 43)?,
                        vtable_slot(iface, 44)?,
                        vtable_slot(iface, 60)?,
                        vtable_slot(iface, 61)?,
                    ))
                })()
            } else {
                None
            };
            let Some((
                fn_create,
                fn_destroy,
                fn_set_alpha,
                fn_set_width,
                fn_set_transform_abs,
                fn_set_transform_rel,
                fn_show,
                fn_hide,
                fn_set_texture,
                fn_clear_texture,
            )) = slots else {
                vr_shut();
                return None;
            };

            Some(Self {
                _dll: dll,
                shutdown: vr_shut,
                fn_create,
                fn_destroy,
                fn_set_alpha,
                fn_set_width,
                fn_set_transform_abs,
                fn_set_transform_rel,
                fn_show,
                fn_hide,
                fn_set_texture,
                fn_clear_texture,
                gpu: RefCell::new(None),
                gpu_retry_at: Cell::new(None),
                gpu_last_error: Cell::new(E_FAIL_HR),
                gpu_generation: Cell::new(0),
            })
        }
    }

    fn create_overlay(&self, key: &str, name: &str) -> Option<u64> {
        let c_key = CString::new(key).ok()?;
        let c_name = CString::new(name).ok()?;
        let mut handle = 0u64;
        unsafe {
            if (self.fn_create)(c_key.as_ptr() as *const u8, c_name.as_ptr() as *const u8, &mut handle) == 0 {
                Some(handle)
            } else {
                None
            }
        }
    }

    fn destroy_overlay(&self, handle: u64) {
        unsafe { (self.fn_destroy)(handle); }
    }

    fn set_alpha(&self, handle: u64, alpha: f32) -> i32 {
        unsafe { (self.fn_set_alpha)(handle, alpha) }
    }

    fn set_width(&self, handle: u64, width_m: f32) {
        unsafe { (self.fn_set_width)(handle, width_m); }
    }

    fn set_transform_absolute(&self, handle: u64, origin: i32, mat: &HmdMatrix34) {
        unsafe { (self.fn_set_transform_abs)(handle, origin, mat as *const HmdMatrix34); }
    }

    fn set_transform_device_relative(&self, handle: u64, dev_idx: u32, mat: &HmdMatrix34) {
        unsafe { (self.fn_set_transform_rel)(handle, dev_idx, mat as *const HmdMatrix34); }
    }

    fn show(&self, handle: u64) -> i32 {
        unsafe { (self.fn_show)(handle) }
    }

    fn hide(&self, handle: u64) -> i32 {
        unsafe { (self.fn_hide)(handle) }
    }

}

impl TextureBackend for VrOverlayApi {
    fn generation(&self) -> u64 { self.gpu_generation.get() }
    fn upload(&self, handle: u64, rgba: &[u8], w: u32, h: u32) -> i32 {
        let mut gpu = self.gpu.borrow_mut();
        if gpu.is_none() {
            if self.gpu_retry_at.get().is_some_and(|until| Instant::now() < until) {
                return self.gpu_last_error.get();
            }
            match GpuTextures::new() {
                Ok(created) => {
                    *gpu = Some(created);
                    self.gpu_retry_at.set(None);
                }
                Err(err) => {
                    let code = err.code().0;
                    self.gpu_last_error.set(code);
                    self.gpu_retry_at.set(Some(Instant::now() + GPU_RETRY_BACKOFF));
                    return code;
                }
            }
        }
        let Some(dev) = gpu.as_mut() else { return E_FAIL_HR; };
        match dev.update(handle, rgba, w, h) {
            Ok(raw) => {
                let texture = VrTexture { handle: raw, texture_type: 0, color_space: 1 };
                unsafe { (self.fn_set_texture)(handle, &texture) }
            }
            Err(err) => {
                let code = err.code().0;
                self.gpu_last_error.set(code);
                if is_device_removed_hr(code) {
                    *gpu = None;
                    self.gpu_generation.set(self.gpu_generation.get().wrapping_add(1));
                    self.gpu_retry_at.set(Some(Instant::now() + GPU_RETRY_BACKOFF));
                }
                code
            }
        }
    }
    fn alpha(&self, handle: u64, alpha: f32) -> i32 { self.set_alpha(handle, alpha) }
    fn show(&self, handle: u64) -> i32 { VrOverlayApi::show(self, handle) }
    fn hide(&self, handle: u64) -> i32 { VrOverlayApi::hide(self, handle) }
    fn clear(&self, handle: u64) -> i32 {
        unsafe { (self.fn_clear_texture)(handle) }
    }
}

impl Drop for VrOverlayApi {
    fn drop(&mut self) {
        drop(self.gpu.get_mut().take());
        unsafe { (self.shutdown)(); }
    }
}

// ─────────────────────────────────────────────────────────────────────
//  Minimal 2D RGBA Software Renderer + 5x7 Bitmap Font
// ─────────────────────────────────────────────────────────────────────
struct Canvas {
    w: usize,
    h: usize,
    buf: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self { w, h, buf: vec![0; w * h * 4] }
    }

    fn clear(&mut self, r: u8, g: u8, b: u8, a: u8) {
        if r == 0 && g == 0 && b == 0 && a == 0 {
            self.buf.fill(0);
            return;
        }
        for px in self.buf.chunks_exact_mut(4) {
            px[0] = r; px[1] = g; px[2] = b; px[3] = a;
        }
    }

    #[inline]
    fn blend_px(&mut self, x: isize, y: isize, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.w as isize || y >= self.h as isize {
            return;
        }
        let idx = ((y as usize) * self.w + (x as usize)) * 4;
        let dst = [self.buf[idx], self.buf[idx+1], self.buf[idx+2], self.buf[idx+3]];
        self.buf[idx..idx+4].copy_from_slice(&software_blend::source_over([r,g,b,a], dst));
    }

    fn fill_rect(&mut self, x0: isize, y0: isize, rw: isize, rh: isize, r: u8, g: u8, b: u8, a: u8) {
        if rw <= 0 || rh <= 0 || a == 0 {
            return;
        }
        let x_start = x0.max(0) as usize;
        let y_start = y0.max(0) as usize;
        let x_end = x0.saturating_add(rw).min(self.w as isize).max(0) as usize;
        let y_end = y0.saturating_add(rh).min(self.h as isize).max(0) as usize;
        if x_start >= x_end || y_start >= y_end {
            return;
        }
        if a == 255 {
            let pixel = [r, g, b, 255];
            for y in y_start..y_end {
                let row_start = (y * self.w + x_start) * 4;
                let row_end = (y * self.w + x_end) * 4;
                for px in self.buf[row_start..row_end].chunks_exact_mut(4) {
                    px.copy_from_slice(&pixel);
                }
            }
            return;
        }
        let mut blend = software_blend::RectBlend::new([r,g,b,a]);
        for y in y_start..y_end {
            let row_start = (y * self.w + x_start) * 4;
            let row_end = (y * self.w + x_end) * 4;
            blend.row(&mut self.buf[row_start..row_end]);
        }
    }

    fn fill_circle(&mut self, cx: isize, cy: isize, rad: isize, r: u8, g: u8, b: u8, a: u8) {
        let r2 = rad * rad;
        for dy in -rad..=rad {
            for dx in -rad..=rad {
                if dx * dx + dy * dy <= r2 {
                    self.blend_px(cx + dx, cy + dy, r, g, b, a);
                }
            }
        }
    }

    fn stroke_circle(&mut self, cx: isize, cy: isize, rad: isize, thick: isize, r: u8, g: u8, b: u8, a: u8) {
        let outer = rad * rad;
        let inner = (rad - thick).max(0) * (rad - thick).max(0);
        for dy in -rad..=rad {
            for dx in -rad..=rad {
                let d2 = dx * dx + dy * dy;
                if d2 <= outer && d2 >= inner {
                    self.blend_px(cx + dx, cy + dy, r, g, b, a);
                }
            }
        }
    }

    fn draw_char(&mut self, x: isize, y: isize, ch: char, scale: isize, r: u8, g: u8, b: u8, a: u8) {
        let glyph: [u8; 5] = match ch.to_ascii_uppercase() {
            '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
            '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
            '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
            '3' => [0x21, 0x41, 0x45, 0x4B, 0x31],
            '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
            '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
            '6' => [0x3C, 0x4A, 0x49, 0x49, 0x30],
            '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
            '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
            '9' => [0x06, 0x49, 0x49, 0x29, 0x1E],
            'A' => [0x7E, 0x11, 0x11, 0x11, 0x7E],
            'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
            'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
            'D' => [0x7F, 0x41, 0x41, 0x22, 0x1C],
            'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
            'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
            'G' => [0x3E, 0x41, 0x49, 0x49, 0x7A],
            'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
            'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
            'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
            'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
            'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
            'M' => [0x7F, 0x02, 0x0C, 0x02, 0x7F],
            'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
            'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
            'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
            'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
            'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
            'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
            'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
            'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
            'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
            'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
            'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
            'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
            'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
            '.' => [0x00, 0x60, 0x60, 0x00, 0x00],
            ':' => [0x00, 0x36, 0x36, 0x00, 0x00],
            '-' => [0x08, 0x08, 0x08, 0x08, 0x08],
            '+' => [0x08, 0x08, 0x3E, 0x08, 0x08],
            '/' => [0x20, 0x10, 0x08, 0x04, 0x02],
            '(' => [0x00, 0x1C, 0x22, 0x41, 0x00],
            ')' => [0x00, 0x41, 0x22, 0x1C, 0x00],
            '!' => [0x00, 0x00, 0x5F, 0x00, 0x00],
            _   => [0x00, 0x00, 0x00, 0x00, 0x00],
        };
        for (col, bits) in glyph.iter().enumerate() {
            for row in 0..7 {
                if (bits >> row) & 1 != 0 {
                    self.fill_rect(
                        x + col as isize * scale,
                        y + row as isize * scale,
                        scale,
                        scale,
                        r, g, b, a,
                    );
                }
            }
        }
    }

    fn draw_text(&mut self, mut x: isize, y: isize, text: &str, scale: isize, r: u8, g: u8, b: u8, a: u8) {
        for ch in text.chars() {
            self.draw_char(x, y, ch, scale, r, g, b, a);
            x += 6 * scale;
        }
    }
}

fn render_floor_grid(c: &mut Canvas, pkt: Option<&VFRadarPacket>, alert_dist: f32) {
    c.clear(0, 0, 0, 0);
    let w = c.w as isize;
    let h = c.h as isize;

    // Subtle holographic floor grid (8x8 cells = 4m x 4m)
    if w >= 2 && h >= 2 {
        for i in 0..=8 {
            let x = (i * (w / 8)).min(w - 2);
            let y = (i * (h / 8)).min(h - 2);
            c.fill_rect(x, 0, 2, h, 0, 210, 255, 70);
            c.fill_rect(0, y, w, 2, 0, 210, 255, 70);
        }
    }

    let Some(pkt) = pkt else { return };

    // Draw Kinect 64x64 real-world floor & obstacle cells (exact 4m x 4m square)
    let cw = (w / 64).max(1);
    let ch = (h / 64).max(1);
    for gz in 0..64 {
        for gx in 0..64 {
            let val = pkt.grid[gz * 64 + gx];
            if val == 1 {
                c.fill_rect(gx as isize * cw, gz as isize * ch, cw, ch, 0, 180, 220, 32);
            } else if val > 1 {
                let intensity = (val.saturating_sub(80) as f32 / 175.0).clamp(0.2, 1.0);
                let r = (255.0 * intensity) as u8;
                let g = (180.0 * (1.0 - intensity * 0.7)) as u8;
                c.fill_rect(gx as isize * cw, gz as isize * ch, cw, ch, r, g, 30, 185);
            }
        }
    }

    // User safety ring around Head XZ (exact 4m x 4m -> [-2.0, +2.0])
    // C2/F5: sparse/invalid occupancy draws amber (Unknown), never green clear.
    if let Some((ux, uz, _)) = floor_ring(pkt.head_x, pkt.head_z, pkt.min_obs_dist, alert_dist, w, h) {
        let alert_r = (alert_dist * 64.0).round().clamp(10.0, 120.0) as isize;
        match hud_notice::grid_safety(&pkt.grid, pkt.min_obs_dist, alert_dist) {
            hud_notice::GridSafety::NearObstacle => {
                c.stroke_circle(ux, uz, alert_r, 3, 255, 65, 65, 220);
            }
            hud_notice::GridSafety::MeasuredClear => {
                c.stroke_circle(ux, uz, (alert_r - 8).max(8), 2, 0, 240, 180, 160);
            }
            hud_notice::GridSafety::Unknown => {
                c.stroke_circle(ux, uz, (alert_r - 8).max(8), 2, 255, 195, 90, 170);
            }
        }
    }
}

// Mark only the confirmed occupied cell, not a physical direction or
// calibrated distance to the head. Clip the reticle to the map rectangle
// so an edge measurement cannot spill into labels or telemetry.
fn render_nearest_reticle(c:&mut Canvas,rx0:isize,ry0:isize,gx:usize,gz:usize){
    let cx=rx0+gx as isize*3+1;
    let cy=ry0+gz as isize*3+1;
    for dy in -8isize..=8 {
        for dx in -8isize..=8 {
            let px=cx+dx;let py=cy+dy;
            if !(rx0..rx0+192).contains(&px)||!(ry0..ry0+192).contains(&py){continue;}
            let radius=dx.abs().max(dy.abs());
            // Square corner brackets with a dark outline, leaving the
            // actual colored obstacle cell/hand/head marker visible.
            if (5..=8).contains(&radius)&&dx.abs().min(dy.abs())>=3 {
                let rgb=if (6..=7).contains(&radius){(255,232,140)}else{(6,10,16)};
                c.blend_px(px,py,rgb.0,rgb.1,rgb.2,255);
            }
        }
    }
}

fn render_radar_hud(c: &mut Canvas, pkt: &VFRadarPacket, alert_dist: f32) {
    c.clear(14, 17, 26, 220);
    let w = c.w as isize;
    let h = c.h as isize;

    let min_obs = (0.0..10.0).contains(&{pkt.min_obs_dist}).then_some(pkt.min_obs_dist);
    let floor_y = (-9.99..=9.99).contains(&{pkt.floor_y}).then_some(pkt.floor_y);
    let tilt_deg = (-99.0..=99.0).contains(&{pkt.tilt_deg}).then_some(pkt.tilt_deg);

    let zone = hud_notice::grid_safety(&pkt.grid, pkt.min_obs_dist, alert_dist);
    let warn = zone == hud_notice::GridSafety::NearObstacle;
    let border_col = match zone {
        hud_notice::GridSafety::NearObstacle => (255,70,70),
        hud_notice::GridSafety::Unknown => (255,195,90),
        hud_notice::GridSafety::MeasuredClear => (0,210,255),
    };
    c.fill_rect(0, 0, w, 3, border_col.0, border_col.1, border_col.2, 255);
    c.fill_rect(0, h - 3, w, 3, border_col.0, border_col.1, border_col.2, 255);
    c.fill_rect(0, 0, 3, h, border_col.0, border_col.1, border_col.2, 255);
    c.fill_rect(w - 3, 0, 3, h, border_col.0, border_col.1, border_col.2, 255);

    // Header
    if warn {
        c.fill_rect(3, 3, w - 6, 28, 170, 25, 25, 230);
        let msg = hud_text::object_near(pkt.min_obs_dist);
        c.draw_text(12, 10, &msg, 2, 255, 255, 255, 255);
    } else if zone == hud_notice::GridSafety::Unknown {
        c.fill_rect(3, 3, w - 6, 28, 70, 50, 15, 230);
        c.draw_text(12, 10, hud_text::unknown_map(radar_status::unknown_map(pkt.min_obs_dist,alert_dist)), 2, 255, 195, 90, 255);
    } else {
        c.fill_rect(3, 3, w - 6, 28, 20, 35, 55, 230);
        c.draw_text(12, 10, hud_text::RADAR_TITLE, 2, 0, 230, 255, 255);
    }

    // Radar map area: x=10..202 (192px), y=38..230 (192px) -> 3x scale of 64x64 (4m x 4m)
    let rx0 = 10isize;
    let ry0 = 38isize;
    c.fill_rect(rx0, ry0, 192, 192, 8, 10, 16, 255);
    for gz in 0..64 {
        for gx in 0..64 {
            let val = pkt.grid[gz * 64 + gx];
            if val == 1 {
                c.fill_rect(rx0 + gx as isize * 3, ry0 + gz as isize * 3, 3, 3, 20, 65, 85, 160);
            } else if val > 1 {
                let intensity = (val.saturating_sub(80) as f32 / 175.0).clamp(0.25, 1.0);
                let r = (255.0 * intensity) as u8;
                let g = (190.0 * (1.0 - intensity * 0.7)) as u8;
                c.fill_rect(rx0 + gx as isize * 3, ry0 + gz as isize * 3, 3, 3, r, g, 35, 245);
            }
        }
    }

    // Head & Hands on radar (exact 4m x 4m)
    let map_pt = |px: f32, pz: f32| -> Option<(isize, isize)> {
        Some((rx0+map_grid_pixel(px,192)?,ry0+map_grid_pixel(pz,192)?))
    };
    let hands = measured_hands(pkt);
    for [x, _, z] in hands.into_iter().flatten() {
        if let Some((px,pz))=map_pt(x,z){c.fill_circle(px,pz,4,0,240,120,255);}
    }
    if tracked_radar_head(pkt){
        if let Some((hx,hz))=map_pt(pkt.head_x,pkt.head_z){c.fill_circle(hx,hz,6,0,220,255,255);}
    }

    let nearest=nearest_obstacle_cell(pkt);
    if let Some((gx,gz))=nearest {render_nearest_reticle(c,rx0,ry0,gx,gz);}

    // Right column telemetry
    let tx = 212isize;
    let obs_str = hud_text::obstacle(min_obs);
    let flr_str = hud_text::height(floor_y);
    let tlt_str = hud_text::tilt(tilt_deg);
    let kin_reported=tracked_radar_head(pkt);
    let imu_reported=pkt.imu_alive==1;
    let kin_str = hud_text::kinect(kin_reported);
    let imu_str = hud_text::imu(imu_reported);

    c.draw_text(tx, 44, &obs_str, 2, if warn { 255 } else { 220 }, if warn { 90 } else { 240 }, 90, 255);
    c.draw_text(tx, 68, &flr_str, 2, 180, 230, 255, 255);
    c.draw_text(tx, 92, &tlt_str, 2, 180, 230, 255, 255);
    c.draw_text(tx, 124, kin_str, 2, if kin_reported { 0 } else { 180 }, 240, 140, 255);
    c.draw_text(tx, 148, imu_str, 2, if imu_reported { 0 } else { 180 }, 240, 140, 255);

    // A visible packet heartbeat distinguishes a stationary room from a
    // stopped overlay. Keep it compact in the existing telemetry column.
    let seq = pkt.seq;
    c.draw_text(tx, 172, &format!("SEQ:{:04}", seq % 10000), 2, 140, 180, 210, 255);
    let target_color=if nearest.is_some(){(255,232,140)}else{(145,165,185)};
    c.draw_text(tx,196,hud_text::target(nearest.is_some()),2,target_color.0,target_color.1,target_color.2,255);
    c.draw_text(tx,216,hud_text::MAP_ONLY,2,145,165,185,255);

    // Floor proximity bar at bottom
    let min_hand_y = lowest_hand(hands);
    let floor_warn = min_hand_y.is_some_and(|y| y < 0.35);
    let flr_msg = hud_text::hand(min_hand_y, floor_warn);
    c.draw_text(12, 238, &flr_msg, 2, if floor_warn { 255 } else { 140 }, if floor_warn { 190 } else { 210 }, 120, 255);
}

/// No map, ring, obstacle distance, pose marker or clear judgement without
/// radar evidence. Only a fresh independent hand coordinate can fill one row.
fn render_partial_hud(c:&mut Canvas,availability:radar_status::Availability,hand_y:Option<f32>){
    c.clear(14,17,26,220);
    c.draw_text(12,12,hud_text::RADAR_TITLE,2,0,230,255,255);
    c.draw_text(12,44,hud_text::RADAR_NO_DATA,2,255,195,90,255);
    let (reason,hint)=hud_text::partial_reason(availability);
    c.draw_text(12,76,reason,2,255,195,90,255);
    c.draw_text(12,100,hint,2,140,180,210,255);
    c.draw_text(12,132,hud_text::RADAR_UNKNOWN_NOT_SAFE,2,255,195,90,255);
    // Head/stale/waiting causes cannot carry a valid hand receipt. Retain
    // separately measured hands only with current tracking and missing map.
    if matches!(availability,radar_status::Availability::GridMissing|radar_status::Availability::DistanceInvalid) {
        if let Some(y)=hand_y.filter(|v|v.is_finite()&&v.abs()<=10.0){
            c.draw_text(12,176,hud_text::HAND_REPORTED,2,140,180,210,255);
            let near=y<0.35;
            c.draw_text(12,208,&hud_text::hand(Some(y),near),2,if near{255}else{140},if near{190}else{210},120,255);
        }
    }
}

// End-of-frame suppression, after sibling/menu work. Each surface samples
// the clock anew, including after any pending backend suppression. These are
// local receipt deadlines, not a hard-realtime guarantee if OpenVR blocks.
fn radar_receipt_current(received:Instant,now:Instant)->bool{
    now.checked_duration_since(received).is_some_and(|age|age<RADAR_MAX_AGE)
}
struct DataFrameEvidence{
    floor_requires_receipt:bool,
    hud_requires_receipt:bool,
    radar_received:Instant,
    camera_scope:Option<camera_texture::Scope>,
}
fn finish_data_surfaces(
    vr:&impl TextureBackend,
    mut floor:Option<(u64,&mut RadarTexture)>,
    mut hud:Option<(u64,&mut RadarTexture)>,
    mut camera:Option<(u64,&mut camera_texture::CameraTexture)>,
    evidence:DataFrameEvidence,
    mut clock:impl FnMut()->Instant,
){
    let(mut check_floor,mut check_hud,mut check_camera)=(floor.is_some(),hud.is_some(),camera.is_some());
    // If a *later* suppression call consumed time, recheck only the
    // still-confirmed surfaces. Each changing pass removes at least one of
    // three handles; no upload or repeated failed Hide/Clear in this sweep.
    for _ in 0..3{
        let before=(check_floor,check_hud,check_camera);
        if check_floor{
            let(handle,texture)=floor.as_mut().expect("floor selected");
            check_floor=texture.finish_frame(vr,*handle,||!evidence.floor_requires_receipt||radar_receipt_current(evidence.radar_received,clock()));
        }
        if check_hud{
            let(handle,texture)=hud.as_mut().expect("HUD selected");
            check_hud=texture.finish_frame(vr,*handle,||!evidence.hud_requires_receipt||radar_receipt_current(evidence.radar_received,clock()));
        }
        if check_camera{
            let(handle,texture)=camera.as_mut().expect("camera selected");
            check_camera=texture.finish_frame(vr,*handle,evidence.camera_scope,&mut clock);
        }
        if before==(check_floor,check_hud,check_camera)||!(check_floor||check_hud||check_camera){break;}
    }
}

fn main() {
    use std::fs::OpenOptions;
    use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};

    let menu_config=match menu_client::Config::parse(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(c)=>c,Err(())=>{eprintln!("[VRFusion Overlay] Invalid view menu arguments");return;}
    };
    // Consumed only by an explicitly selected companion port; no challenge
    // is logged, placed in command-line arguments, or inherited by children.
    let raw_companion=std::env::var("VRFUSION_F1_CHALLENGE").ok();
    std::env::remove_var("VRFUSION_F1_CHALLENGE");
    let companion_token=if menu_config.is_some_and(|c|c.companion_port.is_some()){
        let Some(token)=raw_companion.and_then(|s|companion_client::challenge(&s))else{eprintln!("[VRFusion Overlay] Invalid companion authorization");return;};Some(token)
    }else{None};
    println!("[VRFusion Overlay] Starting Rust VR Safety & HUD Overlay...");

    // Wait for SteamVR to be ready (retry OpenVR init cleanly)
    let vr = loop {
        if let Some(api) = VrOverlayApi::init() {
            break api;
        }
        thread::sleep(Duration::from_secs(2));
    };
    println!("[VRFusion Overlay] Connected to SteamVR IVROverlay_028!");

    let floor_handle = vr.create_overlay("vrfusion.floor_grid", hud_text::FLOOR_OVERLAY_NAME);
    let hud_handle = vr.create_overlay("vrfusion.radar_hud", hud_text::RADAR_OVERLAY_NAME);
    let cam_handle = vr.create_overlay("vrfusion.kinect_cam", hud_text::CAMERA_OVERLAY_NAME);

    if let Some(h) = floor_handle {
        vr.set_width(h, 4.0);
        // Lie flat on Kinect's real floor (y = 0.01m), facing upward (+Y)
        let floor_mat = HmdMatrix34 {
            m: [
                [1.0,  0.0, 0.0, 0.0],
                [0.0,  0.0, 1.0, 0.01],
                [0.0, -1.0, 0.0, 0.0],
            ],
        };
        // TrackingUniverseRawAndUncalibrated = 2 -> matches driver_vrfusion raw Kinect coordinates 1:1
        vr.set_transform_absolute(h, 2, &floor_mat);
        vr.set_alpha(h, 0.0);
        vr.hide(h);
    }

    if let Some(h) = hud_handle {
        vr.set_width(h, 0.42);
        // Attach to HMD (device 0) slightly below-left of center so it doesn't block main view
        let hud_mat = HmdMatrix34 {
            m: [
                [1.0, 0.0, 0.0, -0.26],
                [0.0, 1.0, 0.0, -0.20],
                [0.0, 0.0, 1.0, -1.05],
            ],
        };
        vr.set_transform_device_relative(h, 0, &hud_mat);
        vr.set_alpha(h, 0.0);
        vr.hide(h);
    }

    if let Some(h) = cam_handle {
        vr.set_width(h, 0.52);
        // Attach to HMD (device 0) slightly right of center for Kinect passthrough view
        let cam_mat = HmdMatrix34 {
            m: [
                [1.0, 0.0, 0.0,  0.26],
                [0.0, 1.0, 0.0, -0.10],
                [0.0, 0.0, 1.0, -1.05],
            ],
        };
        vr.set_transform_device_relative(h, 0, &cam_mat);
        vr.set_alpha(h, 0.95);
        vr.hide(h);
    }

    let destroy_all = |vr: &VrOverlayApi| {
        if let Some(h) = floor_handle { vr.destroy_overlay(h); }
        if let Some(h) = hud_handle { vr.destroy_overlay(h); }
        if let Some(h) = cam_handle { vr.destroy_overlay(h); }
    };

    let radar_sock = match UdpSocket::bind("127.0.0.1:9556") {
        Ok(sock) => sock,
        Err(err) => {
            eprintln!("[VRFusion Overlay] Failed to bind 127.0.0.1:9556: {err}");
            destroy_all(&vr);
            return;
        }
    };
    if let Err(err)=radar_sock.set_nonblocking(true){
        eprintln!("[VRFusion Overlay] Radar socket cannot use nonblocking I/O: {err}");
        destroy_all(&vr);return;
    }

    let cmd_sock = match UdpSocket::bind("127.0.0.1:9557") {
        Ok(sock) => sock,
        Err(err) => {
            eprintln!("[VRFusion Overlay] Failed to bind 127.0.0.1:9557: {err}");
            destroy_all(&vr);
            return;
        }
    };
    if let Err(err)=cmd_sock.set_nonblocking(true){
        eprintln!("[VRFusion Overlay] Command socket cannot use nonblocking I/O: {err}");
        destroy_all(&vr);return;
    }

    // Shared Kinect Camera frame buffer (640x480 RGBA), allocated lazily when enabled.
    let cam_vr_enabled = Arc::new(AtomicU64::new(0));
    let cam_frame = Arc::new(Mutex::new((Vec::<u8>::new(), 0u64, None::<Instant>, 0u64)));
    {
        let cam_enabled_bg = Arc::clone(&cam_vr_enabled);
        let cam_frame_bg = Arc::clone(&cam_frame);
        thread::spawn(move || {
            let mut local_buf = Vec::<u8>::new();
            loop {
                let epoch = cam_enabled_bg.load(Ordering::Acquire);
                if epoch & 1 == 0 {
                    if !local_buf.is_empty() {
                        local_buf = Vec::new();
                    }
                    thread::sleep(Duration::from_millis(150));
                    continue;
                }
                if local_buf.len() != CAM_FRAME_BYTES {
                    local_buf.resize(CAM_FRAME_BYTES, 0);
                }
                match OpenOptions::new().read(true).open(r"\\.\pipe\vrfusion_kinect_cam") {
                    Ok(mut pipe) => {
                        // The driver can send its last buffered frame on a new pipe.
                        // Wait for a subsequent frame before making the camera visible.
                        match read_current_camera_frame(&mut pipe, &mut local_buf, &cam_enabled_bg, epoch, Instant::now) {
                            Ok(Some(_)) => {},
                            Ok(None) => continue,
                            Err(_) => {
                                thread::sleep(Duration::from_millis(200));
                                continue;
                            }
                        }
                        while cam_enabled_bg.load(Ordering::Acquire) == epoch {
                            if local_buf.len() != CAM_FRAME_BYTES {
                                local_buf.resize(CAM_FRAME_BYTES, 0);
                            }
                            let captured = match read_current_camera_frame(&mut pipe, &mut local_buf, &cam_enabled_bg, epoch, Instant::now) {
                                Ok(Some(captured)) => captured,
                                Ok(None) => break,
                                Err(_) => {
                                    thread::sleep(Duration::from_millis(200));
                                    break;
                                }
                            };
                            if let Ok(mut guard) = cam_frame_bg.lock() {
                                if cam_enabled_bg.load(Ordering::Acquire) != epoch { break; }
                                if guard.0.len() != CAM_FRAME_BYTES {
                                    guard.0 = std::mem::take(&mut local_buf);
                                } else {
                                    std::mem::swap(&mut guard.0, &mut local_buf);
                                }
                                guard.1 = guard.1.wrapping_add(1);
                                guard.2 = Some(captured);
                                guard.3 = epoch;
                            }
                        }
                    }
                    Err(_) => thread::sleep(Duration::from_millis(250)),
                }
            }
        });
    }

    // Modes: 0=Off, 1=Auto on proximity, 2=Always On
    let mut radar_mode: u8 = 1;
    let mut floor_mode: u8 = 1;
    let mut alert_dist: f32 = 0.85;

    let mut pkt: VFRadarPacket = unsafe { std::mem::zeroed() };
    pkt.min_obs_dist = 99.0;
    pkt.floor_y = 1.65;
    let mut previous_grid = [0u8; 64 * 64];
    let mut previous_ring = None;
    let mut previous_zone = hud_notice::GridSafety::Unknown;

    let mut floor_canvas = Canvas::new(256, 256);
    let mut hud_canvas = Canvas::new(HUD_W, HUD_H);
    let mut floor_alpha: f32 = 0.0;
    let mut hud_alpha: f32 = 0.0;
    let mut floor_texture = RadarTexture::default();
    let mut hud_texture = RadarTexture::default();
    let mut proximity = hud_evidence::ProximityChannels::default();
    let mut radar_notice = hud_notice::RadarLossNotice::default();
    let start = Instant::now();
    let mut last_cam_seq: u64 = 0;
    let mut camera_texture = camera_texture::CameraTexture::default();
    let mut cam_enabled_since = None;
    let mut camera_upload = Vec::<u8>::new();
    let mut last_packet_time = Instant::now() - Duration::from_secs(10);
    let mut has_current_grid = false;
    let mut packet_count = 0u64;
    let mut rejected_packets = 0u64;
    let mut previous_live = false;
    let mut previous_hud=radar_status::Presentation::default();
    let mut raw_buf = [0u8; 4608];
    let mut cmd_buf = [0u8; COMMAND_DATAGRAM_CAPACITY];
    let mut menu=menu_config.and_then(|config|menu_panel::Panel::start(&vr,config,companion_token));
    if menu_config.is_some()&&menu.is_none(){eprintln!("[VRFusion Overlay] View-only menu unavailable; ordinary overlays remain active");}

    loop {
        // 1. Process UDP control commands from Control Center
        let mut alert_distance_changed = false;
        for _ in frame_drain_budget(MAX_COMMAND_DATAGRAMS_PER_FRAME) {
            let Ok((n,src))=cmd_sock.recv_from(&mut cmd_buf) else{break;};
            let Some(cmd)=control_datagram(&cmd_buf[..n]) else{continue;};
            if cmd == "PING" {
                let cv = (cam_vr_enabled.load(Ordering::Acquire) & 1) as u8;
                let seq = pkt.seq;
                let obs = pkt.min_obs_dist;
                let age = last_packet_time.elapsed();
                let live = has_current_radar(age, tracked_radar_head(&pkt), has_current_grid, pkt.min_obs_dist);
                let mut resp = format!("OVERLAY_OK;RADAR={};FLOOR={};CAM_VR={};DIST={:.2};PKTS={};REJECT={};SEQ={};AGE_MS={};GPU=1;LIVE={};GRID={};TRACK={};OBS={:.2};HUD_OK={};HUD_FAIL={};HUD_ERR={};HUD_VIS={};FLOOR_OK={};FLOOR_FAIL={};FLOOR_ERR={};FLOOR_VIS={}",
                    radar_mode, floor_mode, cv, alert_dist, packet_count, rejected_packets, seq,
                    age.as_millis(), u8::from(live), u8::from(has_current_grid && age < RADAR_MAX_AGE), u8::from(tracked_radar_head(&pkt)), obs,
                    hud_texture.uploads, hud_texture.upload_failures, hud_texture.last_error, u8::from(hud_texture.confirmed_visible(&vr)),
                    floor_texture.uploads, floor_texture.upload_failures, floor_texture.last_error, u8::from(floor_texture.confirmed_visible(&vr)));
                if menu_config.is_some_and(|c|c.companion_port.is_some()){resp.push_str(";F1_POINTER=");resp.push_str(menu.as_ref().map_or("retired",menu_panel::Panel::companion_status));}
                if menu_config.is_some_and(|c|c.reading){resp.push_str(";T5_READ=");resp.push_str(menu.as_ref().map_or("retired",menu_panel::Panel::reading_status));}
                if menu_config.is_some(){resp.push_str(";C5_MENU=");resp.push_str(menu.as_ref().map_or("retired",menu_panel::Panel::status));}
                cmd_sock.send_to(resp.as_bytes(), src).ok();
            } else if let Some(v) = cmd.strip_prefix("RADAR_MODE=") {
                if let Ok(m) = v.parse::<u8>() {
                    let mode=m.min(2);
                    if mode!=radar_mode { radar_notice.reset(); }
                    radar_mode=mode;
                }
            } else if let Some(v) = cmd.strip_prefix("FLOOR_MODE=") {
                if let Ok(m) = v.parse::<u8>() { floor_mode = m.min(2); }
            } else if let Some(v) = cmd.strip_prefix("CAM_VR=") {
                if let Ok(c) = v.parse::<u8>() {
                    if c != 0 && cam_enabled_since.is_none() {
                        cam_enabled_since = Some(Instant::now());
                    }
                    set_camera_enabled(&cam_vr_enabled, c != 0);
                    if c == 0 {
                        cam_enabled_since = None;
                        camera_upload = Vec::new();
                        if let Ok(mut guard) = cam_frame.lock() {
                            guard.0 = Vec::new();
                            guard.2 = None;
                            guard.3 = 0;
                        }
                    }
                }
            } else if let Some(v) = cmd.strip_prefix("ALERT_DIST=") {
                if let Some(d) = parse_alert_distance(v) {
                    alert_distance_changed |= d != alert_dist;
                    alert_dist = d;
                }
            } else if cmd == "QUIT" {
                if let Some(panel)=menu.take(){let _=panel.close(&vr);}
                destroy_all(&vr);
                return;
            }
        }

        // Update Kinect Camera VR Overlay (real image or synthetic no-image card;
        // fail-closed on upload/show/hide errors).
        if let Some(h) = cam_handle {
            let mut upload = None;
            if let Some(enabled) = cam_enabled_since {
                if let Ok(mut guard) = cam_frame.try_lock() {
                    if guard.0.len() == CAM_FRAME_BYTES
                        && guard.1 != last_cam_seq
                        && guard.3 == cam_vr_enabled.load(Ordering::Acquire)
                        && guard.2.is_some_and(|captured| camera_frame_current(captured, enabled, Instant::now()))
                    {
                        if camera_upload.len() != CAM_FRAME_BYTES {
                            camera_upload = std::mem::take(&mut guard.0);
                        } else {
                            std::mem::swap(&mut guard.0, &mut camera_upload);
                        }
                        last_cam_seq = guard.1;
                        upload = guard.2.map(|received|(received,guard.3));
                    }
                }
            }
            // Do not hold the camera mailbox lock during OpenVR calls.
            let scope=cam_enabled_since.map(|enabled|camera_texture::Scope{
                epoch:cam_vr_enabled.load(Ordering::Acquire),enabled,
            });
            let frame=upload.map(|(received,epoch)|camera_texture::Frame{
                epoch,sequence:last_cam_seq,received,pixels:&camera_upload,
                width:CAM_W as u32,height:CAM_H as u32,
            });
            camera_texture.update(&vr,h,scope,frame,Instant::now);
        }

        // 2. Drain latest VFRadarPacket on port 9556
        let mut got_pkt = false;
        for _ in frame_drain_budget(MAX_RADAR_DATAGRAMS_PER_FRAME) {
            let Ok((n,_))=radar_sock.recv_from(&mut raw_buf) else{break;};
            if let Some(next) = raw_buf.get(..n).and_then(decode_vfrd) {
                let age = last_packet_time.elapsed();
                if !next.accepts_after(pkt.seq, age) { rejected_packets += 1; continue; }
                let now = Instant::now();
                has_current_grid = next.grid.iter().any(|&v| v != 0);
                let evidence=hud_evidence::Evidence::observe(&next,Duration::ZERO,has_current_grid);
                if age>=RADAR_MAX_AGE{proximity.reset();}
                radar_notice.observe_drained_packet(evidence.radar_live,age>=RADAR_MAX_AGE);
                proximity.observe_drained_packet(evidence,evidence.radar_live&&next.min_obs_dist<alert_dist);
                packet_count += 1;
                pkt = next;
                got_pkt = true;
                last_packet_time = now;
            } else {
                rejected_packets += 1;
            }
        }

        let packet_age = last_packet_time.elapsed();
        let evidence=hud_evidence::Evidence::observe(&pkt,packet_age,has_current_grid);
        let radar_live=evidence.radar_live;
        let raw_near_obs = radar_live && pkt.min_obs_dist < alert_dist;
        if alert_distance_changed { proximity.reset_obstacle(); }
        let auto=proximity.update(start.elapsed(),evidence,got_pkt,raw_near_obs);

        let target_floor_alpha = match floor_mode {
            2 => 0.85,
            1 if auto.floor => 0.85,
            _ => 0.0,
        };
        // Auto mode can explain a previously measured radar becoming unavailable.
        // This is a local P0 availability notice, not an obstacle/safety inference.
        // A fresh hand coordinate can remain visible separately; an unknown
        // occupancy grid is never presented as measured/cleared space.
        let notice = radar_notice.update(start.elapsed(), radar_mode==1, radar_live,
            got_pkt && radar_live);
        let target_hud_alpha = hud_notice::radar_hud_target(radar_mode, auto.hud, notice);

        floor_alpha = smooth_alpha(floor_alpha, target_floor_alpha);
        hud_alpha = smooth_alpha(hud_alpha, target_hud_alpha);

        let live_changed = previous_live != radar_live;
        previous_live = radar_live;
        let hud_content=evidence.content();
        let hud=radar_status::Presentation{availability:radar_status::Availability::observe(&pkt,packet_age,packet_count!=0,has_current_grid),content:hud_content};
        let hud_changed=hud.changed_from(previous_hud,got_pkt);
        previous_hud=hud;
        if !radar_live {
            // Never fade an expired radar surface for automatic/off modes.
            if target_floor_alpha == 0.0 { floor_alpha = 0.0; }
            if target_hud_alpha == 0.0 && !hud_content.requires_receipt() { hud_alpha = 0.0; }
        }
        let mut render_pkt = pkt;
        // VFRD has no coordinate-frame identity. Never merge cells from
        // earlier accepted packets (mirror/recenter/floor projection may change).
        render_pkt.grid = current_frame_grid(&pkt, radar_live);
        let grid_changed = render_pkt.grid != previous_grid;
        let ring = if radar_live {
            floor_ring(pkt.head_x, pkt.head_z, pkt.min_obs_dist, alert_dist,
                       floor_canvas.w as isize, floor_canvas.h as isize)
        } else { None };
        let zone = if radar_live { hud_notice::grid_safety(&render_pkt.grid, render_pkt.min_obs_dist, alert_dist) } else { hud_notice::GridSafety::Unknown };
        let floor_changed = live_changed || grid_changed || alert_distance_changed || ring != previous_ring || zone != previous_zone;
        previous_grid = render_pkt.grid;
        previous_ring = ring;
        previous_zone = zone;
        if let Some(h) = floor_handle {
            if floor_changed { floor_texture.invalidate(); }
            floor_texture.update_guarded(&vr, h, floor_alpha, &mut floor_canvas,
                || !radar_live||radar_receipt_current(last_packet_time,Instant::now()), |canvas| {
                render_floor_grid(canvas, radar_live.then_some(&render_pkt), alert_dist);
            });
        }
        if let Some(h) = hud_handle {
            if hud_changed || grid_changed || alert_distance_changed { hud_texture.invalidate(); }
            hud_texture.update_guarded(&vr, h, hud_alpha, &mut hud_canvas,
                || !hud.requires_receipt()||radar_receipt_current(last_packet_time,Instant::now()), |hud_canvas| {
                if radar_live {
                    render_radar_hud(hud_canvas, &render_pkt, alert_dist);
                } else {
                    render_partial_hud(hud_canvas,hud.availability,evidence.hand_y);
                }
            });
        }

        // Retain the pre-menu GPU barrier: an earlier overlay may already
        // have discovered a lost shared device, before menu work starts.
        if let Some(h) = floor_handle { floor_texture.sync_generation(&vr, h); }
        if let Some(h) = hud_handle { hud_texture.sync_generation(&vr, h); }
        if let Some(h)=cam_handle{camera_texture.sync_generation(&vr,h);}
        if menu.as_mut().is_some_and(|panel|!panel.tick(&vr)){
            if let Some(panel)=menu.take(){if !panel.close(&vr){destroy_all(&vr);return;}}
            eprintln!("[VRFusion Overlay] View-only menu retired; explicit new session required");
        }

        // A later HUD/menu backend call may block past an earlier layer's
        // receipt deadline, or menu itself may discover a GPU reset. Never
        // sleep with a known expired presentation; this sweep never uploads.
        finish_data_surfaces(&vr,
            floor_handle.map(|h|(h,&mut floor_texture)),
            hud_handle.map(|h|(h,&mut hud_texture)),
            cam_handle.map(|h|(h,&mut camera_texture)),
            DataFrameEvidence{
                floor_requires_receipt:radar_live,hud_requires_receipt:hud.requires_receipt(),
                radar_received:last_packet_time,
                camera_scope:cam_enabled_since.map(|enabled|camera_texture::Scope{
                    epoch:cam_vr_enabled.load(Ordering::Acquire),enabled,
                }),
            },Instant::now);

        thread::sleep(Duration::from_millis(33));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SweepMock{
        now:Cell<Instant>,generation:Cell<u64>,
        events:RefCell<Vec<(u64,&'static str)>>,
        delay:Cell<Option<(u64,&'static str,Duration)>>,
    }
    impl SweepMock{
        fn new(now:Instant)->Self{Self{now:Cell::new(now),generation:Cell::new(0),events:RefCell::new(Vec::new()),delay:Cell::new(None)}}
        fn call(&self,h:u64,op:&'static str)->i32{
            self.events.borrow_mut().push((h,op));
            if let Some((handle,stage,delay))=self.delay.get(){
                if h==handle&&op==stage{self.now.set(self.now.get()+delay);self.delay.set(None);}
            }
            0
        }
        fn take(&self)->Vec<(u64,&'static str)>{std::mem::take(&mut *self.events.borrow_mut())}
    }
    impl TextureBackend for SweepMock{
        fn generation(&self)->u64{self.generation.get()}
        fn upload(&self,h:u64,_:&[u8],_:u32,_:u32)->i32{self.call(h,"upload")}
        fn alpha(&self,h:u64,_:f32)->i32{self.call(h,"alpha")}
        fn show(&self,h:u64)->i32{self.call(h,"show")}
        fn hide(&self,h:u64)->i32{self.call(h,"hide")}
        fn clear(&self,h:u64)->i32{self.call(h,"clear")}
    }
    fn prime_radar_surface(vr:&SweepMock,h:u64)->RadarTexture{
        let mut texture=RadarTexture::default();
        texture.update_guarded(vr,h,0.9,&mut Canvas::new(1,1),||true,|_|{});
        assert!(texture.confirmed_visible(vr));texture
    }
    fn prime_camera_surface(vr:&SweepMock,scope:camera_texture::Scope)->camera_texture::CameraTexture{
        let mut texture=camera_texture::CameraTexture::default();
        texture.update(vr,3,Some(scope),Some(camera_texture::Frame{
            epoch:scope.epoch,sequence:1,received:vr.now.get(),pixels:&[1,2,3,4],width:1,height:1,
        }),||vr.now.get());
        texture
    }

    #[test]
    fn final_data_sweep_retires_camera_and_radar_at_their_exact_boundaries_after_menu(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let vr=SweepMock::new(t);let scope=camera_texture::Scope{epoch:1,enabled:t};
        let(mut floor,mut hud,mut camera)=(prime_radar_surface(&vr,1),prime_radar_surface(&vr,2),prime_camera_surface(&vr,scope));
        vr.take();
        assert!(radar_receipt_current(t,at(999)));assert!(!radar_receipt_current(t,at(1000)));
        assert!(!radar_receipt_current(at(1),t));
        for (now,expected) in [
            (499,vec![]),(500,vec![(3,"hide"),(3,"clear")]),(999,vec![]),
            (1000,vec![(1,"hide"),(1,"clear"),(2,"hide"),(2,"clear")]),(1001,vec![]),
        ]{
            // A sibling/menu call consumed time after these earlier surfaces
            // were admitted. The actual shared final helper must not upload.
            vr.now.set(at(now));
            finish_data_surfaces(&vr,Some((1,&mut floor)),Some((2,&mut hud)),Some((3,&mut camera)),
                DataFrameEvidence{floor_requires_receipt:true,hud_requires_receipt:true,radar_received:t,camera_scope:Some(scope)},||vr.now.get());
            assert_eq!(vr.take(),expected);
        }
        assert!(!floor.confirmed_visible(&vr)&&!hud.confirmed_visible(&vr));
    }

    #[test]
    fn final_data_sweep_samples_clock_after_sibling_suppression_and_keeps_static_hud(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let vr=SweepMock::new(t);let scope=camera_texture::Scope{epoch:1,enabled:t};
        let(mut floor,mut hud)=(prime_radar_surface(&vr,1),prime_radar_surface(&vr,2));
        vr.now.set(at(700));let mut camera=prime_camera_surface(&vr,scope);vr.take();
        vr.now.set(at(1000)); // camera still <500 ms old before floor Hide
        vr.delay.set(Some((1,"hide",Duration::from_millis(200))));
        finish_data_surfaces(&vr,Some((1,&mut floor)),Some((2,&mut hud)),Some((3,&mut camera)),
            DataFrameEvidence{floor_requires_receipt:true,hud_requires_receipt:false,radar_received:t,camera_scope:Some(scope)},||vr.now.get());
        assert_eq!(vr.take(),[(1,"hide"),(1,"clear"),(3,"hide"),(3,"clear")]);
        assert!(hud.confirmed_visible(&vr));assert_eq!(vr.now.get(),at(1200));
        // A later menu-discovered GPU generation loss also retires a
        // truthful static card, with no implicit re-upload in this sweep.
        vr.generation.set(1);
        finish_data_surfaces(&vr,Some((1,&mut floor)),Some((2,&mut hud)),Some((3,&mut camera)),
            DataFrameEvidence{floor_requires_receipt:true,hud_requires_receipt:false,radar_received:t,camera_scope:Some(scope)},||vr.now.get());
        assert_eq!(vr.take(),[(2,"hide"),(2,"clear")]);assert!(!hud.confirmed_visible(&vr));
    }

    #[test]
    fn final_data_sweep_rechecks_earlier_radar_when_last_camera_suppression_blocks(){
        let t=Instant::now();let at=|ms|t+Duration::from_millis(ms);
        let vr=SweepMock::new(t);let scope=camera_texture::Scope{epoch:1,enabled:t};
        let mut camera=prime_camera_surface(&vr,scope);
        vr.now.set(at(400));
        let(mut floor,mut hud)=(prime_radar_surface(&vr,1),prime_radar_surface(&vr,2));vr.take();
        // Radar is still fresh on the first checks, but the last camera's
        // Hide consumes the remaining receipt time. The bounded second
        // pass must suppress earlier surfaces, not wait for next tick.
        vr.now.set(at(900));vr.delay.set(Some((3,"hide",Duration::from_millis(500))));
        finish_data_surfaces(&vr,Some((1,&mut floor)),Some((2,&mut hud)),Some((3,&mut camera)),
            DataFrameEvidence{floor_requires_receipt:true,hud_requires_receipt:true,radar_received:at(400),camera_scope:Some(scope)},||vr.now.get());
        assert_eq!(vr.take(),[(3,"hide"),(3,"clear"),(1,"hide"),(1,"clear"),(2,"hide"),(2,"clear")]);
        assert!(!floor.confirmed_visible(&vr)&&!hud.confirmed_visible(&vr));
    }

    #[test]
    fn final_data_sweep_suppresses_every_current_surface_on_menu_gpu_loss(){
        let t=Instant::now();let vr=SweepMock::new(t);let scope=camera_texture::Scope{epoch:1,enabled:t};
        let(mut floor,mut hud,mut camera)=(prime_radar_surface(&vr,1),prime_radar_surface(&vr,2),prime_camera_surface(&vr,scope));
        vr.take();vr.generation.set(1);
        finish_data_surfaces(&vr,Some((1,&mut floor)),Some((2,&mut hud)),Some((3,&mut camera)),
            DataFrameEvidence{floor_requires_receipt:true,hud_requires_receipt:true,radar_received:t,camera_scope:Some(scope)},||vr.now.get());
        assert_eq!(vr.take(),[(1,"hide"),(1,"clear"),(2,"hide"),(2,"clear"),(3,"hide"),(3,"clear")]);
        assert!(!floor.confirmed_visible(&vr)&&!hud.confirmed_visible(&vr));
    }

    #[test]
    #[ignore = "requires running SteamVR; isolated hidden overlay"]
    fn steamvr_accepts_more_than_raw_memory_block_limit() {
        let vr = VrOverlayApi::init().expect("SteamVR available");
        let key = format!("vrfusion.qa.gpu_texture.{}", std::process::id());
        let h = vr.create_overlay(&key, "VRFusion GPU upload regression (hidden)").expect("create isolated overlay");
        vr.set_alpha(h, 0.0);
        vr.hide(h);
        let mut frame = vec![0u8; HUD_W * HUD_H * 4];
        let result = (0..256).try_for_each(|n| {
            frame[0] = n as u8;
            let error = vr.upload(h, &frame, HUD_W as u32, HUD_H as u32);
            if error == 0 { Ok(()) } else { Err((n,error)) }
        });
        vr.destroy_overlay(h);
        assert_eq!(result, Ok(()));
    }

    // Manual, CPU-only benchmark of the actual floor/radar render entry
    // points. No timing threshold in CI, hardware or SteamVR initialization.
    #[test]
    #[ignore = "manual CPU-only synthetic overlay render benchmark"]
    fn synthetic_overlay_render_benchmark() {
        let mut pkt: VFRadarPacket = unsafe { std::mem::zeroed() };
        pkt.magic = *b"VFRD";
        pkt.grid_w = 64;
        pkt.grid_h = 64;
        pkt.kinect_tracking = 1;
        pkt.imu_alive = 1;
        pkt.head_y = 1.65;
        pkt.lhand_x = -0.5;
        pkt.lhand_y = 1.3;
        pkt.rhand_x = 0.6;
        pkt.rhand_y = 0.8;
        pkt.nearest_obs_x = 0.5;
        pkt.nearest_obs_z = 0.5;
        pkt.min_obs_dist = 0.5f32.hypot(0.5);
        pkt.floor_y = -1.65;
        pkt.tilt_deg = -5.0;
        for (i, v) in pkt.grid.iter_mut().enumerate() {
            *v = match (i + i / 64) % 8 {
                0 => 0,
                1..=4 => 1,
                n => (80 + n * 20) as u8,
            };
        }
        let mut floor = Canvas::new(256, 256);
        let mut hud = Canvas::new(HUD_W, HUD_H);
        let mut render = |n: u32| {
            pkt.seq = n;
            pkt.grid[((n as usize) * 37) % (64 * 64)] = if n % 2 == 0 { 125 } else { 77 };
            render_floor_grid(&mut floor, Some(&pkt), 0.85);
            render_radar_hud(&mut hud, &pkt, 0.85);
            std::hint::black_box(&floor.buf);
            std::hint::black_box(&hud.buf);
        };
        for n in 0..16 { render(n); }
        let started = Instant::now();
        for n in 16..216 { render(n); }
        let elapsed = started.elapsed();
        let hash = |buf: &[u8], skip_heartbeat_q: bool| {
            let mut h = 0xcbf29ce484222325u64;
            for (i, &b) in buf.iter().enumerate() {
                let px = (i / 4) % HUD_W;
                let py = (i / 4) / HUD_W;
                // Keep the benchmark comparable across the font's Q fix.
                if skip_heartbeat_q && (236..246).contains(&px) && (172..186).contains(&py) { continue; }
                h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
            }
            h
        };
        println!("rendered 200 floor+radar pairs in {:.2} ms; floor={:016x} hud_without_seq_q={:016x}",
            elapsed.as_secs_f64()*1000.0, hash(&floor.buf, false), hash(&hud.buf, true));
    }

    #[test]
    fn bitmap_font_renders_every_ascii_letter_and_dynamic_label() {
        let labels = ["ABCDEFGHIJKLMNOPQRSTUVWXYZ", "0123456789", "SEQ:9999", "HOLD BACK + START TO CLOSE", "VIEW ONLY - GAME INPUT PAUSED"];
        for label in labels {
            for ch in label.chars().filter(|ch| !ch.is_ascii_whitespace()) {
                let mut c = Canvas::new(8, 8);
                c.draw_char(0, 0, ch, 1, 255, 255, 255, 255);
                assert!(c.buf.chunks_exact(4).any(|p| p[3] > 0), "missing glyph {ch:?} in {label:?}");
            }
        }
    }

    #[test]
    fn control_datagrams_are_short_utf8_and_render_drain_is_bounded(){
        for cmd in ["PING","RADAR_MODE=2","FLOOR_MODE=1","CAM_VR=0","ALERT_DIST=0.17","QUIT"]{
            let wire=format!(" {cmd}\r\n");
            assert_eq!(control_datagram(wire.as_bytes()),Some(cmd));
        }
        assert_eq!(control_datagram(b""),None);
        assert_eq!(control_datagram(b"  \r\n"),None);
        assert_eq!(control_datagram(b"PING\xff"),None);
        let mut full=[b' '; COMMAND_DATAGRAM_CAPACITY];full[..4].copy_from_slice(b"PING");
        assert_eq!(control_datagram(&full),None);
        assert_eq!(control_datagram(&full[..COMMAND_DATAGRAM_CAPACITY-1]),Some("PING"));
        // Model an always-ready synthetic sender in each independent phase.
        assert_eq!(frame_drain_budget(MAX_COMMAND_DATAGRAMS_PER_FRAME).count(),32);
        assert_eq!(frame_drain_budget(MAX_RADAR_DATAGRAMS_PER_FRAME).count(),64);
    }

    #[test]
    fn alert_distance_command_stays_finite_and_accepts_shorter_values() {
        for (text, expected) in [
            ("0.10", Some(0.10)), ("0.17", Some(0.17)), ("0.85", Some(0.85)),
            ("0.01", Some(0.10)), ("2.50", Some(2.00)), ("NaN", None), ("inf", None),
            ("-inf", None), ("", None), ("0.20 m", None),
        ] {
            assert_eq!(parse_alert_distance(text), expected, "{text}");
        }
    }

    #[test]
    fn shorter_alert_keeps_the_object_drawn_and_warns_when_close() {
        let mut pkt: VFRadarPacket = unsafe { std::mem::zeroed() };
        pkt.min_obs_dist = 0.20;
        pkt.grid[10 * 64 + 12] = 100;
        let mut canvas = Canvas::new(HUD_W, HUD_H);
        let cell = (69 * HUD_W + 47) * 4;

        render_radar_hud(&mut canvas, &pkt, 0.85);
        assert_eq!(&canvas.buf[..4], &[255, 70, 70, 255]);
        let drawn = canvas.buf[cell..cell + 4].to_vec();
        assert_ne!(drawn, [8, 10, 16, 255]);

        render_radar_hud(&mut canvas, &pkt, 0.10);
        assert_eq!(&canvas.buf[..4], &[255, 195, 90, 255]);
        assert_eq!(&canvas.buf[cell..cell + 4], drawn);

        pkt.min_obs_dist = 0.09;
        render_radar_hud(&mut canvas, &pkt, 0.10);
        assert_eq!(&canvas.buf[..4], &[255, 70, 70, 255]);
        assert!(!has_current_radar(RADAR_MAX_AGE, true, true, 0.09));
    }

    #[test]
    fn floor_warning_and_hand_markers_follow_measured_hands_only() {
        assert_eq!(std::mem::size_of::<VFRadarPacket>(), 4164);
        let mut pkt: VFRadarPacket = unsafe { std::mem::zeroed() };
        pkt.kinect_tracking = 1;
        pkt.head_y = 0.30; // Valid skeleton; missing hands must not inherit the low head.
        pkt.lhand_y = pkt.head_y;
        pkt.rhand_y = pkt.head_y;
        pkt.min_obs_dist = 9.99;
        pkt.floor_y = -1.65;
        pkt.tilt_deg = -27.0;
        let mut canvas = Canvas::new(HUD_W, HUD_H);
        let count = |c: &Canvas, rgba: [u8; 4]| c.buf.chunks_exact(4).filter(|p| *p == rgba).count();
        let assert_border = |c: &Canvas, expected: [u8; 4]| {
            for y in 0..HUD_H {
                for x in 0..HUD_W {
                    if !(3..HUD_W - 3).contains(&x) || !(3..HUD_H - 3).contains(&y) {
                        let i = (y * HUD_W + x) * 4;
                        assert_eq!(&c.buf[i..i + 4], &expected, "border altered at ({x},{y})");
                    }
                }
            }
        };
        render_radar_hud(&mut canvas, &pkt, 0.85);
        assert_border(&canvas, [255, 195, 90, 255]);
        assert_eq!(count(&canvas, [0, 240, 120, 255]), 0);
        assert_eq!(count(&canvas, [255, 190, 120, 255]), 0);
        assert_eq!(lowest_hand(measured_hands(&pkt)), None);
        pkt.rhand_x = 1.0;
        pkt.rhand_y = -0.12;
        assert_eq!(lowest_hand(measured_hands(&pkt)), Some(-0.12));
        render_radar_hud(&mut canvas, &pkt, 0.85);
        assert_border(&canvas, [255, 195, 90, 255]);
        assert!(count(&canvas, [0, 240, 120, 255]) > 0);
        assert!(count(&canvas, [255, 190, 120, 255]) > 0);
        // Verify non-warning bottom bar ("HAND Y: 1.25M") and worst-case
        // right-column strings ("OBS:9.99M", "HGT:-1.65M") fit strictly inside the border.
        pkt.rhand_y = 1.25;
        render_radar_hud(&mut canvas, &pkt, 0.85);
        assert_border(&canvas, [255, 195, 90, 255]);
    }

    #[test]
    fn nearest_reticle_is_distinct_clipped_and_never_drawn_from_unknown_location(){
        let mut pkt:VFRadarPacket=unsafe{std::mem::zeroed()};
        pkt.grid_w=64;pkt.grid_h=64;pkt.kinect_tracking=1;pkt.head_y=1.6;
        pkt.lhand_y=1.6;pkt.rhand_y=1.6;
        pkt.nearest_obs_x=-2.0;pkt.nearest_obs_z=-2.0;pkt.min_obs_dist=8.0f32.sqrt();
        pkt.grid[0]=100;
        let mut c=Canvas::new(HUD_W,HUD_H);
        render_radar_hud(&mut c,&pkt,0.85);
        let target=[255,232,140,255];
        let count_map=|c:&Canvas| {
            let mut count=0;
            for y in 38..230 {for x in 10..202 {
                let i=(y*HUD_W+x)*4;if c.buf[i..i+4]==target{count+=1;}
            }}
            count
        };
        assert!(count_map(&c)>0);
        // At map's upper-left edge, reticle cannot spill into header/side.
        for y in 30..38{for x in 3..25{
            let i=(y*HUD_W+x)*4;assert_ne!(c.buf[i..i+4],target);
        }}
        for y in 38..55{for x in 3..10{
            let i=(y*HUD_W+x)*4;assert_ne!(c.buf[i..i+4],target);
        }}
        let cell=(39*HUD_W+11)*4;
        let drawn=c.buf[cell..cell+4].to_vec();
        pkt.min_obs_dist=99.0;render_radar_hud(&mut c,&pkt,0.85);
        assert_eq!(count_map(&c),0);assert_eq!(&c.buf[cell..cell+4],drawn);
        pkt.min_obs_dist=0.2;render_radar_hud(&mut c,&pkt,0.85);
        assert_eq!(count_map(&c),0); // inconsistent position does not create target
        assert_eq!(&c.buf[..4],&[255,70,70,255]); // retain reported distance warning
        render_partial_hud(&mut c,radar_status::Availability::Stale,None);
        assert_eq!(count_map(&c),0);
    }

    #[test]
    fn partial_hud_keeps_current_hand_warning_but_no_map_or_old_marker(){
        let mut canvas=Canvas::new(HUD_W,HUD_H);
        let has=|c:&Canvas,rgba:[u8;4]|c.buf.chunks_exact(4).any(|p|p==rgba);
        render_partial_hud(&mut canvas,radar_status::Availability::GridMissing,Some(0.12));
        assert!(has(&canvas,[255,190,120,255]));
        assert!(!has(&canvas,[0,240,120,255])&&!has(&canvas,[0,220,255,255]));
        assert!(!has(&canvas,[0,240,180,160]));
        render_partial_hud(&mut canvas,radar_status::Availability::GridMissing,None);
        assert!(!has(&canvas,[255,190,120,255]));
        render_partial_hud(&mut canvas,radar_status::Availability::DistanceInvalid,Some(f32::NAN));
        assert!(!has(&canvas,[255,190,120,255]));
        assert!(has(&canvas,[255,195,90,255])); // unknown status remains
    }

    #[test]
    fn partial_fault_reason_hint_rows_fit_and_never_reuse_stale_hand_or_map(){
        use radar_status::Availability::*;
        let mut canvas=Canvas::new(HUD_W,HUD_H);
        let mut old_reason=None;
        for cause in [Waiting,Stale,HeadUnavailable,GridMissing,DistanceInvalid] {
            let (reason,hint)=hud_text::partial_reason(cause);
            for line in [reason,hint,hud_text::RADAR_UNKNOWN_NOT_SAFE] {
                assert!(12+line.len()*12<=HUD_W-8,"clipped text: {line}");
                assert!(line.bytes().all(|c|c.is_ascii_uppercase()||c==b' '));
            }
            // Ensure the actual rendered reason and hint rows match their
            // glyph oracle and not a stale texture from the preceding cause.
            render_partial_hud(&mut canvas,cause,Some(0.12));
            let mut expected=Canvas::new(HUD_W,HUD_H);expected.clear(14,17,26,220);
            expected.draw_text(12,76,reason,2,255,195,90,255);
            expected.draw_text(12,100,hint,2,140,180,210,255);
            let first=76*HUD_W*4;let last=114*HUD_W*4;
            assert_eq!(&canvas.buf[first..last],&expected.buf[first..last]);
            let current_reason=canvas.buf[first..90*HUD_W*4].to_vec();
            assert!(old_reason.as_ref().is_none_or(|old|*old!=current_reason));
            old_reason=Some(current_reason);
            let has=|rgba:[u8;4]|canvas.buf.chunks_exact(4).any(|p|p==rgba);
            assert_eq!(has([255,190,120,255]),matches!(cause,GridMissing|DistanceInvalid));
            for color in [[0,240,120,255],[0,220,255,255],[0,240,180,160],[255,232,140,255]] {assert!(!has(color));}
        }
    }
    #[test]
    fn radar_unknown_header_explains_sparse_or_range_without_removing_near_warning(){
        let mut pkt:VFRadarPacket=unsafe{std::mem::zeroed()};
        pkt.kinect_tracking=1;pkt.head_y=1.6;pkt.grid[0]=1;
        let mut canvas=Canvas::new(HUD_W,HUD_H);
        let mut states=Vec::new();
        for (distance,word) in [(99.0,"RADAR RANGE UNKNOWN"),(1.5,"RADAR GRID SPARSE"),(0.5,"OBJECT NEAR: 0.50M")] {
            pkt.min_obs_dist=distance;
            render_radar_hud(&mut canvas,&pkt,0.85);
            let warn=distance<0.85;
            assert_eq!(&canvas.buf[..4],if warn{&[255,70,70,255]}else{&[255,195,90,255]});
            let mut expected=Canvas::new(HUD_W,HUD_H);expected.clear(14,17,26,220);
            let (background,fg)=if warn{([170,25,25,230],[255,255,255,255])}else{([70,50,15,230],[255,195,90,255])};
            expected.fill_rect(3,3,(HUD_W-6) as isize,28,background[0],background[1],background[2],background[3]);
            expected.draw_text(12,10,word,2,fg[0],fg[1],fg[2],fg[3]);
            let bits:Vec<_>=(10..24).flat_map(|y|canvas.buf[(y*HUD_W+12)*4..(y*HUD_W+HUD_W-8)*4].iter().copied()).collect();
            let oracle:Vec<_>=(10..24).flat_map(|y|expected.buf[(y*HUD_W+12)*4..(y*HUD_W+HUD_W-8)*4].iter().copied()).collect();
            assert_eq!(bits,oracle);states.push(bits);
        }
        assert_ne!(states[0],states[1]);assert_ne!(states[1],states[2]);
    }
    #[test]
    fn radar_hud_does_not_invent_coordinates_or_warning_from_invalid_fields(){
        let mut pkt:VFRadarPacket=unsafe{std::mem::zeroed()};
        pkt.kinect_tracking=1;pkt.head_y=1.6;pkt.head_x=2.2;
        pkt.lhand_x=3.0;pkt.lhand_y=0.8;pkt.rhand_x=3.0;pkt.rhand_y=0.9;
        pkt.min_obs_dist=-0.1;pkt.floor_y=f32::NAN;pkt.tilt_deg=f32::INFINITY;
        let mut canvas=Canvas::new(HUD_W,HUD_H);
        render_radar_hud(&mut canvas,&pkt,0.85);
        assert_eq!(&canvas.buf[..4],&[255,195,90,255]);
        assert!(!canvas.buf.chunks_exact(4).any(|p|p==[0,240,120,255]||p==[0,220,255,255]));
        assert!(canvas.buf.chunks_exact(4).any(|p|p==[255,195,90,255]));
    }

    #[test]
    fn transparent_floor_grid_uses_straight_alpha_without_darkening_rgb() {
        let mut canvas = Canvas::new(256, 256);
        render_floor_grid(&mut canvas, None, 0.85);
        // Interior horizontal/vertical grid line pixel (single draw)
        let line_idx = (100 * 256 + 32) * 4;
        assert_eq!(&canvas.buf[line_idx..line_idx + 4], &[0, 210, 255, 70]);
        // Intersection pixel (two overlapping draws of a=70): Porter-Duff out_a = 121, RGB preserved
        let cross_idx = (32 * 256 + 32) * 4;
        assert_eq!(&canvas.buf[cross_idx..cross_idx + 4], &[0, 210, 255, 121]);
        // Last grid line (i=8) must be clamped inside the right/bottom edge
        let edge_idx = (100 * 256 + 255) * 4;
        assert_eq!(&canvas.buf[edge_idx..edge_idx + 4], &[0, 210, 255, 70]);
        let corner_idx = (255 * 256 + 255) * 4;
        assert_eq!(&canvas.buf[corner_idx..corner_idx + 4], &[0, 210, 255, 121]);
    }

    #[test]
    fn blend_px_uses_linear_light_srgb_and_preserves_equal_channels() {
        let mut canvas = Canvas::new(2, 1);
        canvas.blend_px(0, 0, 0, 255, 0, 255);
        canvas.blend_px(0, 0, 255, 0, 0, 128);
        // Linear-light midpoint of red/green is bright yellow (~188,187,0), not muddy (128,127,0).
        assert_eq!(&canvas.buf[0..4], &[188, 187, 0, 255]);
        // Equal-RGB src-over avoids transfer-function rounding drift.
        canvas.blend_px(1, 0, 0, 210, 255, 70);
        canvas.blend_px(1, 0, 0, 210, 255, 70);
        assert_eq!(&canvas.buf[4..8], &[0, 210, 255, 121]);
    }

    #[test]
    fn fill_rect_clips_and_handles_opaque_fast_path() {
        let mut canvas = Canvas::new(8, 8);
        canvas.fill_rect(-2, -2, 4, 4, 10, 20, 30, 255);
        assert_eq!(&canvas.buf[0..4], &[10, 20, 30, 255]);
        let outside = (2 * 8 + 2) * 4;
        assert_eq!(&canvas.buf[outside..outside + 4], &[0, 0, 0, 0]);
        canvas.fill_rect(100, 100, 5, 5, 1, 2, 3, 255);
        canvas.fill_rect(0, 0, 0, 5, 1, 2, 3, 255);
    }

    #[test]
    fn translucent_rectangles_match_scalar_clipping_across_overlapping_draws() {
        let mut fast = Canvas::new(27, 21);
        let mut scalar = Canvas::new(27, 21);
        let mut rng = 0x98B7_5F23u32;
        let mut next = || { rng = rng.wrapping_mul(1664525).wrapping_add(1013904223); rng };
        // Both repeated and unique destinations, including transparent
        // nonblack pixels and partial alpha.
        for (i, px) in fast.buf.chunks_exact_mut(4).enumerate() {
            let bits = next().to_le_bytes();
            px.copy_from_slice(if i % 5 < 3 { &[5, 33, 164, 147] } else { &bits });
        }
        scalar.buf.copy_from_slice(&fast.buf);
        let cases = [
            (-4, -5, 10, 10), (22, 18, 30, 20), (0, 0, 27, 21),
            (isize::MIN, 0, isize::MAX, 21), (0, isize::MIN, 27, isize::MAX),
            (isize::MAX - 2, 0, 27, 21), (0, isize::MAX - 2, 27, 21),
            (-1, 0, isize::MAX, 21), (0, -1, 27, isize::MAX),
            (0, 0, 0, 1), (0, 0, 1, -3), (0, 0, 4, 4),
        ];
        for i in 0..256 {
            let (x0,y0,rw,rh) = cases.get(i).copied().unwrap_or_else(||
                ((next() % 60) as isize - 24, (next() % 55) as isize - 18,
                 (next() % 45) as isize - 3, (next() % 42) as isize - 2));
            let bits = next().to_le_bytes();
            let [r,g,b,_] = bits;
            let a = i as u8; // Exercise every possible source alpha.
            fast.fill_rect(x0,y0,rw,rh,r,g,b,a);
            if rw > 0 && rh > 0 {
                for y in 0..scalar.h as isize {
                    for x in 0..scalar.w as isize {
                        if x >= x0 && x < x0.saturating_add(rw) && y >= y0 && y < y0.saturating_add(rh) {
                            scalar.blend_px(x,y,r,g,b,a);
                        }
                    }
                }
            }
            assert_eq!(fast.buf, scalar.buf, "draw {i}: ({x0},{y0},{rw},{rh})");
        }
    }

    #[test]
    fn smooth_alpha_snaps_within_epsilon_and_runtime_roots_stay_local() {
        assert_eq!(smooth_alpha(0.004, 0.0), 0.0);
        assert_eq!(smooth_alpha(0.896, 0.90), 0.90);
        assert!(smooth_alpha(0.0, 0.90) > 0.1 && smooth_alpha(0.0, 0.90) < 0.3);
        let roots = runtime_roots(r#"{"runtime":["\\\\host\\share","D:\\Steam,VR","relative"],"config":["C:\\not-runtime"]}"#);
        assert_eq!(roots, [PathBuf::from(r"D:\Steam,VR")]);
    }

    #[test]
    fn floor_grid_uses_amber_for_sparse_data_green_for_clear_and_red_for_near() {
        let has_rgb = |c: &Canvas, rgb: [u8; 3]| c.buf.chunks_exact(4).any(|p| p[..3] == rgb && p[3] >= 150);
        let mut pkt = VFRadarPacket {
            magic: *b"VFRD", seq: 1, head_x: 0.0, head_y: 1.65, head_z: 0.0,
            lhand_x: 0.0, lhand_y: 0.0, lhand_z: 0.0, rhand_x: 0.0, rhand_y: 0.0, rhand_z: 0.0,
            min_obs_dist: 99.0, nearest_obs_x: 0.0, nearest_obs_z: 0.0,
            floor_y: 1.65, tilt_deg: 0.0, kinect_tracking: 1, imu_alive: 1,
            grid_w: 64, grid_h: 64, grid: [0; 64 * 64],
        };
        pkt.grid[0] = 1; // sparse (< MIN_GRID_CELLS): must NOT draw green clear ring.
        let mut c = Canvas::new(256, 256);
        render_floor_grid(&mut c, Some(&pkt), 0.85);
        assert!(has_rgb(&c, [255, 195, 90]));
        assert!(!has_rgb(&c, [0, 240, 180]));
        for i in 0..hud_notice::MIN_GRID_CELLS { pkt.grid[i] = 1; }
        pkt.min_obs_dist = 1.5;
        render_floor_grid(&mut c, Some(&pkt), 0.85);
        assert!(has_rgb(&c, [0, 240, 180]));
        pkt.min_obs_dist = 0.5;
        render_floor_grid(&mut c, Some(&pkt), 0.85);
        assert!(has_rgb(&c, [255, 65, 65]));
        // Codex 401: >= 32 cells with 99.0 sentinel stays Unknown (amber) and flips vs 1.5.
        pkt.min_obs_dist = 99.0;
        assert_eq!(hud_notice::grid_safety(&pkt.grid, 1.5, 0.85), hud_notice::GridSafety::MeasuredClear);
        assert_eq!(hud_notice::grid_safety(&pkt.grid, 99.0, 0.85), hud_notice::GridSafety::Unknown);
        assert_eq!(floor_ring(0.0, 0.0, 1.5, 0.85, 256, 256), floor_ring(0.0, 0.0, 99.0, 0.85, 256, 256));
        render_floor_grid(&mut c, Some(&pkt), 0.85);
        assert!(has_rgb(&c, [255, 195, 90]));
        assert!(!has_rgb(&c, [0, 240, 180]));
    }

    #[test]
    fn warning_strings_use_supported_bitmap_glyphs() {
        for label in [hud_text::RADAR_NO_DATA, hud_text::RADAR_UNKNOWN_NOT_SAFE, hud_text::RADAR_LOW_GRID,hud_text::HAND_REPORTED,hud_text::MAP_ONLY,hud_text::target(true),hud_text::target(false)] {
            for ch in label.chars().filter(|c| !c.is_ascii_whitespace()) {
                let mut c = Canvas::new(12, 12);
                let s = ch.to_string();
                c.draw_text(0, 0, &s, 1, 255, 255, 255, 255);
                assert!(c.buf.chunks_exact(4).any(|p| p[3] > 0), "missing glyph for {:?} in {:?}", ch, label);
            }
        }
    }
}
