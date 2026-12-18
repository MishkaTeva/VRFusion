#![windows_subsystem = "windows"]

use eframe::egui;
use std::io::Write;
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

mod telemetry;
use telemetry::DriverSample;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[inline]
fn tr<'a>(en: bool, ru: &'a str, eng: &'a str) -> &'a str {
    if en { eng } else { ru }
}

fn default_lang_en() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(lpLocaleName: *mut u16, cchLocaleName: i32) -> i32;
    }
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if n > 1 {
        let loc = String::from_utf16_lossy(&buf[..(n as usize - 1)]).to_lowercase();
        return !loc.starts_with("ru");
    }
    false
}

const DRIVER_PORT: u16 = 9555;
const PHONE_PORT: u16 = 9552;
const OVERLAY_PORT: u16 = 9557;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Dashboard,
    Optics,
    Controller,
    Kinect,
    Overlay,
}

impl Tab {
    fn title(self) -> (&'static str, &'static str) {
        match self {
            Self::Dashboard => ("Обзор сессии", "Session overview"),
            Self::Optics => ("Шлем, видео и звук", "Headset, video & audio"),
            Self::Controller => ("Контроллер и назначение кнопок", "Controller & bindings"),
            Self::Kinect => ("Kinect и настройка пола", "Kinect & floor setup"),
            Self::Overlay => ("VR-оверлей", "VR overlay"),
        }
    }
}

#[derive(Clone)]
struct AppState {
    // Connection & Status
    driver_ok: bool,
    overlay_ok: bool,
    phone_connected: bool,
    adb_pending: bool,
    adb_checked: Option<Instant>,
    serial: String,
    phone_ip: String,
    imu_alive: bool,
    batt: Option<i32>,
    batt_charging: bool,

    // Telemetry
    yaw: f32,
    pitch: f32,
    roll: f32,
    kinect_tracking: bool,
    kinect_mirror: bool,
    kinect_tilt: i32,
    kinect_seated: bool,
    kinect_height: f32,
    kinect_auto_tilt: bool,
    kinect_motor_locked: bool,
    cam_mode: i32,
    kx: f32,
    ky: f32,
    kz: f32,
    kpitch: f32,
    kroll: f32,
    driver_sample: Option<DriverSample>,

    // Overlay state
    radar_mode: i32,
    floor_mode: i32,
    cam_vr: bool,
    alert_dist: f32,

    // Local UI slider states
    ipd_mm: f32,
    neck_offset_cm: f32,
    ctrl_orient_mode: i32,
    ipd_shift: i32,
    lens_scale: f32,
    offset_y: i32,
    divider_px: i32,
    hud_scale: f32,
    flip_180: bool,
    roll_inv: bool,
    mic_on: bool,
    phone_audio_muted: bool,
    tilt_target: i32,

    // Video stream settings
    video_codec: String,
    bitrate_mbps: i32,
    stream_fps: i32,

    // Controller remapper
    xinput_slot: i32,
    active_pad_slot: i32,
    pad_mask: u32,
    left_stick_src: i32,
    right_stick_src: i32,
    stick_axis_map: [i32; 4],
    stick_axis_inv: [i32; 4],
    pad_map: [i32; 16],
    stick_deadzone: f32,
    stick_sens: f32,
    haptic_strength: f32,
    kinect_smooth: f32,
    kinect_center_z: f32,

    lang_en: bool,
    facing_back: bool,
    yaw_fix_deg: f32,
    auto_yaw_fix: bool,
    last_log: String,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            driver_ok: false,
            overlay_ok: false,
            phone_connected: false,
            adb_pending: false,
            adb_checked: None,
            serial: "R5CRC476JPV".into(),
            phone_ip: "192.168.31.6".into(),
            imu_alive: false,
            batt: None,
            batt_charging: false,
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            kinect_tracking: false,
            kinect_mirror: false,
            kinect_tilt: 0,
            kinect_seated: false,
            kinect_height: 0.0,
            kinect_auto_tilt: true,
            kinect_motor_locked: false,
            cam_mode: 0,
            kx: 0.0,
            ky: -1.0,
            kz: 0.0,
            kpitch: 0.0,
            kroll: 0.0,
            driver_sample: None,
            radar_mode: 1,
            floor_mode: 1,
            cam_vr: false,
            alert_dist: 0.85,
            ipd_mm: 63.0,
            neck_offset_cm: 9.0,
            ctrl_orient_mode: 0,
            stick_deadzone: 0.08,
            stick_sens: 1.0,
            haptic_strength: 0.85,
            kinect_smooth: 0.35,
            kinect_center_z: 2.0,
            ipd_shift: 0,
            lens_scale: 1.0,
            offset_y: 0,
            divider_px: 0,
            hud_scale: 1.0,
            flip_180: false,
            roll_inv: false,
            mic_on: false,
            phone_audio_muted: false,
            tilt_target: 0,
            video_codec: "h264".into(),
            bitrate_mbps: 20,
            stream_fps: 120,
            xinput_slot: -1,
            active_pad_slot: -1,
            pad_mask: 0,
            left_stick_src: 1,
            right_stick_src: 2,
            stick_axis_map: [0, 1, 2, 3],
            stick_axis_inv: [1, 1, 1, 1],
            pad_map: [8, 9, 3, 4, 2, 7, 10, 5, 11, 12, 0, 0, 0, 0, 1, 6],
            lang_en: default_lang_en(),
            facing_back: false,
            yaw_fix_deg: 0.0,
            auto_yaw_fix: true,
            last_log: String::new(),
        }
    }
}

fn save_stream_cfg(root: &str, codec: &str, bitrate: i32, fps: i32) {
    let path = format!(r"{}\vrfusion_stream_cfg.json", root);
    let json = format!(
        "{{\"codec\":\"{}\",\"bitrate_mbps\":{},\"fps\":{}}}\n",
        codec, bitrate, fps
    );
    let _ = std::fs::write(path, json);
}

fn load_stream_cfg(root: &str, st: &mut AppState) {
    let path = format!(r"{}\vrfusion_stream_cfg.json", root);
    if let Ok(txt) = std::fs::read_to_string(path) {
        if txt.contains("\"hevc\"") {
            st.video_codec = "hevc".into();
        } else if txt.contains("\"h264\"") {
            st.video_codec = "h264".into();
        }
        if let Some(pos) = txt.find("\"bitrate_mbps\":") {
            let rest = &txt[pos + 15..];
            let num: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = num.parse::<i32>() {
                if v == 0 || (5..=150).contains(&v) { st.bitrate_mbps = v; }
            }
        }
        if let Some(pos) = txt.find("\"fps\":") {
            let rest = &txt[pos + 6..];
            let num: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = num.parse::<i32>() {
                if matches!(v, 60 | 90 | 120) { st.stream_fps = v; }
            }
        }
    }
}

fn save_ui_cfg(root: &str, st: &AppState) {
    let path = format!(r"{}\vrfusion_ui_cfg.json", root);
    let map_str: Vec<String> = st.pad_map.iter().map(|v| v.to_string()).collect();
    let ax_str: Vec<String> = st.stick_axis_map.iter().map(|v| v.to_string()).collect();
    let ainv_str: Vec<String> = st.stick_axis_inv.iter().map(|v| v.to_string()).collect();
    let json = format!(
        "{{\n  \"lang_en\": {},\n  \"auto_yaw_fix\": {},\n  \"ipd_mm\": {:.1},\n  \"neck_offset_cm\": {:.1},\n  \"ctrl_orient_mode\": {},\n  \"stick_deadzone\": {:.2},\n  \"stick_sens\": {:.2},\n  \"haptic_strength\": {:.2},\n  \"kinect_smooth\": {:.2},\n  \"kinect_center_z\": {:.2},\n  \"kinect_seated\": {},\n  \"kinect_mirror\": {},\n  \"kinect_auto_tilt\": {},\n  \"kinect_motor_locked\": {},\n  \"kinect_height\": {:.2},\n  \"cam_mode\": {},\n  \"ipd_shift\": {},\n  \"lens_scale\": {:.2},\n  \"offset_y\": {},\n  \"divider_px\": {},\n  \"hud_scale\": {:.2},\n  \"flip_180\": {},\n  \"roll_inv\": {},\n  \"phone_audio_muted\": {},\n  \"mic_on\": {},\n  \"radar_mode\": {},\n  \"floor_mode\": {},\n  \"cam_vr\": {},\n  \"alert_dist\": {:.2},\n  \"xinput_slot\": {},\n  \"left_stick_src\": {},\n  \"right_stick_src\": {},\n  \"stick_axis_map\": [{}],\n  \"stick_axis_inv\": [{}],\n  \"pad_map\": [{}]\n}}\n",
        st.lang_en, st.auto_yaw_fix, st.ipd_mm, st.neck_offset_cm, st.ctrl_orient_mode, st.stick_deadzone, st.stick_sens, st.haptic_strength, st.kinect_smooth, st.kinect_center_z,
        st.kinect_seated, st.kinect_mirror, st.kinect_auto_tilt, st.kinect_motor_locked, st.kinect_height, st.cam_mode,
        st.ipd_shift, st.lens_scale, st.offset_y, st.divider_px, st.hud_scale,
        st.flip_180, st.roll_inv, st.phone_audio_muted, st.mic_on,
        st.radar_mode, st.floor_mode, st.cam_vr, st.alert_dist,
        st.xinput_slot, st.left_stick_src, st.right_stick_src, ax_str.join(","), ainv_str.join(","), map_str.join(",")
    );
    let _ = std::fs::write(path, json);
}

fn json_num(txt: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\":", key);
    let pos = txt.find(&pat)?;
    let rest = &txt[pos + pat.len()..];
    let val: String = rest
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '.')
        .collect();
    if val.is_empty() { None } else { Some(val) }
}

fn json_bool(txt: &str, key: &str) -> Option<bool> {
    let pat = format!("\"{}\":", key);
    let pos = txt.find(&pat)?;
    let rest = &txt[pos + pat.len()..].trim_start();
    if rest.starts_with("true") { Some(true) }
    else if rest.starts_with("false") { Some(false) }
    else { None }
}

fn load_ui_cfg(root: &str, st: &mut AppState) {
    let path = format!(r"{}\vrfusion_ui_cfg.json", root);
    if let Ok(txt) = std::fs::read_to_string(path) {
        if let Some(v) = json_bool(&txt, "lang_en") { st.lang_en = v; }
        if let Some(v) = json_bool(&txt, "auto_yaw_fix") { st.auto_yaw_fix = v; }
        if let Some(v) = json_num(&txt, "ipd_mm").and_then(|s| s.parse().ok()) { st.ipd_mm = v; }
        if let Some(v) = json_num(&txt, "neck_offset_cm").and_then(|s| s.parse().ok()) { st.neck_offset_cm = v; }
        if let Some(v) = json_num(&txt, "ctrl_orient_mode").and_then(|s| s.parse().ok()) { st.ctrl_orient_mode = v; }
        if let Some(v) = json_num(&txt, "stick_deadzone").and_then(|s| s.parse().ok()) { st.stick_deadzone = v; }
        if let Some(v) = json_num(&txt, "stick_sens").and_then(|s| s.parse().ok()) { st.stick_sens = v; }
        if let Some(v) = json_num(&txt, "haptic_strength").and_then(|s| s.parse().ok()) { st.haptic_strength = v; }
        if let Some(v) = json_num(&txt, "kinect_smooth").and_then(|s| s.parse().ok()) { st.kinect_smooth = v; }
        if let Some(v) = json_num(&txt, "kinect_center_z").and_then(|s| s.parse().ok()) { st.kinect_center_z = v; }
        if let Some(v) = json_bool(&txt, "kinect_seated") { st.kinect_seated = v; }
        if let Some(v) = json_bool(&txt, "kinect_mirror") { st.kinect_mirror = v; }
        if let Some(v) = json_bool(&txt, "kinect_auto_tilt") { st.kinect_auto_tilt = v; }
        if let Some(v) = json_bool(&txt, "kinect_motor_locked") { st.kinect_motor_locked = v; }
        if let Some(v) = json_num(&txt, "kinect_height").and_then(|s| s.parse().ok()) { st.kinect_height = v; }
        if let Some(v) = json_num(&txt, "cam_mode").and_then(|s| s.parse().ok()) { st.cam_mode = v; }
        if let Some(v) = json_num(&txt, "ipd_shift").and_then(|s| s.parse().ok()) { st.ipd_shift = v; }
        if let Some(v) = json_num(&txt, "lens_scale").and_then(|s| s.parse().ok()) { st.lens_scale = v; }
        if let Some(v) = json_num(&txt, "offset_y").and_then(|s| s.parse().ok()) { st.offset_y = v; }
        if let Some(v) = json_num(&txt, "divider_px").and_then(|s| s.parse().ok()) { st.divider_px = v; }
        if let Some(v) = json_num(&txt, "hud_scale").and_then(|s| s.parse().ok()) { st.hud_scale = v; }
        if let Some(v) = json_bool(&txt, "flip_180") { st.flip_180 = v; }
        if let Some(v) = json_bool(&txt, "roll_inv") { st.roll_inv = v; }
        if let Some(v) = json_bool(&txt, "phone_audio_muted") { st.phone_audio_muted = v; }
        if let Some(v) = json_bool(&txt, "mic_on") { st.mic_on = v; }
        if let Some(v) = json_num(&txt, "radar_mode").and_then(|s| s.parse().ok()) { st.radar_mode = v; }
        if let Some(v) = json_num(&txt, "floor_mode").and_then(|s| s.parse().ok()) { st.floor_mode = v; }
        if let Some(v) = json_bool(&txt, "cam_vr") { st.cam_vr = v; }
        if let Some(v) = json_num(&txt, "alert_dist").and_then(|s| s.parse().ok()) { st.alert_dist = v; }
        if let Some(v) = json_num(&txt, "xinput_slot").and_then(|s| s.parse().ok()) { st.xinput_slot = v; }
        if let Some(v) = json_num(&txt, "left_stick_src").and_then(|s| s.parse().ok()) { st.left_stick_src = v; }
        if let Some(v) = json_num(&txt, "right_stick_src").and_then(|s| s.parse().ok()) { st.right_stick_src = v; }
        if let Some(pos) = txt.find("\"stick_axis_map\":") {
            if let Some(lb) = txt[pos..].find('[') {
                if let Some(rb) = txt[pos + lb..].find(']') {
                    for (i, tok) in txt[pos + lb + 1..pos + lb + rb].split(',').enumerate() {
                        if i < 4 { if let Ok(v) = tok.trim().parse::<i32>() { st.stick_axis_map[i] = v; } }
                    }
                }
            }
        }
        if let Some(pos) = txt.find("\"stick_axis_inv\":") {
            if let Some(lb) = txt[pos..].find('[') {
                if let Some(rb) = txt[pos + lb..].find(']') {
                    for (i, tok) in txt[pos + lb + 1..pos + lb + rb].split(',').enumerate() {
                        if i < 4 { if let Ok(v) = tok.trim().parse::<i32>() { st.stick_axis_inv[i] = if v < 0 { -1 } else { 1 }; } }
                    }
                }
            }
        }
        if let Some(pos) = txt.find("\"pad_map\":") {
            if let Some(lb) = txt[pos..].find('[') {
                if let Some(rb) = txt[pos + lb..].find(']') {
                    let inner = &txt[pos + lb + 1..pos + lb + rb];
                    for (i, tok) in inner.split(',').enumerate() {
                        if i < 16 {
                            if let Ok(v) = tok.trim().parse::<i32>() {
                                st.pad_map[i] = v;
                            }
                        }
                    }
                }
            }
        }
    }
}

