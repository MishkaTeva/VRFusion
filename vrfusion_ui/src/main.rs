#![windows_subsystem = "windows"]

use eframe::egui;
use std::borrow::Cow;
#[cfg(test)]
use std::collections::VecDeque;
#[cfg(test)]
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
#[cfg(test)]
use std::net::IpAddr;
#[cfg(test)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

mod adb_auto;
mod adb_client;
mod audio_ui;
mod lan_discovery;
mod text;
use text::Text;
mod session_control;
mod telemetry;
mod phone_hdr;
mod avatar_profile;
mod vrchat;
mod outbound;
mod process;
mod phone_target;
mod xinput;
mod config;
mod update_check;
use config::{ConfigKind, ConfigWriter, SaveRetry, resolve_start, ui_json, stream_json, load_ui_cfg, load_stream_cfg,
    json_num, json_bool, valid_profile_bitrate, valid_fps_cap, parse_fps_cap_input,
    apply_saved_driver_cfg, apply_saved_overlay_cfg, apply_saved_phone_cfg};
#[cfg(test)]
use config::{write_file_atomic, save_stream_cfg, saved_fps_cap, saved_radar_alert_distance, saved_phone_commands};
use outbound::{send_udp, send_phone_cmd, send_phone_cmd_udp, COMMAND_QUEUE_OVERLOADED, COMMAND_WORKER_UNAVAILABLE};
#[cfg(test)]
use outbound::{enqueue_command, enqueue_routed, phone_control_address, CommandQueue, OutboundCmd, MAX_COMMAND_QUEUE};
pub(crate) use process::{valid_usb_serial, run_process_with_timeout};
use phone_target::{parse_driver_binding, current_driver_binding, apply_adb_snapshot, start_destination, capability_phone_key, exact_adb_target};
#[cfg(test)]
use phone_target::selected_phone_key;
use xinput::poll_local_xinput;
use adb_auto::{AdbAuto, Status as AdbStatus};
use session_control::{Operation, Outcome, Status as SessionStatus};
use telemetry::{DriverSample, FrameDeliveryPath};

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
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
pub(crate) const PHONE_PORT: u16 = 9552;
const DEFAULT_PAD_MAP: [i32; 16] = [8, 9, 3, 4, 2, 7, 10, 5, 11, 12, 0, 0, 0, 0, 1, 6];
const VRCHAT_DPAD_PAD_MAP: [i32; 16] = [8, 9, 0, 0, 2, 7, 10, 5, 11, 12, 0, 3, 4, 0, 1, 6];
const KINECT_TILT_MIN: i32 = -27;
const KINECT_TILT_MAX: i32 = 27;
const KINECT_HEIGHT_MIN: f32 = -2.0;
const KINECT_HEIGHT_MAX: f32 = 2.0;
const CFG_SAVE_DEBOUNCE: Duration = Duration::from_millis(350);
const HELPER_CHECK_INTERVAL: Duration = Duration::from_secs(2);
const VRCHAT_SPAWN_RETRY_BACKOFF: Duration = Duration::from_secs(10);

fn kinect_tilt_command(deg: i32) -> String {
    format!("SET_KINECT_TILT {}", deg.clamp(KINECT_TILT_MIN, KINECT_TILT_MAX))
}

fn apply_default_controller_layout(st: &mut AppState) {
    st.pad_map = DEFAULT_PAD_MAP;
    st.left_stick_src = 1;
    st.right_stick_src = 2;
    st.stick_axis_map = [0, 1, 2, 3];
    st.stick_axis_inv = [1, 1, 1, 1];
}
const OVERLAY_PORT: u16 = 9557;
const RADAR_ALERT_MIN_METERS: f32 = 0.10;
const RADAR_ALERT_MAX_METERS: f32 = 2.00;
// Match the launcher's finite decimal input range, not a list of display modes.
// The driver's source rate and the phone's active refresh rate are separate runtime bounds.
const STREAM_FPS_MIN: f64 = 1.0;
const STREAM_FPS_MAX: f64 = 240.0;
const STREAM_FPS_DEFAULT: f64 = 120.0;

fn format_phone_refresh(caps: Option<&phone_hdr::Capabilities>, en: bool) -> String {
    let fmt = |milli: Option<u64>| milli.map(|v| {
        let text = format!("{}.{:03}", v / 1000, v % 1000);
        let number = text.trim_end_matches('0').trim_end_matches('.');
        if en { number.to_owned() } else { number.replace('.', ",") }
    }).unwrap_or_else(|| "—".into());
    format!("{} / {} {}", fmt(caps.and_then(|c| c.display_millihz)),
        fmt(caps.and_then(|c| c.display_max_millihz)), Text::DisplayHz.get(en))
}

fn format_phone_refresh_status(fresh: Option<&phone_hdr::Capabilities>, last: Option<&phone_hdr::Capabilities>, en:bool) -> String {
    if let Some(fresh)=fresh { return format_phone_refresh(Some(fresh),en); }
    if let Some(last)=last {
        return format!("— / {} {} ({})",format_dolby_check_rate(last.display_max_millihz,en),Text::DisplayHz.get(en),Text::LastVerifiedShort.get(en));
    }
    format_phone_refresh(None,en)
}

fn format_decoder_capability(cap: phone_hdr::DecoderCapability, en: bool) -> String {
    match cap.supported {
        Some(true) => match cap.advertised_max_millifps {
            Some(max) => {
                let text = format!("{}.{:03}", max / 1000, max % 1000);
                let number = text.trim_end_matches('0').trim_end_matches('.');
                let number = if en { number.to_owned() } else { number.replace('.', ",") };
                format!("{} ({} {number} FPS)", Text::DecoderSupported.get(en), Text::DecoderAdvertisedUpTo.get(en))
            },
            None => Text::DecoderSupported.get(en).into(),
        },
        Some(false) => Text::DecoderUnsupported.get(en).into(),
        None => "—".into(),
    }
}

fn dolby_check_label(value: Option<bool>, en: bool) -> &'static str {
    match value { Some(true) => Text::DecoderSupported.get(en), Some(false) => Text::DecoderUnsupported.get(en), None => Text::DolbyCheckUnknown.get(en) }
}

fn format_dolby_check_rate(millifps: Option<u64>, en: bool) -> String {
    millifps.map(|v| {
        let text = format!("{}.{:03}", v / 1000, v % 1000);
        let number = text.trim_end_matches('0').trim_end_matches('.');
        if en { number.to_owned() } else { number.replace('.', ",") }
    }).unwrap_or_else(|| "—".into())
}

fn format_phone_render_ceiling(caps: Option<&phone_hdr::Capabilities>) -> (String, String) {
    let resolution = caps.and_then(|c| c.display_dimensions)
        .map(|(width, height)| format!("{width}×{height}")).unwrap_or_else(|| "—".into());
    let square = caps.and_then(|c| c.recommended_eye_ceiling())
        .map(|edge| format!("{edge}×{edge}")).unwrap_or_else(|| "—".into());
    (resolution, square)
}

fn fps_cap_control(fps: &mut f64) -> egui::DragValue<'_> {
    egui::DragValue::new(fps).range(STREAM_FPS_MIN..=STREAM_FPS_MAX)
        .speed(0.1).fixed_decimals(3)
        .custom_parser(parse_fps_cap_input)
}

fn radar_alert_slider(distance: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(distance, RADAR_ALERT_MIN_METERS..=RADAR_ALERT_MAX_METERS)
        .step_by(0.01)
        .fixed_decimals(2)
}

fn radar_alert_command(distance: f32) -> String {
    format!("ALERT_DIST={distance:.2}")
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Dashboard,
    Optics,
    Controller,
    Kinect,
    Overlay,
}

impl Tab {
    fn title(self) -> Text {
        match self {
            Self::Dashboard => Text::TitleDashboard,
            Self::Optics => Text::TitleOptics,
            Self::Controller => Text::TitleController,
            Self::Kinect => Text::TitleKinect,
            Self::Overlay => Text::TitleOverlay,
        }
    }
}

#[derive(Clone, Copy)]
enum Notice {
    Message(Text),
    Mapping { label: Text, from: usize, to: usize },
}

impl Notice {
    fn render(self, english: bool) -> Cow<'static, str> {
        match self {
            Self::Message(text) => Cow::Borrowed(text.get(english)),
            Self::Mapping { label, from, to } =>
                Cow::Owned(format!("{} #{from} → VR #{to}", label.get(english))),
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
    // A LAN discovery selection never enables background ADB connection.
    // The user's explicit Start or ADB Retry remains required.
    lan_selection: bool,
    serial: String,
    phone_ip: String,
    driver_binding: Option<(Instant, Option<Ipv4Addr>)>,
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
    audio_preferences: audio_ui::Preferences,
    tilt_target: i32,

    // Video stream settings
    video_codec: String,
    bitrate_mbps: i32,
    stream_fps: f64,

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
    last_log: Option<Notice>,
    ui_cfg_save_failed: bool,
    stream_cfg_save_failed: bool,
    win_cfg_save_failed: bool,
    command_overload_until: Option<Instant>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            driver_ok: false,
            overlay_ok: false,
            phone_connected: false,
            adb_target: "192.168.31.6:5555".into(),
            lan_selection: false,
            serial: String::new(),
            phone_ip: String::new(),
            driver_binding: None,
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
            audio_preferences: audio_ui::Preferences::default(),
            tilt_target: 0,
            video_codec: "h264".into(),
            bitrate_mbps: 20,
            stream_fps: STREAM_FPS_DEFAULT,
            xinput_slot: -1,
            active_pad_slot: -1,
            pad_mask: 0,
            left_stick_src: 1,
            right_stick_src: 2,
            stick_axis_map: [0, 1, 2, 3],
            stick_axis_inv: [1, 1, 1, 1],
            pad_map: DEFAULT_PAD_MAP,
            lang_en: default_lang_en(),
            facing_back: false,
            yaw_fix_deg: 0.0,
            auto_yaw_fix: true,
            last_log: None,
            ui_cfg_save_failed: false,
            stream_cfg_save_failed: false,
            win_cfg_save_failed: false,
            command_overload_until: None,
        }
    }
}

