use std::ffi::{c_void, CString};
use std::net::UdpSocket;
use std::thread;
use std::time::{Duration, Instant};

mod hud_text;
mod radar;
mod radar_texture;
mod gpu_texture;
use gpu_texture::GpuTextures;
use std::cell::RefCell;
use radar_texture::{RadarTexture, TextureBackend};
use radar::{accepts_sequence, camera_frame_current, has_current_radar, measured_hand, ProximityAlert, RADAR_MAX_AGE};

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
    fn GetProcAddress(hModule: *mut c_void, lpProcName: *const u8) -> *mut c_void;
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
    vtable: *const *mut c_void,
    shutdown: FnVRShutdownInternal,
    gpu: RefCell<Option<GpuTextures>>,
}

impl VrOverlayApi {
    unsafe fn slot<T>(&self, idx: usize) -> T {
        let ptr = *self.vtable.add(idx);
        std::mem::transmute_copy(&ptr)
    }

    fn init() -> Option<Self> {
        unsafe {
            let paths = [
                b"openvr_api.dll\0".as_slice(),
                b"C:\\Program Files (x86)\\Steam\\steamapps\\common\\SteamVR\\bin\\win64\\openvr_api.dll\0".as_slice(),
                b"C:\\Program Files (x86)\\Steam\\steamapps\\common\\SteamVR\\bin\\vrwebhelper\\win64\\openvr_api.dll\0".as_slice(),
            ];
            let mut hmod: *mut c_void = std::ptr::null_mut();
            for p in &paths {
                hmod = LoadLibraryA(p.as_ptr());
                if !hmod.is_null() {
                    break;
                }
            }
            if hmod.is_null() {
                return None;
            }

            let p_init = GetProcAddress(hmod, b"VR_InitInternal\0".as_ptr());
            let p_shut = GetProcAddress(hmod, b"VR_ShutdownInternal\0".as_ptr());
            let p_get = GetProcAddress(hmod, b"VR_GetGenericInterface\0".as_ptr());
            if p_init.is_null() || p_shut.is_null() || p_get.is_null() {
                return None;
            }

            let vr_init: FnVRInitInternal = std::mem::transmute(p_init);
            let vr_shut: FnVRShutdownInternal = std::mem::transmute(p_shut);
            let vr_get: FnVRGetGenericInterface = std::mem::transmute(p_get);

            let mut err = 0i32;
            // VRApplication_Overlay = 2
            let _token = vr_init(&mut err, 2);
            if err != 0 {
                return None;
            }

            let iface = vr_get(b"FnTable:IVROverlay_028\0".as_ptr(), &mut err);
            if iface.is_null() || err != 0 {
                vr_shut();
                return None;
            }

            Some(Self {
                vtable: iface,
                shutdown: vr_shut,
                gpu: RefCell::new(None),
            })
        }
    }

    fn create_overlay(&self, key: &str, name: &str) -> Option<u64> {
        let c_key = CString::new(key).ok()?;
        let c_name = CString::new(name).ok()?;
        let mut handle = 0u64;
        unsafe {
            let f: FnCreateOverlay = self.slot(1);
            if f(c_key.as_ptr() as *const u8, c_name.as_ptr() as *const u8, &mut handle) == 0 {
                Some(handle)
            } else {
                None
            }
        }
    }

    fn destroy_overlay(&self, handle: u64) {
        unsafe {
            let f: FnDestroyOverlay = self.slot(3);
            f(handle);
        }
    }

    fn set_alpha(&self, handle: u64, alpha: f32) -> i32 {
        unsafe {
            let f: FnSetOverlayAlpha = self.slot(16);
            f(handle, alpha)
        }
    }

    fn set_width(&self, handle: u64, width_m: f32) {
        unsafe {
            let f: FnSetOverlayWidthInMeters = self.slot(22);
            f(handle, width_m);
        }
    }

