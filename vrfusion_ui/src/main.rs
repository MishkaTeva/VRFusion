#![windows_subsystem = "windows"]

use eframe::egui;
use std::io::Write;
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

mod adb_auto;
mod session_control;
mod telemetry;
use adb_auto::{AdbAuto, Status as AdbStatus};
use session_control::{Operation, Outcome, Status as SessionStatus};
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
    adb_target: String,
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
            adb_target: "192.168.31.6:5555".into(),
            serial: String::new(),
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
        "{{\n  \"adb_target\": \"{}\",\n  \"lang_en\": {},\n  \"auto_yaw_fix\": {},\n  \"ipd_mm\": {:.1},\n  \"neck_offset_cm\": {:.1},\n  \"ctrl_orient_mode\": {},\n  \"stick_deadzone\": {:.2},\n  \"stick_sens\": {:.2},\n  \"haptic_strength\": {:.2},\n  \"kinect_smooth\": {:.2},\n  \"kinect_center_z\": {:.2},\n  \"kinect_seated\": {},\n  \"kinect_mirror\": {},\n  \"kinect_auto_tilt\": {},\n  \"kinect_motor_locked\": {},\n  \"kinect_height\": {:.2},\n  \"cam_mode\": {},\n  \"ipd_shift\": {},\n  \"lens_scale\": {:.2},\n  \"offset_y\": {},\n  \"divider_px\": {},\n  \"hud_scale\": {:.2},\n  \"flip_180\": {},\n  \"roll_inv\": {},\n  \"phone_audio_muted\": {},\n  \"mic_on\": {},\n  \"radar_mode\": {},\n  \"floor_mode\": {},\n  \"cam_vr\": {},\n  \"alert_dist\": {:.2},\n  \"xinput_slot\": {},\n  \"left_stick_src\": {},\n  \"right_stick_src\": {},\n  \"stick_axis_map\": [{}],\n  \"stick_axis_inv\": [{}],\n  \"pad_map\": [{}]\n}}\n",
        st.adb_target, st.lang_en, st.auto_yaw_fix, st.ipd_mm, st.neck_offset_cm, st.ctrl_orient_mode, st.stick_deadzone, st.stick_sens, st.haptic_strength, st.kinect_smooth, st.kinect_center_z,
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
        if let Some((_, rest)) = txt.split_once("\"adb_target\":") {
            if let Some((target, _)) = rest.trim_start().strip_prefix('"').and_then(|value| value.split_once('"')) {
                if target.is_empty() || exact_adb_target(target).is_some() { st.adb_target = target.to_owned(); }
            }
        }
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

fn apply_adb_snapshot(st: &mut AppState, status: AdbStatus, preview: bool) -> AdbStatus {
    st.serial.clear();
    st.batt = None;
    st.batt_charging = false;
    let status = if preview || st.adb_target.is_empty() { AdbStatus::Disabled } else { status };
    if let AdbStatus::Connected { endpoint, ip, battery, charging } = &status {
        if !exact_adb_target(&st.adb_target).is_some_and(|(current, target_ip)| current == *endpoint && target_ip == *ip) {
            st.phone_connected = st.imu_alive;
            return AdbStatus::Waiting;
        }
        st.serial.clone_from(endpoint);
        st.batt = *battery;
        st.batt_charging = *charging;
        if let Some(ip) = ip { st.phone_ip = ip.to_string(); }
    }
    st.phone_connected = !st.serial.is_empty() || st.imu_alive;
    status
}

fn start_destination(st: &AppState) -> Option<(Option<String>, Option<String>)> {
    if st.adb_target.is_empty() {
        return Some((None, None)); // Explicit single-USB mode.
    }
    let (target, ip) = exact_adb_target(&st.adb_target)?;
    let serial = (st.serial == target).then(|| st.serial.clone());
    if serial.is_none() && ip.is_none() { return None; }
    Some((serial, ip.map(|ip| ip.to_string())))
}