fn ui_build_version(build_id: Option<&str>) -> String {
    let release = format!("v{}", update_check::APP_VERSION);
    if let Some(id) = build_id.filter(|s| !s.is_empty() && s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')) {
        format!("{release} · {id}")
    } else { release }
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

fn drain_stale_udp(sock: &UdpSocket) {
    let mut discard = [0u8; 256];
    if sock.set_nonblocking(true).is_ok() {
        while sock.recv(&mut discard).is_ok() {}
        let _ = sock.set_nonblocking(false);
    }
}

fn connect_telemetry_udp(port: u16, read_timeout: Duration) -> Option<UdpSocket> {
    let sock = UdpSocket::bind("127.0.0.1:0").ok()?;
    sock.connect(SocketAddr::from(([127, 0, 0, 1], port))).ok()?;
    sock.set_read_timeout(Some(read_timeout)).ok()?;
    Some(sock)
}

fn start_telemetry_thread(state: Arc<Mutex<AppState>>) {
    thread::spawn(move || {
        let mut stat_sock = connect_telemetry_udp(DRIVER_PORT, Duration::from_millis(250));
        let mut binding_sock = connect_telemetry_udp(DRIVER_PORT, Duration::from_millis(120));
        let mut overlay_sock = connect_telemetry_udp(OVERLAY_PORT, Duration::from_millis(150));
        let mut buf = [0u8; 2048];
        let mut pbuf = [0u8; 512];
        let mut bbuf = [0u8; 256];
        let mut obuf = [0u8; 256];
        loop {
            // 1. Poll Driver (9555)
            let mut drv_ok = false;
            let mut driver_sample = None;
            if stat_sock.is_none() {
                stat_sock = connect_telemetry_udp(DRIVER_PORT, Duration::from_millis(250));
            }
            if let Some(sock) = stat_sock.as_ref() {
                drain_stale_udp(sock);
                let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
                if sock.send(b"GET_STAT").is_ok() {
                    if let Ok(n) = sock.recv(&mut buf) {
                        let resp = String::from_utf8_lossy(&buf[..n]);
                        if let Some(body) = resp.strip_prefix("STAT:") {
                            drv_ok = true;
                            driver_sample = Some(DriverSample::parse(body, Instant::now()));
                            let mut st = lock_unpoisoned(&state);
                            for pair in body.trim().split(';') {
                                if let Some((k, v)) = pair.split_once('=') {
                                    match k {
                                        "YAW" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.yaw = x; } },
                                        "PITCH" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.pitch = x; } },
                                        "ROLL" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.roll = x; } },
                                        "KINECT" => st.kinect_tracking = v == "1",
                                        "TILT" => if let Ok(x) = v.parse::<i32>() { st.kinect_tilt = x.clamp(KINECT_TILT_MIN, KINECT_TILT_MAX); },
                                        "KX" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.kx = x; } },
                                        "KY" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.ky = x; } },
                                        "KZ" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.kz = x; } },
                                        "KPITCH" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.kpitch = x; } },
                                        "KROLL" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.kroll = x; } },
                                        // PHONE_IP is telemetry, not a selection/control authority.
                                        "PHONE_IP" => {},
                                        "BACK" => st.facing_back = v == "1",
                                        "YAWFIX" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { st.yaw_fix_deg = x; } },
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    if drv_ok && sock.send(b"GET_PAD").is_ok() {
                        if let Ok(pn) = sock.recv(&mut pbuf) {
                            let presp = String::from_utf8_lossy(&pbuf[..pn]);
                            if let Some(pbody) = presp.strip_prefix("PAD:") {
                                let mut st = lock_unpoisoned(&state);
                                for pair in pbody.trim().split(';') {
                                    if let Some((k, v)) = pair.split_once('=') {
                                        match k {
                                            "SLOT" => if let Ok(x) = v.parse::<i32>() { st.active_pad_slot = x.clamp(-1, 3); },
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

            // A dedicated persistent loopback socket keeps GET_IMU_SESSION
            // independent of delayed GET_STAT/GET_PAD replies.
            let binding = if drv_ok {
                if binding_sock.is_none() {
                    binding_sock = connect_telemetry_udp(DRIVER_PORT, Duration::from_millis(120));
                }
                binding_sock.as_ref().and_then(|sock| {
                    drain_stale_udp(sock);
                    sock.set_read_timeout(Some(Duration::from_millis(120))).ok()?;
                    sock.send(b"GET_IMU_SESSION").ok()?;
                    let n = sock.recv(&mut bbuf).ok()?;
                    parse_driver_binding(std::str::from_utf8(&bbuf[..n]).ok()?)
                })
            } else { None };
            // Publish the current sample before polling the overlay.
            {
                let mut st = lock_unpoisoned(&state);
                if let Some(ip) = binding { st.driver_binding = Some((Instant::now(), ip)); }
                if !drv_ok { st.driver_binding = None; }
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
            if overlay_sock.is_none() {
                overlay_sock = connect_telemetry_udp(OVERLAY_PORT, Duration::from_millis(150));
            }
            if let Some(sock) = overlay_sock.as_ref() {
                drain_stale_udp(sock);
                let _ = sock.set_read_timeout(Some(Duration::from_millis(150)));
                if sock.send(b"PING").is_ok() {
                    if let Ok(n) = sock.recv(&mut obuf) {
                        let resp = String::from_utf8_lossy(&obuf[..n]);
                        if resp.starts_with("OVERLAY_OK") {
                            ovl_ok = true;
                        }
                    }
                }
            }

            lock_unpoisoned(&state).overlay_ok = ovl_ok;

            thread::sleep(Duration::from_millis(350));
        }
    });
}

/// A real selectable semantic control, with an always visible rounded frame.
/// Keeps egui's native focus, keyboard, disabled, and screen-reader behavior.
struct ChoiceButton {
    selected: bool,
    text: egui::WidgetText,
}
impl ChoiceButton {
    fn new(selected: bool, text: impl Into<egui::WidgetText>) -> Self {
        Self { selected, text:text.into() }
    }
}
impl egui::Widget for ChoiceButton {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let padding=ui.spacing().button_padding;
        let galley=self.text.into_galley(ui,None,(ui.available_width()-2.0*padding.x).max(1.0),egui::TextStyle::Button);
        let desired=(galley.size()+2.0*padding).max(egui::vec2(44.0,34.0));
        let (rect,response)=ui.allocate_at_least(desired,egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,ui.is_enabled(),self.selected,galley.text()));
        if ui.is_rect_visible(rect) {
            let visuals=ui.style().interact(&response);
            let (fill,stroke,text)=if !ui.is_enabled() {
                (if self.selected {egui::Color32::from_rgb(28,66,66)} else {egui::Color32::from_rgb(25,36,49)},
                    egui::Stroke::new(1.0,egui::Color32::from_rgb(82,98,115)),VRFusionApp::MUTED)
            } else if self.selected {
                (ui.visuals().selection.bg_fill,ui.visuals().selection.stroke,VRFusionApp::INK)
            } else {
                (visuals.weak_bg_fill,visuals.bg_stroke,visuals.text_color())
            };
            let stroke=if ui.is_enabled() && response.has_focus() {egui::Stroke::new(2.0,VRFusionApp::ACCENT)} else {stroke};
            ui.painter().rect(rect,egui::Rounding::same(7.0),fill,stroke);
            let pos=ui.layout().align_size_within_rect(galley.size(),rect.shrink2(padding)).min;
            ui.painter().galley(pos,galley,text);
        }
        response
    }
}

const OPTICS_DEBOUNCE: Duration = Duration::from_millis(180);
#[derive(Default)]
struct OpticsPending {
    slots: [Option<(String, String, Instant)>; 5],
}
impl OpticsPending {
    fn set(&mut self, slot: usize, phone: &str, command: String, now: Instant) {
        self.slots[slot] = (!phone.is_empty()).then(|| (phone.to_owned(), command, now));
    }
    fn take(&mut self, slot: usize, phone: &str, now: Instant, force: bool) -> Option<String> {
        if self.slots[slot].as_ref().is_some_and(|(target, _, _)| target != phone) {
            self.slots[slot] = None;
        }
        if self.slots[slot].as_ref().is_some_and(|(_, _, updated)| force || now.saturating_duration_since(*updated) >= OPTICS_DEBOUNCE) {
            return self.slots[slot].take().map(|(_, cmd, _)| cmd);
        }
        None
    }
}

struct PendingStartSave {
    serial: Option<String>, ip: Option<String>, audio: audio_ui::Selection, manual_wifi_start: bool,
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
    lan_scan: Option<lan_discovery::Scan>,
    lan_phones: Vec<lan_discovery::Phone>,
    lan_scanned: bool,
    lan_error: Option<lan_discovery::ScanError>,
    lan_verify_until: Option<Instant>,
    lan_idle_key: Option<phone_hdr::PhoneKey>,
    lan_next_probe_at: Option<Instant>,
    video_details_open: bool,
    audio_preferences: audio_ui::Preferences,
    mic_runtime_key: Option<phone_hdr::PhoneKey>,
    audio_endpoints: Vec<audio_ui::Endpoint>,
    audio_scan: Option<audio_ui::EndpointScan>,
    audio_scanned: bool,
    audio_scan_error: Option<audio_ui::ScanError>,
    pending_audio: Option<audio_ui::Selection>,
    session_audio: Option<audio_ui::Selection>,
    starting: Option<Receiver<Outcome>>,
    stopping: Option<Receiver<Outcome>>,
    session_outcome: Option<Outcome>,
    retry_stop_after_start: bool,
    manual_wifi_start: bool,
    vrchat_probe: Option<vrchat::Probe>,
    phone_hdr_probe: phone_hdr::Probe,
    dovi_helper_probe: phone_hdr::DoviHelperProbe,
    update_probe: update_check::UpdateProbe,
    fbt_draft: Option<[u8; 8]>,
    desktop_freeze_confirm: bool,
    fbt_last_profile: Option<[u8; 8]>,
    fbt_avatar_code: String,
    fbt_xyz_draft: Option<telemetry::FbtOffsets>,
    fbt_xyz_last: Option<telemetry::FbtOffsets>,
    exe_path_label: String,
    hdr10plus_helper_present: bool,
    audio_helper_present: bool,
    last_helper_check: Instant,
    optics_pending: OpticsPending,
    config_writer: Option<ConfigWriter>,
    config_retry: [std::cell::Cell<SaveRetry>; 3],
    pending_start_save: Option<(u64, PendingStartSave)>,
    start_profile_unconfirmed: bool,
    stream_notice_ticket: Option<u64>,
    ui_cfg_dirty: bool,
    ui_cfg_dirty_at: Option<Instant>,
    stream_cfg_dirty: bool,
    stream_cfg_dirty_at: Option<Instant>,
    tilt_synced: bool,
    tilt_dragging: bool,
    tilt_hold_until: Option<Instant>,
    vrchat_retry_at: Option<Instant>,
    was_focused: bool,
}

// egui's normal hover API deliberately hides tooltips on disabled widgets.
// Update controls are disabled precisely when the user needs the reason.
fn update_tooltip(response: egui::Response, tip: impl Into<egui::WidgetText>) -> egui::Response {
    if response.enabled() { response.on_hover_text(tip) }
    else { response.on_disabled_hover_text(tip) }
}

// During download the user can still Stop an externally started session even
// without fresh telemetry. Only the confirmed installer handoff suppresses an
// idle Stop; a real or possibly pending session remains stoppable.
fn stop_stream_enabled(preview: bool, stopping: bool, retry_stop: bool,
                       update_handoff: bool, session_active: bool) -> bool {
    !preview && !stopping && !retry_stop && (!update_handoff || session_active)
}

fn update_check_tip(checking: bool, failed: bool, available: bool, checked: bool) -> Text {
    if checking { Text::UpdateChecking }
    else if failed { Text::UpdateCheckFailed }
    else if available { Text::UpdateAvailableShort }
    else if checked { Text::UpdateCurrent }
    else { Text::UpdateCheck }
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

        cc.egui_ctx.set_style(Self::control_style());

        let root_dir = vr_root_dir();
        let mut init_state = AppState::default();
        if !preview {
            load_stream_cfg(&root_dir, &mut init_state);
            load_ui_cfg(&root_dir, &mut init_state);
        }
        if !preview {
            let from_env = std::env::var("VRFUSION_ADB_SERIAL").ok()
                .filter(|v| !v.trim().is_empty())
                .or_else(|| std::env::var("VRFUSION_PHONE_IP").ok().filter(|v| !v.trim().is_empty()));
            if let Some((target, _)) = from_env.as_deref().and_then(exact_adb_target) {
                if target != init_state.adb_target { init_state.audio_preferences.mic_binding = None; }
                init_state.lan_selection &= target == init_state.adb_target;
                init_state.adb_target = target;
            }
        }
        let adb_target = init_state.adb_target.clone();
        let lan_selection = init_state.lan_selection;
        let audio_preferences = init_state.audio_preferences.clone();
        let config_writer = if preview { None } else { ConfigWriter::new(root_dir.clone()).ok() };
        if !preview && config_writer.is_none() {
            init_state.ui_cfg_save_failed = true; init_state.stream_cfg_save_failed = true; init_state.win_cfg_save_failed = true;
        }
        let state = Arc::new(Mutex::new(init_state));
        let adb_auto = (!preview).then(|| {
            start_telemetry_thread(Arc::clone(&state));
            let worker = AdbAuto::new(PathBuf::from(&root_dir).join("platform-tools").join("adb.exe"));
            if !lan_selection { worker.set_target(&adb_target); }
            worker
        });
        let exe_path_label = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        let hdr10plus_helper_present = phone_hdr::hdr10plus_helper_present(Path::new(&root_dir));
        let audio_helper_present = audio_ui::helper_path(Path::new(&root_dir)).is_file();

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
            lan_scan: None,
            lan_phones: Vec::new(),
            lan_scanned: false,
            lan_error: None,
            lan_verify_until: None,
            lan_idle_key: None,
            lan_next_probe_at: None,
            video_details_open: false,
            audio_preferences,
            mic_runtime_key: None,
            audio_endpoints: Vec::new(),
            audio_scan: None,
            audio_scanned: false,
            audio_scan_error: None,
            pending_audio: None,
            session_audio: None,
            starting: None,
            stopping: None,
            session_outcome: None,
            retry_stop_after_start: false,
            manual_wifi_start: false,
            vrchat_probe: None,
            phone_hdr_probe: phone_hdr::Probe::default(),
            dovi_helper_probe: phone_hdr::DoviHelperProbe::default(),
            update_probe: if preview { update_check::UpdateProbe::disabled() } else { update_check::UpdateProbe::start() },
            fbt_draft: None,
            desktop_freeze_confirm: false,
            fbt_last_profile: None,
            fbt_xyz_draft: None,
            fbt_xyz_last: None,
            fbt_avatar_code: String::new(),
            exe_path_label,
            hdr10plus_helper_present,
            audio_helper_present,
            last_helper_check: Instant::now(),
            optics_pending: OpticsPending::default(),
            config_writer,
            config_retry: Default::default(),
            pending_start_save: None,
            start_profile_unconfirmed: false,
            stream_notice_ticket: None,
            ui_cfg_dirty: false,
            ui_cfg_dirty_at: None,
            stream_cfg_dirty: false,
            stream_cfg_dirty_at: None,
            tilt_synced: false,
            tilt_dragging: false,
            tilt_hold_until: None,
            vrchat_retry_at: None,
            was_focused: false,
        }
    }

    fn mark_ui_cfg_dirty(&mut self) {
        if self.preview { return; }
        self.ui_cfg_dirty = true;
        self.ui_cfg_dirty_at.get_or_insert_with(Instant::now);
    }

    fn record_config_retry(&self, kind: ConfigKind, success: bool, now: Instant) {
        let cell=&self.config_retry[kind.index()];
        let mut retry=cell.get();
        retry.record(success,now);
        cell.set(retry);
    }
    fn config_retry_ready(&self, kind: ConfigKind, now: Instant) -> bool {
        self.config_retry[kind.index()].get().ready(now)
    }

    fn persist_ui_cfg(&self, guard: MutexGuard<'_, AppState>) {
        let snapshot=guard.clone(); drop(guard);
        if self.preview { return; }
        if self.config_writer.as_ref().and_then(|w|w.submit(ConfigKind::Ui,ui_json(&snapshot))).is_none() {
            lock_unpoisoned(&self.state).ui_cfg_save_failed=true;
            self.record_config_retry(ConfigKind::Ui,false,Instant::now());
        }
    }

    fn save_ui_cfg_now(&mut self, st: &AppState) {
        if self.preview { return; }
        self.ui_cfg_dirty=false; self.ui_cfg_dirty_at=None;
        if self.config_writer.as_ref().and_then(|w|w.submit(ConfigKind::Ui,ui_json(st))).is_none() {
            lock_unpoisoned(&self.state).ui_cfg_save_failed=true;
            self.record_config_retry(ConfigKind::Ui,false,Instant::now());
        }
    }

    fn mark_stream_cfg_dirty(&mut self) {
        if self.preview { return; }
        self.stream_cfg_dirty = true;
        self.stream_cfg_dirty_at.get_or_insert_with(Instant::now);
    }

    fn save_stream_cfg_now(&mut self, codec: &str, bitrate: i32, fps: f64) -> Option<u64> {
        if self.preview { return None; }
        self.stream_cfg_dirty=false; self.stream_cfg_dirty_at=None;
        let ticket=stream_json(codec,bitrate,fps).ok().and_then(|json|self.config_writer.as_ref()?.submit(ConfigKind::Stream,json));
        if ticket.is_none() {
            lock_unpoisoned(&self.state).stream_cfg_save_failed=true;
            self.record_config_retry(ConfigKind::Stream,false,Instant::now());
        }
        ticket
    }

    fn stage_stream_profile(&mut self, codec: &str, bitrate: i32, fps: f64) {
        self.stream_notice_ticket=self.save_stream_cfg_now(codec,bitrate,fps);
    }

    fn report_start_profile_unconfirmed(&mut self) {
        self.pending_start_save=None;
        self.start_profile_unconfirmed=true;
        self.session_outcome=None;
    }

    fn queue_start_save(&mut self, codec: &str, bitrate: i32, fps: f64, intent: PendingStartSave) {
        self.start_profile_unconfirmed=false;
        self.session_outcome=None;
        if let Some(ticket)=self.save_stream_cfg_now(codec,bitrate,fps) {
            self.manual_wifi_start=intent.manual_wifi_start;
            self.pending_start_save=Some((ticket,intent));
        } else {
            self.report_start_profile_unconfirmed();
        }
    }

    fn clear_start_save(&mut self) {
        self.pending_start_save=None;
        self.start_profile_unconfirmed=false;
    }

    fn poll_config_results(&mut self, closing: bool) {
        if closing { self.pending_start_save=None; }
        let Some(writer)=self.config_writer.as_ref() else { return; };
        let superseded=self.pending_start_save.as_ref().is_some_and(|(ticket,_)|!writer.is_latest(ConfigKind::Stream,*ticket));
        let completions=writer.completions();
        if superseded { self.report_start_profile_unconfirmed(); }
        for done in completions.into_iter().flatten() {
            self.record_config_retry(done.kind,done.success,Instant::now());
            {
                let mut state=lock_unpoisoned(&self.state);
                match done.kind {
                    ConfigKind::Ui=>state.ui_cfg_save_failed=!done.success,
                    ConfigKind::Stream=>{
                        state.stream_cfg_save_failed=!done.success;
                        if self.stream_notice_ticket==Some(done.ticket) {
                            self.stream_notice_ticket=None;
                            if done.success { state.last_log=Some(Notice::Message(Text::StreamProfileSavedNextSession)); }
                        }
                    },
                    ConfigKind::Window=>{
                        state.win_cfg_save_failed=!done.success;
                        if !done.success { self.last_win_sig.clear(); }
                    },
                }
            }
            let matching_failure=done.kind==ConfigKind::Stream && !done.success &&
                self.pending_start_save.as_ref().is_some_and(|(ticket,_)|*ticket==done.ticket);
            let resolved=resolve_start(&mut self.pending_start_save,done);
            if matching_failure { self.report_start_profile_unconfirmed(); }
            if let Some(intent)=resolved {
                self.manual_wifi_start=intent.manual_wifi_start;
                self.session_outcome=None;
                self.pending_audio=Some(intent.audio.clone());
                self.starting=Some(session_control::run_with_audio(PathBuf::from(&self.root_dir),Operation::Start,intent.serial,intent.ip,intent.audio));
            }
        }
    }

    fn flush_dirty_cfg(&mut self, force: bool, now: Instant) {
        if self.preview { return; }
        let pending=|kind|self.config_writer.as_ref().is_some_and(|w|w.is_pending(kind));
        let (ui_failed,stream_failed)={let st=lock_unpoisoned(&self.state);(st.ui_cfg_save_failed,st.stream_cfg_save_failed)};
        let retry_ui=ui_failed && !pending(ConfigKind::Ui);
        let retry_stream=stream_failed && !pending(ConfigKind::Stream);
        let ui_ready=force || self.config_retry_ready(ConfigKind::Ui,now);
        let stream_ready=force || self.config_retry_ready(ConfigKind::Stream,now);
        let flush_ui=ui_ready && (retry_ui ||
            self.ui_cfg_dirty && (force || self.ui_cfg_dirty_at.is_some_and(|t|now.saturating_duration_since(t)>=CFG_SAVE_DEBOUNCE)));
        let flush_stream=stream_ready && self.pending_start_save.is_none() && (retry_stream ||
            self.stream_cfg_dirty && (force || self.stream_cfg_dirty_at.is_some_and(|t|now.saturating_duration_since(t)>=CFG_SAVE_DEBOUNCE)));
        if flush_ui || flush_stream {
            let snapshot=lock_unpoisoned(&self.state).clone();
            if flush_ui { self.save_ui_cfg_now(&snapshot); }
            if flush_stream { self.save_stream_cfg_now(&snapshot.video_codec,snapshot.bitrate_mbps,snapshot.stream_fps); }
        }
    }

    fn selection_locked(&self, st: &AppState, now: Instant) -> bool {
        self.preview || self.pending_start_save.is_some() || self.starting.is_some() || self.stopping.is_some() || self.retry_stop_after_start
            || st.imu_alive || current_driver_binding(st, now).is_some()
            || self.session_outcome.as_ref().is_some_and(|o| o.operation == Operation::Start
                && matches!(o.status, SessionStatus::Started | SessionStatus::AlreadyRunning | SessionStatus::TimedOut))
    }

    fn set_adb_target(&mut self) {
        if self.selection_locked(&lock_unpoisoned(&self.state), Instant::now()) { return; }
        let Some(worker) = &self.adb_auto else { return };
        let draft = self.adb_target.trim();
        let target = if draft.is_empty() {
            String::new()
        } else if let Some((target, _)) = exact_adb_target(draft) {
            target
        } else {
            lock_unpoisoned(&self.state).last_log = Some(Notice::Message(Text::InvalidAddressOrUSBSerial));
            return;
        };
        {
            let mut s = lock_unpoisoned(&self.state);
            if s.adb_target != target || s.lan_selection {
                self.audio_preferences.mic_binding = None;
                self.mic_runtime_key = None;
                s.audio_preferences = self.audio_preferences.clone();
            }
            s.adb_target = target.clone();
            s.lan_selection = false;
            s.serial.clear();
            s.phone_ip.clear();
            s.batt = None;
            s.last_log = Some(Notice::Message(if target.is_empty() {
                Text::ADBAutoConnectDisabled
            } else {
                Text::TargetSavedCheckingPhone
            }));
            self.persist_ui_cfg(s);
        }
        self.adb_target = target.clone();
        self.lan_verify_until = None;
        self.lan_idle_key=None;
        self.lan_next_probe_at=None;
        self.phone_hdr_probe.clear_selection();
        if self.lan_scan.take().is_some() {
            self.lan_scanned=true;
            self.lan_error=Some(lan_discovery::ScanError::Cancelled);
        }
        worker.set_target(&target);
        worker.retry_now();
    }

    fn select_discovered_phone(&mut self, phone: &lan_discovery::Phone) {
        if self.selection_locked(&lock_unpoisoned(&self.state), Instant::now()) || !phone.ip.is_private()
            || !self.lan_phones.iter().any(|known| known.ip == phone.ip) { return; }
        let target = phone.ip.to_string();
        {
            let mut s = lock_unpoisoned(&self.state);
            if s.adb_target != target || !s.lan_selection {
                self.audio_preferences.mic_binding = None;
                self.mic_runtime_key = None;
                s.audio_preferences = self.audio_preferences.clone();
            }
            s.adb_target = target.clone();
            s.lan_selection = true;
            s.serial.clear();
            s.phone_ip = target.clone();
            s.batt = None;
            s.batt_charging = false;
            s.phone_connected = false;
            s.last_log = Some(Notice::Message(Text::LanPhoneSelected));
            self.persist_ui_cfg(s);
        }
        self.adb_target = target;
        self.lan_verify_until = None;
        self.lan_idle_key=None;
        self.lan_next_probe_at=None;
        self.phone_hdr_probe.clear_selection();
        // A discovered IP is only a saved/selected target. Do not connect
        // or pair ADB until an explicit Start/Enable ADB action.
        if let Some(worker) = &self.adb_auto { worker.set_target(""); }
    }

    fn draw_lan_discovery(&mut self, ui: &mut egui::Ui, st: &AppState, en: bool, locked: bool, idle_caps_possible: bool) {
        ui.separator();
        ui.label(egui::RichText::new(Text::LanDiscoveryTitle.get(en)).strong());
        Self::help(ui, Text::LanDiscoveryHelp.get(en));
        if locked && !self.preview { Self::help(ui, Text::LanSelectionLocked.get(en)); }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!locked && self.lan_scan.is_none(), egui::Button::new(Text::LanDiscover.get(en))).clicked() {
                self.lan_phones.clear();
                self.lan_scanned = false;
                self.lan_error = None;
                match lan_discovery::Scan::start() {
                    Ok(scan) => {
                        if let Some(worker) = &self.adb_auto { worker.set_target(""); }
                        self.lan_verify_until=None;
                        self.lan_idle_key=None;
                        self.lan_next_probe_at=None;
                        self.phone_hdr_probe.reset_idle_refresh();
                        self.lan_scan=Some(scan);
                    },
                    Err(error) => { self.lan_scanned=true; self.lan_error=Some(error); }
                }
            }
            if self.lan_scan.is_some() {
                ui.spinner();
                if ui.button(Text::LanCancelScan.get(en)).clicked() {
                    self.lan_scan=None;
                    self.lan_scanned=true;
                    self.lan_error=Some(lan_discovery::ScanError::Cancelled);
                }
            }
            if idle_caps_possible && ui.add_enabled(!locked && !self.preview && self.lan_scan.is_none(),
                    egui::Button::new(Text::LanVerifyCapabilities.get(en))).clicked() {
                // A short explicit request, not discovery/tracking startup.
                self.phone_hdr_probe.reset_idle_refresh();
                self.lan_verify_until=Some(Instant::now()+Duration::from_secs(8));
            }
        });
        if st.lan_selection {
            ui.label(egui::RichText::new(Text::LanSelectedNoAdb.get(en)).size(14.0).color(Self::ACCENT));
        }
        if idle_caps_possible {
            if !locked {
                let now=Instant::now();
                Self::help(ui, if self.phone_hdr_probe.idle_verified(now) { Text::LanIdleCapsVerified }
                    else if self.lan_verify_until.is_some_and(|until| now < until) { Text::LanIdleCapsChecking }
                    else if self.phone_hdr_probe.last_verified().is_some() { Text::VideoLastCapsCompact }
                    else { Text::LanIdleCapsNeeded }.get(en));
            }
        }
        if self.lan_scan.is_some() { Self::help(ui, Text::LanSearching.get(en)); }
        if self.lan_scanned && self.lan_phones.is_empty() {
            let label = match self.lan_error {
                Some(lan_discovery::ScanError::NoInterface) => Text::LanNoInterface,
                Some(lan_discovery::ScanError::NoSocket | lan_discovery::ScanError::Unavailable) => Text::LanScanUnavailable,
                Some(lan_discovery::ScanError::Cancelled) => Text::LanScanCancelled,
                None => Text::LanNoPhones,
            };
            ui.label(label.get(en));
        }
        if !self.lan_phones.is_empty() {
            Self::help(ui, Text::LanChoosePhone.get(en));
            // Clone only the bounded local response list; row action never
            // calls the device or starts streaming.
            for phone in self.lan_phones.clone() {
                egui::Frame::none().fill(egui::Color32::from_rgb(25,42,58)).stroke(egui::Stroke::new(1.0,Self::BORDER)).rounding(8.0).inner_margin(egui::Margin::same(10.0)).show(ui, |ui| {
                    let width=Self::bounded_width(ui);
                    Self::constrain_width(ui,width);
                    let chosen=st.lan_selection && st.adb_target == phone.ip.to_string();
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(&phone.name);
                        ui.monospace(phone.ip.to_string());
                        if ui.add_enabled(!locked && !chosen, egui::Button::new(if chosen {
                            Text::LanSelected.get(en)
                        } else { Text::LanSelectPhone.get(en) })).clicked() {
                            self.select_discovered_phone(&phone);
                        }
                    });
                    let hz = if phone.max_hz_milli == 0 { "—".into() }
                        else { format_dolby_check_rate(Some(u64::from(phone.max_hz_milli)),en) };
                    ui.label(format!("{}×{} · {} {} · {}", phone.width, phone.height, hz, Text::DisplayHz.get(en),
                        if phone.tracking { Text::LanTracking.get(en) } else { Text::LanStandby.get(en) }));
                    let caps = [(1,"H.264"),(2,"HEVC"),(4,"HEVC 10-bit"),(8,"HDR10"),
                        (16,"HLG"),(32,"HDR10+"),(64,"Dolby Vision")].iter()
                        .filter_map(|(bit,label)| (phone.caps & *bit != 0).then_some(*label))
                        .collect::<Vec<_>>().join(", ");
                    Self::help(ui, if caps.is_empty() { Text::LanCapsUnknown.get(en).to_owned() }
                        else { format!("{}: {}", Text::LanReportedCaps.get(en),caps) });
                });
            }
        }
        Self::help(ui, Text::LanCapsNotAuthority.get(en));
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
            return (Text::OfflinePreview.get(en), Self::MUTED);
        }
        if self.retry_stop_after_start {
            return (Text::StopQueuedForStartup.get(en), Self::AMBER);
        }
        if self.stopping.is_some() {
            return (Text::Stopping.get(en), Self::AMBER);
        }
        if self.starting.is_some() || self.pending_start_save.is_some() {
            return (if self.manual_wifi_start { Text::StartingOverWiFiOpenVRFusionOn.get(en) }
                else { Text::Starting.get(en) }, Self::ACCENT);
        }
        if self.start_profile_unconfirmed {
            return (Text::StartProfileUnconfirmed.get(en), Self::ALERT);
        }
        let Some(outcome) = &self.session_outcome else {
            return (Text::NoCommandPending.get(en), Self::MUTED);
        };
        match (&outcome.operation, &outcome.status) {
            (Operation::Start, SessionStatus::Started) if self.manual_wifi_start =>
                (Text::LaunchAcceptedOpenVRFusionOnThePhone.get(en), Self::ACCENT),
            (_, SessionStatus::Started) => (Text::LaunchAccepted.get(en), Self::ACCENT),
            (_, SessionStatus::AlreadyRunning) => (Text::SessionAlreadyRunning.get(en), Self::ACCENT),
            (_, SessionStatus::Stopped) => (Text::StreamStoppedSteamVRWasNotClosed.get(en), Self::ACCENT),
            (_, SessionStatus::Idle) => (Text::NoManagedVRFusionSession.get(en), Self::MUTED),
            (Operation::Stop, SessionStatus::TimedOut) => (Text::StopNotConfirmed.get(en), Self::AMBER),
            (Operation::Start, SessionStatus::TimedOut) => (Text::StartNotConfirmed.get(en), Self::AMBER),
            (Operation::Stop, SessionStatus::Failed) => (Text::StopFailed.get(en), Self::ALERT),
            (Operation::Start, SessionStatus::Failed) => (Text::StartFailed.get(en), Self::ALERT),
        }
    }

    fn open_phone(&self, serial: &str) {
        if self.preview || serial.is_empty() { return; }
        let adb = PathBuf::from(&self.root_dir).join("platform-tools").join("adb.exe");
        let serial = serial.to_string();
        let state = Arc::clone(&self.state);
        thread::spawn(move || {
            let action = "am start -n com.vrfusion.tracker/.MainActivity";
            let ok = run_process_with_timeout(&adb, &["-s", &serial, "shell", action], Duration::from_secs(6), true)
                .ok()
                .is_some_and(|out| {
                    out.status.success()
                        && !String::from_utf8_lossy(&out.stdout).contains("Error")
                        && !String::from_utf8_lossy(&out.stderr).contains("Error")
                });
            lock_unpoisoned(&state).last_log = Some(Notice::Message(if ok {
                Text::AndroidAcceptedTheLaunchCommand
            } else {
                Text::CouldNotOpenThePhoneApp
            }));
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
                (1,  Text::Trigger.get(en),    0.50, 0.14),
                (11, Text::StickClick.get(en), 0.56, 0.31),
                (4,  Text::YBUpper.get(en),    0.40, 0.33),
                (3,  Text::XALower.get(en),     0.32, 0.43),
                (5,  Text::Menu.get(en),        0.58, 0.45),
                (2,  Text::Grip.get(en),        0.67, 0.68),
            ]
        } else {
            [
                (6,  Text::Trigger.get(en),    0.50, 0.14),
                (12, Text::StickClick.get(en), 0.44, 0.31),
                (9,  Text::BUpper.get(en),        0.60, 0.33),
                (8,  Text::ALower.get(en),         0.68, 0.43),
                (10, Text::System.get(en),      0.42, 0.45),
                (7,  Text::Grip.get(en),        0.33, 0.68),
            ]
        };

        let title = if is_left { Text::LLeftVRController.get(en) } else { Text::RRightVRController.get(en) };
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(title).size(15.0).strong().color(egui::Color32::from_rgb(56, 189, 248)));
            ui.add_space(6.0);

            let desired = egui::vec2(Self::bounded_width(ui).min(360.0), 250.0);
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
                egui::FontId::monospace(12.0),
                egui::Color32::from_rgb(148, 163, 184),
            );

            for (act_id, short_lbl, nx, ny) in &actions {
                let pos = egui::pos2(rect.left() + w * nx, top + h * ny);
                let is_waiting = *binding_vr_action == Some(*act_id);
                let mut mapped_mask = 0u16;
                let mut first_phys: Option<usize> = None;
                for (i, &a) in pad_map.iter().enumerate() {
                    if a == *act_id {
                        mapped_mask |= 1u16 << i;
                        if first_phys.is_none() { first_phys = Some(i); }
                    }
                }
                let is_pressed = (pad_mask & u32::from(mapped_mask)) != 0;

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
                } else if mapped_mask != 0 {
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
                    "..."
                } else if let Some(p) = first_phys {
                    phys_short[p]
                } else {
                    "-"
                };
                painter.text(
                    pos,
                    egui::Align2::CENTER_CENTER,
                    badge_txt,
                    egui::FontId::proportional(13.0),
                    egui::Color32::WHITE,
                );
                resp.on_hover_text(format!("{} · {}", short_lbl, Text::ClickToRebind.get(en)));
            }

            ui.add_space(6.0);
            let axis_names = ["LS-X", "LS-Y", "RS-X", "RS-Y", "LT", "RT"];
            let ax_base = if is_left { 0 } else { 2 };
            for (sub, ax_lbl) in [(0usize, Text::StickXAxisLeftRight.get(en)), (1usize, Text::StickYAxisUpDown.get(en))] {
                let vr_ax = ax_base + sub;
                let cur_p = axis_map[vr_ax];
                let cur_inv = axis_inv[vr_ax];
                let is_wait = *binding_vr_axis == Some(vr_ax);
                let live_val = if cur_p >= 0 && cur_p < 6 { phys_axes[cur_p as usize].abs() } else { 0.0 };
                let p_txt = if cur_p >= 0 && cur_p < 6 {
                    format!("{}{}", if cur_inv < 0 { "-" } else { "" }, axis_names[cur_p as usize])
                } else {
                    Text::NotAssigned.get(en).into()
                };
                let b_txt = if is_wait {
                    format!("{}: {}", ax_lbl, Text::MoveTheStick.get(en))
                } else {
                    format!("{}: [{}]", ax_lbl, p_txt)
                };
                ui.horizontal_wrapped(|ui| {
                    let btn = egui::Button::new(egui::RichText::new(b_txt).size(14.0).color(egui::Color32::WHITE))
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
                        if ui.small_button(if cur_inv < 0 { "-1" } else { "+1" }).on_hover_text(Text::InvertAxis.get(en)).clicked() {
                            *on_axis_action = Some((vr_ax, cur_p, -cur_inv));
                        }
                        if ui.small_button("×").on_hover_text(Text::DisableAxis.get(en)).clicked() {
                            *on_axis_action = Some((vr_ax, -1, 1));
                        }
                    }
                });
            }

            ui.add_space(4.0);
            for (act_id, label, _, _) in &actions {
                let is_waiting = *binding_vr_action == Some(*act_id);
                let mut mapped_mask = 0u16;
                for (i, &a) in pad_map.iter().enumerate() {
                    if a == *act_id { mapped_mask |= 1u16 << i; }
                }
                let is_pressed = (pad_mask & u32::from(mapped_mask)) != 0;

                ui.horizontal_wrapped(|ui| {
                    let mapped_str = if mapped_mask == 0 {
                        Cow::Borrowed(Text::NotAssigned.get(en))
                    } else {
                        let mut s = String::new();
                        for (i, short) in phys_short.iter().enumerate() {
                            if (mapped_mask & (1u16 << i)) != 0 {
                                if !s.is_empty() { s.push_str(" + "); }
                                s.push_str(short);
                            }
                        }
                        Cow::Owned(s)
                    };
                    let btn_txt = if is_waiting {
                        format!("{}: {}", label, Text::PressAButton.get(en))
                    } else {
                        format!("{}: [{}]", label, mapped_str)
                    };
                    let btn = egui::Button::new(egui::RichText::new(btn_txt).size(14.0).color(egui::Color32::WHITE))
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
                    if mapped_mask != 0 && ui.small_button("×").on_hover_text(Text::Clear.get(en)).clicked() {
                        *on_clear = Some(*act_id as usize);
                    }
                });
            }
        });
    }

    const BG: egui::Color32 = egui::Color32::from_rgb(10, 19, 31);
    const PANEL: egui::Color32 = egui::Color32::from_rgb(20, 33, 48);
    const BORDER: egui::Color32 = egui::Color32::from_rgb(48, 66, 83);
    const ACCENT: egui::Color32 = egui::Color32::from_rgb(100, 228, 199);
    const INK: egui::Color32 = egui::Color32::from_rgb(231, 238, 246);
    const MUTED: egui::Color32 = egui::Color32::from_rgb(190, 207, 225);
    const ALERT: egui::Color32 = egui::Color32::from_rgb(255, 139, 128);
    const AMBER: egui::Color32 = egui::Color32::from_rgb(254, 200, 125);

    fn choice(ui: &mut egui::Ui, selected: bool, text: impl Into<egui::WidgetText>) -> egui::Response {
        ui.add(ChoiceButton::new(selected,text))
    }

    fn control_style() -> egui::Style {
        let mut style = egui::Style::default();
        use egui::{Color32, FontId, FontFamily, Stroke, TextStyle};
        for (kind, size) in [(TextStyle::Small, 14.0), (TextStyle::Body, 15.0),
            (TextStyle::Button, 15.0), (TextStyle::Heading, 26.0)] {
            style.text_styles.insert(kind, FontId::new(size, FontFamily::Proportional));
        }
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(14.5));
        style.spacing.item_spacing = egui::vec2(9.0, 9.0);
        style.spacing.button_padding = egui::vec2(11.0, 7.0);
        style.spacing.interact_size = egui::vec2(44.0, 32.0);
        style.spacing.slider_width = 170.0;
        style.spacing.text_edit_width = 200.0;
        style.spacing.indent = 18.0;
        let mut v=egui::Visuals::dark();
        v.window_fill=Self::BG; v.panel_fill=Self::BG;
        v.override_text_color=Some(Self::INK);
        v.extreme_bg_color=Color32::from_rgb(12,21,34);
        v.faint_bg_color=Color32::from_rgb(29,43,59);
        v.code_bg_color=Color32::from_rgb(17,29,44);
        v.hyperlink_color=Self::ACCENT;
        v.window_rounding=egui::Rounding::same(12.0);
        v.warn_fg_color=Self::AMBER; v.error_fg_color=Self::ALERT;
        v.widgets.noninteractive.bg_fill=Self::PANEL;
        v.widgets.noninteractive.weak_bg_fill=Self::PANEL;
        v.widgets.noninteractive.fg_stroke=Stroke::new(1.0,Self::MUTED);
        v.widgets.noninteractive.bg_stroke=Stroke::new(1.0,Self::BORDER);
        v.widgets.inactive.bg_fill=Color32::from_rgb(31,47,65);
        v.widgets.inactive.weak_bg_fill=Color32::from_rgb(34,50,68);
        v.widgets.inactive.bg_stroke=Stroke::new(1.0,Color32::from_rgb(65,84,104));
        v.widgets.inactive.fg_stroke=Stroke::new(1.0,Self::INK);
        v.widgets.hovered.bg_fill=Color32::from_rgb(42,65,84);
        v.widgets.hovered.weak_bg_fill=v.widgets.hovered.bg_fill;
        v.widgets.hovered.bg_stroke=Stroke::new(1.0,Self::ACCENT);
        v.widgets.hovered.fg_stroke=Stroke::new(1.0,Self::INK);
        v.widgets.active.bg_fill=Color32::from_rgb(27,83,81);
        v.widgets.active.weak_bg_fill=v.widgets.active.bg_fill;
        v.widgets.active.bg_stroke=Stroke::new(1.0,Self::ACCENT);
        v.widgets.active.fg_stroke=Stroke::new(1.0,Self::INK);
        v.selection.bg_fill=Color32::from_rgb(27,83,81);
        v.selection.stroke=Stroke::new(1.0,Self::ACCENT);
        for w in [&mut v.widgets.noninteractive,&mut v.widgets.inactive,&mut v.widgets.hovered,&mut v.widgets.active,&mut v.widgets.open] {
            w.rounding=egui::Rounding::same(7.0);
            w.expansion=0.0;
        }
        style.visuals=v;
        style
    }

    // Egui's set_max_width is not a clamp: giving it 1600 on a 1024-wide
    // screen expands the layout. Always derive a finite width from the actual
    // viewport / current child rect, never from content-expanded min_rect.
    fn bounded_width(ui: &egui::Ui) -> f32 {
        let left=ui.available_rect_before_wrap().left();
        (ui.available_width().min(ui.max_rect().right()-left)
            .min(ui.clip_rect().right()-left)).max(1.0)
    }

    fn constrain_width(ui: &mut egui::Ui, width: f32) {
        let left=ui.available_rect_before_wrap().left();
        let width=width.min(Self::bounded_width(ui)).max(1.0);
        let mut clip=ui.clip_rect();
        clip.max.x=clip.max.x.min(left+width);
        ui.set_clip_rect(clip);
        ui.set_width(width);
    }

    fn responsive_columns(ui: &mut egui::Ui, width: f32, minimum: f32, mut body: impl FnMut(&mut egui::Ui, usize)) {
        let width=width.min(Self::bounded_width(ui));
        let rect=egui::Rect::from_min_max(ui.available_rect_before_wrap().min,
            egui::pos2(ui.available_rect_before_wrap().left()+width,ui.max_rect().bottom()));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
            Self::constrain_width(ui,width);
            if width >= minimum {
                let column_width=(width-ui.spacing().item_spacing.x)/2.0;
                ui.columns(2, |cols| {
                    for (i,col) in cols.iter_mut().enumerate() {
                        Self::constrain_width(col,column_width);
                        body(col,i);
                    }
                });
            } else {
                for i in 0..2 {
                    if i==1 { ui.add_space(6.0); }
                    let min=ui.available_rect_before_wrap().min;
                    let max=egui::pos2(min.x+width,ui.max_rect().bottom());
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(min,max)), |ui| {
                        Self::constrain_width(ui,width); body(ui,i);
                    });
                }
            }
        });
    }

    fn help(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
        let text: egui::WidgetText = text.into();
        ui.add(egui::Label::new(egui::RichText::new(text.text()).color(Self::MUTED).size(14.5)).wrap())
    }

    fn field_label(ui: &mut egui::Ui, label: &str) {
        let width=(Self::bounded_width(ui)*0.43).clamp(1.0,250.0);
        ui.allocate_ui_with_layout(egui::vec2(width,28.0),egui::Layout::top_down(egui::Align::Min),|ui| {
            ui.set_width(width);
            ui.label(egui::RichText::new(label).color(Self::INK));
        });
    }

    fn status_chip(ui: &mut egui::Ui, name: &str, value: &str, color: egui::Color32, hint: &str) {
        egui::Frame::none()
            .fill(Self::PANEL)
            .rounding(6.0)
            .inner_margin(egui::Margin::symmetric(8.0, 3.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(name).color(Self::MUTED).size(14.0));
                    ui.label(egui::RichText::new(value).color(color).size(14.0).strong());
                });
            })
            .response
            .on_hover_text(hint);
    }

    fn top_status_bar(&self, ctx: &egui::Context, st: &AppState, adb: &AdbStatus, en: bool) {
        let (phone, phone_color) = if self.preview {
            (Text::Preview.get(en), Self::MUTED)
        } else {
            match adb {
                AdbStatus::Connected { ip: Some(_), .. } => (Text::WifiAdb.get(en), Self::ACCENT),
                AdbStatus::Connected { .. } => (Text::UsbAdb.get(en), Self::ACCENT),
                _ if st.imu_alive => (Text::IMUOnly.get(en), Self::ACCENT),
                AdbStatus::Waiting => (Text::Connecting.get(en), Self::AMBER),
                AdbStatus::Unauthorized => (Text::Authorize.get(en), Self::AMBER),
                AdbStatus::Offline => (Text::Retrying.get(en), Self::AMBER),
                AdbStatus::Unavailable(_) => (Text::ADBUnavailable.get(en), Self::ALERT),
                AdbStatus::Disabled => (Text::Offline.get(en), Self::MUTED),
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
            (Text::Online.get(en), Self::ACCENT)
        } else {
            (Text::NoResponse.get(en), Self::MUTED)
        };
        let (driver, driver_color) = health(st.driver_ok);
        let (overlay, overlay_color) = health(st.overlay_ok);
        let log = if self.preview {
            Notice::Message(Text::OfflinePreviewActionsAreDisabled)
        } else {
            st.last_log.unwrap_or(Notice::Message(Text::Ready))
        }.render(en);

        // This top-level panel is outside the page's scrolling area and never
        // depends on the selected tab. No "off" claim without a live probe.
        egui::TopBottomPanel::top("system_status")
            .frame(egui::Frame::none().fill(Self::BG).inner_margin(egui::Margin::symmetric(16.0, 5.0)))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    Self::status_chip(ui, Text::Phone.get(en), phone, phone_color,
                        Text::PhoneLinkViaADBOrIMUPackets.get(en));
                    Self::status_chip(ui, "SteamVR", driver, driver_color,
                        Text::ResponseFromTheVRFusionDriverInSteamVR.get(en));
                    Self::status_chip(ui, Text::Overlay.get(en), overlay, overlay_color,
                        Text::ResponseFromTheVROverlay.get(en));
                    Self::status_chip(ui, Text::Battery.get(en), &battery, battery_color,
                        Text::PhoneBatteryFromCurrentADBData.get(en));
                    ui.separator();
                    ui.add(egui::Label::new(egui::RichText::new(log.as_ref()).size(14.0).color(Self::MUTED)).wrap())
                        .on_hover_text(log.as_ref());
                });
            });
    }

    fn metric_card(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
        let card_width=Self::bounded_width(ui);
        egui::Frame::none()
            .fill(Self::PANEL)
            .stroke(egui::Stroke::new(1.0, Self::BORDER))
            .rounding(10.0)
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                Self::constrain_width(ui,(card_width-32.0).max(1.0));
                ui.label(egui::RichText::new(title).color(Self::INK).size(18.0).strong());
                ui.add_space(5.0);
                body(ui);
            });
    }

    fn audio_error_text(error: audio_ui::DraftError, en: bool) -> &'static str {
        match error {
            audio_ui::DraftError::PlaybackEndpoint => Text::AudioPlaybackSelectRequired.get(en),
            audio_ui::DraftError::MicRenderEndpoint => Text::AudioMicEndpointUnavailable.get(en),
            audio_ui::DraftError::HelperMissing => Text::AudioHelperMissing.get(en),
            audio_ui::DraftError::FeedbackRoute => Text::AudioFeedbackRoute.get(en),
            audio_ui::DraftError::PhoneUnverified => Text::AudioPhoneVerifyRequired.get(en),
            audio_ui::DraftError::PhoneUpdateRequired => Text::AudioPhoneUpdateRequired.get(en),
            audio_ui::DraftError::MicReconfirm => Text::AudioMicReconfirm.get(en),
        }
    }

    fn audio_scan_error_text(error: audio_ui::ScanError, en: bool) -> &'static str {
        match error {
            audio_ui::ScanError::Missing => Text::AudioHelperMissing.get(en),
            audio_ui::ScanError::Failed => Text::AudioEndpointScanFailed.get(en),
            audio_ui::ScanError::TimedOut => Text::AudioEndpointScanTimedOut.get(en),
            audio_ui::ScanError::Malformed => Text::AudioEndpointScanMalformed.get(en),
        }
    }

    fn short_audio_name(name: &str, chars: usize) -> String {
        if name.chars().count() <= chars { name.to_owned() }
        else { format!("{}…", name.chars().take(chars.saturating_sub(1)).collect::<String>()) }
    }

    fn audio_endpoint_picker(ui: &mut egui::Ui, salt: &str, endpoints: &[audio_ui::Endpoint],
                            selection: &mut Option<String>, none_label: &str, en: bool) {
        let max_chars = ((ui.available_width() - 42.0).max(80.0) / 8.0) as usize;
        let max_chars = max_chars.clamp(10, 52);
        let full_name = |endpoint: &audio_ui::Endpoint| {
            if endpoints.iter().filter(|e| e.name == endpoint.name).count() > 1 {
                let mut suffix: Vec<char> = endpoint.id.chars().rev().take(10).collect();
                suffix.reverse();
                format!("{} · …{}", endpoint.name, suffix.into_iter().collect::<String>())
            } else { endpoint.name.clone() }
        };
        let current = match selection.as_deref() {
            None => none_label.into(),
            Some(id) => endpoints.iter().find(|e| e.id == id).map(full_name)
                .unwrap_or_else(|| Text::AudioEndpointUnavailable.get(en).into()),
        };
        egui::ComboBox::from_id_salt(salt)
            .width(ui.available_width().min(440.0).max(1.0))
            .selected_text(Self::short_audio_name(&current, max_chars))
            .show_ui(ui, |ui| {
                ui.selectable_value(selection, None, none_label);
                for endpoint in endpoints {
                    let display = full_name(endpoint);
                    ui.selectable_value(selection, Some(endpoint.id.clone()), Self::short_audio_name(&display, max_chars))
                        .on_hover_text(display);
                }
            }).response.on_hover_text(current);
    }

    fn start_audio_endpoint_scan(&mut self) {
        self.audio_scan_error = None;
        self.audio_endpoints.clear();
        match audio_ui::EndpointScan::start(PathBuf::from(&self.root_dir)) {
            Ok(scan) => { self.audio_scan = Some(scan); self.audio_scanned = false; }
            Err(error) => { self.audio_scanned = true; self.audio_scan_error = Some(error); }
        }
    }

    fn persist_audio_preferences(&self) {
        if self.preview { return; }
        let mut state = lock_unpoisoned(&self.state);
        state.audio_preferences = self.audio_preferences.clone();
        self.persist_ui_cfg(state);
    }

    fn confirm_audio_mic(&mut self, key: Option<&phone_hdr::PhoneKey>, support: audio_ui::PhoneAudioSupport) {
        if support != audio_ui::PhoneAudioSupport::Supported || !self.audio_preferences.draft.mic { return; }
        if let Some(key) = key {
            self.audio_preferences.mic_binding = Some(audio_ui::MicBinding::from_key(key));
            self.mic_runtime_key = Some(key.clone());
        }
    }

    fn audio_warnings(ui: &mut egui::Ui, effective: &audio_ui::Effective, en: bool) {
        if let Some(error) = effective.playback_warning {
            ui.label(egui::RichText::new(format!("{}: {}", Text::AudioPlaybackWithheld.get(en),
                Self::audio_error_text(error,en))).size(14.0).color(Self::AMBER));
        }
        if let Some(error) = effective.mic_warning {
            ui.label(egui::RichText::new(format!("{}: {}", Text::AudioMicWithheld.get(en),
                Self::audio_error_text(error,en))).size(14.0).color(Self::AMBER));
        }
    }

    fn draw_audio_card(&mut self, ui: &mut egui::Ui, st: &AppState, en: bool,
                       locked: bool, helper_present: bool, phone_key: Option<&phone_hdr::PhoneKey>,
                       support: audio_ui::PhoneAudioSupport) {
        let before = self.audio_preferences.clone();
        Self::card(ui, Text::PhoneAudioCard.get(en), |ui| {
            Self::metric(ui, Text::AudioPhoneLink.get(en),
                if st.phone_connected { Text::AudioLinkConfirmed.get(en) } else { Text::AudioLinkUnknown.get(en) },
                if st.phone_connected { Self::ACCENT } else { Self::MUTED });
            Self::help(ui, Text::AudioSettingsNotice.get(en));
            Self::help(ui, Text::AudioNoVirtualDriver.get(en));
            Self::metric(ui, Text::AudioPhoneCapability.get(en),
                match support {
                    audio_ui::PhoneAudioSupport::Supported => Text::AudioCapabilitySupported.get(en),
                    audio_ui::PhoneAudioSupport::Unsupported => Text::AudioPhoneUpdateRequired.get(en),
                    audio_ui::PhoneAudioSupport::Unknown => Text::AudioPhoneVerifyRequired.get(en),
                }, if support == audio_ui::PhoneAudioSupport::Supported { Self::ACCENT } else { Self::MUTED });
            if locked && !self.preview {
                ui.separator();
                if let Some(selection) = &self.session_audio {
                    Self::help(ui, Text::AudioSessionUnverified.get(en));
                    if !selection.enabled() { ui.label(Text::AudioSessionNoneRequested.get(en)); }
                    if selection.playback_endpoint.is_some() { ui.label(Text::AudioSessionPlaybackRequested.get(en)); }
                    if selection.mic {
                        ui.label(if selection.mic_render_endpoint.is_some() {
                            Text::AudioSessionMicMonitorRequested.get(en)
                        } else { Text::AudioSessionMicReceiveRequested.get(en) });
                    }
                } else { Self::help(ui, Text::AudioSessionUnknown.get(en)); }
            }
            ui.separator();
            ui.add_enabled_ui(!locked && !self.preview, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(helper_present && self.audio_scan.is_none(),
                        egui::Button::new(Text::AudioRefreshEndpoints.get(en))).clicked() {
                        self.start_audio_endpoint_scan();
                    }
                    if self.audio_scan.is_some() { ui.spinner(); }
                });
                if !helper_present {
                    Self::help(ui, Text::AudioHelperMissing.get(en));
                } else if let Some(error) = self.audio_scan_error {
                    Self::help(ui, Self::audio_scan_error_text(error, en));
                } else if self.audio_scanned && self.audio_endpoints.is_empty() {
                    Self::help(ui, Text::AudioNoEndpoints.get(en));
                } else if !self.audio_scanned && self.audio_scan.is_none() {
                    Self::help(ui, Text::AudioEndpointScanHint.get(en));
                }

                ui.add_space(6.0);
                ui.checkbox(&mut self.audio_preferences.draft.playback, Text::AudioPlaybackOptIn.get(en));
                Self::help(ui, Text::AudioPlaybackHelp.get(en));
                ui.add_enabled_ui(self.audio_preferences.draft.playback && self.audio_scan.is_none(), |ui| {
                    Self::field_label(ui, Text::AudioPlaybackSource.get(en));
                    Self::audio_endpoint_picker(ui, "audio_playback_source", &self.audio_endpoints,
                        &mut self.audio_preferences.draft.playback_endpoint, Text::AudioChooseEndpoint.get(en), en);
                });
                ui.separator();
                if ui.checkbox(&mut self.audio_preferences.draft.mic, Text::AudioMicOptIn.get(en)).changed() {
                    self.audio_preferences.mic_binding = None;
                    self.mic_runtime_key = None;
                    if self.audio_preferences.draft.mic { self.confirm_audio_mic(phone_key, support); }
                }
                Self::help(ui, Text::AudioMicHelp.get(en));
                Self::help(ui, Text::AudioMicRoutePrivacy.get(en));
                if self.audio_preferences.draft.mic && !self.audio_preferences.mic_authorized(phone_key, self.mic_runtime_key.as_ref()) {
                    if ui.add_enabled(support == audio_ui::PhoneAudioSupport::Supported && phone_key.is_some(),
                            egui::Button::new(Text::AudioConfirmSelectedMic.get(en))).clicked() {
                        self.confirm_audio_mic(phone_key,support);
                    }
                }
                ui.add_enabled_ui(self.audio_preferences.draft.mic && self.audio_scan.is_none(), |ui| {
                    Self::field_label(ui, Text::AudioMicDestination.get(en));
                    Self::audio_endpoint_picker(ui, "audio_mic_render", &self.audio_endpoints,
                        &mut self.audio_preferences.draft.mic_render_endpoint, Text::AudioReceiveOnly.get(en), en);
                });
            });
            if !locked {
                let effective = self.audio_preferences.draft.effective(&self.audio_endpoints, helper_present,
                    support, self.audio_preferences.mic_authorized(phone_key,self.mic_runtime_key.as_ref()));
                Self::audio_warnings(ui,&effective,en);
            }
        });
        if before != self.audio_preferences { self.persist_audio_preferences(); }
    }

    fn metric(ui: &mut egui::Ui, label: &str, value: impl Into<String>, color: egui::Color32) {
        let value = value.into();
        let available=Self::bounded_width(ui);
        if available < 340.0 {
            ui.label(egui::RichText::new(label).color(Self::MUTED).size(14.0));
            ui.label(egui::RichText::new(&value).color(color).size(15.0).strong()).on_hover_text(value);
        } else {
            ui.horizontal_top(|ui| {
                let label_width=(available*0.46).min(300.0);
                ui.allocate_ui_with_layout(egui::vec2(label_width,24.0),egui::Layout::top_down(egui::Align::Min),|ui| {
                    ui.set_width(label_width);
                    ui.label(egui::RichText::new(label).color(Self::MUTED).size(14.0)).on_hover_text(label);
                });
                ui.label(egui::RichText::new(&value).color(color).size(15.0).strong()).on_hover_text(value);
            });
        }
    }

    fn health(ui: &mut egui::Ui, en: bool, label: &str, ready: bool) {
        Self::metric(ui, label, if ready { Text::Online.get(en) } else { Text::NoResponse.get(en) },
            if ready { Self::ACCENT } else { Self::MUTED });
    }

    fn card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
        let card_width=Self::bounded_width(ui);
        egui::Frame::none()
            .fill(Self::PANEL)
            .rounding(12.0)
            .stroke(egui::Stroke::new(1.0, Self::BORDER))
            .inner_margin(egui::Margin::same(17.0))
            .show(ui, |ui| {
                Self::constrain_width(ui,(card_width-34.0).max(1.0));
                ui.spacing_mut().slider_width=(ui.available_width()*0.32).clamp(110.0,170.0);
                ui.label(egui::RichText::new(title).color(Self::INK).strong().size(18.0));
                ui.add_space(8.0);
                add_contents(ui);
            });
    }
}