fn apply_saved_driver_cfg(st: &AppState) {
    send_udp(DRIVER_PORT, &format!("SET_IPD {:.4}", st.ipd_mm / 1000.0));
    send_udp(DRIVER_PORT, &format!("SET_NECK_OFFSET {:.3}", st.neck_offset_cm / 100.0));
    send_udp(DRIVER_PORT, &format!("SET_CTRL_MODE {}", st.ctrl_orient_mode));
    send_udp(DRIVER_PORT, &format!("SET_DEADZONE {:.2}", st.stick_deadzone));
    send_udp(DRIVER_PORT, &format!("SET_STICK_SENS {:.2}", st.stick_sens));
    send_udp(DRIVER_PORT, &format!("SET_HAPTIC {:.2}", st.haptic_strength));
    send_udp(DRIVER_PORT, &format!("SET_SMOOTH {:.2}", st.kinect_smooth));
    send_udp(DRIVER_PORT, &format!("SET_CENTER_Z {:.2}", st.kinect_center_z));
    send_udp(DRIVER_PORT, &format!("SET_AUTO_YAW_FIX {}", if st.auto_yaw_fix { 1 } else { 0 }));
    send_udp(DRIVER_PORT, &format!("SET_KINECT_SEATED {}", if st.kinect_seated { 1 } else { 0 }));
    send_udp(DRIVER_PORT, &format!("SET_KINECT_MIRROR {}", if st.kinect_mirror { 1 } else { 0 }));
    send_udp(DRIVER_PORT, &format!("SET_KINECT_AUTO_TILT {}", if st.kinect_auto_tilt { 1 } else { 0 }));
    send_udp(DRIVER_PORT, &format!("SET_KINECT_MOTOR_LOCK {}", if st.kinect_motor_locked { 1 } else { 0 }));
    send_udp(DRIVER_PORT, &format!("SET_KINECT_HEIGHT {:.2}", st.kinect_height));
    send_udp(DRIVER_PORT, &format!("SET_CAM_MODE {}", st.cam_mode));
    send_udp(DRIVER_PORT, &format!("SET_XINPUT_IDX {}", st.xinput_slot));
    for i in 0..4 {
        send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} {}", i, st.stick_axis_map[i], st.stick_axis_inv[i]));
    }
    for (i, &act) in st.pad_map.iter().enumerate() {
        send_udp(DRIVER_PORT, &format!("MAP_BTN {} {}", i, act));
    }
}

fn apply_saved_overlay_cfg(st: &AppState) {
    send_udp(OVERLAY_PORT, &format!("RADAR_MODE={}", st.radar_mode));
    send_udp(OVERLAY_PORT, &format!("FLOOR_MODE={}", st.floor_mode));
    send_udp(OVERLAY_PORT, &format!("CAM_VR={}", if st.cam_vr { 1 } else { 0 }));
    send_udp(OVERLAY_PORT, &format!("ALERT_DIST={:.2}", st.alert_dist));
}

fn apply_saved_phone_cfg(st: &AppState) {
    send_phone_cmd(&st.phone_ip, &format!("SCALE {:.2}", st.lens_scale));
    send_phone_cmd(&st.phone_ip, &format!("OFFSET_Y {}", st.offset_y));
    send_phone_cmd(&st.phone_ip, &format!("DIVIDER {}", st.divider_px));
    send_phone_cmd(&st.phone_ip, &format!("IPD_SHIFT {}", st.ipd_shift));
    send_phone_cmd(&st.phone_ip, &format!("UI_SCALE {:.2}", st.hud_scale));
    send_phone_cmd(&st.phone_ip, if st.flip_180 { "SET_FLIP 1" } else { "SET_FLIP 0" });
    send_phone_cmd(&st.phone_ip, if st.roll_inv { "ROLL_INV 1" } else { "ROLL_INV 0" });
    send_phone_cmd(&st.phone_ip, if st.video_codec == "hevc" { "CODEC HEVC" } else { "CODEC H264" });
    send_phone_cmd(&st.phone_ip, if st.phone_audio_muted { "AUDIO_MUTE" } else { "AUDIO_UNMUTE" });
    send_phone_cmd(&st.phone_ip, if st.mic_on { "MIC_ON" } else { "MIC_OFF" });
    send_phone_cmd(&st.phone_ip, if st.lang_en { "LANG EN" } else { "LANG RU" });
}

fn vr_root_dir() -> String {
    if let Ok(exe) = std::env::current_exe() {
        // Check if running from vrfusion_ui/target/release/vrfusion_ui.exe or repo root
        for anc in exe.ancestors() {
            if anc.join("Start_VR_Session.bat").exists() {
                return anc.to_string_lossy().to_string();
            }
        }
    }
    r"F:\source\repos\VRFusion".to_string()
}

fn send_udp(port: u16, msg: &str) {
    let msg = msg.to_string();
    thread::spawn(move || {
        if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
            let _ = s.set_write_timeout(Some(Duration::from_millis(150)));
            let _ = s.send_to(msg.as_bytes(), format!("127.0.0.1:{}", port));
        }
    });
}

fn send_phone_cmd_udp(phone_ip: &str, cmd: &str) {
    let ip = phone_ip.to_string();
    let payload = format!("{}\n", cmd);
    thread::spawn(move || {
        if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
            let _ = s.send_to(payload.as_bytes(), format!("127.0.0.1:{}", PHONE_PORT));
            if !ip.is_empty() && !ip.starts_with("127.") {
                let _ = s.send_to(payload.as_bytes(), format!("{}:{}", ip, PHONE_PORT));
            }
        }
    });
}

fn send_phone_cmd(phone_ip: &str, cmd: &str) {
    let ip = phone_ip.to_string();
    let payload = format!("{}\n", cmd);
    thread::spawn(move || {
        // Primary: UDP (low latency)
        if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
            let _ = s.send_to(payload.as_bytes(), format!("127.0.0.1:{}", PHONE_PORT));
            if !ip.is_empty() && !ip.starts_with("127.") {
                let _ = s.send_to(payload.as_bytes(), format!("{}:{}", ip, PHONE_PORT));
            }
        }
        // Reliable TCP fallback (ADB forward or Wi-Fi)
        let local_addr: SocketAddr = format!("127.0.0.1:{}", PHONE_PORT).parse().unwrap();
        if let Ok(mut stream) = TcpStream::connect_timeout(&local_addr, Duration::from_millis(120)) {
            let _ = stream.write_all(payload.as_bytes());
        } else if !ip.is_empty() && !ip.starts_with("127.") {
            if let Ok(remote_addr) = format!("{}:{}", ip, PHONE_PORT).parse::<SocketAddr>() {
                if let Ok(mut stream) = TcpStream::connect_timeout(&remote_addr, Duration::from_millis(200)) {
                    let _ = stream.write_all(payload.as_bytes());
                }
            }
        }
    });
}