    fn set_transform_absolute(&self, handle: u64, origin: i32, mat: &HmdMatrix34) {
        unsafe {
            let f: FnSetOverlayTransformAbsolute = self.slot(33);
            f(handle, origin, mat as *const HmdMatrix34);
        }
    }

    fn set_transform_device_relative(&self, handle: u64, dev_idx: u32, mat: &HmdMatrix34) {
        unsafe {
            let f: FnSetOverlayTransformTrackedDeviceRelative = self.slot(35);
            f(handle, dev_idx, mat as *const HmdMatrix34);
        }
    }

    fn show(&self, handle: u64) -> i32 {
        unsafe {
            let f: FnShowOverlay = self.slot(43);
            f(handle)
        }
    }

    fn hide(&self, handle: u64) -> i32 {
        unsafe {
            let f: FnHideOverlay = self.slot(44);
            f(handle)
        }
    }

    fn upload_camera(&self, handle: u64, rgba: &[u8], w: u32, h: u32) -> bool {
        self.upload(handle, rgba, w, h) == 0
    }
}

impl TextureBackend for VrOverlayApi {
    fn upload(&self, handle: u64, rgba: &[u8], w: u32, h: u32) -> i32 {
        let mut gpu = self.gpu.borrow_mut();
        if gpu.is_none() {
            match GpuTextures::new() {
                Ok(created) => *gpu = Some(created),
                Err(err) => return err.code().0,
            }
        }
        let gpu = gpu.as_mut().expect("initialized above");
        match gpu.update(handle, rgba, w, h) {
            Ok(raw) => {
                let texture = VrTexture { handle: raw, texture_type: 0, color_space: 1 };
                unsafe {
                    let f: FnSetOverlayTexture = self.slot(60);
                    f(handle, &texture)
                }
            }
            Err(err) => err.code().0,
        }
    }
    fn alpha(&self, handle: u64, alpha: f32) -> i32 { self.set_alpha(handle, alpha) }
    fn show(&self, handle: u64) -> i32 { VrOverlayApi::show(self, handle) }
    fn hide(&self, handle: u64) -> i32 { VrOverlayApi::hide(self, handle) }
    fn clear(&self, handle: u64) -> i32 {
        unsafe {
            let f: FnClearOverlayTexture = self.slot(61);
            f(handle)
        }
    }
}

impl Drop for VrOverlayApi {
    fn drop(&mut self) {
        unsafe { (self.shutdown)(); }
    }
}