impl Drop for VRFusionApp {
    fn drop(&mut self) {
        self.pending_start_save=None;
        self.flush_dirty_cfg(true,Instant::now());
        if let Some(writer)=self.config_writer.as_mut() { writer.finish(); }
    }
}

impl eframe::App for VRFusionApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.paint(ctx);
    }
}

impl VRFusionApp {
    fn vrchat_card(ui: &mut egui::Ui, en: bool, result: Option<vrchat::Sample>, st: &AppState, now: Instant) {
        use vrchat::{Sample, Scene, Tracker};
        Self::card(ui, Text::VRChatFloorFBTTrackers.get(en), |ui| {
            let reading = if let Some(Sample::Reading(value)) = result { Some(value) } else { None };
            let status = match result {
                Some(Sample::Reading(value)) => match value.scene {
                    Scene::Vrchat => Text::VRChatIsActiveInSteamVR.get(en),
                    Scene::OtherOrNone => Text::VRChatIsNotActiveInSteamVR.get(en),
                    Scene::Unknown => Text::SteamVRAppCouldNotBeIdentified.get(en),
                },
                Some(Sample::Unavailable) => Text::SteamVROpenVRUnavailable.get(en),
                None => Text::NoCurrentSteamVRSample.get(en),
            };
            ui.label(status);
            if reading.is_some() {
                ui.label(Text::SteamVrStandingZero.get(en));
            }
            if let Some(distance) = st.driver_sample.and_then(|sample| sample.floor_distance(now)) {
                ui.label(format!("{}: {:.3} {}", Text::KinectFloorPlane.get(en), distance, Text::M.get(en)));
                if let Some(side) = st.driver_sample.and_then(|sample| sample.floor_side_tilt(now)) {
                    ui.label(format!("{}: {side:+.1}°", Text::MeasuredFloorSideTiltInCamera.get(en)));
                }
            } else {
                Self::help(ui, Text::NoCurrentKinectFloorMeasurement.get(en));
            }
            let floor = st.driver_sample.and_then(|sample| sample.measured_floor_offset(now))
                .and_then(|height| reading?.floor_reference(height));
            if let Some((center, tilt)) = floor {
                ui.label(text::floor_comparison(en, center * 100.0, tilt));
            } else {
                Self::help(ui, Text::FloorComparisonUnavailable.get(en));
            }

            let legs = st.driver_sample.and_then(|sample| sample.fbt_legs_at_poll(now));
            if reading.is_some() || legs.is_some() {
                let body_current = st.kinect_tracking && st.driver_sample.is_some_and(|sample| sample.is_current(now));
                egui::ScrollArea::horizontal().id_salt("vrchat_tracker_heights_scroll").show(ui, |ui| {
                    egui::Grid::new("vrchat_tracker_heights").striped(true).show(ui, |ui| {
                    use telemetry::LegQuality;
                    ui.strong(Text::VRFusionPoint.get(en));
                    ui.strong(Text::HeightFromSteamVRZero.get(en));
                    if legs.is_some() {
                        ui.strong(Text::KinectAtLastPoll.get(en));
                    }
                    ui.end_row();
                    for (i, (_, label)) in vrchat::BODY_POINTS.iter().enumerate() {
                        ui.label(label.get(en));
                        let quality = i.checked_sub(2).and_then(|leg| legs?.get(leg).copied());
                        let unreliable_leg = matches!(quality, Some(LegQuality::Held | LegQuality::Unavailable));
                        match reading.map(|value| value.trackers[i]) {
                            Some(Tracker::StandingY(y)) if body_current && !unreliable_leg => {
                                ui.monospace(format!("{:+.1} {}", y * 100.0, Text::Cm.get(en)));
                            }
                            Some(Tracker::Missing) => { Self::help(ui, Text::NotDetected.get(en)); }
                            Some(Tracker::Untracked) => { Self::help(ui, Text::NoValidPose.get(en)); }
                            Some(Tracker::StandingY(_)) if !unreliable_leg => {
                                Self::help(ui, Text::NoCurrentKinectFBT.get(en));
                            }
                            _ => { Self::help(ui, "—"); }
                        }
                        if legs.is_some() {
                            Self::help(ui, match quality {
                                Some(LegQuality::Measured) => Text::Measured.get(en),
                                Some(LegQuality::Held) => Text::Held.get(en),
                                Some(LegQuality::Unavailable) => Text::Unavailable.get(en),
                                None => "—",
                            });
                        }
                        ui.end_row();
                    }
                });
                });
            }
            Self::help(ui, Text::SteamVRPointsNotAvatarBonesOpenVRMay.get(en));
        });
    }