fn exact_adb_target(value: &str) -> Option<(String, Option<IpAddr>)> {
    if let Ok(endpoint) = value.parse::<SocketAddr>() {
        return (endpoint.port() != 0 && !endpoint.ip().is_unspecified())
            .then(|| (value.to_string(), Some(endpoint.ip())));
    }
    // A USB serial is an exact identifier, never a discovery pattern or a command flag.
    (value.len() <= 128 && !value.is_empty() && !value.starts_with('-')
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        .then(|| (value.to_string(), None))
}

fn parse_battery(output: &str) -> (Option<i32>, bool) {
    let level = output.lines().find_map(|line| line.trim().strip_prefix("level:")
        .and_then(|value| value.trim().parse::<i32>().ok()))
        .filter(|level| (0..=100).contains(level));
    let charging = output.lines().any(|line| matches!(line.trim(), "AC powered: true" | "USB powered: true" | "Wireless powered: true"));
    (level, charging)
}

fn start_telemetry_thread(state: Arc<Mutex<AppState>>) {
    thread::spawn(move || {
        loop {
            // 1. Poll Driver (9555)
            let mut drv_ok = false;
            let mut driver_sample = None;
            if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
                let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
                if sock.send_to(b"GET_STAT", format!("127.0.0.1:{}", DRIVER_PORT)).is_ok() {
                    let mut buf = [0u8; 1024];
                    if let Ok((n, _)) = sock.recv_from(&mut buf) {
                        let resp = String::from_utf8_lossy(&buf[..n]);
                        if let Some(body) = resp.strip_prefix("STAT:") {
                            drv_ok = true;
                            driver_sample = Some(DriverSample::parse(body, Instant::now()));
                            if let Ok(mut st) = state.lock() {
                                for pair in body.trim().split(';') {
                                    if let Some((k, v)) = pair.split_once('=') {
                                        match k {
                                            "YAW" => if let Ok(x) = v.parse() { st.yaw = x; },
                                            "PITCH" => if let Ok(x) = v.parse() { st.pitch = x; },
                                            "ROLL" => if let Ok(x) = v.parse() { st.roll = x; },
                                            "KINECT" => st.kinect_tracking = v == "1",
                                            "TILT" => if let Ok(x) = v.parse() { st.kinect_tilt = x; },
                                            "KX" => if let Ok(x) = v.parse() { st.kx = x; },
                                            "KY" => if let Ok(x) = v.parse() { st.ky = x; },
                                            "KZ" => if let Ok(x) = v.parse() { st.kz = x; },
                                            "KPITCH" => if let Ok(x) = v.parse() { st.kpitch = x; },
                                            "KROLL" => if let Ok(x) = v.parse() { st.kroll = x; },
                                            "PHONE_IP" => if !v.is_empty() && !v.starts_with("127.") { st.phone_ip = v.to_string(); },
                                            "BACK" => st.facing_back = v == "1",
                                            "YAWFIX" => if let Ok(x) = v.parse() { st.yaw_fix_deg = x; },
                                            _ => {}
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if drv_ok {
                        if sock.send_to(b"GET_PAD", format!("127.0.0.1:{}", DRIVER_PORT)).is_ok() {
                            let mut pbuf = [0u8; 512];
                            if let Ok((pn, _)) = sock.recv_from(&mut pbuf) {
                                let presp = String::from_utf8_lossy(&pbuf[..pn]);
                                if let Some(pbody) = presp.strip_prefix("PAD:") {
                                    if let Ok(mut st) = state.lock() {
                                        for pair in pbody.trim().split(';') {
                                            if let Some((k, v)) = pair.split_once('=') {
                                                match k {
                                                    "SLOT" => if let Ok(x) = v.parse() { st.active_pad_slot = x; },
                                                    "MASK" => if let Ok(x) = v.parse() { st.pad_mask = x; },
                                                    _ => {}
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Publish the current sample before potentially slow ADB commands.
            if let Ok(mut st) = state.lock() {
                st.driver_ok = drv_ok;
                st.imu_alive = driver_sample.is_some_and(|sample| sample.imu_is_current(Instant::now()));
                st.driver_sample = driver_sample;
                if !drv_ok {
                    st.kinect_tracking = false;
                    st.active_pad_slot = -1;
                    st.pad_mask = 0;
                }
            }

            // 2. Poll Rust VR Overlay (9557)
            let mut ovl_ok = false;
            if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
                let _ = sock.set_read_timeout(Some(Duration::from_millis(150)));
                if sock.send_to(b"PING", format!("127.0.0.1:{}", OVERLAY_PORT)).is_ok() {
                    let mut buf = [0u8; 256];
                    if let Ok((n, _)) = sock.recv_from(&mut buf) {
                        let resp = String::from_utf8_lossy(&buf[..n]);
                        if resp.starts_with("OVERLAY_OK") {
                            ovl_ok = true;
                        }
                    }
                }
            }

            if let Ok(mut st) = state.lock() {
                st.overlay_ok = ovl_ok;
            }

            thread::sleep(Duration::from_millis(350));
        }
    });
}

#[repr(C)]
#[derive(Default)]
struct XInputGamepad {
    w_buttons: u16,
    b_left_trigger: u8,
    b_right_trigger: u8,
    s_thumb_lx: i16,
    s_thumb_ly: i16,
    s_thumb_rx: i16,
    s_thumb_ry: i16,
}

#[repr(C)]
#[derive(Default)]
struct XInputState {
    dw_packet_number: u32,
    gamepad: XInputGamepad,
}

extern "system" {
    fn LoadLibraryA(lp_lib_file_name: *const u8) -> isize;
    fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const std::ffi::c_void;
}

type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

fn get_xinput_fn() -> Option<XInputGetStateFn> {
    static FN_CACHE: std::sync::OnceLock<Option<XInputGetStateFn>> = std::sync::OnceLock::new();
    *FN_CACHE.get_or_init(|| unsafe {
        for dll in [b"xinput1_4.dll\0".as_ptr(), b"xinput9_1_0.dll\0".as_ptr()] {
            let h = LoadLibraryA(dll);
            if h != 0 {
                let p = GetProcAddress(h, b"XInputGetState\0".as_ptr());
                if !p.is_null() {
                    return Some(std::mem::transmute::<*const std::ffi::c_void, XInputGetStateFn>(p));
                }
            }
        }
        None
    })
}

fn poll_local_xinput(req_slot: i32) -> (i32, u32, [f32; 6]) {
    let Some(xinput_get_state) = get_xinput_fn() else {
        return (-1, 0, [0.0; 6]);
    };
    let slots: Vec<u32> = if (0..=3).contains(&req_slot) {
        vec![req_slot as u32]
    } else {
        vec![0, 1, 2, 3]
    };
    for s in slots {
        let mut xs = XInputState::default();
        let res = unsafe { xinput_get_state(s, &mut xs) };
        if res == 0 {
            let b = xs.gamepad.w_buttons;
            let mut mask = 0u32;
            if (b & 0x1000) != 0 { mask |= 1 << 0; } // A
            if (b & 0x2000) != 0 { mask |= 1 << 1; } // B
            if (b & 0x4000) != 0 { mask |= 1 << 2; } // X
            if (b & 0x8000) != 0 { mask |= 1 << 3; } // Y
            if (b & 0x0100) != 0 { mask |= 1 << 4; } // LB
            if (b & 0x0200) != 0 { mask |= 1 << 5; } // RB
            if (b & 0x0020) != 0 { mask |= 1 << 6; } // Back
            if (b & 0x0010) != 0 { mask |= 1 << 7; } // Start
            if (b & 0x0040) != 0 { mask |= 1 << 8; } // L3
            if (b & 0x0080) != 0 { mask |= 1 << 9; } // R3
            if (b & 0x0001) != 0 { mask |= 1 << 10; } // D-Up
            if (b & 0x0002) != 0 { mask |= 1 << 11; } // D-Down
            if (b & 0x0004) != 0 { mask |= 1 << 12; } // D-Left
            if (b & 0x0008) != 0 { mask |= 1 << 13; } // D-Right
            if xs.gamepad.b_left_trigger > 120 { mask |= 1 << 14; } // LT
            if xs.gamepad.b_right_trigger > 120 { mask |= 1 << 15; } // RT
            let axes = [
                xs.gamepad.s_thumb_lx as f32 / 32767.0,
                xs.gamepad.s_thumb_ly as f32 / 32767.0,
                xs.gamepad.s_thumb_rx as f32 / 32767.0,
                xs.gamepad.s_thumb_ry as f32 / 32767.0,
                xs.gamepad.b_left_trigger as f32 / 255.0,
                xs.gamepad.b_right_trigger as f32 / 255.0,
            ];
            return (s as i32, mask, axes);
        }
    }
    (-1, 0, [0.0; 6])
}

struct VRFusionApp {
    state: Arc<Mutex<AppState>>,
    tab: Tab,
    root_dir: String,
    binding_vr_action: Option<i32>,
    binding_prev_mask: u32,
    binding_vr_axis: Option<usize>,
    last_win_sig: String,
    last_win_save: Instant,
    preview: bool,
    close_after: Option<Instant>,
    adb_target: String,
}

impl VRFusionApp {
    fn new(cc: &eframe::CreationContext<'_>, preview: bool, close_after: Option<Instant>) -> Self {
        // Load Segoe UI font for crisp Cyrillic rendering
        let mut fonts = egui::FontDefinitions::default();
        if let Ok(font_bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            fonts.font_data.insert("segoeui".to_owned(), egui::FontData::from_owned(font_bytes));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoeui".to_owned());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().insert(0, "segoeui".to_owned());
        }
        if let Ok(sym_bytes) = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
            fonts.font_data.insert("seguisym".to_owned(), egui::FontData::from_owned(sym_bytes));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(1, "seguisym".to_owned());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().insert(1, "seguisym".to_owned());
        }
        cc.egui_ctx.set_fonts(fonts);

        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = egui::Color32::from_rgb(11, 14, 20);
        visuals.panel_fill = egui::Color32::from_rgb(11, 14, 20);
        visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(20, 25, 36);
        visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(28, 35, 50);
        visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(38, 48, 68);
        visuals.widgets.active.bg_fill = egui::Color32::from_rgb(0, 160, 210);
        visuals.selection.bg_fill = egui::Color32::from_rgb(0, 180, 230);
        cc.egui_ctx.set_visuals(visuals);

        let root_dir = vr_root_dir();
        let mut init_state = AppState::default();
        if !preview {
            load_stream_cfg(&root_dir, &mut init_state);
            load_ui_cfg(&root_dir, &mut init_state);
        }
        let state = Arc::new(Mutex::new(init_state));
        if !preview {
            start_telemetry_thread(Arc::clone(&state));
        }

        Self {
            state,
            tab: Tab::Dashboard,
            root_dir,
            binding_vr_action: None,
            binding_prev_mask: 0,
            binding_vr_axis: None,
            last_win_sig: String::new(),
            last_win_save: Instant::now(),
            preview,
            close_after,
            adb_target: std::env::var("VRFUSION_ADB_SERIAL").ok().filter(|s| !s.trim().is_empty())
                .or_else(|| std::env::var("VRFUSION_PHONE_IP").ok().and_then(|host| host.parse::<IpAddr>().ok())
                    .map(|host| SocketAddr::new(host, 5555).to_string()))
                .unwrap_or_else(|| "192.168.31.6:5555".into()),
        }
    }

    fn check_adb(&mut self, en: bool) {
        let target = self.adb_target.trim();
        let Some((serial, endpoint)) = exact_adb_target(target) else {
            self.state.lock().unwrap().last_log = tr(en, "Некорректный IP:порт или USB-ID", "Invalid IP:port or USB serial").into();
            return;
        };
        let adb = format!(r"{}\platform-tools\adb.exe", self.root_dir);
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().unwrap();
            s.adb_pending = true;
            s.adb_checked = None;
            s.serial.clear();
            s.batt = None;
            s.last_log = tr(en, "Проверка выбранного устройства…", "Checking the selected device…").into();
        }
        thread::spawn(move || {
            if endpoint.is_some() {
                let _ = Command::new(&adb).args(["connect", &serial])
                    .creation_flags(CREATE_NO_WINDOW).output();
            }
            let ready = Command::new(&adb).args(["-s", &serial, "get-state"])
                .creation_flags(CREATE_NO_WINDOW).output().ok()
                .is_some_and(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "device");
            let battery = if ready {
                Command::new(&adb).args(["-s", &serial, "shell", "dumpsys", "battery"])
                    .creation_flags(CREATE_NO_WINDOW).output().ok().filter(|out| out.status.success())
                    .map(|out| parse_battery(&String::from_utf8_lossy(&out.stdout)))
                    .unwrap_or_default()
            } else { (None, false) };
            if let Ok(mut s) = state.lock() {
                s.adb_pending = false;
                if ready {
                    if let Some(ip) = endpoint { s.phone_ip = ip.to_string(); }
                    s.serial = serial;
                    s.adb_checked = Some(Instant::now());
                    s.batt = battery.0;
                    s.batt_charging = battery.1;
                    s.last_log = tr(en, "Выбранное устройство отвечает", "Selected device is responding").into();
                } else {
                    s.last_log = tr(en, "ADB не подтвердил выбранное устройство", "ADB could not verify the selected device").into();
                }
            }
        });
    }

    fn open_phone(&self, serial: &str, restart: bool, en: bool) {
        if self.preview || serial.is_empty() { return; }
        let adb = format!(r"{}\platform-tools\adb.exe", self.root_dir);
        let serial = serial.to_string();
        let state = Arc::clone(&self.state);
        thread::spawn(move || {
            let action = if restart {
                "am force-stop com.vrfusion.tracker; am start -n com.vrfusion.tracker/.MainActivity"
            } else { "am start -n com.vrfusion.tracker/.MainActivity" };
            let ok = Command::new(&adb).args(["-s", &serial, "shell", action])
                .creation_flags(CREATE_NO_WINDOW).output().ok().is_some_and(|out| {
                    out.status.success()
                        && !String::from_utf8_lossy(&out.stdout).contains("Error")
                        && !String::from_utf8_lossy(&out.stderr).contains("Error")
                });
            if let Ok(mut s) = state.lock() {
                s.last_log = if ok { tr(en, "Android принял команду запуска", "Android accepted the launch command") }
                    else { tr(en, "Не удалось запустить приложение на телефоне", "Could not open the phone app") }.into();
            }
        });
    }

    fn draw_vr_controller(
        ui: &mut egui::Ui,
        en: bool,
        is_left: bool,
        pad_map: &[i32; 16],
        pad_mask: u32,
        axis_map: &[i32; 4],
        axis_inv: &[i32; 4],
        phys_axes: &[f32; 6],
        binding_vr_axis: &mut Option<usize>,
        on_axis_action: &mut Option<(usize, i32, i32)>,
        binding_vr_action: &mut Option<i32>,
        binding_prev_mask: &mut u32,
        on_clear: &mut Option<usize>,
    ) {
        let phys_short = [
            "A", "B", "X", "Y", "LB", "RB", "Back", "Start",
            "L3", "R3", "D-Up", "D-Dn", "D-Lt", "D-Rt", "LT", "RT"
        ];
        let actions: [(i32, &str, f32, f32); 6] = if is_left {
            [
                (1,  tr(en, "Trigger (Курок)", "Trigger"),    0.50, 0.14),
                (11, tr(en, "Stick Click (Наж.)", "Stick click"), 0.56, 0.31),
                (4,  tr(en, "Y / B (Верхняя)", "Y / B (upper)"),    0.40, 0.33),
                (3,  tr(en, "X / A (Нижняя)", "X / A (lower)"),     0.32, 0.43),
                (5,  tr(en, "Menu (Меню)", "Menu"),        0.58, 0.45),
                (2,  tr(en, "Grip (Хват)", "Grip"),        0.67, 0.68),
            ]
        } else {
            [
                (6,  tr(en, "Trigger (Курок)", "Trigger"),    0.50, 0.14),
                (12, tr(en, "Stick Click (Наж.)", "Stick click"), 0.44, 0.31),
                (9,  tr(en, "B (Верхняя)", "B (upper)"),        0.60, 0.33),
                (8,  tr(en, "A (Нижняя)", "A (lower)"),         0.68, 0.43),
                (10, tr(en, "System (Меню)", "System"),      0.42, 0.45),
                (7,  tr(en, "Grip (Хват)", "Grip"),        0.33, 0.68),
            ]
        };

        let title = if is_left { tr(en, "[L] Левый VR-контроллер", "[L] Left VR controller") } else { tr(en, "[R] Правый VR-контроллер", "[R] Right VR controller") };
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(title).size(15.0).strong().color(egui::Color32::from_rgb(56, 189, 248)));
            ui.add_space(6.0);

            let desired = egui::vec2(260.0, 230.0);
            let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
            let painter = ui.painter_at(rect);

            painter.rect_filled(rect, 10.0, egui::Color32::from_rgb(13, 18, 28));
            painter.rect_stroke(rect, 10.0, egui::Stroke::new(1.0, egui::Color32::from_rgb(35, 45, 65)));

            let cx = rect.center().x;
            let top = rect.top();
            let w = rect.width();
            let h = rect.height();

            let ring_center = egui::pos2(cx, top + h * 0.26);
            painter.circle_stroke(ring_center, 46.0, egui::Stroke::new(8.0, egui::Color32::from_rgb(45, 55, 75)));
            painter.circle_stroke(ring_center, 46.0, egui::Stroke::new(1.5, egui::Color32::from_rgb(80, 100, 130)));

            let plate_rect = egui::Rect::from_center_size(egui::pos2(cx, top + h * 0.38), egui::vec2(82.0, 58.0));
            painter.rect_filled(plate_rect, 22.0, egui::Color32::from_rgb(28, 35, 50));
            painter.rect_stroke(plate_rect, 22.0, egui::Stroke::new(1.5, egui::Color32::from_rgb(65, 80, 105)));

            let handle_x = if is_left { cx + 4.0 } else { cx - 4.0 };
            let handle_rect = egui::Rect::from_center_size(egui::pos2(handle_x, top + h * 0.69), egui::vec2(44.0, 96.0));
            painter.rect_filled(handle_rect, 16.0, egui::Color32::from_rgb(24, 30, 44));
            painter.rect_stroke(handle_rect, 16.0, egui::Stroke::new(1.5, egui::Color32::from_rgb(60, 75, 98)));

            // Live stick tilt visualizer
            let ax_base = if is_left { 0 } else { 2 };
            let ax_x = axis_map[ax_base];
            let ax_y = axis_map[ax_base + 1];
            let sx = if ax_x >= 0 && ax_x < 6 { (phys_axes[ax_x as usize] * axis_inv[ax_base] as f32).clamp(-1.0, 1.0) } else { 0.0 };
            let sy = if ax_y >= 0 && ax_y < 6 { (phys_axes[ax_y as usize] * axis_inv[ax_base + 1] as f32).clamp(-1.0, 1.0) } else { 0.0 };

            let joy_viz_c = egui::pos2(if is_left { rect.left() + 42.0 } else { rect.right() - 42.0 }, rect.bottom() - 48.0);
            let joy_r = 25.0;
            painter.circle_filled(joy_viz_c, joy_r, egui::Color32::from_rgb(18, 24, 38));
            painter.circle_stroke(joy_viz_c, joy_r, egui::Stroke::new(1.2, egui::Color32::from_rgb(65, 85, 115)));
            painter.line_segment([egui::pos2(joy_viz_c.x - joy_r, joy_viz_c.y), egui::pos2(joy_viz_c.x + joy_r, joy_viz_c.y)], egui::Stroke::new(0.8, egui::Color32::from_rgb(45, 58, 80)));
            painter.line_segment([egui::pos2(joy_viz_c.x, joy_viz_c.y - joy_r), egui::pos2(joy_viz_c.x, joy_viz_c.y + joy_r)], egui::Stroke::new(0.8, egui::Color32::from_rgb(45, 58, 80)));

            let dot_pos = egui::pos2(joy_viz_c.x + sx * (joy_r - 5.0), joy_viz_c.y - sy * (joy_r - 5.0));
            let active_tilt = sx.abs() > 0.12 || sy.abs() > 0.12;
            let dot_col = if active_tilt { egui::Color32::from_rgb(52, 211, 153) } else { egui::Color32::from_rgb(56, 189, 248) };
            painter.line_segment([joy_viz_c, dot_pos], egui::Stroke::new(1.5, dot_col));
            painter.circle_filled(dot_pos, 4.5, dot_col);
            painter.text(
                egui::pos2(joy_viz_c.x, rect.bottom() - 12.0),
                egui::Align2::CENTER_CENTER,
                format!("{:+.2} {:+.2}", sx, sy),
                egui::FontId::monospace(9.5),
                egui::Color32::from_rgb(148, 163, 184),
            );

            for (act_id, short_lbl, nx, ny) in &actions {
                let pos = egui::pos2(rect.left() + w * nx, top + h * ny);
                let is_waiting = *binding_vr_action == Some(*act_id);
                let mapped_phys: Vec<usize> = pad_map.iter().enumerate()
                    .filter(|(_, &a)| a == *act_id)
                    .map(|(i, _)| i)
                    .collect();
                let is_pressed = mapped_phys.iter().any(|&i| (pad_mask & (1u32 << i)) != 0);

                let btn_rect = egui::Rect::from_center_size(pos, egui::vec2(32.0, 22.0));
                let resp = ui.interact(btn_rect, ui.id().with(("vr_dot", *act_id)), egui::Sense::click());
                if resp.clicked() {
                    *binding_vr_axis = None;
                    *binding_vr_action = Some(*act_id);
                    *binding_prev_mask = pad_mask;
                }

                let fill = if is_waiting {
                    egui::Color32::from_rgb(245, 158, 11)
                } else if is_pressed {
                    egui::Color32::from_rgb(16, 185, 129)
                } else if !mapped_phys.is_empty() {
                    egui::Color32::from_rgb(14, 116, 144)
                } else {
                    egui::Color32::from_rgb(38, 48, 68)
                };
                let stroke_col = if is_waiting || resp.hovered() {
                    egui::Color32::WHITE
                } else {
                    egui::Color32::from_rgb(125, 211, 252)
                };

                painter.rect_filled(btn_rect, 7.0, fill);
                painter.rect_stroke(btn_rect, 7.0, egui::Stroke::new(1.5, stroke_col));

                let badge_txt = if is_waiting {
                    "...".to_string()
                } else if let Some(&p) = mapped_phys.first() {
                    phys_short[p].to_string()
                } else {
                    "-".to_string()
                };
                painter.text(
                    pos,
                    egui::Align2::CENTER_CENTER,
                    badge_txt,
                    egui::FontId::proportional(11.0),
                    egui::Color32::WHITE,
                );
                resp.on_hover_text(format!("{} · {}", short_lbl, tr(en, "нажми, чтобы переназначить", "click to rebind")));
            }

            ui.add_space(6.0);
            let axis_names = ["LS-X", "LS-Y", "RS-X", "RS-Y", "LT", "RT"];
            let ax_base = if is_left { 0 } else { 2 };
            for (sub, ax_lbl) in [(0usize, tr(en, "Ось стика X (Влево/Вправо)", "Stick X axis (left/right)")), (1usize, tr(en, "Ось стика Y (Вверх/Вниз)", "Stick Y axis (up/down)"))] {
                let vr_ax = ax_base + sub;
                let cur_p = axis_map[vr_ax];
                let cur_inv = axis_inv[vr_ax];
                let is_wait = *binding_vr_axis == Some(vr_ax);
                let live_val = if cur_p >= 0 && cur_p < 6 { phys_axes[cur_p as usize].abs() } else { 0.0 };
                let p_txt = if cur_p >= 0 && cur_p < 6 {
                    format!("{}{}", if cur_inv < 0 { "-" } else { "" }, axis_names[cur_p as usize])
                } else {
                    tr(en, "Не назначено", "Not assigned").into()
                };
                let b_txt = if is_wait {
                    format!("{}: {}", ax_lbl, tr(en, "отклони стик", "move the stick"))
                } else {
                    format!("{}: [{}]", ax_lbl, p_txt)
                };
                ui.horizontal(|ui| {
                    let btn = egui::Button::new(egui::RichText::new(b_txt).size(12.0).color(egui::Color32::WHITE))
                        .fill(if is_wait {
                            egui::Color32::from_rgb(180, 83, 9)
                        } else if live_val > 0.25 {
                            egui::Color32::from_rgb(5, 150, 105)
                        } else {
                            egui::Color32::from_rgb(24, 34, 52)
                        })
                        .min_size(egui::vec2(204.0, 26.0));
                    if ui.add(btn).clicked() {
                        *binding_vr_action = None;
                        *binding_vr_axis = Some(vr_ax);
                    }
                    if cur_p >= 0 {
                        if ui.small_button(if cur_inv < 0 { "-1" } else { "+1" }).on_hover_text(tr(en, "Инверсия оси", "Invert axis")).clicked() {
                            *on_axis_action = Some((vr_ax, cur_p, -cur_inv));
                        }
                        if ui.small_button("×").on_hover_text(tr(en, "Отключить ось", "Disable axis")).clicked() {
                            *on_axis_action = Some((vr_ax, -1, 1));
                        }
                    }
                });
            }

            ui.add_space(4.0);
            for (act_id, label, _, _) in &actions {
                let is_waiting = *binding_vr_action == Some(*act_id);
                let mapped_phys: Vec<usize> = pad_map.iter().enumerate()
                    .filter(|(_, &a)| a == *act_id)
                    .map(|(i, _)| i)
                    .collect();
                let is_pressed = mapped_phys.iter().any(|&i| (pad_mask & (1u32 << i)) != 0);

                ui.horizontal(|ui| {
                    let mapped_str = if mapped_phys.is_empty() {
                        tr(en, "Не назначено", "Not assigned").to_string()
                    } else {
                        mapped_phys.iter().map(|&i| phys_short[i]).collect::<Vec<_>>().join(" + ")
                    };
                    let btn_txt = if is_waiting {
                        format!("{}: {}", label, tr(en, "нажми кнопку", "press a button"))
                    } else {
                        format!("{}: [{}]", label, mapped_str)
                    };
                    let btn = egui::Button::new(egui::RichText::new(btn_txt).size(12.5).color(egui::Color32::WHITE))
                        .fill(if is_waiting {
                            egui::Color32::from_rgb(180, 83, 9)
                        } else if is_pressed {
                            egui::Color32::from_rgb(5, 150, 105)
                        } else {
                            egui::Color32::from_rgb(28, 35, 50)
                        })
                        .min_size(egui::vec2(226.0, 27.0));
                    if ui.add(btn).clicked() {
                        *binding_vr_axis = None;
                        *binding_vr_action = Some(*act_id);
                        *binding_prev_mask = pad_mask;
                    }
                    if let Some(&first_phys) = mapped_phys.first() {
                        let _ = first_phys;
                        if ui.small_button("×").on_hover_text(tr(en, "Очистить", "Clear")).clicked() {
                            *on_clear = Some(*act_id as usize);
                        }
                    }
                });
            }
        });
    }

    fn status_pill(ui: &mut egui::Ui, label: &str, ok: bool, ok_color: egui::Color32) {
        let bg = if ok { ok_color.linear_multiply(0.18) } else { egui::Color32::from_rgb(30, 36, 48) };
        let fg = if ok { ok_color } else { egui::Color32::from_rgb(148, 163, 184) };
        egui::Frame::none()
            .fill(bg)
            .rounding(egui::Rounding::same(8.0))
            .stroke(egui::Stroke::new(1.0, if ok { ok_color } else { egui::Color32::from_rgb(51, 65, 85) }))
            .inner_margin(egui::Margin::symmetric(10.0, 5.0))
            .show(ui, |ui| {
                ui.label(egui::RichText::new(label).color(fg).strong().size(12.0));
            });
    }

    fn card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
        egui::Frame::none()
            .fill(egui::Color32::from_rgb(19, 24, 34))
            .rounding(egui::Rounding::same(12.0))
            .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(38, 47, 66)))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.label(egui::RichText::new(title).color(egui::Color32::from_rgb(0, 210, 255)).strong().size(14.0));
                ui.add_space(8.0);
                add_contents(ui);
            });
    }
}

impl eframe::App for VRFusionApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.paint(ctx);
    }
}

impl VRFusionApp {
    fn paint(&mut self, ctx: &egui::Context) {
        ctx.request_repaint_after(Duration::from_millis(120));
        let mut st = self.state.lock().unwrap().clone();
        let now = Instant::now();
        if self.close_after.is_some_and(|deadline| now >= deadline) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        st.driver_ok = st.driver_sample.is_some_and(|sample| sample.is_current(now));
        st.imu_alive = st.driver_sample.is_some_and(|sample| sample.imu_is_current(now));
        st.kinect_tracking &= st.driver_ok;
        let adb_fresh = st.adb_checked.is_some_and(|checked| now.saturating_duration_since(checked) < Duration::from_secs(30));
        if !adb_fresh || st.serial != self.adb_target.trim() {
            st.serial.clear();
            st.batt = None;
        }
        st.phone_connected = !st.serial.is_empty() || st.imu_alive;
        let en = st.lang_en;

        egui::TopBottomPanel::top("top_bar")
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(15, 19, 28)).inner_margin(egui::Margin::symmetric(18.0, 12.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("VRFusion").size(23.0).strong())
                            .on_hover_text(std::env::current_exe().map(|path| path.display().to_string()).unwrap_or_default());
                        ui.label(tr(en, "Панель управления VR", "VR Control Center"));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if en { "EN  /  RU" } else { "RU  /  EN" };
                        if ui.button(label).on_hover_text(tr(en, "Переключить язык", "Switch language")).clicked() {
                            let mut state = self.state.lock().unwrap();
                            state.lang_en = !en;
                            if !self.preview { save_ui_cfg(&self.root_dir, &state); }
                        }
                    });
                });
            });

        // Bottom Status Log
        egui::TopBottomPanel::bottom("log_bar")
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(15, 19, 28)).inner_margin(egui::Margin::symmetric(16.0, 8.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(tr(en, "СТАТУС:", "STATUS:")).strong().size(11.5).color(egui::Color32::from_rgb(100, 116, 139)));
                    let status = if self.preview {
                        tr(en, "Автономный просмотр: действия отключены", "Offline preview: actions are disabled")
                    } else if st.last_log.is_empty() {
                        tr(en, "Готово", "Ready")
                    } else {
                        &st.last_log
                    };
                    ui.label(egui::RichText::new(status).size(12.0).color(egui::Color32::from_rgb(203, 213, 225)));
                });
            });

        // Left Sidebar Navigation (VR controls on top, tabs at bottom-left)
        egui::SidePanel::left("sidebar")
            .exact_width(195.0)
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(14, 18, 26)).inner_margin(egui::Margin::same(12.0)))
            .show(ctx, |ui| {
                ui.add_space(6.0);
                let start_btn = egui::Button::new(egui::RichText::new(tr(en, "▶  Запустить VR", "▶  Start VR")).strong().color(egui::Color32::WHITE))
                    .fill(egui::Color32::from_rgb(5, 150, 105))
                    .rounding(8.0)
                    .min_size(egui::vec2(170.0, 38.0));
                let can_start = !self.preview && (!st.serial.is_empty() || self.adb_target.trim().is_empty());
                if ui.add_enabled(can_start, start_btn)
                    .on_disabled_hover_text(tr(en, "Проверь выбранный ADB-адрес или очисти поле для USB.", "Check the selected ADB target, or clear the field for USB."))
                    .clicked() {
                    let ps1 = format!(r"{}\Start_VR_Session.ps1", self.root_dir);
                    let mut launch = Command::new("powershell");
                    launch.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File", &ps1]);
                    if !st.serial.is_empty() {
                        launch.args(["-AdbSerial", &st.serial]);
                        if let Ok(endpoint) = st.serial.parse::<SocketAddr>() {
                            launch.args(["-PhoneAddress", &endpoint.ip().to_string()]);
                        }
                    }
                    let started = launch.creation_flags(CREATE_NO_WINDOW).spawn();
                    self.state.lock().unwrap().last_log = match started {
                        Ok(_) => tr(en, "Выполняется запуск VR-сессии", "Starting VR session").into(),
                        Err(error) => format!("{}: {}", tr(en, "Не удалось запустить сценарий", "Could not start the launcher"), error),
                    };
                }
                ui.add_space(6.0);
                let stop_btn = egui::Button::new(egui::RichText::new(tr(en, "⏹  Остановить VR", "⏹  Stop VR")).strong().color(egui::Color32::WHITE))
                    .fill(egui::Color32::from_rgb(185, 28, 28))
                    .rounding(8.0)
                    .min_size(egui::vec2(170.0, 36.0));
                if ui.add_enabled(!self.preview, stop_btn).clicked() {
                    let ps1 = format!(r"{}\Start_VR_Session.ps1", self.root_dir);
                    let stopped = Command::new("powershell")
                        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File", &ps1, "-Stop"])
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn();
                    self.state.lock().unwrap().last_log = match stopped {
                        Ok(_) => tr(en, "Отправлена команда остановки VR-сессии", "VR session stop requested").into(),
                        Err(error) => format!("{}: {}", tr(en, "Не удалось запустить сценарий остановки", "Could not launch the stop script"), error),
                    };
                }

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);
                ui.label(egui::RichText::new(tr(en, "РАЗДЕЛЫ", "SECTIONS")).small().strong());
                for (tab, ru, eng) in [
                    (Tab::Dashboard, "Обзор", "Overview"),
                    (Tab::Optics, "Шлем и видео", "Headset & video"),
                    (Tab::Controller, "Контроллер", "Controller"),
                    (Tab::Kinect, "Kinect и пол", "Kinect & floor"),
                    (Tab::Overlay, "VR-оверлей", "VR overlay"),
                ] {
                    let selected = self.tab == tab;
                    let fill = if selected { egui::Color32::from_rgb(0, 102, 145) } else { egui::Color32::from_rgb(24, 31, 44) };
                    let button = egui::Button::new(egui::RichText::new(tr(en, ru, eng)).strong())
                        .fill(fill).rounding(7.0).min_size(egui::vec2(170.0, 32.0));
                    if ui.add(button).clicked() { self.tab = tab; }
                    ui.add_space(3.0);
                }
            });

        // Main Content Area
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt(self.tab as u8).show(ui, |ui| {
                ui.add_space(6.0);
                ui.heading(tr(en, self.tab.title().0, self.tab.title().1));
                ui.add_space(8.0);
                ui.add_enabled_ui(!self.preview || self.tab == Tab::Dashboard, |ui| {
                match self.tab {
                    Tab::Dashboard => {
                        ui.horizontal_wrapped(|ui| {
                            Self::status_pill(ui,
                                if st.driver_ok { tr(en, "Драйвер отвечает", "Driver online") } else { tr(en, "Драйвер не отвечает", "Driver offline") },
                                st.driver_ok, egui::Color32::from_rgb(59, 228, 163));
                            Self::status_pill(ui,
                                if st.overlay_ok { tr(en, "Оверлей отвечает", "Overlay online") } else { tr(en, "Оверлей не отвечает", "Overlay offline") },
                                st.overlay_ok, egui::Color32::from_rgb(98, 185, 255));
                            Self::status_pill(ui,
                                if st.imu_alive { tr(en, "Движение шлема", "Head tracking") } else { tr(en, "Нет данных IMU", "No IMU data") },
                                st.imu_alive, egui::Color32::from_rgb(105, 217, 240));
                        });
                        ui.add_space(12.0);
                        ui.columns(2, |cols| {
                            Self::card(&mut cols[0], tr(en, "Шлем и поток", "Headset & stream"), |ui| {
                                let codec = if st.video_codec == "hevc" { "HEVC" } else { "H.264" };
                                ui.label(format!("{}: {} · {} FPS", tr(en, "Настроено", "Configured"), codec, st.stream_fps));
                                ui.label(tr(en, "Фактический FPS не измеряется", "Actual FPS is not measured"));
                                ui.separator();
                                if st.imu_alive {
                                    ui.label(format!("{} {:+.1}°   {} {:+.1}°   {} {:+.1}°",
                                        tr(en, "Поворот", "Yaw"), st.yaw, tr(en, "Наклон", "Pitch"), st.pitch,
                                        tr(en, "Крен", "Roll"), st.roll));
                                } else {
                                    ui.label(tr(en, "Ориентация: нет свежих данных", "Orientation: no recent data"));
                                }
                                if ui.add_enabled(!self.preview && st.imu_alive, egui::Button::new(tr(en, "Центрировать взгляд", "Recenter view"))).clicked() {
                                    send_phone_cmd(&st.phone_ip, "RECENTER");
                                    self.state.lock().unwrap().last_log = tr(en, "Запрошено центрирование взгляда", "Recenter requested").into();
                                }
                            });
                            Self::card(&mut cols[1], tr(en, "Kinect и радар", "Kinect & radar"), |ui| {
                                ui.label(if !st.driver_ok {
                                    tr(en, "Трекинг: нет связи с драйвером", "Tracking: driver unavailable")
                                } else if st.kinect_tracking {
                                    tr(en, "Трекинг тела активен", "Body tracking active")
                                } else {
                                    tr(en, "Трекинг тела не активен", "Body tracking inactive")
                                });
                                let dist = st.driver_sample.and_then(|sample| sample.obstacle_distance(now));
                                let text = match dist {
                                    Some(d) if d < st.alert_dist => format!("{}: {:.2} {}", tr(en, "Препятствие рядом", "Obstacle nearby"), d, tr(en, "м", "m")),
                                    Some(d) if d < 99.0 => format!("{}: {:.2} {}", tr(en, "Ближайшее препятствие", "Nearest obstacle"), d, tr(en, "м", "m")),
                                    Some(_) => tr(en, "Радар не обнаружил препятствий в зоне обзора", "Radar found no obstacles in view").into(),
                                    None => tr(en, "Радар: нет свежих измерений", "Radar: no recent measurements").into(),
                                };
                                if dist.is_some_and(|d| d < st.alert_dist) {
                                    ui.colored_label(egui::Color32::from_rgb(255, 131, 118), text);
                                } else { ui.label(text); }
                                ui.label(format!("{}: {:+.2} {}", tr(en, "Поправка пола (настройка)", "Floor offset (setting)"), st.kinect_height, tr(en, "м", "m")));
                                if let Some(distance) = st.driver_sample.and_then(|sample| sample.floor_distance(now)) {
                                    ui.label(format!("{}: {:.3} {}", tr(en, "Оптический центр Kinect → плоскость пола", "Kinect optical center → floor plane"), distance, tr(en, "м", "m")));
                                } else {
                                    ui.label(tr(en, "Измерение пола: нет свежих данных", "Floor measurement: no recent data"));
                                }
                                ui.label(tr(en, "Совпадение с реальным полом не проверено", "Physical floor alignment not verified"));
                            });
                        });
                        ui.add_space(12.0);
                        Self::card(ui, tr(en, "Телефон · ADB", "Phone · ADB"), |ui| {
                            ui.label(tr(en, "Укажи IP:порт или точный USB-ID. Очисти поле, чтобы запустить с единственным USB-устройством.", "Enter IP:port or an exact USB serial. Clear the field to start with a single USB device."));
                            ui.horizontal_wrapped(|ui| {
                                ui.add_enabled(!self.preview && !st.adb_pending, egui::TextEdit::singleline(&mut self.adb_target).desired_width(170.0));
                                if ui.add_enabled(!self.preview && !st.adb_pending && !self.adb_target.trim().is_empty(),
                                    egui::Button::new(tr(en, "Подключить / проверить", "Connect / check"))).clicked() {
                                    self.check_adb(en);
                                }
                                if ui.add_enabled(!self.preview && !st.serial.is_empty(), egui::Button::new(tr(en, "Открыть на телефоне", "Open on phone"))).clicked() {
                                    self.open_phone(&st.serial, false, en);
                                }
                            });
                            if !st.serial.is_empty() {
                                let battery = st.batt.map(|b| format!(" · {} {}%{}", tr(en, "заряд", "battery"), b, if st.batt_charging { " ↗" } else { "" })).unwrap_or_default();
                                ui.label(format!("ADB: {}{}", st.serial, battery));
                            } else {
                                ui.label(tr(en, "ADB: нет подтверждённого устройства", "ADB: no verified device"));
                            }
                        });
                        ui.add_space(12.0);
                        Self::card(ui, tr(en, "Настройки сессии", "Session settings"), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if ui.add_enabled(!self.preview && (st.driver_ok || st.overlay_ok || st.phone_connected), egui::Button::new(tr(en, "Применить сохранённые настройки", "Apply saved settings"))).clicked() {
                                    if st.driver_ok { apply_saved_driver_cfg(&st); }
                                    if st.overlay_ok { apply_saved_overlay_cfg(&st); }
                                    if st.phone_connected { apply_saved_phone_cfg(&st); }
                                    self.state.lock().unwrap().last_log = tr(en, "Настройки отправлены отвечающим модулям", "Settings sent to responding modules").into();
                                }
                                if ui.add_enabled(!self.preview && st.driver_ok, egui::Button::new(tr(en, "Сбросить поправку пола", "Reset floor offset"))).clicked() {
                                    let mut g = self.state.lock().unwrap();
                                    g.kinect_height = 0.0;
                                    save_ui_cfg(&self.root_dir, &g);
                                    send_udp(DRIVER_PORT, "KINECT_HEIGHT_ZERO");
                                }
                                if ui.add_enabled(!self.preview && st.driver_ok, egui::Button::new(tr(en, "Горизонт Kinect (0°)", "Level Kinect (0°)"))).clicked() {
                                    self.state.lock().unwrap().tilt_target = 0;
                                    send_udp(DRIVER_PORT, "KINECT_TILT_ZERO");
                                }
                            });
                        });
                    }

                    Tab::Optics => {
                        Self::card(ui, tr(en, "Оптика и дисплей телефона", "Phone Optics & Display"), |ui| {
                            let mut changed_ipd = false;
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Межзрачковое расстояние (IPD, мм):", "Interpupillary Distance (IPD, mm):"));
                                if ui.add(egui::Slider::new(&mut st.ipd_mm, 50.0..=80.0).step_by(0.5)).changed() {
                                    changed_ipd = true;
                                }
                            });
                            if changed_ipd {
                                { let mut g = self.state.lock().unwrap(); g.ipd_mm = st.ipd_mm; save_ui_cfg(&self.root_dir, &g); }
                                send_udp(DRIVER_PORT, &format!("SET_IPD {:.4}", st.ipd_mm / 1000.0));
                            }

                            let mut changed_neck = false;
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Смещение оси поворота головы (см):", "Head Neck-Pivot Offset (cm):"));
                                if ui.add(egui::Slider::new(&mut st.neck_offset_cm, 0.0..=15.0).step_by(0.5)).changed() {
                                    changed_neck = true;
                                }
                            });
                            if changed_neck {
                                { let mut g = self.state.lock().unwrap(); g.neck_offset_cm = st.neck_offset_cm; save_ui_cfg(&self.root_dir, &g); }
                                send_udp(DRIVER_PORT, &format!("SET_NECK_OFFSET {:.3}", st.neck_offset_cm / 100.0));
                            }

                            let mut changed_scale = false;
                            let mut stopped_scale = false;
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Масштаб изображения под линзы:", "Lens Image Scale:"));
                                let r = ui.add(egui::Slider::new(&mut st.lens_scale, 0.50..=1.30).step_by(0.01));
                                if r.changed() { changed_scale = true; }
                                if r.drag_stopped() { stopped_scale = true; }
                            });
                            if changed_scale {
                                { let mut g = self.state.lock().unwrap(); g.lens_scale = st.lens_scale; save_ui_cfg(&self.root_dir, &g); }
                                send_phone_cmd_udp(&st.phone_ip, &format!("SCALE {:.2}", st.lens_scale));
                            }
                            if stopped_scale {
                                send_phone_cmd(&st.phone_ip, &format!("SCALE {:.2}", st.lens_scale));
                            }

                            let mut changed_off = false;
                            let mut stopped_off = false;
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Вертикальное смещение (px):", "Vertical Offset (px):"));
                                let r = ui.add(egui::Slider::new(&mut st.offset_y, -300..=300));
                                if r.changed() { changed_off = true; }
                                if r.drag_stopped() { stopped_off = true; }
                            });
                            if changed_off {
                                { let mut g = self.state.lock().unwrap(); g.offset_y = st.offset_y; save_ui_cfg(&self.root_dir, &g); }
                                send_phone_cmd_udp(&st.phone_ip, &format!("OFFSET_Y {}", st.offset_y));
                            }
                            if stopped_off {
                                send_phone_cmd(&st.phone_ip, &format!("OFFSET_Y {}", st.offset_y));
                            }

                            let mut changed_div = false;
                            let mut stopped_div = false;
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Ширина разделителя (px):", "Center Divider Width (px):"));
                                let r = ui.add(egui::Slider::new(&mut st.divider_px, 0..=200));
                                if r.changed() { changed_div = true; }
                                if r.drag_stopped() { stopped_div = true; }
                            });
                            if changed_div {
                                { let mut g = self.state.lock().unwrap(); g.divider_px = st.divider_px; save_ui_cfg(&self.root_dir, &g); }
                                send_phone_cmd_udp(&st.phone_ip, &format!("DIVIDER {}", st.divider_px));
                            }
                            if stopped_div {
                                send_phone_cmd(&st.phone_ip, &format!("DIVIDER {}", st.divider_px));
                            }

                            let mut changed_shift = false;
                            let mut stopped_shift = false;
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Сдвиг IPD на телефоне (px):", "Phone IPD Shift (px):"));
                                let r = ui.add(egui::Slider::new(&mut st.ipd_shift, -100..=100));
                                if r.changed() { changed_shift = true; }
                                if r.drag_stopped() { stopped_shift = true; }
                            });
                            if changed_shift {
                                { let mut g = self.state.lock().unwrap(); g.ipd_shift = st.ipd_shift; save_ui_cfg(&self.root_dir, &g); }
                                send_phone_cmd_udp(&st.phone_ip, &format!("IPD_SHIFT {}", st.ipd_shift));
                            }
                            if stopped_shift {
                                send_phone_cmd(&st.phone_ip, &format!("IPD_SHIFT {}", st.ipd_shift));
                            }

                            let mut changed_hud = false;
                            let mut stopped_hud = false;
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Масштаб HUD на телефоне:", "Phone HUD Scale:"));
                                let r = ui.add(egui::Slider::new(&mut st.hud_scale, 0.50..=1.50).step_by(0.05));
                                if r.changed() { changed_hud = true; }
                                if r.drag_stopped() { stopped_hud = true; }
                            });
                            if changed_hud {
                                { let mut g = self.state.lock().unwrap(); g.hud_scale = st.hud_scale; save_ui_cfg(&self.root_dir, &g); }
                                send_phone_cmd_udp(&st.phone_ip, &format!("UI_SCALE {:.2}", st.hud_scale));
                            }
                            if stopped_hud {
                                send_phone_cmd(&st.phone_ip, &format!("UI_SCALE {:.2}", st.hud_scale));
                            }

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let flip_lbl = if st.flip_180 { tr(en, "🔄 Перевернуть 180°: ВКЛ", "180° flip: ON") } else { tr(en, "🔄 Перевернуть 180°: ВЫКЛ", "180° flip: OFF") };
                                if ui.selectable_label(st.flip_180, flip_lbl).clicked() {
                                    st.flip_180 = !st.flip_180;
                                    { let mut g = self.state.lock().unwrap(); g.flip_180 = st.flip_180; save_ui_cfg(&self.root_dir, &g); }
                                    send_phone_cmd(&st.phone_ip, if st.flip_180 { "SET_FLIP 1" } else { "SET_FLIP 0" });
                                }
                                let roll_lbl = if st.roll_inv { tr(en, "🔁 Инверсия Roll: ВКЛ", "Invert roll: ON") } else { tr(en, "🔁 Инверсия Roll: ВЫКЛ", "Invert roll: OFF") };
                                if ui.selectable_label(st.roll_inv, roll_lbl).clicked() {
                                    st.roll_inv = !st.roll_inv;
                                    { let mut g = self.state.lock().unwrap(); g.roll_inv = st.roll_inv; save_ui_cfg(&self.root_dir, &g); }
                                    send_phone_cmd(&st.phone_ip, if st.roll_inv { "ROLL_INV 1" } else { "ROLL_INV 0" });
                                }
                                if ui.button(tr(en, "↺ Сброс настроек линз", "↺ Reset Lens Settings")).clicked() {
                                    {
                                        let mut g = self.state.lock().unwrap();
                                        g.ipd_mm = 63.0; g.ipd_shift = 0; g.lens_scale = 1.0; g.offset_y = 0; g.divider_px = 0; g.hud_scale = 1.0; save_ui_cfg(&self.root_dir, &g);
                                    }
                                    send_udp(DRIVER_PORT, "SET_IPD 0.0630");
                                    send_phone_cmd(&st.phone_ip, "IPD_SHIFT 0");
                                    send_phone_cmd(&st.phone_ip, "SCALE 1.0");
                                    send_phone_cmd(&st.phone_ip, "OFFSET_Y 0");
                                    send_phone_cmd(&st.phone_ip, "DIVIDER 0");
                                    send_phone_cmd(&st.phone_ip, "UI_SCALE 1.0");
                                }
                            });
                        });

                        ui.add_space(12.0);
                        Self::card(ui, tr(en, "Видеопоток, Кодек (Декодер) и Аудио", "Video Stream, Codec & Audio"), |ui| {
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Быстрые пресеты:", "Quick presets:"));
                                if ui.button(tr(en, "⚡ Мин. задержка (H.264 • 25M • 120Гц)", "Low latency (H.264 · 25 Mbps · 120 FPS)")).clicked() {
                                    st.video_codec = "h264".into(); st.bitrate_mbps = 25; st.stream_fps = 120;
                                    { let mut g = self.state.lock().unwrap(); g.video_codec = "h264".into(); g.bitrate_mbps = 25; g.stream_fps = 120; }
                                    save_stream_cfg(&self.root_dir, "h264", 25, 120);
                                    send_phone_cmd(&st.phone_ip, "CODEC H264");
                                }
                                if ui.button(tr(en, "⚖ Баланс (HEVC • 50M • 90Гц)", "Balanced (HEVC · 50 Mbps · 90 FPS)")).clicked() {
                                    st.video_codec = "hevc".into(); st.bitrate_mbps = 50; st.stream_fps = 90;
                                    { let mut g = self.state.lock().unwrap(); g.video_codec = "hevc".into(); g.bitrate_mbps = 50; g.stream_fps = 90; }
                                    save_stream_cfg(&self.root_dir, "hevc", 50, 90);
                                    send_phone_cmd(&st.phone_ip, "CODEC HEVC");
                                }
                                if ui.button(tr(en, "💎 Макс. чёткость (HEVC • CQP • 120Гц)", "Max detail (HEVC · CQP · 120 FPS)")).clicked() {
                                    st.video_codec = "hevc".into(); st.bitrate_mbps = 0; st.stream_fps = 120;
                                    { let mut g = self.state.lock().unwrap(); g.video_codec = "hevc".into(); g.bitrate_mbps = 0; g.stream_fps = 120; }
                                    save_stream_cfg(&self.root_dir, "hevc", 0, 120);
                                    send_phone_cmd(&st.phone_ip, "CODEC HEVC");
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Видеокодек (NVENC / MediaCodec):", "Video codec (NVENC / MediaCodec):"));
                                if ui.selectable_label(st.video_codec == "h264", tr(en, "H.264 (AVC) — мин. задержка", "H.264 (AVC) — low latency")).clicked() {
                                    st.video_codec = "h264".into();
                                    self.state.lock().unwrap().video_codec = "h264".into();
                                    save_stream_cfg(&self.root_dir, &st.video_codec, st.bitrate_mbps, st.stream_fps);
                                    send_phone_cmd(&st.phone_ip, "CODEC H264");
                                    self.state.lock().unwrap().last_log = tr(en, "Выбран кодек H.264 (перезапустите VR-сессию для NVENC).", "H.264 selected. Restart the VR session to apply it to NVENC.").into();
                                }
                                if ui.selectable_label(st.video_codec == "hevc", tr(en, "HEVC (H.265) — выше чёткость", "HEVC (H.265) — higher detail")).clicked() {
                                    st.video_codec = "hevc".into();
                                    self.state.lock().unwrap().video_codec = "hevc".into();
                                    save_stream_cfg(&self.root_dir, &st.video_codec, st.bitrate_mbps, st.stream_fps);
                                    send_phone_cmd(&st.phone_ip, "CODEC HEVC");
                                    self.state.lock().unwrap().last_log = tr(en, "Выбран кодек HEVC H.265 (перезапустите VR-сессию для NVENC).", "HEVC selected. Restart the VR session to apply it to NVENC.").into();
                                }
                            });

                            ui.add_space(6.0);
                            let mut changed_br = false;
                            let mut slider_val = if st.bitrate_mbps == 0 { 150 } else { st.bitrate_mbps };
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Битрейт видео:", "Video bitrate:"));
                                if ui.add_enabled(st.bitrate_mbps != 0, egui::Slider::new(&mut slider_val, 10..=150).suffix(tr(en, " Мбит/с", " Mbps"))).changed() {
                                    st.bitrate_mbps = slider_val;
                                    changed_br = true;
                                }
                                let unlim = st.bitrate_mbps == 0;
                                if ui.selectable_label(unlim, tr(en, "∞ Без лимита (CQP)", "No bitrate cap (CQP)")).clicked() {
                                    st.bitrate_mbps = if unlim { 50 } else { 0 };
                                    changed_br = true;
                                }
                            });
                            if st.bitrate_mbps == 0 {
                                ui.label(egui::RichText::new(tr(en, "⚠ Режим без лимита (CQP 18) рекомендуется только по USB-кабелю — по Wi-Fi возможны фризы.", "CQP 18 works best over USB. Video may stutter over Wi-Fi.")).size(11.5).color(egui::Color32::from_rgb(251, 191, 36)));
                            }
                            if changed_br {
                                self.state.lock().unwrap().bitrate_mbps = st.bitrate_mbps;
                                save_stream_cfg(&self.root_dir, &st.video_codec, st.bitrate_mbps, st.stream_fps);
                            }

                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Частота потока (FPS):", "Configured stream rate (FPS):"));
                                for fps in [60, 90, 120] {
                                    if ui.selectable_label(st.stream_fps == fps, format!("{} FPS", fps)).clicked() {
                                        st.stream_fps = fps;
                                        self.state.lock().unwrap().stream_fps = fps;
                                        save_stream_cfg(&self.root_dir, &st.video_codec, st.bitrate_mbps, st.stream_fps);
                                    }
                                }
                            });

                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let aud_lbl = if st.phone_audio_muted { tr(en, "Звук на телефоне: ВЫКЛ (нажмите чтобы включить)", "Phone audio: OFF (click to enable)") } else { tr(en, "Звук на телефоне: ВКЛ (нажмите чтобы выключить)", "Phone audio: ON (click to disable)") };
                                if ui.button(aud_lbl).clicked() {
                                    st.phone_audio_muted = !st.phone_audio_muted;
                                    { let mut g = self.state.lock().unwrap(); g.phone_audio_muted = st.phone_audio_muted; save_ui_cfg(&self.root_dir, &g); }
                                    send_phone_cmd(&st.phone_ip, if st.phone_audio_muted { "AUDIO_MUTE" } else { "AUDIO_UNMUTE" });
                                }
                                let mic_lbl = if st.mic_on { tr(en, "Микрофон телефона: ВКЛ", "Phone microphone: ON") } else { tr(en, "Микрофон телефона: ВЫКЛ", "Phone microphone: OFF") };
                                if ui.button(mic_lbl).clicked() {
                                    st.mic_on = !st.mic_on;
                                    { let mut g = self.state.lock().unwrap(); g.mic_on = st.mic_on; save_ui_cfg(&self.root_dir, &g); }
                                    send_phone_cmd(&st.phone_ip, if st.mic_on { "MIC_ON" } else { "MIC_OFF" });
                                }
                            });
                        });

                        ui.add_space(12.0);
                        Self::card(ui, tr(en, "Подключение телефона (Wi-Fi / ADB)", "Phone Connection (Wi-Fi / ADB)"), |ui| {
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "IP телефона:", "Phone IP:"));
                                let mut ip_buf = st.phone_ip.clone();
                                if ui.add(egui::TextEdit::singleline(&mut ip_buf).desired_width(130.0)).changed() {
                                    self.state.lock().unwrap().phone_ip = ip_buf.clone();
                                }
                                if ui.button(tr(en, "🔌 Переподключить ADB", "🔌 Reconnect ADB")).clicked() {
                                    if !st.serial.is_empty() { self.open_phone(&st.serial, true, en); }
                                }
                            });
                        });
                    }

                    Tab::Controller => {
                        ctx.request_repaint_after(Duration::from_millis(16));

                        // Direct XInput polling so controller works even when SteamVR is OFF
                        let (local_slot, local_mask, local_axes) = if self.preview { (-1, 0, [0.0; 6]) } else { poll_local_xinput(st.xinput_slot) };
                        let eff_slot = if st.driver_ok && st.active_pad_slot >= 0 { st.active_pad_slot } else { local_slot };
                        let eff_mask = if local_slot >= 0 { local_mask } else if st.driver_ok { st.pad_mask } else { 0 };

                        // Handle ESC to cancel Wait-for-Key / Wait-for-Axis
                        if (self.binding_vr_action.is_some() || self.binding_vr_axis.is_some()) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                            self.binding_vr_action = None;
                            self.binding_vr_axis = None;
                        }

                        // Handle Wait-for-Axis capture
                        if let Some(vr_ax) = self.binding_vr_axis {
                            let mut best_p: Option<(usize, f32)> = None;
                            for (p_idx, &val) in local_axes.iter().enumerate() {
                                if val.abs() > 0.55 {
                                    if best_p.map_or(true, |(_, bv)| val.abs() > bv) {
                                        best_p = Some((p_idx, val.abs()));
                                    }
                                }
                            }
                            if let Some((p_idx, _)) = best_p {
                                {
                                    let mut g = self.state.lock().unwrap();
                                    g.stick_axis_map[vr_ax] = p_idx as i32;
                                    g.last_log = format!("{} #{} → VR #{}", tr(en, "Ось", "Axis"), p_idx, vr_ax);
                                    save_ui_cfg(&self.root_dir, &g);
                                }
                                st.stick_axis_map[vr_ax] = p_idx as i32;
                                send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} {}", vr_ax, p_idx, st.stick_axis_inv[vr_ax]));
                                self.binding_vr_axis = None;
                            }
                        }

                        // Handle Wait-for-Key button capture
                        if let Some(target_act) = self.binding_vr_action {
                            let newly_pressed = eff_mask & !self.binding_prev_mask;
                            self.binding_prev_mask = eff_mask;
                            if newly_pressed != 0 {
                                if let Some(phys_idx) = (0..16).find(|&b| (newly_pressed & (1u32 << b)) != 0) {
                                    let mut cleared_old = Vec::new();
                                    {
                                        let mut g = self.state.lock().unwrap();
                                        for i in 0..16 {
                                            if g.pad_map[i] == target_act && i != phys_idx {
                                                g.pad_map[i] = 0;
                                                st.pad_map[i] = 0;
                                                cleared_old.push(i);
                                            }
                                        }
                                        g.pad_map[phys_idx] = target_act;
                                        g.last_log = format!("{} #{} → VR #{}", tr(en, "Кнопка", "Button"), phys_idx, target_act);
                                        save_ui_cfg(&self.root_dir, &g);
                                    }
                                    st.pad_map[phys_idx] = target_act;
                                    for i in cleared_old {
                                        send_udp(DRIVER_PORT, &format!("MAP_BTN {} 0", i));
                                    }
                                    send_udp(DRIVER_PORT, &format!("MAP_BTN {} {}", phys_idx, target_act));
                                    self.binding_vr_action = None;
                                }
                            }
                        }

                        Self::card(ui, tr(en, "Контроллер (XInput -> Виртуальные VR-контроллеры)", "Controller (XInput -> Virtual VR Controllers)"), |ui| {
                            ui.horizontal(|ui| {
                                let slot_txt = if eff_slot >= 0 {
                                    format!("{} #{}", tr(en, "Слот геймпада", "Gamepad slot"), eff_slot)
                                } else {
                                    tr(en, "Геймпад XInput не обнаружен (проверьте USB / Bluetooth / эмулятор)", "No XInput gamepad found. Check USB, Bluetooth, or the emulator.").into()
                                };
                                let slot_col = if eff_slot >= 0 { egui::Color32::from_rgb(52, 211, 153) } else { egui::Color32::from_rgb(251, 191, 36) };
                                ui.label(egui::RichText::new(slot_txt).strong().color(slot_col));
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Выбор контроллера (XInput слот):", "Controller (XInput slot):"));
                                for (val, name) in [(-1, tr(en, "Авто", "Auto")), (0, tr(en, "Слот 0", "Slot 0")), (1, tr(en, "Слот 1", "Slot 1")), (2, tr(en, "Слот 2", "Slot 2")), (3, tr(en, "Слот 3", "Slot 3"))] {
                                    if ui.selectable_label(st.xinput_slot == val, name).clicked() {
                                        { let mut g = self.state.lock().unwrap(); g.xinput_slot = val; save_ui_cfg(&self.root_dir, &g); }
                                        send_udp(DRIVER_PORT, &format!("SET_XINPUT_IDX {}", val));
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Поворот контроллеров (Kinect):", "Controller orientation (Kinect):"));
                                if ui.selectable_label(st.ctrl_orient_mode == 0, tr(en, "Плечо-Предплечье-Кисть", "Shoulder / forearm / hand")).clicked() {
                                    st.ctrl_orient_mode = 0;
                                    { let mut g = self.state.lock().unwrap(); g.ctrl_orient_mode = 0; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, "SET_CTRL_MODE 0");
                                }
                                if ui.selectable_label(st.ctrl_orient_mode == 1, tr(en, "Только Кисть", "Hand only")).clicked() {
                                    st.ctrl_orient_mode = 1;
                                    { let mut g = self.state.lock().unwrap(); g.ctrl_orient_mode = 1; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, "SET_CTRL_MODE 1");
                                }
                            });
                            if st.ctrl_orient_mode == 1 {
                                ui.label(egui::RichText::new(tr(en, "⚠ Внимание: в режиме «Только Кисть» Kinect 360 даёт сильную дрожь и скачки при повороте руки.", "Hand-only mode can cause jitter during rotation on Kinect 360.")).size(11.5).color(egui::Color32::from_rgb(251, 191, 36)));
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Мёртвая зона:", "Stick Deadzone:"));
                                let mut dz = st.stick_deadzone;
                                if ui.add(egui::Slider::new(&mut dz, 0.0..=0.30).step_by(0.01).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).changed() {
                                    { let mut g = self.state.lock().unwrap(); g.stick_deadzone = dz; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_DEADZONE {:.2}", dz));
                                }
                                ui.add_space(10.0);
                                ui.label(tr(en, "Чувствительность:", "Sensitivity:"));
                                let mut sens = st.stick_sens;
                                if ui.add(egui::Slider::new(&mut sens, 0.50..=1.50).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).changed() {
                                    { let mut g = self.state.lock().unwrap(); g.stick_sens = sens; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_STICK_SENS {:.2}", sens));
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Виброотдача (Haptics):", "Haptic Vibration:"));
                                let mut hap = st.haptic_strength;
                                if ui.add(egui::Slider::new(&mut hap, 0.0..=1.0).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).changed() {
                                    { let mut g = self.state.lock().unwrap(); g.haptic_strength = hap; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_HAPTIC {:.2}", hap));
                                }
                                if ui.button("📳 L").clicked() { send_udp(DRIVER_PORT, "TEST_HAPTIC_L"); }
                                if ui.button("📳 R").clicked() { send_udp(DRIVER_PORT, "TEST_HAPTIC_R"); }
                                if ui.button(tr(en, "📳 Оба", "Test both")).clicked() { send_udp(DRIVER_PORT, "TEST_HAPTIC"); }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui.button(tr(en, "🔄 Поменять оси стиков (L <-> R)", "🔄 Swap Stick Axes (L <-> R)")).clicked() {
                                    st.stick_axis_map.swap(0, 2);
                                    st.stick_axis_map.swap(1, 3);
                                    st.stick_axis_inv.swap(0, 2);
                                    st.stick_axis_inv.swap(1, 3);
                                    {
                                        let mut g = self.state.lock().unwrap();
                                        g.stick_axis_map = st.stick_axis_map;
                                        g.stick_axis_inv = st.stick_axis_inv;
                                        save_ui_cfg(&self.root_dir, &g);
                                    }
                                    for i in 0..4 {
                                        send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} {}", i, st.stick_axis_map[i], st.stick_axis_inv[i]));
                                    }
                                }
                                ui.add_space(8.0);
                                ui.label(tr(en, "Пресеты:", "Presets:"));
                                if ui.button(tr(en, "🎮 Стандарт", "Default")).clicked() {
                                    let m = [8, 9, 3, 4, 2, 7, 5, 10, 11, 12, 0, 0, 0, 0, 1, 6];
                                    { let mut g = self.state.lock().unwrap(); g.pad_map = m; save_ui_cfg(&self.root_dir, &g); }
                                    st.pad_map = m;
                                    for (i, &act) in m.iter().enumerate() { send_udp(DRIVER_PORT, &format!("MAP_BTN {} {}", i, act)); }
                                }
                                if ui.button("💬 VRChat (D-Pad)").clicked() {
                                    let m = [8, 9, 0, 0, 2, 7, 5, 10, 11, 12, 0, 3, 4, 0, 1, 6];
                                    { let mut g = self.state.lock().unwrap(); g.pad_map = m; save_ui_cfg(&self.root_dir, &g); }
                                    st.pad_map = m;
                                    for (i, &act) in m.iter().enumerate() { send_udp(DRIVER_PORT, &format!("MAP_BTN {} {}", i, act)); }
                                }
                            });
                        });

                        ui.add_space(10.0);
                        Self::card(ui, tr(en, "Назначение кнопок (нажмите на кнопку на контроллере, затем нажмите клавишу на геймпаде)", "Button Remapping (click a VR button, then press a gamepad button)"), |ui| {
                            if self.binding_vr_action.is_some() || self.binding_vr_axis.is_some() {
                                ui.label(egui::RichText::new(tr(en, "⏳ Ожидание нажатия кнопки на геймпаде... (ESC — отмена)", "Press a gamepad button. Esc cancels.")).strong().size(14.0).color(egui::Color32::from_rgb(251, 191, 36)));
                                ui.add_space(6.0);
                            }

                            let mut clear_phys: Option<usize> = None;
                            let mut axis_action: Option<(usize, i32, i32)> = None;
                            ui.columns(2, |cols| {
                                Self::draw_vr_controller(&mut cols[0], en, true,  &st.pad_map, eff_mask, &st.stick_axis_map, &st.stick_axis_inv, &local_axes, &mut self.binding_vr_axis, &mut axis_action, &mut self.binding_vr_action, &mut self.binding_prev_mask, &mut clear_phys);
                                Self::draw_vr_controller(&mut cols[1], en, false, &st.pad_map, eff_mask, &st.stick_axis_map, &st.stick_axis_inv, &local_axes, &mut self.binding_vr_axis, &mut axis_action, &mut self.binding_vr_action, &mut self.binding_prev_mask, &mut clear_phys);
                            });

                            if let Some((vr_ax, p_ax, inv)) = axis_action {
                                {
                                    let mut g = self.state.lock().unwrap();
                                    g.stick_axis_map[vr_ax] = p_ax;
                                    g.stick_axis_inv[vr_ax] = inv;
                                    save_ui_cfg(&self.root_dir, &g);
                                }
                                send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} {}", vr_ax, p_ax, inv));
                            }

                            if let Some(act_id_u) = clear_phys {
                                let act_id = act_id_u as i32;
                                let mut cleared = Vec::new();
                                {
                                    let mut g = self.state.lock().unwrap();
                                    for i in 0..16 {
                                        if g.pad_map[i] == act_id {
                                            g.pad_map[i] = 0;
                                            st.pad_map[i] = 0;
                                            cleared.push(i);
                                        }
                                    }
                                    save_ui_cfg(&self.root_dir, &g);
                                }
                                for i in cleared {
                                    send_udp(DRIVER_PORT, &format!("MAP_BTN {} 0", i));
                                }
                            }

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if ui.add(egui::Button::new(tr(en, "↺ Сбросить настройки обоих контроллеров (Reset)", "↺ Reset Both Controllers")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                                    let def_map = [8, 9, 3, 4, 2, 7, 10, 5, 11, 12, 0, 0, 0, 0, 1, 6];
                                    {
                                        let mut g = self.state.lock().unwrap();
                                        g.pad_map = def_map;
                                        g.left_stick_src = 1;
                                        g.right_stick_src = 2;
                                        g.last_log = tr(en, "Раскладка обоих VR-контроллеров сброшена.", "Both controller layouts were reset.").into();
                                        save_ui_cfg(&self.root_dir, &g);
                                    }
                                    st.pad_map = def_map;
                                    st.stick_axis_map = [0, 1, 2, 3];
                                    st.stick_axis_inv = [1, 1, 1, 1];
                                    if let Ok(mut g) = self.state.lock() { g.stick_axis_map = [0, 1, 2, 3]; g.stick_axis_inv = [1, 1, 1, 1]; save_ui_cfg(&self.root_dir, &g); }
                                    self.binding_vr_action = None;
                                    self.binding_vr_axis = None;
                                    send_udp(DRIVER_PORT, "RESET_MAP");
                                    for i in 0..4 {
                                        send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} 1", i, i));
                                    }
                                }
                            });
                        });
                    }

                    Tab::Kinect => {
                        Self::card(ui, tr(en, "Трекинг тела Kinect 360", "Kinect 360 full-body tracking"), |ui| {
                            ui.horizontal(|ui| {
                                let mode_lbl = if st.kinect_seated { tr(en, "Режим: СИДЯ (Seated)", "Mode: seated") } else { tr(en, "Режим: СТОЯ (Полный FBT)", "Mode: standing (full body)") };
                                if ui.button(mode_lbl).clicked() {
                                    st.kinect_seated = !st.kinect_seated;
                                    { let mut g = self.state.lock().unwrap(); g.kinect_seated = st.kinect_seated; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_SEATED {}", if st.kinect_seated { 1 } else { 0 }));
                                }
                                let mir_lbl = if st.kinect_mirror { tr(en, "Зеркало: ВКЛ", "Mirror: ON") } else { tr(en, "Зеркало: ВЫКЛ", "Mirror: OFF") };
                                if ui.button(mir_lbl).clicked() {
                                    st.kinect_mirror = !st.kinect_mirror;
                                    { let mut g = self.state.lock().unwrap(); g.kinect_mirror = st.kinect_mirror; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_MIRROR {}", if st.kinect_mirror { 1 } else { 0 }));
                                }
                                let at_lbl = if st.kinect_auto_tilt { tr(en, "🎯 Авто-фокус: ВКЛ", "Auto-focus: ON") } else { tr(en, "🎯 Авто-фокус: ВЫКЛ", "Auto-focus: OFF") };
                                if ui.button(at_lbl).clicked() {
                                    st.kinect_auto_tilt = !st.kinect_auto_tilt;
                                    { let mut g = self.state.lock().unwrap(); g.kinect_auto_tilt = st.kinect_auto_tilt; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_AUTO_TILT {}", if st.kinect_auto_tilt { 1 } else { 0 }));
                                }
                                let lk_lbl = if st.kinect_motor_locked { tr(en, "🔒 Мотор: БЛОК", "Motor: locked") } else { tr(en, "🔓 Мотор: РАЗРЕШЁН", "Motor: unlocked") };
                                if ui.button(lk_lbl).clicked() {
                                    st.kinect_motor_locked = !st.kinect_motor_locked;
                                    { let mut g = self.state.lock().unwrap(); g.kinect_motor_locked = st.kinect_motor_locked; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_MOTOR_LOCK {}", if st.kinect_motor_locked { 1 } else { 0 }));
                                }
                            });

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(if st.driver_ok { format!("{}: {:+}°", tr(en, "Наклон мотора", "Motor tilt"), st.kinect_tilt) } else { tr(en, "Наклон мотора: нет данных", "Motor tilt: no data").into() });
                                if ui.add(egui::Slider::new(&mut st.tilt_target, -27..=27)).changed() {
                                    self.state.lock().unwrap().tilt_target = st.tilt_target;
                                    send_udp(DRIVER_PORT, &format!("KINECT_TILT_SET {}", st.tilt_target));
                                }
                                if ui.button("▲ +5°").clicked() {
                                    st.tilt_target = (st.tilt_target + 5).clamp(-27, 27);
                                    self.state.lock().unwrap().tilt_target = st.tilt_target;
                                    send_udp(DRIVER_PORT, &format!("KINECT_TILT_SET {}", st.tilt_target));
                                }
                                if ui.button("▼ -5°").clicked() {
                                    st.tilt_target = (st.tilt_target - 5).clamp(-27, 27);
                                    self.state.lock().unwrap().tilt_target = st.tilt_target;
                                    send_udp(DRIVER_PORT, &format!("KINECT_TILT_SET {}", st.tilt_target));
                                }
                                if ui.button(tr(en, "Горизонт (0°)", "Level (0°)")).clicked() {
                                    self.state.lock().unwrap().tilt_target = 0;
                                    send_udp(DRIVER_PORT, "KINECT_TILT_ZERO");
                                }
                            });

                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Центр игровой зоны (дистанция Z, м):", "Playspace Center Distance (Z, m):"));
                                let mut cz = st.kinect_center_z;
                                if ui.add(egui::Slider::new(&mut cz, 1.0..=3.5).step_by(0.05)).changed() {
                                    { let mut g = self.state.lock().unwrap(); g.kinect_center_z = cz; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_CENTER_Z {:.2}", cz));
                                }
if ui.button(tr(en, "📍 Я сейчас в центре", "📍 Set Current as Center")).clicked() {
                                    send_udp(DRIVER_PORT, "RECENTER_KINECT");
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let yaw_lbl = if st.auto_yaw_fix {
                                    tr(en, "🧭 Авто-коррекция дрейфа Yaw: ВКЛ", "🧭 Auto Yaw-Drift Fix: ON")
                                } else {
                                    tr(en, "🧭 Авто-коррекция дрейфа Yaw: ВЫКЛ", "🧭 Auto Yaw-Drift Fix: OFF")
                                };
                                if ui.selectable_label(st.auto_yaw_fix, yaw_lbl).clicked() {
                                    st.auto_yaw_fix = !st.auto_yaw_fix;
                                    { let mut g = self.state.lock().unwrap(); g.auto_yaw_fix = st.auto_yaw_fix; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_AUTO_YAW_FIX {}", if st.auto_yaw_fix { 1 } else { 0 }));
                                }
                                if ui.button(tr(en, "Сброс Yaw Fix", "Reset Yaw Fix")).clicked() {
                                    send_udp(DRIVER_PORT, "RESET_YAW_FIX");
                                }
                                let yaw_status = if st.kinect_tracking && st.imu_alive {
                                    format!("{:+.1}° · {}", st.yaw_fix_deg, if st.facing_back { tr(en, "Спиной к Kinect", "Facing away from Kinect") } else { tr(en, "Лицом к Kinect", "Facing Kinect") })
                                } else {
                                    tr(en, "Нет данных для коррекции поворота", "No yaw correction data").into()
                                };
                                ui.label(egui::RichText::new(yaw_status).size(11.5).color(egui::Color32::from_rgb(148, 163, 184)));
                            });

                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.label(format!("{}: {:+.2} {}", tr(en, "Поправка пола", "Floor offset"), st.kinect_height, tr(en, "м", "m")));
                                if ui.button(tr(en, "+5 см", "+5 cm")).clicked() {
                                    st.kinect_height += 0.05;
                                    { let mut g = self.state.lock().unwrap(); g.kinect_height = st.kinect_height; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_HEIGHT {:.2}", st.kinect_height));
                                }
                                if ui.button(tr(en, "Сброс (0)", "Reset (0)")).clicked() {
                                    st.kinect_height = 0.0;
                                    { let mut g = self.state.lock().unwrap(); g.kinect_height = 0.0; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, "SET_KINECT_HEIGHT 0.00");
                                }
                                if ui.button(tr(en, "-5 см", "-5 cm")).clicked() {
                                    st.kinect_height -= 0.05;
                                    { let mut g = self.state.lock().unwrap(); g.kinect_height = st.kinect_height; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_HEIGHT {:.2}", st.kinect_height));
                                }
                            });

                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Сглаживание скелета (Kinect):", "Skeleton Smoothing (Kinect):"));
                                let mut sm = st.kinect_smooth;
                                if ui.add(egui::Slider::new(&mut sm, 0.0..=0.90).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).changed() {
                                    { let mut g = self.state.lock().unwrap(); g.kinect_smooth = sm; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(DRIVER_PORT, &format!("SET_SMOOTH {:.2}", sm));
                                }
                                ui.label(egui::RichText::new(tr(en, "(0% = макс. реакция, 70%+ = без дрожи)", "(0% = fastest response; 70%+ = least jitter)")).size(11.0).color(egui::Color32::from_rgb(148, 163, 184)));
                            });

                            ui.add_space(8.0);
                            let cam_names = [tr(en, "ВЫКЛ", "OFF"), tr(en, "RGB Цвет", "RGB color"), tr(en, "3D Глубина", "3D depth"), tr(en, "ИК Ночь", "IR night"), tr(en, "PIP Окно", "Picture-in-picture")];
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Замена экрана телефона на Kinect:", "Use Kinect on the phone display:"));
                                for (m, name) in cam_names.iter().enumerate() {
                                    if ui.selectable_label(st.cam_mode == m as i32, *name).clicked() {
                                        st.cam_mode = m as i32;
                                        { let mut g = self.state.lock().unwrap(); g.cam_mode = m as i32; save_ui_cfg(&self.root_dir, &g); }
                                        send_udp(DRIVER_PORT, &format!("SET_CAM_MODE {}", m));
                                        send_phone_cmd(&st.phone_ip, &format!("SET_CAM_MODE {}", m));
                                    }
                                }
                            });
                        });
                    }

                    Tab::Overlay => {
                        Self::card(ui, tr(en, "Rust VR Оверлей: Радар препятствий, Пол и Камера в VR", "Rust VR Overlay: Room Radar, Floor Grid & Passthrough"), |ui| {
                            let mode_txt = [tr(en, "ВЫКЛ", "OFF"), tr(en, "АВТО (при сближении)", "AUTO (on proximity)"), tr(en, "ВСЕГДА ВКЛ", "ALWAYS ON")];
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "🛡 Радар комнаты в VR:", "Room radar in VR:"));
                                for (m, name) in mode_txt.iter().enumerate() {
                                    if ui.selectable_label(st.radar_mode == m as i32, *name).clicked() {
                                        st.radar_mode = m as i32;
                                        { let mut g = self.state.lock().unwrap(); g.radar_mode = m as i32; save_ui_cfg(&self.root_dir, &g); }
                                        send_udp(OVERLAY_PORT, &format!("RADAR_MODE={}", m));
                                    }
                                }
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "🌐 Сетка пола и объектов в VR:", "Floor and obstacle grid in VR:"));
                                for (m, name) in mode_txt.iter().enumerate() {
                                    if ui.selectable_label(st.floor_mode == m as i32, *name).clicked() {
                                        st.floor_mode = m as i32;
                                        { let mut g = self.state.lock().unwrap(); g.floor_mode = m as i32; save_ui_cfg(&self.root_dir, &g); }
                                        send_udp(OVERLAY_PORT, &format!("FLOOR_MODE={}", m));
                                    }
                                }
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "🎥 Камера Kinect (Passthrough) в VR:", "Kinect camera passthrough in VR:"));
                                if ui.selectable_label(!st.cam_vr, tr(en, "ВЫКЛ", "OFF")).clicked() {
                                    st.cam_vr = false;
                                    { let mut g = self.state.lock().unwrap(); g.cam_vr = false; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(OVERLAY_PORT, "CAM_VR=0");
                                }
                                if ui.selectable_label(st.cam_vr, tr(en, "ВКЛ", "ON")).clicked() {
                                    st.cam_vr = true;
                                    { let mut g = self.state.lock().unwrap(); g.cam_vr = true; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(OVERLAY_PORT, "CAM_VR=1");
                                }
                            });
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(tr(en, "Дистанция предупреждения (м):", "Proximity Alert Distance (m):"));
                                if ui.add(egui::Slider::new(&mut st.alert_dist, 0.30..=2.00).step_by(0.05)).changed() {
                                    { let mut g = self.state.lock().unwrap(); g.alert_dist = st.alert_dist; save_ui_cfg(&self.root_dir, &g); }
                                    send_udp(OVERLAY_PORT, &format!("ALERT_DIST={:.2}", st.alert_dist));
                                }
                            });
                        });
                    }
                }
                });
            });
        });

        if self.preview { return; }
        // Persist window size, position, and maximized state
        let win_rect = ctx.input(|i| i.viewport().inner_rect);
        let win_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let close_req = ctx.input(|i| i.viewport().close_requested());
        if let Some(r) = win_rect {
            let sig = format!("{:.0},{:.0},{:.0},{:.0},{}", r.min.x, r.min.y, r.width(), r.height(), if win_max { 1 } else { 0 });
            if (sig != self.last_win_sig && self.last_win_save.elapsed() >= Duration::from_millis(400)) || close_req {
                self.last_win_sig = sig;
                self.last_win_save = Instant::now();
                let wpath = format!(r"{}\vrfusion_ui_win.json", self.root_dir);
                let json = format!(
                    "{{\"x\":{:.0},\"y\":{:.0},\"w\":{:.0},\"h\":{:.0},\"max\":{}}}\n",
                    r.min.x, r.min.y, r.width(), r.height(), if win_max { "true" } else { "false" }
                );
                let _ = std::fs::write(wpath, json);
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let preview = std::env::var("VRFUSION_UI_OFFLINE_PREVIEW").as_deref() == Ok("1");
    let close_after = if preview {
        std::env::var("VRFUSION_UI_PREVIEW_SECONDS").ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|seconds| (1..=300).contains(seconds))
            .map(|seconds| Instant::now() + Duration::from_secs(seconds))
    } else { None };
    let root = vr_root_dir();
    let wpath = format!(r"{}\vrfusion_ui_win.json", root);
    let mut vp = egui::ViewportBuilder::default()
        .with_inner_size([1020.0, 680.0])
        .with_min_inner_size([860.0, 580.0]);
    if let Some(txt) = (!preview).then(|| std::fs::read_to_string(&wpath).ok()).flatten() {
        let w = json_num(&txt, "w").and_then(|s| s.parse::<f32>().ok()).unwrap_or(1020.0).max(860.0);
        let h = json_num(&txt, "h").and_then(|s| s.parse::<f32>().ok()).unwrap_or(680.0).max(580.0);
        vp = vp.with_inner_size([w, h]);
        if let (Some(x), Some(y)) = (
            json_num(&txt, "x").and_then(|s| s.parse::<f32>().ok()),
            json_num(&txt, "y").and_then(|s| s.parse::<f32>().ok()),
        ) {
            if x > -2000.0 && y > -2000.0 && x < 6000.0 && y < 4000.0 {
                vp = vp.with_position([x, y]);
            }
        }
        if json_bool(&txt, "max").unwrap_or(false) {
            vp = vp.with_maximized(true);
        }
    }

    let options = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };
    eframe::run_native(
        "VRFusion Control Center",
        options,
        Box::new(move |cc| Ok(Box::new(VRFusionApp::new(cc, preview, close_after)))),
    )
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_adb_selection_rejects_flags_and_invalid_endpoints() {
        let wifi = exact_adb_target("192.0.2.10:5555").unwrap();
        assert_eq!(wifi.0, "192.0.2.10:5555");
        assert_eq!(wifi.1, Some("192.0.2.10".parse().unwrap()));
        assert_eq!(exact_adb_target("Exact_Usb-123").unwrap().1, None);
        for rejected in ["", "-d", "--transport-id", "192.0.2.10", "0.0.0.0:5555", "192.0.2.10:0", "abc *", "wrong:65536"] {
            assert!(exact_adb_target(rejected).is_none(), "{rejected}");
        }
    }

    #[test]
    fn preview_renders_all_tabs_in_both_languages_without_writing_config() {
        let ctx = egui::Context::default();
        let dummy_root = std::env::temp_dir().join(format!("vrfusion-preview-test-{}", std::process::id()));
        assert!(!dummy_root.exists());
        let mut app = VRFusionApp {
            state: Arc::new(Mutex::new(AppState::default())),
            tab: Tab::Dashboard,
            root_dir: dummy_root.display().to_string(),
            binding_vr_action: None,
            binding_prev_mask: 0,
            binding_vr_axis: None,
            last_win_sig: String::new(),
            last_win_save: Instant::now() - Duration::from_secs(2),
            preview: true,
            close_after: None,
            adb_target: "192.0.2.10:5555".into(),
        };
        for en in [false, true] {
            app.state.lock().unwrap().lang_en = en;
            for tab in [Tab::Dashboard, Tab::Optics, Tab::Controller, Tab::Kinect, Tab::Overlay] {
                app.tab = tab;
                let output = ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(860.0, 580.0))),
                    ..Default::default()
                }, |ctx| app.paint(ctx));
                assert!(!output.shapes.is_empty());
            }
        }
        assert!(!dummy_root.exists());
        assert!(app.state.lock().unwrap().last_log.is_empty());
    }
}