// ─────────────────────────────────────────────────────────────────────
//  VFRadarPacket (matches C++ driver_vrfusion.cpp #pragma pack(1))
// ─────────────────────────────────────────────────────────────────────
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct VFRadarPacket {
    magic: [u8; 4],
    seq: u32,
    head_x: f32,
    head_y: f32,
    head_z: f32,
    lhand_x: f32,
    lhand_y: f32,
    lhand_z: f32,
    rhand_x: f32,
    rhand_y: f32,
    rhand_z: f32,
    min_obs_dist: f32,
    nearest_obs_x: f32,
    nearest_obs_z: f32,
    floor_y: f32,
    tilt_deg: f32,
    kinect_tracking: u8,
    imu_alive: u8,
    grid_w: u8,
    grid_h: u8,
    grid: [u8; 64 * 64],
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
        if a == 255 {
            self.buf[idx] = r; self.buf[idx + 1] = g; self.buf[idx + 2] = b; self.buf[idx + 3] = 255;
        } else if a > 0 {
            let af = a as f32 / 255.0;
            let inv = 1.0 - af;
            self.buf[idx] = (r as f32 * af + self.buf[idx] as f32 * inv) as u8;
            self.buf[idx + 1] = (g as f32 * af + self.buf[idx + 1] as f32 * inv) as u8;
            self.buf[idx + 2] = (b as f32 * af + self.buf[idx + 2] as f32 * inv) as u8;
            self.buf[idx + 3] = self.buf[idx + 3].saturating_add(a);
        }
    }

    fn fill_rect(&mut self, x0: isize, y0: isize, rw: isize, rh: isize, r: u8, g: u8, b: u8, a: u8) {
        for y in y0..(y0 + rh) {
            for x in x0..(x0 + rw) {
                self.blend_px(x, y, r, g, b, a);
            }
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
            'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
            'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
            'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
            'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
            'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
            'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
            'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
            'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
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
    for i in 0..=8 {
        let x = i * (w / 8);
        let y = i * (h / 8);
        c.fill_rect(x, 0, 2, h, 0, 210, 255, 70);
        c.fill_rect(0, y, w, 2, 0, 210, 255, 70);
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
    let ux = ((pkt.head_x + 2.0) / 4.0 * w as f32).clamp(0.0, w as f32) as isize;
    let uz = ((pkt.head_z + 2.0) / 4.0 * h as f32).clamp(0.0, h as f32) as isize;
    let warn = pkt.min_obs_dist < alert_dist;
    if warn {
        c.stroke_circle(ux, uz, 34, 3, 255, 65, 65, 220);
    } else {
        c.stroke_circle(ux, uz, 26, 2, 0, 240, 180, 160);
    }
}

fn tracked_radar_head(pkt: &VFRadarPacket) -> bool {
    pkt.kinect_tracking != 0 && pkt.head_y > 0.25
        && [pkt.head_x, pkt.head_y, pkt.head_z].into_iter().all(f32::is_finite)
}

fn measured_hands(pkt: &VFRadarPacket) -> [Option<[f32; 3]>; 2] {
    let head = [pkt.head_x, pkt.head_y, pkt.head_z];
    let tracked = pkt.kinect_tracking != 0;
    [
        measured_hand(tracked, head, [pkt.lhand_x, pkt.lhand_y, pkt.lhand_z]),
        measured_hand(tracked, head, [pkt.rhand_x, pkt.rhand_y, pkt.rhand_z]),
    ]
}

fn lowest_hand(hands: [Option<[f32; 3]>; 2]) -> Option<f32> {
    hands.into_iter().flatten().map(|p| p[1]).reduce(f32::min)
}

fn render_radar_hud(c: &mut Canvas, pkt: &VFRadarPacket, alert_dist: f32) {
    c.clear(14, 17, 26, 220);
    let w = c.w as isize;
    let h = c.h as isize;

    let min_obs = pkt.min_obs_dist;
    let floor_y = pkt.floor_y;
    let tilt_deg = pkt.tilt_deg;

    let warn = min_obs < alert_dist;
    let border_col = if warn { (255, 70, 70) } else { (0, 210, 255) };
    c.fill_rect(0, 0, w, 3, border_col.0, border_col.1, border_col.2, 255);
    c.fill_rect(0, h - 3, w, 3, border_col.0, border_col.1, border_col.2, 255);
    c.fill_rect(0, 0, 3, h, border_col.0, border_col.1, border_col.2, 255);
    c.fill_rect(w - 3, 0, 3, h, border_col.0, border_col.1, border_col.2, 255);

    // Header
    if warn {
        c.fill_rect(3, 3, w - 6, 28, 170, 25, 25, 230);
        let msg = hud_text::object_near(min_obs);
        c.draw_text(12, 10, &msg, 2, 255, 255, 255, 255);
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
    let map_pt = |px: f32, pz: f32| -> (isize, isize) {
        let gx = ((px + 2.0) / 4.0 * 192.0).clamp(2.0, 189.0) as isize;
        let gz = ((pz + 2.0) / 4.0 * 192.0).clamp(2.0, 189.0) as isize;
        (rx0 + gx, ry0 + gz)
    };
    let (hx, hz) = map_pt(pkt.head_x, pkt.head_z);
    let hands = measured_hands(pkt);
    for [x, _, z] in hands.into_iter().flatten() {
        let (px, pz) = map_pt(x, z);
        c.fill_circle(px, pz, 4, 0, 240, 120, 255);
    }
    c.fill_circle(hx, hz, 6, 0, 220, 255, 255);

    // Right column telemetry
    let tx = 212isize;
    let obs_str = hud_text::obstacle((min_obs < 10.0).then_some(min_obs));
    let flr_str = hud_text::height(floor_y);
    let tlt_str = hud_text::tilt(tilt_deg);
    let kin_str = hud_text::kinect(pkt.kinect_tracking != 0);
    let imu_str = hud_text::imu(pkt.imu_alive != 0);

    c.draw_text(tx, 44, &obs_str, 2, if warn { 255 } else { 220 }, if warn { 90 } else { 240 }, 90, 255);
    c.draw_text(tx, 68, &flr_str, 2, 180, 230, 255, 255);
    c.draw_text(tx, 92, &tlt_str, 2, 180, 230, 255, 255);
    c.draw_text(tx, 124, kin_str, 2, if pkt.kinect_tracking != 0 { 0 } else { 180 }, 240, 140, 255);
    c.draw_text(tx, 148, imu_str, 2, if pkt.imu_alive != 0 { 0 } else { 180 }, 240, 140, 255);

    // A visible packet heartbeat distinguishes a stationary room from a
    // stopped overlay. Keep it compact in the existing telemetry column.
    let seq = pkt.seq;
    c.draw_text(tx, 172, &format!("SEQ:{:04}", seq % 10000), 2, 140, 180, 210, 255);

    // Floor proximity bar at bottom
    let min_hand_y = lowest_hand(hands);
    let floor_warn = min_hand_y.is_some_and(|y| y < 0.35);
    let flr_msg = hud_text::hand(min_hand_y, floor_warn);
    c.draw_text(12, 238, &flr_msg, 2, if floor_warn { 255 } else { 140 }, if floor_warn { 190 } else { 210 }, 120, 255);
}

fn main() {
    use std::fs::OpenOptions;
    use std::io::Read;
    use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};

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

    // Shared Kinect Camera frame buffer (640x480 RGBA)
    let cam_vr_enabled = Arc::new(AtomicBool::new(false));
    let cam_frame = Arc::new(Mutex::new((vec![0u8; 640 * 480 * 4], 0u64, None::<Instant>)));
    {
        let cam_enabled_bg = Arc::clone(&cam_vr_enabled);
        let cam_frame_bg = Arc::clone(&cam_frame);
        thread::spawn(move || {
            let frame_bytes = 640 * 480 * 4;
            let mut local_buf = vec![0u8; frame_bytes];
            loop {
                if !cam_enabled_bg.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                }
                match OpenOptions::new().read(true).open(r"\\.\pipe\vrfusion_kinect_cam") {
                    Ok(mut pipe) => {
                        // The driver can send its last buffered frame on a new pipe.
                        // Wait for a subsequent frame before making the camera visible.
                        if pipe.read_exact(&mut local_buf).is_err() { continue; }
                        while cam_enabled_bg.load(Ordering::Relaxed) {
                            let started = Instant::now();
                            if pipe.read_exact(&mut local_buf).is_err() {
                                break;
                            }
                            if let Ok(mut guard) = cam_frame_bg.lock() {
                                std::mem::swap(&mut guard.0, &mut local_buf);
                                guard.1 = guard.1.wrapping_add(1);
                                guard.2 = Some(started);
                            }
                        }
                    }
                    Err(_) => thread::sleep(Duration::from_millis(250)),
                }
            }
        });
    }

    let radar_sock = UdpSocket::bind("127.0.0.1:9556").expect("bind 9556");
    radar_sock.set_nonblocking(true).ok();

    let cmd_sock = UdpSocket::bind("127.0.0.1:9557").expect("bind 9557");
    cmd_sock.set_nonblocking(true).ok();

    // Modes: 0=Off, 1=Auto on proximity, 2=Always On
    let mut radar_mode: u8 = 1;
    let mut floor_mode: u8 = 1;
    let mut alert_dist: f32 = 0.85;

    let mut pkt: VFRadarPacket = unsafe { std::mem::zeroed() };
    pkt.min_obs_dist = 99.0;
    pkt.floor_y = 1.65;
    let mut grid_mem = [0u8; 64 * 64];
    let mut grid_ttl = [0u8; 64 * 64];

    let mut floor_canvas = Canvas::new(256, 256);
    let mut hud_canvas = Canvas::new(320, 260);
    let mut floor_alpha: f32 = 0.0;
    let mut hud_alpha: f32 = 0.0;
    let mut floor_texture = RadarTexture::default();
    let mut hud_texture = RadarTexture::default();
    let mut proximity = ProximityAlert::default();
    let start = Instant::now();
    let mut last_cam_seq: u64 = 0;
    let mut last_uploaded_camera = None;
    let mut cam_enabled_since = None;
    let mut camera_visible = false;
    let mut camera_upload = vec![0u8; 640 * 480 * 4];
    let mut last_packet_time = Instant::now() - Duration::from_secs(10);
    let mut has_current_grid = false;
    let mut packet_count = 0u64;
    let mut rejected_packets = 0u64;
    let mut previous_live = false;
    let mut raw_buf = [0u8; 4608];
    let mut cmd_buf = [0u8; 256];

    loop {
        // 1. Process UDP control commands from Control Center
        let mut alert_distance_changed = false;
        while let Ok((n, src)) = cmd_sock.recv_from(&mut cmd_buf) {
            let cmd = String::from_utf8_lossy(&cmd_buf[..n]).trim().to_string();
            if cmd == "PING" {
                let cv = if cam_vr_enabled.load(Ordering::Relaxed) { 1 } else { 0 };
                let seq = pkt.seq;
                let obs = pkt.min_obs_dist;
                let age = last_packet_time.elapsed();
                let live = has_current_radar(age, tracked_radar_head(&pkt), has_current_grid, pkt.min_obs_dist);
                let resp = format!("OVERLAY_OK;RADAR={};FLOOR={};CAM_VR={};DIST={:.2};PKTS={};REJECT={};SEQ={};AGE_MS={};GPU=1;LIVE={};GRID={};TRACK={};OBS={:.2};HUD_OK={};HUD_FAIL={};HUD_ERR={};HUD_VIS={};FLOOR_OK={};FLOOR_FAIL={};FLOOR_ERR={};FLOOR_VIS={}",
                    radar_mode, floor_mode, cv, alert_dist, packet_count, rejected_packets, seq,
                    age.as_millis(), u8::from(live), u8::from(has_current_grid && age < RADAR_MAX_AGE), u8::from(tracked_radar_head(&pkt)), obs,
                    hud_texture.uploads, hud_texture.upload_failures, hud_texture.last_error, u8::from(hud_texture.visible),
                    floor_texture.uploads, floor_texture.upload_failures, floor_texture.last_error, u8::from(floor_texture.visible));
                cmd_sock.send_to(resp.as_bytes(), src).ok();
            } else if let Some(v) = cmd.strip_prefix("RADAR_MODE=") {
                if let Ok(m) = v.parse::<u8>() { radar_mode = m; }
            } else if let Some(v) = cmd.strip_prefix("FLOOR_MODE=") {
                if let Ok(m) = v.parse::<u8>() { floor_mode = m; }
            } else if let Some(v) = cmd.strip_prefix("CAM_VR=") {
                if let Ok(c) = v.parse::<u8>() {
                    if c != 0 && cam_enabled_since.is_none() { cam_enabled_since = Some(Instant::now()); }
                    if c == 0 { cam_enabled_since = None; }
                    cam_vr_enabled.store(c != 0, Ordering::Relaxed);
                }
            } else if let Some(v) = cmd.strip_prefix("ALERT_DIST=") {
                if let Some(d) = parse_alert_distance(v) {
                    alert_distance_changed |= d != alert_dist;
                    alert_dist = d;
                }
            } else if cmd == "QUIT" {
                if let Some(h) = floor_handle { vr.destroy_overlay(h); }
                if let Some(h) = hud_handle { vr.destroy_overlay(h); }
                if let Some(h) = cam_handle { vr.destroy_overlay(h); }
                return;
            }
        }

        // Update Kinect Camera VR Overlay
        if let Some(h) = cam_handle {
            let mut upload = None;
            if let Some(enabled) = cam_enabled_since {
                if let Ok(mut guard) = cam_frame.try_lock() {
                    if guard.1 != last_cam_seq && guard.2.is_some_and(|captured| camera_frame_current(captured, enabled, Instant::now())) {
                        std::mem::swap(&mut guard.0, &mut camera_upload);
                        last_cam_seq = guard.1;
                        upload = guard.2;
                    }
                }
            }
            // Do not block the camera producer during OpenVR calls.
            if let Some(captured) = upload {
                last_uploaded_camera = vr.upload_camera(h, &camera_upload, 640, 480).then_some(captured);
            }
            let fresh = cam_enabled_since.zip(last_uploaded_camera)
                .is_some_and(|(enabled, captured)| camera_frame_current(captured, enabled, Instant::now()));
            if fresh != camera_visible {
                if fresh { vr.show(h); } else { vr.hide(h); }
                camera_visible = fresh;
            }
        }

        // 2. Drain latest VFRadarPacket on port 9556
        let mut got_pkt = false;
        while let Ok((n, _)) = radar_sock.recv_from(&mut raw_buf) {
            if n == std::mem::size_of::<VFRadarPacket>() && &raw_buf[..4] == b"VFRD" {
                let next = unsafe { std::ptr::read_unaligned(raw_buf.as_ptr().cast::<VFRadarPacket>()) };
                let age = last_packet_time.elapsed();
                if !accepts_sequence(pkt.seq, next.seq, age) || next.grid_w != 64 || next.grid_h != 64 { rejected_packets += 1; continue; }
                if age >= RADAR_MAX_AGE || !has_current_radar(Duration::ZERO, tracked_radar_head(&next), next.grid.iter().any(|&v| v != 0), next.min_obs_dist) {
                    grid_mem.fill(0);
                    grid_ttl.fill(0);
                    proximity = ProximityAlert::default();
                }
                packet_count += 1;
                pkt = next;
                got_pkt = true;
                last_packet_time = Instant::now();
            } else {
                rejected_packets += 1;
            }
        }

        if got_pkt {
            has_current_grid = pkt.grid.iter().any(|&cell| cell != 0);
            if !has_current_radar(Duration::ZERO, tracked_radar_head(&pkt), has_current_grid, pkt.min_obs_dist) {
                grid_mem.fill(0);
                grid_ttl.fill(0);
            } else {
                for i in 0..(64 * 64) {
                    let v = pkt.grid[i];
                    if v > 0 {
                        grid_mem[i] = v;
                        grid_ttl[i] = 50; // ~2 sec memory when occluded by player
                    } else if grid_ttl[i] > 0 {
                        grid_ttl[i] -= 1;
                        pkt.grid[i] = grid_mem[i];
                    } else {
                        grid_mem[i] = 0;
                    }
                }
            }
        }

        let packet_age = last_packet_time.elapsed();
        let active_stream = packet_age < RADAR_MAX_AGE;
        let has_valid_skel = tracked_radar_head(&pkt);
        let radar_live =
            has_current_radar(packet_age, has_valid_skel, has_current_grid, pkt.min_obs_dist);
        let raw_near_obs = radar_live && pkt.min_obs_dist < alert_dist;
        let raw_near_floor = active_stream && has_valid_skel
            && lowest_hand(measured_hands(&pkt)).is_some_and(|y| y < 0.35);
        if alert_distance_changed { proximity = ProximityAlert::default(); }
        let show_auto = proximity.update(start.elapsed(), active_stream && has_valid_skel,
            got_pkt, raw_near_obs || raw_near_floor);

        let target_floor_alpha = match floor_mode {
            2 => 0.85,
            1 if show_auto => 0.85,
            _ => 0.0,
        };
        let target_hud_alpha = match radar_mode {
            2 => 0.90,
            1 if show_auto => 0.92,
            _ => 0.0,
        };

        floor_alpha += (target_floor_alpha - floor_alpha) * 0.22;
        hud_alpha += (target_hud_alpha - hud_alpha) * 0.22;

        let content_changed = previous_live != radar_live || alert_distance_changed || (radar_live && got_pkt);
        previous_live = radar_live;
        if !radar_live {
            grid_mem.fill(0);
            grid_ttl.fill(0);
            // Never fade an expired radar surface for automatic/off modes.
            if target_floor_alpha == 0.0 { floor_alpha = 0.0; }
            if target_hud_alpha == 0.0 { hud_alpha = 0.0; }
        }
        if let Some(h) = floor_handle {
            if content_changed { floor_texture.invalidate(); }
            floor_texture.update(&vr, h, floor_alpha, &mut floor_canvas, |canvas| {
                render_floor_grid(canvas, radar_live.then_some(&pkt), alert_dist);
            });
        }
        if let Some(h) = hud_handle {
            if content_changed { hud_texture.invalidate(); }
            hud_texture.update(&vr, h, hud_alpha, &mut hud_canvas, |hud_canvas| {
                if radar_live {
                    render_radar_hud(hud_canvas, &pkt, alert_dist);
                } else {
                    hud_canvas.clear(14, 17, 26, 220);
                    hud_canvas.draw_text(12, 12, hud_text::RADAR_TITLE, 2, 0, 230, 255, 255);
                    hud_canvas.draw_text(12, 44, hud_text::RADAR_NO_DATA, 2, 255, 195, 90, 255);
                }
            });
        }

        thread::sleep(Duration::from_millis(33));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires running SteamVR; isolated hidden overlay"]
    fn steamvr_accepts_more_than_raw_memory_block_limit() {
        let vr = VrOverlayApi::init().expect("SteamVR available");
        let key = format!("vrfusion.qa.gpu_texture.{}", std::process::id());
        let h = vr.create_overlay(&key, "VRFusion GPU upload regression (hidden)").expect("create isolated overlay");
        vr.set_alpha(h, 0.0);
        vr.hide(h);
        let mut frame = vec![0u8; 320 * 260 * 4];
        let result = (0..256).try_for_each(|n| {
            frame[0] = n as u8;
            let error = vr.upload(h, &frame, 320, 260);
            if error == 0 { Ok(()) } else { Err((n,error)) }
        });
        vr.destroy_overlay(h);
        assert_eq!(result, Ok(()));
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
        let mut canvas = Canvas::new(320, 260);
        let cell = (69 * 320 + 47) * 4;

        render_radar_hud(&mut canvas, &pkt, 0.85);
        assert_eq!(&canvas.buf[..4], &[255, 70, 70, 255]);
        let drawn = canvas.buf[cell..cell + 4].to_vec();
        assert_ne!(drawn, [8, 10, 16, 255]);

        render_radar_hud(&mut canvas, &pkt, 0.10);
        assert_eq!(&canvas.buf[..4], &[0, 210, 255, 255]);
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
        pkt.min_obs_dist = 99.0;
        let mut canvas = Canvas::new(340, 260);
        let count = |c: &Canvas, rgba: [u8; 4]| c.buf.chunks_exact(4).filter(|p| *p == rgba).count();
        render_radar_hud(&mut canvas, &pkt, 0.85);
        assert_eq!(count(&canvas, [0, 240, 120, 255]), 0);
        assert_eq!(count(&canvas, [255, 190, 120, 255]), 0);
        assert_eq!(lowest_hand(measured_hands(&pkt)), None);
        pkt.rhand_x = 1.0;
        assert_eq!(lowest_hand(measured_hands(&pkt)), Some(0.30));
        render_radar_hud(&mut canvas, &pkt, 0.85);
        assert!(count(&canvas, [0, 240, 120, 255]) > 0);
        assert!(count(&canvas, [255, 190, 120, 255]) > 0);
    }
}