fn exact_adb_target(value: &str) -> Option<(String, Option<IpAddr>)> {
    if let Ok(ip) = value.parse::<IpAddr>() {
        return adb_auto::allowed_wifi_ip(ip).then(|| (SocketAddr::new(ip, 5555).to_string(), Some(ip)));
    }
    if let Ok(endpoint) = value.parse::<SocketAddr>() {
        return (endpoint.port() != 0 && adb_auto::allowed_wifi_ip(endpoint.ip()))
            .then(|| (endpoint.to_string(), Some(endpoint.ip())));
    }
    // A USB serial is an exact identifier, never a discovery pattern or a command flag.
    (value.len() <= 128 && !value.is_empty() && !value.starts_with('-')
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        .then(|| (value.to_string(), None))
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
    adb_auto: Option<AdbAuto>,
    starting: Option<Receiver<Outcome>>,
    stopping: Option<Receiver<Outcome>>,
    session_outcome: Option<Outcome>,
    retry_stop_after_start: bool,
    manual_wifi_start: bool,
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
        visuals.window_fill = Self::BG;
        visuals.panel_fill = Self::BG;
        visuals.widgets.noninteractive.bg_fill = Self::PANEL;
        visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(35, 46, 61);
        visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(47, 64, 82);
        visuals.widgets.active.bg_fill = egui::Color32::from_rgb(40, 100, 97);
        visuals.selection.bg_fill = egui::Color32::from_rgb(41, 96, 95);
        cc.egui_ctx.set_visuals(visuals);

        let root_dir = vr_root_dir();
        let mut init_state = AppState::default();
        if !preview {
            load_stream_cfg(&root_dir, &mut init_state);
            load_ui_cfg(&root_dir, &mut init_state);
        }
        if !preview {
            let from_env = std::env::var("VRFUSION_ADB_SERIAL").ok()
                .or_else(|| std::env::var("VRFUSION_PHONE_IP").ok());
            if let Some((target, _)) = from_env.as_deref().and_then(exact_adb_target) {
                init_state.adb_target = target;
            }
        }
        let adb_target = init_state.adb_target.clone();
        let state = Arc::new(Mutex::new(init_state));
        let adb_auto = (!preview).then(|| {
            start_telemetry_thread(Arc::clone(&state));
            let worker = AdbAuto::new(PathBuf::from(&root_dir).join("platform-tools").join("adb.exe"));
            worker.set_target(&adb_target);
            worker
        });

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
            adb_target,
            adb_auto,
            starting: None,
            stopping: None,
            session_outcome: None,
            retry_stop_after_start: false,
            manual_wifi_start: false,
        }
    }

    fn set_adb_target(&mut self, en: bool) {
        let Some(worker) = &self.adb_auto else { return };
        let draft = self.adb_target.trim();
        let target = if draft.is_empty() {
            String::new()
        } else if let Some((target, _)) = exact_adb_target(draft) {
            target
        } else {
            self.state.lock().unwrap().last_log = tr(en, "Некорректный адрес или USB-ID", "Invalid address or USB serial").into();
            return;
        };
        {
            let mut s = self.state.lock().unwrap();
            s.adb_target = target.clone();
            save_ui_cfg(&self.root_dir, &s);
            s.last_log = if target.is_empty() {
                tr(en, "Автоподключение ADB выключено", "ADB auto-connect disabled")
            } else {
                tr(en, "Адрес сохранён, проверяю телефон", "Target saved, checking phone")
            }.into();
        }
        self.adb_target = target.clone();
        worker.set_target(&target);
        worker.retry_now();
    }

    fn poll_operation(slot: &mut Option<Receiver<Outcome>>, operation: Operation) -> Option<Outcome> {
        let result = slot.as_ref()?.try_recv();
        match result {
            Ok(outcome) => { *slot = None; Some(outcome) }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                Some(Outcome { operation, status: SessionStatus::Failed, detail: String::new() })
            }
        }
    }

    fn session_status(&self, en: bool) -> (&str, egui::Color32) {
        if self.preview {
            return (tr(en, "Автономный просмотр", "Offline preview"), Self::MUTED);
        }
        if self.retry_stop_after_start {
            return (tr(en, "Остановлю после регистрации", "Stop queued for startup"), Self::AMBER);
        }
        if self.stopping.is_some() {
            return (tr(en, "Останавливаю…", "Stopping…"), Self::AMBER);
        }
        if self.starting.is_some() {
            return (if self.manual_wifi_start { tr(en, "Запуск по Wi-Fi. Открой VRFusion на телефоне.", "Starting over Wi-Fi. Open VRFusion on the phone.") }
                else { tr(en, "Запускаю…", "Starting…") }, Self::ACCENT);
        }
        let Some(outcome) = &self.session_outcome else {
            return (tr(en, "Нет активной команды", "No command pending"), Self::MUTED);
        };
        match (&outcome.operation, &outcome.status) {
            (Operation::Start, SessionStatus::Started) if self.manual_wifi_start =>
                (tr(en, "Запуск принят. Открой VRFusion на телефоне.", "Launch accepted. Open VRFusion on the phone."), Self::ACCENT),
            (_, SessionStatus::Started) => (tr(en, "Запуск принят", "Launch accepted"), Self::ACCENT),
            (_, SessionStatus::AlreadyRunning) => (tr(en, "Сессия уже запущена", "Session already running"), Self::ACCENT),
            (_, SessionStatus::Stopped) => (tr(en, "Поток остановлен. SteamVR не закрывали", "Stream stopped. SteamVR was not closed"), Self::ACCENT),
            (_, SessionStatus::Idle) => (tr(en, "Нет управляемой сессии VRFusion", "No managed VRFusion session"), Self::MUTED),
            (Operation::Stop, SessionStatus::TimedOut) => (tr(en, "Остановка не подтверждена", "Stop not confirmed"), Self::AMBER),
            (Operation::Start, SessionStatus::TimedOut) => (tr(en, "Запуск не подтверждён", "Start not confirmed"), Self::AMBER),
            (Operation::Stop, SessionStatus::Failed) => (tr(en, "Ошибка остановки", "Stop failed"), Self::ALERT),
            (Operation::Start, SessionStatus::Failed) => (tr(en, "Ошибка запуска", "Start failed"), Self::ALERT),
        }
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

    const BG: egui::Color32 = egui::Color32::from_rgb(15, 20, 29);
    const PANEL: egui::Color32 = egui::Color32::from_rgb(25, 32, 45);
    const BORDER: egui::Color32 = egui::Color32::from_rgb(43, 56, 71);
    const ACCENT: egui::Color32 = egui::Color32::from_rgb(100, 228, 199);
    const INK: egui::Color32 = egui::Color32::from_rgb(231, 238, 246);
    const MUTED: egui::Color32 = egui::Color32::from_rgb(157, 175, 193);
    const ALERT: egui::Color32 = egui::Color32::from_rgb(255, 139, 128);
    const AMBER: egui::Color32 = egui::Color32::from_rgb(254, 200, 125);

    fn status_chip(ui: &mut egui::Ui, name: &str, value: &str, color: egui::Color32, hint: &str) {
        egui::Frame::none()
            .fill(Self::PANEL)
            .rounding(6.0)
            .inner_margin(egui::Margin::symmetric(8.0, 3.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(name).color(Self::MUTED).size(12.0));
                    ui.label(egui::RichText::new(value).color(color).size(12.0).strong());
                });
            })
            .response
            .on_hover_text(hint);
    }

    fn top_status_bar(&self, ctx: &egui::Context, st: &AppState, adb: &AdbStatus, en: bool) {
        let (phone, phone_color) = if self.preview {
            (tr(en, "Просмотр", "Preview"), Self::MUTED)
        } else {
            match adb {
                AdbStatus::Connected { ip: Some(_), .. } => ("Wi-Fi ADB", Self::ACCENT),
                AdbStatus::Connected { .. } => ("USB ADB", Self::ACCENT),
                _ if st.imu_alive => (tr(en, "Только IMU", "IMU only"), Self::ACCENT),
                AdbStatus::Waiting => (tr(en, "Подключаюсь…", "Connecting…"), Self::AMBER),
                AdbStatus::Unauthorized => (tr(en, "Нужен доступ", "Authorize"), Self::AMBER),
                AdbStatus::Offline => (tr(en, "Повтор…", "Retrying…"), Self::AMBER),
                AdbStatus::Unavailable(_) => (tr(en, "ADB недоступен", "ADB unavailable"), Self::ALERT),
                AdbStatus::Disabled => (tr(en, "Нет связи", "Offline"), Self::MUTED),
            }
        };
        let battery = st.batt.map_or_else(|| "—".into(), |b| {
            format!("{b}%{}", if st.batt_charging { " ⚡" } else { "" })
        });
        let battery_color = match st.batt {
            Some(0..=15) if !st.batt_charging => Self::ALERT,
            Some(_) => Self::ACCENT,
            None => Self::MUTED,
        };
        let health = |ready| if ready {
            (tr(en, "На связи", "Online"), Self::ACCENT)
        } else {
            (tr(en, "Нет ответа", "No response"), Self::MUTED)
        };
        let (driver, driver_color) = health(st.driver_ok);
        let (overlay, overlay_color) = health(st.overlay_ok);
        let log = if self.preview {
            tr(en, "Автономный просмотр: действия отключены", "Offline preview: actions are disabled")
        } else if st.last_log.is_empty() {
            tr(en, "Готово", "Ready")
        } else {
            &st.last_log
        };

        // This top-level panel is outside the page's scrolling area and never
        // depends on the selected tab. No "off" claim without a live probe.
        egui::TopBottomPanel::top("system_status")
            .frame(egui::Frame::none().fill(Self::BG).inner_margin(egui::Margin::symmetric(16.0, 5.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    Self::status_chip(ui, tr(en, "Телефон", "Phone"), phone, phone_color,
                        tr(en, "Связь с телефоном по ADB или данные IMU", "Phone link via ADB or IMU packets"));
                    Self::status_chip(ui, "SteamVR", driver, driver_color,
                        tr(en, "Ответ драйвера VRFusion в SteamVR", "Response from the VRFusion driver in SteamVR"));
                    Self::status_chip(ui, tr(en, "Оверлей", "Overlay"), overlay, overlay_color,
                        tr(en, "Ответ VR-оверлея", "Response from the VR overlay"));
                    Self::status_chip(ui, tr(en, "Заряд", "Battery"), &battery, battery_color,
                        tr(en, "Заряд телефона из свежих данных ADB", "Phone battery from current ADB data"));
                    ui.separator();
                    ui.add(egui::Label::new(egui::RichText::new(log).size(12.0).color(Self::MUTED)).truncate())
                        .on_hover_text(log);
                });
            });
    }

    fn metric_card(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
        egui::Frame::none()
            .fill(Self::PANEL)
            .stroke(egui::Stroke::new(1.0, Self::BORDER))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(12.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(107.0);
                ui.label(egui::RichText::new(title).color(Self::INK).size(15.0).strong());
                ui.add_space(5.0);
                body(ui);
            });
    }

    fn metric(ui: &mut egui::Ui, label: &str, value: impl Into<String>, color: egui::Color32) {
        let value = value.into();
        ui.horizontal(|ui| {
            let label_width = ui.available_width() * 0.47;
            ui.add_sized([label_width, 17.0], egui::Label::new(egui::RichText::new(label).color(Self::MUTED).size(12.0))
                .truncate()).on_hover_text(label);
            ui.add(egui::Label::new(egui::RichText::new(&value).color(color).size(13.0).strong())
                .truncate()).on_hover_text(value);
        });
    }

    fn health(ui: &mut egui::Ui, en: bool, label: &str, ready: bool) {
        Self::metric(ui, label, if ready { tr(en, "На связи", "Online") } else { tr(en, "Нет ответа", "No response") },
            if ready { Self::ACCENT } else { Self::MUTED });
    }

    fn card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
        egui::Frame::none()
            .fill(Self::PANEL)
            .rounding(9.0)
            .stroke(egui::Stroke::new(1.0, Self::BORDER))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.label(egui::RichText::new(title).color(Self::INK).strong().size(14.0));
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
        let now = Instant::now();
        if self.close_after.is_some_and(|deadline| now >= deadline) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let start_was_pending = self.starting.is_some();
        if let Some(outcome) = Self::poll_operation(&mut self.starting, Operation::Start) {
            self.session_outcome = Some(outcome);
        }
        if let Some(outcome) = Self::poll_operation(&mut self.stopping, Operation::Stop) {
            if outcome.status == SessionStatus::Idle && start_was_pending {
                // Stop can beat the new launcher to the ownership lock. Retry once
                // after the handshake rather than reporting a false successful Stop.
                self.retry_stop_after_start = true;
            } else {
                // A late Start cannot replace the result of the user's newer Stop.
                self.starting = None;
                self.session_outcome = Some(outcome);
            }
        }
        if self.retry_stop_after_start && self.starting.is_none() {
            self.retry_stop_after_start = false;
            self.stopping = Some(session_control::run(PathBuf::from(&self.root_dir), Operation::Stop, None, None));
        }
        let adb_status = self.adb_auto.as_ref().map(AdbAuto::status).unwrap_or(AdbStatus::Disabled);
        let mut st = self.state.lock().unwrap().clone();
        st.driver_ok = st.driver_sample.is_some_and(|sample| sample.is_current(now));
        st.imu_alive = st.driver_sample.is_some_and(|sample| sample.imu_is_current(now));
        st.kinect_tracking &= st.driver_ok;
        let adb_status = apply_adb_snapshot(&mut st, adb_status, self.preview);
        let en = st.lang_en;

        egui::TopBottomPanel::top("top_bar")
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(15, 19, 28)).inner_margin(egui::Margin::symmetric(18.0, 12.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("VR").size(20.0).strong().color(Self::ACCENT));
                    ui.label(egui::RichText::new("Fusion").size(20.0).strong().color(Self::INK))
                        .on_hover_text(std::env::current_exe().map(|path| path.display().to_string()).unwrap_or_default());
                    ui.separator();
                    ui.label(egui::RichText::new(tr(en, "Панель управления", "Control Center")).color(Self::MUTED).size(13.0));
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

        self.top_status_bar(ctx, &st, &adb_status, en);

        // Left Sidebar Navigation (VR controls on top, tabs at bottom-left)
        egui::SidePanel::left("sidebar")
            .exact_width(195.0)
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(14, 18, 26)).inner_margin(egui::Margin::same(12.0)))
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(tr(en, "СЕССИЯ", "SESSION")).small().strong().color(Self::MUTED));
                ui.add_space(6.0);
                let any_pending = self.starting.is_some() || self.stopping.is_some() || self.retry_stop_after_start;
                let destination = start_destination(&st);
                let can_start = !self.preview && !any_pending && destination.is_some();
                let start_btn = egui::Button::new(egui::RichText::new(tr(en, "▶  Запустить VR", "▶  Start VR")).strong().color(egui::Color32::from_rgb(10, 30, 30)))
                    .fill(Self::ACCENT)
                    .rounding(8.0)
                    .min_size(egui::vec2(170.0, 40.0));
                if ui.add_enabled(can_start, start_btn)
                    .on_disabled_hover_text(tr(en, "Укажи Wi-Fi IP или подтверди выбранный USB-ID.", "Specify a Wi-Fi IP or verify the selected USB serial."))
                    .clicked() {
                    if let Some((serial, ip)) = destination {
                        self.manual_wifi_start = serial.is_none() && ip.is_some();
                        self.session_outcome = None;
                        self.starting = Some(session_control::run(PathBuf::from(&self.root_dir), Operation::Start, serial, ip));
                    }
                }
                ui.add_space(5.0);
                let stop_btn = egui::Button::new(egui::RichText::new(tr(en, "■  Остановить поток", "■  Stop stream")).strong().color(egui::Color32::from_rgb(252, 184, 176)))
                    .fill(egui::Color32::from_rgb(51, 30, 37))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(104, 49, 56)))
                    .rounding(8.0)
                    .min_size(egui::vec2(170.0, 36.0));
                if ui.add_enabled(!self.preview && self.stopping.is_none() && !self.retry_stop_after_start, stop_btn).on_hover_text(tr(en, "SteamVR остаётся открыт", "SteamVR stays open")).clicked() {
                    self.session_outcome = None;
                    self.stopping = Some(session_control::run(PathBuf::from(&self.root_dir), Operation::Stop, None, None));
                }
                let (session, color) = self.session_status(en);
                let response = ui.label(egui::RichText::new(session).color(color).size(12.0));
                if let Some(outcome) = &self.session_outcome {
                    if !outcome.detail.is_empty() { response.on_hover_text(&outcome.detail); }
                }

                ui.add_space(9.0);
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
                    let fill = if selected { egui::Color32::from_rgb(32, 66, 70) } else { Self::PANEL };
                    let button = egui::Button::new(egui::RichText::new(tr(en, ru, eng)).strong()
                        .color(if selected { Self::ACCENT } else { Self::INK }))
                        .fill(fill).rounding(7.0).min_size(egui::vec2(170.0, 32.0));
                    if ui.add(button).clicked() { self.tab = tab; }
                    ui.add_space(3.0);
                }
            });

        // Main Content Area
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Self::BG).inner_margin(egui::Margin::symmetric(16.0, 12.0)))
            .show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt(self.tab as u8).show(ui, |ui| {
                ui.add_space(6.0);
                ui.heading(tr(en, self.tab.title().0, self.tab.title().1));
                ui.add_space(8.0);
                ui.add_enabled_ui(!self.preview || self.tab == Tab::Dashboard, |ui| {
                match self.tab {
                    Tab::Dashboard => {
                        ui.columns(2, |cols| {
                            Self::metric_card(&mut cols[0], tr(en, "Устройства", "Devices"), |ui| {
                                Self::health(ui, en, tr(en, "Драйвер", "Driver"), st.driver_ok);
                                Self::health(ui, en, tr(en, "VR-оверлей", "VR overlay"), st.overlay_ok);
                                let skeleton = if !st.driver_ok { "—" } else if st.kinect_tracking {
                                    tr(en, "Трекинг активен", "Tracking")
                                } else { tr(en, "Нет трекинга", "Not tracking") };
                                Self::metric(ui, "Kinect", skeleton, if st.kinect_tracking { Self::ACCENT } else { Self::MUTED });
                            });

                            Self::metric_card(&mut cols[1], tr(en, "Шлем и видео", "Headset & video"), |ui| {
                                let codec = if st.video_codec == "hevc" { "HEVC" } else { "H.264" };
                                Self::metric(ui, tr(en, "Настройки потока", "Stream settings"), format!("{codec} · {} FPS", st.stream_fps), Self::INK);
                                Self::metric(ui, tr(en, "Фактический FPS", "Actual FPS"), "—", Self::MUTED);
                                let pose = if st.imu_alive { format!("{:+.0}°   {:+.0}°   {:+.0}°", st.yaw, st.pitch, st.roll) } else { "—  /  —  /  —".into() };
                                Self::metric(ui, tr(en, "Поворот / наклон / крен", "Yaw / pitch / roll"), pose, if st.imu_alive { Self::ACCENT } else { Self::MUTED });
                                if ui.add_enabled(!self.preview && st.imu_alive, egui::Button::new(tr(en, "Центрировать", "Recenter"))).clicked() {
                                    send_phone_cmd(&st.phone_ip, "RECENTER");
                                    self.state.lock().unwrap().last_log = tr(en, "Запрошено центрирование взгляда", "Recenter requested").into();
                                }
                            });
                        });
                        ui.add_space(9.0);
                        ui.columns(2, |cols| {
                            Self::metric_card(&mut cols[0], tr(en, "Комната и пол", "Room & floor"), |ui| {
                                let dist = st.driver_sample.and_then(|sample| sample.obstacle_distance(now));
                                let near = dist.is_some_and(|d| d < st.alert_dist);
                                let radar = match dist {
                                    Some(d) if d < 99.0 => format!("{:.2} {}", d, tr(en, "м", "m")),
                                    Some(_) => tr(en, "В поле обзора нет объектов", "None detected in view").into(),
                                    None => tr(en, "Нет свежих данных", "No recent data").into(),
                                };
                                Self::metric(ui, if near { tr(en, "Препятствие рядом", "Obstacle nearby") } else { tr(en, "Радар", "Radar") }, radar, if near { Self::ALERT } else { Self::MUTED });
                                let floor = st.driver_sample.and_then(|sample| sample.floor_distance(now))
                                    .map(|distance| format!("{distance:.3} {}", tr(en, "м", "m"))).unwrap_or_else(|| "—".into());
                                Self::metric(ui, tr(en, "Kinect → плоскость пола", "Kinect → floor plane"), floor, Self::INK);
                                Self::metric(ui, tr(en, "Поправка (настройка)", "Offset (setting)"), format!("{:+.2} {}", st.kinect_height, tr(en, "м", "m")), Self::INK);
                                ui.label(egui::RichText::new(tr(en, "Совпадение реального и VR-пола не проверено", "Physical and VR floors not verified against each other")).size(11.0).color(Self::MUTED));
                            });

                            Self::metric_card(&mut cols[1], tr(en, "Телефон · ADB", "Phone · ADB"), |ui| {
                                let target_changed = self.adb_target.trim() != st.adb_target;
                                let (connection, color) = if self.preview {
                                    (tr(en, "Выключено в просмотре", "Disabled in preview"), Self::MUTED)
                                } else {
                                    match &adb_status {
                                        AdbStatus::Connected { .. } => (tr(en, "Подключён", "Connected"), Self::ACCENT),
                                        AdbStatus::Waiting => (tr(en, "Подключаюсь…", "Connecting…"), Self::AMBER),
                                        AdbStatus::Unauthorized => (tr(en, "Подтверди на телефоне", "Authorize on phone"), Self::AMBER),
                                        AdbStatus::Offline => (tr(en, "Нет связи, повторяю", "Offline, retrying"), Self::AMBER),
                                        AdbStatus::Disabled => (tr(en, "Авто отключено", "Auto-connect off"), Self::MUTED),
                                        AdbStatus::Unavailable(_) => (tr(en, "ADB недоступен", "ADB unavailable"), Self::ALERT),
                                    }
                                };
                                Self::metric(ui, tr(en, "Автоподключение", "Auto-connect"), connection, color);
                                if let AdbStatus::Unavailable(reason) = &adb_status {
                                    if !reason.is_empty() { ui.label(egui::RichText::new(tr(en, "Подробнее об ошибке", "Error details")).size(11.0).color(Self::ALERT)).on_hover_text(reason); }
                                }
                                let battery = st.batt.map(|b| format!("{b}%{}", if st.batt_charging { " ↗" } else { "" })).unwrap_or_else(|| "—".into());
                                Self::metric(ui, tr(en, "Заряд", "Battery"), battery, Self::INK);
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    let input_width = (ui.available_width() - 112.0).max(85.0);
                                    let field = egui::TextEdit::singleline(&mut self.adb_target)
                                        .hint_text("IP:5555 / USB-ID").char_limit(128).desired_width(input_width);
                                    let input = ui.add_enabled(!self.preview, field);
                                    let submit = ui.add_enabled(!self.preview,
                                        egui::Button::new(if target_changed { tr(en, "Сохранить", "Save") } else { tr(en, "Проверить", "Retry") }));
                                    if submit.clicked() || (!self.preview && input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        self.set_adb_target(en);
                                    }
                                });
                                if st.adb_target.is_empty() && !self.preview {
                                    ui.label(egui::RichText::new(tr(en, "Режим одного USB-устройства", "Single USB device mode")).size(11.0).color(Self::MUTED));
                                }
                            });
                        });

                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.add_enabled(!self.preview && !st.serial.is_empty(), egui::Button::new(tr(en, "Открыть на телефоне", "Open on phone"))).clicked() {
                                self.open_phone(&st.serial, false, en);
                            }
                            if ui.add_enabled(!self.preview && (st.driver_ok || st.overlay_ok || st.phone_connected), egui::Button::new(tr(en, "Применить настройки", "Apply settings"))).clicked() {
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
                            if ui.add_enabled(!self.preview && st.driver_ok, egui::Button::new(tr(en, "Горизонт Kinect", "Level Kinect"))).clicked() {
                                self.state.lock().unwrap().tilt_target = 0;
                                send_udp(DRIVER_PORT, "KINECT_TILT_ZERO");
                            }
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
                                if ui.button(tr(en, "Открыть VRFusion", "Open VRFusion")).clicked() {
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
        .with_inner_size([1024.0, 800.0])
        .with_min_inner_size([860.0, 580.0]);
    if let Some(txt) = (!preview).then(|| std::fs::read_to_string(&wpath).ok()).flatten() {
        let w = json_num(&txt, "w").and_then(|s| s.parse::<f32>().ok()).unwrap_or(1024.0).max(860.0);
        let h = json_num(&txt, "h").and_then(|s| s.parse::<f32>().ok()).unwrap_or(800.0).max(580.0);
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
        assert_eq!(exact_adb_target("192.0.2.10").unwrap().0, "192.0.2.10:5555");
        assert_eq!(exact_adb_target("Exact_Usb-123").unwrap().1, None);
        for rejected in ["", "-d", "--transport-id", "192.0.2.900", "0.0.0.0:5555", "192.0.2.10:0", "abc *", "wrong:65536"] {
            assert!(exact_adb_target(rejected).is_none(), "{rejected}");
        }
    }

    #[test]
    fn only_a_current_connected_adb_target_supplies_device_and_battery() {
        let mut st = AppState::default();
        assert!(st.serial.is_empty());
        st.adb_target = "192.0.2.10:5555".into();
        let connected = AdbStatus::Connected {
            endpoint: st.adb_target.clone(),
            ip: Some("192.0.2.10".parse().unwrap()),
            battery: Some(81),
            charging: true,
        };
        for status in [AdbStatus::Waiting, AdbStatus::Offline, AdbStatus::Unauthorized, AdbStatus::Disabled] {
            apply_adb_snapshot(&mut st, connected.clone(), false);
            assert!(st.phone_connected);
            assert_eq!(st.batt, Some(81));
            apply_adb_snapshot(&mut st, status, false);
            assert!(st.serial.is_empty() && st.batt.is_none() && !st.batt_charging && !st.phone_connected);
        }
        st.adb_target = "192.0.2.11:5555".into();
        st.imu_alive = true;
        assert_eq!(apply_adb_snapshot(&mut st, connected.clone(), false), AdbStatus::Waiting);
        assert!(st.serial.is_empty() && st.batt.is_none() && st.phone_connected);
        assert_eq!(apply_adb_snapshot(&mut st, connected, true), AdbStatus::Disabled);
    }

    #[test]
    fn direct_wifi_uses_saved_ip_without_a_stale_serial() {
        let mut st = AppState::default();
        st.adb_target = "192.0.2.10:5555".into();
        st.serial = "StaleUsb".into();
        assert_eq!(start_destination(&st), Some((None, Some("192.0.2.10".into()))));
        st.adb_target = "192.168.31.124:5555".into();
        assert_eq!(start_destination(&st), None);
        st.adb_target = "ExactUSB".into();
        assert_eq!(start_destination(&st), None);
        st.serial = "ExactUSB".into();
        assert_eq!(start_destination(&st), Some((Some("ExactUSB".into()), None)));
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
            adb_auto: None,
            starting: None,
            stopping: None,
            session_outcome: None,
            retry_stop_after_start: false,
            manual_wifi_start: false,
        };
        for en in [false, true] {
            app.state.lock().unwrap().lang_en = en;
            let labels = [
                tr(en, "Телефон", "Phone"), "SteamVR", tr(en, "Оверлей", "Overlay"), tr(en, "Заряд", "Battery"),
            ];
            for size in [[860.0, 580.0], [1024.0, 800.0]] {
                let mut fixed_row = None;
                for tab in [Tab::Dashboard, Tab::Optics, Tab::Controller, Tab::Kinect, Tab::Overlay] {
                    app.tab = tab;
                    for scroll in [false, true] {
                        let output = ctx.run(egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]))),
                            events: if scroll { vec![
                                egui::Event::PointerMoved(egui::pos2(size[0] * 0.6, size[1] * 0.6)),
                                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point,
                                    delta: egui::vec2(0.0, -180.0), modifiers: egui::Modifiers::NONE },
                            ] } else { Vec::new() },
                            ..Default::default()
                        }, |ctx| app.paint(ctx));
                        let row = labels.map(|label| {
                            output.shapes.iter().find_map(|clipped| match &clipped.shape {
                                egui::Shape::Text(text) if text.galley.text() == label && text.pos.y < 90.0 => {
                                    let bounds = text.visual_bounding_rect();
                                    assert!(bounds.left() >= 0.0 && bounds.right() <= size[0], "{label} left viewport");
                                    assert!(clipped.clip_rect.contains_rect(bounds), "{label} clipped");
                                    Some(text.pos)
                                }
                                _ => None,
                            }).unwrap_or_else(|| panic!("missing sticky status: {label}"))
                        });
                        if let Some(first) = fixed_row { assert_eq!(row, first, "sticky status moved"); }
                        else { fixed_row = Some(row); }
                    }
                }
            }
        }
        assert!(!dummy_root.exists());
        assert!(app.state.lock().unwrap().last_log.is_empty());
    }
}