    fn paint(&mut self, ctx: &egui::Context) {
        ctx.request_repaint_after(Duration::from_millis(120));
        let now = Instant::now();
        if !self.preview && COMMAND_QUEUE_OVERLOADED.swap(false, Ordering::AcqRel) {
            let mut st = lock_unpoisoned(&self.state);
            st.command_overload_until = Some(now + Duration::from_secs(8));
            st.last_log = Some(Notice::Message(Text::CommandQueueFull));
        }
        if self.close_after.is_some_and(|deadline| now >= deadline) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.poll_config_results(ctx.input(|i|i.viewport().close_requested()));
        let start_was_pending = self.starting.is_some();
        if let Some(outcome) = Self::poll_operation(&mut self.starting, Operation::Start) {
            let requested = self.pending_audio.take();
            self.session_audio = if outcome.status == SessionStatus::Started { requested } else { None };
            // Desired audio preferences survive Start/Stop; the launcher owns
            // this session only, with actual transport stopped on termination.
            self.session_outcome = Some(outcome);
        }
        if let Some(result) = self.audio_scan.as_ref().and_then(audio_ui::EndpointScan::poll) {
            self.audio_scan = None;
            self.audio_scanned = true;
            match result {
                Ok(list) => { self.audio_endpoints = list; self.audio_scan_error = None; }
                Err(error) => { self.audio_endpoints.clear(); self.audio_scan_error = Some(error); }
            }
        }
        if let Some(outcome) = Self::poll_operation(&mut self.stopping, Operation::Stop) {
            if outcome.status == SessionStatus::Idle && start_was_pending {
                // Stop can beat the new launcher to the ownership lock. Retry once
                // after the handshake rather than reporting a false successful Stop.
                self.retry_stop_after_start = true;
            } else {
                // A late Start cannot replace the result of the user's newer Stop.
                self.starting = None;
                self.pending_audio = None;
                if matches!(outcome.status, SessionStatus::Stopped | SessionStatus::Idle) { self.session_audio = None; }
                self.session_outcome = Some(outcome);
            }
        }
        if self.retry_stop_after_start && self.starting.is_none() {
            self.retry_stop_after_start = false;
            self.stopping = Some(session_control::run(PathBuf::from(&self.root_dir), Operation::Stop, None, None));
        }
        let adb_status = self.adb_auto.as_ref().map(AdbAuto::status).unwrap_or(AdbStatus::Disabled);
        let mut st = lock_unpoisoned(&self.state).clone();
        st.driver_ok = st.driver_sample.is_some_and(|sample| sample.is_current(now));
        st.imu_alive = st.driver_sample.is_some_and(|sample| sample.imu_is_current(now));
        st.kinect_tracking &= st.driver_ok;
        let adb_status = apply_adb_snapshot(&mut st, adb_status, self.preview);
        let target_locked = self.selection_locked(&st, now);
        if target_locked && self.lan_scan.is_some() {
            self.lan_scan = None;
            self.lan_scanned = true;
            self.lan_error = Some(lan_discovery::ScanError::Cancelled);
        }
        if let Some(result) = self.lan_scan.as_ref().and_then(lan_discovery::Scan::poll) {
            self.lan_scan = None;
            self.lan_scanned = true;
            match result {
                Ok(phones) => { self.lan_phones=phones; self.lan_error=None; }
                Err(error) => { self.lan_phones.clear(); self.lan_error=Some(error); }
            }
        }
        let phone_key=capability_phone_key(&st,&adb_status,self.preview);
        if self.mic_runtime_key.is_some() && self.mic_runtime_key != phone_key {
            self.mic_runtime_key = None;
        }
        let idle_caps_possible=phone_key.as_ref().and_then(phone_hdr::PhoneKey::idle_caps_ip).is_some();
        let idle_lan_probe=idle_caps_possible && !target_locked;
        if !idle_lan_probe {
            self.lan_idle_key=None;
            self.lan_next_probe_at=None;
            if target_locked { self.lan_verify_until=None; }
        } else if self.lan_scan.is_none() && self.lan_idle_key!=phone_key {
            // Exactly one bounded, read-only survey when first selecting or
            // returning to idle. No ADB/tracking/start/microphone action.
            self.lan_idle_key=phone_key.clone();
            if phone_key.is_some() {
                self.lan_verify_until=Some(now+Duration::from_secs(8));
                self.lan_next_probe_at=Some(now+Duration::from_secs(18));
                self.phone_hdr_probe.reset_idle_refresh();
            }
        }
        // A newly reopened phone app may miss the first bounded burst. While
        // Control Center itself is focused, retry just the selected address
        // at low rate when the fresh survey has expired. This is discovery
        // metadata only; no service start or background sensor traffic.
        if idle_lan_probe && phone_key.is_some() && self.lan_scan.is_none()
            && ctx.input(|i| i.focused) && !self.phone_hdr_probe.idle_verified(now)
            && self.lan_verify_until.is_none_or(|until| now>=until)
            && self.lan_next_probe_at.is_some_and(|next| now>=next) {
            self.lan_verify_until=Some(now+Duration::from_millis(900));
            self.lan_next_probe_at=Some(now+Duration::from_secs(10));
        }
        let focused_now = ctx.input(|i| i.focused);
        let focus_gained = focused_now && !self.was_focused;
        self.was_focused = focused_now;
        let idle_usb_status=matches!(phone_key,Some(phone_hdr::PhoneKey::Usb {..})) && !target_locked;
        if focus_gained && idle_usb_status && !self.phone_hdr_probe.idle_verified(now) {
            self.phone_hdr_probe.reset_idle_refresh();
        }
        let idle_probe = idle_lan_probe || idle_usb_status;
        let active_selected_probe=target_locked && ((current_driver_binding(&st, now).is_some() && !st.phone_ip.is_empty()) || self.starting.is_some());
        let allow_phone_probe = self.lan_scan.is_none() && (idle_usb_status || active_selected_probe
            || (idle_lan_probe && self.lan_verify_until.is_some_and(|until| now < until)));
        let phone_caps = self.phone_hdr_probe.tick_controlled(
            phone_key.clone(), now,
            PathBuf::from(&self.root_dir).join("platform-tools").join("adb.exe"), allow_phone_probe, idle_probe,
        );
        if idle_lan_probe && phone_caps.is_some() { if self.lan_verify_until.take().is_some() { self.lan_next_probe_at=Some(now+Duration::from_secs(10)); } }
        // Fresh runtime facts are kept separate from retained hardware hints.
        // Keep compatible selections available while idle/offline on the same
        // exact key; actual Start independently revalidates the phone.
        let stale_caps=if phone_caps.as_ref().is_none_or(|c| !c.hdr_types_known() || !c.main10_known()) { self.phone_hdr_probe.last_verified() } else { None };
        let using_last_caps=stale_caps.is_some();
        let choice_caps=stale_caps.as_ref().or(phone_caps.as_ref());
        if now.saturating_duration_since(self.last_helper_check) >= HELPER_CHECK_INTERVAL {
            self.last_helper_check = now;
            self.hdr10plus_helper_present = phone_hdr::hdr10plus_helper_present(Path::new(&self.root_dir));
            self.audio_helper_present = audio_ui::helper_path(Path::new(&self.root_dir)).is_file();
        }
        let hdr10plus_helper = self.hdr10plus_helper_present;
        let phone_dovi = phone_hdr::DolbyP81Checks::evaluate(choice_caps, st.stream_fps, None);
        let dovi_helper = self.dovi_helper_probe.tick(Path::new(&self.root_dir), phone_dovi.phone_eligible(), self.preview, now);
        let dovi = phone_hdr::DolbyP81Checks::evaluate(choice_caps, st.stream_fps, dovi_helper);
        let mode_available = |mode: &str| phone_hdr::mode_available_with_dovi(choice_caps, mode, hdr10plus_helper, dovi);
        let selected_mode_available = mode_available(&st.video_codec);
        let selected_bitrate_valid = valid_profile_bitrate(&st.video_codec, st.bitrate_mbps);
        let audio_helper_present = self.audio_helper_present;
        let audio_support = if phone_key.is_none() { audio_ui::PhoneAudioSupport::Unknown }
            else if let Some(caps) = phone_caps.as_ref() {
                if caps.audio_duplex == Some(true) { audio_ui::PhoneAudioSupport::Supported }
                else { audio_ui::PhoneAudioSupport::Unsupported }
            } else { audio_ui::PhoneAudioSupport::Unknown };
        // One read-only enumeration for saved desired endpoints at CC launch.
        // Never start loopback or microphone in the background.
        let saved_needs_list = (self.audio_preferences.draft.playback && self.audio_preferences.draft.playback_endpoint.is_some())
            || (self.audio_preferences.draft.mic && self.audio_preferences.draft.mic_render_endpoint.is_some());
        if saved_needs_list && !self.preview && !target_locked && !self.audio_scanned
            && self.audio_scan.is_none() && audio_helper_present {
            self.start_audio_endpoint_scan();
        }
        let audio_effective = self.audio_preferences.draft.effective(&self.audio_endpoints, audio_helper_present,
            audio_support, self.audio_preferences.mic_authorized(phone_key.as_ref(), self.mic_runtime_key.as_ref()));
        let en = st.lang_en;
        let update_launched=self.update_probe.poll_install_launched();
        let update_busy=self.update_probe.installing()||update_launched;
        if update_launched {ctx.send_viewport_cmd(egui::ViewportCommand::Close);}
        else if update_busy && ctx.input(|i|i.viewport().close_requested()) {
            // Finish or fail the bounded download before exit so its private
            // staging directory can be cleaned. No session can start meanwhile.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let update_session_active=target_locked||st.driver_ok||st.overlay_ok;
        let release=self.update_probe.available().cloned();

        egui::TopBottomPanel::top("top_bar")
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(15, 19, 28)).inner_margin(egui::Margin::symmetric(18.0, 12.0)))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("VR").size(20.0).strong().color(Self::ACCENT));
                    ui.label(egui::RichText::new("Fusion").size(20.0).strong().color(Self::INK))
                        .on_hover_text(&self.exe_path_label);
                    ui.separator();
                    ui.label(egui::RichText::new(Text::ControlCenter.get(en)).color(Self::MUTED).size(14.0));
                    ui.label(egui::RichText::new(ui_build_version(option_env!("VRFUSION_UI_BUILD_ID"))).color(Self::MUTED).size(14.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = Text::LanguageToggle.get(en);
                        if ui.button(label).on_hover_text(Text::SwitchLanguage.get(en)).clicked() {
                            let new_en = !en;
                            {
                                let mut state = lock_unpoisoned(&self.state);
                                state.lang_en = new_en;
                                if !self.preview {
                                    self.ui_cfg_dirty = false;
                                    self.ui_cfg_dirty_at = None;
                                    self.persist_ui_cfg(state);
                                }
                            }
                            if !self.preview && !st.phone_ip.is_empty() {
                                send_phone_cmd(&st.phone_ip, if new_en { "LANG EN" } else { "LANG RU" });
                            }
                        }
                        if self.update_probe.failed {
                            self.update_probe.failed=false;
                            lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::UpdateFailed));
                        }
                        if let Some(release)=release.as_ref() {
                            let portable=self.preview||self.update_probe.portable_hint(Path::new(&self.root_dir),now);
                            let auto=portable&&release.pc_asset.is_some();
                            let text=if update_busy {Text::UpdateDownloading.get(en).to_owned()}
                                else {format!("{} {}",if auto{Text::UpdateAvailableShort}else{Text::UpdateReleaseShort}.get(en),release.tag)};
                            let tip=if update_busy {Text::UpdateDownloading.get(en).to_owned()}
                                else if auto&&update_session_active {Text::UpdateStopVr.get(en).to_owned()}
                                else if !auto {Text::UpdateReleaseTooltip.get(en).to_owned()}
                                else {format!("{}\n{}: v{}\n{}",Text::UpdateAvailableTooltip.get(en),
                                    Text::UpdateCurrentPrefix.get(en),update_check::APP_VERSION,release.url)};
                            let btn=egui::Button::new(egui::RichText::new(text).strong().color(egui::Color32::from_rgb(10,30,30)))
                                .fill(Self::ACCENT).rounding(6.0);
                            if update_tooltip(ui.add_enabled(!self.preview&&!update_busy&&(!auto||!update_session_active),btn),tip).clicked(){
                                if auto {
                                    if let Some(asset)=release.pc_asset.clone(){
                                        if !self.update_probe.start_install(asset,PathBuf::from(&self.root_dir),update_session_active){
                                            lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::UpdateFailed));
                                        }
                                    }
                                }else if !update_check::open_release_url(&release.url){
                                    lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::UpdateOpenFailed));
                                }
                            }
                        }
                        let check_tip=if update_busy||self.update_probe.installing(){Text::UpdateDownloading}
                            else{update_check_tip(self.update_probe.checking(), self.update_probe.check_failed,
                                release.is_some(), self.update_probe.checked)};
                        let check_label=if self.update_probe.checking(){Text::UpdateChecking}else{Text::UpdateCheck};
                        if update_tooltip(ui.add_enabled(!self.preview&&self.update_probe.can_check(now),egui::Button::new(check_label.get(en))),
                            check_tip.get(en)).clicked(){self.update_probe.check_again(now);}
                    });
                });
            });

        self.top_status_bar(ctx, &st, &adb_status, en);

        // Left Sidebar Navigation (VR controls on top, tabs at bottom-left)
        egui::SidePanel::left("sidebar")
            .exact_width(195.0)
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(14, 18, 26)).inner_margin(egui::Margin::same(12.0)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().id_salt("sidebar-scroll").auto_shrink([false,false]).show(ui, |ui| {
                ui.label(egui::RichText::new(Text::SESSION.get(en)).small().strong().color(Self::MUTED));
                ui.add_space(5.0);
                let any_pending = self.pending_start_save.is_some() || self.starting.is_some() || self.stopping.is_some() || self.retry_stop_after_start;
                let destination = start_destination(&st);
                // The top-bar click can start an update earlier in this same frame.
                let update_in_progress=update_busy||self.update_probe.installing();
                let can_start = !self.preview && !update_in_progress && !any_pending && !target_locked && destination.is_some() && selected_mode_available && selected_bitrate_valid;
                let start_btn = egui::Button::new(egui::RichText::new(Text::StartVR.get(en)).strong().color(egui::Color32::from_rgb(10, 30, 30)))
                    .fill(Self::ACCENT)
                    .rounding(8.0)
                    .min_size(egui::vec2(ui.available_width().min(170.0), 40.0));
                if ui.add_enabled(can_start, start_btn)
                    .on_disabled_hover_text(if update_in_progress { Text::UpdateDownloading.get(en) }
                    else if !selected_mode_available {
                        Text::HdrSavedModeUnavailable.get(en)
                    } else if !selected_bitrate_valid { Text::DolbyP81CbrOnly.get(en) }
                    else { Text::SpecifyAWiFiIPOrVerify.get(en) })
                    .clicked() {
                    if let Some((serial, ip)) = destination {
                        // The normal launcher reads this file, not the staged
                        // widget values. Never start it with a stale profile.
                        let manual_wifi_start=serial.is_none() && ip.is_some() && st.serial.is_empty();
                        self.queue_start_save(&st.video_codec,st.bitrate_mbps,st.stream_fps,PendingStartSave{serial,ip,audio:audio_effective.selection.clone(),manual_wifi_start});
                    }
                }
                if using_last_caps && selected_mode_available { Self::help(ui,Text::VideoLastCapsStartRechecks.get(en)); }
                if !selected_mode_available {
                    ui.label(egui::RichText::new(Text::HdrSavedModeUnavailable.get(en)).size(14.0).color(Self::AMBER));
                } else if !selected_bitrate_valid {
                    ui.label(egui::RichText::new(Text::DolbyP81CbrOnly.get(en)).size(14.0).color(Self::AMBER));
                }
                Self::audio_warnings(ui, &audio_effective, en);
                if audio_effective.selection.enabled() {
                    Self::help(ui, Text::AudioNextStartRequested.get(en));
                }
                ui.add_space(5.0);
                let stop_btn = egui::Button::new(egui::RichText::new(Text::StopStream.get(en)).strong().color(egui::Color32::from_rgb(252, 184, 176)))
                    .fill(egui::Color32::from_rgb(51, 30, 37))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(104, 49, 56)))
                    .rounding(8.0)
                    .min_size(egui::vec2(ui.available_width().min(170.0), 36.0));
                let can_stop=stop_stream_enabled(self.preview,self.stopping.is_some(),self.retry_stop_after_start,
                    update_launched,update_session_active);
                let stop_tip=if update_launched&&!update_session_active {Text::UpdateDownloading} else {Text::SteamVRStaysOpen};
                if update_tooltip(ui.add_enabled(can_stop,stop_btn),stop_tip.get(en)).clicked() {
                    self.clear_start_save(); // explicit Stop cancels unsent Start and its old result
                    self.session_outcome = None;
                    self.stopping = Some(session_control::run(PathBuf::from(&self.root_dir), Operation::Stop, None, None));
                }
                let (session, color) = self.session_status(en);
                let response = ui.label(egui::RichText::new(session).color(color).size(14.0));
                if st.ui_cfg_save_failed || st.stream_cfg_save_failed || st.win_cfg_save_failed {
                    ui.label(egui::RichText::new(Text::ConfigWriteRetry.get(en)).color(Self::AMBER));
                }
                if COMMAND_WORKER_UNAVAILABLE.load(Ordering::Acquire) {
                    ui.label(egui::RichText::new(Text::CommandWorkerUnavailable.get(en)).color(Self::AMBER));
                }
                if st.command_overload_until.is_some_and(|until| now < until) {
                    ui.label(egui::RichText::new(Text::CommandQueueFull.get(en)).color(Self::AMBER));
                }
                if let Some(outcome) = &self.session_outcome {
                    if !outcome.detail.is_empty() { response.on_hover_text(&outcome.detail); }
                }

                ui.add_space(9.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(egui::RichText::new(Text::SECTIONS.get(en)).small().strong());
                for (tab, label) in [
                    (Tab::Dashboard, Text::NavDashboard),
                    (Tab::Optics, Text::NavOptics),
                    (Tab::Controller, Text::NavController),
                    (Tab::Kinect, Text::NavKinect),
                    (Tab::Overlay, Text::TitleOverlay),
                ] {
                    let selected = self.tab == tab;
                    let fill = if selected { egui::Color32::from_rgb(32, 66, 70) } else { Self::PANEL };
                    let button = egui::Button::new(egui::RichText::new(label.get(en)).strong()
                        .color(if selected { Self::ACCENT } else { Self::INK }))
                        .fill(fill).rounding(7.0).min_size(egui::vec2(ui.available_width().min(170.0), 34.0));
                    if ui.add(button).clicked() { self.tab = tab; }
                    ui.add_space(1.0);
                }
                });
            });

        // Main Content Area
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Self::BG).inner_margin(egui::Margin::symmetric(16.0, 12.0)))
            .show(ctx, |ui| {
            let panel_width=Self::bounded_width(ui).min(1600.0);
            ui.heading(self.tab.title().get(en));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt(("page-scroll",self.tab as u8)).auto_shrink([false,false]).show(ui, |ui| {
                let page_width=panel_width.min(Self::bounded_width(ui));
                Self::constrain_width(ui,page_width);
                ui.add_space(3.0);
                ui.add_enabled_ui(!self.preview || self.tab == Tab::Dashboard, |ui| {
                match self.tab {
                    Tab::Dashboard => {
                        Self::responsive_columns(ui, page_width, 850.0, |ui, column| {
                            if column == 0 {
                                Self::metric_card(ui, Text::Devices.get(en), |ui| {
                                Self::health(ui, en, Text::Driver.get(en), st.driver_ok);
                                Self::health(ui, en, Text::TitleOverlay.get(en), st.overlay_ok);
                                let skeleton = if !st.driver_ok { "—" } else if st.kinect_tracking {
                                    Text::Tracking.get(en)
                                } else { Text::NotTracking.get(en) };
                                Self::metric(ui, "Kinect", skeleton, if st.kinect_tracking { Self::ACCENT } else { Self::MUTED });
                            });
                                ui.add_space(6.0);
                                Self::metric_card(ui, Text::PhoneADB.get(en), |ui| {
                                let target_changed = self.adb_target.trim() != st.adb_target;
                                let (connection, color) = if self.preview {
                                    (Text::DisabledInPreview.get(en), Self::MUTED)
                                } else if st.lan_selection {
                                    (Text::LanAdbNotConnectedAutomatically.get(en), Self::MUTED)
                                } else {
                                    match &adb_status {
                                        AdbStatus::Connected { .. } => (Text::Connected.get(en), Self::ACCENT),
                                        AdbStatus::Waiting => (Text::Connecting.get(en), Self::AMBER),
                                        AdbStatus::Unauthorized => (Text::AuthorizeOnPhone.get(en), Self::AMBER),
                                        AdbStatus::Offline => (Text::OfflineRetrying.get(en), Self::AMBER),
                                        AdbStatus::Disabled => (Text::AutoConnectOff.get(en), Self::MUTED),
                                        AdbStatus::Unavailable(_) => (Text::ADBUnavailable.get(en), Self::ALERT),
                                    }
                                };
                                Self::metric(ui, Text::AutoConnect.get(en), connection, color);
                                if let AdbStatus::Unavailable(reason) = &adb_status {
                                    if !reason.is_empty() { ui.label(egui::RichText::new(Text::ErrorDetails.get(en)).size(14.0).color(Self::ALERT)).on_hover_text(reason); }
                                }
                                let battery = st.batt.map(|b| format!("{b}%{}", if st.batt_charging { " ↗" } else { "" })).unwrap_or_else(|| "—".into());
                                Self::metric(ui, Text::Battery.get(en), battery, Self::INK);
                                ui.add_space(3.0);
                                ui.horizontal_wrapped(|ui| {
                                    let input_width = (ui.available_width() - 150.0).clamp(120.0,340.0);
                                    let field = egui::TextEdit::singleline(&mut self.adb_target)
                                        .hint_text(Text::AdbTargetHint.get(en)).char_limit(128).desired_width(input_width);
                                    let input = ui.add_enabled(!target_locked, field);
                                    let submit = ui.add_enabled(!target_locked,
                                        egui::Button::new(if target_changed { Text::Save.get(en) }
                                            else if st.lan_selection { Text::LanEnableAdb.get(en) } else { Text::Retry.get(en) }));
                                    if submit.clicked() || (!target_locked && input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        self.set_adb_target();
                                    }
                                });
                                if st.adb_target.is_empty() && !self.preview {
                                    ui.label(egui::RichText::new(Text::SingleUSBDeviceMode.get(en)).size(14.0).color(Self::MUTED));
                                }
                                if let Some(bound) = current_driver_binding(&st, now) {
                                    ui.label(format!("{}: {bound}", Text::LanActiveBinding.get(en)));
                                    if st.phone_ip.is_empty() {
                                        ui.label(egui::RichText::new(Text::LanBindingMismatch.get(en)).color(Self::AMBER));
                                    }
                                }
                                self.draw_lan_discovery(ui, &st, en, target_locked, idle_caps_possible);
                            });
                            } else {
                                Self::metric_card(ui, Text::NavOptics.get(en), |ui| {
                                let codec = match st.video_codec.as_str() {
                                    "hevc_dovi_p81" => Text::CodecDolbyP81Short.get(en),
                                    "hevc_hdr10plus" => Text::CodecHdr10PlusShort.get(en),
                                    "hevc_hdr10" => "HDR10",
                                    "hevc_hlg" => "HLG",
                                    "hevc10" => Text::CodecHevc10Short.get(en),
                                    "hevc" => "HEVC",
                                    _ => "H.264",
                                };
                                Self::metric(ui, Text::StreamSettings.get(en), format!("{codec} · ≤ {} FPS", st.stream_fps), Self::INK);
                                Self::metric(ui, Text::PhoneDisplayCurrentMax.get(en), format_phone_refresh_status(phone_caps.as_ref(),stale_caps.as_ref(),en),
                                    if phone_caps.as_ref().is_some_and(|c| c.display_millihz.is_some()) { Self::INK } else { Self::MUTED });
                                let (physical_display, eye_ceiling) = format_phone_render_ceiling(choice_caps);
                                let label=if using_last_caps {Text::PhoneDisplayPhysicalLast}else{Text::PhoneDisplayPhysicalResolution};
                                Self::metric(ui,label.get(en),physical_display,Self::INK);
                                let label=if using_last_caps {Text::EyeCeilingLast}else{Text::RecommendedEyeRenderCeiling};
                                Self::metric(ui,label.get(en),eye_ceiling,Self::INK);
                                if phone_caps.as_ref().is_some_and(|c| c.display_reduced_in_power_save()) {
                                    ui.label(egui::RichText::new(Text::PhonePowerSaveReduced.get(en)).size(14.0).color(Self::AMBER));
                                }
                                let (path, fps) = st.driver_sample.map(|sample| sample.frame_delivery_at_poll(now)).unwrap_or_default();
                                let path_label = match path {
                                    Some(FrameDeliveryPath::NativeGpu) => Text::NativeGpuNvencPath.get(en),
                                    Some(FrameDeliveryPath::FFmpeg) => Text::FFmpegFallbackPath.get(en),
                                    None => "—",
                                };
                                Self::metric(ui, Text::FrameDeliveryPath.get(en), path_label, if path.is_some() { Self::INK } else { Self::MUTED });
                                Self::metric(ui, Text::SteamVRFramesToFFmpeg.get(en),
                                    fps.map(|v| format!("{v:.1} FPS")).unwrap_or_else(|| "—".into()),
                                    if fps.is_some() { Self::INK } else { Self::MUTED });
                                Self::help(ui, Text::FrameDeliveryNotGameFps.get(en));
                                if let Some((published, drops)) = st.driver_sample.and_then(|sample| sample.native_counters_at_poll(now)) {
                                    Self::metric(ui, Text::NativeGpuPublishedDropped.get(en), format!("{published} / {drops}"), Self::INK);
                                }
                                if path == Some(FrameDeliveryPath::FFmpeg) {
                                    let (last_write, busy) = st.driver_sample.map(|sample| sample.pipe_timings_at_poll(now)).unwrap_or_default();
                                    if let Some(age) = st.driver_sample.and_then(|sample| sample.pipe_capture_at_poll(now)) {
                                        Self::metric(ui, Text::SteamVRFrameToFFmpeg.get(en),
                                            format!("{age:.1} {}", Text::Ms.get(en)), Self::INK);
                                    }
                                    if let Some(write) = last_write {
                                        Self::metric(ui, Text::FrameHandoffToFFmpeg.get(en),
                                            format!("{write:.1} {}", Text::Ms.get(en)), Self::INK);
                                    }
                                    if let Some(wait) = busy.filter(|wait| *wait >= 25.0) {
                                        Self::metric(ui, Text::WriteStillPendingAtPoll.get(en),
                                            format!("{wait:.0} {}", Text::Ms.get(en)), Self::AMBER);
                                    }
                                }
                                let pose = if st.imu_alive { format!("{:+.0}°   {:+.0}°   {:+.0}°", st.yaw, st.pitch, st.roll) } else { "—  /  —  /  —".into() };
                                Self::metric(ui, Text::YawPitchRoll.get(en), pose, if st.imu_alive { Self::ACCENT } else { Self::MUTED });
                                if ui.add_enabled(!self.preview && st.imu_alive && !st.phone_ip.is_empty(), egui::Button::new(Text::Recenter.get(en))).clicked() {
                                    send_phone_cmd(&st.phone_ip, "RECENTER");
                                    lock_unpoisoned(&self.state).last_log = Some(Notice::Message(Text::RecenterRequested));
                                }
                            });
                                ui.add_space(6.0);
                                Self::metric_card(ui, Text::RoomFloor.get(en), |ui| {
                                let dist = st.driver_sample.and_then(|sample| sample.obstacle_distance(now));
                                let near = dist.is_some_and(|d| d < st.alert_dist);
                                let radar = match dist {
                                    Some(d) if d < 99.0 => format!("{:.2} {}", d, Text::M.get(en)),
                                    Some(_) => Text::NoneDetectedInView.get(en).into(),
                                    None => Text::NoRecentData.get(en).into(),
                                };
                                Self::metric(ui, if near { Text::ObstacleNearby.get(en) } else { Text::Radar.get(en) }, radar, if near { Self::ALERT } else { Self::MUTED });
                                if let Some([l, c, r]) = st.driver_sample.and_then(|sample| sample.depth_coverage(now)) {
                                    Self::metric(ui, Text::ValidDepthLCR.get(en),
                                        format!("{l}% / {c}% / {r}%"), Self::INK);
                                    Self::help(ui, Text::MissingDepthDoesNotMeanClearSpace.get(en));
                                }
                                let floor = st.driver_sample.and_then(|sample| sample.floor_distance(now))
                                    .map(|distance| format!("{distance:.3} {}", Text::M.get(en))).unwrap_or_else(|| "—".into());
                                Self::metric(ui, Text::KinectFloorPlane.get(en), floor, Self::INK);
                                Self::metric(ui, Text::OffsetSetting.get(en), format!("{:+.2} {}", st.kinect_height, Text::M.get(en)), Self::INK);
                                ui.label(egui::RichText::new(Text::PhysicalAndVRFloorsNotVerifiedAgainst.get(en)).size(14.0).color(Self::MUTED));
                            });
                                ui.add_space(6.0);
                                Self::card(ui, Text::SESSION.get(en), |ui| {
                                    ui.horizontal_wrapped(|ui| {
                            if ui.add_enabled(!self.preview && !st.serial.is_empty(), egui::Button::new(Text::OpenOnPhone.get(en))).clicked() {
                                self.open_phone(&st.serial);
                            }
                            let binding_mismatch = current_driver_binding(&st, now).is_some() && st.phone_ip.is_empty();
                            let phone_ready = st.phone_connected && !st.phone_ip.is_empty();
                            if ui.add_enabled(!self.preview && !binding_mismatch && (st.driver_ok || st.overlay_ok || phone_ready), egui::Button::new(Text::ApplySettings.get(en))).clicked() {
                                if st.driver_ok { apply_saved_driver_cfg(&st); }
                                if st.overlay_ok { apply_saved_overlay_cfg(&st); }
                                if phone_ready { apply_saved_phone_cfg(&st); }
                                lock_unpoisoned(&self.state).last_log = Some(Notice::Message(Text::SettingsSentToRespondingModules));
                            }
                            if ui.add_enabled(!self.preview && st.driver_ok, egui::Button::new(Text::ResetFloorOffset.get(en))).clicked() {
                                let mut g = lock_unpoisoned(&self.state);
                                g.kinect_height = 0.0;
                                self.persist_ui_cfg(g);
                                send_udp(DRIVER_PORT, "KINECT_HEIGHT_ZERO");
                            }
                            if ui.add_enabled(!self.preview && st.driver_ok && !st.kinect_motor_locked, egui::Button::new(Text::LevelKinect.get(en))).clicked() {
                                lock_unpoisoned(&self.state).tilt_target = 0;
                                send_udp(DRIVER_PORT, "KINECT_TILT_ZERO");
                            }
                        });
                                });
                            }
                        });
                    }

                    Tab::Optics => {
                        Self::responsive_columns(ui, page_width, 970.0, |ui, column| {
                            if column == 0 {
                        Self::card(ui, Text::PhoneOpticsDisplay.get(en), |ui| {
                            let mut changed_ipd = false;
                            let mut stopped_ipd = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::InterpupillaryDistanceIPDMm.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.ipd_mm, 50.0..=80.0).step_by(0.5));
                                if r.changed() { changed_ipd = true; }
                                if r.drag_stopped() { stopped_ipd = true; }
                            });
                            if changed_ipd {
                                lock_unpoisoned(&self.state).ipd_mm = st.ipd_mm;
                                self.mark_ui_cfg_dirty();
                                send_udp(DRIVER_PORT, &format!("SET_IPD {:.4}", st.ipd_mm / 1000.0));
                            }
                            if stopped_ipd { self.flush_dirty_cfg(true, now); }

                            let mut changed_neck = false;
                            let mut stopped_neck = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::HeadNeckPivotOffsetCm.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.neck_offset_cm, 0.0..=15.0).step_by(0.5));
                                if r.changed() { changed_neck = true; }
                                if r.drag_stopped() { stopped_neck = true; }
                            });
                            if changed_neck {
                                lock_unpoisoned(&self.state).neck_offset_cm = st.neck_offset_cm;
                                self.mark_ui_cfg_dirty();
                                send_udp(DRIVER_PORT, &format!("SET_NECK_OFFSET {:.3}", st.neck_offset_cm / 100.0));
                            }
                            if stopped_neck { self.flush_dirty_cfg(true, now); }

                            let mut changed_scale = false;
                            let mut stopped_scale = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::LensImageScale.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.lens_scale, 0.50..=1.50).step_by(0.01));
                                if r.changed() { changed_scale = true; }
                                if r.drag_stopped() { stopped_scale = true; }
                            });
                            if changed_scale {
                                lock_unpoisoned(&self.state).lens_scale = st.lens_scale;
                                self.mark_ui_cfg_dirty();
                                let cmd = format!("SCALE {:.2}", st.lens_scale);
                                send_phone_cmd_udp(&st.phone_ip, &cmd);
                                self.optics_pending.set(0, &st.phone_ip, cmd, now);
                            }
                            if stopped_scale {
                                self.flush_dirty_cfg(true, now);
                                if let Some(cmd) = self.optics_pending.take(0, &st.phone_ip, now, true) { send_phone_cmd(&st.phone_ip, &cmd); }
                            }

                            let mut changed_off = false;
                            let mut stopped_off = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::VerticalOffsetPx.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.offset_y, -400..=400));
                                if r.changed() { changed_off = true; }
                                if r.drag_stopped() { stopped_off = true; }
                            });
                            if changed_off {
                                lock_unpoisoned(&self.state).offset_y = st.offset_y;
                                self.mark_ui_cfg_dirty();
                                let cmd = format!("OFFSET_Y {}", st.offset_y);
                                send_phone_cmd_udp(&st.phone_ip, &cmd);
                                self.optics_pending.set(1, &st.phone_ip, cmd, now);
                            }
                            if stopped_off {
                                self.flush_dirty_cfg(true, now);
                                if let Some(cmd) = self.optics_pending.take(1, &st.phone_ip, now, true) { send_phone_cmd(&st.phone_ip, &cmd); }
                            }

                            let mut changed_div = false;
                            let mut stopped_div = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::CenterDividerWidthPx.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.divider_px, 0..=200));
                                if r.changed() { changed_div = true; }
                                if r.drag_stopped() { stopped_div = true; }
                            });
                            if changed_div {
                                lock_unpoisoned(&self.state).divider_px = st.divider_px;
                                self.mark_ui_cfg_dirty();
                                let cmd = format!("DIVIDER {}", st.divider_px);
                                send_phone_cmd_udp(&st.phone_ip, &cmd);
                                self.optics_pending.set(2, &st.phone_ip, cmd, now);
                            }
                            if stopped_div {
                                self.flush_dirty_cfg(true, now);
                                if let Some(cmd) = self.optics_pending.take(2, &st.phone_ip, now, true) { send_phone_cmd(&st.phone_ip, &cmd); }
                            }

                            let mut changed_shift = false;
                            let mut stopped_shift = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::PhoneIPDShiftPx.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.ipd_shift, -100..=100));
                                if r.changed() { changed_shift = true; }
                                if r.drag_stopped() { stopped_shift = true; }
                            });
                            if changed_shift {
                                lock_unpoisoned(&self.state).ipd_shift = st.ipd_shift;
                                self.mark_ui_cfg_dirty();
                                let cmd = format!("IPD_SHIFT {}", st.ipd_shift);
                                send_phone_cmd_udp(&st.phone_ip, &cmd);
                                self.optics_pending.set(3, &st.phone_ip, cmd, now);
                            }
                            if stopped_shift {
                                self.flush_dirty_cfg(true, now);
                                if let Some(cmd) = self.optics_pending.take(3, &st.phone_ip, now, true) { send_phone_cmd(&st.phone_ip, &cmd); }
                            }

                            let mut changed_hud = false;
                            let mut stopped_hud = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::PhoneHUDScale.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.hud_scale, 0.50..=1.60).step_by(0.05));
                                if r.changed() { changed_hud = true; }
                                if r.drag_stopped() { stopped_hud = true; }
                            });
                            if changed_hud {
                                lock_unpoisoned(&self.state).hud_scale = st.hud_scale;
                                self.mark_ui_cfg_dirty();
                                let cmd = format!("UI_SCALE {:.2}", st.hud_scale);
                                send_phone_cmd_udp(&st.phone_ip, &cmd);
                                self.optics_pending.set(4, &st.phone_ip, cmd, now);
                            }
                            if stopped_hud {
                                self.flush_dirty_cfg(true, now);
                                if let Some(cmd) = self.optics_pending.take(4, &st.phone_ip, now, true) { send_phone_cmd(&st.phone_ip, &cmd); }
                            }

                            ui.add_space(10.0);
                            ui.horizontal_wrapped(|ui| {
                                let flip_lbl = if st.flip_180 { Text::Text180FlipON.get(en) } else { Text::Text180FlipOFF.get(en) };
                                if Self::choice(ui, st.flip_180, flip_lbl).clicked() {
                                    st.flip_180 = !st.flip_180;
                                    { let mut g = lock_unpoisoned(&self.state); g.flip_180 = st.flip_180; self.persist_ui_cfg(g); }
                                    send_phone_cmd(&st.phone_ip, if st.flip_180 { "SET_FLIP 1" } else { "SET_FLIP 0" });
                                }
                                let roll_lbl = if st.roll_inv { Text::InvertRollON.get(en) } else { Text::InvertRollOFF.get(en) };
                                if Self::choice(ui, st.roll_inv, roll_lbl).clicked() {
                                    st.roll_inv = !st.roll_inv;
                                    { let mut g = lock_unpoisoned(&self.state); g.roll_inv = st.roll_inv; self.persist_ui_cfg(g); }
                                    send_phone_cmd(&st.phone_ip, if st.roll_inv { "ROLL_INV 1" } else { "ROLL_INV 0" });
                                }
                                if ui.button(Text::ResetLensSettings.get(en)).clicked() {
                                    self.optics_pending = OpticsPending::default();
                                    st.ipd_mm = 63.0;
                                    st.neck_offset_cm = 9.0;
                                    st.ipd_shift = 0;
                                    st.lens_scale = 1.0;
                                    st.offset_y = 0;
                                    st.divider_px = 0;
                                    st.hud_scale = 1.0;
                                    let snapshot = {
                                        let mut g = lock_unpoisoned(&self.state);
                                        g.ipd_mm = 63.0;
                                        g.neck_offset_cm = 9.0;
                                        g.ipd_shift = 0;
                                        g.lens_scale = 1.0;
                                        g.offset_y = 0;
                                        g.divider_px = 0;
                                        g.hud_scale = 1.0;
                                        g.clone()
                                    };
                                    self.save_ui_cfg_now(&snapshot);
                                    send_udp(DRIVER_PORT, "SET_IPD 0.0630");
                                    send_udp(DRIVER_PORT, "SET_NECK_OFFSET 0.090");
                                    send_phone_cmd(&st.phone_ip, "IPD_SHIFT 0");
                                    send_phone_cmd(&st.phone_ip, "SCALE 1.0");
                                    send_phone_cmd(&st.phone_ip, "OFFSET_Y 0");
                                    send_phone_cmd(&st.phone_ip, "DIVIDER 0");
                                    send_phone_cmd(&st.phone_ip, "UI_SCALE 1.0");
                                }
                            });
                        });

                        ui.add_space(12.0);
                        Self::card(ui, Text::PhoneConnectionWiFiADB.get(en), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::PhoneIP.get(en));
                                let response = ui.add_enabled(!target_locked, egui::TextEdit::singleline(&mut self.adb_target)
                                    .desired_width(130.0).char_limit(128));
                                if ui.add_enabled(!target_locked, egui::Button::new(Text::Save.get(en))).clicked()
                                    || (!target_locked && response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                    self.set_adb_target();
                                }
                                if ui.add_enabled(!target_locked && !st.serial.is_empty(), egui::Button::new(Text::OpenVRFusion.get(en))).clicked() {
                                    self.open_phone(&st.serial);
                                }
                            });
                        });
                        ui.add_space(6.0);
                        self.draw_audio_card(ui, &st, en, target_locked, audio_helper_present, phone_key.as_ref(), audio_support);
                            } else {
                        Self::card(ui, Text::VideoStreamCodecAudio.get(en), |ui| {
                            // Avoid writing a new profile while the launcher is reading it
                            // during start/stop. Once running, selection still stages the next session.
                            let profile_editable = self.pending_start_save.is_none() && self.starting.is_none() && self.stopping.is_none() && !self.retry_stop_after_start;
                            ui.add_enabled_ui(profile_editable, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::QuickPresets.get(en));
                                if mode_available("h264") && ui.button(Text::LowLatencyH26425Mbps.get(en)).clicked() {
                                    st.video_codec = "h264".into(); st.bitrate_mbps = 25;
                                    { let mut g = lock_unpoisoned(&self.state); g.video_codec = "h264".into(); g.bitrate_mbps = 25; }
                                    self.stage_stream_profile("h264", 25, st.stream_fps);
                                }
                                if mode_available("hevc") && ui.button(Text::BalancedHEVC50Mbps.get(en)).clicked() {
                                    st.video_codec = "hevc".into(); st.bitrate_mbps = 50;
                                    { let mut g = lock_unpoisoned(&self.state); g.video_codec = "hevc".into(); g.bitrate_mbps = 50; }
                                    self.stage_stream_profile("hevc", 50, st.stream_fps);
                                }
                                if mode_available("hevc") && ui.button(Text::MaxDetailHEVCCQP.get(en)).clicked() {
                                    st.video_codec = "hevc".into(); st.bitrate_mbps = 0;
                                    { let mut g = lock_unpoisoned(&self.state); g.video_codec = "hevc".into(); g.bitrate_mbps = 0; }
                                    self.stage_stream_profile("hevc", 0, st.stream_fps);
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::VideoCodecNVENCMediaCodec.get(en));
                                if mode_available("h264") && Self::choice(ui, st.video_codec == "h264", Text::H264AVCLowLatency.get(en)).clicked() {
                                    st.video_codec = "h264".into();
                                    lock_unpoisoned(&self.state).video_codec = "h264".into();
                                    self.stage_stream_profile(&st.video_codec, st.bitrate_mbps, st.stream_fps);
                                }
                                if mode_available("hevc") && Self::choice(ui, st.video_codec == "hevc", Text::HEVCH265HigherDetail.get(en)).clicked() {
                                    st.video_codec = "hevc".into();
                                    lock_unpoisoned(&self.state).video_codec = "hevc".into();
                                    self.stage_stream_profile(&st.video_codec, st.bitrate_mbps, st.stream_fps);
                                }
                            });

                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                for (mode, label) in [
                                    ("hevc10", Text::CodecHevc10Short),
                                    ("hevc_hdr10", Text::CodecChoiceHdr10),
                                    ("hevc_hlg", Text::CodecChoiceHlg),
                                    ("hevc_hdr10plus", Text::CodecChoiceHdr10Plus),
                                    ("hevc_dovi_p81", Text::DolbyP81Mode),
                                ] {
                                    if !mode_available(mode) { continue; }
                                    if Self::choice(ui, st.video_codec == mode, label.get(en)).clicked() {
                                        st.video_codec = mode.into();
                                        lock_unpoisoned(&self.state).video_codec = mode.into();
                                        self.stage_stream_profile(mode, st.bitrate_mbps, st.stream_fps);
                                    }
                                }
                            });
                            });
                            ui.horizontal_wrapped(|ui| {
                                let known=choice_caps.is_some_and(|c| c.hdr_types_known() && c.main10_known());
                                let any_hdr=["hevc_hdr10","hevc_hlg","hevc_hdr10plus","hevc_dovi_p81"].iter().any(|mode| mode_available(mode));
                                let status=if using_last_caps { Text::VideoLastCapsCompact }
                                    else if !known { Text::VideoCapsUnknownCompact }
                                    else if any_hdr { Text::VideoCapsVerifiedCompact }
                                    else { Text::VideoCapsNoHdrCompact };
                                Self::help(ui,status.get(en));
                                if idle_lan_probe && ui.add_enabled(!self.preview && self.lan_scan.is_none()
                                    && !self.lan_verify_until.is_some_and(|until| now < until), egui::Button::new(Text::LanVerifyCapabilities.get(en))).clicked() {
                                    self.phone_hdr_probe.reset_idle_refresh();
                                    self.lan_verify_until=Some(Instant::now()+Duration::from_secs(8));
                                }
                                if idle_lan_probe && self.lan_verify_until.is_some_and(|until| now < until) { ui.spinner(); }
                            });
                            if self.phone_hdr_probe.temporary_forward_uncertain() {
                                ui.label(egui::RichText::new(Text::UsbForwardUncertain.get(en)).color(Self::AMBER));
                            }
                            Self::help(ui,Text::VideoNextSessionCompact.get(en));
                            if !mode_available(&st.video_codec) {
                                ui.label(egui::RichText::new(Text::HdrSavedModeUnavailable.get(en)).color(Self::AMBER));
                                let mut choices = 0;
                                for (codec, label) in [("hevc", Text::ChooseHevcSdr), ("h264", Text::ChooseH264Sdr), ("hevc10", Text::ChooseHevc10Sdr)] {
                                    if !mode_available(codec) { continue; }
                                    choices += 1;
                                    if ui.add_enabled(profile_editable, egui::Button::new(label.get(en))).clicked() {
                                        st.video_codec = codec.into();
                                        lock_unpoisoned(&self.state).video_codec = st.video_codec.clone();
                                        self.stage_stream_profile(&st.video_codec, st.bitrate_mbps, st.stream_fps);
                                    }
                                }
                                if choices == 0 { Self::help(ui, Text::NoSupportedSdrDecoder.get(en)); }
                            }
                            if st.video_codec=="hevc10" { Self::help(ui,Text::VideoMain10Compact.get(en)); }
                            else if matches!(st.video_codec.as_str(), "hevc_hdr10"|"hevc_hlg"|"hevc_hdr10plus"|"hevc_dovi_p81") {
                                Self::help(ui,Text::VideoHdrConversionCompact.get(en));
                            }
                            let mut changed_br = false;
                            let mut flush_br = false;
                            let mut slider_val = if st.bitrate_mbps == 0 { 150 } else { st.bitrate_mbps };
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui,Text::VideoBitrate.get(en));
                                let r = ui.add_enabled(profile_editable && st.bitrate_mbps != 0, egui::Slider::new(&mut slider_val, 5..=150).suffix(Text::Mbps.get(en)));
                                if r.changed() {
                                    st.bitrate_mbps = slider_val;
                                    changed_br = true;
                                }
                                if r.drag_stopped() { flush_br = true; }
                                let unlim = st.bitrate_mbps == 0;
                                if ui.add_enabled(profile_editable && (st.video_codec != "hevc_dovi_p81" || unlim), ChoiceButton::new(unlim, Text::NoBitrateCapCQP.get(en))).clicked() {
                                    st.bitrate_mbps = if unlim { 50 } else { 0 };
                                    changed_br = true;
                                    flush_br = true;
                                }
                            });
                            if st.video_codec == "hevc_dovi_p81" {
                                ui.label(egui::RichText::new(Text::DolbyP81CbrOnly.get(en)).size(14.0).color(if valid_profile_bitrate(&st.video_codec, st.bitrate_mbps) { Self::MUTED } else { Self::AMBER }));
                            } else if st.bitrate_mbps == 0 {
                                ui.label(egui::RichText::new(Text::CQP18WorksBestOverUSBVideo.get(en)).size(14.0).color(egui::Color32::from_rgb(251, 191, 36)));
                            }
                            if changed_br {
                                lock_unpoisoned(&self.state).bitrate_mbps = st.bitrate_mbps;
                                if flush_br {
                                    self.save_stream_cfg_now(&st.video_codec, st.bitrate_mbps, st.stream_fps);
                                } else {
                                    self.mark_stream_cfg_dirty();
                                }
                            } else if flush_br {
                                self.flush_dirty_cfg(true, now);
                            }

                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui,Text::ConfiguredStreamRateFPS.get(en));
                                let mut cap = st.stream_fps;
                                let r = ui.add_enabled(profile_editable, fps_cap_control(&mut cap));
                                if r.changed() {
                                    if let Some(cap) = valid_fps_cap(cap) {
                                        st.stream_fps = cap;
                                        lock_unpoisoned(&self.state).stream_fps = cap;
                                        self.mark_stream_cfg_dirty();
                                    }
                                }
                                if r.drag_stopped() { self.flush_dirty_cfg(true, now); }
                            });
                            Self::metric(ui, Text::PhoneDisplayCurrentMax.get(en), format_phone_refresh_status(phone_caps.as_ref(),stale_caps.as_ref(),en),
                                if phone_caps.as_ref().is_some_and(|c| c.display_millihz.is_some()) { Self::INK } else { Self::MUTED });
                            if phone_caps.as_ref().is_some_and(|c| c.display_reduced_in_power_save()) {
                                ui.label(egui::RichText::new(Text::PhonePowerSaveReduced.get(en)).size(14.0).color(Self::AMBER));
                            }
                            if st.video_codec=="hevc_hdr10plus" { Self::help(ui,Text::VideoHdr10PlusRateCompact.get(en)); }

                            ui.separator();
                            let disclosure=if self.video_details_open { "▾" } else { "▸" };
                            if Self::choice(ui, self.video_details_open,format!("{disclosure}  {}",Text::VideoCodecHdrDetails.get(en))).clicked() {
                                self.video_details_open=!self.video_details_open;
                            }
                            if self.video_details_open {
                            Self::help(ui, Text::StreamCodecNextSession.get(en));
                            Self::help(ui, Text::HardwareDecoderDiagnostics.get(en));
                            if using_last_caps { Self::help(ui,Text::VideoLastCapsStartRechecks.get(en)); }
                            let dec = choice_caps.cloned().unwrap_or_default();
                            for (name, ordinary, uhd) in [("H.264", dec.h264, dec.h264_4k), ("HEVC Main", dec.hevc, dec.hevc_4k)] {
                                ui.label(format!("{name} · 2160×1080: {} · 4K (3840×2160): {}", format_decoder_capability(ordinary, en), format_decoder_capability(uhd, en)));
                            }
                            Self::help(ui, Text::DecoderAdvertisedNotSustained.get(en));
                            if let Some(caps) = choice_caps {
                                if !caps.hdr_types_known() || !caps.main10_known() {
                                    Self::help(ui, Text::HdrCapabilitiesUnknown.get(en));
                                } else if !mode_available("hevc_hdr10") && !mode_available("hevc_hlg") && !mode_available("hevc_hdr10plus") && !mode_available("hevc_dovi_p81") {
                                    Self::help(ui, Text::HdrNoCompatibleModes.get(en));
                                }
                                if caps.supports_hdr_type(1) {
                                    Self::help(ui, Text::DolbyVisionDetected.get(en));
                                    let dv_flag = |flag: Option<bool>| format_decoder_capability(phone_hdr::DecoderCapability { supported: flag, advertised_max_millifps: None }, en);
                                    ui.label(format!("{}: {} · 2160×1080: {}", Text::DolbyVisionHardwareDecoder.get(en), dv_flag(caps.dv_hw_decode), dv_flag(caps.dv_stream_decode)));
                                }
                                if caps.supports_hdr_type(4) {
                                    Self::help(ui, match caps.hdr10plus_decode {
                                        Some(true) if mode_available("hevc_hdr10plus") => Text::Hdr10PlusDecoderDetected,
                                        Some(true) if !caps.supports_mode("hevc10") => Text::Hdr10PlusMain10Required,
                                        Some(true) if caps.hdr10plus_au != Some(true) => Text::Hdr10PlusAuRequired,
                                        Some(true) => Text::Hdr10PlusHelperMissing,
                                        Some(false) => Text::Hdr10PlusDisplayOnly,
                                        None => Text::Hdr10PlusDisplayUnknownDecoder,
                                    }.get(en));
                                }
                            } else {
                                Self::help(ui, Text::HdrCapabilitiesUnknown.get(en));
                            }
                            let dv = dovi;
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new(Text::DolbyP81Checks.get(en)).strong());
                            Self::metric(ui, Text::DolbyDisplayCheck.get(en), dolby_check_label(dv.display, en), Self::INK);
                            Self::metric(ui, Text::DolbyP81DecoderCheck.get(en), dolby_check_label(dv.exact_decoder_rate, en), Self::INK);
                            Self::metric(ui, Text::DolbyP81RateCheck.get(en), format!("{} / {} FPS", format_dolby_check_rate(dv.requested_millifps, en), format_dolby_check_rate(dv.advertised_max_millifps, en)), Self::INK);
                            Self::metric(ui, Text::DolbyProtocolCheck.get(en), dolby_check_label(dv.protocol, en), Self::INK);
                            Self::metric(ui, Text::DolbyIntentCheck.get(en), dolby_check_label(dv.accepted_intent, en), Self::INK);
                            Self::metric(ui, Text::DolbyActiveCheck.get(en), dolby_check_label(dv.decoder_active, en), Self::INK);
                            Self::metric(ui, Text::DolbySenderCheck.get(en), dolby_check_label(dv.production_helper, en), Self::INK);
                            if !dv.positively_eligible() { Self::help(ui, Text::DolbyP81Unavailable.get(en)); }
                            else { Self::help(ui, Text::DolbyP81Experimental.get(en)); }
                            Self::help(ui, Text::DolbyP81IntentRequired.get(en));
                            if mode_available("hevc10") {
                                Self::help(ui, Text::Main10SdrNotice.get(en));
                            }
                            if mode_available("hevc_hdr10") || mode_available("hevc_hlg") || mode_available("hevc_hdr10plus") || mode_available("hevc_dovi_p81") {
                                Self::help(ui, Text::HdrConversionNotice.get(en));
                            }
                            ui.label(egui::RichText::new(Text::AdaptiveStreamRateHint.get(en)).size(14.0).color(Self::MUTED));
                            let (physical_display, eye_ceiling) = format_phone_render_ceiling(choice_caps);
                            let label=if using_last_caps {Text::PhoneDisplayPhysicalLast}else{Text::PhoneDisplayPhysicalResolution};
                                Self::metric(ui,label.get(en),physical_display,Self::INK);
                            let label=if using_last_caps {Text::EyeCeilingLast}else{Text::RecommendedEyeRenderCeiling};
                                Self::metric(ui,label.get(en),eye_ceiling,Self::INK);
                            Self::help(ui, Text::EyeRenderCeilingNotRuntime.get(en));
                            if phone_caps.as_ref().and_then(|c| c.recommended_eye_ceiling()).is_none() {
                                Self::help(ui, Text::EyeRenderCeilingUnknown.get(en));
                            }
                            if st.video_codec == "hevc_hdr10plus" {
                                Self::help(ui, Text::Hdr10PlusRateLimit.get(en));
                            }
                            }
                        });

                        ui.add_space(12.0);
                            }
                        });
                    }

                    Tab::Controller => {
                        let binding_active = self.binding_vr_action.is_some() || self.binding_vr_axis.is_some();
                        let poll_fast = !self.preview && (focused_now || binding_active);
                        if poll_fast {
                            ctx.request_repaint_after(Duration::from_millis(16));
                        }

                        // Direct XInput polling when focused or actively binding so controller works even when SteamVR is OFF
                        let (local_slot, local_mask, local_axes) = if poll_fast { poll_local_xinput(st.xinput_slot) } else { (-1, 0, [0.0; 6]) };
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
                                    let mut g = lock_unpoisoned(&self.state);
                                    g.stick_axis_map[vr_ax] = p_idx as i32;
                                    g.last_log = Some(Notice::Mapping { label: Text::Axis, from: p_idx as usize, to: vr_ax as usize });
                                    self.persist_ui_cfg(g);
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
                                        let mut g = lock_unpoisoned(&self.state);
                                        for i in 0..16 {
                                            if g.pad_map[i] == target_act && i != phys_idx {
                                                g.pad_map[i] = 0;
                                                st.pad_map[i] = 0;
                                                cleared_old.push(i);
                                            }
                                        }
                                        g.pad_map[phys_idx] = target_act;
                                        g.last_log = Some(Notice::Mapping { label: Text::Button, from: phys_idx as usize, to: target_act as usize });
                                        self.persist_ui_cfg(g);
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

                        Self::card(ui, Text::ControllerXInputVirtualVRControllers.get(en), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let slot_txt = if eff_slot >= 0 {
                                    format!("{} #{}", Text::GamepadSlot.get(en), eff_slot)
                                } else {
                                    Text::NoXInputGamepadFoundCheckUSBBluetooth.get(en).into()
                                };
                                let slot_col = if eff_slot >= 0 { egui::Color32::from_rgb(52, 211, 153) } else { egui::Color32::from_rgb(251, 191, 36) };
                                ui.label(egui::RichText::new(slot_txt).strong().color(slot_col));
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::ControllerXInputSlot.get(en));
                                for (val, name) in [(-1, Text::Auto.get(en)), (0, Text::Slot0.get(en)), (1, Text::Slot1.get(en)), (2, Text::Slot2.get(en)), (3, Text::Slot3.get(en))] {
                                    if Self::choice(ui, st.xinput_slot == val, name).clicked() {
                                        { let mut g = lock_unpoisoned(&self.state); g.xinput_slot = val; self.persist_ui_cfg(g); }
                                        send_udp(DRIVER_PORT, &format!("SET_XINPUT_IDX {}", val));
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::ControllerOrientationKinect.get(en));
                                if Self::choice(ui, st.ctrl_orient_mode == 0, Text::ShoulderForearmHand.get(en)).clicked() {
                                    st.ctrl_orient_mode = 0;
                                    { let mut g = lock_unpoisoned(&self.state); g.ctrl_orient_mode = 0; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, "SET_CTRL_MODE 0");
                                }
                                if Self::choice(ui, st.ctrl_orient_mode == 1, Text::HandOnly.get(en)).clicked() {
                                    st.ctrl_orient_mode = 1;
                                    { let mut g = lock_unpoisoned(&self.state); g.ctrl_orient_mode = 1; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, "SET_CTRL_MODE 1");
                                }
                            });
                            if st.ctrl_orient_mode == 1 {
                                ui.label(egui::RichText::new(Text::HandOnlyModeCanCauseJitterDuring.get(en)).size(14.0).color(egui::Color32::from_rgb(251, 191, 36)));
                            }
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::StickDeadzone.get(en));
                                let mut dz = st.stick_deadzone;
                                let r = ui.add(egui::Slider::new(&mut dz, 0.0..=0.30).step_by(0.01).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                                if r.changed() {
                                    lock_unpoisoned(&self.state).stick_deadzone = dz;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(DRIVER_PORT, &format!("SET_DEADZONE {:.2}", dz));
                                }
                                if r.drag_stopped() { self.flush_dirty_cfg(true, now); }
                            });
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::Sensitivity.get(en));
                                let mut sens = st.stick_sens;
                                let r = ui.add(egui::Slider::new(&mut sens, 0.50..=1.50).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                                if r.changed() {
                                    lock_unpoisoned(&self.state).stick_sens = sens;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(DRIVER_PORT, &format!("SET_STICK_SENS {:.2}", sens));
                                }
                                if r.drag_stopped() { self.flush_dirty_cfg(true, now); }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::HapticVibration.get(en));
                                let mut hap = st.haptic_strength;
                                let r = ui.add(egui::Slider::new(&mut hap, 0.0..=1.0).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                                if r.changed() {
                                    lock_unpoisoned(&self.state).haptic_strength = hap;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(DRIVER_PORT, &format!("SET_HAPTIC {:.2}", hap));
                                }
                                if r.drag_stopped() { self.flush_dirty_cfg(true, now); }
                            });
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(Text::HapticTestLeft.get(en)).clicked() { send_udp(DRIVER_PORT, "TEST_HAPTIC_L"); }
                                if ui.button(Text::HapticTestRight.get(en)).clicked() { send_udp(DRIVER_PORT, "TEST_HAPTIC_R"); }
                                if ui.button(Text::TestBoth.get(en)).clicked() { send_udp(DRIVER_PORT, "TEST_HAPTIC"); }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(Text::SwapStickAxesLR.get(en)).clicked() {
                                    st.stick_axis_map.swap(0, 2);
                                    st.stick_axis_map.swap(1, 3);
                                    st.stick_axis_inv.swap(0, 2);
                                    st.stick_axis_inv.swap(1, 3);
                                    {
                                        let mut g = lock_unpoisoned(&self.state);
                                        g.stick_axis_map = st.stick_axis_map;
                                        g.stick_axis_inv = st.stick_axis_inv;
                                        self.persist_ui_cfg(g);
                                    }
                                    for i in 0..4 {
                                        send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} {}", i, st.stick_axis_map[i], st.stick_axis_inv[i]));
                                    }
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::Presets.get(en));
                                if ui.button(Text::Default.get(en)).clicked() {
                                    let m = DEFAULT_PAD_MAP;
                                    { let mut g = lock_unpoisoned(&self.state); g.pad_map = m; self.persist_ui_cfg(g); }
                                    self.ui_cfg_dirty = false;
                                    self.ui_cfg_dirty_at = None;
                                    st.pad_map = m;
                                    for (i, &act) in m.iter().enumerate() { send_udp(DRIVER_PORT, &format!("MAP_BTN {} {}", i, act)); }
                                }
                                if ui.button(Text::VrchatDpadPreset.get(en)).clicked() {
                                    let m = VRCHAT_DPAD_PAD_MAP;
                                    { let mut g = lock_unpoisoned(&self.state); g.pad_map = m; self.persist_ui_cfg(g); }
                                    self.ui_cfg_dirty = false;
                                    self.ui_cfg_dirty_at = None;
                                    st.pad_map = m;
                                    for (i, &act) in m.iter().enumerate() { send_udp(DRIVER_PORT, &format!("MAP_BTN {} {}", i, act)); }
                                }
                            });
                        });

                        ui.add_space(10.0);
                        Self::card(ui, Text::ButtonRemappingClickAVRButtonThen.get(en), |ui| {
                            if self.binding_vr_action.is_some() || self.binding_vr_axis.is_some() {
                                ui.label(egui::RichText::new(Text::PressAGamepadButtonEscCancels.get(en)).strong().size(14.0).color(egui::Color32::from_rgb(251, 191, 36)));
                                ui.add_space(6.0);
                            }

                            let mut clear_phys: Option<usize> = None;
                            let mut axis_action: Option<(usize, i32, i32)> = None;
                            Self::responsive_columns(ui, Self::bounded_width(ui), 720.0, |ui, column| {
                                Self::draw_vr_controller(ui, en, column == 0, &st.pad_map, eff_mask, &st.stick_axis_map, &st.stick_axis_inv, &local_axes, &mut self.binding_vr_axis, &mut axis_action, &mut self.binding_vr_action, &mut self.binding_prev_mask, &mut clear_phys);
                            });

                            if let Some((vr_ax, p_ax, inv)) = axis_action {
                                {
                                    let mut g = lock_unpoisoned(&self.state);
                                    g.stick_axis_map[vr_ax] = p_ax;
                                    g.stick_axis_inv[vr_ax] = inv;
                                    self.persist_ui_cfg(g);
                                }
                                send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} {}", vr_ax, p_ax, inv));
                            }

                            if let Some(act_id_u) = clear_phys {
                                let act_id = act_id_u as i32;
                                let mut cleared = Vec::new();
                                {
                                    let mut g = lock_unpoisoned(&self.state);
                                    for i in 0..16 {
                                        if g.pad_map[i] == act_id {
                                            g.pad_map[i] = 0;
                                            st.pad_map[i] = 0;
                                            cleared.push(i);
                                        }
                                    }
                                    self.persist_ui_cfg(g);
                                }
                                for i in cleared {
                                    send_udp(DRIVER_PORT, &format!("MAP_BTN {} 0", i));
                                }
                            }

                            ui.add_space(10.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.add(egui::Button::new(Text::ResetBothControllers.get(en)).min_size(egui::vec2(320.0, 32.0))).clicked() {
                                    let snapshot = {
                                        let mut g = lock_unpoisoned(&self.state);
                                        apply_default_controller_layout(&mut g);
                                        g.last_log = Some(Notice::Message(Text::BothControllerLayoutsWereReset));
                                        g.clone()
                                    };
                                    st.pad_map = snapshot.pad_map;
                                    st.left_stick_src = snapshot.left_stick_src;
                                    st.right_stick_src = snapshot.right_stick_src;
                                    st.stick_axis_map = snapshot.stick_axis_map;
                                    st.stick_axis_inv = snapshot.stick_axis_inv;
                                    self.save_ui_cfg_now(&snapshot);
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
                        if !self.preview && self.vrchat_probe.is_none() && self.vrchat_retry_at.is_none_or(|t| now >= t) {
                            match vrchat::Probe::start(now) {
                                Some(probe) => {
                                    self.vrchat_probe = Some(probe);
                                    self.vrchat_retry_at = None;
                                }
                                None => {
                                    self.vrchat_retry_at = Some(now + VRCHAT_SPAWN_RETRY_BACKOFF);
                                }
                            }
                        }
                        let result = self.vrchat_probe.as_mut().and_then(|probe| probe.poll(now));
                        Self::vrchat_card(ui, en, result, &st, now);
                        Self::card(ui, Text::FbtCalibrationTitle.get(en), |ui| {
                            use telemetry::FbtCalibration::*;
                            ui.label(Text::FbtDescription.get(en));
                            Self::help(ui, Text::FbtAvatarLimit.get(en));
                            if let Some((profile, status)) = st.driver_sample.and_then(|sample| sample.fbt_profile_at_poll(now)) {
                                if self.fbt_last_profile != Some(profile) {
                                    self.fbt_last_profile = Some(profile);
                                    self.fbt_draft = Some(profile);
                                }
                                let label = match status {
                                    Idle => Text::FbtIdle,
                                    Sampling => Text::FbtSampling,
                                    Ready => Text::FbtReady,
                                    FitLimited => Text::FbtFitLimited,
                                    BadFit => Text::FbtBadFit,
                                    Timeout => Text::FbtTimeout,
                                    SaveError => Text::FbtSaveError,
                                };
                                ui.label(egui::RichText::new(label.get(en)).strong());
                                let sampling = status == Sampling;
                                let freeze=st.driver_sample.and_then(|sample|sample.fbt_freeze_at_poll(now));
                                use telemetry::FbtFreezeStatus as Freeze;
                                let freeze_capturing=freeze.map(|f|f.status)==Some(Freeze::Capturing);
                                let frozen=freeze.map(|f|f.status)==Some(Freeze::Frozen);
                                let freeze_busy=freeze_capturing||frozen;
                                let manual_busy=sampling||freeze_capturing;
                                if sampling { self.fbt_draft = Some(profile); }
                                ui.separator();ui.heading(Text::FbtFreezeTitle.get(en));ui.label(Text::FbtFreezeHelp.get(en));
                                if let Some(f)=freeze {
                                    let label=match f.status {Freeze::Idle=>Text::FbtFreezeIdle,Freeze::Capturing=>Text::FbtFreezeCapturing,Freeze::Frozen=>Text::FbtFreezeActive,Freeze::Timeout=>Text::FbtFreezeTimeout,Freeze::Expired=>Text::FbtFreezeExpired};
                                    if !frozen||f.desktop_locked||!f.desktop_ready {self.desktop_freeze_confirm=false;}
                                    if f.desktop_locked {ui.colored_label(egui::Color32::RED,Text::FbtDesktopActive.get(en));}
                                    if frozen&&!f.desktop_locked {ui.label(Text::FbtDesktopWarning.get(en));ui.add_enabled(f.desktop_ready&&!self.preview,egui::Checkbox::new(&mut self.desktop_freeze_confirm,Text::FbtDesktopConfirm.get(en)));
                                        if ui.add_enabled(f.desktop_ready&&self.desktop_freeze_confirm&&!self.preview,egui::Button::new(Text::FbtDesktopLock.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_DESKTOP CONFIRM_HEADSET_REMOVED");self.desktop_freeze_confirm=false;}
                                        if !f.desktop_ready {Self::help(ui, Text::FbtDesktopMissing.get(en));}}
                                    if frozen {ui.colored_label(egui::Color32::YELLOW,egui::RichText::new(label.get(en)).strong());} else {ui.label(label.get(en));}
                                    if freeze_busy {
                                        let seconds=f.left.as_secs();
                                        ui.label(format!("{}: {:02}:{:02} · {}: {}",Text::FbtFreezeLeft.get(en),seconds/60,seconds%60,Text::FbtFreezeSamples.get(en),f.samples));
                                        if frozen&&f.left<Duration::from_secs(30) {ui.colored_label(egui::Color32::YELLOW,Text::FbtFreezeEnding.get(en));}
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.add_enabled(!self.preview&&!sampling&&!freeze_busy,egui::Button::new(Text::FbtFreezeStart.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_CAPTURE");}
                                        if ui.add_enabled(!self.preview&&!sampling&&!freeze_busy,egui::Button::new(Text::FbtFreezeCaptureAll.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_CAPTURE_ALL");}
                                        if ui.add_enabled(!self.preview&&freeze_busy,egui::Button::new(Text::FbtFreezeRelease.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_RELEASE");}
                                        if ui.add_enabled(!self.preview&&frozen,egui::Button::new(Text::FbtFreezeRenew.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_RENEW");}
                                    });
                                } else {self.desktop_freeze_confirm=false;Self::help(ui, Text::FbtFreezeUnavailable.get(en));if ui.add_enabled(!self.preview,egui::Button::new(Text::FbtFreezeRelease.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_RELEASE");}}
                                ui.separator();
                                ui.horizontal_wrapped(|ui| {
                                    if ui.add_enabled(!sampling && !freeze_busy && !self.preview, egui::Button::new(Text::FbtAuto.get(en))).clicked() {
                                        self.fbt_draft = None;
                                        send_udp(DRIVER_PORT, "FBT_AUTO");
                                    }
                                    if ui.add_enabled(sampling && !self.preview, egui::Button::new(Text::FbtCancel.get(en))).clicked() {
                                        self.fbt_draft = None;
                                        send_udp(DRIVER_PORT, "FBT_CANCEL");
                                    }
                                    if ui.add_enabled(!manual_busy && !self.preview, egui::Button::new(Text::FbtReset.get(en))).clicked() {
                                        self.fbt_draft = Some([0; 8]);
                                        send_udp(DRIVER_PORT, "FBT_RESET");
                                    }
                                });
                                ui.separator();
                                ui.label(Text::FbtAvatarInput.get(en));
                                Self::help(ui, Text::FbtAvatarExplanation.get(en));
                                let avatar_fit = st.driver_sample.and_then(|sample| sample.fbt_avatar_fit_at_poll(now));
                                ui.add_enabled(!sampling && !freeze_busy && !self.preview,
                                    egui::TextEdit::singleline(&mut self.fbt_avatar_code).char_limit(160).desired_width(f32::INFINITY).hint_text("VRFAV1:…"));
                                let code = avatar_profile::validated_code(&self.fbt_avatar_code);
                                if !self.fbt_avatar_code.trim().is_empty() && code.is_none() {
                                    Self::help(ui, Text::FbtAvatarInvalid.get(en));
                                }
                                if avatar_fit.is_none() { Self::help(ui, Text::FbtAvatarDriverUnavailable.get(en)); }
                                if ui.add_enabled(!sampling && !freeze_busy && !self.preview && avatar_fit.is_some() && code.is_some(), egui::Button::new(Text::FbtAvatarAuto.get(en))).clicked() {
                                    if let Some(code) = code { send_udp(DRIVER_PORT, &format!("FBT_AUTO_AVATAR {}",code)); self.fbt_draft=None; }
                                }
                                if let Some((true,error,_))=avatar_fit.filter(|_| matches!(status,Ready|FitLimited|BadFit)) {
                                    ui.label(format!("{}: {:.1}%", Text::FbtFitError.get(en), error as f32/10.0));
                                }
                                let limits=avatar_fit.filter(|(avatar,_,_)| *avatar && matches!(status,Ready|FitLimited|BadFit)).map(|(_,_,limits)|limits).unwrap_or(0);
                                let fit_errors=st.driver_sample.and_then(|sample| sample.fbt_errors_at_poll(now)).filter(|_| matches!(status,Ready|FitLimited|BadFit));
                                let mut draft = self.fbt_draft.unwrap_or(profile);
                                if ui.add_enabled(!manual_busy && !self.preview, egui::Button::new(Text::FbtExactProximal.get(en))).clicked() {
                                    draft[4] = 35; draft[5] = 35; draft[6] = 100; draft[7] = 100;
                                }

                                let labels = [Text::FbtWaist, Text::FbtChest, Text::FbtLeftFoot, Text::FbtRightFoot,
                                    Text::FbtLeftKnee, Text::FbtRightKnee, Text::FbtLeftArm, Text::FbtRightArm];
                                egui::ScrollArea::horizontal().id_salt("fbt_placement_scroll").show(ui, |ui| {
                                    egui::Grid::new("fbt_placement").striped(true).show(ui, |ui| {
                                    for (i, label) in labels.iter().enumerate() {
                                        ui.label(label.get(en));
                                        ui.add_enabled(!manual_busy && !self.preview, egui::Slider::new(&mut draft[i], 0..=100).suffix("%"));
                                        ui.monospace(format!("{}%", profile[i]));
                                        if let Some(errors)=fit_errors { ui.monospace(format!("{:.1}% Δ",errors[i] as f32/10.0)); } else { ui.label(""); }
                                        if limits&(1u8<<i)!=0 { ui.label(Text::FbtFitRestricted.get(en)); } else { ui.label(""); }
                                        ui.end_row();
                                    }
                                });
                                });
                                self.fbt_draft = Some(draft);
                                ui.horizontal_wrapped(|ui| {
                                    if ui.add_enabled(!manual_busy && !self.preview && draft != profile, egui::Button::new(Text::FbtApply.get(en))).clicked() {
                                        let values = draft.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
                                        send_udp(DRIVER_PORT, &format!("SET_FBT_PROFILE {}", values));
                                    }
                                    if ui.add_enabled(!sampling, egui::Button::new(Text::FbtReload.get(en))).clicked() {
                                        self.fbt_draft = Some(profile);
                                    }
                                });
                            } else {
                                self.fbt_draft = None;
                                self.fbt_last_profile = None;
                                Self::help(ui, Text::FbtUnavailable.get(en));
                            }
                        });
                        Self::card(ui,Text::FbtXyzTitle.get(en),|ui| {
                            ui.label(Text::FbtXyzHelp.get(en));
                            let freeze=st.driver_sample.and_then(|sample|sample.fbt_freeze_at_poll(now));
                            if freeze.map(|f|f.status)==Some(telemetry::FbtFreezeStatus::Frozen){ui.colored_label(egui::Color32::YELLOW,Text::FbtFreezeLiveDiag.get(en));}
                            let xyz_busy=freeze.map(|f|f.status)==Some(telemetry::FbtFreezeStatus::Capturing);
                            let active=st.driver_sample.and_then(|sample|sample.fbt_offsets_at_poll(now));
                            if let Some((confirmed,status))=active {
                                if self.fbt_xyz_last!=Some(confirmed) {self.fbt_xyz_last=Some(confirmed);self.fbt_xyz_draft=Some(confirmed);}
                                use telemetry::FbtXyzStatus::*;
                                match status {
                                    Saved=>{Self::help(ui, Text::FbtXyzSaved.get(en));},
                                    SaveError=>{ui.colored_label(egui::Color32::LIGHT_RED,Text::FbtXyzSaveError.get(en));},
                                    InvalidSaved=>{ui.colored_label(egui::Color32::YELLOW,Text::FbtXyzInvalidSaved.get(en));},
                                    Idle=>{},
                                }
                                let diag=st.driver_sample.and_then(|sample|sample.fbt_xyz_diagnostic_at_poll(now));
                                let mut draft=self.fbt_xyz_draft.unwrap_or(confirmed);
                                let labels=[Text::FbtWaist,Text::FbtChest,Text::FbtLeftFoot,Text::FbtRightFoot,Text::FbtLeftKnee,Text::FbtRightKnee,Text::FbtLeftArm,Text::FbtRightArm];
                                egui::ScrollArea::horizontal().id_salt("fbt_xyz_offsets_scroll").show(ui, |ui| {
                                    egui::Grid::new("fbt_xyz_offsets").striped(true).show(ui,|ui| {
                                    ui.label(""); ui.label("X"); ui.label("Y"); ui.label("Z"); ui.label(Text::FbtXyzConfirmed.get(en)); ui.label(Text::FbtXyzRaw.get(en)); ui.label(Text::FbtXyzSegment.get(en)); ui.label(Text::FbtXyzBasis.get(en)); ui.end_row();
                                    for i in 0..8 {
                                        ui.label(labels[i].get(en));
                                        for j in 0..3 {ui.add_enabled(!self.preview&&!xyz_busy,egui::DragValue::new(&mut draft[i][j]).range(-20..=20).speed(0.5));}
                                        ui.monospace(format!("{}/{}/{}",confirmed[i][0],confirmed[i][1],confirmed[i][2]));
                                        if let Some(d)=diag {
                                            let bit=1u8<<i;
                                            ui.label(if d.joints&bit!=0 {Text::FbtXyzMeasured.get(en)} else {Text::FbtXyzMissing.get(en)});
                                            ui.label(if d.segments&bit!=0 {Text::FbtXyzMeasured.get(en)} else {Text::FbtXyzMissing.get(en)});
                                            let msg=if d.applied&bit!=0 {Text::FbtXyzApplied} else if d.frames&bit!=0 {Text::FbtXyzMeasured} else {Text::FbtXyzFallback};
                                            ui.label(msg.get(en));
                                        } else {ui.label("—"); ui.label("—"); ui.label("—");}
                                        ui.end_row();
                                    }
                                });
                                });
                                if diag.is_none() {Self::help(ui, Text::FbtXyzNoFresh.get(en));}
                                let valid=telemetry::valid_fbt_offsets(&draft);
                                if !valid {ui.colored_label(egui::Color32::YELLOW,Text::FbtXyzInvalid.get(en));}
                                self.fbt_xyz_draft=Some(draft);
                                ui.horizontal_wrapped(|ui| {
                                    if ui.add_enabled(!self.preview && !xyz_busy && valid && draft!=confirmed,egui::Button::new(Text::FbtXyzApply.get(en))).clicked() {
                                        send_udp(DRIVER_PORT,&format!("SET_FBT_OFFSETS {}",telemetry::format_fbt_offsets(&draft)));
                                    }
                                    if ui.add_enabled(!self.preview&&!xyz_busy,egui::Button::new(Text::FbtXyzReset.get(en))).clicked() {
                                        self.fbt_xyz_draft=Some([[0;3];8]);send_udp(DRIVER_PORT,"RESET_FBT_OFFSETS");
                                    }
                                    if ui.button(Text::FbtReload.get(en)).clicked(){self.fbt_xyz_draft=Some(confirmed);}
                                });
                            } else { self.fbt_xyz_last=None;self.fbt_xyz_draft=None;Self::help(ui, Text::FbtXyzUnavailable.get(en)); }
                        });
                        Self::card(ui, Text::Kinect360FullBodyTracking.get(en), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let mode_lbl = if st.kinect_seated { Text::ModeSeated.get(en) } else { Text::ModeStandingFullBody.get(en) };
                                if ui.button(mode_lbl).clicked() {
                                    st.kinect_seated = !st.kinect_seated;
                                    { let mut g = lock_unpoisoned(&self.state); g.kinect_seated = st.kinect_seated; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_SEATED {}", if st.kinect_seated { 1 } else { 0 }));
                                }
                                let mir_lbl = if st.kinect_mirror { Text::MirrorON.get(en) } else { Text::MirrorOFF.get(en) };
                                if ui.button(mir_lbl).clicked() {
                                    st.kinect_mirror = !st.kinect_mirror;
                                    { let mut g = lock_unpoisoned(&self.state); g.kinect_mirror = st.kinect_mirror; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_MIRROR {}", if st.kinect_mirror { 1 } else { 0 }));
                                }
                                let at_lbl = if st.kinect_auto_tilt { Text::AutoFocusON.get(en) } else { Text::AutoFocusOFF.get(en) };
                                if ui.button(at_lbl).clicked() {
                                    st.kinect_auto_tilt = !st.kinect_auto_tilt;
                                    { let mut g = lock_unpoisoned(&self.state); g.kinect_auto_tilt = st.kinect_auto_tilt; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_AUTO_TILT {}", if st.kinect_auto_tilt { 1 } else { 0 }));
                                }
                                let lk_lbl = if st.kinect_motor_locked { Text::MotorLocked.get(en) } else { Text::MotorUnlocked.get(en) };
                                if ui.button(lk_lbl).clicked() {
                                    st.kinect_motor_locked = !st.kinect_motor_locked;
                                    { let mut g = lock_unpoisoned(&self.state); g.kinect_motor_locked = st.kinect_motor_locked; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_MOTOR_LOCK {}", if st.kinect_motor_locked { 1 } else { 0 }));
                                }
                            });

                            ui.add_space(10.0);
                            if st.driver_ok {
                                let reported = st.kinect_tilt.clamp(KINECT_TILT_MIN, KINECT_TILT_MAX);
                                let holding = self.tilt_hold_until.is_some_and(|until| now < until);
                                if !self.tilt_synced || (!self.tilt_dragging && !holding) {
                                    st.tilt_target = reported;
                                    lock_unpoisoned(&self.state).tilt_target = reported;
                                    self.tilt_synced = true;
                                }
                            } else {
                                self.tilt_synced = false;
                            }
                            st.tilt_target = st.tilt_target.clamp(KINECT_TILT_MIN, KINECT_TILT_MAX);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(if st.driver_ok { format!("{}: {:+}°", Text::MotorTilt.get(en), st.kinect_tilt) } else { Text::MotorTiltNoData.get(en).into() });
                                let tilt_resp = ui.add_enabled(!st.kinect_motor_locked, egui::Slider::new(&mut st.tilt_target, KINECT_TILT_MIN..=KINECT_TILT_MAX));
                                self.tilt_dragging = tilt_resp.dragged() || tilt_resp.is_pointer_button_down_on();
                                if tilt_resp.changed() {
                                    st.tilt_target = st.tilt_target.clamp(KINECT_TILT_MIN, KINECT_TILT_MAX);
                                    lock_unpoisoned(&self.state).tilt_target = st.tilt_target;
                                    self.tilt_hold_until = Some(now + Duration::from_secs(3));
                                    send_udp(DRIVER_PORT, &kinect_tilt_command(st.tilt_target));
                                }
                                if ui.add_enabled(!st.kinect_motor_locked, egui::Button::new("▲ +5°")).clicked() {
                                    st.tilt_target = (st.tilt_target + 5).clamp(KINECT_TILT_MIN, KINECT_TILT_MAX);
                                    lock_unpoisoned(&self.state).tilt_target = st.tilt_target;
                                    self.tilt_hold_until = Some(now + Duration::from_secs(3));
                                    send_udp(DRIVER_PORT, &kinect_tilt_command(st.tilt_target));
                                }
                                if ui.add_enabled(!st.kinect_motor_locked, egui::Button::new("▼ -5°")).clicked() {
                                    st.tilt_target = (st.tilt_target - 5).clamp(KINECT_TILT_MIN, KINECT_TILT_MAX);
                                    lock_unpoisoned(&self.state).tilt_target = st.tilt_target;
                                    self.tilt_hold_until = Some(now + Duration::from_secs(3));
                                    send_udp(DRIVER_PORT, &kinect_tilt_command(st.tilt_target));
                                }
                                if ui.add_enabled(!st.kinect_motor_locked, egui::Button::new(Text::Level0.get(en))).clicked() {
                                    st.tilt_target = 0;
                                    lock_unpoisoned(&self.state).tilt_target = 0;
                                    self.tilt_hold_until = Some(now + Duration::from_secs(3));
                                    send_udp(DRIVER_PORT, "KINECT_TILT_ZERO");
                                }
                            });

                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::PlayspaceCenterDistanceZM.get(en));
                                let mut cz = st.kinect_center_z;
                                let r = ui.add(egui::Slider::new(&mut cz, 1.0..=3.5).step_by(0.05));
                                if r.changed() {
                                    lock_unpoisoned(&self.state).kinect_center_z = cz;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(DRIVER_PORT, &format!("SET_CENTER_Z {:.2}", cz));
                                }
                                if r.drag_stopped() { self.flush_dirty_cfg(true, now); }
if ui.button(Text::SetCurrentAsCenter.get(en)).clicked() {
                                    send_udp(DRIVER_PORT, "RECENTER_KINECT");
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                let yaw_lbl = if st.auto_yaw_fix {
                                    Text::AutoYawDriftFixON.get(en)
                                } else {
                                    Text::AutoYawDriftFixOFF.get(en)
                                };
                                if Self::choice(ui, st.auto_yaw_fix, yaw_lbl).clicked() {
                                    st.auto_yaw_fix = !st.auto_yaw_fix;
                                    { let mut g = lock_unpoisoned(&self.state); g.auto_yaw_fix = st.auto_yaw_fix; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, &format!("SET_AUTO_YAW_FIX {}", if st.auto_yaw_fix { 1 } else { 0 }));
                                }
                                if ui.button(Text::ResetYawFix.get(en)).clicked() {
                                    send_udp(DRIVER_PORT, "RESET_YAW_FIX");
                                }
                                let yaw_status = if st.kinect_tracking && st.imu_alive {
                                    format!("{:+.1}° · {}", st.yaw_fix_deg, if st.facing_back { Text::FacingAwayFromKinect.get(en) } else { Text::FacingKinect.get(en) })
                                } else {
                                    Text::NoYawCorrectionData.get(en).into()
                                };
                                ui.label(egui::RichText::new(yaw_status).size(14.0).color(egui::Color32::from_rgb(148, 163, 184)));
                            });

                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(format!("{}: {:+.2} {}", Text::FloorOffset.get(en), st.kinect_height, Text::M.get(en)));
                                if ui.button(Text::Text5Cm.get(en)).clicked() {
                                    st.kinect_height = (st.kinect_height + 0.05).clamp(KINECT_HEIGHT_MIN, KINECT_HEIGHT_MAX);
                                    { let mut g = lock_unpoisoned(&self.state); g.kinect_height = st.kinect_height; self.persist_ui_cfg(g); }
                                    self.ui_cfg_dirty = false;
                                    self.ui_cfg_dirty_at = None;
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_HEIGHT {:.2}", st.kinect_height));
                                }
                                if ui.button(Text::Reset0.get(en)).clicked() {
                                    st.kinect_height = 0.0;
                                    { let mut g = lock_unpoisoned(&self.state); g.kinect_height = 0.0; self.persist_ui_cfg(g); }
                                    self.ui_cfg_dirty = false;
                                    self.ui_cfg_dirty_at = None;
                                    send_udp(DRIVER_PORT, "SET_KINECT_HEIGHT 0.00");
                                }
                                if ui.button(Text::Text5Cm2.get(en)).clicked() {
                                    st.kinect_height = (st.kinect_height - 0.05).clamp(KINECT_HEIGHT_MIN, KINECT_HEIGHT_MAX);
                                    { let mut g = lock_unpoisoned(&self.state); g.kinect_height = st.kinect_height; self.persist_ui_cfg(g); }
                                    self.ui_cfg_dirty = false;
                                    self.ui_cfg_dirty_at = None;
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_HEIGHT {:.2}", st.kinect_height));
                                }
                            });

                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::SkeletonSmoothingKinect.get(en));
                                let mut sm = st.kinect_smooth;
                                let r = ui.add(egui::Slider::new(&mut sm, 0.0..=0.90).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                                if r.changed() {
                                    lock_unpoisoned(&self.state).kinect_smooth = sm;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(DRIVER_PORT, &format!("SET_SMOOTH {:.2}", sm));
                                }
                                if r.drag_stopped() { self.flush_dirty_cfg(true, now); }
                                ui.label(egui::RichText::new(Text::Text0FastestResponse70LeastJitter.get(en)).size(14.0).color(egui::Color32::from_rgb(148, 163, 184)));
                            });

                            ui.add_space(8.0);
                            let cam_names = [Text::OFF.get(en), Text::RGBColor.get(en), Text::Text3DDepth.get(en), Text::IRNight.get(en), Text::PictureInPicture.get(en)];
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::UseKinectOnThePhoneDisplay.get(en));
                                for (m, name) in cam_names.iter().enumerate() {
                                    if Self::choice(ui, st.cam_mode == m as i32, *name).clicked() {
                                        st.cam_mode = m as i32;
                                        { let mut g = lock_unpoisoned(&self.state); g.cam_mode = m as i32; self.persist_ui_cfg(g); }
                                        send_udp(DRIVER_PORT, &format!("SET_CAM_MODE {}", m));
                                        send_phone_cmd(&st.phone_ip, &format!("SET_CAM_MODE {}", m));
                                    }
                                }
                            });
                        });
                    }

                    Tab::Overlay => {
                        Self::card(ui, Text::RustVROverlayRoomRadarFloorGrid.get(en), |ui| {
                            let mode_txt = [Text::OFF.get(en), Text::AUTOOnProximity.get(en), Text::ALWAYSON.get(en)];
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::RoomRadarInVR.get(en));
                                for (m, name) in mode_txt.iter().enumerate() {
                                    if Self::choice(ui, st.radar_mode == m as i32, *name).clicked() {
                                        st.radar_mode = m as i32;
                                        { let mut g = lock_unpoisoned(&self.state); g.radar_mode = m as i32; self.persist_ui_cfg(g); }
                                        send_udp(OVERLAY_PORT, &format!("RADAR_MODE={}", m));
                                    }
                                }
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::FloorAndObstacleGridInVR.get(en));
                                for (m, name) in mode_txt.iter().enumerate() {
                                    if Self::choice(ui, st.floor_mode == m as i32, *name).clicked() {
                                        st.floor_mode = m as i32;
                                        { let mut g = lock_unpoisoned(&self.state); g.floor_mode = m as i32; self.persist_ui_cfg(g); }
                                        send_udp(OVERLAY_PORT, &format!("FLOOR_MODE={}", m));
                                    }
                                }
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::KinectCameraPassthroughInVR.get(en));
                                if Self::choice(ui, !st.cam_vr, Text::OFF.get(en)).clicked() {
                                    st.cam_vr = false;
                                    { let mut g = lock_unpoisoned(&self.state); g.cam_vr = false; self.persist_ui_cfg(g); }
                                    send_udp(OVERLAY_PORT, "CAM_VR=0");
                                }
                                if Self::choice(ui, st.cam_vr, Text::ON.get(en)).clicked() {
                                    st.cam_vr = true;
                                    { let mut g = lock_unpoisoned(&self.state); g.cam_vr = true; self.persist_ui_cfg(g); }
                                    send_udp(OVERLAY_PORT, "CAM_VR=1");
                                }
                            });
                            ui.add_space(10.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::ProximityAlertDistanceM.get(en));
                                let r = ui.add(radar_alert_slider(&mut st.alert_dist));
                                if r.changed() {
                                    lock_unpoisoned(&self.state).alert_dist = st.alert_dist;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(OVERLAY_PORT, &radar_alert_command(st.alert_dist));
                                }
                                if r.drag_stopped() { self.flush_dirty_cfg(true, now); }
                            });
                            Self::help(ui, Text::ShorterDistanceMeansALaterAlertFloor.get(en));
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
        let phone = lock_unpoisoned(&self.state).phone_ip.clone();
        for slot in 0..5 {
            if let Some(cmd) = self.optics_pending.take(slot, &phone, now, close_req) { send_phone_cmd(&phone, &cmd); }
        }
        self.flush_dirty_cfg(close_req, now);
        if let Some(r) = win_rect {
            let sig = format!("{:.0},{:.0},{:.0},{:.0},{}", r.min.x, r.min.y, r.width(), r.height(), if win_max { 1 } else { 0 });
            if (sig != self.last_win_sig && self.last_win_save.elapsed() >= Duration::from_millis(400)
                && self.config_retry_ready(ConfigKind::Window,now)) || close_req {
                self.last_win_save = Instant::now();
                let json = format!(
                    "{{\"x\":{:.0},\"y\":{:.0},\"w\":{:.0},\"h\":{:.0},\"max\":{}}}\n",
                    r.min.x, r.min.y, r.width(), r.height(), if win_max { "true" } else { "false" }
                );
                if self.config_writer.as_ref().and_then(|w|w.submit(ConfigKind::Window,json)).is_some() {
                    self.last_win_sig=sig;
                } else {
                    lock_unpoisoned(&self.state).win_cfg_save_failed=true;
                    self.record_config_retry(ConfigKind::Window,false,now);
                }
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
        let w = json_num(&txt, "w").and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1024.0).clamp(860.0, 8192.0);
        let h = json_num(&txt, "h").and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(800.0).clamp(580.0, 8192.0);
        vp = vp.with_inner_size([w, h]);
        if let (Some(x), Some(y)) = (
            json_num(&txt, "x").and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()),
            json_num(&txt, "y").and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()),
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
    fn dolby_p81_cbr_is_required_without_mutating_other_codec_profiles() {
        assert!(!valid_profile_bitrate("hevc_dovi_p81", 0));
        for bitrate in [5, 50, 150] { assert!(valid_profile_bitrate("hevc_dovi_p81", bitrate)); }
        assert!(!valid_profile_bitrate("hevc_dovi_p81", 4));
        assert!(!valid_profile_bitrate("hevc_dovi_p81", 151));
        for mode in ["h264", "hevc", "hevc10", "hevc_hdr10", "hevc_hlg", "hevc_hdr10plus"] { assert!(valid_profile_bitrate(mode, 0)); }
    }

    #[test]
    fn dolby_p81_diagnostics_distinguish_unknown_unsupported_and_fractional_rate() {
        assert_eq!(dolby_check_label(Some(false), false), "нет");
        assert_eq!(dolby_check_label(None, false), "неизвестно");
        assert_eq!(dolby_check_label(Some(true), true), "yes");
        assert_eq!(format_dolby_check_rate(Some(59940), false), "59,94");
        assert_eq!(format_dolby_check_rate(Some(120000), true), "120");
        assert_eq!(format_dolby_check_rate(None, false), "—");
    }

    #[test]
    fn hdr10plus_rate_and_dolby_help_remain_honest_in_both_languages() {
        for en in [false, true] {
            let rate = Text::Hdr10PlusRateLimit.get(en);
            assert!(rate.contains("120 FPS"));
            assert!(rate.contains("60 FPS"));
            assert!(rate.contains(if en { "fallback" } else { "резервный" }));
            assert!(Text::Hdr10PlusDecoderDetected.get(en).contains("SDR"));
            assert!(Text::DolbyP81Unavailable.get(en).contains(if en { "unavailable" } else { "недоступен" }));
            assert!(Text::DolbyP81Experimental.get(en).contains(if en { "not yet verified" } else { "не подтверждён" }));
        }
        assert_eq!(format_decoder_capability(phone_hdr::DecoderCapability { supported: Some(false), advertised_max_millifps: None }, false), "нет");
    }

    #[test]
    fn reapplying_phone_settings_preserves_negotiated_codec_for_every_video_mode() {
        let mut st = AppState::default();
        let mut baseline = None;
        for mode in ["h264", "hevc", "hevc10", "hevc_hdr10", "hevc_hlg", "hevc_hdr10plus", "hevc_dovi_p81"] {
            st.video_codec = mode.into();
            let commands = saved_phone_commands(&st);
            assert!(!commands.iter().any(|cmd| cmd.starts_with("CODEC ")), "{mode}");
            assert!(commands.iter().any(|cmd| cmd.starts_with("SCALE ")));
            assert!(!commands.iter().any(|cmd| cmd.starts_with("AUDIO_") || cmd.starts_with("MIC_")));
            assert!(commands.iter().any(|cmd| cmd.starts_with("LANG ")));
            if let Some(expected) = &baseline { assert_eq!(expected, &commands); }
            baseline = Some(commands);
        }
    }

    #[test]
    fn version_label_accepts_only_short_safe_optional_release_id() {
        let base = format!("v{}", update_check::APP_VERSION);
        assert_eq!(ui_build_version(None), base);
        assert_eq!(ui_build_version(Some("test-abc123")), format!("{base} · test-abc123"));
        for invalid in ["", "too-long-build-identifier", "bad path", "a/b", "1\n2", "тест"] {
            assert_eq!(ui_build_version(Some(invalid)), base);
        }
    }

    #[test]
    fn decoder_diagnostics_do_not_invent_rates_or_support() {
        let yes = phone_hdr::DecoderCapability { supported: Some(true), advertised_max_millifps: Some(59940) };
        assert_eq!(format_decoder_capability(yes, true), "yes (up to 59.94 FPS)");
        let no = phone_hdr::DecoderCapability { supported: Some(false), advertised_max_millifps: Some(120000) };
        assert_eq!(format_decoder_capability(no, true), "no");
        assert_eq!(format_decoder_capability(phone_hdr::DecoderCapability::default(), true), "—");
    }

    #[test]
    fn physical_display_diagnostic_shows_reported_orientation_and_recommended_square_only() {
        let portrait = phone_hdr::Capabilities::parse("STAT:DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=1920").unwrap();
        assert_eq!(format_phone_render_ceiling(Some(&portrait)), ("1080×1920".into(), "960×960".into()));
        let landscape = phone_hdr::Capabilities::parse("STAT:DISPLAY_WIDTH=2400;DISPLAY_HEIGHT=1080").unwrap();
        assert_eq!(format_phone_render_ceiling(Some(&landscape)), ("2400×1080".into(), "1080×1080".into()));
        let legacy = phone_hdr::Capabilities::parse("STAT:DISPLAY_HZ=60").unwrap();
        assert_eq!(format_phone_render_ceiling(Some(&legacy)), ("—".into(), "—".into()));
        assert_eq!(format_phone_render_ceiling(None), ("—".into(), "—".into()));
    }

    #[test]
    fn display_refresh_shows_actual_and_maximum_without_guessing() {
        let caps = phone_hdr::Capabilities::parse("STAT:DISPLAY_HZ=59.94;DISPLAY_MAX_HZ=120;POWER_SAVE=1").unwrap();
        assert_eq!(format_phone_refresh(Some(&caps), true), "59.94 / 120 Hz");
        assert_eq!(format_phone_refresh(Some(&caps), false), "59,94 / 120 Гц");
        let old = phone_hdr::Capabilities::parse("STAT:DISPLAY_HZ=75.5").unwrap();
        assert_eq!(format_phone_refresh(Some(&old), true), "75.5 / — Hz");
        assert_eq!(format_phone_refresh(None, true), "— / — Hz");
        assert_eq!(format_phone_refresh_status(None,Some(&caps),true), "— / 120 Hz (last verified)");
        assert_eq!(format_phone_refresh_status(Some(&caps),None,true), "59.94 / 120 Hz");
    }

    #[test]
    fn stream_fps_cap_accepts_any_numeric_rate_without_presets() {
        for (raw, expected) in [
            ("60", 60.0), ("90", 90.0), ("120", 120.0), ("75.5", 75.5),
            ("59.94", 59.94), ("89.999", 89.999), ("1", 1.0),
            ("1e2", 100.0), ("240", 240.0), ("75.5678", 75.568),
        ] {
            let json = format!(r#"{{"fps" : {raw}, "codec":"hevc"}}"#);
            assert_eq!(saved_fps_cap(&json), Some(expected), "{raw}");
        }
        for raw in ["0", "-75", "0.999", "240.01", "NaN", "inf", "1e309", "75.5junk", r#""75.5""#] {
            let json = format!(r#"{{"fps": {raw}}}"#);
            assert!(saved_fps_cap(&json).is_none(), "{raw}");
        }
        assert_eq!(saved_fps_cap("{}"), None);
        assert_eq!(parse_fps_cap_input(" 59,94 "), Some(59.94));
        assert_eq!(parse_fps_cap_input("75.5"), Some(75.5));
        assert_eq!(parse_fps_cap_input("75,5.1"), None);
    }

    #[test]
    fn arbitrary_stream_fps_cap_roundtrips_with_codec_and_bitrate() {
        let path = std::env::temp_dir().join(format!("vrfusion-fps-cap-test-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        let root = path.to_str().unwrap();
        save_stream_cfg(root, "hevc", 50, 75.5).unwrap();
        let mut st = AppState::default();
        load_stream_cfg(root, &mut st);
        let cfg_path = path.join("vrfusion_stream_cfg.json");
        let text = std::fs::read_to_string(&cfg_path).unwrap();
        std::fs::remove_file(cfg_path).unwrap();
        std::fs::remove_dir(path).unwrap();
        assert_eq!(st.stream_fps, 75.5);
        assert_eq!(st.video_codec, "hevc");
        assert_eq!(st.bitrate_mbps, 50);
        assert!(text.contains(r#""fps":75.5"#), "{text}");
    }

    #[test]
    fn main10_and_hdr_profiles_roundtrip() {
        let path = std::env::temp_dir().join(format!("vrfusion-hdr-test-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        let root = path.to_str().unwrap();
        for mode in ["h264", "hevc", "hevc10", "hevc_hdr10", "hevc_hlg", "hevc_hdr10plus", "hevc_dovi_p81"] {
            save_stream_cfg(root, mode, 50, 120.0).unwrap();
            let mut st = AppState::default();
            load_stream_cfg(root, &mut st);
            assert_eq!(st.video_codec, mode);
            assert_eq!(st.bitrate_mbps, 50);
            assert_eq!(st.stream_fps, 120.0);
        }
        std::fs::remove_file(path.join("vrfusion_stream_cfg.json")).unwrap();
        std::fs::remove_dir(path).unwrap();
    }

    #[test]
    fn phone_hdr_query_targets_selected_phone_not_old_driver_ip() {
        let mut st = AppState::default();
        st.phone_ip = "192.0.2.99".into();
        st.adb_target = "192.0.2.10".into();
        assert_eq!(selected_phone_key(&st, false), Some(phone_hdr::PhoneKey::Wifi {
            target: "192.0.2.10".into(), ip: "192.0.2.10".parse().unwrap(), connected_serial: None
        }));
        st.serial = "adb-new._adb-tls-connect._tcp".into();
        assert!(matches!(selected_phone_key(&st, false), Some(phone_hdr::PhoneKey::Wifi { connected_serial: Some(_), .. })));
        st.adb_target = "USB1".into();
        assert_eq!(selected_phone_key(&st, false), None);
        st.serial = "USB1".into();
        assert_eq!(selected_phone_key(&st, false), Some(phone_hdr::PhoneKey::Usb { serial: "USB1".into() }));
        assert_eq!(selected_phone_key(&st, true), None);
        st.adb_target.clear();
        assert_eq!(selected_phone_key(&st, false), None);
    }

    #[test]
    fn stored_notice_uses_current_language() {
        let notice = Notice::Message(Text::Ready);
        assert_eq!(notice.render(false), "Готово");
        assert_eq!(notice.render(true), "Ready");
        let mapped = Notice::Mapping { label: Text::Axis, from: 2, to: 5 };
        assert_eq!(mapped.render(false), "Ось #2 → VR #5");
        assert_eq!(mapped.render(true), "Axis #2 → VR #5");
    }

    #[test]
    fn exact_adb_selection_rejects_flags_and_invalid_endpoints() {
        let wifi = exact_adb_target("192.0.2.10:5555").unwrap();
        assert_eq!(wifi.0, "192.0.2.10:5555");
        assert_eq!(wifi.1, Some("192.0.2.10".parse().unwrap()));
        assert_eq!(exact_adb_target("192.0.2.10").unwrap().0, "192.0.2.10");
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
            control_ip: Some("192.0.2.10".parse().unwrap()),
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
        assert!(st.serial.is_empty() && st.batt.is_none() && !st.phone_connected);
        assert_eq!(apply_adb_snapshot(&mut st, connected, true), AdbStatus::Disabled);
    }

    #[test]
    fn lan_selection_ignores_stale_adb_and_driver_ip_and_never_uses_localhost() {
        let mut st=AppState::default();
        st.adb_target="192.168.4.5".into();
        st.lan_selection=true;
        st.serial="StaleUsb".into();
        let other=AdbStatus::Connected {
            endpoint:"192.168.4.9:5555".into(), ip:Some("192.168.4.9".parse().unwrap()),
            control_ip:Some("192.168.4.9".parse().unwrap()), battery:Some(90), charging:false,
        };
        assert_eq!(apply_adb_snapshot(&mut st,other.clone(),false),AdbStatus::Disabled);
        assert!(st.serial.is_empty());
        assert_eq!(st.phone_ip,"192.168.4.5");
        assert_eq!(start_destination(&st),Some((None,Some("192.168.4.5".into()))));
        assert!(matches!(selected_phone_key(&st,false),Some(phone_hdr::PhoneKey::Wifi { connected_serial:None,.. })));
        st.driver_binding=Some((Instant::now(),Some("192.168.4.9".parse().unwrap())));
        apply_adb_snapshot(&mut st,other,false);
        assert!(st.phone_ip.is_empty());
        assert_eq!(st.adb_target,"192.168.4.5");
        assert_eq!(phone_control_address("127.0.0.1"),None);
        assert_eq!(phone_control_address(""),None);
        assert_eq!(phone_control_address("192.168.4.5"),Some("192.168.4.5:9552".parse().unwrap()));
        assert_eq!(selected_phone_key(&st,true),None);
    }

    #[test]
    fn manual_wifi_and_exact_usb_idle_caps_use_only_selected_private_ipv4() {
        let mut st=AppState::default();
        st.adb_target="192.168.4.5".into(); st.lan_selection=false;
        let ip="192.168.4.5".parse::<Ipv4Addr>().unwrap();
        let verified=AdbStatus::Connected {endpoint:"192.168.4.5:39311".into(),ip:Some(IpAddr::V4(ip)),control_ip:Some(IpAddr::V4(ip)),battery:None,charging:false};
        let status=apply_adb_snapshot(&mut st,verified.clone(),false);
        let key=capability_phone_key(&st,&status,false).unwrap();
        assert_eq!(key.idle_caps_ip(),Some(ip));
        assert!(matches!(key,phone_hdr::PhoneKey::Wifi {connected_serial:Some(ref serial), ..} if serial=="192.168.4.5:39311"));
        let offline=apply_adb_snapshot(&mut st,AdbStatus::Offline,false);
        let offline_key=capability_phone_key(&st,&offline,false).unwrap();
        assert_eq!(offline_key.idle_caps_ip(),Some(ip)); assert_ne!(offline_key,key);
        st.adb_target="192.168.4.5:39311".into();
        let status=apply_adb_snapshot(&mut st,verified,false);
        assert_eq!(capability_phone_key(&st,&status,false).unwrap().idle_caps_ip(),Some(ip));
        st.adb_target="8.8.8.8".into(); st.serial.clear();
        assert_eq!(capability_phone_key(&st,&AdbStatus::Offline,false).unwrap().idle_caps_ip(),None);
        st.adb_target="127.0.0.1".into();
        assert!(capability_phone_key(&st,&AdbStatus::Offline,false).and_then(|k|k.idle_caps_ip()).is_none());
        st.adb_target="ExactUSB".into();
        let usb=AdbStatus::Connected {endpoint:"ExactUSB".into(),ip:None,control_ip:Some(IpAddr::V4(ip)),battery:None,charging:false};
        let status=apply_adb_snapshot(&mut st,usb,false);
        assert_eq!(capability_phone_key(&st,&status,false),Some(phone_hdr::PhoneKey::UsbLan {serial:"ExactUSB".into(),ip}));
        // Never reuse another USB or driver IP as discovery address.
        let other=AdbStatus::Connected {endpoint:"OtherUSB".into(),ip:None,control_ip:Some(IpAddr::V4(ip)),battery:None,charging:false};
        assert_eq!(capability_phone_key(&st,&other,false),Some(phone_hdr::PhoneKey::Usb {serial:"ExactUSB".into()}));
        assert!(capability_phone_key(&st,&status,true).is_none());
    }

    #[test]
    fn driver_binding_is_strict_and_usb_control_requires_exact_transport() {
        assert_eq!(parse_driver_binding("IMU_SESSION:BOUND=1;IP=192.168.4.5;LEFT_MS=500"),
            Some(Some("192.168.4.5".parse().unwrap())));
        assert_eq!(parse_driver_binding("IMU_SESSION:BOUND=0;IP="),Some(None));
        for malformed in ["STAT:PHONE_IP=192.168.4.5","IMU_SESSION:BOUND=1;IP=127.0.0.1",
            "IMU_SESSION:BOUND=1;IP=192.168.4.5;BOUND=0","IMU_SESSION:BOUND=1;IP=192.168.4.5;IP=192.168.4.6"] {
            assert_eq!(parse_driver_binding(malformed),None);
        }
        let mut st=AppState::default();
        st.adb_target="ExactUSB".into();
        let connected=AdbStatus::Connected {
            endpoint:"ExactUSB".into(),ip:None,control_ip:Some("192.168.4.5".parse().unwrap()),
            battery:None,charging:false,
        };
        apply_adb_snapshot(&mut st,connected.clone(),false);
        assert_eq!(st.phone_ip,"192.168.4.5");
        st.adb_target="OtherUSB".into();
        apply_adb_snapshot(&mut st,connected,false);
        assert!(st.phone_ip.is_empty() && st.serial.is_empty());
    }

    #[test]
    fn direct_wifi_uses_saved_ip_without_a_stale_serial() {
        let mut st = AppState::default();
        st.adb_target = "192.0.2.10".into();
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
    fn bare_wifi_ip_is_resolved_fresh_but_an_explicit_endpoint_is_pinned() {
        let mut st = AppState::default();
        st.adb_target = "192.0.2.10".into();
        for cached in ["adb-old._adb-tls-connect._tcp", "192.0.2.10:38587"] {
            st.serial = cached.into();
            assert_eq!(start_destination(&st), Some((None, Some("192.0.2.10".into()))));
        }
        st.adb_target = "192.0.2.10:38587".into();
        for cached in ["", "192.0.2.10:39501", "192.0.2.10:38587"] {
            st.serial = cached.into();
            assert_eq!(
                start_destination(&st),
                Some((Some("192.0.2.10:38587".into()), Some("192.0.2.10".into())))
            );
        }
    }

    #[test]
    fn radar_alert_distance_accepts_centimeters_below_thirty() {
        assert_eq!(AppState::default().alert_dist, 0.85);
        for (stored, expected, command) in [
            ("0.10", 0.10, "ALERT_DIST=0.10"),
            ("0.17", 0.17, "ALERT_DIST=0.17"),
            ("-1", 0.10, "ALERT_DIST=0.10"),
            ("3", 2.00, "ALERT_DIST=2.00"),
        ] {
            let config = format!(r#"{{"alert_dist": {stored}}}"#);
            assert_eq!(saved_radar_alert_distance(&config), Some(expected));
            assert_eq!(radar_alert_command(expected), command);
        }
        assert_eq!(saved_radar_alert_distance("{}"), None);
        assert_eq!(saved_radar_alert_distance(r#"{"alert_dist": NaN}"#), None);
        assert_eq!(saved_radar_alert_distance(r#"{"alert_dist": 1e309}"#), None);
        assert_eq!(saved_radar_alert_distance(r#"{"alert_dist": 0.17junk}"#), None);
        let huge = format!(r#"{{"alert_dist": {}}}"#, "9".repeat(60));
        assert_eq!(saved_radar_alert_distance(&huge), None);
    }

    #[test]
    fn actual_radar_slider_reaches_its_new_minimum() {
        let ctx = egui::Context::default();
        let mut distance = AppState::default().alert_dist;
        let mut frame = |events| {
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 100.0))),
                events,
                ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    rect = ui.add(radar_alert_slider(&mut distance)).rect;
                });
            });
            rect
        };
        let pos = frame(Vec::new()).left_center() + egui::vec2(2.0, 0.0);
        let click = |pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos), click(true)]);
        frame(vec![click(false)]);
        assert_eq!(distance, 0.10);
    }

    #[test]
    fn kinect_tilt_command_clamps_and_uses_driver_protocol() {
        assert_eq!(kinect_tilt_command(0), "SET_KINECT_TILT 0");
        assert_eq!(kinect_tilt_command(15), "SET_KINECT_TILT 15");
        assert_eq!(kinect_tilt_command(-15), "SET_KINECT_TILT -15");
        assert_eq!(kinect_tilt_command(99), "SET_KINECT_TILT 27");
        assert_eq!(kinect_tilt_command(-99), "SET_KINECT_TILT -27");
    }

    #[test]
    fn controller_presets_share_unswapped_back_and_start_mapping() {
        let mut reset_state = AppState {
            pad_map: [0; 16],
            left_stick_src: 0,
            right_stick_src: 0,
            stick_axis_map: [5; 4],
            stick_axis_inv: [-1; 4],
            ..AppState::default()
        };
        apply_default_controller_layout(&mut reset_state);
        assert_eq!(DEFAULT_PAD_MAP, AppState::default().pad_map);
        assert_eq!(DEFAULT_PAD_MAP, reset_state.pad_map);
        assert_eq!(DEFAULT_PAD_MAP[6], 10);
        assert_eq!(DEFAULT_PAD_MAP[7], 5);
        assert_eq!(VRCHAT_DPAD_PAD_MAP[6], 10);
        assert_eq!(VRCHAT_DPAD_PAD_MAP[7], 5);
        assert_eq!(reset_state.left_stick_src, 1);
        assert_eq!(reset_state.right_stick_src, 2);
        assert_eq!(reset_state.stick_axis_map, [0, 1, 2, 3]);
        assert_eq!(reset_state.stick_axis_inv, [1, 1, 1, 1]);
    }

    #[test]
    fn run_process_with_timeout_drains_large_stdout_without_deadlock() {
        let line = "X".repeat(800);
        let cmd = format!("for /L %i in (1,1,200) do @echo {line}");
        let out = run_process_with_timeout(
            Path::new("cmd.exe"),
            &["/C", &cmd],
            Duration::from_secs(15),
            true,
        ).expect("large stdout should not deadlock");
        assert!(out.status.success());
        assert!(out.stdout.len() > 128 * 1024, "got {} bytes", out.stdout.len());
    }

    // The test executable itself provides bounded subprocess fixtures; no ADB,
    // shell script, device, or persistent external process is used.
    #[test]
    #[ignore = "subprocess fixture: invoked explicitly by timeout regression"]
    fn inherited_pipe_holder_fixture() {
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            let mut out = std::io::stdout().lock();
            if out.write_all(b"fixture pipe heartbeat\n").is_err() || out.flush().is_err() { break; }
            drop(out);
            thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    #[ignore = "subprocess fixture: invoked explicitly by timeout regression"]
    fn spawn_inherited_pipe_fixture() {
        let _owned_fixture = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "tests::inherited_pipe_holder_fixture", "--nocapture"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null()).stdout(Stdio::inherit()).stderr(Stdio::inherit())
            .spawn().unwrap();
        println!("fixture-parent-exit");
        // Parent intentionally exits while the finite fixture still owns the
        // inherited stdout handle. Closing the reader stops its heartbeat.
    }

    #[test]
    fn run_process_with_timeout_does_not_wait_for_inherited_pipe_eof() {
        let started = Instant::now();
        let exe = std::env::current_exe().unwrap();
        let out = run_process_with_timeout(&exe,
            &["--ignored", "--exact", "tests::spawn_inherited_pipe_fixture", "--nocapture"],
            Duration::from_secs(3), true).unwrap();
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("fixture-parent-exit"));
        assert!(started.elapsed() < Duration::from_secs(4), "waited for descendant's EOF");
    }

    #[test]
    fn run_process_with_timeout_kills_slow_process() {
        let started = Instant::now();
        let err = run_process_with_timeout(
            &std::env::current_exe().unwrap(),
            &["--ignored", "--exact", "tests::inherited_pipe_holder_fixture", "--nocapture"],
            Duration::from_millis(200), true,
        ).expect_err("slow process should time out");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn config_loading_rejects_nonfinite_negative_bitrate_and_clamps_ranges() {
        let dir = std::env::temp_dir().join(format!("vrfusion-cfg-edge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.to_str().unwrap();

        let bad_stream = r#"{"codec":"hevc","bitrate_mbps":-5,"fps":1e309}"#;
        write_file_atomic(&format!(r"{root}\vrfusion_stream_cfg.json"), bad_stream).unwrap();
        let mut st = AppState::default();
        load_stream_cfg(root, &mut st);
        assert_eq!(st.video_codec, "hevc");
        assert_eq!(st.bitrate_mbps, 20, "negative bitrate must not be parsed as positive");
        assert_eq!(st.stream_fps, STREAM_FPS_DEFAULT);

        let bad_ui = r#"{
            "ipd_mm": 1e309,
            "neck_offset_cm": -5,
            "ctrl_orient_mode": 9,
            "stick_deadzone": NaN,
            "stick_sens": 9.0,
            "haptic_strength": -2.0,
            "kinect_smooth": 1e309,
            "kinect_center_z": 99.0,
            "kinect_height": -5.0,
            "cam_mode": 99,
            "ipd_shift": 500,
            "lens_scale": inf,
            "offset_y": -999,
            "divider_px": 999,
            "hud_scale": -1.0,
            "radar_mode": 7,
            "floor_mode": -3,
            "alert_dist": 1e309,
            "xinput_slot": 12,
            "left_stick_src": 9,
            "right_stick_src": -2,
            "stick_axis_map": [-9, 2, 12, 0],
            "stick_axis_inv": [-5, 0, 3, -1],
            "pad_map": [-1, 99, 3, 4, 5, 6, 10, 5, 11, 12, 0, 0, 0, 0, 1, 6]
        }"#;
        write_file_atomic(&format!(r"{root}\vrfusion_ui_cfg.json"), bad_ui).unwrap();
        let mut ui_st = AppState::default();
        load_ui_cfg(root, &mut ui_st);
        assert_eq!(ui_st.ipd_mm, 63.0);
        assert_eq!(ui_st.neck_offset_cm, 0.0);
        assert_eq!(ui_st.ctrl_orient_mode, 1);
        assert_eq!(ui_st.stick_deadzone, 0.08);
        assert_eq!(ui_st.stick_sens, 1.50);
        assert_eq!(ui_st.haptic_strength, 0.0);
        assert_eq!(ui_st.kinect_smooth, 0.35);
        assert_eq!(ui_st.kinect_center_z, 3.5);
        assert_eq!(ui_st.kinect_height, KINECT_HEIGHT_MIN);
        assert_eq!(ui_st.cam_mode, 4);
        assert_eq!(ui_st.ipd_shift, 100);
        assert_eq!(ui_st.lens_scale, 1.0);
        assert_eq!(ui_st.offset_y, -400);
        assert_eq!(ui_st.divider_px, 200);
        assert_eq!(ui_st.hud_scale, 0.50);
        assert_eq!(ui_st.radar_mode, 2);
        assert_eq!(ui_st.floor_mode, 0);
        assert_eq!(ui_st.alert_dist, 0.85);
        assert_eq!(ui_st.xinput_slot, 3);
        assert_eq!(ui_st.left_stick_src, 2);
        assert_eq!(ui_st.right_stick_src, 0);
        assert_eq!(ui_st.stick_axis_map, [-1, 2, 5, 0]);
        assert_eq!(ui_st.stick_axis_inv, [-1, 1, 1, -1]);
        assert_eq!(ui_st.pad_map[0], 0);
        assert_eq!(ui_st.pad_map[1], 12);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_replaces_existing_file_without_leaving_tmp() {
        let dir = std::env::temp_dir().join(format!("vrfusion-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cfg.json");
        let file_s = file.to_str().unwrap();
        write_file_atomic(file_s, "first").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "first");
        write_file_atomic(file_s, "second").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "second");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_leaves_other_staging_file_and_retries_failed_destination() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("vrfusion-atomic-locked-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("cfg.json");
        let other_writer = dir.join("cfg.json.tmp");
        std::fs::write(&other_writer, "not our staging file").unwrap();
        let path = file.to_str().unwrap();
        write_file_atomic(path, "old").unwrap();
        let blocked = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        assert!(write_file_atomic(path, "new").is_err());
        drop(blocked);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&other_writer).unwrap(), "not our staging file");
        write_file_atomic(path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

        // A failed immediate settings persistence is remembered, and it can
        // be retried through the same production writer without losing data.
        let ui_dest = dir.join("vrfusion_ui_cfg.json");
        std::fs::create_dir(&ui_dest).unwrap();
        let root = dir.to_str().unwrap();
        let st = AppState { ipd_mm: 67.0, ..AppState::default() };
        let mut writer=ConfigWriter::new(root.to_owned()).unwrap();
        writer.submit(ConfigKind::Ui,ui_json(&st)).unwrap(); writer.finish();
        assert!(!writer.completions()[0].unwrap().success);
        std::fs::remove_dir(&ui_dest).unwrap();
        let mut retry=ConfigWriter::new(root.to_owned()).unwrap();
        retry.submit(ConfigKind::Ui,ui_json(&st)).unwrap(); retry.finish();
        assert!(retry.completions()[0].unwrap().success);
        let mut reloaded = AppState::default();
        load_ui_cfg(root, &mut reloaded);
        assert_eq!(reloaded.ipd_mm, 67.0);
        let stream_dest = dir.join("vrfusion_stream_cfg.json");
        std::fs::create_dir(&stream_dest).unwrap();
        assert!(save_stream_cfg(root, "hevc", 50, 75.5).is_err());
        std::fs::remove_dir(&stream_dest).unwrap();
        save_stream_cfg(root, "hevc", 50, 75.5).unwrap();
        load_stream_cfg(root, &mut reloaded);
        assert_eq!(reloaded.stream_fps, 75.5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn optics_debounce_keeps_latest_and_never_switches_target() {
        let now = Instant::now();
        let mut p = OpticsPending::default();
        p.set(0, "192.0.2.1", "SCALE 1.0".into(), now);
        p.set(0, "192.0.2.1", "SCALE 1.2".into(), now + Duration::from_millis(20));
        assert!(p.take(0, "192.0.2.1", now + OPTICS_DEBOUNCE, false).is_none());
        assert_eq!(p.take(0, "192.0.2.1", now + OPTICS_DEBOUNCE + Duration::from_millis(20), false).as_deref(), Some("SCALE 1.2"));
        p.set(1, "192.0.2.1", "OFFSET_Y 12".into(), now);
        assert!(p.take(1, "192.0.2.2", now, true).is_none());
        assert!(p.take(1, "192.0.2.1", now, true).is_none());
        p.set(2, "192.0.2.1", "DIVIDER 4".into(), now);
        assert_eq!(p.take(2, "192.0.2.1", now, true).as_deref(), Some("DIVIDER 4"));
    }

    #[test]
    fn command_queue_preserves_fifo_and_coalesces_slider_updates() {
        let mut q = VecDeque::new();
        let addr: SocketAddr = "192.168.4.5:9552".parse().unwrap();
        let local = |msg: &str| OutboundCmd::LocalUdp { port: DRIVER_PORT, msg: msg.into() };
        for msg in ["SET_HAPTIC 0.10", "TEST_HAPTIC", "SET_HAPTIC 0.75", "SET_HAPTIC 1.00"] {
            assert!(enqueue_command(&mut q, local(msg)));
        }
        assert!(enqueue_command(&mut q, OutboundCmd::PhoneUdp { addr, payload: "SCALE 1.05\n".into() }));
        assert!(enqueue_command(&mut q, OutboundCmd::PhoneReliable { addr, payload: "SCALE 1.10\n".into() }));
        assert_eq!(q.len(), 4);
        assert_eq!(q[0], local("SET_HAPTIC 0.10"));
        assert_eq!(q[1], local("TEST_HAPTIC"));
        assert_eq!(q[2], local("SET_HAPTIC 1.00"));
        assert_eq!(q[3], OutboundCmd::PhoneReliable { addr, payload: "SCALE 1.10\n".into() });

        q.clear();
        for msg in ["SET_KINECT_HEIGHT 0.20", "KINECT_HEIGHT_ZERO", "SET_KINECT_HEIGHT 0.05"] {
            assert!(enqueue_command(&mut q, local(msg)));
        }
        assert_eq!(q, VecDeque::from([local("SET_KINECT_HEIGHT 0.05")]));

        // Overflow never removes a previously accepted side effect/release.
        q.clear();
        let release = local("FBT_FREEZE_RELEASE");
        assert!(enqueue_command(&mut q, release.clone()));
        for _ in 1..MAX_COMMAND_QUEUE { assert!(enqueue_command(&mut q, local("RESET_MAP"))); }
        assert!(!enqueue_command(&mut q, local("TEST_HAPTIC")));
        assert_eq!(q.len(), MAX_COMMAND_QUEUE);
        assert_eq!(q.front(), Some(&release));
    }

    #[test]
    fn local_queue_delivers_while_phone_worker_is_blocked() {
        let local = Arc::new(CommandQueue::new());
        let phone = Arc::new(CommandQueue::new());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let phone_worker = Arc::clone(&phone);
        let phone_thread = thread::spawn(move || {
            let cmd = phone_worker.pop_wait();
            entered_tx.send(cmd).unwrap();
            let _ = release_rx.recv_timeout(Duration::from_secs(3));
        });
        let requested_phone = OutboundCmd::PhoneReliable {
            addr: "192.0.2.1:9552".parse().unwrap(), payload: "RECENTER\n".into(),
        };
        assert!(enqueue_routed(requested_phone.clone(), || local.as_ref(), || phone.as_ref()).is_ok());
        assert_eq!(entered_rx.recv_timeout(Duration::from_secs(2)).unwrap(), requested_phone);

        let (local_tx, local_rx) = std::sync::mpsc::channel();
        let local_worker = Arc::clone(&local);
        let local_thread = thread::spawn(move || local_tx.send(local_worker.pop_wait()).unwrap());
        let requested_local = OutboundCmd::LocalUdp { port: DRIVER_PORT, msg: "SET_IPD 0.06".into() };
        assert!(enqueue_routed(requested_local.clone(), || local.as_ref(), || phone.as_ref()).is_ok());
        let received = local_rx.recv_timeout(Duration::from_secs(2));
        let _ = release_tx.send(());
        phone_thread.join().unwrap();
        assert_eq!(received.unwrap(), requested_local);
        local_thread.join().unwrap();
    }

    #[test]
    fn vrchat_card_distinguishes_kinect_held_from_measured_without_openvr() {
        let now = Instant::now();
        let st = AppState {
            driver_sample: Some(DriverSample::parse(
                "FBT_LEGS=MH-M;FLOOR_DIST=0.81;FLOOR_AGE=20;FLOOR_SIDE_DEG=-4.25", now)),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        for en in [false, true] {
            let frame = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    VRFusionApp::vrchat_card(ui, en, None, &st, now);
                });
            });
            for label in [
                Text::KinectAtLastPoll.get(en),
                Text::Measured.get(en),
                Text::Held.get(en),
                Text::Unavailable.get(en),
            ] {
                assert!(frame.shapes.iter().any(|entry| matches!(&entry.shape,
                    egui::Shape::Text(text) if text.galley.text() == label)), "{label}");
            }
            let side = Text::MeasuredFloorSideTiltInCamera.get(en);
            assert!(frame.shapes.iter().any(|entry| matches!(&entry.shape,
                egui::Shape::Text(text) if text.galley.text().starts_with(side))), "{side}");
        }
    }

    fn offline_test_app(dummy_root: &Path) -> VRFusionApp {
        VRFusionApp {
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
            lan_scan: None,
            lan_phones: Vec::new(),
            lan_scanned: false,
            lan_error: None,
            lan_verify_until: None,
            lan_idle_key: None,
            lan_next_probe_at: None,
            video_details_open: false,
            audio_preferences: audio_ui::Preferences::default(),
            mic_runtime_key: None,
            audio_endpoints: Vec::new(),
            audio_scan: None,
            audio_scanned: false,
            audio_scan_error: None,
            pending_audio: None,
            session_audio: None,
            starting: None,
            stopping: None,
            session_outcome: None,
            retry_stop_after_start: false,
            manual_wifi_start: false,
            vrchat_probe: None,
            phone_hdr_probe: phone_hdr::Probe::default(),
            dovi_helper_probe: phone_hdr::DoviHelperProbe::default(),
            update_probe: update_check::UpdateProbe::disabled(),
            fbt_draft: None,
            desktop_freeze_confirm: false,
            fbt_last_profile: None,
            fbt_xyz_draft: None,
            fbt_xyz_last: None,
            fbt_avatar_code: "VRFAV1:0,550,0,800,-100,30,100,30,-100,350,100,350,-300,820,300,820".into(),
            exe_path_label: String::new(),
            hdr10plus_helper_present: false,
            audio_helper_present: false,
            last_helper_check: Instant::now(),
            optics_pending: OpticsPending::default(),
            config_writer: None,
            config_retry: Default::default(),
            pending_start_save: None,
            start_profile_unconfirmed: false,
            stream_notice_ticket: None,
            ui_cfg_dirty: false,
            ui_cfg_dirty_at: None,
            stream_cfg_dirty: false,
            stream_cfg_dirty_at: None,
            tilt_synced: false,
            tilt_dragging: false,
            tilt_hold_until: None,
            vrchat_retry_at: None,
            was_focused: false,
        }
    }

    #[test]
    fn failed_start_save_remains_visible_after_successful_background_retry() {
        let root=std::env::temp_dir().join(format!("vrfusion-start-save-test-{}",std::process::id()));
        assert!(!root.exists()); std::fs::create_dir(&root).unwrap();
        let stream_path=root.join("vrfusion_stream_cfg.json");
        std::fs::create_dir(&stream_path).unwrap(); // atomic rename must fail on this directory
        let mut app=offline_test_app(&root);
        app.preview=false;
        {
            let mut st=lock_unpoisoned(&app.state);
            st.video_codec="h264".into(); st.bitrate_mbps=25; st.stream_fps=60.0;
        }
        app.config_writer=Some(ConfigWriter::new(app.root_dir.clone()).unwrap());
        let intent=||PendingStartSave{serial:None,ip:None,audio:audio_ui::Selection::default(),manual_wifi_start:false};
        app.queue_start_save("h264",25,60.0,intent());
        assert!(app.pending_start_save.is_some());
        app.config_writer.as_mut().unwrap().finish(); // wait only in test; no launcher
        app.poll_config_results(false);
        assert!(app.pending_start_save.is_none() && app.starting.is_none());
        assert!(app.start_profile_unconfirmed && lock_unpoisoned(&app.state).stream_cfg_save_failed);
        std::fs::remove_dir(&stream_path).unwrap();
        app.config_writer=Some(ConfigWriter::new(app.root_dir.clone()).unwrap());
        // Deterministic automatic retry window: fail timestamp recorded by the
        // actual completion path; no forced retry or sleeps needed.
        let now=Instant::now();
        app.record_config_retry(ConfigKind::Stream,true,now);
        app.record_config_retry(ConfigKind::Stream,false,now);
        app.flush_dirty_cfg(false,now+Duration::from_millis(399));
        assert!(!app.config_writer.as_ref().unwrap().is_pending(ConfigKind::Stream));
        assert!(!stream_path.exists());
        app.flush_dirty_cfg(false,now+Duration::from_millis(400));
        app.config_writer.as_mut().unwrap().finish();
        app.poll_config_results(false);
        assert!(!lock_unpoisoned(&app.state).stream_cfg_save_failed);
        assert!(stream_path.is_file());
        let mut saved=AppState::default(); load_stream_cfg(&app.root_dir,&mut saved);
        assert_eq!((saved.video_codec.as_str(),saved.bitrate_mbps,saved.stream_fps),("h264",25,60.0));
        assert!(app.starting.is_none() && app.pending_start_save.is_none());
        for en in [false,true] {
            assert_eq!(app.session_status(en),(Text::StartProfileUnconfirmed.get(en),VRFusionApp::ALERT));
        }
        // Explicit new Start clears the old outcome; explicit Stop cancels it safely.
        app.config_writer=Some(ConfigWriter::new(app.root_dir.clone()).unwrap());
        app.queue_start_save("h264",25,60.0,intent());
        assert!(!app.start_profile_unconfirmed && app.pending_start_save.is_some());
        app.clear_start_save(); app.config_writer.as_mut().unwrap().finish(); app.poll_config_results(false);
        assert!(app.starting.is_none() && app.pending_start_save.is_none() && !app.start_profile_unconfirmed);
        // Submission failure follows the same persistent path (writer already closed).
        app.queue_start_save("h264",25,60.0,intent());
        assert!(app.start_profile_unconfirmed && app.starting.is_none());
        app.preview=true; drop(app);
        std::fs::remove_file(stream_path).unwrap(); std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn update_handoff_blocks_only_idle_stop_and_preserves_emergency_stop() {
        // Idle and downloading intentionally share handoff=false: even with
        // unknown/stale telemetry a new external session must be stoppable.
        for active in [false,true] {
            for (downloading,handoff) in [(false,false),(true,false),(true,true)] {
                let expected=!handoff||active;
                assert_eq!(stop_stream_enabled(false,false,false,handoff,active),expected,
                    "downloading={downloading}, handoff={handoff}, active={active}");
                assert!(!stop_stream_enabled(true,false,false,handoff,active));
                assert!(!stop_stream_enabled(false,true,false,handoff,active));
                assert!(!stop_stream_enabled(false,false,true,handoff,active));
            }
        }
    }

    #[test]
    fn update_tooltips_draw_when_disabled_without_clicks_in_both_languages() {
        fn contains_text(shape: &egui::Shape, text: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.text() == text,
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| contains_text(s,text)),
                _ => false,
            }
        }
        fn tool_tip_frame(output: &egui::FullOutput, text: &str) -> bool {
            output.shapes.iter().any(|entry| contains_text(&entry.shape,text))
        }
        // Real egui painter/input path, no OS window or background update probe.
        for en in [false,true] {
            let cases=[
                Text::UpdateStopVr,
                update_check_tip(true,true,true,true),
                update_check_tip(false,true,true,true),
                update_check_tip(false,false,false,true),
                Text::UpdateDownloading,
                Text::SteamVRStaysOpen,
            ];
            let expected=[Text::UpdateStopVr,Text::UpdateChecking,Text::UpdateCheckFailed,Text::UpdateCurrent,Text::UpdateDownloading,Text::SteamVRStaysOpen];
            for (actual,expected) in cases.into_iter().zip(expected) {
                let tip=actual.get(en);
                assert_eq!(tip,expected.get(en));
                for enabled in [false,true] {
                    let ctx=egui::Context::default();
                    ctx.style_mut(|style| {
                        style.interaction.tooltip_delay=0.0;
                        style.interaction.show_tooltips_only_when_still=false;
                    });
                    let rect=std::cell::Cell::new(egui::Rect::NOTHING);
                    let clicked=std::cell::Cell::new(false);
                    let render=|time: f64, events: Vec<egui::Event>| ctx.run(egui::RawInput {
                        screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(860.0,580.0))),
                        time:Some(time),events,..Default::default()
                    },|ctx| {
                        egui::CentralPanel::default().show(ctx,|ui| {
                            let response=ui.add_enabled(enabled,egui::Button::new("VRFusion fixture"));
                            rect.set(response.rect);
                            clicked.set(clicked.get() || update_tooltip(response,tip).clicked());
                        });
                    });
                    let initial=render(1.0,vec![egui::Event::PointerMoved(egui::pos2(800.0,500.0))]);
                    assert!(!tool_tip_frame(&initial,tip));
                    // Read the button's actual layout rectangle before moving the pointer.
                    let center=rect.get().center();
                    let _=render(2.0,vec![egui::Event::PointerMoved(center)]);
                    let hover=render(3.0,vec![]);
                    assert!(tool_tip_frame(&hover,tip),"tooltip missing: {tip}, enabled={enabled}");
                    let button_event=|pressed|egui::Event::PointerButton{pos:center,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
                    let _=render(4.0,vec![button_event(true)]);
                    let _=render(4.05,vec![button_event(false)]);
                    assert_eq!(clicked.get(),enabled,"disabled update button must never activate");
                }
            }
            assert_eq!(update_check_tip(false,false,true,true).get(en),Text::UpdateAvailableShort.get(en));
            assert_eq!(update_check_tip(false,false,false,false).get(en),Text::UpdateCheck.get(en));

            // Exercise the actual top-bar callsites as well, using the existing
            // side-effect-free app preview with synthetic active VR/failed check.
            for active in [false,true] {
                let root=std::env::temp_dir().join(format!("vrfusion-update-tip-{}-{}-{}",std::process::id(),en,active));
                assert!(!root.exists());
                let mut app=offline_test_app(&root);
                {
                    let mut state=lock_unpoisoned(&app.state);
                    state.lang_en=en;
                    state.overlay_ok=active;
                }
                let (label,tip)=if active {
                    app.update_probe=update_check::UpdateProbe::fixture_available(update_check::ReleaseInfo{
                        tag:"v2.2.1".into(),version:(2,2,1),url:"https://github.com/MishkaTeva/VRFusion/releases/tag/v2.2.1".into(),
                        pc_asset:Some(update_check::AssetInfo{name:"VRFusion_PC_Binaries_v2.2.1.zip".into(),
                            url:"https://github.com/MishkaTeva/VRFusion/releases/download/v2.2.1/VRFusion_PC_Binaries_v2.2.1.zip".into(),
                            sha256:"a".repeat(64),size:1234}),
                    });
                    (format!("{} v2.2.1",Text::UpdateAvailableShort.get(en)),Text::UpdateStopVr.get(en))
                } else {
                    app.update_probe.checked=true;
                    app.update_probe.check_failed=true;
                    (Text::UpdateCheck.get(en).to_owned(),Text::UpdateCheckFailed.get(en))
                };
                let ctx=egui::Context::default(); ctx.set_style(VRFusionApp::control_style());
                ctx.style_mut(|style| {style.interaction.tooltip_delay=0.0;style.interaction.show_tooltips_only_when_still=false;});
                let mut render=|time: f64,events: Vec<egui::Event>| ctx.run(egui::RawInput {
                    screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(860.0,580.0))),
                    time:Some(time),events,..Default::default()
                },|ctx| app.paint(ctx));
                let initial=render(1.0,vec![]);
                let center=initial.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text()==label => Some(t.visual_bounding_rect().center()), _=>None,
                }).expect("actual update button visible at minimum window size");
                let _=render(2.0,vec![egui::Event::PointerMoved(center)]);
                let hover=render(3.0,vec![]);
                assert!(tool_tip_frame(&hover,tip),"actual top bar tooltip missing: {tip}");
                assert!(!root.exists());
            }
        }
    }

    #[test]
    fn preview_renders_all_tabs_in_both_languages_without_writing_config() {
        let ctx=egui::Context::default(); ctx.set_style(VRFusionApp::control_style());
        let dummy_root=std::env::temp_dir().join(format!("vrfusion-preview-test-{}",std::process::id()));
        assert!(!dummy_root.exists());
        let mut app=offline_test_app(&dummy_root);
        app.update_probe=update_check::UpdateProbe::fixture_available(update_check::ReleaseInfo{
            tag:"v2.2.1".into(),version:(2,2,1),url:"https://github.com/MishkaTeva/VRFusion/releases/tag/v2.2.1".into(),
            pc_asset:Some(update_check::AssetInfo{name:"VRFusion_PC_Binaries_v2.2.1.zip".into(),
                url:"https://github.com/MishkaTeva/VRFusion/releases/download/v2.2.1/VRFusion_PC_Binaries_v2.2.1.zip".into(),
                sha256:"a".repeat(64),size:1234}),
        });
        for en in [false, true] {
            lock_unpoisoned(&app.state).lang_en = en;
            let labels = [
                Text::Phone.get(en), "SteamVR", Text::Overlay.get(en), Text::Battery.get(en),
            ];
            for size in [[860.0, 580.0], [1024.0, 800.0], [1024.0, 1280.0], [1920.0, 1080.0]] {
                let mut fixed_row = None;
                for tab in [Tab::Dashboard, Tab::Optics, Tab::Controller, Tab::Kinect, Tab::Overlay] {
                    app.tab = tab;
                    for scroll in [false, true] {
                        app.video_details_open=tab==Tab::Optics && scroll;
                        if !scroll { ctx.memory_mut(|m| m.data.clear()); }
                        // Render the live avatar-fit result branch in safe, side-effect-free preview.
                        lock_unpoisoned(&app.state).driver_sample=Some(DriverSample::parse(
                            "FBT_PROFILE=25,50,50,50,25,25,50,50;FBT_CAL=fit_limited;FBT_MODE=avatar;FBT_ERROR_PM=71;FBT_LIMITS=32;FBT_ERRORS_PM=1,2,3,4,5,71,7,8;FBT_OFFSETS_CM=0,0,0,1,-2,3,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0;FBT_XYZ_STATUS=saved;FBT_JOINTS=255;FBT_SEGMENTS=127;FBT_FRAMES=63;FBT_XYZ_APPLIED=2;FBT_POSE_AGE_MS=20;FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=298000",Instant::now()));
                        let output = ctx.run(egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]))),
                            events: if scroll { vec![
                                egui::Event::PointerMoved(egui::pos2(size[0] * 0.6, size[1] * 0.6)),
                                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point,
                                    delta: egui::vec2(0.0, -180.0), modifiers: egui::Modifiers::NONE },
                            ] } else { Vec::new() },
                            ..Default::default()
                        }, |ctx| app.paint(ctx));
                        // Card frame paint bounds must fit the horizontal viewport,
                        // even when an offscreen column would otherwise be clipped by egui.
                        for shape in &output.shapes {
                            if let egui::Shape::Rect(rect)=&shape.shape {
                                if (rect.fill==VRFusionApp::PANEL || rect.rounding.nw==12.0 || rect.rounding.nw==10.0) && rect.rect.left()>200.0 && rect.rect.width()>200.0 {
                                    if rect.rect.right()>size[0]+1.0 { for v in &output.shapes { if let egui::Shape::Text(t)=&v.shape { let r=t.visual_bounding_rect(); if r.right()>size[0] && r.top()<rect.rect.bottom() && r.bottom()>rect.rect.top() { eprintln!("overflow label {:?}: {:?}",t.galley.text(),r); } } } }
                                    assert!(rect.rect.right()<=size[0]+1.0,"tab {} card exceeds {size:?}: {:?}",tab as u8,rect.rect);
                                }
                            }
                        }
                        if !scroll && tab==Tab::Dashboard {
                            let mut positions=Vec::new();
                            for title in [Text::Devices.get(en),Text::NavOptics.get(en),Text::PhoneADB.get(en)] {
                                if let Some(pos)=output.shapes.iter().find_map(|s| match &s.shape {
                                    egui::Shape::Text(t) if t.galley.text()==title && t.pos.x>200.0 => Some(t.pos), _=>None}) {
                                    assert!(pos.x<size[0]-40.0,"card title {title} offscreen on {size:?}"); positions.push(pos);
                                }
                            }
                            if size[0]==1024.0 && size[1]==1280.0 {
                                assert_eq!(positions.len(),3,"portrait must render Devices, Phone/ADB and Video cards");
                                assert!((positions[0].x-positions[1].x).abs()<2.0,"portrait must stack cards");
                            }
                        }
                        if tab==Tab::Optics && size[0]==1920.0 {
                            let shown=|key: &str| output.shapes.iter().any(|entry| matches!(&entry.shape,
                                egui::Shape::Text(t) if t.galley.text().contains(key)));
                            if !scroll {
                                assert!(shown(Text::VideoBitrate.get(en)) && shown(Text::ConfiguredStreamRateFPS.get(en)), "compact bitrate/FPS missing");
                                assert!(shown(Text::VideoCodecHdrDetails.get(en)), "disclosure missing");
                                assert!(!shown(Text::HardwareDecoderDiagnostics.get(en)) && !shown(Text::DolbyP81Checks.get(en)), "verbose diagnostics leak into compact view");
                            } else {
                                assert!(shown(Text::HardwareDecoderDiagnostics.get(en)), "expanded decoder details missing");
                            }
                        }
                        if size==[860.0,580.0] {
                            let update_label=format!("{} v2.2.1",Text::UpdateAvailableShort.get(en));
                            let update=output.shapes.iter().find_map(|clipped|match &clipped.shape{
                                egui::Shape::Text(t) if t.galley.text()==update_label=>Some((t.visual_bounding_rect(),clipped.clip_rect)),_=>None,
                            }).expect("visible update button at minimum layout");
                            assert!(update.0.right()<=860.0&&update.0.left()>=0.0&&update.1.contains_rect(update.0),"update label clipped");
                        }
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
        assert!(lock_unpoisoned(&app.state).last_log.is_none());
    }
}
