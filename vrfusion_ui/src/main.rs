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
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

mod adb_auto;
mod adb_client;
mod adb_inventory;
mod adb_setup_ui;
mod h2_preview;
mod sdr_contrast_ui;
mod audio_ui;
mod stream_presets;
mod lan_discovery;
mod lan_route_prep;
mod text;
use text::Text;
mod session_control;
mod exclusive_retirement;
mod android_local_report;
mod android_local_report_ui;
mod sidebar_layout;
mod start_readiness;
mod settings_jump;
mod companion_ui;
mod telemetry;
mod depth_quality;
mod telemetry_udp;
mod phone_hdr;
mod phone_control_trip;
mod profile_identity;
mod profile_store;
mod profile_recipe;
mod profile_recipe_ui;
mod profile_session;
mod appkey_advice;
mod appkey_scene;
mod appkey_manual;
mod appkey_manual_profile;
mod appkey_rule_store;
mod appkey_advice_ui;
mod mount_alignment;
mod mount_alignment_ui;
mod seated_preview_ui;
mod grip_preview;
mod grip_preview_ui;
mod floor_fit_manual;
mod floor_fit_manual_ui;
mod floor_gravity_manual;
mod floor_gravity_manual_ui;
mod sole_fit_manual;
mod sole_reference;
mod sole_fit_manual_ui;
mod manual_measurements;
mod manual_measurements_ui;
mod twist_fit_manual;
mod twist_fit_manual_ui;
mod lens_fit_manual;
mod lens_fit_manual_ui;
mod neck_fit_manual;
mod neck_fit_manual_ui;
mod avatar_profile;
mod fbt_preview;
mod fbt_submission;
mod fbt_desktop;
mod kinect_select;
mod elbow_preview_ui;
mod kinect_diag;
mod pad_route;
mod stick_calibration;
mod stage_telemetry;
mod adaptive_advice;
mod vram_history;
mod present_cadence;
mod render_timing_evidence;
mod decoder_activity;
mod diagnostic;
mod diagnostic_snapshot;
mod history_chart;
mod port_preflight;
mod firewall_preflight;
mod firewall_ui;
mod usb_topology;
mod usb_topology_ui;
mod vrchat;
mod vrchat_audit;
mod vrchat_audit_io;
mod outbound;
mod process;
mod phone_target;
mod xinput;
mod config;
mod update_check;
mod update_job;
mod json_cursor;
mod config_schema;
use config::{ConfigKind, ConfigWriter, SaveRetry, resolve_start, stream_json, load_ui_cfg, load_stream_cfg,
    json_num, json_bool, valid_profile_bitrate, valid_fps_cap, parse_fps_cap_input,
    apply_saved_driver_cfg, apply_saved_overlay_cfg, state_optics, set_state_optics, ui_json_with_legacy, private_profile_root, saved_phone_commands};
#[cfg(test)]
use config::{ui_json, write_file_atomic, save_stream_cfg, saved_fps_cap, saved_radar_alert_distance};
use outbound::{send_udp, send_udp_guarded, send_phone_cmd_guarded, send_phone_cmd_udp_guarded, COMMAND_QUEUE_OVERLOADED, COMMAND_WORKER_UNAVAILABLE};
#[cfg(test)]
use outbound::{enqueue_command, enqueue_routed, phone_control_address, CommandQueue, OutboundCmd, MAX_COMMAND_QUEUE};
pub(crate) use process::{valid_usb_serial, run_process_with_timeout};
use phone_target::{parse_driver_binding, parse_profile_binding, ProfileBinding, current_driver_binding, driver_binding_receipt_in_future, measured_imu_deadline, apply_adb_snapshot, start_destination, capability_phone_key, exact_adb_target};
#[cfg(test)]
use phone_target::selected_phone_key;
use xinput::poll_local_xinput_raw;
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

fn format_phone_extensions(fresh: Option<&phone_hdr::Capabilities>, now: Instant, en: bool) -> String {
    let Some((decoder,power))=fresh.and_then(|c|c.extension_flags_at(now)) else {
        return Text::PhoneExtensionsUnknown.get(en).into();
    };
    let flag=|supported|if supported {Text::PhoneExtensionAdvertised.get(en)} else {Text::PhoneExtensionNotAdvertised.get(en)};
    format!("{}: {} · {}: {}",Text::PhoneExtensionDecoder.get(en),flag(decoder),Text::PhoneExtensionPower.get(en),flag(power))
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

// Only the existing Full flag/timer feeds this notice. Worker-unavailable
// and transport ACK outcomes remain separate, with no automatic retry.
fn queue_full_notice(until:Option<Instant>,now:Instant,en:bool)->Option<(String,String)>{
    if !until.is_some_and(|deadline|now<deadline){return None;}
    let code=diagnostic::Code::CommandQueueFull;
    Some((format!("{} [{}:{}]",Text::CommandQueueFull.get(en),code.symbol(),code.id()),
        format!("{}\n{}",code.label(en),code.hint(en))))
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
    driver_binding_fault: bool,
    driver_profile_binding: Option<ProfileBinding>,
    driver_binding_revision: u64,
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
            driver_binding_fault: false,
            driver_profile_binding: None,
            driver_binding_revision: 0,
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

fn connect_telemetry_udp(port: u16, read_timeout: Duration) -> Option<UdpSocket> {
    let sock = UdpSocket::bind("127.0.0.1:0").ok()?;
    sock.connect(SocketAddr::from(([127, 0, 0, 1], port))).ok()?;
    sock.set_read_timeout(Some(read_timeout)).ok()?;
    Some(sock)
}

// A legacy status reply may describe the selected IP but cannot establish
// optical authority. Each modern request has a new socket and echoed nonce.
fn poll_imu_binding() -> (Option<Option<Ipv4Addr>>,Option<Option<ProfileBinding>>,bool) {
    let mut replied=false;
    let mut malformed_route=false;
    if let Some(nonce)=phone_target::binding_nonce() {
        if let Some(sock)=connect_telemetry_udp(DRIVER_PORT,Duration::from_millis(120)) {
            let cmd=format!("GET_IMU_SESSION {nonce}");
            let requested=Instant::now();
            let mut buf=[0u8;256];
            if sock.send(cmd.as_bytes()).is_ok() {
                if let Ok(n)=sock.recv(&mut buf) {
                    replied=true;
                    let received=Instant::now();
                    if n<buf.len() {
                        if let Some((ip,proof))=std::str::from_utf8(&buf[..n]).ok()
                            .and_then(|text|parse_profile_binding(text,&nonce,requested,received)) {
                            return (Some(ip),Some(proof),false);
                        }
                    }
                    malformed_route|=buf[..n].starts_with(b"IMU_SESSION:");
                }
            }
        }
    }
    // Older drivers only know bare GET. Keep their general status available;
    // neither this reply nor a malformed modern response grants profile rights.
    let mut legacy_replied=false;
    let legacy=connect_telemetry_udp(DRIVER_PORT,Duration::from_millis(120)).and_then(|sock|{
        sock.send(b"GET_IMU_SESSION").ok()?;
        let mut buf=[0u8;256];
        let n=sock.recv(&mut buf).ok()?;
        legacy_replied=true;
        malformed_route|=buf[..n].starts_with(b"IMU_SESSION:");
        if n>=buf.len(){return None;}
        parse_driver_binding(std::str::from_utf8(&buf[..n]).ok()?)
    });
    (legacy,(replied||legacy_replied).then_some(None),legacy.is_none()&&malformed_route)
}

// A recognizable but malformed route response is not a confirmed unbound
// state. Retain the fault through lost polls until valid evidence or driver loss.
fn publish_binding_fault(st:&mut AppState,binding:Option<Option<Ipv4Addr>>,malformed:bool,driver_ok:bool,
    revoker:&profile_session::BindingRevoker) {
    let fault=driver_ok&&binding.is_none()&&(st.driver_binding_fault||malformed);
    if fault!=st.driver_binding_fault {st.driver_binding_revision=revoker.invalidate();}
    st.driver_binding_fault=fault;
    if fault {st.phone_connected=false;st.phone_ip.clear();}
}

fn publish_optical_binding(st:&mut AppState,binding:Option<Option<Ipv4Addr>>,proof:Option<Option<ProfileBinding>>,
    driver_ok:bool,now:Instant,revoker:&profile_session::BindingRevoker) {
    let next_binding=if !driver_ok {Some(None)} else {binding};
    let old_ip=st.driver_binding.and_then(|(_,ip)|ip);
    let next_ip=next_binding.unwrap_or(old_ip);
    let old=st.driver_profile_binding.as_ref();
    let next=if !driver_ok {None} else {proof.unwrap_or_else(||old.cloned())}
        .filter(|value|value.current_at(now) && Some(value.ip)==next_ip);
    // Revoke before publication on a same-address replaced session, explicit
    // invalid/unbound proof, elapsed old lease, or stricter captured deadline.
    let changed=match (old,next.as_ref()) {
        (Some(old),Some(new))=>!old.same_epoch(new)||!old.current_at(now)||new.deadline<old.deadline,
        (None,None)=>false,
        _=>true,
    };
    if old_ip!=next_ip || changed {st.driver_binding_revision=revoker.invalidate();}
    st.driver_profile_binding=next;
    if let Some(ip)=next_binding {
        st.driver_binding=if driver_ok {Some((now,ip))} else {None};
    }
}

fn start_telemetry_thread(state: Arc<Mutex<AppState>>, optics_binding: profile_session::BindingRevoker) {
    thread::spawn(move || {
        loop {
            // 1. Poll Driver (9555)
            let mut drv_ok = false;
            let mut driver_sample = None;
            let mut pad=None;
            if let Some(reply)=telemetry_udp::query::<4096>(SocketAddr::from(([127,0,0,1],DRIVER_PORT)),Duration::from_millis(250),b"GET_STAT","STAT:") {
                let body=reply.body.as_str();
                // The request time is the conservative earliest evidence bound.
                drv_ok=true;
                driver_sample=Some(DriverSample::parse(body,reply.requested));
                {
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
                if let Some(reply)=telemetry_udp::query::<512>(SocketAddr::from(([127,0,0,1],DRIVER_PORT)),Duration::from_millis(250),b"GET_PAD","PAD:") {
                    pad=telemetry_udp::pad_state(&reply.body);
                }
            }

            // Correlated, request-start-bound local proof; legacy fallback status only.
            let (binding,proof,malformed)=if drv_ok {poll_imu_binding()} else {(None,None,false)};
            // Publish the current sample before polling the overlay.
            {
                let mut st = lock_unpoisoned(&state);
                publish_binding_fault(&mut st,binding,malformed,drv_ok,&optics_binding);
                publish_optical_binding(&mut st,binding,proof,drv_ok,Instant::now(),&optics_binding);
                st.driver_ok = drv_ok;
                st.imu_alive = driver_sample.is_some_and(|sample| sample.imu_is_current(Instant::now()));
                st.driver_sample = driver_sample;
                let (slot,mask)=pad.unwrap_or((-1,0));
                st.active_pad_slot=slot;st.pad_mask=mask;
                if !drv_ok {st.kinect_tracking=false;}
            }

            // 2. Poll Rust VR Overlay (9557)
            let ovl_ok=telemetry_udp::query::<1024>(SocketAddr::from(([127,0,0,1],OVERLAY_PORT)),Duration::from_millis(150),b"PING","OVERLAY_OK").is_some();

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
    slots: [Option<(String, String, Instant, profile_session::Permit)>; 5],
}
impl OpticsPending {
    fn set(&mut self, slot: usize, phone: &str, command: String, now: Instant, permit: profile_session::Permit) {
        self.slots[slot] = (!phone.is_empty() && permit.valid_at(now)).then(|| (phone.to_owned(), command, now, permit));
    }
    fn take(&mut self, slot: usize, phone: &str, now: Instant, force: bool) -> Option<(String, profile_session::Permit)> {
        if self.slots[slot].as_ref().is_some_and(|(target, _, _, permit)| target != phone || !permit.valid_at(now)) { self.slots[slot] = None; }
        if self.slots[slot].as_ref().is_some_and(|(_, _, updated, _)| force || now.saturating_duration_since(*updated) >= OPTICS_DEBOUNCE) {
            return self.slots[slot].take().map(|(_, cmd, _, permit)| (cmd, permit));
        }
        None
    }
}

type OpticalRoute = (Option<phone_hdr::PhoneKey>, String, String, String);
#[derive(Clone, Copy)]
enum ProfileAction { Load, Create, Overwrite, Rollback, BrowseImports }
enum ProfileResult { Draft(profile_store::Optics), Saved, Imports(profile_store::Snapshot), Imported }
struct ProfileCompletion { permit: profile_session::ProfilePermit, result: Result<ProfileResult, profile_store::Error> }
const IMPORT_PREVIEW_TTL:Duration=Duration::from_secs(30);
struct ImportPreview { pending:profile_store::Pending, values:profile_store::Optics, prior:Option<profile_store::Optics>, intent:profile_store::Intent }
struct ImportPanel {
    permit:profile_session::ProfilePermit, catalog:profile_store::Snapshot,
    sources:Vec<profile_store::Pair>, chosen:usize, preview:Option<ImportPreview>, expires:Instant,
}
impl ImportPanel {
    fn current(&self,active:&profile_session::ProfilePermit,now:Instant)->bool {
        now<self.expires && active.valid_now() && self.permit.selection()==active.selection()
            && self.permit.send_permit().same_epoch(&active.send_permit())
    }
    fn build_preview(&mut self,active:&profile_session::ProfilePermit,intent:profile_store::Intent,now:Instant)->Result<(),profile_store::Error> {
        self.preview=None;
        if !self.current(active,now) {return Err(profile_store::Error::Stale);}
        let source=self.sources.get(self.chosen).ok_or(profile_store::Error::Missing)?;
        let pending=self.catalog.prepare_import(active.selection(),source,intent)?;
        let values=pending.preview()?;
        let prior=self.catalog.selected(active.selection()).ok();
        if !self.current(active,Instant::now()) {return Err(profile_store::Error::Stale);}
        self.preview=Some(ImportPreview {pending,values,prior,intent});
        Ok(())
    }
}

fn optical_route(st: &AppState, key: Option<phone_hdr::PhoneKey>, now: Instant, active: bool) -> Option<(OpticalRoute, Instant)> {
    if !active || !st.phone_connected || st.driver_binding_fault { return None; }
    let (at, Some(bound)) = st.driver_binding? else { return None; };
    if at > now || st.phone_ip.parse::<Ipv4Addr>().ok() != Some(bound) { return None; }
    let proof=st.driver_profile_binding.as_ref()?;
    if proof.ip!=bound || !proof.current_at(now) {return None;}
    let deadline = at.checked_add(Duration::from_secs(2))?.min(proof.deadline);
    (now < deadline).then(|| ((key, st.phone_ip.clone(), st.adb_target.clone(), st.serial.clone()), deadline))
}

// Rotation-source display is a read-only fact from a modern selected peer,
// not an authority or a quality estimate. Existing route and measured-packet
// deadlines must both be current, independent of the phone status TTL.
fn selected_rotation_route(st:&AppState,key:Option<&phone_hdr::PhoneKey>,now:Instant,active:bool)->bool {
    let Some(key)=key else{return false;};
    let Some((selected,selected_ip))=exact_adb_target(&st.adb_target) else{return false;};
    let bound_ip=st.phone_ip.parse::<std::net::IpAddr>().ok();
    let exact_key=match key {
        phone_hdr::PhoneKey::Wifi{target,ip,connected_serial} =>
            *target==selected && selected_ip==Some(*ip) && bound_ip==Some(*ip)
                && connected_serial.as_ref().is_none_or(|serial|*serial==st.serial),
        phone_hdr::PhoneKey::Usb{serial} =>
            selected_ip.is_none() && *serial==selected && *serial==st.serial,
        phone_hdr::PhoneKey::UsbLan{serial,ip} =>
            selected_ip.is_none() && *serial==selected && *serial==st.serial
                && bound_ip==Some(std::net::IpAddr::V4(*ip)),
    };
    exact_key && optical_route(st,Some(key.clone()),now,active).is_some()
        && measured_imu_deadline(st,now).is_some()
}
// Shared AppState only owns the driver binding and configured selection.
// phone_connected/phone_ip/serial are derived into the UI frame by the ADB
// snapshot, not written back to shared state. Recheck the shared proof itself
// without asking that raw shared state to satisfy frame-derived fields.
fn shared_rotation_binding_current(frame:&AppState,shared:&AppState,now:Instant)->bool {
    if shared.driver_binding_revision!=frame.driver_binding_revision
        || shared.adb_target!=frame.adb_target || shared.lan_selection!=frame.lan_selection {return false;}
    let Some((at,Some(ip)))=shared.driver_binding else{return false;};
    if frame.phone_ip.parse::<Ipv4Addr>().ok()!=Some(ip)
        || now.checked_duration_since(at).is_none_or(|age|age>=Duration::from_secs(2)) {return false;}
    let (Some(frame_proof),Some(shared_proof))=(&frame.driver_profile_binding,&shared.driver_profile_binding) else{return false;};
    shared_proof.ip==ip && shared_proof.same_epoch(frame_proof) && shared_proof.imu_deadline_at(now).is_some()
}

// Read-only H3/A6 observation fence: a same-IP bind replacement, a different
// phone key, or any observed inactive interval retires pre-transition replies.
// No new query is scheduled. Wait for the next ordinary modern status poll.
#[derive(Default)]
struct RotationRouteFence(Option<(u64,phone_hdr::PhoneKey,Instant)>);
impl RotationRouteFence {
    fn observe(&mut self,revision:u64,key:Option<&phone_hdr::PhoneKey>,now:Instant,active:bool)->Option<Instant> {
        let Some(key)=key.filter(|_|active) else {self.0=None;return None;};
        if self.0.as_ref().is_none_or(|(old_rev,old_key,at)|*old_rev!=revision||old_key!=key||now<*at) {
            self.0=Some((revision,key.clone(),now));
        }
        self.0.as_ref().map(|(_,_,at)|*at)
    }
    // A copy click never establishes a new route or lowers the observation
    // floor. Only the already-observed live selection may be exported.
    fn current_floor(&self,revision:u64,key:Option<&phone_hdr::PhoneKey>,now:Instant)->Option<Instant>{
        let (old_revision,old_key,at)=self.0.as_ref()?;
        (*old_revision==revision&&Some(old_key)==key&&now>=*at).then_some(*at)
    }
}
fn rotation_source_for_copy(frame:&AppState,shared:&AppState,key:Option<&phone_hdr::PhoneKey>,
    fence:&RotationRouteFence,now:Instant,active:bool,
    sample:impl FnOnce(Instant,Instant)->Option<phone_hdr::RotationSource>)->Option<phone_hdr::RotationSource>{
    if !selected_rotation_route(frame,key,now,active)||!shared_rotation_binding_current(frame,shared,now){return None;}
    let floor=fence.current_floor(shared.driver_binding_revision,key,now)?;
    sample(now,floor).filter(|source|*source!=phone_hdr::RotationSource::Unknown)
}
fn decoder_owner_active(outcome:Option<&Outcome>,stages:Option<&stage_telemetry::Session>)->bool {
    outcome.is_some_and(|o|o.operation==Operation::Start&&o.status==SessionStatus::Started)
        && stages.is_some_and(|s|s.ended().is_none())
}
fn decoder_for_copy(frame:&AppState,shared:&AppState,key:Option<&phone_hdr::PhoneKey>,
    fence:&RotationRouteFence,now:Instant,active:bool,owned:bool,
    owner:Option<&decoder_activity::Owner<phone_hdr::PhoneKey>>)->Option<decoder_activity::DecoderActivity>{
    if !owned||!selected_rotation_route(frame,key,now,active)||!shared_rotation_binding_current(frame,shared,now){return None;}
    let floor=fence.current_floor(shared.driver_binding_revision,key,now)?;
    owner?.current(key,Some((shared.driver_binding_revision,floor)),now)
}
fn format_rotation_source(source:Option<phone_hdr::RotationSource>,en:bool)->&'static str {
    match source {
        Some(phone_hdr::RotationSource::Game)=>Text::PhoneRotationGame.get(en),
        Some(phone_hdr::RotationSource::Fused)=>Text::PhoneRotationFused.get(en),
        _=>Text::PhoneRotationUnknown.get(en),
    }
}

/// Explicit one-shot diagnostic, not control authority, sensor selection or
/// automatic polling. A discarded receiver cannot publish late results.
#[derive(Default)]
struct KinectDiagProbe {
    pending:Option<Receiver<Option<kinect_diag::KinectDiagSample>>>,
    latest:Option<kinect_diag::KinectDiagSample>,
    selector:Option<kinect_select::Snapshot>,
}
impl KinectDiagProbe {
    fn reconcile(&mut self,enabled:bool,selector:Option<&kinect_select::Snapshot>,now:Instant) {
        let changed=match (self.selector.as_ref(),selector) {
            (Some(old),Some(new))=>!old.same_lifetime(new),
            (None,None)=>false,
            _=>true,
        };
        if !enabled || changed { self.pending=None; self.latest=None; }
        self.selector=enabled.then(||selector.cloned()).flatten();
        if !enabled {return;}
        if let Some(rx)=&self.pending {
            match rx.try_recv() {
                Ok(result)=>{self.pending=None;self.latest=result.filter(|sample|sample.current_at(now).is_some());}
                Err(TryRecvError::Disconnected)=>{self.pending=None;self.latest=None;}
                Err(TryRecvError::Empty)=>{}
            }
        }
        if self.latest.as_ref().is_some_and(|sample|sample.current_at(now).is_none()){self.latest=None;}
    }
    fn request_with(&mut self,enabled:bool,read:impl FnOnce()->Option<kinect_diag::KinectDiagSample>+Send+'static) {
        if !enabled || self.pending.is_some(){return;}
        self.latest=None;
        let (tx,rx)=mpsc::channel();
        if thread::Builder::new().name("vrfusion-kinect-diagnostic".into()).spawn(move||{
            let _=tx.send(read());
        }).is_ok(){self.pending=Some(rx);}
    }
    fn request(&mut self,enabled:bool) {
        self.request_with(enabled,||{
            let sock=connect_telemetry_udp(DRIVER_PORT,Duration::from_millis(250))?;
            let requested=Instant::now();
            sock.send(b"GET_KINECT_DIAG").ok()?;
            let mut buf=[0u8;kinect_diag::MAX_REPLY_BYTES+1];
            let n=sock.recv(&mut buf).ok()?;
            let received=Instant::now();
            if n>kinect_diag::MAX_REPLY_BYTES{return None;}
            let sample=kinect_diag::KinectDiagSample::parse(std::str::from_utf8(&buf[..n]).ok()?,requested,received)?;
            // Separate request and independent receipt: neither snapshot
            // claims to be atomic with the other, or to authorize tracking.
            let joints=telemetry_udp::query::<128>(SocketAddr::from(([127,0,0,1],DRIVER_PORT)),
                Duration::from_millis(120),b"GET_JOINT_CONFIDENCE","JOINT_CONFIDENCE_V1:")
                .and_then(|reply|kinect_diag::JointShadowReceipt::parse(&reply.body,reply.requested,Instant::now()));
            let budget=telemetry_udp::query::<128>(SocketAddr::from(([127,0,0,1],DRIVER_PORT)),
                Duration::from_millis(120),b"GET_KINECT_BUDGET","KINECT_BUDGET_V1:")
                .and_then(|reply|kinect_diag::BudgetReceipt::parse(&reply.body,reply.requested,Instant::now()));
            Some(sample.with_joints(joints).with_budget(budget))
        });
    }
    fn current(&self,now:Instant)->Option<&kinect_diag::KinectDiag>{
        self.latest.as_ref()?.current_at(now)
    }
}

struct ExplicitIdleToken {
    target:String,
    binding_revision:u64,
}

enum PhoneSettingRoute {
    VerifiedAdb,
    ExplicitIdle,
    Measured(profile_session::Permit),
}

const START_PROFILE_SAVE_MAX_AGE:Duration=Duration::from_secs(10);
struct PendingStartSave {
    requested_at:Instant,
    serial: Option<String>, ip: Option<String>, audio: audio_ui::Selection, manual_wifi_start: bool,
    audio_clock: Option<AudioClockConsent>,
    contrast_percent:u8,
    center_qp:bool,
    hdr_pip:bool,
    exclusive_primary:Option<session_control::ExclusivePrimaryCodec>,
    view_menu_slot:Option<u8>,
    view_menu_reading:bool,
    companion:Option<companion_ui::Request>,
    direct_lan:bool,
}
impl PendingStartSave {
    fn current(&self,now:Instant)->bool {
        now>=self.requested_at && now.checked_duration_since(self.requested_at).is_some_and(|age|age<START_PROFILE_SAVE_MAX_AGE)
    }
}

// Diagnostic-only local scope. No endpoint/phone identifier is serialized,
// displayed by the diagnostic, or sent to its reporting protocol.
#[derive(Clone,PartialEq,Eq)]
struct AudioClockScope {
    key:phone_hdr::PhoneKey,
    endpoint:String,
    target:String,
    ip:Ipv4Addr,
    destination:(Option<String>,Option<String>),
}

fn protected_usb_route(st:&AppState,status:&AdbStatus,draft:&str,allowed:bool,focused:bool)->Option<h2_preview::Route>{
    if !allowed||!focused||st.lan_selection||st.driver_binding_fault||st.driver_binding_revision==u64::MAX||
        draft.trim()!=st.adb_target||!crate::valid_usb_serial(&st.adb_target)||
        !matches!(status,AdbStatus::Connected{endpoint,..} if endpoint==&st.adb_target){return None;}
    Some(h2_preview::Route{serial:st.adb_target.clone(),revision:st.driver_binding_revision})
}

fn exact_audio_clock_scope(st:&AppState,status:&AdbStatus,draft:&audio_ui::Draft,
    endpoints:&[audio_ui::Endpoint],helper_ready:bool,scan_ready:bool)->Option<AudioClockScope>{
    if !helper_ready||!scan_ready||st.lan_selection||!st.phone_connected||!draft.playback||draft.mic{return None;}
    let AdbStatus::Connected{endpoint:serial,..}=status else{return None;};
    let key=capability_phone_key(st,status,false)?;
    let ip=st.phone_ip.parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_private)?;
    let destination=start_destination(st)?;
    // The launcher must use a currently verified, explicitly selected ADB
    // transport. Bare IP discovery, implicit single USB, and a USB serial
    // with an unknown WLAN address don't establish this diagnostic scope.
    let exact=match &key{
        phone_hdr::PhoneKey::UsbLan{serial:usb,ip:address}=>usb==serial&&usb==&st.adb_target
            && *address==ip&&destination==(Some(serial.clone()),None),
        phone_hdr::PhoneKey::Wifi{target,ip:address,connected_serial:Some(connected)}=>
            target==&st.adb_target&&target==serial&&connected==serial
            && target.parse::<SocketAddr>().is_ok()&&*address==std::net::IpAddr::V4(ip)
            && destination==(Some(serial.clone()),Some(ip.to_string())),
        _=>false,
    };
    if !exact{return None;}
    let selection=draft.effective(endpoints,helper_ready,audio_ui::PhoneAudioSupport::Supported,false).selection;
    if !selection.valid()||selection.mic||selection.mic_render_endpoint.is_some(){return None;}
    Some(AudioClockScope{key,endpoint:selection.playback_endpoint?,target:st.adb_target.clone(),ip,destination})
}

struct AudioClockConsent {
    scope:AudioClockScope,
    idle_revision:u64,
    issued:Instant,
    deadline:Instant,
}
fn audio_clock_idle(st:&AppState,now:Instant)->bool{
    !st.driver_binding_fault&&!st.driver_binding.is_some_and(|(_,ip)|ip.is_some())&&st.driver_profile_binding.is_none()
        && !st.driver_sample.is_some_and(|s|!s.is_current(now)||s.imu_is_current(now))
}
impl AudioClockConsent {
    fn current(&self,scope:&AudioClockScope,raw:&AppState,now:Instant)->bool{
        &self.scope==scope && raw.adb_target==scope.target && !raw.lan_selection
            && raw.driver_binding_revision==self.idle_revision&&self.idle_revision!=u64::MAX
            && self.issued<=now&&now<self.deadline&&audio_clock_idle(raw,now)
    }
    fn matches_start(&self,scope:&AudioClockScope,raw:&AppState,now:Instant,
        serial:&Option<String>,ip:&Option<String>,audio:&audio_ui::Selection)->bool{
        self.current(scope,raw,now)&&scope.destination==(serial.clone(),ip.clone())
            &&audio.valid()&&audio.playback_endpoint.as_deref()==Some(scope.endpoint.as_str())
            &&!audio.mic&&audio.mic_render_endpoint.is_none()
    }
}
struct AudioClockRun {
    scope:AudioClockScope,
    idle_revision:u64,
    binding:Option<ProfileBinding>,
    last_now:Instant,
    retired:bool,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum AudioClockRoute { Waiting, Current, Retire }
impl AudioClockRun {
    fn observe(&mut self,scope:&AudioClockScope,raw:&AppState,now:Instant)->AudioClockRoute{
        if self.retired{return AudioClockRoute::Retire;}
        let route=self.observe_route(scope,raw,now);
        if route==AudioClockRoute::Retire{self.retired=true;self.binding=None;}
        route
    }
    fn observe_route(&mut self,scope:&AudioClockScope,raw:&AppState,now:Instant)->AudioClockRoute{
        if &self.scope!=scope||raw.adb_target!=scope.target||raw.lan_selection||now<self.last_now{return AudioClockRoute::Retire;}
        self.last_now=now;
        // publish_optical_binding increments once for a direct observed
        // unbound -> positive modern binding (old IP/proof both absent).
        // A legacy-only intermediate, replacement, or ABA is ambiguous.
        if self.binding.is_none()&&raw.driver_binding_revision==self.idle_revision&&audio_clock_idle(raw,now){
            return AudioClockRoute::Waiting;
        }
        if self.idle_revision.checked_add(1)!=Some(raw.driver_binding_revision){return AudioClockRoute::Retire;}
        let Some((at,Some(ip)))=raw.driver_binding else{return AudioClockRoute::Retire;};
        let Some(proof)=raw.driver_profile_binding.as_ref()else{return AudioClockRoute::Retire;};
        if ip!=scope.ip||proof.ip!=ip||!proof.current_at(now)
            ||now.checked_duration_since(at).is_none_or(|age|age>=Duration::from_secs(2)){
            return AudioClockRoute::Retire;
        }
        // Independent PC audio is not contingent on a measured IMU packet.
        if let Some(old)=self.binding.as_ref(){
            if !old.same_epoch(proof){return AudioClockRoute::Retire;}
        }else{self.binding=Some(proof.clone());}
        AudioClockRoute::Current
    }
}

// The same permissions feed both calibration cards. Release is the only
// freeze recovery action independent of profile availability and sensor route.
#[derive(Default, Debug, PartialEq, Eq)]
struct FbtActions {
    start: bool,
    cancel: bool,
    profile: bool,
    xyz: bool,
    renew: bool,
    release: bool,
    desktop_id: Option<u64>,
}

impl FbtActions {
    fn at(sample: Option<DriverSample>, now: Instant, preview: bool, sensor_active: bool) -> Self {
        use telemetry::FreezeControl::*;
        let Some(sample) = sample.filter(|_| !preview) else { return Self::default() };
        let Some(state) = sample.freeze_control(now) else { return Self::default() };
        let profile = sample.fbt_profile_at_poll(now);
        let sampling = profile.is_some_and(|(_, cal)| cal == telemetry::FbtCalibration::Sampling);
        let manual = sensor_active && matches!(state, Inactive | Frozen);
        let renew = sensor_active && profile.is_some() && state == Frozen;
        Self {
            start: sensor_active && profile.is_some() && !sampling && state == Inactive,
            cancel: sampling,
            profile: manual && profile.is_some() && !sampling,
            xyz: manual && sample.fbt_offsets_at_poll(now).is_some(),
            renew,
            release: state != Inactive,
            desktop_id: sample.fbt_freeze_at_poll(now)
                .filter(|f| renew && f.desktop_ready && !f.desktop_locked)
                .and_then(|f| f.id),
        }
    }
}

// An observed local route, not a physical controller identity.
#[derive(Clone, PartialEq, Eq)]
struct StickScope {
    route: pad_route::RouteKey,
    binding_revision: u64,
    requested: i32,
}
struct StickPoll {
    raw: Option<xinput::LocalPad>,
    scope: Option<StickScope>,
    started_at: Instant, // conservative beginning of native observation
    at: Instant, // immediate native-poll return, not later validation
    checked_at: Instant,
}

type HistoricalAuditResult=Result<vrchat_audit::Report,vrchat_audit_io::Error>;
const HISTORICAL_PATH_CHARS:usize=4096;

// egui's char_limit truncates insertions. Reserve one character as an
// overflow sentinel and latch invalid insertions even if another event in
// the same frame deletes the sentinel/control or an undo replaces the text.
// Only the delivered editor input is checked, not the OS clipboard.
struct HistoricalPathBuffer<'a>{
    text:&'a mut String,
    invalid:bool,
}
impl egui::TextBuffer for HistoricalPathBuffer<'_>{
    fn is_mutable(&self)->bool{true}
    fn as_str(&self)->&str{self.text.as_str()}
    fn insert_text(&mut self,text:&str,char_index:usize)->usize{
        let available=(HISTORICAL_PATH_CHARS+1).saturating_sub(self.text.chars().count());
        let bounded=if let Some((end,_))=text.char_indices().nth(available){
            self.invalid=true;&text[..end]
        }else{text};
        self.invalid|=bounded.chars().any(char::is_control);
        let inserted=<String as egui::TextBuffer>::insert_text(self.text,bounded,char_index);
        self.invalid|=self.text.chars().count()>HISTORICAL_PATH_CHARS;
        inserted
    }
    fn delete_char_range(&mut self,range:std::ops::Range<usize>){
        <String as egui::TextBuffer>::delete_char_range(self.text,range);
    }
}

struct HistoricalAuditWork {
    ticket:u64,
    cancel:Arc<std::sync::atomic::AtomicBool>,
    rx:Receiver<HistoricalAuditResult>,
}

// Runtime-only diagnostic. Never part of AppState or config serialization.
// Cancellation revokes publication immediately, but the worker's slot is
// retained until its receiver completes; a blocked OS read cannot pile up
// unbounded threads. No join or synchronous file access on the GUI thread.
#[derive(Default)]
struct HistoricalAudit {
    draft:String,
    generation:u64,
    active_ticket:Option<u64>,
    work:Option<HistoricalAuditWork>,
    result:Option<HistoricalAuditResult>,
    cancelled:bool,
    purge_editor:bool,
}
impl HistoricalAudit {
    fn editor_id()->egui::Id{egui::Id::new("vrfusion-historical-vrchat-path")}
    fn busy(&self)->bool{self.work.is_some()}
    fn can_begin(&self,allowed:bool)->bool{
        allowed&&!self.busy()&&!self.draft.trim().is_empty()&&!self.invalid_draft()
    }
    fn invalid_draft(&self)->bool{
        self.draft.chars().count()>HISTORICAL_PATH_CHARS||self.draft.chars().any(char::is_control)
    }
    fn reject_draft(&mut self){
        self.clear(false);self.result=Some(Err(vrchat_audit_io::Error::InvalidPath));
    }
    fn clear(&mut self,cancelled:bool){
        self.draft=String::new();self.result=None;self.active_ticket=None;
        self.cancelled=cancelled;self.purge_editor=true;
        if let Some(work)=self.work.as_ref(){work.cancel.store(true,Ordering::Release);}
    }
    fn draft_changed(&mut self){
        if self.busy(){self.clear(true);return;}
        if self.invalid_draft(){self.reject_draft();return;}
        self.result=None;self.active_ticket=None;self.cancelled=false;
    }
    fn purge_text_state(&mut self,ctx:&egui::Context){
        if std::mem::take(&mut self.purge_editor){
            let id=Self::editor_id();
            // The input is masked and transient; also discard the targeted
            // widget's undo/cursor state after consuming or clearing it.
            ctx.memory_mut(|m|{
                m.data.remove::<egui::text_edit::TextEditState>(id);
                m.surrender_focus(id);
            });
        }
    }
    fn begin_with(&mut self,allowed:bool,
        spawn:impl FnOnce(String,Arc<std::sync::atomic::AtomicBool>)->Result<Receiver<HistoricalAuditResult>,vrchat_audit_io::Error>)->bool{
        if !self.can_begin(allowed){return false;}
        self.result=None;self.cancelled=false;self.purge_editor=true;
        let path=std::mem::take(&mut self.draft);
        let Some(ticket)=self.generation.checked_add(1) else{
            self.result=Some(Err(vrchat_audit_io::Error::Unavailable));return false;
        };
        self.generation=ticket;
        let cancel=Arc::new(std::sync::atomic::AtomicBool::new(false));
        match spawn(path,Arc::clone(&cancel)){
            Ok(rx)=>{self.active_ticket=Some(ticket);self.work=Some(HistoricalAuditWork{ticket,cancel,rx});true}
            Err(error)=>{self.active_ticket=None;self.result=Some(Err(error));false}
        }
    }
    fn spawn_read(path:String,cancel:Arc<std::sync::atomic::AtomicBool>)->Result<Receiver<HistoricalAuditResult>,vrchat_audit_io::Error>{
        let (tx,rx)=mpsc::channel();
        thread::Builder::new().name("vrfusion-historical-vrchat-audit".into()).spawn(move||{
            let result=vrchat_audit_io::read_selected(&path,||cancel.load(Ordering::Acquire));
            drop(path);
            let _=tx.send(result);
        }).map_err(|_|vrchat_audit_io::Error::Unavailable)?;
        Ok(rx)
    }
    fn reconcile(&mut self,allowed:bool){
        // Even an empty draft may have a prior value in the editor undo
        // buffer. Purge the exact widget whenever the page loses eligibility.
        if !allowed{self.clear(false);}
        let Some(work)=self.work.as_ref() else{return;};
        let result=match work.rx.try_recv(){
            Ok(result)=>result,
            Err(TryRecvError::Empty)=>return,
            Err(TryRecvError::Disconnected)=>Err(vrchat_audit_io::Error::Unavailable),
        };
        let ticket=work.ticket;
        let publish=allowed&&self.active_ticket==Some(ticket)&&!work.cancel.load(Ordering::Acquire);
        self.work=None;self.active_ticket=None;
        if publish{self.result=Some(result);}
    }
}
impl Drop for HistoricalAudit{
    fn drop(&mut self){self.clear(false);}
}

struct VRFusionApp {
    state: Arc<Mutex<AppState>>,
    tab: Tab,
    root_dir: String,
    binding_vr_action: Option<i32>,
    binding_prev_mask: u32,
    binding_vr_axis: Option<usize>,
    binding_route: Option<pad_route::RouteKey>,
    binding_axis_neutral: bool,
    pad_route_probe: pad_route::Probe,
    pad_map_work: Option<pad_route::Work>,
    pad_map_feedback: Option<pad_route::Feedback>,
    stick_wizard: stick_calibration::CaptureWizard<StickScope>,
    stick_clock_origin: Instant,
    last_win_sig: String,
    last_win_save: Instant,
    preview: bool,
    close_after: Option<Instant>,
    adb_target: String,
    adb_setup: adb_setup_ui::Guide,
    // Runtime-only explicit idle target; never inferred from config/default/discovery scan.
    explicit_phone_settings_target: Option<ExplicitIdleToken>,
    adb_auto: Option<AdbAuto>,
    adb_inventory: adb_inventory::Inventory,
    lan_scan: Option<lan_discovery::Scan>,
    lan_phones: Vec<lan_discovery::Phone>,
    lan_results_until: Option<Instant>,
    lan_route_prep: lan_route_prep::Probe,
    lan_scanned: bool,
    lan_error: Option<lan_discovery::ScanError>,
    lan_verify_until: Option<Instant>,
    lan_idle_key: Option<phone_hdr::PhoneKey>,
    lan_next_probe_at: Option<Instant>,
    video_details_open: bool,
    h2_preview: h2_preview::Preview,
    companion_draft:companion_ui::Draft,
    contrast_percent:u8,
    audio_preferences: audio_ui::Preferences,
    mic_runtime_key: Option<phone_hdr::PhoneKey>,
    audio_endpoints: Vec<audio_ui::Endpoint>,
    audio_scan: Option<audio_ui::EndpointScan>,
    audio_scanned: bool,
    audio_scan_error: Option<audio_ui::ScanError>,
    pending_audio: Option<audio_ui::Selection>,
    session_audio: Option<audio_ui::Selection>,
    audio_clock_next:Option<AudioClockConsent>,
    audio_clock_run:Option<AudioClockRun>,
    starting: Option<Receiver<Outcome>>,
    owned_stages:Option<stage_telemetry::Session>,
    exclusive_handoff:exclusive_retirement::Handoff,
    owned_decoder:Option<decoder_activity::Owner<phone_hdr::PhoneKey>>,
    diagnostic_history:diagnostic_snapshot::PcHistory,
    android_local_report:android_local_report_ui::Panel,
    adaptive_advice:adaptive_advice::Card,
    vram_history:vram_history::History,
    present_cadence:present_cadence::Probe,
    render_timing_evidence:render_timing_evidence::Probe,
    phone_control_trip:phone_control_trip::Panel,
    stopping: Option<Receiver<Outcome>>,
    session_outcome: Option<Outcome>,
    retry_stop_after_start: bool,
    manual_wifi_start: bool,
    vrchat_probe: Option<vrchat::Probe>,
    historical_audit:HistoricalAudit,
    phone_hdr_probe: phone_hdr::Probe,
    local_port_probe: port_preflight::Probe,
    firewall_probe: firewall_ui::Probe,
    usb_topology_probe: usb_topology_ui::Probe,
    dovi_helper_probe: phone_hdr::DoviHelperProbe,
    update_probe: update_check::UpdateProbe,
    fbt_draft: Option<[u8; 8]>,
    frozen_preview: fbt_preview::Preview,
    kinect_select: kinect_select::Probe,
    elbow_preview: elbow_preview_ui::Panel,
    kinect_diag: KinectDiagProbe,
    fbt_desktop: fbt_desktop::Probe,
    fbt_last_profile: Option<[u8; 8]>,
    fbt_avatar_code: String,
    fbt_xyz_draft: Option<telemetry::FbtOffsets>,
    fbt_xyz_last: Option<telemetry::FbtOffsets>,
    exe_path_label: String,
    hdr10plus_helper_present: bool,
    audio_helper_present: bool,
    last_helper_check: Instant,
    optics_pending: OpticsPending,
    profile_session: profile_session::ProfileSession<OpticalRoute>,
    profile_binding_revision: u64,
    rotation_route: RotationRouteFence,
    profile_slug: String,
    legacy_optics: profile_store::Optics,
    profile_work: Option<Receiver<ProfileCompletion>>,
    profile_feedback: Option<Text>,
    import_panel: Option<ImportPanel>,
    profile_recipe: profile_recipe::Panel,
    appkey_advisory: appkey_manual_profile::ManualAdvice,
    mount_alignment: mount_alignment::Draft,
    seated_preview: seated_preview_ui::Draft,
    grip_preview: grip_preview::Draft,
    floor_fit_manual: floor_fit_manual::Draft,
    floor_gravity_manual: floor_gravity_manual::Draft,
    sole_fit_manual: sole_fit_manual::Draft,
    twist_fit_manual: twist_fit_manual::Manual,
    lens_fit_manual: lens_fit_manual::Manual,
    neck_fit_manual: neck_fit_manual::Manual,
    config_writer: Option<ConfigWriter>,
    config_retry: [std::cell::Cell<SaveRetry>; ConfigKind::COUNT],
    stream_presets: stream_presets::Panel,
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
        let legacy_optics = state_optics(&init_state);
        set_state_optics(&mut init_state, state_optics(&AppState::default()));
        let adb_target = init_state.adb_target.clone();
        let lan_selection = init_state.lan_selection;
        let audio_preferences = init_state.audio_preferences.clone();
        let stream_presets=if preview {stream_presets::Panel::default()}else{stream_presets::Panel::from_disk(config::load_stream_presets(&root_dir))};
        let config_writer = if preview { None } else { ConfigWriter::new(root_dir.clone()).ok() };
        if !preview && config_writer.is_none() {
            init_state.ui_cfg_save_failed = true; init_state.stream_cfg_save_failed = true; init_state.win_cfg_save_failed = true;
        }
        let state = Arc::new(Mutex::new(init_state));
        let profile_session: profile_session::ProfileSession<OpticalRoute>=Default::default();
        let adb_auto = (!preview).then(|| {
            start_telemetry_thread(Arc::clone(&state),profile_session.binding_revoker());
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
            binding_route:None, binding_axis_neutral:false,
            pad_route_probe:pad_route::Probe::default(),
            pad_map_work:None, pad_map_feedback:None,
            stick_wizard:stick_calibration::CaptureWizard::default(),stick_clock_origin:Instant::now(),
            last_win_sig: String::new(),
            last_win_save: Instant::now(),
            preview,
            close_after,
            adb_target,
            adb_setup:Default::default(),
            explicit_phone_settings_target:None,
            adb_auto,
            adb_inventory: Default::default(),
            lan_scan: None,
            lan_phones: Vec::new(),
            lan_results_until: None,
            lan_route_prep: lan_route_prep::Probe::default(),
            lan_scanned: false,
            lan_error: None,
            lan_verify_until: None,
            lan_idle_key: None,
            lan_next_probe_at: None,
            video_details_open: false,
            h2_preview: Default::default(),
            companion_draft:Default::default(),
            contrast_percent:20,
            audio_preferences,
            mic_runtime_key: None,
            audio_endpoints: Vec::new(),
            audio_scan: None,
            audio_scanned: false,
            audio_scan_error: None,
            pending_audio: None,
            session_audio: None,
            audio_clock_next:None,
            audio_clock_run:None,
            starting: None,
            owned_stages:None,
            exclusive_handoff:exclusive_retirement::Handoff::default(),
            owned_decoder:None,
            diagnostic_history:diagnostic_snapshot::PcHistory::default(),
            android_local_report:Default::default(),
            adaptive_advice:adaptive_advice::Card::default(),
            vram_history:vram_history::History::default(),
            present_cadence:present_cadence::Probe::default(),
            render_timing_evidence:render_timing_evidence::Probe::default(),
            phone_control_trip:phone_control_trip::Panel::default(),
            stopping: None,
            session_outcome: None,
            retry_stop_after_start: false,
            manual_wifi_start: false,
            vrchat_probe: None,
            historical_audit:HistoricalAudit::default(),
            phone_hdr_probe: phone_hdr::Probe::default(),
            local_port_probe: port_preflight::Probe::default(),
            firewall_probe: firewall_ui::Probe::default(),
            usb_topology_probe: usb_topology_ui::Probe::default(),
            dovi_helper_probe: phone_hdr::DoviHelperProbe::default(),
            update_probe: if preview { update_check::UpdateProbe::disabled() } else { update_check::UpdateProbe::start() },
            fbt_draft: None,
            frozen_preview: fbt_preview::Preview::default(),
            kinect_select: kinect_select::Probe::default(),
            elbow_preview: elbow_preview_ui::Panel::default(),
            kinect_diag: KinectDiagProbe::default(),
            fbt_desktop: fbt_desktop::Probe::default(),
            fbt_last_profile: None,
            fbt_xyz_draft: None,
            fbt_xyz_last: None,
            fbt_avatar_code: String::new(),
            exe_path_label,
            hdr10plus_helper_present,
            audio_helper_present,
            last_helper_check: Instant::now(),
            optics_pending: OpticsPending::default(),
            profile_session, profile_binding_revision: 0, rotation_route: Default::default(), profile_slug: "default".into(), legacy_optics,
            profile_work: None, profile_feedback: None, import_panel: None, profile_recipe: Default::default(),
            appkey_advisory: Default::default(),
            mount_alignment: Default::default(),
            seated_preview: Default::default(),
            grip_preview: Default::default(),
            floor_fit_manual: Default::default(),
            floor_gravity_manual: Default::default(),
            sole_fit_manual: Default::default(),
            twist_fit_manual: Default::default(),
            lens_fit_manual: Default::default(),
            neck_fit_manual: Default::default(),
            config_writer,
            config_retry: Default::default(),
            stream_presets,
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

    fn revoke_optics(&mut self) {
        self.appkey_advisory.clear();
        self.mount_alignment.clear();self.seated_preview.clear();
        self.lens_fit_manual.clear();self.neck_fit_manual.clear();
        self.profile_session.revoke();
        self.optics_pending = OpticsPending::default();
        self.profile_feedback = None;
        self.import_panel=None;self.profile_recipe.clear();
        set_state_optics(&mut lock_unpoisoned(&self.state), state_optics(&AppState::default()));
    }

    // A stale previous binding/sample is uncertainty, not proof of idle.
    fn phone_session_uncertain(&self,st:&AppState,now:Instant)->bool{
        self.selection_locked(st,now)
            || st.driver_binding.is_some_and(|(_,ip)|ip.is_some())
            || st.driver_profile_binding.is_some()
            || st.driver_sample.is_some_and(|sample|!sample.is_current(now))
    }

    fn mint_explicit_idle_token(&self,target:&str)->Option<ExplicitIdleToken>{
        let shared=lock_unpoisoned(&self.state);
        let now=Instant::now();
        if shared.adb_target!=target||self.phone_session_uncertain(&shared,now)
            || exact_adb_target(target).and_then(|(_,ip)|ip).is_none(){return None;}
        Some(ExplicitIdleToken{target:target.into(),binding_revision:shared.driver_binding_revision})
    }

    // Caller holds the actual shared AppState lock. Stale cloned UI frames
    // can't revive an idle token after an observed A→bound→unbound ABA.
    fn explicit_idle_allowed_locked(&self,st:&AppState,shared:&AppState,now:Instant)->bool{
        let Some(token)=self.explicit_phone_settings_target.as_ref() else{return false;};
        let Some(address)=outbound::phone_control_address(&st.phone_ip) else{return false;};
        token.target==st.adb_target && token.target==shared.adb_target
            && token.binding_revision==st.driver_binding_revision
            && token.binding_revision==shared.driver_binding_revision
            && !st.phone_connected && !self.phone_session_uncertain(st,now)
            && !self.phone_session_uncertain(shared,now)
            && exact_adb_target(&token.target).and_then(|(_,ip)|ip)==Some(address.ip())
    }

    fn phone_setting_route(&self,st:&AppState,now:Instant,allow_explicit_idle:bool)->Option<PhoneSettingRoute>{
        if self.preview || st.driver_binding_fault {return None;}
        outbound::phone_control_address(&st.phone_ip)?;
        // Explicit current ADB selection is an independent existing workflow.
        if st.phone_connected&&!st.serial.is_empty(){return Some(PhoneSettingRoute::VerifiedAdb);}
        if st.phone_connected||self.phone_session_uncertain(st,now){
            return self.measured_action_permit(st,now).map(PhoneSettingRoute::Measured);
        }
        // Only a new explicit target selection in this UI lifetime, never a
        // default, automatic target or stale persisted discovery selection.
        if allow_explicit_idle {
            let shared=lock_unpoisoned(&self.state);
            if self.explicit_idle_allowed_locked(st,&shared,now){return Some(PhoneSettingRoute::ExplicitIdle);}
        }
        None
    }

    fn send_phone_setting(&self,st:&AppState,command:&str,allow_explicit_idle:bool)->bool{
        match self.phone_setting_route(st,Instant::now(),allow_explicit_idle) {
            Some(PhoneSettingRoute::VerifiedAdb)=>{
                let shared=lock_unpoisoned(&self.state);
                if shared.driver_binding_fault||shared.driver_binding_revision!=st.driver_binding_revision
                    ||shared.adb_target!=st.adb_target{return false;}
                let Some(permit)=self.profile_session.binding_send_permit(shared.driver_binding_revision,Instant::now()) else{return false;};
                send_phone_cmd_guarded(&st.phone_ip,command,&permit);
            },
            Some(PhoneSettingRoute::ExplicitIdle)=>{
                // Recheck the real current revision before enqueue, while the
                // telemetry publisher cannot change the shared binding. An
                // already submitted explicit action is not recalled.
                let shared=lock_unpoisoned(&self.state);
                if !self.explicit_idle_allowed_locked(st,&shared,Instant::now()){return false;}
                let Some(permit)=self.profile_session.binding_send_permit(shared.driver_binding_revision,Instant::now()) else{return false;};
                send_phone_cmd_guarded(&st.phone_ip,command,&permit);
            }
            Some(PhoneSettingRoute::Measured(permit))=>send_phone_cmd_guarded(&st.phone_ip,command,&permit),
            None=>return false,
        }
        true // dispatch requested; not a delivery/application acknowledgement
    }

    fn measured_action_permit(&self,st:&AppState,now:Instant)->Option<profile_session::Permit>{
        if self.preview||!st.phone_connected{return None;}
        let deadline=measured_imu_deadline(st,now)?;
        self.profile_session.manual_permit(now)?.limited(deadline,now)
    }

    fn send_optical_draft(&self, st: &AppState, permit: &profile_session::Permit) {
        if st.driver_ok {
            send_udp_guarded(DRIVER_PORT, &format!("SET_IPD {:.4}", st.ipd_mm / 1000.0), permit);
            send_udp_guarded(DRIVER_PORT, &format!("SET_NECK_OFFSET {:.3}", st.neck_offset_cm / 100.0), permit);
        }
        if st.phone_connected {
            for command in saved_phone_commands(st).into_iter().take(7) { send_phone_cmd_guarded(&st.phone_ip, &command, permit); }
        }
    }

    fn begin_profile_action(&mut self, action: ProfileAction, draft: profile_store::Optics) {
        if self.preview || self.profile_work.is_some() { return; }
        let Some(permit) = self.profile_session.profile_permit(Instant::now()) else { return; };
        self.import_panel=None;self.profile_recipe.retire_undo();
        let (tx, rx) = std::sync::mpsc::channel();
        let launched = thread::Builder::new().name("vrfusion-profile".into()).spawn(move || {
            let perform = || -> Result<ProfileResult, profile_store::Error> {
                if !permit.valid_now() { return Err(profile_store::Error::Stale); }
                let base=config::local_profile_base().ok_or(profile_store::Error::Io)?;
                if !permit.valid_now() { return Err(profile_store::Error::Stale); }
                let root = private_profile_root(&base, matches!(action, ProfileAction::Create))?;
                let snapshot = profile_store::Snapshot::load(&root)?;
                if !permit.valid_now() { return Err(profile_store::Error::Stale); }
                let selection = permit.selection();
                match action {
                    ProfileAction::Load => Ok(ProfileResult::Draft(snapshot.selected(selection)?)),
                    ProfileAction::BrowseImports => Ok(ProfileResult::Imports(snapshot)),
                    ProfileAction::Create | ProfileAction::Overwrite => {
                        let intent = if matches!(action, ProfileAction::Create) { profile_store::Intent::Create } else { profile_store::Intent::Overwrite };
                        snapshot.prepare_save(selection, draft, intent)?.commit_with_deadline(permit.shared_selection(), permit.deadline())?;
                        Ok(ProfileResult::Saved)
                    }
                    ProfileAction::Rollback => {
                        let updated = snapshot.prepare_rollback(selection)?.commit_with_deadline(permit.shared_selection(), permit.deadline())?;
                        Ok(ProfileResult::Draft(updated.selected(selection)?))
                    }
                }
            };
            let result = perform();
            let _ = tx.send(ProfileCompletion { permit, result });
        });
        if launched.is_ok() { self.profile_work=Some(rx); self.profile_feedback=Some(Text::ProfileWorking); }
        else { self.profile_feedback=Some(Text::ProfileUnavailable); }
    }

    fn poll_profile_action(&mut self, st: &mut AppState) {
        if self.import_panel.as_ref().is_some_and(|panel| !self.profile_session.profile_permit(Instant::now()).is_some_and(|active|panel.current(&active,Instant::now()))) {
            self.import_panel=None; self.profile_feedback=Some(Text::ProfileStale);
        }
        let Some(rx) = &self.profile_work else { return; };
        match rx.try_recv() {
            Ok(done) => {
                self.profile_work=None;
                let active=self.profile_session.profile_permit(Instant::now());
                if !done.permit.valid_now() || !active.is_some_and(|permit|permit.send_permit().same_epoch(&done.permit.send_permit())) { self.profile_feedback=Some(Text::ProfileStale); return; }
                self.profile_feedback=Some(match done.result {
                    Ok(ProfileResult::Draft(values)) => {
                        self.optics_pending=OpticsPending::default();
                        set_state_optics(st,values);
                        set_state_optics(&mut lock_unpoisoned(&self.state),values);
                        Text::ProfileDraftLoaded
                    }
                    Ok(ProfileResult::Saved) => Text::ProfileSaved,
                    Ok(ProfileResult::Imported) => Text::ProfileImported,
                    Ok(ProfileResult::Imports(catalog)) => {
                        let sources=catalog.import_sources(done.permit.selection());
                        if sources.is_empty() {Text::ProfileNoImportSources} else {
                            self.import_panel=Some(ImportPanel {permit:done.permit,catalog,sources,chosen:0,preview:None,expires:Instant::now()+IMPORT_PREVIEW_TTL});
                            Text::ProfileChooseImport
                        }
                    }
                    Err(profile_store::Error::Stale)=>Text::ProfileStale,
                    Err(profile_store::Error::Missing)=>Text::ProfileMissing,
                    Err(_)=>Text::ProfileUnavailable,
                });
            }
            Err(TryRecvError::Disconnected) => { self.profile_work=None; self.profile_feedback=Some(Text::ProfileUnavailable); }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn confirm_profile_import(&mut self, mut panel:ImportPanel) {
        if self.preview || self.profile_work.is_some() {return;}
        let now=Instant::now();
        let Some(active)=self.profile_session.profile_permit(now) else {self.profile_feedback=Some(Text::ProfileStale);return;};
        if !panel.current(&active,now) { self.profile_feedback=Some(Text::ProfileStale);return; }
        let Some(preview)=panel.preview.take() else { return; };
        if preview.pending.selection()!=active.selection() {self.profile_feedback=Some(Text::ProfileStale);return;}
        let deadline=active.deadline().min(panel.expires);
        let (tx,rx)=std::sync::mpsc::channel();
        let launched=thread::Builder::new().name("vrfusion-profile-import".into()).spawn(move|| {
            let result=if active.valid_now() && Instant::now()<deadline {
                preview.pending.commit_with_deadline(active.shared_selection(),deadline).map(|_|ProfileResult::Imported)
            } else {Err(profile_store::Error::Stale)};
            let _=tx.send(ProfileCompletion {permit:active,result});
        });
        if launched.is_ok(){self.profile_work=Some(rx);self.profile_feedback=Some(Text::ProfileWorking);} else {self.profile_feedback=Some(Text::ProfileUnavailable);}
    }

    fn accept_portable_recipe(&mut self,st:&mut AppState,confirmed:profile_recipe::Confirmed)->bool{
        if self.preview||self.tab!=Tab::Optics||self.profile_work.is_some()||self.import_panel.is_some()
            ||self.starting.is_some()||self.stopping.is_some()||self.update_probe.installing(){return false;}
        let mut shared=lock_unpoisoned(&self.state);
        let now=Instant::now();let Some(permit)=self.profile_session.profile_permit(now)else{return false;};
        let before=state_optics(st);
        let raw_before=profile_recipe::Draft::capture(st);
        if shared.driver_binding_revision!=st.driver_binding_revision||profile_recipe::Draft::capture(&shared)!=raw_before||!confirmed.matches(&permit,before,now){return false;}
        // Exact same side-effect-free draft load as the existing saved-profile
        // load path. No queued apply, persistence, network or device command.
        self.optics_pending=OpticsPending::default();
        let values=confirmed.values.after;
        if confirmed.values.phone_only {
            // Preserve even noncanonical precision in the three absent fields.
            let update=|target:&mut AppState|{
                target.lens_scale=values.scale_x100 as f32/100.0;
                target.offset_y=values.y as i32;
                target.divider_px=values.divider as i32;
                target.hud_scale=values.hud_x100 as f32/100.0;
            };
            update(st);update(&mut shared);
        } else {
            set_state_optics(st,values);set_state_optics(&mut shared,values);
        }
        self.profile_recipe.remember_undo(&permit,raw_before,profile_recipe::Draft::capture(st),st.driver_binding_revision,now);
        true
    }

    fn accept_manual_appkey_draft(&mut self,st:&mut AppState)->bool{
        if self.preview||self.tab!=Tab::Optics||self.profile_work.is_some()||self.import_panel.is_some()
            ||self.profile_recipe.is_open()||self.pending_start_save.is_some()||self.starting.is_some()||self.stopping.is_some()
            ||self.retry_stop_after_start||self.update_probe.installing(){
            self.appkey_advisory.cancel_load_review();return false;
        }
        let mut shared=lock_unpoisoned(&self.state);
        let now=Instant::now();
        let base=profile_recipe::Draft::capture(st);
        if shared.driver_binding_revision!=st.driver_binding_revision||profile_recipe::Draft::capture(&shared)!=base {
            self.appkey_advisory.cancel_load_review();return false;
        }
        let Some(permit)=self.profile_session.profile_permit(now)else{self.appkey_advisory.cancel_load_review();return false;};
        let Some(d)=self.appkey_advisory.take_load_review(&permit,base,st.driver_binding_revision,now)else{return false;};
        let update=|target:&mut AppState|{
            if let Some(v)=d.view_scale_x100{target.lens_scale=f32::from(v)/100.;}
            if let Some(v)=d.vertical_offset{target.offset_y=i32::from(v);}
            if let Some(v)=d.hud_scale_x100{target.hud_scale=f32::from(v)/100.;}
        };
        // Same draft-only path as portable recipes. Preserve all absent fields
        // bit-exactly, cancel stale queued edits, and reuse the one-shot Undo.
        self.optics_pending=OpticsPending::default();
        update(st);update(&mut shared);
        self.profile_recipe.remember_undo(&permit,base,profile_recipe::Draft::capture(st),st.driver_binding_revision,now);
        true
    }

    fn undo_portable_recipe(&mut self,st:&mut AppState)->bool{
        if self.preview||self.tab!=Tab::Optics||self.profile_work.is_some()||self.import_panel.is_some()
            ||self.starting.is_some()||self.stopping.is_some()||self.retry_stop_after_start||self.update_probe.installing(){
            self.profile_recipe.retire_undo();return false;
        }
        let mut shared=lock_unpoisoned(&self.state);
        let now=Instant::now();
        let base=profile_recipe::Draft::capture(st);
        if shared.driver_binding_revision!=st.driver_binding_revision||profile_recipe::Draft::capture(&shared)!=base {
            self.profile_recipe.retire_undo();return false;
        }
        let Some(permit)=self.profile_session.profile_permit(now) else{self.profile_recipe.retire_undo();return false;};
        let Some(before)=self.profile_recipe.take_undo(&permit,base,st.driver_binding_revision,now) else{return false;};
        self.optics_pending=OpticsPending::default();
        before.restore(st);before.restore(&mut shared);
        true
    }

    fn show_import_values(ui:&mut egui::Ui, values:profile_store::Optics,en:bool) {
        for (label,value) in [
            (Text::InterpupillaryDistanceIPDMm,format!("{:.1}",values.ipd_mm_x10 as f32/10.0)),
            (Text::HeadNeckPivotOffsetCm,format!("{:.1}",values.neck_cm_x10 as f32/10.0)),
            (Text::LensImageScale,format!("{:.2}",values.scale_x100 as f32/100.0)),
            (Text::VerticalOffsetPx,values.y.to_string()), (Text::CenterDividerWidthPx,values.divider.to_string()),
            (Text::PhoneIPDShiftPx,values.ipd_shift.to_string()), (Text::PhoneHUDScale,format!("{:.2}",values.hud_x100 as f32/100.0)),
            (Text::ProfileFlip,if values.flip {Text::ON.get(en)} else {Text::OFF.get(en)}.into()),
            (Text::ProfileRoll,if values.roll {Text::ON.get(en)} else {Text::OFF.get(en)}.into()),
        ] {Self::help(ui,&format!("{}: {}",label.get(en),value));}
    }

    fn draw_import_panel(&mut self,ui:&mut egui::Ui,en:bool) {
        let Some(mut panel)=self.import_panel.take() else {return;};
        let now=Instant::now();
        let Some(active)=self.profile_session.profile_permit(now) else {self.profile_feedback=Some(Text::ProfileStale);return;};
        if !panel.current(&active,now) {self.profile_feedback=Some(Text::ProfileStale);return;}
        ui.separator(); Self::help(ui,Text::ProfileImportHelp.get(en));
        let selected_source=panel.sources.get(panel.chosen).map(|pair|format!("#{}: {}",panel.chosen+1,pair.profile_slug())).unwrap_or_default();
        let old_index=panel.chosen;
        egui::ComboBox::from_id_salt("optical-import-source").selected_text(selected_source).show_ui(ui,|ui| {
            for (index,pair) in panel.sources.iter().enumerate(){ui.selectable_value(&mut panel.chosen,index,format!("#{}: {}",index+1,pair.profile_slug()));}
        });
        if old_index!=panel.chosen {panel.preview=None;}
        Self::help(ui,&format!("{}: {}",Text::ProfileImportDestination.get(en),self.profile_slug));
        let exists=panel.catalog.selected(active.selection()).is_ok();
        let mut cancel=false; let mut confirm=false;
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(!exists,egui::Button::new(Text::ProfilePreviewCreate.get(en))).clicked(){if panel.build_preview(&active,profile_store::Intent::Create,Instant::now()).is_err(){self.profile_feedback=Some(Text::ProfileUnavailable);}}
            if ui.add_enabled(exists,egui::Button::new(Text::ProfilePreviewOverwrite.get(en))).clicked(){if panel.build_preview(&active,profile_store::Intent::Overwrite,Instant::now()).is_err(){self.profile_feedback=Some(Text::ProfileUnavailable);}}
            if ui.button(Text::ProfileCancelImport.get(en)).clicked(){cancel=true;}
        });
        if let Some(preview)=&panel.preview {
            Self::help(ui,if matches!(preview.intent,profile_store::Intent::Create){Text::ProfilePreviewCreate.get(en)} else {Text::ProfilePreviewOverwrite.get(en)});
            if let Some(prior)=preview.prior {Self::help(ui,Text::ProfileExistingValues.get(en));Self::show_import_values(ui,prior,en);}
            Self::help(ui,Text::ProfileSourceValues.get(en)); Self::show_import_values(ui,preview.values,en);
            if ui.button(Text::ProfileConfirmImport.get(en)).clicked(){confirm=true;}
        }
        if cancel {self.profile_feedback=None;return;}
        if confirm {self.confirm_profile_import(panel);} else {self.import_panel=Some(panel);}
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
        if self.config_writer.as_ref().and_then(|w|w.submit(ConfigKind::Ui,ui_json_with_legacy(&snapshot,self.legacy_optics))).is_none() {
            lock_unpoisoned(&self.state).ui_cfg_save_failed=true;
            self.record_config_retry(ConfigKind::Ui,false,Instant::now());
        }
    }

    fn save_ui_cfg_now(&mut self, st: &AppState) {
        if self.preview { return; }
        self.ui_cfg_dirty=false; self.ui_cfg_dirty_at=None;
        if self.config_writer.as_ref().and_then(|w|w.submit(ConfigKind::Ui,ui_json_with_legacy(st,self.legacy_optics))).is_none() {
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

    fn retire_audio_clock(&mut self){
        self.audio_clock_next=None;
        if let Some((_,intent))=&mut self.pending_start_save{intent.audio_clock=None;}
        self.audio_clock_run=None;
        if let Some(owner)=self.owned_stages.as_ref(){owner.retire_audio_clock();}
    }

    fn audio_clock_scope_now(&self,helper_ready:bool)->Option<(AudioClockScope,AppState,Instant)>{
        if self.preview||self.lan_scan.is_some()||self.audio_scan.is_some()||self.audio_scan_error.is_some()
            ||self.phone_hdr_probe.temporary_forward_uncertain(){return None;}
        let status=self.adb_auto.as_ref()?.status();
        let (raw,now)={let shared=lock_unpoisoned(&self.state);(shared.clone(),Instant::now())};
        if self.adb_target.trim()!=raw.adb_target{return None;}
        let mut frame=raw.clone();
        let status=apply_adb_snapshot(&mut frame,status,false);
        let scope=exact_audio_clock_scope(&frame,&status,&self.audio_preferences.draft,&self.audio_endpoints,helper_ready,self.audio_scanned)?;
        Some((scope,raw,now))
    }

    fn audio_clock_candidate(&self)->Option<AudioClockConsent>{
        if self.update_probe.installing(){return None;}
        let (scope,raw,now)=self.audio_clock_scope_now(self.audio_helper_present)?;
        if self.phone_session_uncertain(&raw,now)||!audio_clock_idle(&raw,now)||raw.driver_binding_revision==u64::MAX
            ||self.profile_binding_revision!=raw.driver_binding_revision{return None;}
        let deadline=self.phone_hdr_probe.audio_clock_evidence_deadline(&scope.key,now)?
            .min(now.checked_add(Duration::from_secs(30))?);
        Some(AudioClockConsent{scope,idle_revision:raw.driver_binding_revision,issued:now,deadline})
    }

    fn take_audio_clock_for_start(&mut self,serial:&Option<String>,ip:&Option<String>,audio:&audio_ui::Selection)->Option<AudioClockConsent>{
        let consent=self.audio_clock_next.take()?;
        let helper_ready=self.audio_helper_present&&audio_ui::helper_path(Path::new(&self.root_dir)).is_file();
        let (scope,raw,now)=self.audio_clock_scope_now(helper_ready)?;
        (consent.matches_start(&scope,&raw,now,serial,ip,audio)&&!self.phone_session_uncertain(&raw,now)
            &&self.phone_hdr_probe.audio_clock_evidence_deadline(&scope.key,now).is_some()).then_some(consent)
    }

    fn audio_clock_dispatch(&self,consent:AudioClockConsent,intent:&PendingStartSave)->Option<AudioClockRun>{
        // A save completion is asynchronous. Re-read the current exact ADB
        // selection, endpoint and raw binding revision at dispatch; do not
        // extend the captured idle capability deadline after probe reset.
        if self.update_probe.installing(){return None;}
        let helper_ready=self.audio_helper_present&&audio_ui::helper_path(Path::new(&self.root_dir)).is_file();
        let (scope,raw,now)=self.audio_clock_scope_now(helper_ready)?;
        let shared=lock_unpoisoned(&self.state);
        let checked_at=Instant::now();
        if raw.driver_binding_revision!=shared.driver_binding_revision||raw.adb_target!=shared.adb_target
            ||raw.lan_selection!=shared.lan_selection||checked_at<now
            ||!consent.matches_start(&scope,&shared,checked_at,&intent.serial,&intent.ip,&intent.audio)
            ||self.phone_session_uncertain(&shared,checked_at){return None;}
        Some(AudioClockRun{scope,idle_revision:consent.idle_revision,binding:None,last_now:checked_at,retired:false})
    }

    fn reconcile_audio_clock(&mut self,closing:bool,update_busy:bool){
        if closing||self.preview||update_busy||self.stopping.is_some()||self.retry_stop_after_start{
            self.retire_audio_clock();return;
        }
        if self.audio_clock_next.is_none()&&self.audio_clock_run.is_none()
            &&!self.pending_start_save.as_ref().is_some_and(|(_,intent)|intent.audio_clock.is_some()){return;}
        let Some((scope,raw,now))=self.audio_clock_scope_now(self.audio_helper_present)else{
            self.retire_audio_clock();return;
        };
        if self.audio_clock_next.as_ref().is_some_and(|c|!c.current(&scope,&raw,now)
            ||self.phone_hdr_probe.audio_clock_evidence_deadline(&scope.key,now).is_none()){self.audio_clock_next=None;}
        if let Some((_,intent))=&mut self.pending_start_save{
            if intent.audio_clock.as_ref().is_some_and(|c|!c.current(&scope,&raw,now)){intent.audio_clock=None;}
        }
        if self.audio_clock_run.as_mut().is_some_and(|run|run.observe(&scope,&raw,now)==AudioClockRoute::Retire){
            self.retire_audio_clock();
        }
    }

    fn current_audio_clock_counts(&mut self)->Option<stage_telemetry::AudioClockCounts>{
        if self.preview||self.update_probe.installing()||self.starting.is_some()||self.stopping.is_some()
            ||self.pending_start_save.is_some()||self.retry_stop_after_start
            ||!decoder_owner_active(self.session_outcome.as_ref(),self.owned_stages.as_ref()){return None;}
        let Some((scope,raw,_))=self.audio_clock_scope_now(self.audio_helper_present)else{
            self.retire_audio_clock();return None;
        };
        let (route,counts)={
            let shared=lock_unpoisoned(&self.state);
            let now=Instant::now();
            let route=if raw.driver_binding_revision!=shared.driver_binding_revision||raw.adb_target!=shared.adb_target
                ||raw.lan_selection!=shared.lan_selection{AudioClockRoute::Retire}
                else{self.audio_clock_run.as_mut()?.observe(&scope,&shared,now)};
            let counts=if route==AudioClockRoute::Current{self.owned_stages.as_ref()?.audio_clock_snapshot()}else{None};
            (route,counts)
        };
        if route==AudioClockRoute::Retire{self.retire_audio_clock();}
        counts
    }

    fn report_start_profile_unconfirmed(&mut self) {
        self.pending_start_save=None;
        self.start_profile_unconfirmed=true;
        self.session_outcome=None;
    }

    fn queue_start_save(&mut self, codec: &str, bitrate: i32, fps: f64, intent: PendingStartSave) {
        if !intent.current(Instant::now()) {self.report_start_profile_unconfirmed();return;}
        self.lan_route_prep.clear();self.retire_audio_clock();
        self.grip_preview.clear();
        self.floor_fit_manual.clear();self.floor_gravity_manual.clear();
        self.sole_fit_manual.clear();
        self.twist_fit_manual.clear();
        self.lens_fit_manual.clear();self.neck_fit_manual.clear();
        self.diagnostic_history.reset_scope(Instant::now());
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

    fn expire_start_save(&mut self,now:Instant) {
        if self.pending_start_save.as_ref().is_some_and(|(_,intent)|!intent.current(now)) {
            // A late successful write may still save preferences; it never grants
            // permission to launch the prior request.
            self.report_start_profile_unconfirmed();
        }
    }

    fn poll_config_results(&mut self, closing: bool) {
        if closing { self.pending_start_save=None; }
        else {self.expire_start_save(Instant::now());}
        let Some(writer)=self.config_writer.as_ref() else { return; };
        let superseded=self.pending_start_save.as_ref().is_some_and(|(ticket,_)|!writer.is_latest(ConfigKind::Stream,*ticket));
        let completions=writer.completions();
        if superseded { self.report_start_profile_unconfirmed(); }
        for done in completions.into_iter().flatten() {
            if done.kind==ConfigKind::Presets {self.stream_presets.complete(done);continue;}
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
                    ConfigKind::Presets=>{}, // handled by the preset panel above
                    ConfigKind::Window=>{
                        state.win_cfg_save_failed=!done.success;
                        if !done.success { self.last_win_sig.clear(); }
                    },
                }
            }
            self.expire_start_save(Instant::now());
            let matching_failure=done.kind==ConfigKind::Stream && !done.success &&
                self.pending_start_save.as_ref().is_some_and(|(ticket,_)|*ticket==done.ticket);
            let resolved=resolve_start(&mut self.pending_start_save,done);
            if matching_failure { self.report_start_profile_unconfirmed(); }
            if let Some(mut intent)=resolved {
                if !intent.current(Instant::now()){self.report_start_profile_unconfirmed();continue;}
                self.manual_wifi_start=intent.manual_wifi_start;
                self.session_outcome=None;
                self.pending_audio=Some(intent.audio.clone());
                let clock_run=intent.audio_clock.take().and_then(|consent|self.audio_clock_dispatch(consent,&intent));
                self.retire_audio_clock(); // exact prior owner, before replacement
                let request_clock=clock_run.is_some();
                self.audio_clock_run=clock_run;
                let stages=stage_telemetry::Session::default();
                self.diagnostic_history.reset_scope(Instant::now());
                self.owned_stages=Some(stages.clone());
                if intent.exclusive_primary.is_some(){self.exclusive_handoff.begin(stages.clone());}
                else{self.exclusive_handoff=exclusive_retirement::Handoff::default();}
                self.owned_decoder=Some(decoder_activity::Owner::new(Instant::now()));
                self.starting=Some(if let Some(slot)=intent.view_menu_slot{
                    session_control::run_owned_view_menu_start(PathBuf::from(&self.root_dir),intent.serial,intent.ip,intent.audio,stages,request_clock,slot,intent.view_menu_reading,intent.companion)
                }else if let Some(codec)=intent.exclusive_primary{
                    session_control::run_owned_exclusive_primary_start(PathBuf::from(&self.root_dir),intent.serial,intent.ip,intent.audio,stages,codec)
                }else if intent.hdr_pip{
                    session_control::run_owned_hdr_pip_start(PathBuf::from(&self.root_dir),intent.serial,intent.ip,intent.audio,stages,request_clock)
                }else{session_control::run_owned_start_with_mode(PathBuf::from(&self.root_dir),intent.serial,intent.ip,intent.audio,stages,request_clock,intent.contrast_percent,intent.center_qp,intent.direct_lan)});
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
            || st.driver_sample.is_some_and(|sample|sample.imu_is_current(now)) || current_driver_binding(st, now).is_some() || driver_binding_receipt_in_future(st, now) || st.driver_binding_fault
            || self.session_outcome.as_ref().is_some_and(|o| o.operation == Operation::Start
                && matches!(o.status, SessionStatus::Started | SessionStatus::AlreadyRunning | SessionStatus::TimedOut | SessionStatus::OwnerUnobserved))
    }

    fn adb_inventory_allowed(&self,ctx:&egui::Context,closing:bool,update_busy:bool,now:Instant)->bool {
        !closing && !self.preview && self.tab==Tab::Dashboard && ctx.input(|i|i.focused)
            && !update_busy && !self.update_probe.installing() && !self.h2_preview.busy()
            && self.adb_auto.is_some() && self.lan_scan.is_none()
            && !self.selection_locked(&lock_unpoisoned(&self.state),now)
    }

    fn set_adb_target(&mut self) {
        if self.selection_locked(&lock_unpoisoned(&self.state), Instant::now()) { return; }
        if self.adb_auto.is_none() { return; }
        self.adb_inventory.clear();
        let draft = self.adb_target.trim();
        let target = if draft.is_empty() {
            String::new()
        } else if let Some((target, _)) = exact_adb_target(draft) {
            target
        } else {
            lock_unpoisoned(&self.state).last_log = Some(Notice::Message(Text::InvalidAddressOrUSBSerial));
            return;
        };
        self.diagnostic_history.reset_scope(Instant::now());
        self.retire_audio_clock();
        self.lan_route_prep.clear();
        self.h2_preview.reconcile(None); // retire the old preview before publishing a new selection
        self.profile_session.revoke(); // fence queued commands before publishing target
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
        self.explicit_phone_settings_target=self.mint_explicit_idle_token(&target);
        self.adb_target = target.clone();
        self.lan_verify_until = None;
        self.lan_idle_key=None;
        self.lan_next_probe_at=None;
        self.phone_hdr_probe.clear_selection();
        self.revoke_optics();
        if self.lan_scan.take().is_some() {
            self.lan_scanned=true;
            self.lan_error=Some(lan_discovery::ScanError::Cancelled);
        }
        if let Some(worker)=&self.adb_auto { worker.set_target(&target); worker.retry_now(); }
    }

    fn select_discovered_phone(&mut self, phone: &lan_discovery::Phone) {
        let now=Instant::now();
        if self.selection_locked(&lock_unpoisoned(&self.state), now)
            || !lan_discovery::result_selectable(phone,&self.lan_phones,self.lan_results_until,now) {return;}
        self.diagnostic_history.reset_scope(Instant::now());
        self.retire_audio_clock();
        self.lan_route_prep.clear();
        self.h2_preview.reconcile(None); // retire the old preview before publishing a new selection
        self.profile_session.revoke(); // fence queued commands before publishing target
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
        self.explicit_phone_settings_target=self.mint_explicit_idle_token(&target);
        self.adb_target = target;
        self.lan_verify_until = None;
        self.lan_idle_key=None;
        self.lan_next_probe_at=None;
        self.phone_hdr_probe.clear_selection();
        self.revoke_optics();
        // A discovered IP is only a saved/selected target. Do not connect
        // or pair ADB until an explicit Start/Enable ADB action.
        if let Some(worker) = &self.adb_auto { worker.set_target(""); }
    }

    fn lan_route_prep_scope(&self,focused:bool,now:Instant)->Option<Ipv4Addr>{
        if self.preview||!focused||self.tab!=Tab::Dashboard||self.update_probe.installing()||self.lan_scan.is_some()||self.h2_preview.busy(){return None;}
        let st=lock_unpoisoned(&self.state);
        if self.selection_locked(&st,now)||!st.lan_selection||st.adb_target!=self.adb_target{return None;}
        st.adb_target.parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_private)
    }

    fn draw_lan_discovery(&mut self, ui: &mut egui::Ui, st: &AppState, en: bool, locked: bool, idle_caps_possible: bool, closing:bool) {
        ui.separator();
        ui.label(egui::RichText::new(Text::LanDiscoveryTitle.get(en)).strong());
        Self::help(ui, Text::LanDiscoveryHelp.get(en));
        if locked && !self.preview { Self::help(ui, Text::LanSelectionLocked.get(en)); }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!locked && self.lan_scan.is_none(), egui::Button::new(Text::LanDiscover.get(en))).clicked() {
                self.lan_route_prep.clear();self.lan_phones.clear();self.lan_results_until=None;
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
                Some(lan_discovery::ScanError::Expired) => Text::LanScanExpired,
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
                        let selectable=lan_discovery::result_selectable(&phone,&self.lan_phones,self.lan_results_until,Instant::now());
                        if ui.add_enabled(!locked && !chosen && selectable, egui::Button::new(if chosen {
                            Text::LanSelected.get(en)
                        } else { Text::LanSelectPhone.get(en) })).clicked() {
                            self.select_discovered_phone(&phone);
                        }
                    });
                    if phone.route_ambiguous {Self::help(ui,Text::LanAmbiguousRoute.get(en));}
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
        if st.lan_selection {
            let scope=self.lan_route_prep_scope(!closing&&ui.ctx().input(|i|i.focused),Instant::now());
            self.lan_route_prep.ui(ui,scope,en);
        }
    }

    fn poll_operation(slot: &mut Option<Receiver<Outcome>>, operation: Operation) -> Option<Outcome> {
        let result = slot.as_ref()?.try_recv();
        match result {
            Ok(outcome) => { *slot = None; Some(outcome) }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                Some(Outcome { operation, status: SessionStatus::Failed, detail: String::new(),diagnostic:Some(diagnostic::Code::Unknown) })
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
            (_, SessionStatus::Ended) => (Text::OwnedLauncherEnded.get(en),Self::MUTED),
            (_, SessionStatus::EndedWithError) => (Text::OwnedLauncherEndedWithError.get(en),Self::ALERT),
            (_, SessionStatus::OwnerUnobserved) => (Text::OwnedLauncherExitUnknown.get(en),Self::AMBER),
            (Operation::Stop, SessionStatus::TimedOut) => (Text::StopNotConfirmed.get(en), Self::AMBER),
            (Operation::Start, SessionStatus::TimedOut) => (Text::StartNotConfirmed.get(en), Self::AMBER),
            (Operation::Stop, SessionStatus::Failed) => (Text::StopFailed.get(en), Self::ALERT),
            (Operation::Start, SessionStatus::Failed) => (Text::StartFailed.get(en), Self::ALERT),
        }
    }

    fn start_troubleshooting(&self, ui:&mut egui::Ui, en:bool, closing:bool){
        if self.preview||closing{return;}
        if self.pending_start_save.is_some()||self.starting.is_some()||self.stopping.is_some()||self.retry_stop_after_start {
            Self::card(ui,Text::TroubleshootingTitle.get(en),|ui|{
                Self::help(ui,Text::TroubleshootingPending.get(en));
            });
            ui.add_space(6.0);
            return;
        }
        let Some(outcome)=self.session_outcome.as_ref()else{return;};
        if outcome.operation!=Operation::Start||
            !matches!(outcome.status,SessionStatus::Failed|SessionStatus::EndedWithError){return;}
        // A generic UI/Stop timeout can also carry ACK_TIMEOUT. Only a
        // terminal Start failure carries evidence of the launcher's binding attempt.
        use diagnostic::Code;
        let Some(code)=outcome.diagnostic else{return;};
        let (observed,unknown,check)=match code{
            Code::AckTimeout=>(Text::TroubleshootingAckObserved,Text::TroubleshootingAckUnknown,Text::TroubleshootingAckCheck),
            Code::ResourceBusy=>(Text::TroubleshootingBusyObserved,Text::TroubleshootingBusyUnknown,Text::TroubleshootingBusyCheck),
            Code::AdbSelectedUnavailable=>(Text::TroubleshootingAdbMissingObserved,Text::TroubleshootingAdbMissingUnknown,Text::TroubleshootingAdbMissingCheck),
            Code::AdbSelectionAmbiguous=>(Text::TroubleshootingAdbAmbiguousObserved,Text::TroubleshootingAdbAmbiguousUnknown,Text::TroubleshootingAdbAmbiguousCheck),
            Code::WindowsSleepBias=>(Text::TroubleshootingSleepBiasObserved,Text::TroubleshootingSleepBiasUnknown,Text::TroubleshootingSleepBiasCheck),
            Code::WindowsPowerClockUnknown=>(Text::TroubleshootingPowerClockObserved,Text::TroubleshootingPowerClockUnknown,Text::TroubleshootingPowerClockCheck),
            Code::DirectLanUnavailable=>(Text::TroubleshootingDirectLanObserved,Text::TroubleshootingDirectLanUnknown,Text::TroubleshootingDirectLanCheck),
            Code::VideoPeerReadyRejected=>(Text::TroubleshootingPeerRejectedObserved,Text::TroubleshootingPeerRejectedUnknown,Text::TroubleshootingPeerRejectedCheck),
            Code::VideoPeerReadyTimeout=>(Text::TroubleshootingPeerTimeoutObserved,Text::TroubleshootingPeerTimeoutUnknown,Text::TroubleshootingPeerTimeoutCheck),
            _=>return,
        };
        Self::card(ui,Text::TroubleshootingTitle.get(en),|ui|{
            ui.label(egui::RichText::new(Text::TroubleshootingLastFailure.get(en)).color(Self::AMBER));
            ui.label(egui::RichText::new(format!("{} [{}:{}]",code.label(en),code.symbol(),code.id())).strong());
            for (label,body) in [
                (Text::TroubleshootingObserved,observed),
                (Text::TroubleshootingUnknown,unknown),
                (Text::TroubleshootingManualCheck,check),
            ]{
                ui.label(egui::RichText::new(label.get(en)).strong());
                Self::help(ui,body.get(en));
            }
        });
        ui.add_space(6.0);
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

    fn stick_active(&self)->bool {
        matches!(self.stick_wizard.stage(),stick_calibration::WizardStage::Capturing(_)|stick_calibration::WizardStage::Ready)
    }

    fn cancel_stick(&mut self){
        if self.stick_active(){self.stick_wizard.cancel();}
    }

    // Take the clock under the shared-state lock; do not hold it across the
    // XInput call. Neither a retained frame nor a missing driver sample is
    // evidence of an idle session. No additional poll is performed here.
    fn stick_scope_context(&self,st:&AppState,sample:Option<&pad_route::Sample>,enabled:bool,
        clock:impl FnOnce()->Instant)->(Instant,Option<StickScope>){
        let shared=lock_unpoisoned(&self.state);
        let at=clock();
        let scope=(||{
            // A current explicit unbound observation is stronger than absence
            // of a known active peer. Missing/reused stale binding is unknown.
            let unbound=|state:&AppState|state.driver_binding.is_some_and(|(received,ip)|
                ip.is_none()&&at.checked_duration_since(received).is_some_and(|age|age<Duration::from_secs(2)));
            if !enabled||self.preview||self.tab!=Tab::Controller||self.update_probe.installing()
                ||!st.driver_ok||!shared.driver_ok||!st.driver_sample.is_some_and(|s|s.is_current(at))
                ||!shared.driver_sample.is_some_and(|s|s.is_current(at))
                ||!unbound(st)||!unbound(&shared)
                ||st.xinput_slot!=shared.xinput_slot||st.driver_binding_revision!=shared.driver_binding_revision
                ||self.phone_session_uncertain(st,at)||self.phone_session_uncertain(&shared,at)
                ||self.binding_vr_action.is_some()||self.binding_vr_axis.is_some()||self.binding_route.is_some()
                ||self.pad_map_work.is_some(){return None;}
            let route=sample.filter(|s|s.current(at,st.xinput_slot))?;
            Some(StickScope{route:route.key.clone(),binding_revision:shared.driver_binding_revision,requested:st.xinput_slot})
        })();
        (at,scope)
    }

    // Ordinary preview keeps its old behavior. The diagnostic only consumes a
    // single successful native result fenced by matching observed pre/post
    // route and session state. The clock closure is injectable for offline tests.
    fn poll_controller_pad(&self,st:&AppState,sample:Option<&pad_route::Sample>,driver_current:bool,
        poll_fast:bool,wizard_enabled:bool,poll:impl FnMut(i32)->Option<xinput::LocalPad>,
        mut clock:impl FnMut()->Instant)->StickPoll{
        let (before,before_scope)=self.stick_scope_context(st,sample,wizard_enabled,&mut clock);
        let raw=pad_route::poll_selected_raw(driver_current,poll_fast,st.xinput_slot,sample,before,poll);
        // Record the actual local receipt before waiting for the shared-state
        // mutex. A later validation delay must not shorten a sample gap.
        let at=clock();
        let (checked_at,after_scope)=self.stick_scope_context(st,sample,wizard_enabled,&mut clock);
        let scope=if stick_calibration::observation_window_current(before,at,checked_at)&&before_scope==after_scope&&raw.as_ref().is_some_and(|value|
            pad_route::proven_raw(driver_current,st.xinput_slot,sample,checked_at,value)){after_scope}else{None};
        StickPoll{raw,scope,started_at:before,at,checked_at}
    }

    fn stick_time_ms(&self,at:Instant)->Option<u64>{
        u64::try_from(at.checked_duration_since(self.stick_clock_origin)?.as_millis()).ok()?.checked_add(1)
    }

    fn stick_raw(raw:&xinput::LocalPad,stick:stick_calibration::Stick)->stick_calibration::RawPoint{
        let [x,y]=match stick {stick_calibration::Stick::Left=>raw.left,stick_calibration::Stick::Right=>raw.right};
        stick_calibration::RawPoint{x:i32::from(x),y:i32::from(y)}
    }

    fn tick_stick_capture(&mut self,st:&AppState,sample:Option<&pad_route::Sample>,poll:&mut StickPoll,
        enabled:bool,clock:impl FnOnce()->Instant){
        if !self.stick_active(){return;}
        // Mapping cancellation/ACK processing and ordinary route checks may
        // have seen new evidence since native receipt. Recheck before adoption
        // but never stamp the old raw point with a later time.
        let (_,scope)=self.stick_click_scope(st,sample,poll,enabled,clock);
        poll.scope=scope;
        let Some(ms)=self.stick_time_ms(poll.at) else{self.cancel_stick();return;};
        let scope=poll.scope.as_ref().filter(|_|poll.raw.is_some());
        // Reconcile on every observed frame, including frames faster than the
        // sampling interval. A missed read/unsafe scope retires the trace.
        if self.stick_wizard.due(scope,ms){
            if let (Some(raw),Some(stick))=(poll.raw.as_ref(),self.stick_wizard.selected_stick()){
                self.stick_wizard.observe(scope,ms,Self::stick_raw(raw,stick));
            }
        }
    }

    fn stick_click_scope(&self,st:&AppState,sample:Option<&pad_route::Sample>,poll:&StickPoll,
        enabled:bool,clock:impl FnOnce()->Instant)->(Instant,Option<StickScope>){
        let (at,scope)=self.stick_scope_context(st,sample,enabled,clock);
        let scope=if at>=poll.checked_at&&stick_calibration::observation_window_current(poll.started_at,poll.at,at)
            &&scope==poll.scope&&poll.raw.as_ref().is_some_and(|raw|
            pad_route::proven_raw(true,st.xinput_slot,sample,at,raw)){scope}else{None};
        (at,scope)
    }

    fn start_stick_capture(&mut self,st:&AppState,sample:Option<&pad_route::Sample>,poll:&StickPoll,
        enabled:bool,stick:stick_calibration::Stick,clock:impl FnOnce()->Instant)->bool{
        if self.stick_active(){return false;}
        let (at,scope)=self.stick_click_scope(st,sample,poll,enabled,clock);
        let Some(ms)=self.stick_time_ms(at) else{return false;};
        if scope.is_none(){return false;}
        // This frame's raw observation predates consent; it is not appended.
        self.stick_wizard.start(scope,stick,ms)
    }

    fn stick_preview_at(&mut self,st:&AppState,sample:Option<&pad_route::Sample>,poll:&StickPoll,
        enabled:bool,clock:impl FnOnce()->Instant)->Option<(stick_calibration::Candidate,stick_calibration::RawPoint,stick_calibration::Point)>{
        let (at,scope)=self.stick_click_scope(st,sample,poll,enabled,clock);
        let Some(ms)=self.stick_time_ms(at) else{self.cancel_stick();return None;};
        let candidate=self.stick_wizard.candidate(scope.as_ref(),ms)?;
        let raw=Self::stick_raw(poll.raw.as_ref()?,candidate.stick);
        let corrected=stick_calibration::preview(&candidate,raw)?;
        Some((candidate,raw,corrected))
    }

    fn draw_stick_sweep_ring(ui:&mut egui::Ui,en:bool,covered:usize,sectors:usize,sector_mask:u16){
        let count=sectors.min(16);
        if count==0 {return;}
        let covered_n=(0..count).filter(|&i|(sector_mask&(1u16<<i))!=0).count();
        let missing=count.saturating_sub(covered_n);
        let step=std::f32::consts::TAU/count as f32;
        let gap=0.035_f32;
        let r_in=24.0_f32;
        let r_out=40.0_f32;
        let cov_fill=egui::Color32::from_rgb(56,178,108);
        let cov_stroke=egui::Stroke::new(1.0,egui::Color32::from_rgb(138,224,174));
        let mis_fill=egui::Color32::from_rgb(38,42,50);
        let mis_stroke=egui::Stroke::new(1.0,egui::Color32::from_rgb(176,148,86));
        let axis_color=egui::Color32::from_rgb(160,168,180);
        let axis_font=egui::FontId::monospace(9.5);
        ui.horizontal_wrapped(|ui|{
            let (rect,_)=ui.allocate_exact_size(egui::vec2(108.0,108.0),egui::Sense::hover());
            let p=ui.painter_at(rect);
            let c=rect.center();
            for i in 0..count {
                // Match stick_calibration::SweepProgress raw axes (+X right, +Y up).
                // Screen Y points down, so negate the raw angle.
                let a0=-((i as f32)*step+gap);
                let a1=-(((i+1) as f32)*step-gap);
                let mid=(a0+a1)*0.5;
                let pts=vec![
                    c+egui::vec2(a0.cos(),a0.sin())*r_out,
                    c+egui::vec2(mid.cos(),mid.sin())*r_out,
                    c+egui::vec2(a1.cos(),a1.sin())*r_out,
                    c+egui::vec2(a1.cos(),a1.sin())*r_in,
                    c+egui::vec2(a0.cos(),a0.sin())*r_in,
                ];
                let hit=(sector_mask&(1u16<<i))!=0;
                p.add(egui::Shape::convex_polygon(pts,if hit{cov_fill}else{mis_fill},if hit{cov_stroke}else{mis_stroke}));
            }
            p.text(c,egui::Align2::CENTER_CENTER,format!("{covered}/{count}"),egui::FontId::monospace(13.0),egui::Color32::from_rgb(235,240,245));
            p.text(c+egui::vec2(0.0,-47.0),egui::Align2::CENTER_CENTER,"+Y",axis_font.clone(),axis_color);
            p.text(c+egui::vec2(0.0,47.0),egui::Align2::CENTER_CENTER,"-Y",axis_font.clone(),axis_color);
            p.text(c+egui::vec2(-47.5,0.0),egui::Align2::CENTER_CENTER,"-X",axis_font.clone(),axis_color);
            p.text(c+egui::vec2(47.5,0.0),egui::Align2::CENTER_CENTER,"+X",axis_font,axis_color);
            ui.vertical(|ui|{
                if missing>0 {
                    ui.small(if en{"Sweep missing sectors"}else{"Пройдите недостающие секторы"});
                    ui.small(if en{format!("Covered: {covered}/{count} · Missing: {missing}")}else{format!("Пройдено: {covered}/{count} · Осталось: {missing}")});
                    ui.small(if en{"Green: covered · Dark: missing"}else{"Зелёный: пройдено · Тёмный: нужно"});
                } else {
                    ui.small(if en{"All sectors covered"}else{"Все секторы пройдены"});
                    ui.small(format!("{covered}/{count}"));
                }
            });
        });
    }

    fn stick_wizard_card(&mut self,ui:&mut egui::Ui,en:bool,st:&AppState,sample:Option<&pad_route::Sample>,
        poll:&StickPoll,enabled:bool,allow_start:bool,mut clock:impl FnMut()->Instant){
        use stick_calibration::{Phase,Status,Stick,WizardFailure,WizardStage};
        Self::card(ui,Text::StickWizardTitle.get(en),|ui|{
            Self::help(ui,Text::StickWizardWarning.get(en));
            Self::help(ui,Text::StickWizardScope.get(en));
            let preview=if self.stick_wizard.stage()==WizardStage::Ready{
                self.stick_preview_at(st,sample,poll,enabled,&mut clock)
            }else{None};
            if !self.stick_active(){
                if let WizardStage::Failed(reason)=self.stick_wizard.stage(){
                    let text=match reason {
                        WizardFailure::ScopeLost=>Text::StickWizardScopeLost,
                        WizardFailure::InvalidClock|WizardFailure::SampleGap=>Text::StickWizardGap,
                        WizardFailure::Limit|WizardFailure::Exhausted=>Text::StickWizardLimit,
                        WizardFailure::InvalidSample=>Text::StickWizardBadSample,
                        WizardFailure::Fit(status)=>match status{
                            Status::InvalidInput=>Text::StickWizardBadSample,
                            Status::InsufficientIdle=>Text::StickWizardIdleFailed,
                            Status::ExcessiveCenter|Status::UnstableIdle=>Text::StickWizardUnstable,
                            Status::InsufficientSweep=>Text::StickWizardSweepFailed,
                            Status::InconsistentSweep=>Text::StickWizardInconsistent,
                        }
                    };
                    Self::help(ui,text.get(en));
                }else if self.stick_wizard.stage()==WizardStage::Cancelled{
                    Self::help(ui,Text::StickWizardDiscarded.get(en));
                }
                let (_,scope)=self.stick_click_scope(st,sample,poll,enabled&&allow_start,&mut clock);
                if scope.is_none(){Self::help(ui,Text::StickWizardUnavailable.get(en));}
                ui.horizontal_wrapped(|ui|{
                    for (stick,label) in [(Stick::Left,Text::StickWizardStartLeft),(Stick::Right,Text::StickWizardStartRight)]{
                        if ui.add_enabled(scope.is_some(),egui::Button::new(label.get(en))).clicked(){
                            self.start_stick_capture(st,sample,poll,enabled&&allow_start,stick,&mut clock);
                            break;
                        }
                    }
                });
            } else {
                if let Some(stick)=self.stick_wizard.selected_stick(){
                    ui.label(match stick{Stick::Left=>Text::StickWizardLeft,Stick::Right=>Text::StickWizardRight}.get(en));
                }
                if let WizardStage::Capturing(phase)=self.stick_wizard.stage(){
                    let instruction=match phase{
                        Phase::Idle=>Text::StickWizardIdle,
                        Phase::TransitionFirst|Phase::TransitionSecond=>Text::StickWizardEdge,
                        Phase::SweepFirst=>Text::StickWizardFirst,
                        Phase::SweepSecond=>Text::StickWizardSecond,
                    };
                    ui.label(egui::RichText::new(instruction.get(en)).strong());
                    let (at,scope)=self.stick_click_scope(st,sample,poll,enabled,&mut clock);
                    if let Some(p)=self.stick_time_ms(at).and_then(|ms|self.stick_wizard.progress(scope.as_ref(),ms)){
                        use stick_calibration::CaptureProgress;
                        match p{
                            CaptureProgress::Idle{samples,required,observed_ms,required_ms}=>{
                                let fraction=(observed_ms as f32/required_ms as f32).min(samples as f32/required as f32).clamp(0.0,1.0);
                                ui.add(egui::ProgressBar::new(fraction).text(format!("{:.2}/{:.2} s",observed_ms as f32/1000.,required_ms as f32/1000.)));
                                ui.small(format!("{}: {samples}/{required}",Text::StickWizardSamples.get(en)));
                            }
                            CaptureProgress::Edge{consecutive,required,remaining_ms}=>{
                                ui.add(egui::ProgressBar::new(consecutive as f32/required as f32).text(format!("{consecutive}/{required}")));
                                ui.small(format!("{}: {:.1} s",Text::StickWizardRemaining.get(en),remaining_ms as f32/1000.));
                            }
                            CaptureProgress::Sweep{samples,required,covered,sectors,sector_mask,winding_deg,observed_ms,remaining_ms}=>{
                                ui.add(egui::ProgressBar::new(covered as f32/sectors as f32).text(format!("{} {covered}/{sectors}",Text::StickWizardSectors.get(en))));
                                Self::draw_stick_sweep_ring(ui,en,covered,sectors,sector_mask);
                                ui.small(format!("{}: {winding_deg}° · {}: {samples}/{required} · {:.2} s",
                                    Text::StickWizardWinding.get(en),Text::StickWizardSamples.get(en),observed_ms as f32/1000.));
                                ui.small(format!("{}: {:.1} s",Text::StickWizardRemaining.get(en),remaining_ms as f32/1000.));
                            }
                        }
                    }
                }
                if let Some((c,raw,corrected))=preview {
                    ui.label(Text::StickWizardReady.get(en));
                    ui.monospace(format!("{} x {:+.4}  y {:+.4}",Text::StickWizardCenter.get(en),c.center.x,c.center.y));
                    let n=c.noise;
                    ui.monospace(format!("{} xx {:.6}  xy {:+.6}  yy {:.6}",Text::StickWizardCovariance.get(en),n.covariance_xx,n.covariance_xy,n.covariance_yy));
                    ui.monospace(format!("{} {:.4} / {:.4}",Text::StickWizardNoiseAxes.get(en),n.major_std_dev,n.minor_std_dev));
                    ui.monospace(format!("{} {:.4} / {:.4}",Text::StickWizardEnvelope.get(en),n.envelope_major,n.envelope_minor));
                    if n.angle_defined {ui.monospace(format!("{} {:+.1}°",Text::StickWizardAngle.get(en),n.angle_radians.to_degrees()));}
                    ui.monospace(format!("{} x -{:.3}/+{:.3}  y -{:.3}/+{:.3}",Text::StickWizardObserved.get(en),
                        c.repeatable_observed.negative.x,c.repeatable_observed.positive.x,c.repeatable_observed.negative.y,c.repeatable_observed.positive.y));
                    if let Some(p)=stick_calibration::normalize(raw){
                        ui.monospace(format!("{} x {:+.4}  y {:+.4} ({}, {})",Text::StickWizardRaw.get(en),p.x,p.y,raw.x,raw.y));
                    }
                    ui.monospace(format!("{} x {:+.4}  y {:+.4}",Text::StickWizardPreview.get(en),corrected.x,corrected.y));
                }
                if ui.button(Text::StickWizardDiscard.get(en)).clicked(){self.cancel_stick();}
            }
        });
    }

    fn cancel_pad_binding(&mut self) {
        if self.binding_vr_action.is_some()||self.binding_vr_axis.is_some(){self.pad_map_feedback=Some(pad_route::Feedback::Cancelled);}
        self.binding_vr_action=None;self.binding_vr_axis=None;self.binding_route=None;self.binding_axis_neutral=false;
        self.binding_prev_mask=0;
    }

    fn cancel_pad_route(&mut self,current:&mut Option<pad_route::Sample>) {
        self.cancel_stick();self.cancel_pad_binding();self.pad_route_probe.reset();*current=None;
        if let Some(work)=self.pad_map_work.as_mut(){work.cancel();}
    }

    fn select_tab(&mut self,tab:Tab,pad_current:&mut Option<pad_route::Sample>) {
        if tab!=Tab::Dashboard{self.lan_route_prep.clear();self.adb_inventory.clear();self.vram_history.hide();}
        if tab!=Tab::Optics{self.stream_presets.clear_review();self.adb_setup.clear();}
        if self.tab==Tab::Optics && tab!=Tab::Optics {self.h2_preview.reconcile(None);self.profile_recipe.clear();self.appkey_advisory.clear();self.mount_alignment.clear();self.seated_preview.clear();self.lens_fit_manual.clear();self.neck_fit_manual.clear();}
        if self.tab==Tab::Controller&&tab!=Tab::Controller {self.cancel_pad_route(pad_current);self.grip_preview.clear();self.companion_draft.clear();}
        if tab!=Tab::Kinect {self.kinect_select.cancel();self.fbt_desktop.cancel();self.frozen_preview.clear();self.historical_audit.clear(false);self.floor_fit_manual.clear();self.floor_gravity_manual.clear();self.sole_fit_manual.clear();self.twist_fit_manual.clear();}
        if self.tab!=tab{self.android_local_report.clear();}
        self.tab=tab;
    }

    // Explicit cancellation is processed before a ready ACK may publish.
    fn finish_pad_frame(&mut self,st:&mut AppState,current:Option<&pad_route::Sample>,escaped:bool,now:Instant) {
        if escaped {
            self.cancel_stick();
            self.cancel_pad_binding();
            if let Some(work)=self.pad_map_work.as_mut(){work.cancel();}
        }
        self.poll_pad_capture(st,current,now);
    }

    fn poll_pad_capture(&mut self,st:&mut AppState,current:Option<&pad_route::Sample>,now:Instant) {
        let Some(mut work)=self.pad_map_work.take() else{return;};
        let Some((feedback,plan))=work.poll(current,now) else{self.pad_map_work=Some(work);return;};
        self.pad_map_feedback=Some(feedback);
        // No optimistic config write or legacy multi-command replay: the driver
        // performed the atomic mapping under its route fence before exact ACK.
        if let Some(plan)=plan {
            let mut g=lock_unpoisoned(&self.state);
            match plan {
                pad_route::Plan::Button{physical,action}=>{
                    for i in 0..16 {if i!=physical&&g.pad_map[i]==action{g.pad_map[i]=0;}}
                    g.pad_map[physical]=action;st.pad_map=g.pad_map;
                    g.last_log=Some(Notice::Mapping{label:Text::Button,from:physical,to:action as usize});
                }
                pad_route::Plan::Axis{vr,physical,invert}=>{
                    g.stick_axis_map[vr]=physical as i32;g.stick_axis_inv[vr]=invert;
                    st.stick_axis_map=g.stick_axis_map;st.stick_axis_inv=g.stick_axis_inv;
                    g.last_log=Some(Notice::Mapping{label:Text::Axis,from:physical,to:vr});
                }
            }
            self.persist_ui_cfg(g);
        }
    }

    fn begin_pad_capture(&mut self,sample:&pad_route::Sample,plan:pad_route::Plan,now:Instant) {
        self.cancel_pad_binding();
        self.pad_map_feedback=None;
        self.pad_map_work=pad_route::Work::start(sample,plan,now,DRIVER_PORT);
        if self.pad_map_work.is_none(){self.pad_map_feedback=Some(pad_route::Feedback::Unknown);}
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
        capture_allowed:bool, map_edit_allowed:bool, capture_clicked:&mut bool,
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
                if capture_allowed && resp.clicked() {
                    *capture_clicked=true;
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
                    if ui.add_enabled(capture_allowed,btn).clicked() {
                        *capture_clicked=true;
                        *binding_vr_action = None;
                        *binding_vr_axis = Some(vr_ax);
                    }
                    if cur_p >= 0 {
                        if ui.add_enabled(map_edit_allowed,egui::Button::new(if cur_inv < 0 { "-1" } else { "+1" }).small()).on_hover_text(Text::InvertAxis.get(en)).clicked() {
                            *on_axis_action = Some((vr_ax, cur_p, -cur_inv));
                        }
                        if ui.add_enabled(map_edit_allowed,egui::Button::new("×").small()).on_hover_text(Text::DisableAxis.get(en)).clicked() {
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
                    if ui.add_enabled(capture_allowed,btn).clicked() {
                        *capture_clicked=true;
                        *binding_vr_axis = None;
                        *binding_vr_action = Some(*act_id);
                        *binding_prev_mask = pad_mask;
                    }
                    if mapped_mask != 0 && ui.add_enabled(map_edit_allowed,egui::Button::new("×").small()).on_hover_text(Text::Clear.get(en)).clicked() {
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

    fn kinect_diag_card(ui:&mut egui::Ui,probe:&mut KinectDiagProbe,enabled:bool,en:bool,now:Instant) {
        use kinect_diag::{Age,PhaseStatus,SdkPhase};
        Self::card(ui,Text::KinectDiagTitle.get(en),|ui|{
            Self::help(ui,Text::KinectDiagHelp.get(en));
            if ui.add_enabled(enabled&&probe.pending.is_none(),egui::Button::new(Text::KinectDiagRefresh.get(en))).clicked(){
                probe.request(enabled);
            }
            if probe.pending.is_some(){ui.label(Text::KinectDiagReading.get(en));}
            else if let Some(d)=probe.current(now) {
                let age=|value|match value {Age::Known(n)=>format!("{n} ms"),Age::UnavailableOrClamped=>Text::KinectDiagAgeUnknown.get(en).into()};
                let count=|value:Option<u8>|value.map(|n|n.to_string()).unwrap_or_else(||Text::KinectDiagUnknownValue.get(en).into());
                let phase_name=|phase|match phase {
                    SdkPhase::InitializeFull=>"NuiInitialize (full)".into(),
                    SdkPhase::InitializeSkeleton=>"NuiInitialize (skeleton)".into(),
                    SdkPhase::EnableSkeleton=>"NuiSkeletonTrackingEnable".into(),
                    SdkPhase::None=>Text::KinectDiagUnknownValue.get(en).into(),
                    other=>format!("{other:?}"),
                };
                let status=match d.sdk.status {PhaseStatus::None=>Text::KinectDiagUnknownValue,PhaseStatus::Entering=>Text::KinectDiagEntering,
                    PhaseStatus::Complete=>Text::KinectDiagComplete,PhaseStatus::Error=>Text::KinectDiagError};
                ui.label(egui::RichText::new(format!("SDK: {} · {}",phase_name(d.sdk.phase),status.get(en))).strong());
                ui.label(format!("{}: {} · {}: {} · {}: {}",Text::KinectDiagPhaseAge.get(en),age(d.sdk.age),
                    Text::KinectDiagUpdateAge.get(en),age(d.sdk.update_age),Text::KinectDiagCalls.get(en),d.sdk.calls));
                if d.sdk.last_error!=SdkPhase::None {
                    ui.label(format!("{}: {} · {}",Text::KinectDiagLastError.get(en),phase_name(d.sdk.last_error),age(d.sdk.last_error_age)));
                } else {ui.label(Text::KinectDiagNoRecordedError.get(en));}
                ui.label(format!("{}: {:?} · {:?} · {:?}",Text::KinectDiagState.get(en),d.init,d.enable,d.connection));
                ui.label(format!("{}: {:?} · {:?} · {:?} · {:?}",Text::KinectDiagAcquisition.get(en),d.acquisition,d.selection,d.last_outcome,d.terminal));
                if let Some(budget)=probe.latest.as_ref().and_then(|sample|sample.budget_at(now)){
                    use kinect_diag::BudgetTier;
                    let tier=match budget.tier {BudgetTier::Full=>Text::KinectBudgetFull,
                        BudgetTier::Half=>Text::KinectBudgetHalf,BudgetTier::Low=>Text::KinectBudgetLow};
                    ui.label(format!("{}: {} · {} ms",Text::KinectBudgetPolicy.get(en),tier.get(en),
                        (budget.age_at_receipt.as_nanos()+999_999)/1_000_000));
                    Self::help(ui,Text::KinectBudgetHelp.get(en));
                }else{ui.label(format!("{}: {}",Text::KinectBudgetPolicy.get(en),Text::KinectDiagUnknownValue.get(en)));}
                ui.label(format!("{}: {} · {}: {} · {}: {}",Text::KinectDiagPollAge.get(en),age(d.poll_age),
                    Text::KinectDiagFrameAge.get(en),age(d.frame_age),Text::KinectDiagAcceptAge.get(en),age(d.accept_age)));
                ui.label(format!("{}: {} · {}: {} · {}: {} · {}: {}",Text::KinectDiagTracked.get(en),count(d.last_tracked),
                    Text::KinectDiagPositionOnly.get(en),count(d.last_position_only),Text::KinectDiagInvalidId.get(en),count(d.last_invalid_id),
                    Text::KinectDiagMatches.get(en),count(d.last_matches)));
                ui.label(format!("{}: {}",Text::KinectDiagFbtFresh.get(en),if d.fbt_mask_fresh {Text::ON.get(en)}else{Text::OFF.get(en)}));
                let a=d.acquisition_counts;let c=d.outcome_counts;
                ui.label(format!("{}: {} · {}: {} · {}: {} · {}: {} · {}: {}",Text::KinectDiagFrames.get(en),a.frames,
                    Text::KinectDiagEmpty.get(en),c.empty,Text::KinectDiagSelected.get(en),c.selected,
                    Text::KinectDiagWaitTimeout.get(en),a.wait_timeout,Text::KinectDiagReadFailed.get(en),a.read_failed));
                ui.label(format!("{}: {} · {}: {} · {}: {} · {}: {} · {}: {} · {}: {} · {}: {}",Text::KinectDiagWaitFailed.get(en),a.wait_failed,
                    Text::KinectDiagEnableFailed.get(en),a.enable_failed,Text::KinectDiagAmbiguous.get(en),c.ambiguous,
                    Text::KinectDiagInvalidId.get(en),c.invalid_id,Text::KinectDiagForeign.get(en),c.foreign,
                    Text::KinectDiagDuplicate.get(en),c.duplicate,Text::KinectDiagBlocked.get(en),c.blocked));
                ui.label(format!("{}: {}",Text::KinectDiagInvalidClock.get(en),c.invalid_clock));
                ui.separator();
                ui.label(egui::RichText::new(Text::KinectJointShadowTitle.get(en)).strong());
                if let Some(joints)=probe.latest.as_ref().and_then(|sample|sample.joints_at(now)) {
                    let group=|start:usize| std::str::from_utf8(&joints.states[start..start+4]).unwrap_or("----");
                    ui.label(format!("{}: {} ms",Text::KinectJointShadowAge.get(en),(joints.age_at_receipt.as_nanos()+999_999)/1_000_000));
                    for (title,start) in [(Text::KinectJointShadowTorso,0),(Text::KinectJointShadowLeftArm,4),
                        (Text::KinectJointShadowRightArm,8),(Text::KinectJointShadowLeftLeg,12),(Text::KinectJointShadowRightLeg,16)] {
                        ui.label(format!("{}: {}",title.get(en),group(start)));
                    }
                    Self::help(ui,Text::KinectJointShadowLegend.get(en));
                }else{Self::help(ui,Text::KinectJointShadowUnknown.get(en));}
            } else {Self::help(ui,Text::KinectDiagUnknown.get(en));}
        });
    }

    // egui 0.29 reserves the measured child width even when SidePanel clips
    // its paint at exact_width. Let the scroll viewport own both dimensions;
    // wrap ordinary text to that viewport, and scroll only intrinsic overflow.
    fn sidebar_panel<R>(ctx: &egui::Context, english: bool, contents: impl FnOnce(&mut egui::Ui) -> R)
        -> egui::InnerResponse<egui::scroll_area::ScrollAreaOutput<R>> {
        sidebar_layout::show(ctx,Text::SidebarResizeHint.get(english),contents)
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
        let labels = audio_ui::endpoint_labels(endpoints, max_chars, none_label);
        let (current_short, current_full) = match selection.as_deref() {
            None => (Self::short_audio_name(none_label, max_chars), none_label.to_owned()),
            Some(id) => endpoints.iter().position(|e| e.id == id).map(|index| {
                (labels[index].short.clone(), labels[index].full.clone())
            }).unwrap_or_else(|| {
                let name = Text::AudioEndpointUnavailable.get(en);
                (Self::short_audio_name(name, max_chars), name.to_owned())
            }),
        };
        let filter_id = ui.make_persistent_id((salt, "output_search"));
        let mut query = if ui.is_enabled() && !endpoints.is_empty() {
            ui.ctx().data_mut(|d| d.get_temp::<String>(filter_id).unwrap_or_default())
        } else {
            ui.ctx().data_mut(|d| d.remove::<String>(filter_id));
            String::new()
        };
        // egui 0.29's ComboBox closes on any click inside its popup. Keep the
        // editable filter outside it so mouse focus and typing are dependable.
        if ui.is_enabled() && !endpoints.is_empty() {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 34.0).clamp(1.0, 400.0);
                ui.add(egui::TextEdit::singleline(&mut query).char_limit(80)
                    .desired_width(width).hint_text(Text::AudioEndpointSearch.get(en)));
                if !query.is_empty() && ui.small_button("×").clicked() { query.clear(); }
            });
            ui.ctx().data_mut(|d| d.insert_temp(filter_id, query.clone()));
        }
        let matches = audio_ui::endpoint_filter_indices(&labels, &query);
        if !query.trim().is_empty() {
            ui.weak(format!("{} / {}", matches.len(), endpoints.len()));
            if matches.is_empty() { ui.weak(Text::AudioEndpointNoMatches.get(en)); }
        }
        egui::ComboBox::from_id_salt(salt)
            .width(ui.available_width().min(440.0).max(1.0))
            .selected_text(current_short)
            .show_ui(ui, |ui| {
                // Keep the explicit empty/receive-only choice even when no name matches.
                ui.selectable_value(selection, None, none_label);
                for i in matches {
                    let (endpoint, label) = (&endpoints[i], &labels[i]);
                    ui.selectable_value(selection, Some(endpoint.id.clone()), label.short.as_str())
                        .on_hover_text(label.full.as_str());
                }
            }).response.on_hover_text(current_full);
    }

    fn start_audio_endpoint_scan(&mut self) {
        self.retire_audio_clock();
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

    fn audio_clock_opt_in_ui(&mut self,ui:&mut egui::Ui,en:bool,candidate:Option<AudioClockConsent>){
        let mut requested=self.audio_clock_next.is_some();
        let eligible=candidate.is_some();
        if ui.add_enabled(eligible||requested,egui::Checkbox::new(&mut requested,Text::AudioClockOptIn.get(en))).changed(){
            self.audio_clock_next=if requested{candidate}else{None};
        }
        Self::help(ui,Text::AudioClockOptInHelp.get(en));
        if !eligible&&self.audio_clock_next.is_none(){Self::help(ui,Text::AudioClockConsentUnavailable.get(en));}
    }

    fn audio_clock_counts_ui(ui:&mut egui::Ui,en:bool,counts:Option<stage_telemetry::AudioClockCounts>){
        ui.label(egui::RichText::new(Text::AudioClockReport.get(en)).strong());
        Self::help(ui,Text::AudioClockReportHelp.get(en));
        let Some(counts)=counts else{Self::help(ui,Text::AudioClockUnavailable.get(en));return;};
        for (label,value) in [
            (Text::AudioClockPackets,counts.packets),(Text::AudioClockPairs,counts.pairs),
            (Text::AudioClockUnusable,counts.unusable),(Text::AudioClockNoDelta,counts.no_delta),
        ]{Self::metric(ui,label.get(en),value.to_string(),Self::INK);}
        Self::help(ui,if counts.exact{Text::AudioClockExactCounts}else{Text::AudioClockSaturated}.get(en));
    }

    fn draw_phone_connection_card(&mut self,ui:&mut egui::Ui,st:&AppState,en:bool,target_locked:bool,closing:bool,update_busy:bool){
        if self.preview||closing||self.tab!=Tab::Optics||!ui.input(|i|i.focused){self.adb_setup.clear();}
        Self::card(ui, Text::PhoneConnectionWiFiADB.get(en), |ui| {
            ui.horizontal_wrapped(|ui| {
                Self::field_label(ui, Text::PhoneIP.get(en));
                let response = ui.add_enabled(!target_locked, egui::TextEdit::singleline(&mut self.adb_target)
                    .desired_width(130.0).char_limit(128));
                if ui.add_enabled(!target_locked, egui::Button::new(Text::Save.get(en))).clicked()
                    || (!target_locked && !self.adb_setup.is_open() && response.lost_focus() && ui.input(|i| i.focused&&i.key_pressed(egui::Key::Enter))) {
                    self.set_adb_target();
                    self.adb_setup.clear();
                }
                if ui.add_enabled(!target_locked && !st.serial.is_empty(), egui::Button::new(Text::OpenVRFusion.get(en))).clicked() {
                    self.open_phone(&st.serial);
                }
            });
            if !self.preview {
                // Reobserve the exact committed selection after
                // earlier same-frame Save/Start/update actions.
                let (committed,direct_lan,locked)={let current=lock_unpoisoned(&self.state);
                    (current.adb_target.clone(),current.lan_selection,self.selection_locked(&current,Instant::now()))};
                let allowed=self.tab==Tab::Optics&&!closing&&!update_busy&&!self.update_probe.installing()&&!locked&&!self.h2_preview.busy()&&self.lan_scan.is_none();
                match self.adb_setup.draw(ui,en,allowed,&self.adb_target,&committed,direct_lan){
                    Some(adb_setup_ui::Action::Fill(value))=>self.adb_target=value,
                    Some(adb_setup_ui::Action::Revert)=>self.adb_target=committed,
                    None=>{},
                }
                // Intentionally no Save, connection, retry or
                // route change in either draft-only action.
            }
        });
        self.adb_setup.purge(ui.ctx());
    }

    fn draw_audio_card(&mut self, ui: &mut egui::Ui, st: &AppState, en: bool,
                       locked: bool, helper_present: bool, phone_key: Option<&phone_hdr::PhoneKey>,
                       support: audio_ui::PhoneAudioSupport) {
        let before = self.audio_preferences.clone();
        settings_jump::anchor(ui,settings_jump::Target::Audio);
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
                if let Some((tx,rx))=self.owned_stages.as_ref().and_then(|owner|owner.audio_age_snapshot()){
                    Self::metric(ui,if en{"Expired PC audio frames (send / render)"}else{"Просроченные аудиокадры ПК (отправка / вывод)"},
                        format!("{tx} / {rx}"),Self::INK);
                    Self::help(ui,if en{"Local stereo queue frames, not network loss or an acoustic delay measurement."}
                        else{"Стереокадры локальных очередей, не потери в сети и не акустическая задержка."});
                }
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
            // A same-frame draft edit or a Start click in the sidebar can
            // precede this card. Never retain/mint diagnostic consent using
            // the older locked/draft frame.
            if before!=self.audio_preferences{self.retire_audio_clock();}
            let clock_locked=locked||self.pending_start_save.is_some()||self.starting.is_some()
                ||self.stopping.is_some()||self.retry_stop_after_start||self.update_probe.installing();
            if !clock_locked&&!self.preview{
                ui.separator();
                let candidate=self.audio_clock_candidate();
                self.audio_clock_opt_in_ui(ui,en,candidate);
            }
            if self.audio_clock_run.is_some(){
                ui.separator();
                let counts=self.current_audio_clock_counts();
                Self::audio_clock_counts_ui(ui,en,counts);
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
        self.h2_preview.cancel();
        self.retire_audio_clock();
        self.historical_audit.clear(false);
        self.cancel_stick();
        self.diagnostic_history.set_enabled(false,Instant::now());
        self.fbt_desktop.cancel();
        self.revoke_optics();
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
    fn usb_topology_shared_idle(st:&AppState,now:Instant)->bool{
        !st.driver_sample.is_some_and(|sample|sample.is_current(now)||sample.imu_is_current(now))
            &&current_driver_binding(st,now).is_none()&&!driver_binding_receipt_in_future(st,now)
            &&!st.driver_binding_fault&&!st.overlay_ok
    }
    fn usb_topology_allowed(&self,ctx:&egui::Context,closing:bool,update_busy:bool)->bool {
        if closing||update_busy||self.preview||self.tab!=Tab::Kinect||self.update_probe.installing()
            ||!ctx.input(|i|i.focused){return false;}
        // Reobserve shared driver state and pending operations immediately
        // before any deliberate read. This is observed CC idle, not proof
        // that no other process owns a USB device.
        let st=lock_unpoisoned(&self.state);
        let now=Instant::now();
        !self.selection_locked(&st,now)&&Self::usb_topology_shared_idle(&st,now)
    }

    fn historical_audit_allowed(&self,closing:bool,update_busy:bool)->bool{
        !closing&&!update_busy&&!self.preview&&self.tab==Tab::Kinect&&!self.update_probe.installing()
    }

    fn reconcile_historical_audit(&mut self,ctx:&egui::Context,closing:bool,update_busy:bool){
        let allowed=self.historical_audit_allowed(closing,update_busy);
        self.historical_audit.reconcile(allowed);
        self.historical_audit.purge_text_state(ctx);
    }

    fn historical_vrchat_card(ui:&mut egui::Ui,en:bool,audit:&mut HistoricalAudit,enabled:bool,
        spawn:impl FnOnce(String,Arc<std::sync::atomic::AtomicBool>)->Result<Receiver<HistoricalAuditResult>,vrchat_audit_io::Error>)->(egui::Rect,egui::Rect){
        use vrchat_audit::{AuditError,Evidence,Lifecycle,Role,Seen};
        use vrchat_audit_io::Error;
        let allowed=enabled&&ui.is_enabled();
        // Recheck after possible same-frame nav/update changes; no new read.
        audit.reconcile(allowed);
        audit.purge_text_state(ui.ctx());
        let mut input_rect=egui::Rect::NOTHING;
        let mut analyze_rect=egui::Rect::NOTHING;
        Self::card(ui,Text::HistoricalVrchatTitle.get(en),|ui|{
            Self::help(ui,Text::HistoricalVrchatHelp.get(en));
            Self::help(ui,Text::HistoricalVrchatLimits.get(en));
            let input_enabled=allowed&&!audit.busy();
            let invalid=audit.invalid_draft();
            let (input,invalid)={
                let mut buffer=HistoricalPathBuffer{text:&mut audit.draft,invalid};
                let input=egui::TextEdit::singleline(&mut buffer)
                    .id(HistoricalAudit::editor_id()).password(true).char_limit(HISTORICAL_PATH_CHARS+1)
                    .desired_width(f32::INFINITY).hint_text(Text::HistoricalVrchatPath.get(en));
                (ui.add_enabled(input_enabled,input),buffer.invalid)
            };
            input_rect=input.rect;
            if invalid{audit.reject_draft();}
            else if input.changed(){audit.draft_changed();}
            ui.horizontal_wrapped(|ui|{
                let analyze=ui.add_enabled(audit.can_begin(allowed),egui::Button::new(Text::HistoricalVrchatAnalyze.get(en)));
                analyze_rect=analyze.rect;
                if analyze.clicked(){audit.begin_with(allowed,spawn);}
                let can_clear=allowed&&(audit.busy()||!audit.draft.is_empty()||audit.result.is_some()||audit.cancelled);
                let label=if audit.busy(){Text::HistoricalVrchatCancel}else{Text::HistoricalVrchatClear};
                if ui.add_enabled(can_clear,egui::Button::new(label.get(en))).clicked(){audit.clear(true);}
            });
            if audit.busy(){
                Self::help(ui,(if audit.active_ticket.is_some(){Text::HistoricalVrchatReading}else{Text::HistoricalVrchatCancelling}).get(en));
            }else if audit.cancelled{
                Self::help(ui,Text::HistoricalVrchatCleared.get(en));
            }
            if !allowed{return;}
            match audit.result {
                Some(Ok(report))=>{
                    let lifecycle=match report.lifecycle{
                        Lifecycle::NoAttempt=>Text::HistoricalVrchatNoAttempt,
                        Lifecycle::Pending=>Text::HistoricalVrchatPending,
                        Lifecycle::Incomplete=>Text::HistoricalVrchatIncomplete,
                        Lifecycle::Complete=>Text::HistoricalVrchatComplete,
                    };
                    let evidence=match report.evidence{
                        Evidence::Unknown=>Text::HistoricalVrchatUnknown,
                        Evidence::HistoricalMatch=>Text::HistoricalVrchatMatch,
                        Evidence::ObservedMismatch=>Text::HistoricalVrchatMismatch,
                        Evidence::Incomplete=>Text::HistoricalVrchatPartial,
                    };
                    ui.label(format!("{}: {}",Text::HistoricalVrchatLifecycle.get(en),lifecycle.get(en)));
                    ui.label(egui::RichText::new(format!("{}: {}",Text::HistoricalVrchatEvidence.get(en),evidence.get(en))).strong());
                    if report.preparing&&report.lifecycle==Lifecycle::NoAttempt{Self::help(ui,Text::HistoricalVrchatPending.get(en));}
                    ui.label(format!("{}: {}/8",Text::HistoricalVrchatPrimaryCount.get(en),report.primary_count));
                    let seen=|value|(match value{
                        Seen::Missing=>Text::HistoricalVrchatNotObserved,
                        Seen::Expected=>Text::HistoricalVrchatExpected,
                        Seen::Unexpected=>Text::HistoricalVrchatUnexpected,
                    }).get(en);
                    for (role,row) in Role::ALL.into_iter().zip(report.roles){
                        let name=match role{
                            Role::Waist=>Text::TrackerWaist,Role::Chest=>Text::TrackerChest,
                            Role::LeftFoot=>Text::TrackerLeftFoot,Role::RightFoot=>Text::TrackerRightFoot,
                            Role::LeftKnee=>Text::TrackerLeftKnee,Role::RightKnee=>Text::TrackerRightKnee,
                            Role::LeftElbow=>Text::TrackerLeftElbow,Role::RightElbow=>Text::TrackerRightElbow,
                        };
                        ui.horizontal_wrapped(|ui|{
                            ui.label(egui::RichText::new(name.get(en)).strong());
                            ui.label(format!("{}: {}",Text::HistoricalVrchatPrimary.get(en),seen(row.primary)));
                            if matches!(role,Role::LeftElbow|Role::RightElbow)||row.secondary!=Seen::Missing{
                                ui.label(format!("{}: {}",Text::HistoricalVrchatSecondary.get(en),seen(row.secondary)));
                            }
                            if row.duplicate_primary{ui.label(Text::HistoricalVrchatDuplicate.get(en));}
                        });
                    }
                    Self::help(ui,Text::HistoricalVrchatMapping.get(en));
                }
                Some(Err(error))=>{
                    let text=match error{
                        Error::InvalidPath=>Text::HistoricalVrchatBadPath,
                        Error::Unavailable=>Text::HistoricalVrchatUnavailable,
                        Error::Busy=>Text::HistoricalVrchatFileBusy,
                        Error::Changed=>Text::HistoricalVrchatChanged,
                        Error::Cancelled=>Text::HistoricalVrchatCleared,
                        Error::TooLarge|Error::InvalidLog(AuditError::TooLarge|AuditError::LineTooLong|AuditError::TooManyDistinctIds)=>Text::HistoricalVrchatTooLarge,
                        Error::InvalidLog(AuditError::InvalidUtf8)=>Text::HistoricalVrchatBadEncoding,
                    };
                    Self::help(ui,text.get(en));
                }
                None=>{}
            }
        });
        audit.purge_text_state(ui.ctx());
        (input_rect,analyze_rect)
    }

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

    fn poll_owned_exit(&mut self){
        if self.stopping.is_some()||self.retry_stop_after_start||
            !self.session_outcome.as_ref().is_some_and(|o|o.operation==Operation::Start&&o.status==SessionStatus::Started){return;}
        let Some((end,code))=self.owned_stages.as_ref().and_then(stage_telemetry::Session::finished)else{return;};
        let outcome=session_control::owned_exit_outcome_with_code(end,code);
        if outcome.status==SessionStatus::EndedWithError {
            let (now,revision,driver)={let shared=lock_unpoisoned(&self.state);
                (Instant::now(),shared.driver_binding_revision,shared.driver_sample)};
            self.diagnostic_history.freeze_confirmed_failure(now,revision,driver,outcome.diagnostic);
        }
        if outcome.status!=SessionStatus::OwnerUnobserved{self.session_audio=None;}
        self.retire_audio_clock();
        self.owned_stages=None;self.owned_decoder=None;
        self.appkey_advisory.clear();
        self.mount_alignment.clear();self.seated_preview.clear();
        self.lens_fit_manual.clear();self.neck_fit_manual.clear();
        self.session_outcome=Some(outcome);
    }
    fn pc_history_scope(&self, revision:u64) -> Option<u64> {
        (!self.preview && self.pending_start_save.is_none() && self.starting.is_none()
            && self.stopping.is_none() && !self.retry_stop_after_start
            && decoder_owner_active(self.session_outcome.as_ref(),self.owned_stages.as_ref()))
            .then_some(revision)
    }

    fn appkey_scene_scope(&self)->Option<appkey_scene::Scope>{
        let revision={
            let shared=lock_unpoisoned(&self.state);
            let at=Instant::now();
            if shared.driver_binding_fault||!shared.driver_sample.is_some_and(|s|s.is_current(at)){return None;}
            let (stamp,Some(ip))=shared.driver_binding? else{return None;};
            let proof=shared.driver_profile_binding.as_ref()?;
            if !at.checked_duration_since(stamp).is_some_and(|age|age<Duration::from_secs(2))
                ||proof.ip!=ip||!proof.current_at(at){return None;}
            shared.driver_binding_revision
        };
        if revision==0||self.update_probe.installing()||self.pc_history_scope(revision).is_none(){return None;}
        Some(appkey_scene::Scope{owner:self.owned_stages.as_ref()?.scene_owner(),revision})
    }

    fn request_appkey_scene(&mut self,expected:&appkey_scene::Scope){
        let Some(scope)=self.appkey_scene_scope().filter(|s|expected.matches(s))else{return;};
        let now=Instant::now();
        let Some(job)=self.appkey_advisory.begin_scene(scope,now)else{return;};
        if self.vrchat_probe.is_none()&&self.vrchat_retry_at.is_none_or(|t|now>=t){
            self.vrchat_probe=vrchat::Probe::start(now);
            self.vrchat_retry_at=if self.vrchat_probe.is_none(){Some(now+VRCHAT_SPAWN_RETRY_BACKOFF)}else{None};
        }
        if let Some(probe)=self.vrchat_probe.as_ref(){probe.request_scene(job);}
        else{job.unavailable();}
    }

    fn pc_history_context(&self) -> (Instant,Option<u64>,Option<DriverSample>) {
        let (revision,driver,at)={
            let shared=lock_unpoisoned(&self.state);
            (shared.driver_binding_revision,shared.driver_sample,Instant::now())
        };
        (at,self.pc_history_scope(revision),driver)
    }

    fn mount_preview_allowed(&self,ctx:&egui::Context,closing:bool,update_busy:bool)->bool {
        if closing||update_busy||self.preview||self.tab!=Tab::Optics||!ctx.input(|i|i.focused)
            ||self.owned_stages.is_some()||self.update_probe.installing(){return false;}
        // A purely local draft, with no identity or live pose input. Do not
        // display it during observed or uncertain tracking/stream sessions.
        !self.phone_session_uncertain(&lock_unpoisoned(&self.state),Instant::now())
    }

    fn reconcile_companion_draft(&mut self,focused:bool,closing:bool,update_busy:bool){
        self.companion_draft.reconcile(!closing&&!self.preview&&self.tab==Tab::Controller&&focused&&!update_busy
            &&!self.update_probe.installing()&&self.owned_stages.is_none()&&self.pending_start_save.is_none()
            &&self.starting.is_none()&&self.stopping.is_none()&&!self.retry_stop_after_start);
    }
    fn grip_preview_allowed(&self,ctx:&egui::Context,closing:bool,update_busy:bool)->bool {
        if closing||update_busy||self.preview||self.tab!=Tab::Controller||!ctx.input(|i|i.focused)
            ||self.owned_stages.is_some()||self.update_probe.installing()||self.stick_active()
            ||self.binding_vr_action.is_some()||self.binding_vr_axis.is_some()||self.pad_map_work.is_some(){return false;}
        !self.phone_session_uncertain(&lock_unpoisoned(&self.state),Instant::now())
    }

    fn floor_fit_manual_allowed(&self,ctx:&egui::Context,closing:bool,update_busy:bool)->bool {
        if closing||update_busy||self.preview||self.tab!=Tab::Kinect||!ctx.input(|i|i.focused)
            ||self.owned_stages.is_some()||self.update_probe.installing(){return false;}
        !self.phone_session_uncertain(&lock_unpoisoned(&self.state),Instant::now())
    }

    fn paint(&mut self, ctx: &egui::Context) {
        // A visible, still eligible desktop card must reconcile the proof in every frame.
        let mut desktop_seen=false;
        ctx.request_repaint_after(Duration::from_millis(120));
        let now = Instant::now();
        if !self.preview && COMMAND_QUEUE_OVERLOADED.swap(false, Ordering::AcqRel) {
            let mut st = lock_unpoisoned(&self.state);
            st.command_overload_until = Some(now + Duration::from_secs(8));
            st.last_log = Some(Notice::Message(Text::CommandQueueFull));
        }
        let closing=ctx.input(|i|i.viewport().close_requested());
        if closing||self.preview||self.tab!=Tab::Optics||!ctx.input(|i|i.focused){self.stream_presets.clear_review();self.adb_setup.clear();}
        self.adb_setup.purge(ctx);
        self.android_local_report.reconcile(!closing&&!self.preview&&self.tab==Tab::Dashboard&&ctx.input(|i|i.focused));
        self.reconcile_companion_draft(ctx.input(|i|i.focused),closing,false);
        let mount_allowed=self.mount_preview_allowed(ctx,closing,false);
        self.mount_alignment.reconcile(mount_allowed);self.seated_preview.reconcile(mount_allowed);
        self.lens_fit_manual.reconcile(mount_allowed);self.neck_fit_manual.reconcile(mount_allowed);
        manual_measurements_ui::purge(&mut self.lens_fit_manual,ctx,lens_fit_manual_ui::id());manual_measurements_ui::purge(&mut self.neck_fit_manual,ctx,neck_fit_manual_ui::id());
        let grip_allowed=self.grip_preview_allowed(ctx,closing,false);
        self.grip_preview.reconcile(grip_allowed);
        let floor_allowed=self.floor_fit_manual_allowed(ctx,closing,false);
        self.floor_fit_manual.reconcile(floor_allowed);
        self.floor_gravity_manual.reconcile(floor_allowed,self.floor_fit_manual.result().and_then(Result::ok));
        floor_gravity_manual_ui::purge(&mut self.floor_gravity_manual,ctx);
        self.sole_fit_manual.reconcile(floor_allowed);
        self.twist_fit_manual.reconcile(floor_allowed);
        manual_measurements_ui::purge(&mut self.twist_fit_manual,ctx,twist_fit_manual_ui::id());floor_gravity_manual_ui::purge(&mut self.floor_gravity_manual,ctx);
        if closing || self.preview || self.tab!=Tab::Dashboard { self.adaptive_advice.hide();self.phone_control_trip.clear(); }
        if !ctx.input(|i|i.focused){self.phone_control_trip.clear();}
        if closing||self.preview||self.tab!=Tab::Dashboard||!ctx.input(|i|i.focused){self.vram_history.hide();}
        let cadence_scope=if !closing&&self.tab==Tab::Dashboard&&ctx.input(|i|i.focused){self.appkey_scene_scope()}else{None};
        self.present_cadence.reconcile(cadence_scope.as_ref(),now);
        self.render_timing_evidence.reconcile(cadence_scope.as_ref(),now);
        let appkey_allowed=!closing&&!self.preview&&self.tab==Tab::Optics&&ctx.input(|i|i.focused)
            &&self.pending_start_save.is_none()&&self.starting.is_none()&&self.stopping.is_none()
            &&!self.retry_stop_after_start&&!self.update_probe.installing();
        self.appkey_advisory.reconcile(appkey_allowed,now);
        let scene_scope=appkey_allowed.then(||self.appkey_scene_scope()).flatten();
        self.appkey_advisory.reconcile_scene(scene_scope.as_ref(),Instant::now());
        appkey_advice_ui::purge_editors(&mut self.appkey_advisory,ctx);
        if closing||self.preview{self.retire_audio_clock();}
        self.reconcile_historical_audit(ctx,closing,false);
        let stick_locked_at_frame_start=self.stick_active();
        if closing||self.preview { self.diagnostic_history.set_enabled(false,now); self.local_port_probe.suppress(); self.firewall_probe.suppress(); self.usb_topology_probe.suppress(); }
        if closing||self.preview||self.tab!=Tab::Controller||!ctx.input(|i|i.focused){self.cancel_stick();}
        if closing||self.preview||self.tab!=Tab::Kinect||!ctx.input(|i|i.focused){self.fbt_desktop.cancel();}
        if closing { self.h2_preview.cancel(); self.revoke_optics(); }
        if self.close_after.is_some_and(|deadline| now >= deadline) {
            self.h2_preview.cancel();
            self.local_port_probe.suppress();
            self.firewall_probe.suppress();
            self.usb_topology_probe.suppress();
            self.retire_audio_clock();
            self.historical_audit.clear(false);self.historical_audit.purge_text_state(ctx);
            self.cancel_stick();
            self.diagnostic_history.set_enabled(false,now);
            self.fbt_desktop.cancel();
            self.revoke_optics();
            appkey_advice_ui::purge_editors(&mut self.appkey_advisory,ctx);
            profile_recipe_ui::purge(&mut self.profile_recipe,ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.poll_config_results(ctx.input(|i|i.viewport().close_requested()));
        let start_was_pending = self.starting.is_some();
        if let Some(outcome) = Self::poll_operation(&mut self.starting, Operation::Start) {
            let requested = self.pending_audio.take();
            if outcome.status!=SessionStatus::Started{self.retire_audio_clock();self.exclusive_handoff.start_failed();}
            self.session_audio = if outcome.status == SessionStatus::Started { requested } else { self.owned_stages=None;self.owned_decoder=None; None };
            // Desired audio preferences survive Start/Stop; the launcher owns
            // this session only, with actual transport stopped on termination.
            self.session_outcome = Some(outcome);
        }
        self.poll_owned_exit();
        if let Some(result) = self.audio_scan.as_ref().and_then(audio_ui::EndpointScan::poll) {
            self.audio_scan = None;
            self.audio_scanned = true;
            match result {
                Ok(list) => { self.audio_endpoints = list; self.audio_scan_error = None; }
                Err(error) => { self.audio_endpoints.clear(); self.audio_scan_error = Some(error); }
            }
        }
        if let Some(outcome) = Self::poll_operation(&mut self.stopping, Operation::Stop) {
            self.exclusive_handoff.stop_observed(now);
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
            self.retire_audio_clock();
            self.owned_stages=None;self.owned_decoder=None;
            self.stopping = Some(session_control::run(PathBuf::from(&self.root_dir), Operation::Stop, None, None));
        }
        self.exclusive_handoff.poll(now);
        let adb_status = self.adb_auto.as_ref().map(AdbAuto::status).unwrap_or(AdbStatus::Disabled);
        let mut st = lock_unpoisoned(&self.state).clone();
        st.driver_ok = st.driver_sample.is_some_and(|sample| sample.is_current(now));
        st.imu_alive = st.driver_sample.is_some_and(|sample| sample.imu_is_current(now));
        st.kinect_tracking &= st.driver_ok;
        let history_scope=self.pc_history_scope(st.driver_binding_revision);
        self.diagnostic_history.observe(Instant::now(),history_scope,st.driver_sample);
        let driver_current = !self.preview && st.driver_ok;
        self.kinect_select.tick(driver_current, DRIVER_PORT, now);
        self.elbow_preview.tick(self.kinect_select.snapshot(now),now);
        self.kinect_diag.reconcile(driver_current && !closing && self.tab==Tab::Kinect,
            self.kinect_select.snapshot(now),now);
        let sensor_controls_allowed=self.kinect_select.hardware_allowed(now);
        let desktop_route_at=Instant::now();
        let desktop_route=fbt_desktop::Scope::from_sample(st.driver_sample,self.kinect_select.snapshot(desktop_route_at),desktop_route_at);
        self.fbt_desktop.check_route(desktop_route.as_ref(),desktop_route_at);
        let preview_scope=if driver_current&&!closing&&self.tab==Tab::Kinect&&ctx.input(|i|i.focused)&&!self.update_probe.installing(){
            fbt_preview::Scope::from_sample(st.driver_sample,self.kinect_select.snapshot(desktop_route_at),desktop_route_at)
        }else{None};
        self.frozen_preview.reconcile(preview_scope,desktop_route_at);
        let adb_status = apply_adb_snapshot(&mut st, adb_status, self.preview);
        let target_locked = self.selection_locked(&st, now);
        if self.phone_session_uncertain(&st,now)||self.explicit_phone_settings_target.as_ref()
            .is_some_and(|token|token.binding_revision!=st.driver_binding_revision||token.target!=st.adb_target){
            self.explicit_phone_settings_target=None;
        }
        if target_locked && self.lan_scan.is_some() {
            self.lan_scan = None;
            self.lan_scanned = true;
            self.lan_error = Some(lan_discovery::ScanError::Cancelled);
        }
        if let Some((result,expires))=self.lan_scan.as_ref().and_then(|scan|scan.poll().map(|r|(r,scan.expires()))) {
            self.lan_scan=None;self.lan_scanned=true;self.lan_results_until=None;
            match result {
                Ok(phones) if Instant::now()<expires && !target_locked => {
                    self.lan_phones=phones;self.lan_results_until=Some(expires);self.lan_error=None;
                }
                Ok(_) => {self.lan_phones.clear();self.lan_error=Some(lan_discovery::ScanError::Expired);}
                Err(error) => {self.lan_phones.clear();self.lan_error=Some(error);}
            }
        }
        if self.lan_results_until.is_some_and(|until|target_locked||Instant::now()>=until){
            self.lan_results_until=None;self.lan_phones.clear();self.lan_error=Some(lan_discovery::ScanError::Expired);
        }
        let prep_scope=self.lan_route_prep_scope(!closing&&ctx.input(|i|i.focused),Instant::now());
        self.lan_route_prep.reconcile(prep_scope,Instant::now());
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
        let pad_route_enabled=driver_current && !closing && focused_now && self.tab==Tab::Controller;
        self.pad_route_probe.tick(pad_route_enabled,st.xinput_slot,now,DRIVER_PORT);
        let mut pad_current=self.pad_route_probe.current(now,st.xinput_slot).cloned();
        if !pad_route_enabled||self.binding_route.as_ref().is_some_and(|key|!pad_current.as_ref().is_some_and(|sample|&sample.key==key)){
            self.cancel_pad_binding();
        }
        if !pad_route_enabled {self.poll_pad_capture(&mut st,None,Instant::now());}
        let idle_usb_status=matches!(phone_key,Some(phone_hdr::PhoneKey::Usb {..})) && !target_locked;
        if focus_gained && idle_usb_status && !self.phone_hdr_probe.idle_verified(now) {
            self.phone_hdr_probe.reset_idle_refresh();
        }
        let idle_probe = idle_lan_probe || idle_usb_status;
        let active_selected_probe=target_locked && ((current_driver_binding(&st, now).is_some() && !st.phone_ip.is_empty()) || self.starting.is_some());
        let allow_phone_probe = !st.driver_binding_fault && self.lan_scan.is_none() && (idle_usb_status || active_selected_probe
            || (idle_lan_probe && self.lan_verify_until.is_some_and(|until| now < until)));
        if self.profile_binding_revision != st.driver_binding_revision {
            // Invalidate pre-transition identity samples/pending polls, even if the
            // selected address went A→unbound→A between UI frames. Retained HDR
            // hints remain separate and are never identity evidence.
            self.profile_binding_revision=st.driver_binding_revision;
            self.phone_hdr_probe.reset_idle_refresh();
        }
        let phone_caps = self.phone_hdr_probe.tick_controlled(
            phone_key.clone(), now,
            PathBuf::from(&self.root_dir).join("platform-tools").join("adb.exe"), allow_phone_probe, idle_probe,
        );
        let route = optical_route(&st,phone_key.clone(),now,!closing && !self.preview && target_locked && self.starting.is_none() && self.stopping.is_none());
        let rotation_enabled=allow_phone_probe&&!idle_probe&&!closing&&!self.preview&&target_locked
            &&self.starting.is_none()&&self.stopping.is_none();
        let (rotation_revision,rotation_observed_at,rotation_active)={
            // This diagnostic's observation floor must be later than the
            // actual shared revision read, not the earlier UI frame start.
            // A concurrent replacement invalidates the frame's stale copy.
            let shared=lock_unpoisoned(&self.state);
            let observed_at=Instant::now();
            let revision=shared.driver_binding_revision;
            let active=selected_rotation_route(&st,phone_key.as_ref(),observed_at,rotation_enabled)
                &&shared_rotation_binding_current(&st,&shared,observed_at);
            (revision,observed_at,active)
        };
        let rotation_floor=self.rotation_route.observe(rotation_revision,phone_key.as_ref(),rotation_observed_at,rotation_active);
        let rotation_source=rotation_floor
            .and_then(|not_before|phone_caps.as_ref()?.rotation_source_after(rotation_observed_at,not_before));
        let evidence = if route.is_some() && phone_key.is_some() && !idle_probe {
            phone_caps.as_ref().and_then(|caps| caps.install_evidence_at(now)).and_then(|(id, expiry)|
                profile_store::Pair::new(id.as_str(), &self.profile_slug).ok().map(|pair|(pair,expiry)))
        } else { None };
        if self.profile_session.observe_fenced(route,evidence,now,st.driver_binding_revision) {
            self.appkey_advisory.clear();
            self.mount_alignment.clear();self.seated_preview.clear();
            self.lens_fit_manual.clear();self.neck_fit_manual.clear();
            self.optics_pending=OpticsPending::default(); self.profile_feedback=None; self.import_panel=None;self.profile_recipe.clear();
            let neutral=state_optics(&AppState::default());
            set_state_optics(&mut st,neutral); set_state_optics(&mut lock_unpoisoned(&self.state),neutral);
        }
        self.poll_profile_action(&mut st);
        let recipe_allowed=!closing&&!self.preview&&self.tab==Tab::Optics&&ctx.input(|i|i.focused)
            &&self.starting.is_none()&&self.stopping.is_none()&&!self.retry_stop_after_start
            &&!self.update_probe.installing()&&self.profile_work.is_none()&&self.import_panel.is_none();
        let recipe_permit=recipe_allowed.then(||self.profile_session.profile_permit(Instant::now())).flatten();
        self.profile_recipe.reconcile(recipe_permit.as_ref(),state_optics(&st),Instant::now());
        self.profile_recipe.undo_available(recipe_permit.as_ref(),profile_recipe::Draft::capture(&st),st.driver_binding_revision,Instant::now());
        profile_recipe_ui::purge(&mut self.profile_recipe,ctx);
        let decoder_route=rotation_floor.filter(|_|decoder_owner_active(self.session_outcome.as_ref(),self.owned_stages.as_ref()))
            .map(|floor|(rotation_revision,floor));
        let decoder_status=self.owned_decoder.as_mut().and_then(|owner|owner.observe(phone_key.as_ref(),decoder_route,
            phone_caps.as_ref().and_then(|c|c.decoder_activity),rotation_observed_at));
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
        let inventory_scope=self.adb_inventory_allowed(ctx,closing,update_busy,now).then_some(self.adb_target.as_str());
        self.adb_inventory.reconcile(inventory_scope,now);
        if update_busy{self.profile_recipe.clear();profile_recipe_ui::purge(&mut self.profile_recipe,ctx);}
        self.reconcile_audio_clock(closing,update_busy);
        if update_busy {self.cancel_stick();self.historical_audit.clear(false);self.historical_audit.purge_text_state(ctx);self.appkey_advisory.clear();self.mount_alignment.clear();self.seated_preview.clear();self.grip_preview.clear();self.floor_fit_manual.clear();self.floor_gravity_manual.clear();self.sole_fit_manual.clear();self.twist_fit_manual.clear();self.lens_fit_manual.clear();self.neck_fit_manual.clear();manual_measurements_ui::purge(&mut self.twist_fit_manual,ctx,twist_fit_manual_ui::id());floor_gravity_manual_ui::purge(&mut self.floor_gravity_manual,ctx);manual_measurements_ui::purge(&mut self.lens_fit_manual,ctx,lens_fit_manual_ui::id());manual_measurements_ui::purge(&mut self.neck_fit_manual,ctx,neck_fit_manual_ui::id());}
        if update_launched {ctx.send_viewport_cmd(egui::ViewportCommand::Close);}
        else if update_busy && ctx.input(|i|i.viewport().close_requested()) {
            // Closing during preparation requests cancellation of only the
            // owned download. Once handed off the installer owns rollback.
            self.update_probe.cancel_install();
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let h2_route=protected_usb_route(&st,&adb_status,&self.adb_target,
            !self.preview&&!closing&&!update_busy&&!target_locked&&self.tab==Tab::Optics,
            ctx.input(|i|i.focused));
        self.h2_preview.reconcile(h2_route.as_ref());
        let update_session_active=target_locked||st.driver_ok||st.overlay_ok||self.h2_preview.busy();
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
                            self.cancel_stick();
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
                            if !self.preview && !st.phone_ip.is_empty() &&
                                !self.send_phone_setting(&st,if new_en {"LANG EN"}else{"LANG RU"},true){
                                lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::PhoneSettingSkipped));
                            }
                        }
                        sidebar_layout::width_menu(ui,en);
                        if self.update_probe.cancelled{self.update_probe.cancelled=false;lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::UpdateCancelled));}
                        if self.update_probe.failed {
                            self.update_probe.failed=false;
                            lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::UpdateFailed));
                        }
                        if let Some(release)=release.as_ref() {
                            let portable=self.preview||self.update_probe.portable_hint(Path::new(&self.root_dir),now);
                            let auto=portable&&release.pc_asset.is_some();
                            let phase=self.update_probe.install_phase();
                            let busy_label=match phase{
                                Some(update_job::Phase::Preparing)=>Text::UpdatePreparing.get(en).to_owned(),
                                Some(update_job::Phase::Downloading(percent))=>format!("{} {percent}%",Text::UpdateDownloadProgress.get(en)),
                                Some(update_job::Phase::Verifying)=>Text::UpdateVerifying.get(en).to_owned(),
                                Some(update_job::Phase::HandingOff)=>Text::UpdateHandingOff.get(en).to_owned(),
                                Some(update_job::Phase::Cancelled)=>Text::UpdateCancelling.get(en).to_owned(),
                                None=>Text::UpdateDownloading.get(en).to_owned(),
                            };
                            let text=if update_busy{busy_label.clone()}
                                else {format!("{} {}",if auto{Text::UpdateAvailableShort}else{Text::UpdateReleaseShort}.get(en),release.tag)};
                            let tip=if update_busy {busy_label}
                                else if auto&&update_session_active {Text::UpdateStopVr.get(en).to_owned()}
                                else if !auto {Text::UpdateReleaseTooltip.get(en).to_owned()}
                                else {format!("{}\n{}: v{}\n{}",Text::UpdateAvailableTooltip.get(en),
                                    Text::UpdateCurrentPrefix.get(en),update_check::APP_VERSION,release.url)};
                            let btn=egui::Button::new(egui::RichText::new(text).strong().color(egui::Color32::from_rgb(10,30,30)))
                                .fill(Self::ACCENT).rounding(6.0);
                            if update_tooltip(ui.add_enabled(!self.preview&&!update_busy&&(!auto||!update_session_active),btn),tip).clicked(){
                                if auto {
                                    if let Some(asset)=release.pc_asset.clone(){
                                        self.retire_audio_clock();
                                        self.cancel_stick();self.historical_audit.clear(false);self.historical_audit.purge_text_state(ctx);
                                        if !self.update_probe.start_install(asset,PathBuf::from(&self.root_dir),update_session_active){
                                            lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::UpdateFailed));
                                        }
                                    }
                                }else if !update_check::open_release_url(&release.url){
                                    lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::UpdateOpenFailed));
                                }
                            }
                        }
                        if matches!(self.update_probe.install_phase(),Some(update_job::Phase::Preparing|update_job::Phase::Downloading(_)|update_job::Phase::Verifying)){
                            if ui.button(Text::UpdateCancel.get(en)).clicked(){self.update_probe.cancel_install();}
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
        Self::sidebar_panel(ctx, en, |ui| {
                ui.label(egui::RichText::new(Text::SESSION.get(en)).small().strong().color(Self::MUTED));
                ui.add_space(5.0);
                let any_pending = self.pending_start_save.is_some() || self.starting.is_some() || self.stopping.is_some() || self.retry_stop_after_start;
                let destination = start_destination(&st);
                // The top-bar click can start an update earlier in this same frame.
                let update_in_progress=update_busy||self.update_probe.installing();
                let readiness=start_readiness::Readiness::evaluate(start_readiness::Gates{
                    exclusive_retirement_blocked:self.exclusive_handoff.blocks_start(),preview:self.preview,
                    update_in_progress,operation_pending:any_pending,h2_busy:self.h2_preview.busy(),
                    selection_locked:target_locked,destination_available:destination.is_some(),
                    video_mode_available:selected_mode_available,bitrate_valid:selected_bitrate_valid,
                });
                let can_start=readiness.can_start();
                let start_btn = egui::Button::new(egui::RichText::new(Text::StartVR.get(en)).strong().color(egui::Color32::from_rgb(10, 30, 30)))
                    .fill(Self::ACCENT)
                    .rounding(8.0)
                    .min_size(egui::vec2(ui.available_width().min(170.0), 40.0));
                let ordinary_start=readiness.start_button(ui,en,start_btn).clicked();
                readiness.details_ui(ui,en);
                let contrast_start=self.tab==Tab::Optics&&sdr_contrast_ui::draw(ui,en,can_start&&!ordinary_start,&st.video_codec,st.stream_fps,st.bitrate_mbps,&mut self.contrast_percent);
                let center_qp_start=self.tab==Tab::Optics&&crate::sdr_contrast_ui::draw_center_qp(ui,en,can_start&&!ordinary_start&&!contrast_start,&st.video_codec,st.stream_fps,st.bitrate_mbps);
                let hdr_pip_start=self.tab==Tab::Optics&&crate::sdr_contrast_ui::draw_hdr_pip(ui,en,
                    can_start&&!ordinary_start&&!contrast_start&&!center_qp_start&&!st.lan_selection&&destination.as_ref().is_some_and(|(serial,_)|serial.as_deref().is_some_and(|s|!s.is_empty())),
                    &st.video_codec,st.stream_fps,st.bitrate_mbps);
                let exclusive_codec=session_control::ExclusivePrimaryCodec::from_codec(&st.video_codec);
                let exclusive_start=self.tab==Tab::Optics&&ui.add_enabled(can_start&&!ordinary_start&&!contrast_start&&!center_qp_start&&!hdr_pip_start
                    &&!st.lan_selection&&exclusive_codec.is_some()&&audio_effective.selection==audio_ui::Selection::default()
                    &&destination.as_ref().is_some_and(|(serial,_)|serial.as_deref().is_some_and(|s|!s.is_empty())),
                    egui::Button::new(if en{"Start exclusive primary"}else{"Запуск с эксклюзивным телефоном"}))
                    .on_hover_text(if en{"One selected ADB phone, H.264/HEVC SDR, no audio. Stop and wait for exact retirement before selecting another phone; no automatic handoff."}else{"Один выбранный ADB-телефон, H.264/HEVC SDR, без звука. Перед сменой телефона останови сеанс и дождись подтверждения; автоматического переключения нет."}).clicked();
                let (view_menu_slot,view_menu_reading,companion)=if self.tab==Tab::Controller{
                    let reserved=(0..=3).contains(&st.xinput_slot)&&st.pad_map[6]==0&&st.pad_map[7]==0;
                    let start=ui.add_enabled(can_start&&!ordinary_start&&!st.lan_selection&&reserved,
                        egui::Button::new(if en{"Start with view menu"}else{"Запуск с VR-меню"}))
                        .on_hover_text(if en{"View only; requires a fixed connected controller slot and unmapped Back / Start. Hold both for 600 ms."}else{"Только просмотр: выбери конкретный слот и освободи Back / Start. Удерживай обе кнопки 600 мс."}).clicked();
                    let reading=ui.add_enabled(can_start&&!ordinary_start&&!start&&!st.lan_selection&&reserved,
                        egui::Button::new(if en{"Start reading menu"}else{"Запуск меню для чтения"}))
                        .on_hover_text(if en{"Experimental: stabilizes only the flat menu during tiny head motion. No HMD pose or world changes."}else{"Эксперимент: стабилизация только плоского меню при микродвижениях головы. Не меняет позу шлема или мир."}).clicked();
                    ui.separator();ui.small(if en{"Separate ADB companion phone (pointer only)"}else{"Отдельный телефон ADB (только указка)"});
                    if ui.add_enabled(!self.preview,egui::TextEdit::singleline(&mut self.companion_draft.serial).hint_text(if en{"Exact second ADB serial"}else{"Точный ADB ID второго телефона"})).changed(){self.companion_draft.clear();}
                    let primary=destination.as_ref().and_then(|(serial,_)|serial.as_deref());let now=Instant::now();
                    let can_companion=can_start&&!closing&&ctx.input(|i|i.focused)&&!ordinary_start&&!start&&!reading&&!st.lan_selection&&reserved&&self.companion_draft.eligible(primary,st.xinput_slot);
                    self.companion_draft.reconcile(can_companion);
                    if ui.add_enabled(can_companion,egui::Button::new(if en{"New one-time challenge"}else{"Новый одноразовый код"})).clicked(){self.companion_draft.prepare(primary,st.xinput_slot,now,session_control::companion_nonce());}
                    let ready=self.companion_draft.ready(primary,st.xinput_slot,now).map(str::to_owned);
                    if let Some(code)=&ready{ui.small(if en{"Enter this code on the second phone, arm locally, then Start."}else{"Введи код на втором телефоне, разреши указку, затем запусти."});ui.monospace(code);
                        if ui.add_enabled(can_companion,egui::Button::new(if en{"Copy code"}else{"Копировать код"})).clicked(){ui.output_mut(|o|o.copied_text=code.clone());}}
                    let companion_start=ui.add_enabled(can_companion&&ready.is_some(),egui::Button::new(if en{"Start with companion"}else{"Запуск с телефоном-указкой"})).clicked();
                    if companion_start{let c=self.companion_draft.take(primary,st.xinput_slot,now);(c.as_ref().map(|_|st.xinput_slot as u8),false,c)}
                    else if start||reading{self.companion_draft.clear();(Some(st.xinput_slot as u8),reading,None)}else{(None,false,None)}
                }else{self.companion_draft.clear();(None,false,None)};
                let direct_start=st.lan_selection&&ui.add_enabled(can_start&&!ordinary_start&&!contrast_start&&!center_qp_start&&!hdr_pip_start
                    && destination.as_ref().is_some_and(|(serial,ip)|serial.is_none()&&ip.as_deref().is_some_and(|s|s.parse::<Ipv4Addr>().is_ok_and(|v|v.is_private())))
                    &&audio_effective.selection==audio_ui::Selection::default(),
                    egui::Button::new(Text::StartDirectLan.get(en))).on_hover_text(Text::StartDirectLanHelp.get(en)).clicked();
                if ordinary_start||contrast_start||center_qp_start||hdr_pip_start||exclusive_start||direct_start||view_menu_slot.is_some() {
                    self.companion_draft.clear();
                    if let Some((serial, ip)) = destination {
                        self.cancel_stick();
                        // The normal launcher reads this file, not the staged
                        // widget values. Never start it with a stale profile.
                        let manual_wifi_start=serial.is_none() && ip.is_some() && st.serial.is_empty();
                        let audio_clock=if direct_start||exclusive_start{None}else{self.take_audio_clock_for_start(&serial,&ip,&audio_effective.selection)};
                        self.queue_start_save(&st.video_codec,st.bitrate_mbps,st.stream_fps,PendingStartSave{requested_at:Instant::now(),serial,ip,audio:audio_effective.selection.clone(),manual_wifi_start,audio_clock,contrast_percent:if contrast_start{self.contrast_percent}else{0},center_qp:center_qp_start,hdr_pip:hdr_pip_start,exclusive_primary:if exclusive_start{exclusive_codec}else{None},view_menu_slot,view_menu_reading,companion,direct_lan:direct_start});
                    }
                }
                if let Some((percent,sent))=self.owned_stages.as_ref().and_then(stage_telemetry::Session::contrast_snapshot){
                    ui.small(if en {
                        if sent{format!("SDR contrast {percent}%: first scene frame sent.")}else{format!("SDR contrast {percent}%: waiting for first scene frame.")}
                    }else{
                        if sent{format!("Контраст SDR {percent}%: первый кадр отправлен.")}else{format!("Контраст SDR {percent}%: ожидаю первый кадр.")}
                    });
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
                    if self.h2_preview.busy() {
                        // H2 owns only its child and pipe, never the ordinary launcher.
                        self.h2_preview.cancel();
                    } else {
                        self.retire_audio_clock();
                        self.cancel_stick();
                        self.revoke_optics();
                        self.clear_start_save(); // explicit Stop cancels unsent Start and its old result
                        self.session_outcome = None;
                        self.diagnostic_history.reset_scope(Instant::now());
                        self.owned_stages=None;self.owned_decoder=None;
                        self.stopping = Some(session_control::run(PathBuf::from(&self.root_dir), Operation::Stop, None, None));
                    }
                }
                match self.exclusive_handoff.view(){
                    exclusive_retirement::HandoffView::Idle=>{},
                    exclusive_retirement::HandoffView::Pending=>{
                        ui.small(if en{"Exclusive session: another Start is blocked until retirement."}else{"Эксклюзивный сеанс: новый запуск заблокирован до завершения."});
                    },
                    exclusive_retirement::HandoffView::Verified=>{
                        ui.label(egui::RichText::new(if en{"Decoder, phone tracking and driver IMU binding released (acknowledged)."}else{"Декодер, трекинг телефона и IMU-привязка освобождены (подтверждено)."}).color(Self::ACCENT));
                    },
                    exclusive_retirement::HandoffView::Unconfirmed=>{
                        ui.label(egui::RichText::new(if en{"Previous phone retirement is unconfirmed. Stop and check the old phone before starting again."}else{"Завершение прошлого сеанса не подтверждено. Останови его и проверь прежний телефон перед новым запуском."}).color(Self::AMBER));
                        if ui.add_enabled(!self.preview&&!any_pending&&!target_locked&&!st.driver_binding_fault&&!update_in_progress&&!self.h2_preview.busy(),
                            egui::Button::new(if en{"I checked the old phone is stopped"}else{"Я проверил, что прежний телефон остановлен"})).clicked(){
                            self.exclusive_handoff.acknowledge_manual(true);
                        }
                    },
                    exclusive_retirement::HandoffView::ManualAcknowledged=>{
                        ui.small(if en{"Manual check acknowledged; no automatic retirement proof."}else{"Ручная проверка принята; автоматического подтверждения нет."});
                    },
                }
                let (session, color) = self.session_status(en);
                let response = ui.label(egui::RichText::new(session).color(color).size(14.0));
                if st.ui_cfg_save_failed || st.stream_cfg_save_failed || st.win_cfg_save_failed {
                    ui.label(egui::RichText::new(Text::ConfigWriteRetry.get(en)).color(Self::AMBER));
                }
                if COMMAND_WORKER_UNAVAILABLE.load(Ordering::Acquire) {
                    ui.label(egui::RichText::new(Text::CommandWorkerUnavailable.get(en)).color(Self::AMBER));
                }
                if let Some((notice,hint))=queue_full_notice(st.command_overload_until,now,en){
                    ui.label(egui::RichText::new(notice).color(Self::AMBER)).on_hover_text(hint);
                }
                if let Some(outcome) = &self.session_outcome {
                    if !outcome.detail.is_empty() { response.on_hover_text(&outcome.detail); }
                    if let Some(code)=outcome.diagnostic{
                        ui.label(egui::RichText::new(format!("{} [{}:{}]",code.label(en),code.symbol(),code.id())).color(Self::AMBER))
                            .on_hover_text(code.hint(en));
                    }
                }

                diagnostic_snapshot::copy_button(ui,!self.preview,en,||{
                    // Read current raw binding and clock on the deliberate
                    // click, not the previously rendered diagnostic value.
                    let decoder_owned=decoder_owner_active(self.session_outcome.as_ref(),self.owned_stages.as_ref());
                    let (copied_rotation,copied_decoder,copied_binding,clicked_at)={
                        let shared=lock_unpoisoned(&self.state);
                        let clicked_at=Instant::now();
                        let active=allow_phone_probe&&!idle_probe&&!closing&&!self.preview&&self.selection_locked(&st,clicked_at)
                            &&self.starting.is_none()&&self.stopping.is_none()&&self.lan_scan.is_none();
                        let source=rotation_source_for_copy(&st,&shared,phone_key.as_ref(),&self.rotation_route,clicked_at,active,
                            |at,floor|phone_caps.as_ref()?.rotation_source_after(at,floor));
                        let decoder=decoder_for_copy(&st,&shared,phone_key.as_ref(),&self.rotation_route,clicked_at,active,
                            decoder_owned,self.owned_decoder.as_ref());
                        let binding=diagnostic_snapshot::BindingEvidence::observe(shared.driver_ok,shared.driver_binding_fault,
                            shared.driver_binding.map(|(at,ip)|(at,ip.is_some())),clicked_at);
                        (source,decoder,binding,clicked_at)
                    };
                    diagnostic_snapshot::Snapshot::capture_with_clock(self.session_outcome.as_ref(),st.driver_sample,
                        self.owned_stages.as_ref(),copied_decoder,copied_rotation,clicked_at,stage_telemetry::ticks).with_binding_evidence(copied_binding).with_exclusive_handoff(self.exclusive_handoff.current_view()).json()
                });
                // Start/Stop can change the owner earlier in this same frame.
                // Recheck the shared revision and current path without adding a sample.
                let (history_at,history_scope,history_driver)=self.pc_history_context();
                self.diagnostic_history.reconcile_for_copy(history_at,history_scope,history_driver);
                match diagnostic_snapshot::history_controls(ui,!self.preview&&!closing,en,&self.diagnostic_history) {
                    diagnostic_snapshot::HistoryAction::SetEnabled(enabled)=>{
                        let (at,scope,_)=self.pc_history_context();
                        self.diagnostic_history.set_enabled(enabled,at);
                        self.diagnostic_history.reconcile(at,scope);
                    }
                    diagnostic_snapshot::HistoryAction::SetRetainOnFailure(enabled)=>{
                        let (at,scope,_)=self.pc_history_context();
                        self.diagnostic_history.set_retain_on_failure(enabled,at);
                        self.diagnostic_history.reconcile(at,scope);
                    }
                    diagnostic_snapshot::HistoryAction::Copy=>{
                        let (at,scope,driver)=self.pc_history_context();
                        if let Some(text)=self.diagnostic_history.json(at,scope,driver) {
                            let fence=self.diagnostic_history.copy_fence();
                            // Reobserve current owner/route and expiry after formatting.
                            // If even one row expired, refuse this candidate; a later
                            // deliberate click can export the remaining observations.
                            let (checked_at,checked_scope,checked_driver)=self.pc_history_context();
                            self.diagnostic_history.reconcile_for_copy(checked_at,checked_scope,checked_driver);
                            if checked_scope==scope && fence.is_some() && self.diagnostic_history.copy_fence()==fence {
                                ui.output_mut(|o|o.copied_text=text);
                            }
                        }
                    }
                    diagnostic_snapshot::HistoryAction::None=>{}
                }
                if !self.preview&&!closing&&self.diagnostic_history.enabled(){
                    let (at,scope,driver)=self.pc_history_context();
                    self.diagnostic_history.reconcile_for_copy(at,scope,driver);
                    self.diagnostic_history.show_chart(ui,en,at);
                }
                diagnostic::catalog_ui(ui,en,!self.preview&&!closing,self.session_outcome.as_ref().and_then(|o|o.diagnostic));
                self.local_port_probe.ui(ui,!self.preview&&!closing,en);
                self.firewall_probe.ui(ui,!self.preview&&!closing,en);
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
                    if ui.add(button).clicked() {self.select_tab(tab,&mut pad_current);}
                    ui.add_space(1.0);
                }
            });

        // A same-frame Start/Stop, update or tab switch may retire a
        // pending USB observation. Reconcile even when the card is hidden.
        let usb_allowed=self.usb_topology_allowed(ctx,closing,update_busy);
        self.usb_topology_probe.reconcile(usb_allowed,Instant::now());

        // Main Content Area
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Self::BG).inner_margin(egui::Margin::symmetric(16.0, 12.0)))
            .show(ctx, |ui| {
            let panel_width=Self::bounded_width(ui).min(1600.0);
            if !self.preview&&!closing&&ctx.input(|i|i.focused){
                // The jump is just navigation. Use the same cleanup path as
                // the sidebar and consume the exact anchor in this frame.
                ui.horizontal_wrapped(|ui|{
                    ui.heading(self.tab.title().get(en));
                    settings_jump::toggle(ui,en);
                });
                if let Some(target)=settings_jump::contents(ui,en){
                    self.select_tab(target.tab(),&mut pad_current);
                    self.usb_topology_probe.reconcile(self.usb_topology_allowed(ctx,closing,update_busy),Instant::now());
                    settings_jump::request(ctx,target);
                    ctx.request_repaint();
                }
            }else{
                settings_jump::clear(ctx);
                ui.heading(self.tab.title().get(en));
            }
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt(("page-scroll",self.tab as u8)).auto_shrink([false,false]).show(ui, |ui| {
                let page_width=panel_width.min(Self::bounded_width(ui));
                Self::constrain_width(ui,page_width);
                ui.add_space(3.0);
                ui.add_enabled_ui(!self.preview || self.tab == Tab::Dashboard, |ui| {
                match self.tab {
                    Tab::Dashboard => {
                        self.start_troubleshooting(ui,en,closing);
                        let (at,route,driver)=self.pc_history_context();
                        let native=driver.and_then(|sample|sample.fresh_pc_observation_at(at,None))
                            .is_some_and(|sample|sample.path==Some(telemetry::FrameDeliveryPath::NativeGpu));
                        Self::metric_card(ui,Text::AdviceTitle.get(en),|ui|{
                            let _=self.adaptive_advice.ui(ui,en,!self.preview&&!closing,
                                self.owned_stages.as_ref(),route,native);
                        });
                        Self::metric_card(ui,Text::PresentCadenceTitle.get(en),|ui|{
                            let scope=if !closing&&!update_busy&&ctx.input(|i|i.focused){self.appkey_scene_scope()}else{None};
                            self.present_cadence.draw(ui,en,scope.as_ref());
                        });
                        Self::metric_card(ui,Text::RenderTimingTitle.get(en),|ui|{
                            let scope=if !closing&&!update_busy&&ctx.input(|i|i.focused){self.appkey_scene_scope()}else{None};
                            self.render_timing_evidence.draw(ui,en,scope.as_ref());
                        });
                        Self::metric_card(ui,Text::PhoneTripTitle.get(en),|ui|{
                            let scope=if !closing&&!update_busy&&ctx.input(|i|i.focused)&&rotation_floor.is_some(){self.appkey_scene_scope().filter(|s|s.revision==rotation_revision)}else{None};
                            let at=Instant::now();let trip=rotation_floor.and_then(|floor|phone_caps.as_ref()?.control_trip?.current_after(at,floor));
                            self.phone_control_trip.draw(ui,en,scope.as_ref(),phone_key.as_ref(),trip,at);
                        });
                        ui.add_space(6.0);
                        Self::responsive_columns(ui, page_width, 850.0, |ui, column| {
                            if column == 0 {
                                settings_jump::anchor(ui,settings_jump::Target::Devices);
                                Self::metric_card(ui, Text::Devices.get(en), |ui| {
                                Self::health(ui, en, Text::Driver.get(en), st.driver_ok);
                                Self::health(ui, en, Text::TitleOverlay.get(en), st.overlay_ok);
                                let skeleton = if !st.driver_ok { "—" } else if st.kinect_tracking {
                                    Text::Tracking.get(en)
                                } else { Text::NotTracking.get(en) };
                                Self::metric(ui, "Kinect", skeleton, if st.kinect_tracking { Self::ACCENT } else { Self::MUTED });
                            });
                                ui.add_space(6.0);
                                settings_jump::anchor(ui,settings_jump::Target::PhoneStatus);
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
                                Self::metric(ui,Text::PhoneRotationSource.get(en),format_rotation_source(rotation_source,en),
                                    if matches!(rotation_source,Some(phone_hdr::RotationSource::Game|phone_hdr::RotationSource::Fused)) {Self::INK} else {Self::MUTED});
                                ui.add_space(3.0);
                                ui.horizontal_wrapped(|ui| {
                                    let input_width = (ui.available_width() - 205.0).clamp(120.0,340.0);
                                    let field = egui::TextEdit::singleline(&mut self.adb_target)
                                        .hint_text(Text::AdbTargetHint.get(en)).char_limit(128).desired_width(input_width);
                                    let input = ui.add_enabled(!target_locked, field);
                                    let submit = ui.add_enabled(!target_locked,
                                        egui::Button::new(if target_changed { Text::Save.get(en) }
                                            else if st.lan_selection { Text::LanEnableAdb.get(en) } else { Text::Retry.get(en) }));
                                    if submit.clicked() || (!target_locked && input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                                        self.set_adb_target();
                                    }
                                    let inventory_now=Instant::now();
                                    let inventory_scope=self.adb_inventory_allowed(ctx,closing,update_busy,inventory_now).then_some(self.adb_target.as_str());
                                    self.adb_inventory.button(ui,en,inventory_scope,inventory_now);
                                });
                                let inventory_now=Instant::now();
                                let inventory_scope=self.adb_inventory_allowed(ctx,closing,update_busy,inventory_now).then_some(self.adb_target.as_str());
                                if let Some(draft)=self.adb_inventory.ui(ui,en,inventory_scope,inventory_now){
                                    // Draft only. Existing explicit Save/Retry handles connection and persistence.
                                    self.adb_target=draft;
                                }
                                if st.adb_target.is_empty() && !self.preview {
                                    ui.label(egui::RichText::new(Text::SingleUSBDeviceMode.get(en)).size(14.0).color(Self::MUTED));
                                }
                                if st.driver_binding_fault {
                                    ui.label(egui::RichText::new(Text::LanBindingUnconfirmed.get(en)).color(Self::AMBER));
                                } else if let Some(bound) = current_driver_binding(&st, now) {
                                    ui.label(format!("{}: {bound}", Text::LanActiveBinding.get(en)));
                                    if st.phone_ip.is_empty() {
                                        ui.label(egui::RichText::new(Text::LanBindingMismatch.get(en)).color(Self::AMBER));
                                    }
                                }
                                self.draw_lan_discovery(ui, &st, en, target_locked, idle_caps_possible,closing);
                            });
                            } else {
                                settings_jump::anchor(ui,settings_jump::Target::VideoStatus);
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
                                ui.label(egui::RichText::new(format_phone_extensions(phone_caps.as_ref(),now,en)).size(14.0).color(Self::MUTED));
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
                                if let Some(code)=self.owned_stages.as_ref().and_then(|owner|owner.adapter_failure()){
                                    Self::metric(ui,if en{"Last native adapter failure"}else{"Последняя ошибка GPU-адаптера"},code.label(en),Self::AMBER);
                                    Self::help(ui,code.hint(en));
                                    Self::help(ui,if en{"This describes the owned native startup attempt, not proof of the fallback path."}
                                        else{"Это результат попытки запуска NVENC, а не подтверждение резервного пути."});
                                }
                                if let Some((published, drops)) = st.driver_sample.and_then(|sample| sample.native_counters_at_poll(now)) {
                                    Self::metric(ui, Text::NativeGpuPublishedDropped.get(en), format!("{published} / {drops}"), Self::INK);
                                }
                                if let Some(d)=decoder_status{
                                    let scope=if d.local_only{if en{"Phone decoder (loopback; sender unverified)"}else{"Декодер телефона (loopback; отправитель не подтверждён)"}}else{if en{"Phone decoder (selected LAN route)"}else{"Декодер телефона (выбранный LAN-маршрут)"}};
                                    Self::metric(ui,scope,format!("{:.2} s",d.interval.as_secs_f64()),Self::INK);
                                    let queued=if d.complete_au{if en{"Queued access units"}else{"Поставлено AU"}}else{if en{"Queued VCL NAL units"}else{"Поставлено VCL NAL"}};
                                    Self::metric(ui,queued,d.queued.to_string(),Self::INK);
                                    let input_rate=d.input_mbps();
                                    let value=input_rate.map(|r|format!("{r:.1}{}",Text::Mbps.get(en))).unwrap_or_else(||Text::NativeScenePayloadRateUnknown.get(en).into());
                                    Self::metric(ui,Text::PhoneDecoderInputRate.get(en),value,if input_rate.is_some(){Self::INK}else{Self::MUTED});
                                    Self::help(ui,Text::PhoneDecoderInputRateHelp.get(en));
                                    Self::metric(ui,if en{"Input timeouts / too large"}else{"Таймауты / слишком большие входы"},format!("{} / {}",d.timeouts,d.too_large),Self::INK);
                                    Self::metric(ui,if en{"Decoded ready / coalesced"}else{"Готовые / объединённые выходы"},format!("{} / {}",d.ready,d.coalesced),Self::INK);
                                    Self::metric(ui,if en{"Stale/duplicate presentation frames"}else{"Отброшено старых / повторных кадров"},
                                        d.stale_pts_dropped.map(|n|n.to_string()).unwrap_or_else(||(if en{"Unknown"}else{"Нет данных"}).into()),Self::INK);
                                    Self::metric(ui,if en{"Surface submissions (not display FPS)"}else{"Отправлено в Surface (не FPS дисплея)"},d.submitted.to_string(),Self::INK);
                                }
                                if path==Some(FrameDeliveryPath::NativeGpu) {
                                    let (stage,age_drops,rate)=self.owned_stages.as_ref().map(|owner|owner.video_metrics_with_clock(stage_telemetry::ticks)).unwrap_or_default();
                                    let value=rate.map(|r|format!("{:.1}{} · {} AU / {:.2} s",r.mbps(),Text::Mbps.get(en),r.frames,r.duration_ms as f64/1000.)).unwrap_or_else(||Text::NativeScenePayloadRateUnknown.get(en).into());
                                    Self::metric(ui,Text::NativeScenePayloadRate.get(en),value,if rate.is_some(){Self::INK}else{Self::MUTED});
                                    Self::help(ui,Text::NativeScenePayloadRateHint.get(en));
                                    if let Some(d)=age_drops{
                                        Self::metric(ui,if en{"Native stale drops (encode / send)"}else{"Старые кадры NVENC (до кодирования / отправки)"},
                                            format!("{} / {}",d.before_encode,d.before_send),Self::INK);
                                        if let Some(recent)=d.interval{
                                            Self::metric(ui,if en{"Recent stale drops (encode / send)"}else{"Новые просроченные кадры (кодирование / отправка)"},
                                                format!("{} / {} ({:.2} s)",recent.before_encode,recent.before_send,recent.duration_ms as f64/1000.0),
                                                if recent.before_encode>0||recent.before_send>0{Self::AMBER}else{Self::INK});
                                            if recent.before_encode>0{
                                                Self::help(ui,if en{"Frames expired before encoding. Check render load or reduce the stream resolution."}
                                                    else{"Кадры устаревают до кодирования. Проверь нагрузку рендера или снизь разрешение потока."});
                                            }
                                            if recent.before_send>0{
                                                Self::help(ui,if en{"Frames expired after encoding. Check encoding and local send pressure; this does not prove a network fault."}
                                                    else{"Кадры устаревают после кодирования. Проверь нагрузку кодирования и отправки; это не доказывает проблему сети."});
                                            }
                                        }
                                    }
                                    if let Some(stage)=stage{
                                        let labels=if en{["Publication → encode entry","Encode entry → lock","Lock → local TCP send","PC total"]}else{["Публикация → начало кодирования","Начало кодирования → lock","Lock → отправка TCP на ПК","Итого на ПК"]};
                                        for (label,us) in labels.into_iter().zip(stage.us){Self::metric(ui,label,format!("{:.2} ms p95",us as f64/1000.0),Self::INK);}
                                        Self::help(ui,&format!("{}: {}",if en{"Scene samples (last report interval; not end-to-end)" }else{"Кадры сцены (последний интервал; не сквозная задержка)"},stage.count));
                                    }
                                    if let Some(vram)=self.owned_stages.as_ref().and_then(|owner|owner.vram_snapshot_with_clock(stage_telemetry::ticks)){
                                        let (label,tone)=match vram.pressure{
                                            stage_telemetry::VramPressure::Normal=>(if en{"Normal"}else{"Норма"},Self::INK),
                                            stage_telemetry::VramPressure::Elevated=>(if en{"Elevated (budget shrink)"}else{"Повышено (сжатие бюджета)"},Self::AMBER),
                                            stage_telemetry::VramPressure::High=>(if en{"High"}else{"Высокое"},Self::AMBER),
                                            stage_telemetry::VramPressure::OverBudget=>(if en{"Over budget"}else{"Превышен бюджет"},Self::AMBER),
                                            stage_telemetry::VramPressure::Unknown=>(if en{"Unknown"}else{"Неизвестно"},Self::MUTED),
                                        };
                                        // Unknown means the native query failed/unavailable; its zero fields are placeholders, not measurements.
                                        let value=if vram.pressure==stage_telemetry::VramPressure::Unknown{label.into()}
                                            else{format!("{label} ({:.1}% / -{:.1}%)",vram.usage_pm as f64/10.0,vram.shrink_pm as f64/10.0)};
                                        Self::metric(ui,if en{"GPU VRAM pressure (advisory)"}else{"Давление VRAM GPU (совет)"},value,tone);
                                        if vram.suggest_lower_scale && !self.adaptive_advice.enabled(){
                                            Self::help(ui,if en{"High VRAM pressure: consider lowering render scale before blaming Wi-Fi."}else{"Высокое давление VRAM: сначала проверь масштаб рендера, прежде чем винить Wi-Fi."});
                                        }
                                    }else{
                                        Self::help(ui,if en{"GPU VRAM pressure unavailable (requires fresh telemetry from updated native helper)."}else{"Давление VRAM недоступно (нужна свежая телеметрия обновлённого GPU-помощника)."});
                                    }
                                }
                                // Keep opt-in VRAM history alongside native video metrics,
                                // not ahead of the primary device/phone/video cards.
                                let (history_at,history_route,history_driver)=self.pc_history_context();
                                let history_native=history_driver.and_then(|sample|sample.fresh_pc_observation_at(history_at,None))
                                    .is_some_and(|sample|sample.path==Some(FrameDeliveryPath::NativeGpu));
                                self.vram_history.ui(ui,en,!self.preview&&!closing&&!update_busy&&ctx.input(|i|i.focused),
                                    self.owned_stages.as_ref(),history_route,history_native);
                                if let Some(drops)=st.driver_sample.and_then(|sample|sample.pipe_stale_drops_at_poll(now)){
                                    Self::metric(ui,if en{"Raw stale scene drops (driver run)"}else{"Отброшено старых кадров FFmpeg (за запуск драйвера)"},drops.to_string(),Self::INK);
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
                                let pose_known=st.driver_sample.is_some_and(|sample|sample.imu_reported_age_current(now));
                                let pose = if pose_known { format!("{:+.0}°   {:+.0}°   {:+.0}°", st.yaw, st.pitch, st.roll) } else { "—  /  —  /  —".into() };
                                Self::metric(ui, Text::YawPitchRoll.get(en), pose, if pose_known { Self::ACCENT } else { Self::MUTED });
                                if st.imu_alive&&!pose_known{Self::help(ui,Text::ImuAgeUnknown.get(en));}
                                let can_recenter=self.measured_action_permit(&st,now).is_some();
                                if ui.add_enabled(can_recenter, egui::Button::new(Text::Recenter.get(en))).clicked() {
                                    if let Some(permit)=self.measured_action_permit(&st,Instant::now()){
                                        send_phone_cmd_guarded(&st.phone_ip,"RECENTER",&permit);
                                        lock_unpoisoned(&self.state).last_log = Some(Notice::Message(Text::RecenterRequested));
                                    }
                                }
                                if !can_recenter{Self::help(ui,Text::ImuMeasuredActionUnavailable.get(en));}
                            });
                                ui.add_space(6.0);
                                settings_jump::anchor(ui,settings_jump::Target::RoomFloor);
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
                                } else {
                                    Self::metric(ui, Text::ValidDepthLCR.get(en), "—", Self::MUTED);
                                }
                                // The grid has its own validated evidence and age;
                                // it must not be hidden by a missing legacy L/C/R field.
                                let coverage=depth_quality::GridPresentation::from_sample(st.driver_sample,now);
                                ui.label(egui::RichText::new(if en { "Depth grid 3×3 · camera image" } else { "Сетка глубины 3×3 · изображение камеры" }).color(Self::INK));
                                if let Some(grid)=coverage {
                                    egui::Grid::new("depth_grid9_camera_image").spacing(egui::vec2(12.,4.)).show(ui,|ui| {
                                        ui.label("");
                                        for title in if en {["Left","Center","Right"]} else {["Лево","Центр","Право"]} { ui.label(egui::RichText::new(title).color(Self::MUTED)); }
                                        ui.end_row();
                                        for (row,title) in (if en {["Top","Middle","Bottom"]} else {["Верх","Середина","Низ"]}).into_iter().enumerate() {
                                            ui.label(egui::RichText::new(title).color(Self::MUTED));
                                            for col in 0..3 {
                                                let cell=grid.cells[row][col];
                                                ui.label(egui::RichText::new(format!("{}%",cell.percent)).monospace().color(if cell.flagged_edge {Self::AMBER} else {Self::INK}));
                                            }
                                            ui.end_row();
                                        }
                                    });
                                    if grid.low_edge_bits!=0 {
                                        Self::help(ui,if en {"Highlighted cells border a reported low-coverage edge. Check image framing and depth visibility; cause is unknown."} else {"Выделенные ячейки примыкают к краю с низким покрытием. Проверь кадрирование и видимость глубины; причина неизвестна."});
                                    }
                                } else {
                                    Self::help(ui,if en {"Current depth grid unavailable."} else {"Актуальная сетка глубины недоступна."});
                                }
                                ui.label(egui::RichText::new(Text::DepthStabilityTitle.get(en)).color(Self::INK));
                                if let Some(window)=st.driver_sample.and_then(|sample|sample.depth_stability(now)){
                                    ui.weak(format!("{}: {} · {:.2} s · {}: {} ms",Text::DepthStabilitySamples.get(en),window.count,f64::from(window.span_ms)/1000.,Text::DepthStabilityAge.get(en),window.age_ms));
                                    egui::Grid::new("depth_stability_range").spacing(egui::vec2(12.,4.)).show(ui,|ui|{
                                        for row in 0..3{for col in 0..3{let (lo,hi)=window.ranges[row*3+col];ui.monospace(format!("{lo}–{hi}%"));}ui.end_row();}
                                    });
                                }else{ui.weak(Text::DepthStabilityUnavailable.get(en));}
                                Self::help(ui,Text::DepthStabilityHint.get(en));
                                ui.label(egui::RichText::new(Text::DepthPairTitle.get(en)).color(Self::INK));
                                if let Some(pair)=st.driver_sample.and_then(|sample|sample.depth_pair(now)){
                                    ui.weak(format!("{}: {} · {:.2} s · {}: {} ms",Text::DepthStabilitySamples.get(en),pair.count,f64::from(pair.span_ms)/1000.,Text::DepthStabilityAge.get(en),pair.age_ms));
                                    ui.monospace(format!("{}: {} · {}: {} · {}: {}",Text::DepthPairEqual.get(en),pair.equal,Text::DepthPairEarlier.get(en),pair.depth_earlier,Text::DepthPairLater.get(en),pair.depth_later));
                                }else{ui.weak(Text::DepthStabilityUnavailable.get(en));}
                                Self::help(ui,Text::DepthPairHint.get(en));
                                Self::help(ui, Text::MissingDepthDoesNotMeanClearSpace.get(en));
                                let floor = st.driver_sample.and_then(|sample| sample.floor_distance(now))
                                    .map(|distance| format!("{distance:.3} {}", Text::M.get(en))).unwrap_or_else(|| "—".into());
                                Self::metric(ui, Text::KinectFloorPlane.get(en), floor, Self::INK);
                                Self::metric(ui, Text::OffsetSetting.get(en), format!("{:+.2} {}", st.kinect_height, Text::M.get(en)), Self::INK);
                                ui.label(egui::RichText::new(Text::PhysicalAndVRFloorsNotVerifiedAgainst.get(en)).size(14.0).color(Self::MUTED));
                            });
                                ui.add_space(6.0);
                                settings_jump::anchor(ui,settings_jump::Target::Session);
                                Self::card(ui, Text::SESSION.get(en), |ui| {
                                    ui.horizontal_wrapped(|ui| {
                            if ui.add_enabled(!self.preview && !st.serial.is_empty(), egui::Button::new(Text::OpenOnPhone.get(en))).clicked() {
                                self.open_phone(&st.serial);
                            }
                            let binding_mismatch = current_driver_binding(&st, now).is_some() && st.phone_ip.is_empty();
                            let phone_ready = st.phone_connected && !st.phone_ip.is_empty();
                            if ui.add_enabled(self.pad_map_work.is_none() && !self.preview && !binding_mismatch && (st.driver_ok || st.overlay_ok || phone_ready), egui::Button::new(Text::ApplySettings.get(en))).clicked() {
                                if st.driver_ok { apply_saved_driver_cfg(&st,sensor_controls_allowed); }
                                if st.overlay_ok { apply_saved_overlay_cfg(&st,sensor_controls_allowed); }
                                let phone_skipped=if phone_ready {
                                    !self.send_phone_setting(&st,if st.lang_en {"LANG EN"}else{"LANG RU"},false)
                                } else {!st.phone_ip.is_empty()&&self.phone_session_uncertain(&st,Instant::now())};
                                lock_unpoisoned(&self.state).last_log = Some(Notice::Message(if phone_skipped {Text::PhoneSettingSkipped}
                                    else if !sensor_controls_allowed && (st.driver_ok||st.overlay_ok){Text::KinectSensorSettingsPartial}else{Text::SettingsSentToRespondingModules}));
                            }
                            if ui.add_enabled(!self.preview && st.driver_ok, egui::Button::new(Text::ResetFloorOffset.get(en))).clicked() {
                                let mut g = lock_unpoisoned(&self.state);
                                g.kinect_height = 0.0;
                                self.persist_ui_cfg(g);
                                send_udp(DRIVER_PORT, "KINECT_HEIGHT_ZERO");
                            }
                            if ui.add_enabled(sensor_controls_allowed && !self.preview && st.driver_ok && !st.kinect_motor_locked, egui::Button::new(Text::LevelKinect.get(en))).clicked() {
                                lock_unpoisoned(&self.state).tilt_target = 0;
                                send_udp(DRIVER_PORT, "KINECT_TILT_ZERO");
                            }
                        });
                                });
                            }
                        });
                        settings_jump::anchor(ui,settings_jump::Target::AndroidReport);
                        Self::card(ui,Text::AndroidReportTitle.get(en),|ui|{
                            android_local_report_ui::draw(ui,en,&mut self.android_local_report,!closing&&!self.preview&&!update_busy&&ctx.input(|i|i.focused));
                        });
                    }

                    Tab::Optics => {
                        Self::responsive_columns(ui, page_width, 970.0, |ui, column| {
                            if column == 0 {
                        settings_jump::anchor(ui,settings_jump::Target::Optics);
                        Self::card(ui, Text::PhoneOpticsDisplay.get(en), |ui| {
                            let manual = self.profile_session.manual_permit(Instant::now());
                            Self::help(ui, Text::ProfileManualOnly.get(en));
                            if manual.is_none() { Self::help(ui,Text::ProfileRouteUnavailable.get(en)); }
                            ui.add_enabled_ui((manual.is_some() && self.profile_work.is_none()) || self.preview, |ui| {
                            let mut changed_ipd = false;
                            let mut stopped_ipd = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::InterpupillaryDistanceIPDMm.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.ipd_mm, 50.0..=80.0).step_by(0.5));
                                if r.changed() { changed_ipd = true; }
                                if r.drag_stopped() { stopped_ipd = true; }
                            });
                            if changed_ipd {
                                self.profile_recipe.retire_undo();
                                lock_unpoisoned(&self.state).ipd_mm = st.ipd_mm;
                                if let Some(permit)=&manual { send_udp_guarded(DRIVER_PORT,&format!("SET_IPD {:.4}", st.ipd_mm / 1000.0),permit); }
                            }
                            let _ = stopped_ipd;

                            let mut changed_neck = false;
                            let mut stopped_neck = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::HeadNeckPivotOffsetCm.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.neck_offset_cm, 0.0..=15.0).step_by(0.5));
                                if r.changed() { changed_neck = true; }
                                if r.drag_stopped() { stopped_neck = true; }
                            });
                            if changed_neck {
                                self.profile_recipe.retire_undo();
                                lock_unpoisoned(&self.state).neck_offset_cm = st.neck_offset_cm;
                                if let Some(permit)=&manual { send_udp_guarded(DRIVER_PORT,&format!("SET_NECK_OFFSET {:.3}", st.neck_offset_cm / 100.0),permit); }
                            }
                            let _ = stopped_neck;

                            let mut changed_scale = false;
                            let mut stopped_scale = false;
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::LensImageScale.get(en));
                                let r = ui.add(egui::Slider::new(&mut st.lens_scale, 0.50..=1.50).step_by(0.01));
                                if r.changed() { changed_scale = true; }
                                if r.drag_stopped() { stopped_scale = true; }
                            });
                            if changed_scale {
                                self.profile_recipe.retire_undo();
                                lock_unpoisoned(&self.state).lens_scale = st.lens_scale;
                                let cmd = format!("SCALE {:.2}", st.lens_scale);
                                if let Some(permit)=&manual { send_phone_cmd_udp_guarded(&st.phone_ip,&cmd,permit); self.optics_pending.set(0,&st.phone_ip,cmd,now,permit.clone()); }
                            }
                            if stopped_scale {
                                if let Some((cmd,permit))=self.optics_pending.take(0,&st.phone_ip,now,true) { send_phone_cmd_guarded(&st.phone_ip,&cmd,&permit); }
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
                                self.profile_recipe.retire_undo();
                                lock_unpoisoned(&self.state).offset_y = st.offset_y;
                                let cmd = format!("OFFSET_Y {}", st.offset_y);
                                if let Some(permit)=&manual { send_phone_cmd_udp_guarded(&st.phone_ip,&cmd,permit); self.optics_pending.set(1,&st.phone_ip,cmd,now,permit.clone()); }
                            }
                            if stopped_off {
                                if let Some((cmd,permit))=self.optics_pending.take(1,&st.phone_ip,now,true) { send_phone_cmd_guarded(&st.phone_ip,&cmd,&permit); }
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
                                self.profile_recipe.retire_undo();
                                lock_unpoisoned(&self.state).divider_px = st.divider_px;
                                let cmd = format!("DIVIDER {}", st.divider_px);
                                if let Some(permit)=&manual { send_phone_cmd_udp_guarded(&st.phone_ip,&cmd,permit); self.optics_pending.set(2,&st.phone_ip,cmd,now,permit.clone()); }
                            }
                            if stopped_div {
                                if let Some((cmd,permit))=self.optics_pending.take(2,&st.phone_ip,now,true) { send_phone_cmd_guarded(&st.phone_ip,&cmd,&permit); }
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
                                self.profile_recipe.retire_undo();
                                lock_unpoisoned(&self.state).ipd_shift = st.ipd_shift;
                                let cmd = format!("IPD_SHIFT {}", st.ipd_shift);
                                if let Some(permit)=&manual { send_phone_cmd_udp_guarded(&st.phone_ip,&cmd,permit); self.optics_pending.set(3,&st.phone_ip,cmd,now,permit.clone()); }
                            }
                            if stopped_shift {
                                if let Some((cmd,permit))=self.optics_pending.take(3,&st.phone_ip,now,true) { send_phone_cmd_guarded(&st.phone_ip,&cmd,&permit); }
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
                                self.profile_recipe.retire_undo();
                                lock_unpoisoned(&self.state).hud_scale = st.hud_scale;
                                let cmd = format!("UI_SCALE {:.2}", st.hud_scale);
                                if let Some(permit)=&manual { send_phone_cmd_udp_guarded(&st.phone_ip,&cmd,permit); self.optics_pending.set(4,&st.phone_ip,cmd,now,permit.clone()); }
                            }
                            if stopped_hud {
                                if let Some((cmd,permit))=self.optics_pending.take(4,&st.phone_ip,now,true) { send_phone_cmd_guarded(&st.phone_ip,&cmd,&permit); }
                            }

                            ui.add_space(10.0);
                            ui.horizontal_wrapped(|ui| {
                                let flip_lbl = if st.flip_180 { Text::Text180FlipON.get(en) } else { Text::Text180FlipOFF.get(en) };
                                if Self::choice(ui, st.flip_180, flip_lbl).clicked() {
                                    self.profile_recipe.retire_undo();
                                    st.flip_180 = !st.flip_180;
                                    lock_unpoisoned(&self.state).flip_180=st.flip_180;
                                    if let Some(permit)=&manual {send_phone_cmd_guarded(&st.phone_ip,if st.flip_180 {"SET_FLIP 1"} else {"SET_FLIP 0"},permit);}
                                }
                                let roll_lbl = if st.roll_inv { Text::InvertRollON.get(en) } else { Text::InvertRollOFF.get(en) };
                                if Self::choice(ui, st.roll_inv, roll_lbl).clicked() {
                                    self.profile_recipe.retire_undo();
                                    st.roll_inv = !st.roll_inv;
                                    lock_unpoisoned(&self.state).roll_inv=st.roll_inv;
                                    if let Some(permit)=&manual {send_phone_cmd_guarded(&st.phone_ip,if st.roll_inv {"ROLL_INV 1"} else {"ROLL_INV 0"},permit);}
                                }
                                if ui.button(Text::ResetLensSettings.get(en)).clicked() {
                                    self.profile_recipe.retire_undo();
                                    self.optics_pending=OpticsPending::default();
                                    let mut neutral=state_optics(&AppState::default()); neutral.flip=st.flip_180; neutral.roll=st.roll_inv;
                                    set_state_optics(&mut st,neutral); set_state_optics(&mut lock_unpoisoned(&self.state),neutral);
                                    if let Some(permit)=&manual {self.send_optical_draft(&st,permit);}
                                }
                                if ui.button(Text::ProfileApplyDraft.get(en)).clicked() {
                                    self.profile_recipe.retire_undo();
                                    self.optics_pending=OpticsPending::default();
                                    if let Some(permit)=&manual {self.send_optical_draft(&st,permit);}
                                }

                            });
                            });
                            ui.separator();
                            Self::help(ui,Text::ProfileIdentityHelp.get(en));
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui,Text::ProfileName.get(en));
                                if ui.add(egui::TextEdit::singleline(&mut self.profile_slug).char_limit(32).desired_width(140.0)).changed() {
                                    self.revoke_optics(); set_state_optics(&mut st,state_optics(&AppState::default()));
                                }
                            });
                            let available=!self.preview && self.profile_work.is_none() && self.profile_session.profile_permit(Instant::now()).is_some();
                            ui.horizontal_wrapped(|ui| {
                                if ui.add_enabled(available,egui::Button::new(Text::ProfileLoad.get(en))).clicked() {self.begin_profile_action(ProfileAction::Load,state_optics(&st));}
                                if ui.add_enabled(available,egui::Button::new(Text::ProfileCreate.get(en))).clicked() {self.begin_profile_action(ProfileAction::Create,state_optics(&st));}
                                if ui.add_enabled(available,egui::Button::new(Text::ProfileOverwrite.get(en))).clicked() {self.begin_profile_action(ProfileAction::Overwrite,state_optics(&st));}
                                if ui.add_enabled(available,egui::Button::new(Text::ProfileRollback.get(en))).clicked() {self.begin_profile_action(ProfileAction::Rollback,state_optics(&st));}
                                if ui.add_enabled(available,egui::Button::new(Text::ProfileBrowseImport.get(en))).clicked() {self.begin_profile_action(ProfileAction::BrowseImports,state_optics(&st));}
                            });
                            self.draw_import_panel(ui,en);
                            let recipe_allowed=recipe_allowed&&!update_busy&&self.profile_work.is_none()&&self.import_panel.is_none()
                                &&self.starting.is_none()&&self.stopping.is_none()&&!self.retry_stop_after_start;
                            let permit=recipe_allowed.then(||self.profile_session.profile_permit(Instant::now())).flatten();
                            if let Some(confirm)=profile_recipe_ui::draw(ui,en,&mut self.profile_recipe,permit.as_ref(),state_optics(&st)){
                                if self.accept_portable_recipe(&mut st,confirm){self.profile_feedback=Some(Text::RecipeDraftLoaded);}
                                else{self.profile_feedback=Some(Text::ProfileStale);}
                            }
                            if self.profile_recipe.undo_available(permit.as_ref(),profile_recipe::Draft::capture(&st),st.driver_binding_revision,Instant::now()) {
                                ui.small(Text::RecipeUndoHelp.get(en));
                                if ui.button(Text::RecipeUndo.get(en)).clicked(){
                                    self.profile_feedback=Some(if self.undo_portable_recipe(&mut st){Text::RecipeUndone}else{Text::ProfileStale});
                                }
                            }
                            if let Some(text)=self.profile_feedback {Self::help(ui,text.get(en));}
                        });

                        ui.add_space(12.0);
                        settings_jump::anchor(ui,settings_jump::Target::Mount);
                        Self::card(ui,Text::MountPreviewTitle.get(en),|ui|{
                            let allowed=self.mount_preview_allowed(ctx,closing,update_busy);
                            mount_alignment_ui::draw(ui,en,&mut self.mount_alignment,allowed);
                        });
                        Self::card(ui,Text::SeatedPreviewTitle.get(en),|ui|{
                            let allowed=self.mount_preview_allowed(ctx,closing,update_busy);
                            seated_preview_ui::draw(ui,en,&mut self.seated_preview,allowed);
                        });
                        Self::card(ui,Text::LensManualTitle.get(en),|ui|{
                            let allowed=self.mount_preview_allowed(ctx,closing,update_busy);
                            lens_fit_manual_ui::draw(ui,en,&mut self.lens_fit_manual,allowed);
                        });
                        Self::card(ui,Text::NeckManualTitle.get(en),|ui|{
                            let allowed=self.mount_preview_allowed(ctx,closing,update_busy);
                            neck_fit_manual_ui::draw(ui,en,&mut self.neck_fit_manual,allowed);
                        });
                        ui.add_space(12.0);
                        Self::card(ui, Text::AppKeyManualTitle.get(en), |ui| {
                            // Manual preview and a separate explicit sampled scene
                            // comparison. Neither authorizes profile settings.
                            let allowed=!closing&&!self.preview&&!update_busy&&ctx.input(|i|i.focused)
                                &&self.pending_start_save.is_none()&&self.starting.is_none()&&self.stopping.is_none()
                                &&!self.retry_stop_after_start&&!self.update_probe.installing();
                            let scope=allowed.then(||self.appkey_scene_scope()).flatten();
                            let at=Instant::now();
                            self.appkey_advisory.reconcile_scene(scope.as_ref(),at);
                            appkey_advice_ui::draw(ui,en,&mut self.appkey_advisory,allowed,at);
                            appkey_advice_ui::draw_visible_draft(ui,en,&mut self.appkey_advisory,allowed,st.lens_scale,st.offset_y,st.hud_scale);
                            appkey_advice_ui::draw_storage(ui,en,&mut self.appkey_advisory,allowed);
                            let can_load=allowed&&recipe_allowed&&self.profile_work.is_none()&&self.import_panel.is_none()&&!self.profile_recipe.is_open();
                            let draft_permit=can_load.then(||self.profile_session.profile_permit(Instant::now())).flatten();
                            if appkey_advice_ui::draw_manual_load(ui,en,&mut self.appkey_advisory,draft_permit.as_ref(),&st){
                                self.profile_feedback=Some(if self.accept_manual_appkey_draft(&mut st){Text::AppKeyDraftLoaded}else{Text::ProfileStale});
                            }
                            if appkey_advice_ui::draw_scene(ui,en,&self.appkey_advisory,scope.is_some(),Instant::now()){
                                if let Some(scope)=scope.as_ref(){self.request_appkey_scene(scope);}
                            }
                        });
                        ui.add_space(12.0);
                        settings_jump::anchor(ui,settings_jump::Target::PhoneConnection);
                        self.draw_phone_connection_card(ui,&st,en,target_locked,closing,update_busy);
                        ui.add_space(6.0);
                        self.draw_audio_card(ui, &st, en, target_locked, audio_helper_present, phone_key.as_ref(), audio_support);
                            } else {
                        settings_jump::anchor(ui,settings_jump::Target::Video);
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
                            let current_preset=stream_presets::Preset::new(&st.video_codec,st.bitrate_mbps,st.stream_fps);
                            let preset_editable=profile_editable&&!self.preview&&!closing&&ctx.input(|i|i.focused)&&self.config_writer.is_some()&&!update_busy&&!self.update_probe.installing();
                            if let Some(action)=self.stream_presets.draw(ui,en,preset_editable,current_preset,|codec|mode_available(codec)){
                                match action {
                                    stream_presets::Action::Load(preset) if preset_editable&&mode_available(preset.codec)=>{
                                        st.video_codec=preset.codec.into();st.bitrate_mbps=preset.bitrate;st.stream_fps=preset.fps();
                                        {let mut g=lock_unpoisoned(&self.state);g.video_codec=st.video_codec.clone();g.bitrate_mbps=st.bitrate_mbps;g.stream_fps=st.stream_fps;}
                                        self.stage_stream_profile(&st.video_codec,st.bitrate_mbps,st.stream_fps);
                                    },
                                    stream_presets::Action::Reload if preset_editable=>{
                                        self.stream_presets=stream_presets::Panel::from_disk(config::load_stream_presets(&self.root_dir));
                                    },
                                    stream_presets::Action::Save(..)|stream_presets::Action::Clear(..) if preset_editable=>{
                                        let writer=self.config_writer.as_ref();self.stream_presets.write(action,|payload|writer?.submit(ConfigKind::Presets,payload));
                                    },
                                    _=>{},
                                }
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
                            ui.label(egui::RichText::new(format_phone_extensions(phone_caps.as_ref(),now,en)).size(14.0).color(Self::MUTED));
                            if phone_caps.as_ref().is_some_and(|c| c.display_reduced_in_power_save()) {
                                ui.label(egui::RichText::new(Text::PhonePowerSaveReduced.get(en)).size(14.0).color(Self::AMBER));
                            }
                            if st.video_codec=="hevc_hdr10plus" { Self::help(ui,Text::VideoHdr10PlusRateCompact.get(en)); }

                            ui.separator();
                            self.h2_preview.ui(ui,en,Path::new(&self.root_dir),
                                h2_route.clone().filter(|route|self.tab==Tab::Optics&&!self.update_probe.installing()&&route.serial==self.adb_target.trim()));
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
                        let poll_fast=!self.preview&&focused_now;
                        if poll_fast {ctx.request_repaint_after(Duration::from_millis(16));}
                        // Live driver: only poll the exact sticky controller slot
                        // confirmed by the driver's coherent modern route proof.
                        // Offline preview remains local, but cannot secure capture.
                        let stick_locked_before=stick_locked_at_frame_start||self.stick_active();
                        let escaped=ctx.input(|i|i.key_pressed(egui::Key::Escape));
                        let wizard_enabled=ui.is_enabled()&&pad_route_enabled&&!escaped&&!update_busy&&!self.update_probe.installing();
                        let mut stick_poll=self.poll_controller_pad(&st,pad_current.as_ref(),driver_current,poll_fast,
                            wizard_enabled,poll_local_xinput_raw,Instant::now);
                        let (local_slot,local_mask,local_axes)=stick_poll.raw.map_or((-1,0,[0.0;6]),xinput::LocalPad::legacy);
                        let matching=pad_current.as_ref().is_some_and(|sample|local_slot==sample.key.slot()&&sample.current(Instant::now(),st.xinput_slot));
                        if driver_current&&!matching {
                            self.cancel_pad_binding();pad_current=None;
                            if let Some(work)=self.pad_map_work.as_mut(){work.cancel();}
                        }
                        let eff_slot=if driver_current&&!matching{-1}else{local_slot};
                        let eff_mask=if eff_slot>=0{local_mask}else{0};
                        self.finish_pad_frame(&mut st,pad_current.as_ref(),escaped,Instant::now());
                        self.tick_stick_capture(&st,pad_current.as_ref(),&mut stick_poll,wizard_enabled,Instant::now);
                        // A pending capture remains tied to the exact observed
                        // route; a held axis must first return to neutral.
                        if let Some(sample)=pad_current.as_ref().filter(|sample|
                            !stick_locked_before&&!self.stick_active()&&self.binding_route.as_ref()==Some(&sample.key)&&self.pad_map_work.is_none()){
                            let plan=if let Some(vr)=self.binding_vr_axis {
                                pad_route::axis_edge(&mut self.binding_axis_neutral,&local_axes)
                                    .map(|physical|pad_route::Plan::Axis{vr,physical,invert:st.stick_axis_inv[vr]})
                            } else if let Some(action)=self.binding_vr_action {
                                pad_route::button_edge(&mut self.binding_prev_mask,eff_mask)
                                    .map(|physical|pad_route::Plan::Button{physical,action})
                            }else{None};
                            if let Some(plan)=plan{self.begin_pad_capture(sample,plan,Instant::now());}
                        }

                        self.stick_wizard_card(ui,en,&st,pad_current.as_ref(),&stick_poll,wizard_enabled,!stick_locked_before,Instant::now);
                        // Hold the lock for this whole frame, even when the
                        // diagnostic was discarded or failed during it.
                        let stick_locked=stick_locked_before||self.stick_active();
                        ui.add_space(10.0);
                        Self::card(ui,Text::GripPreviewTitle.get(en),|ui|{
                            let allowed=!stick_locked&&self.grip_preview_allowed(ctx,closing,update_busy);
                            grip_preview_ui::draw(ui,en,&mut self.grip_preview,allowed);
                        });
                        ui.add_space(10.0);
                        ui.add_enabled_ui(!stick_locked,|ui|{
                        settings_jump::anchor(ui,settings_jump::Target::Controller);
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
                            if !driver_current {Self::help(ui,Text::PadRouteOfflinePreview.get(en));}
                            else if !matching {Self::help(ui,Text::PadRouteUnknown.get(en));}
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::ControllerXInputSlot.get(en));
                                for (val, name) in [(-1, Text::Auto.get(en)), (0, Text::Slot0.get(en)), (1, Text::Slot1.get(en)), (2, Text::Slot2.get(en)), (3, Text::Slot3.get(en))] {
                                    if ui.add_enabled_ui(!stick_locked&&self.pad_map_work.is_none(),|ui|Self::choice(ui, st.xinput_slot == val, name)).inner.clicked() {
                                        if val!=st.xinput_slot&&!stick_locked {
                                            self.cancel_pad_binding();self.pad_route_probe.reset();pad_current=None;
                                            st.xinput_slot=val;
                                            { let mut g = lock_unpoisoned(&self.state); g.xinput_slot = val; self.persist_ui_cfg(g); }
                                            send_udp(DRIVER_PORT, &format!("SET_XINPUT_IDX {}", val));
                                        }
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::ControllerOrientationKinect.get(en));
                                if Self::choice(ui, st.ctrl_orient_mode == 0, Text::ShoulderForearmHand.get(en)).clicked()&&!stick_locked {
                                    st.ctrl_orient_mode = 0;
                                    { let mut g = lock_unpoisoned(&self.state); g.ctrl_orient_mode = 0; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, "SET_CTRL_MODE 0");
                                }
                                if Self::choice(ui, st.ctrl_orient_mode == 1, Text::HandOnly.get(en)).clicked()&&!stick_locked {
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
                                if r.changed()&&!stick_locked {
                                    lock_unpoisoned(&self.state).stick_deadzone = dz;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(DRIVER_PORT, &format!("SET_DEADZONE {:.2}", dz));
                                }
                                if r.drag_stopped()&&!stick_locked { self.flush_dirty_cfg(true, now); }
                            });
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::Sensitivity.get(en));
                                let mut sens = st.stick_sens;
                                let r = ui.add(egui::Slider::new(&mut sens, 0.50..=1.50).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                                if r.changed()&&!stick_locked {
                                    lock_unpoisoned(&self.state).stick_sens = sens;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(DRIVER_PORT, &format!("SET_STICK_SENS {:.2}", sens));
                                }
                                if r.drag_stopped()&&!stick_locked { self.flush_dirty_cfg(true, now); }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                Self::field_label(ui, Text::HapticVibration.get(en));
                                let mut hap = st.haptic_strength;
                                let r = ui.add(egui::Slider::new(&mut hap, 0.0..=1.0).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                                if r.changed()&&!stick_locked {
                                    lock_unpoisoned(&self.state).haptic_strength = hap;
                                    self.mark_ui_cfg_dirty();
                                    send_udp(DRIVER_PORT, &format!("SET_HAPTIC {:.2}", hap));
                                }
                                if r.drag_stopped()&&!stick_locked { self.flush_dirty_cfg(true, now); }
                            });
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(Text::HapticTestLeft.get(en)).clicked()&&!stick_locked { send_udp(DRIVER_PORT, "TEST_HAPTIC_L"); }
                                if ui.button(Text::HapticTestRight.get(en)).clicked()&&!stick_locked { send_udp(DRIVER_PORT, "TEST_HAPTIC_R"); }
                                if ui.button(Text::TestBoth.get(en)).clicked()&&!stick_locked { send_udp(DRIVER_PORT, "TEST_HAPTIC"); }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.add_enabled(!stick_locked&&self.pad_map_work.is_none(),egui::Button::new(Text::SwapStickAxesLR.get(en))).clicked() {
                                    self.cancel_pad_binding();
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
                                if ui.add_enabled(!stick_locked&&self.pad_map_work.is_none(),egui::Button::new(Text::Default.get(en))).clicked() {
                                    self.cancel_pad_binding();
                                    let m = DEFAULT_PAD_MAP;
                                    { let mut g = lock_unpoisoned(&self.state); g.pad_map = m; self.persist_ui_cfg(g); }
                                    self.ui_cfg_dirty = false;
                                    self.ui_cfg_dirty_at = None;
                                    st.pad_map = m;
                                    for (i, &act) in m.iter().enumerate() { send_udp(DRIVER_PORT, &format!("MAP_BTN {} {}", i, act)); }
                                }
                                if ui.add_enabled(!stick_locked&&self.pad_map_work.is_none(),egui::Button::new(Text::VrchatDpadPreset.get(en))).clicked() {
                                    self.cancel_pad_binding();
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
                        settings_jump::anchor(ui,settings_jump::Target::Remap);
                        Self::card(ui, Text::ButtonRemappingClickAVRButtonThen.get(en), |ui| {
                            if self.binding_vr_action.is_some() || self.binding_vr_axis.is_some() {
                                ui.label(egui::RichText::new(Text::PressAGamepadButtonEscCancels.get(en)).strong().size(14.0).color(egui::Color32::from_rgb(251, 191, 36)));
                                ui.add_space(6.0);
                            }

                            if self.pad_map_work.is_some(){Self::help(ui,Text::PadRouteApplying.get(en));}
                            if let Some(feedback)=self.pad_map_feedback {
                                let text=match feedback {
                                    pad_route::Feedback::Applied=>Text::PadRouteApplied,pad_route::Feedback::AckNotSaved=>Text::PadRouteAckNotSaved,pad_route::Feedback::Stale=>Text::PadRouteStale,
                                    pad_route::Feedback::Invalid=>Text::PadRouteInvalid,pad_route::Feedback::Unknown=>Text::PadRouteAckUnknown,
                                    pad_route::Feedback::ObservedMatch=>Text::PadRouteObservedMatch,pad_route::Feedback::ObservedDifferent=>Text::PadRouteObservedDifferent,
                                    pad_route::Feedback::Cancelled=>Text::PadRouteCancelled,
                                };Self::help(ui,text.get(en));
                            }
                            if pad_current.is_none(){Self::help(ui,Text::PadRouteCaptureBlocked.get(en));}
                            let mut clear_phys: Option<usize> = None;
                            let mut axis_action: Option<(usize, i32, i32)> = None;
                            let mut capture_clicked=false;
                            let map_edit_allowed=!stick_locked&&self.pad_map_work.is_none();
                            let capture_allowed=!escaped&&map_edit_allowed&&pad_current.as_ref().is_some_and(|sample|sample.current(Instant::now(),st.xinput_slot));
                            Self::responsive_columns(ui, Self::bounded_width(ui), 720.0, |ui, column| {
                                Self::draw_vr_controller(ui, en, column == 0, &st.pad_map, eff_mask, &st.stick_axis_map, &st.stick_axis_inv, &local_axes, &mut self.binding_vr_axis, &mut axis_action, &mut self.binding_vr_action, &mut self.binding_prev_mask, &mut clear_phys,
                                    capture_allowed,map_edit_allowed,&mut capture_clicked);
                            });

                            if capture_clicked&&!stick_locked {
                                self.binding_route=pad_current.as_ref().map(|sample|sample.key.clone());
                                self.binding_axis_neutral=false;self.pad_map_feedback=None;
                            }
                            if let Some((vr_ax, p_ax, inv)) = axis_action.filter(|_|!stick_locked) {
                                self.cancel_pad_binding();
                                {
                                    let mut g = lock_unpoisoned(&self.state);
                                    g.stick_axis_map[vr_ax] = p_ax;
                                    g.stick_axis_inv[vr_ax] = inv;
                                    self.persist_ui_cfg(g);
                                }
                                send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} {}", vr_ax, p_ax, inv));
                            }

                            if let Some(act_id_u) = clear_phys.filter(|_|!stick_locked) {
                                self.cancel_pad_binding();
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
                                if ui.add_enabled(map_edit_allowed,egui::Button::new(Text::ResetBothControllers.get(en)).min_size(egui::vec2(320.0, 32.0))).clicked() {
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
                                    self.cancel_pad_binding();
                                    send_udp(DRIVER_PORT, "RESET_MAP");
                                    for i in 0..4 {
                                        send_udp(DRIVER_PORT, &format!("MAP_AXIS {} {} 1", i, i));
                                    }
                                }
                            });
                        });
                        });
                    }

                    Tab::Kinect => {

                        settings_jump::anchor(ui,settings_jump::Target::KinectSensor);
                        Self::card(ui, Text::KinectSensorSelectTitle.get(en), |ui| {
                            use kinect_select::{State,Feedback};
                            Self::help(ui,Text::KinectSensorSdkVisible.get(en));
                            if let Some(snapshot)=self.kinect_select.snapshot(now).cloned() {
                                let label=match snapshot.state {
                                    State::Waiting=>Text::KinectSensorWaiting, State::Initializing=>Text::KinectSensorInitializing,
                                    State::Active=>Text::KinectSensorActive, State::Unavailable=>Text::KinectSensorUnavailable,
                                    State::Failed=>Text::KinectSensorFailed, State::Disconnected=>Text::KinectSensorDisconnected,
                                    State::Stopped=>Text::KinectSensorStopped,
                                };
                                ui.label(label.get(en));
                                if snapshot.state==State::Waiting {Self::help(ui, Text::KinectSensorChoiceHelp.get(en));}
                                for (index,available) in snapshot.slots.iter().enumerate(){
                                    let slot=(index+1) as u8;
                                    let status=available.label();
                                    ui.horizontal_wrapped(|ui|{
                                        ui.label(format!("Kinect {slot} · {}",status.get(en)));
                                        if snapshot.state==State::Active&&snapshot.selected==slot {ui.colored_label(Self::ACCENT,Text::KinectSensorActive.get(en));}
                                        if snapshot.state==State::Waiting && ui.add_enabled(available.ready()&&!self.kinect_select.busy()&&!self.preview,egui::Button::new(Text::KinectSensorChoose.get(en))).clicked(){self.kinect_select.choose(slot,now);}
                                    });
                                }
                                if matches!(snapshot.state,State::Initializing|State::Active|State::Failed|State::Disconnected|State::Stopped){
                                    if snapshot.slots.len()>1{Self::help(ui,Text::KinectSensorSnapshotHelp.get(en));}
                                    Self::help(ui,Text::KinectSensorRestart.get(en));
                                }
                                if let Some(slot)=self.kinect_select.confirm_slot(now) {
                                    ui.label(format!("{} Kinect {slot}?",Text::KinectSensorConfirmPrompt.get(en)));
                                    ui.horizontal_wrapped(|ui|{
                                        if ui.add_enabled(self.kinect_select.can_submit(now)&&!self.preview,egui::Button::new(Text::KinectSensorConfirm.get(en))).clicked(){self.kinect_select.submit(DRIVER_PORT,now);}
                                        if ui.button(Text::KinectSensorCancel.get(en)).clicked(){self.kinect_select.cancel();}
                                    });
                                }
                            } else if driver_current {Self::help(ui,Text::KinectSensorUnknown.get(en));}
                            else {Self::help(ui,Text::KinectSensorDriverOff.get(en));}
                            if let Some(feedback)=self.kinect_select.feedback(){
                                let text=match feedback{Feedback::Queued=>Text::KinectSensorQueued,Feedback::Stale=>Text::KinectSensorStale,Feedback::Locked=>Text::KinectSensorRestart,Feedback::Invalid=>Text::KinectSensorInvalid,Feedback::Unavailable=>Text::KinectSensorUnavailable,Feedback::Unknown=>Text::KinectSensorUnknownOutcome};ui.label(text.get(en));
                            }else if self.kinect_select.busy(){ui.label(Text::KinectSensorSending.get(en));}
                            if !sensor_controls_allowed {Self::help(ui,Text::KinectSensorControlsBlocked.get(en));}
                        });
                        Self::kinect_diag_card(ui,&mut self.kinect_diag,driver_current&&!self.preview,en,now);
                        let usb_allowed=self.usb_topology_allowed(ctx,closing,update_busy);
                        let usb_shared=Arc::clone(&self.state);
                        settings_jump::anchor(ui,settings_jump::Target::UsbTopology);
                        Self::card(ui, Text::UsbTopologyTitle.get(en), |ui| {
                            self.usb_topology_probe.ui(ui,usb_allowed,en,||{
                                let shared=lock_unpoisoned(&usb_shared);
                                usb_allowed&&Self::usb_topology_shared_idle(&shared,Instant::now())
                            });
                        });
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
                        let historical_allowed=self.historical_audit_allowed(closing,update_busy);
                        Self::historical_vrchat_card(ui,en,&mut self.historical_audit,historical_allowed,HistoricalAudit::spawn_read);
                        Self::card(ui,Text::ElbowPreviewTitle.get(en),|ui|{
                            let eligible=driver_current&&!closing&&!update_busy&&ctx.input(|i|i.focused)&&st.kinect_smooth==0.0;
                            self.elbow_preview.draw(ui,en,self.kinect_select.snapshot(Instant::now()),Instant::now(),eligible);
                        });
                        Self::card(ui,Text::FloorFitManualTitle.get(en),|ui|{
                            let allowed=self.floor_fit_manual_allowed(ctx,closing,update_busy);
                            floor_fit_manual_ui::draw(ui,en,&mut self.floor_fit_manual,allowed);
                        });
                        Self::card(ui,Text::FloorGravityTitle.get(en),|ui|{
                            let allowed=self.floor_fit_manual_allowed(ctx,closing,update_busy);
                            let floor=self.floor_fit_manual.result().and_then(Result::ok);
                            floor_gravity_manual_ui::draw(ui,en,&mut self.floor_gravity_manual,allowed,floor);
                        });
                        Self::card(ui,Text::SoleReferenceTitle.get(en),|ui|{
                            Self::help(ui,Text::SoleReferenceHint.get(en));
                            if let Some(window)=st.driver_sample.and_then(|sample|sample.sole_reference(now)){
                                ui.weak(format!("{}: {} · {:.2} s · {}: {} ms",Text::DepthStabilitySamples.get(en),window.count,f64::from(window.span_ms)/1000.,Text::DepthStabilityAge.get(en),window.age_ms));
                                ui.label(format!("{}: {} / {} mm",Text::SoleReferenceDepth.get(en),window.depth_mm[0],window.depth_mm[1]));
                                let names=if en{["Left ankle","Right ankle","Left foot","Right foot"]}else{["Левый голеностоп","Правый голеностоп","Левая стопа","Правая стопа"]};
                                egui::Grid::new("raw_sole_reference").num_columns(2).spacing(egui::vec2(12.,3.)).show(ui,|ui|{
                                    for (name,(mean,lo,hi)) in names.into_iter().zip(window.heights){ui.label(name);ui.monospace(format!("{mean:+} mm · [{lo:+}, {hi:+}]"));ui.end_row();}
                                });
                            }else{ui.weak(Text::SoleReferenceUnavailable.get(en));}
                        });
                        Self::card(ui,Text::SoleFitManualTitle.get(en),|ui|{
                            let allowed=self.floor_fit_manual_allowed(ctx,closing,update_busy);
                            sole_fit_manual_ui::draw(ui,en,&mut self.sole_fit_manual,allowed);
                        });
                        Self::card(ui,Text::TwistManualTitle.get(en),|ui|{
                            let allowed=self.floor_fit_manual_allowed(ctx,closing,update_busy);
                            twist_fit_manual_ui::draw(ui,en,&mut self.twist_fit_manual,allowed);
                        });
                        let actions = FbtActions::at(st.driver_sample, now, self.preview, sensor_controls_allowed);
                        settings_jump::anchor(ui,settings_jump::Target::Calibration);
                        Self::card(ui, Text::FbtCalibrationTitle.get(en), |ui| {
                            use telemetry::FbtCalibration::*;
                            ui.label(Text::FbtDescription.get(en));
                            Self::help(ui, Text::FbtAvatarLimit.get(en));
                            ui.separator();ui.label(egui::RichText::new(Text::FbtSubmissionTitle.get(en)).strong());
                            if let Some(report)=st.driver_sample.and_then(|sample|sample.fbt_submission(now)){
                                ui.weak(format!("{}: {} ms · {}: {} ms",Text::FbtSubmissionAge.get(en),report.age_ms,Text::FbtSubmissionSpan.get(en),report.span_ms));
                                let roles=if en{["Waist","Chest","Left foot","Right foot","Left knee","Right knee","Left elbow","Right elbow"]}
                                    else{["Таз","Грудь","Левая стопа","Правая стопа","Левое колено","Правое колено","Левый локоть","Правый локоть"]};
                                egui::Grid::new("fbt_actual_submission_roles").num_columns(2).spacing(egui::vec2(12.,3.)).show(ui,|ui|{
                                    for (role,code) in roles.into_iter().zip(report.states){
                                        let (title,color)=match code{b'V'=>(Text::FbtSubmissionValid,Self::INK),b'H'=>(Text::FbtSubmissionHeld,Self::AMBER),b'F'=>(Text::FbtSubmissionFrozen,Self::AMBER),
                                            b'I'=>(Text::FbtSubmissionInvalid,Self::ALERT),b'D'=>(Text::FbtSubmissionDisconnected,Self::ALERT),b'L'=>(Text::FbtSubmissionLimited,Self::AMBER),_=>(Text::FbtSubmissionAbsent,Self::MUTED)};
                                        ui.label(role);ui.colored_label(color,title.get(en));ui.end_row();
                                    }
                                });
                            }else{ui.weak(Text::FbtSubmissionUnavailable.get(en));}
                            Self::help(ui,Text::FbtSubmissionHint.get(en));ui.separator();
                            if ui.add_enabled(actions.release, egui::Button::new(Text::FbtFreezeRelease.get(en))).clicked() {
                                let at=Instant::now();let scope=fbt_desktop::Scope::from_sample(st.driver_sample,self.kinect_select.snapshot(at),at);
                                self.fbt_desktop.release(scope);
                                send_udp(DRIVER_PORT, "FBT_FREEZE_RELEASE");
                            }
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
                                    if f.desktop_locked {ui.colored_label(egui::Color32::RED,Text::FbtDesktopActive.get(en));}
                                    if frozen && !f.desktop_locked {
                                        ui.label(Text::FbtDesktopWarning.get(en));
                                        let (scope,at)={
                                            let shared=lock_unpoisoned(&self.state);let at=Instant::now();
                                            let scope=if actions.desktop_id.is_some()&&focused_now&&!closing&&!self.preview&&ui.is_enabled(){
                                                fbt_desktop::Scope::from_sample(shared.driver_sample,self.kinect_select.snapshot(at),at)
                                                    .filter(|_|FbtActions::at(shared.driver_sample,at,false,true).desktop_id==actions.desktop_id)
                                            }else{None};(scope,at)
                                        };
                                        let mut checked=self.fbt_desktop.checked(scope.as_ref(),at);
                                        let checkbox=ui.add_enabled(self.fbt_desktop.ready(scope.as_ref(),at),
                                            egui::Checkbox::new(&mut checked,Text::FbtDesktopConfirm.get(en)));
                                        let visible=ui.is_rect_visible(checkbox.rect)&&scope.is_some();
                                        if visible&&checkbox.changed(){self.fbt_desktop.change_confirmation(scope.as_ref().unwrap(),at,checked);}
                                        let scope=scope.filter(|_|visible);desktop_seen=scope.is_some();
                                        self.fbt_desktop.reconcile(scope.clone(),DRIVER_PORT,&self.state,Instant::now());
                                        let lock_at=Instant::now();
                                        if ui.add_enabled(self.fbt_desktop.can_submit(scope.as_ref(),lock_at),egui::Button::new(Text::FbtDesktopLock.get(en))).clicked(){
                                            if let Some(scope)=scope.as_ref(){self.fbt_desktop.submit(scope,DRIVER_PORT,&self.state,Instant::now());}
                                        }
                                        if let Some(feedback)=self.fbt_desktop.feedback(){
                                            use fbt_desktop::Feedback::*;
                                            ui.label(match (feedback,en){
                                                (Accepted,true)=>"Desktop lock acknowledged; check the current status.",
                                                (Accepted,false)=>"Команда фиксации подтверждена; проверь текущий статус.",
                                                (Stale,true)=>"Snapshot changed; confirm again.", (Stale,false)=>"Снимок изменился; подтверди снова.",
                                                (Unavailable,true)=>"Desktop lock unavailable.", (Unavailable,false)=>"Фиксация недоступна.",
                                                (Unknown,true)=>"Lock outcome unknown; check status before trying again.",
                                                (Unknown,false)=>"Результат фиксации неизвестен; проверь статус перед новой попыткой.",
                                            });
                                        }else if self.fbt_desktop.busy(){ui.label(if en{"Waiting for desktop lock reply…"}else{"Ожидание ответа фиксации…"});}
                                        else if f.desktop_ready&&!self.fbt_desktop.ready(scope.as_ref(),Instant::now()){
                                            Self::help(ui,if en{"Current V2 desktop snapshot proof required; older drivers are not used automatically."}else{"Требуется актуальное подтверждение снимка V2; старый протокол автоматически не используется."});
                                        }
                                        if !f.desktop_ready {Self::help(ui, Text::FbtDesktopMissing.get(en));}
                                    }
                                    if frozen {ui.colored_label(egui::Color32::YELLOW,egui::RichText::new(label.get(en)).strong());} else {ui.label(label.get(en));}
                                    if freeze_busy {
                                        let seconds=f.left.as_secs();
                                        ui.label(format!("{}: {:02}:{:02} · {}: {}",Text::FbtFreezeLeft.get(en),seconds/60,seconds%60,Text::FbtFreezeSamples.get(en),f.samples));
                                        if frozen&&f.left<Duration::from_secs(30) {ui.colored_label(egui::Color32::YELLOW,Text::FbtFreezeEnding.get(en));}
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.add_enabled(actions.start,egui::Button::new(Text::FbtFreezeStart.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_CAPTURE");}
                                        if ui.add_enabled(actions.start,egui::Button::new(Text::FbtFreezeCaptureAll.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_CAPTURE_ALL");}
                                        if ui.add_enabled(actions.renew,egui::Button::new(Text::FbtFreezeRenew.get(en))).clicked(){send_udp(DRIVER_PORT,"FBT_FREEZE_RENEW");}
                                    });
                                } else {Self::help(ui, Text::FbtFreezeUnavailable.get(en));}
                                ui.separator();
                                ui.horizontal_wrapped(|ui| {
                                    if ui.add_enabled(actions.start, egui::Button::new(Text::FbtAuto.get(en))).clicked() {
                                        self.fbt_draft = None;
                                        send_udp(DRIVER_PORT, "FBT_AUTO");
                                    }
                                    if ui.add_enabled(actions.cancel, egui::Button::new(Text::FbtCancel.get(en))).clicked() {
                                        self.fbt_draft = None;
                                        send_udp(DRIVER_PORT, "FBT_CANCEL");
                                    }
                                    if ui.add_enabled(actions.profile, egui::Button::new(Text::FbtReset.get(en))).clicked() {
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
                                if ui.add_enabled(actions.start && avatar_fit.is_some() && code.is_some(), egui::Button::new(Text::FbtAvatarAuto.get(en))).clicked() {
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
                                    if ui.add_enabled(actions.profile && draft != profile, egui::Button::new(Text::FbtApply.get(en))).clicked() {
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
                                    if ui.add_enabled(actions.xyz && valid && draft!=confirmed,egui::Button::new(Text::FbtXyzApply.get(en))).clicked() {
                                        send_udp(DRIVER_PORT,&format!("SET_FBT_OFFSETS {}",telemetry::format_fbt_offsets(&draft)));
                                    }
                                    if ui.add_enabled(actions.xyz,egui::Button::new(Text::FbtXyzReset.get(en))).clicked() {
                                        self.fbt_xyz_draft=Some([[0;3];8]);send_udp(DRIVER_PORT,"RESET_FBT_OFFSETS");
                                    }
                                    if ui.button(Text::FbtReload.get(en)).clicked(){self.fbt_xyz_draft=Some(confirmed);}
                                });
                            } else { self.fbt_xyz_last=None;self.fbt_xyz_draft=None;Self::help(ui, Text::FbtXyzUnavailable.get(en)); }
                        });
                        Self::card(ui, if en{"Frozen FBT preview"}else{"Предпросмотр замороженных FBT"},|ui|{
                            ui.label(if en{"Compare combined drafts against saved settings on one frozen snapshot. Read-only; does not apply or renew tracking."}else{"Сравнение обоих черновиков с сохранёнными параметрами по одному замороженному снимку. Без применения и продления заморозки."});
                            let preview_at=Instant::now();
                            let scope=if !self.preview&&!closing&&st.driver_ok&&ctx.input(|i|i.focused)&&!self.update_probe.installing(){
                                fbt_preview::Scope::from_sample(st.driver_sample,self.kinect_select.snapshot(preview_at),preview_at)
                            }else{None};
                            self.frozen_preview.reconcile(scope,preview_at);
                            let key=st.driver_sample.and_then(|sample|{
                                let route=scope?.route;
                                let (saved,cal)=sample.fbt_profile_at_poll(preview_at)?;
                                if cal==telemetry::FbtCalibration::Sampling{return None;}
                                let (saved_xyz,xyz)=sample.fbt_offsets_at_poll(preview_at)?;
                                if xyz==telemetry::FbtXyzStatus::InvalidSaved||xyz==telemetry::FbtXyzStatus::SaveError{return None;}
                                let draft=self.fbt_draft.unwrap_or(saved);
                                let draft_xyz=self.fbt_xyz_draft.unwrap_or(saved_xyz);
                                telemetry::valid_fbt_offsets(&draft_xyz).then_some(fbt_preview::Key{route,saved,saved_xyz,draft,draft_xyz})
                            });
                            let result=self.frozen_preview.poll(key,preview_at);
                            if ui.add_enabled(!self.preview&&key.is_some()&&!self.frozen_preview.busy(),egui::Button::new(if en{"Compare drafts"}else{"Сравнить черновики"})).clicked(){
                                if let Some(k)=key{self.frozen_preview.start(k,DRIVER_PORT,preview_at);}
                            }
                            if let Some(Some(rows))=result{
                                let labels=[Text::FbtWaist,Text::FbtChest,Text::FbtLeftFoot,Text::FbtRightFoot,Text::FbtLeftKnee,Text::FbtRightKnee,Text::FbtLeftArm,Text::FbtRightArm];
                                egui::Grid::new("frozen_fbt_preview").striped(true).show(ui,|ui|{
                                    for (i,(mm,angle)) in rows.into_iter().enumerate(){
                                        ui.label(labels[i].get(en));
                                        ui.monospace(format!("{mm} mm / {:.1}°",angle as f32/10.0));
                                        if key.is_some_and(|k|(k.saved[i]==0)!=(k.draft[i]==0)){
                                            ui.colored_label(egui::Color32::YELLOW,if en{"Orientation mode changes"}else{"Смена режима ориентации"});
                                        }
                                        ui.end_row();
                                    }
                                });
                            }else if result==Some(None){
                                ui.label(if en{"Preview unavailable; compare again on active freeze."}else{"Предпросмотр недоступен; повтори сравнение при активной заморозке."});
                            }
                        });
                        settings_jump::anchor(ui,settings_jump::Target::KinectTracking);
                        Self::card(ui, Text::Kinect360FullBodyTracking.get(en), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let mode_lbl = if st.kinect_seated { Text::ModeSeated.get(en) } else { Text::ModeStandingFullBody.get(en) };
                                if ui.add_enabled(sensor_controls_allowed,egui::Button::new(mode_lbl)).clicked() {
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
                                if ui.add_enabled(sensor_controls_allowed,egui::Button::new(at_lbl)).clicked() {
                                    st.kinect_auto_tilt = !st.kinect_auto_tilt;
                                    { let mut g = lock_unpoisoned(&self.state); g.kinect_auto_tilt = st.kinect_auto_tilt; self.persist_ui_cfg(g); }
                                    send_udp(DRIVER_PORT, &format!("SET_KINECT_AUTO_TILT {}", if st.kinect_auto_tilt { 1 } else { 0 }));
                                }
                                let lk_lbl = if st.kinect_motor_locked { Text::MotorLocked.get(en) } else { Text::MotorUnlocked.get(en) };
                                if ui.add_enabled(sensor_controls_allowed,egui::Button::new(lk_lbl)).clicked() {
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
                                let tilt_resp = ui.add_enabled(sensor_controls_allowed&&!st.kinect_motor_locked, egui::Slider::new(&mut st.tilt_target, KINECT_TILT_MIN..=KINECT_TILT_MAX));
                                self.tilt_dragging = tilt_resp.dragged() || tilt_resp.is_pointer_button_down_on();
                                if tilt_resp.changed() {
                                    st.tilt_target = st.tilt_target.clamp(KINECT_TILT_MIN, KINECT_TILT_MAX);
                                    lock_unpoisoned(&self.state).tilt_target = st.tilt_target;
                                    self.tilt_hold_until = Some(now + Duration::from_secs(3));
                                    send_udp(DRIVER_PORT, &kinect_tilt_command(st.tilt_target));
                                }
                                if ui.add_enabled(sensor_controls_allowed&&!st.kinect_motor_locked, egui::Button::new("▲ +5°")).clicked() {
                                    st.tilt_target = (st.tilt_target + 5).clamp(KINECT_TILT_MIN, KINECT_TILT_MAX);
                                    lock_unpoisoned(&self.state).tilt_target = st.tilt_target;
                                    self.tilt_hold_until = Some(now + Duration::from_secs(3));
                                    send_udp(DRIVER_PORT, &kinect_tilt_command(st.tilt_target));
                                }
                                if ui.add_enabled(sensor_controls_allowed&&!st.kinect_motor_locked, egui::Button::new("▼ -5°")).clicked() {
                                    st.tilt_target = (st.tilt_target - 5).clamp(KINECT_TILT_MIN, KINECT_TILT_MAX);
                                    lock_unpoisoned(&self.state).tilt_target = st.tilt_target;
                                    self.tilt_hold_until = Some(now + Duration::from_secs(3));
                                    send_udp(DRIVER_PORT, &kinect_tilt_command(st.tilt_target));
                                }
                                if ui.add_enabled(sensor_controls_allowed&&!st.kinect_motor_locked, egui::Button::new(Text::Level0.get(en))).clicked() {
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
if ui.add_enabled(sensor_controls_allowed,egui::Button::new(Text::SetCurrentAsCenter.get(en))).clicked() {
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
                                let neutral_ready = sensor_controls_allowed && !self.preview && st.auto_yaw_fix && st.driver_ok &&
                                    st.kinect_tracking && !st.facing_back && self.measured_action_permit(&st,now).is_some() &&
                                    st.driver_sample.is_some_and(|sample| sample.yaw_neutral_ready(now));
                                if ui.add_enabled(neutral_ready, egui::Button::new(Text::ConfirmYawNeutral.get(en))).clicked() {
                                    // Timestamp the actual explicit click. The driver uses the same
                                    // Windows monotonic clock and rejects a delayed/duplicate click.
                                    let click_now=Instant::now();
                                    if let Some(permit)=self.measured_action_permit(&st,click_now){
                                        if st.driver_sample.is_some_and(|sample|sample.yaw_neutral_ready(click_now)){
                                            let click_ms = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
                                            send_udp_guarded(DRIVER_PORT,&format!("CONFIRM_YAW_NEUTRAL {click_ms}"),&permit);
                                        }
                                    }
                                }
                                if ui.button(Text::ResetYawFix.get(en)).clicked() {
                                    send_udp(DRIVER_PORT, "RESET_YAW_FIX");
                                }
                                let yaw_status = if st.kinect_tracking && st.driver_sample.is_some_and(|sample|sample.imu_reported_age_current(now)) {
                                    format!("{:+.1}° · {}", st.yaw_fix_deg, if st.facing_back { Text::FacingAwayFromKinect.get(en) } else { Text::FacingKinect.get(en) })
                                } else {
                                    Text::NoYawCorrectionData.get(en).into()
                                };
                                ui.label(egui::RichText::new(yaw_status).size(14.0).color(egui::Color32::from_rgb(148, 163, 184)));
                            });

                            ui.label(egui::RichText::new(Text::YawNeutralHelp.get(en)).color(Self::MUTED));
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
                                    if ui.add_enabled_ui(sensor_controls_allowed || m==0,|ui|Self::choice(ui, st.cam_mode == m as i32, *name)).inner.clicked() {
                                        st.cam_mode = m as i32;
                                        { let mut g = lock_unpoisoned(&self.state); g.cam_mode = m as i32; self.persist_ui_cfg(g); }
                                        send_udp(DRIVER_PORT, &format!("SET_CAM_MODE {}", m));
                                        if !st.phone_ip.is_empty()&&!self.send_phone_setting(&st,&format!("SET_CAM_MODE {}",m),true){
                                            lock_unpoisoned(&self.state).last_log=Some(Notice::Message(Text::PhoneSettingSkipped));
                                        }
                                    }
                                }
                            });
                            if st.cam_mode==4 {
                                let observation=st.driver_sample.and_then(|sample|sample.raw_pip(Instant::now()));
                                ui.label(match observation{
                                    Some(r) if r.copied=>Text::RawPipCopied.get(en),
                                    Some(_)=>Text::RawPipNotCopied.get(en),
                                    None=>Text::RawPipUnknown.get(en)
                                });
                                if let Some(r)=observation{ui.weak(format!("{}: {} ms",Text::DepthStabilityAge.get(en),r.age_ms));}
                                Self::help(ui,Text::RawPipHint.get(en));
                            }
                        });
                    }

                    Tab::Overlay => {
                        settings_jump::anchor(ui,settings_jump::Target::Overlay);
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
                                if ui.add_enabled_ui(sensor_controls_allowed,|ui|Self::choice(ui, st.cam_vr, Text::ON.get(en))).inner.clicked() {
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
                settings_jump::apply_to_page(ui);
            });
        });

        settings_jump::finish_frame(ctx);
        self.adb_setup.purge(ctx);
        if !desktop_seen{self.fbt_desktop.cancel();}
        self.historical_audit.purge_text_state(ctx);
        manual_measurements_ui::purge(&mut self.twist_fit_manual,ctx,twist_fit_manual_ui::id());floor_gravity_manual_ui::purge(&mut self.floor_gravity_manual,ctx);
        manual_measurements_ui::purge(&mut self.lens_fit_manual,ctx,lens_fit_manual_ui::id());manual_measurements_ui::purge(&mut self.neck_fit_manual,ctx,neck_fit_manual_ui::id());
        appkey_advice_ui::purge_editors(&mut self.appkey_advisory,ctx);
        if self.preview { return; }
        // Persist window size, position, maximized state and explicit sidebar preference.
        let win_rect = ctx.input(|i| i.viewport().inner_rect);
        let win_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let close_req = ctx.input(|i| i.viewport().close_requested());
        if close_req { self.revoke_optics(); appkey_advice_ui::purge_editors(&mut self.appkey_advisory,ctx); }
        let phone = lock_unpoisoned(&self.state).phone_ip.clone();
        for slot in 0..5 {
            if let Some((cmd, permit)) = self.optics_pending.take(slot, &phone, now, false) { send_phone_cmd_guarded(&phone, &cmd, &permit); }
        }
        self.flush_dirty_cfg(close_req, now);
        if let Some(r) = win_rect {
            let sidebar_width=sidebar_layout::desired(ctx);
            let sig = format!("{:.0},{:.0},{:.0},{:.0},{},{:.1}", r.min.x, r.min.y, r.width(), r.height(), if win_max { 1 } else { 0 },sidebar_width);
            if (sig != self.last_win_sig && self.last_win_save.elapsed() >= Duration::from_millis(400)
                && self.config_retry_ready(ConfigKind::Window,now)) || close_req {
                self.last_win_save = Instant::now();
                let json = format!(
                    "{{\"schema_version\":1,\"x\":{:.0},\"y\":{:.0},\"w\":{:.0},\"h\":{:.0},\"max\":{},\"sidebar_width\":{:.1}}}\n",
                    r.min.x, r.min.y, r.width(), r.height(), if win_max { "true" } else { "false" },sidebar_width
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
    let mut vp = egui::ViewportBuilder::default()
        .with_inner_size([1024.0, 800.0])
        .with_min_inner_size([860.0, 580.0]);
    let mut saved_sidebar_width=None;
    if let Some(txt) = (!preview).then(|| config::read_config(&root, ConfigKind::Window)).flatten() {
        saved_sidebar_width=json_num(&txt,"sidebar_width").and_then(|s|s.parse::<f32>().ok());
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
        Box::new(move |cc| {
            if !preview{sidebar_layout::restore(&cc.egui_ctx,saved_sidebar_width);}
            Ok(Box::new(VRFusionApp::new(cc, preview, close_after)))
        }),
    )
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_endpoint_picker_search_keeps_selection_and_resets_when_disabled() {
        let devices = vec![
            audio_ui::Endpoint { id: "device-a".into(), name: "Speakers".into() },
            audio_ui::Endpoint { id: "device-b".into(), name: "Headphones".into() },
        ];
        for en in [false, true] {
            let ctx = egui::Context::default();
            let mut selected = Some("device-a".to_owned());
            let mut second = Some("device-b".to_owned());
            let frame = |selected: &mut Option<String>, second: &mut Option<String>, enabled, events| {
                ctx.run(egui::RawInput { focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 460.))),
                    events, ..Default::default() }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.add_enabled_ui(enabled, |ui| VRFusionApp::audio_endpoint_picker(ui, "playback_test", &devices, selected, "None", en));
                        ui.separator();
                        VRFusionApp::audio_endpoint_picker(ui, "mic_test", &devices, second, "Receive only", en);
                    });
                })
            };
            let shown = |out: &egui::FullOutput, value: &str| out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == value));
            let initial = frame(&mut selected, &mut second, true, vec![]);
            let search = initial.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == Text::AudioEndpointSearch.get(en) => Some(t.visual_bounding_rect().center()),
                _ => None,
            }).expect("actual search field visible");
            let mouse = |pressed| egui::Event::PointerButton { pos: search, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            let _ = frame(&mut selected, &mut second, true, vec![egui::Event::PointerMoved(search), mouse(true)]);
            let _ = frame(&mut selected, &mut second, true, vec![mouse(false)]);
            let filtered = frame(&mut selected, &mut second, true, vec![egui::Event::Text("unmatched".into())]);
            assert!(shown(&filtered, Text::AudioEndpointNoMatches.get(en)), "real typed filter must render empty state");
            assert!(shown(&filtered, "Speakers"), "current exact selection must remain visible");
            assert!(shown(&filtered, "Headphones"), "second picker is independent");
            assert_eq!(selected.as_deref(), Some("device-a"));
            assert_eq!(second.as_deref(), Some("device-b"));
            let _ = frame(&mut selected, &mut second, false, vec![]);
            let restored = frame(&mut selected, &mut second, true, vec![]);
            assert!(!shown(&restored, Text::AudioEndpointNoMatches.get(en)), "scope disable clears query");
            assert_eq!(selected.as_deref(), Some("device-a"));
        }
    }

    #[test]
    fn protected_usb_scope_requires_focused_exact_draft_and_connected_route(){
        let mut st=AppState::default();st.adb_target="fixtureUsb123".into();st.driver_binding_revision=7;st.driver_binding_fault=false;st.lan_selection=false;
        let status=AdbStatus::Connected{endpoint:st.adb_target.clone(),ip:None,control_ip:None,battery:None,charging:false};
        let valid=protected_usb_route(&st,&status,&st.adb_target,true,true).expect("exact route");assert_eq!(valid.revision,7);
        assert!(protected_usb_route(&st,&status,&st.adb_target,true,false).is_none());
        assert!(protected_usb_route(&st,&status,&st.adb_target,false,true).is_none());
        assert!(protected_usb_route(&st,&status,"otherUsb",true,true).is_none());
        assert!(protected_usb_route(&st,&AdbStatus::Disabled,&st.adb_target,true,true).is_none());
        st.driver_binding_revision=8;assert!(protected_usb_route(&st,&status,&st.adb_target,true,true).is_some_and(|r|r!=valid));
        st.driver_binding_fault=true;assert!(protected_usb_route(&st,&status,&st.adb_target,true,true).is_none());
        st.driver_binding_fault=false;st.lan_selection=true;assert!(protected_usb_route(&st,&status,&st.adb_target,true,true).is_none());
    }

    const FBT_PROFILE: &str = "FBT_PROFILE=10,20,30,40,50,60,70,80;FBT_CAL=ready";
    const FBT_XYZ: &str = "FBT_OFFSETS_CM=0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0;FBT_XYZ_STATUS=saved";
    const FBT_FROZEN: &str = "FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=1200";
    const FBT_DESKTOP: &str = "FBT_FREEZE_ID=7;FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=0";

    #[test]
    fn fbt_actions_recover_without_enabling_mutations_on_uncertain_status() {
        let now = Instant::now();
        let recovery = FbtActions { release: true, ..Default::default() };
        let sample = |fields: &str| DriverSample::parse(&format!("{FBT_PROFILE};{FBT_XYZ};{fields}"), now);
        let actions = |fields: &str| FbtActions::at(Some(sample(fields)), now, false, true);
        let idle = "FBT_FREEZE=idle;FBT_FREEZE_SAMPLES=0;FBT_FREEZE_LEFT_MS=0";
        let capture = "FBT_FREEZE=capturing;FBT_FREEZE_SAMPLES=0;FBT_FREEZE_LEFT_MS=15000";
        for fields in [idle, capture, FBT_FROZEN] {
            for field in fields.split(';') {
                let key = field.split_once('=').unwrap().0;
                for extra in [field, key, "FBT_FREEZE=idle", "FBT_FREEZE=capturing", " FBT_FREEZE=frozen"] {
                    for body in [format!("{extra};{fields}"), format!("{fields};{extra}")] {
                        assert_eq!(sample(&body).freeze_control(now), Some(telemetry::FreezeControl::Unknown), "{body}");
                        assert_eq!(actions(&body), recovery, "{body}");
                    }
                }
            }
        }
        for fields in ["", "FBT_FREEZE=idle", "FBT_FREEZE=bogus;FBT_FREEZE_SAMPLES=0;FBT_FREEZE_LEFT_MS=0",
                       "FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=0;FBT_FREEZE_LEFT_MS=15",
                       "FBT_FREEZE=frozen;FBT_FREEZE_SAMPLES=24;FBT_FREEZE_LEFT_MS=0",
                       "FBT_FREEZE=capturing;FBT_FREEZE_SAMPLES=1;FBT_FREEZE_LEFT_MS=0",
                       "FBT_FREEZE=capturing;FBT_FREEZE_SAMPLES=1;FBT_FREEZE_LEFT_MS=15001",
                       "FBT_FREEZE=idle;FBT_FREEZE_SAMPLES=+0;FBT_FREEZE_LEFT_MS=0",
                       "FBT_FREEZE=idle;FBT_FREEZE_SAMPLES=0;FBT_FREEZE_LEFT_MS=0;FBT_FREEZE_ID=7",
                       "FBT_FREEZE=idle;FBT_FREEZE_SAMPLES=1;FBT_FREEZE_LEFT_MS=0",
                       "FBT_FREEZE=idle;FBT_FREEZE_SAMPLES=0;FBT_FREEZE_LEFT_MS=5"] {
            assert_eq!(sample(fields).freeze_control(now), Some(telemetry::FreezeControl::Unknown), "{fields}");
            assert_eq!(actions(fields), recovery, "{fields}");
        }
        assert_eq!(sample(capture).freeze_control(now), Some(telemetry::FreezeControl::Capturing));
        assert_eq!(actions(capture), recovery);
        assert_eq!(actions(idle), FbtActions { start:true, profile:true, xyz:true, ..Default::default() });
        for state in ["timeout", "expired"] {
            assert_eq!(actions(&idle.replace("idle", state)), actions(idle));
        }
        let manual = FbtActions { profile:true, xyz:true, renew:true, release:true, ..Default::default() };
        assert_eq!(actions(FBT_FROZEN), manual); // legacy, no ID
        let live = sample(&format!("{FBT_FROZEN};{FBT_DESKTOP}"));
        assert_eq!(live.freeze_control(now + Duration::from_millis(1199)), Some(telemetry::FreezeControl::Frozen));
        assert_eq!(live.freeze_control(now + Duration::from_millis(1200)), Some(telemetry::FreezeControl::Unknown));
        assert_eq!(live.fbt_freeze_at_poll(now + Duration::from_millis(1200)).unwrap().id, Some(7));
        assert_eq!(FbtActions::at(Some(live), now, false, true), FbtActions { desktop_id:Some(7), ..manual });
        assert_eq!(FbtActions::at(Some(live), now, false, false), recovery);
        assert_eq!(FbtActions::at(Some(live), now + Duration::from_millis(1200), false, true), recovery);
        assert_eq!(FbtActions::at(Some(live), now + Duration::from_secs(2), false, true), FbtActions::default());
        assert_eq!(FbtActions::at(Some(live), now, true, true), FbtActions::default());
        assert_eq!(FbtActions::at(None, now, false, true), FbtActions::default());
        let no_profile = DriverSample::parse(&format!("{FBT_FROZEN};{FBT_DESKTOP}"), now);
        assert_eq!(FbtActions::at(Some(no_profile), now, false, true), recovery);
        let sampling = DriverSample::parse(&FBT_PROFILE.replace("ready", "sampling"), now);
        assert_eq!(FbtActions::at(Some(sampling), now, false, false),
                   FbtActions { cancel:true, release:true, ..Default::default() });
    }

    #[test]
    fn fbt_desktop_actions_require_valid_id_and_desktop_fields() {
        let now = Instant::now();
        for fields in ["FBT_DESKTOP_READY=1", "FBT_DESKTOP_READY=0;FBT_DESKTOP_LOCKED=1",
                       "FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=0", "FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=1",
                       "FBT_FREEZE_ID=+7;FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=0",
                       "FBT_DESKTOP_READY=0;FBT_FREEZE_ID=7;FBT_DESKTOP_READY=1;FBT_DESKTOP_LOCKED=0"] {
            let sample = DriverSample::parse(&format!("{FBT_PROFILE};{FBT_FROZEN};{fields}"), now);
            assert_eq!(FbtActions::at(Some(sample), now, false, true).desktop_id, None);
        }

    }

    #[test]
    fn pad_explicit_escape_and_tab_exit_win_before_ready_ack_publication() {
        let now=Instant::now();
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.tab=Tab::Controller;
        let mut st=AppState::default();let original=st.pad_map;
        let (sample,work)=pad_route::Work::fixture_ready_ack(now,pad_route::Plan::Button{physical:0,action:12});
        app.pad_map_work=Some(work);
        app.finish_pad_frame(&mut st,Some(&sample),true,now);
        assert_eq!(st.pad_map,original);
        assert_eq!(lock_unpoisoned(&app.state).pad_map,original);
        assert_eq!(app.pad_map_feedback,Some(pad_route::Feedback::AckNotSaved));
        let (sample,work)=pad_route::Work::fixture_ready_ack(now,pad_route::Plan::Button{physical:0,action:12});
        let mut current=Some(sample.clone());app.pad_map_work=Some(work);
        app.select_tab(Tab::Dashboard,&mut current);
        assert!(current.is_none()&&app.tab==Tab::Dashboard);
        // Even a previously held sample cannot revive the canceled worker.
        app.poll_pad_capture(&mut st,Some(&sample),now);
        assert_eq!(st.pad_map,original);
        assert_eq!(lock_unpoisoned(&app.state).pad_map,original);
        assert_eq!(app.pad_map_feedback,Some(pad_route::Feedback::AckNotSaved));
    }

    // Real app methods; synthetic route and injected XInput result/clock only.
    // The test app is never painted in live mode, nor starts any worker.
    fn stick_test_frame(app:&mut VRFusionApp,at:Instant,right:[i16;2])->(AppState,pad_route::Sample,StickPoll){
        let st={
            let mut shared=lock_unpoisoned(&app.state);
            shared.driver_ok=true;
            shared.driver_sample=Some(DriverSample::parse("IMU_ALIVE=0",at));
            shared.driver_binding=Some((at,None));
            shared.clone()
        };
        let (sample,work)=pad_route::Work::fixture_ready_ack(at,pad_route::Plan::Button{physical:0,action:12});
        drop(work);
        let mut calls=0;
        let poll=app.poll_controller_pad(&st,Some(&sample),true,true,true,|slot|{
            assert_eq!(slot,1);calls+=1;
            Some(xinput::LocalPad{slot,mask:0x100,axes:[-1.0;6],left:[i16::MIN,123],right})
        },||at);
        assert_eq!(calls,1);
        assert!(poll.scope.is_some());
        (st,sample,poll)
    }

    #[test]
    fn stick_actual_app_scope_fences_raw_receipt_and_same_frame_expiry(){
        use stick_calibration::{Stick,WizardStage,WizardFailure,Phase};
        let at=Instant::now();let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.preview=false;app.tab=Tab::Controller;app.stick_clock_origin=at;
        let (st,sample,mut poll)=stick_test_frame(&mut app,at,[i16::MIN,32767]);
        assert_eq!(VRFusionApp::stick_raw(poll.raw.as_ref().unwrap(),Stick::Right),
            stick_calibration::RawPoint{x:-32768,y:32767});
        // Before explicit start this raw observation is never consumed.
        app.tick_stick_capture(&st,Some(&sample),&mut poll,true,||at);
        assert_eq!(app.stick_wizard.stage(),WizardStage::Inactive);
        assert!(app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Right,||at+Duration::from_millis(1)));
        assert_eq!(app.stick_wizard.stage(),WizardStage::Capturing(Phase::Idle));
        let next=at+Duration::from_millis(51);
        let (st,sample,mut poll)=stick_test_frame(&mut app,next,[0,0]);
        // The raw receipt was valid, but a new check observed the route expire
        // before adoption. It must not be used, even with no other raw read.
        app.tick_stick_capture(&st,Some(&sample),&mut poll,true,||next+Duration::from_millis(250));
        assert!(poll.scope.is_none());
        assert_eq!(app.stick_wizard.stage(),WizardStage::Failed(WizardFailure::ScopeLost));
        let next=at+Duration::from_millis(350);
        let (st,sample,poll)=stick_test_frame(&mut app,next,[0,0]);
        assert!(app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Right,||next));
        let shared=Arc::clone(&app.state);
        let mut clocks=[next+Duration::from_millis(20),next+Duration::from_millis(21),next+Duration::from_millis(21)].into_iter();
        let mut calls=0;
        let mut bad=app.poll_controller_pad(&st,Some(&sample),true,true,true,|slot|{
            calls+=1;assert_eq!(slot,1);
            // Observed owner ABA can return to idle but revision must differ.
            lock_unpoisoned(&shared).driver_binding_revision+=2;
            poll.raw
        },||clocks.next().unwrap());
        assert_eq!(calls,1);assert!(bad.raw.is_some()&&bad.scope.is_none());
        app.tick_stick_capture(&st,Some(&sample),&mut bad,true,||next+Duration::from_millis(22));
        assert_eq!(app.stick_wizard.stage(),WizardStage::Failed(WizardFailure::ScopeLost));
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||next+Duration::from_millis(22)));
        app.preview=true;
    }

    #[test]
    fn stick_actual_app_receipt_precedes_shared_validation_delay(){
        use stick_calibration::{Stick,WizardStage,WizardFailure,Phase};
        for gap in [200,201,250]{
            let at=Instant::now();let mut app=offline_test_app(Path::new("synthetic-no-writes"));
            app.preview=false;app.tab=Tab::Controller;app.stick_clock_origin=at;
            let (st,sample,start_poll)=stick_test_frame(&mut app,at,[0,0]);
            assert!(app.start_stick_capture(&st,Some(&sample),&start_poll,true,Stick::Right,||at));
            let receipt=at+Duration::from_millis(20);
            let checked=receipt+Duration::from_millis(100);
            let mut clocks=[receipt,receipt,checked].into_iter();
            let mut calls=0;
            let mut first=app.poll_controller_pad(&st,Some(&sample),true,true,true,|slot|{
                assert_eq!(slot,1);calls+=1;start_poll.raw
            },||clocks.next().unwrap());
            assert_eq!(calls,1);
            assert_eq!(first.at,receipt);assert_eq!(first.checked_at,checked);
            assert!(first.scope.is_some());
            app.tick_stick_capture(&st,Some(&sample),&mut first,true,||checked);
            assert_eq!(app.stick_wizard.stage(),WizardStage::Capturing(Phase::Idle));
            // The refreshed route is valid. A validation-time stamp would
            // hide the real gap by 100ms, incorrectly accepting 201 and 250ms.
            let next=receipt+Duration::from_millis(gap);
            let (st,sample,mut second)=stick_test_frame(&mut app,next,[0,0]);
            app.tick_stick_capture(&st,Some(&sample),&mut second,true,||next);
            assert_eq!(app.stick_wizard.stage(),if gap==200{WizardStage::Capturing(Phase::Idle)}else{
                WizardStage::Failed(WizardFailure::SampleGap)
            });
            app.preview=true;
        }
        let at=Instant::now();let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.preview=false;app.tab=Tab::Controller;app.stick_clock_origin=at;
        let (st,sample,start_poll)=stick_test_frame(&mut app,at,[0,0]);
        let receipt=at+Duration::from_millis(10);
        let checked=at+Duration::from_millis(250);
        let mut clocks=[at,receipt,checked].into_iter();
        let expired=app.poll_controller_pad(&st,Some(&sample),true,true,true,|_|start_poll.raw,||clocks.next().unwrap());
        assert_eq!(expired.at,receipt);
        assert!(expired.raw.is_some()&&expired.scope.is_none()); // deadline passed during validation
        for times in [[receipt,at,checked],[at,checked,receipt]]{
            let mut clocks=times.into_iter();
            let regressed=app.poll_controller_pad(&st,Some(&sample),true,true,true,|_|start_poll.raw,||clocks.next().unwrap());
            assert!(regressed.raw.is_some()&&regressed.scope.is_none());
        }
        app.preview=true;
    }

    #[test]
    fn stick_actual_app_bounds_whole_native_read_to_adoption(){
        use stick_calibration::{Stick,WizardStage,WizardFailure,Phase};
        for delay in [200,201] {
            let at=Instant::now();let mut app=offline_test_app(Path::new("synthetic-no-writes"));
            app.preview=false;app.tab=Tab::Controller;app.stick_clock_origin=at;
            let (st,sample,start_poll)=stick_test_frame(&mut app,at,[0,0]);
            let end=at+Duration::from_millis(delay);
            let mut clocks=[at,end,end].into_iter();
            let late=app.poll_controller_pad(&st,Some(&sample),true,true,true,|_|start_poll.raw,||clocks.next().unwrap());
            assert!(late.raw.is_some()); // ordinary display is unchanged
            assert_eq!(late.scope.is_some(),delay==200);
            let mut clocks=[at,at+Duration::from_millis(1),at+Duration::from_millis(1)].into_iter();
            let fresh=app.poll_controller_pad(&st,Some(&sample),true,true,true,|_|start_poll.raw,||clocks.next().unwrap());
            assert!(fresh.scope.is_some());
            assert_eq!(app.start_stick_capture(&st,Some(&sample),&fresh,true,Stick::Left,||end),delay==200);
            if app.stick_active(){app.cancel_stick();}
            assert!(app.start_stick_capture(&st,Some(&sample),&start_poll,true,Stick::Left,||at));
            let mut old=fresh;
            app.tick_stick_capture(&st,Some(&sample),&mut old,true,||end);
            assert_eq!(app.stick_wizard.stage(),if delay==200{
                WizardStage::Capturing(Phase::Idle)
            }else{WizardStage::Failed(WizardFailure::ScopeLost)});
            app.preview=true;
        }
    }

    #[test]
    fn stick_actual_app_rejects_missing_route_raw_owner_and_mapping(){
        use stick_calibration::{Stick,WizardStage,WizardFailure};
        let at=Instant::now();let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.preview=false;app.tab=Tab::Controller;app.stick_clock_origin=at;
        let (st,sample,poll)=stick_test_frame(&mut app,at,[0,0]);
        let no_route=app.poll_controller_pad(&st,None,true,true,true,|_|panic!("missing online proof"),||at);
        assert!(no_route.scope.is_none()&&no_route.raw.is_none());
        let no_raw=app.poll_controller_pad(&st,Some(&sample),true,true,true,|_|None,||at);
        assert!(no_raw.scope.is_none()&&no_raw.raw.is_none());
        let offline=app.poll_controller_pad(&st,None,false,true,true,|slot|{
            assert_eq!(slot,-1);poll.raw
        },||at);
        assert!(offline.raw.is_some()&&offline.scope.is_none());
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,false,Stick::Left,||at));
        app.binding_vr_action=Some(4);
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        app.cancel_pad_binding();
        let (_,work)=pad_route::Work::fixture_ready_ack(at,pad_route::Plan::Button{physical:0,action:12});
        app.pad_map_work=Some(work);
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        app.pad_map_work=None;
        lock_unpoisoned(&app.state).driver_binding=Some((at,Some(Ipv4Addr::LOCALHOST)));
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        lock_unpoisoned(&app.state).driver_binding=None;
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        lock_unpoisoned(&app.state).driver_binding=Some((at-Duration::from_secs(2),None));
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        lock_unpoisoned(&app.state).driver_binding=Some((at+Duration::from_millis(1),None));
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        lock_unpoisoned(&app.state).driver_binding=Some((at,None));
        let mut unknown_frame=st.clone();unknown_frame.driver_binding=None;
        assert!(!app.start_stick_capture(&unknown_frame,Some(&sample),&poll,true,Stick::Left,||at));
        unknown_frame.driver_binding=Some((at-Duration::from_secs(2),None));
        assert!(!app.start_stick_capture(&unknown_frame,Some(&sample),&poll,true,Stick::Left,||at));
        lock_unpoisoned(&app.state).driver_sample=None;
        assert!(!app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        lock_unpoisoned(&app.state).driver_sample=st.driver_sample;
        assert!(app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        let mut no_raw=no_raw;
        app.tick_stick_capture(&st,Some(&sample),&mut no_raw,true,||at);
        assert_eq!(app.stick_wizard.stage(),WizardStage::Failed(WizardFailure::ScopeLost));
        assert!(app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        let mut current=Some(sample.clone());
        app.select_tab(Tab::Dashboard,&mut current);
        assert!(current.is_none()&&!app.stick_active());
        app.tab=Tab::Controller;
        assert!(app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Left,||at));
        app.finish_pad_frame(&mut st.clone(),Some(&sample),true,at);
        assert_eq!(app.stick_wizard.stage(),WizardStage::Cancelled);
        app.preview=true;
    }

    #[test]
    fn stick_sweep_ring_renders_covered_missing_ru_en_and_hides_on_revoke(){
        use stick_calibration::{CaptureProgress,Phase,Stick,WizardStage};
        let at=Instant::now()-Duration::from_secs(10);
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.preview=false;app.tab=Tab::Controller;app.stick_clock_origin=at;
        let (st,sample,poll)=stick_test_frame(&mut app,at,[0,0]);
        assert!(app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Right,||at));
        let mut now=at+Duration::from_millis(50);
        let feed=|app:&mut VRFusionApp,when:Instant,right:[i16;2]|{
            let (st,sample,mut poll)=stick_test_frame(app,when,right);
            app.tick_stick_capture(&st,Some(&sample),&mut poll,true,||when);
        };
        for _ in 0..41 {feed(&mut app,now,[0,0]);now+=Duration::from_millis(50);}
        assert_eq!(app.stick_wizard.stage(),WizardStage::Capturing(Phase::TransitionFirst));
        for _ in 0..4 {feed(&mut app,now,[28000,0]);now+=Duration::from_millis(20);}
        assert_eq!(app.stick_wizard.stage(),WizardStage::Capturing(Phase::SweepFirst));
        // Sweep raw (+X, +Y) from 0 to 56.25 deg so exactly bins 0, 1, 2 are covered.
        for i in 1..=15 {
            let angle=(56.25_f64*(i as f64/15.0)).to_radians();
            let raw=[(angle.cos()*28000.0).round() as i16,(angle.sin()*28000.0).round() as i16];
            feed(&mut app,now,raw);now+=Duration::from_millis(20);
        }
        let last=now-Duration::from_millis(20);
        let (st,sample,poll)=stick_test_frame(&mut app,last,[15556,23281]);
        let (_,scope)=app.stick_click_scope(&st,Some(&sample),&poll,true,||last);
        let ms=app.stick_time_ms(last).unwrap();
        let Some(CaptureProgress::Sweep{covered,sectors,sector_mask,..})=app.stick_wizard.progress(scope.as_ref(),ms)else{panic!("expected Sweep progress");};
        assert_eq!((covered,sectors,sector_mask),(3,16,0b0111));
        let cov_fill=egui::Color32::from_rgb(56,178,108);
        let mis_fill=egui::Color32::from_rgb(38,42,50);
        let inspect=|out:&egui::FullOutput|{
            let mut cov=Vec::new();
            let mut mis=Vec::new();
            let mut texts=Vec::new();
            for s in &out.shapes {
                match &s.shape {
                    egui::Shape::Path(p) if p.closed && p.points.len()==5 =>{
                        let c=p.points.iter().fold(egui::Vec2::ZERO,|acc,pt|acc+pt.to_vec2())/p.points.len() as f32;
                        if p.fill==cov_fill {cov.push(c);} else if p.fill==mis_fill {mis.push(c);}
                    }
                    egui::Shape::Text(t)=>texts.push(t.galley.text().to_owned()),
                    _=>{}
                }
            }
            (cov,mis,texts.join("\n"))
        };
        let ctx=egui::Context::default();
        for en in [false,true]{
            let mut input=egui::RawInput::default();
            input.screen_rect=Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(300.0,620.0)));
            let out=ctx.run(input,|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    app.stick_wizard_card(ui,en,&st,Some(&sample),&poll,true,false,||last);
                });
            });
            let (cov,mis,txt)=inspect(&out);
            assert_eq!((cov.len(),mis.len()),(3,13),"en={en}");
            let cov_avg=cov.iter().copied().fold(egui::Vec2::ZERO,|a,b|a+b)/cov.len() as f32;
            let all_avg=cov.iter().chain(mis.iter()).copied().fold(egui::Vec2::ZERO,|a,b|a+b)/16.0;
            // Raw bins 0..2 (+X, +Y) must render in top-right quadrant (+X right, -Y up on screen).
            assert!(cov_avg.x>all_avg.x && cov_avg.y<all_avg.y,"en={en} cov={cov_avg:?} all={all_avg:?}");
            assert!(txt.contains("3/16"),"en={en} txt={txt}");
            for axis in ["+Y","-Y","-X","+X"]{assert!(txt.contains(axis),"en={en} missing {axis}");}
            if en {
                assert!(txt.contains("Sweep missing sectors"),"txt={txt}");
                assert!(txt.contains("Missing: 13"),"txt={txt}");
            } else {
                assert!(txt.contains("недостающие секторы"),"txt={txt}");
                assert!(txt.contains("Осталось: 13"),"txt={txt}");
            }
        }
        // Revoked / stale scope hides the ring completely without inventing sectors.
        let stale=last+Duration::from_secs(2);
        let mut input=egui::RawInput::default();
        input.screen_rect=Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(300.0,620.0)));
        let out=ctx.run(input,|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                app.stick_wizard_card(ui,true,&st,None,&poll,false,false,||stale);
            });
        });
        let (cov,mis,txt)=inspect(&out);
        assert_eq!((cov.len(),mis.len()),(0,0));
        assert!(!txt.contains("3/16"));
        assert!(!txt.contains("Sweep missing sectors"));
    }

    #[test]
    fn stick_actual_app_full_guided_preview_is_scoped_and_never_changes_settings(){
        use stick_calibration::{Stick,WizardStage,Phase};
        // Actual UI methods use positive host-relative timestamps. Synthetic
        // samples exercise the complete guidance without waiting or hardware.
        let at=Instant::now()-Duration::from_secs(10);
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.preview=false;app.tab=Tab::Controller;app.stick_clock_origin=at;
        let (st,sample,poll)=stick_test_frame(&mut app,at,[i16::MIN,32767]);
        let original=st.clone();
        assert!(app.start_stick_capture(&st,Some(&sample),&poll,true,Stick::Right,||at));
        let mut now=at+Duration::from_millis(50);
        let feed=|app:&mut VRFusionApp,when:Instant,right:[i16;2]|{
            let (st,sample,mut poll)=stick_test_frame(app,when,right);
            app.tick_stick_capture(&st,Some(&sample),&mut poll,true,||when);
        };
        // The extreme pre-click sample and held left stick must not affect
        // the centered right stick fit.
        for _ in 0..41 {feed(&mut app,now,[2000,-1200]);now+=Duration::from_millis(50);}
        assert_eq!(app.stick_wizard.stage(),WizardStage::Capturing(Phase::TransitionFirst));
        for pass in 0..2 {
            feed(&mut app,now,[2000,-1200]);now+=Duration::from_millis(20);
            for _ in 0..4 {feed(&mut app,now,[28000,-1200]);now+=Duration::from_millis(20);}
            assert_eq!(app.stick_wizard.stage(),WizardStage::Capturing(if pass==0{Phase::SweepFirst}else{Phase::SweepSecond}));
            for i in 1..97 {
                let angle=(if pass==0{1.0}else{-1.0})*2.0*std::f64::consts::PI*f64::from(i)/96.0;
                let x=angle.cos();let y=angle.sin();
                let raw=[(2000.0+(x*if x<0.0{24000.0}else{26000.0}).round()) as i16,
                    (-1200.0+(y*if y<0.0{26000.0}else{28000.0}).round()) as i16];
                feed(&mut app,now,raw);now+=Duration::from_millis(20);
                if matches!(app.stick_wizard.stage(),WizardStage::Capturing(Phase::TransitionSecond)|WizardStage::Ready){break;}
            }
        }
        assert_eq!(app.stick_wizard.stage(),WizardStage::Ready);
        let at=Instant::now();
        let (st,sample,mut poll)=stick_test_frame(&mut app,at,[i16::MIN,i16::MAX]);
        app.tick_stick_capture(&st,Some(&sample),&mut poll,true,||at);
        let (candidate,raw,corrected)=app.stick_preview_at(&st,Some(&sample),&poll,true,||at).unwrap();
        assert_eq!(candidate.stick,Stick::Right);
        assert!((candidate.center.x-2000.0/32767.0).abs()<1e-9);
        assert_eq!(raw,stick_calibration::RawPoint{x:-32768,y:32767});
        assert_eq!(corrected,stick_calibration::Point{x:-1.0,y:1.0});
        // Render the actual wizard card, not the live parent frame.
        let ctx=egui::Context::default();
        for en in [false,true]{
            let out=ctx.run(egui::RawInput::default(),|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    app.stick_wizard_card(ui,en,&st,Some(&sample),&poll,true,false,||at);
                });
            });
            assert!(out.platform_output.copied_text.is_empty());
            assert!(out.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(text)
                if text.galley.text()==Text::StickWizardReady.get(en))));
        }
        assert!(app.stick_preview_at(&st,Some(&sample),&poll,true,||at+Duration::from_secs(1)).is_none());
        assert!(!app.stick_active());
        assert!(app.stick_preview_at(&st,Some(&sample),&poll,true,||at+Duration::from_secs(2)).is_none());
        let shared=lock_unpoisoned(&app.state);
        assert_eq!((shared.pad_map,shared.stick_axis_map,shared.stick_axis_inv,shared.xinput_slot),
            (original.pad_map,original.stick_axis_map,original.stick_axis_inv,original.xinput_slot));
        assert_eq!((shared.stick_deadzone,shared.stick_sens,shared.haptic_strength,shared.ctrl_orient_mode),
            (original.stick_deadzone,original.stick_sens,original.haptic_strength,original.ctrl_orient_mode));
        assert!(!app.ui_cfg_dirty&&!app.stream_cfg_dirty&&app.pad_map_work.is_none()&&app.config_writer.is_none());
        drop(shared);app.preview=true;
    }

    const KINECT_DIAG_FIXTURE:&str=concat!(
        "KINECT_DIAG_V1:INIT=starting;ENABLE=not_attempted;CONNECTION=unknown;ACQUIRE=none;SELECT=waiting;LAST_OUTCOME=none;TERMINAL=none",
        ";LAST_TRACKED=-1;LAST_POSITION_ONLY=-1;LAST_INVALID_ID=-1;LAST_MATCHES=-1;FBT_MASK_FRESH=0;POLL_AGE_MS=19000;FRAME_AGE_MS=99999;ACCEPT_AGE_MS=99999",
        ";FRAMES=0;WAIT_TIMEOUT=0;WAIT_FAILED=0;READ_FAILED=0;ENABLE_FAILED=0;SELECTED=0;EMPTY=0;AMBIGUOUS=0;INVALID_ID=0;FOREIGN=0;DUPLICATE=0;INVALID_CLOCK=0;BLOCKED=0",
        ";PHASE=initialize_full;PHASE_STATUS=entering;PHASE_AGE_MS=18000;PHASE_UPDATE_AGE_MS=18000;PHASE_CALLS=19;PHASE_LAST_ERROR=none;PHASE_LAST_ERROR_AGE_MS=99999");
    #[test]
    fn kinect_diagnostic_ui_one_shot_stale_and_late_reply() {
        let now=Instant::now();
        let joints=kinect_diag::JointShadowReceipt::parse("STATE=observed;AGE_MS=4;JOINTS=MMMMHHHHRRRRLLLLMMMM",now,now).unwrap();
        let budget=kinect_diag::BudgetReceipt::parse("STATE=observed;TIER=half;AGE_MS=3",now,now).unwrap();
        let sample=kinect_diag::KinectDiagSample::parse(KINECT_DIAG_FIXTURE,now,now).unwrap().with_joints(Some(joints)).with_budget(Some(budget));
        let mut probe=KinectDiagProbe::default();
        probe.request_with(false,||panic!("disabled request must not run"));
        assert!(probe.pending.is_none());
        let (tx,rx)=mpsc::channel();
        probe.pending=Some(rx);tx.send(Some(sample)).unwrap();
        probe.reconcile(true,None,now);
        assert!(probe.current(now).is_some() && probe.pending.is_none());
        for en in [false,true] {
            let ctx=egui::Context::default();
            let output=ctx.run(egui::RawInput::default(),|ctx| {
                egui::CentralPanel::default().show(ctx,|ui|VRFusionApp::kinect_diag_card(ui,&mut probe,true,en,now));
            });
            assert!(output.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t)
                if t.galley.text().contains("NuiInitialize (full)")&&t.galley.text().contains(Text::KinectDiagEntering.get(en)))));
            assert!(output.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t) if t.galley.text().contains("18000 ms"))));
            assert!(output.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t)
                if t.galley.text().contains(Text::KinectJointShadowTorso.get(en))&&t.galley.text().contains("MMMM"))));
            assert!(output.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t)
                if t.galley.text().contains(Text::KinectBudgetPolicy.get(en))&&t.galley.text().contains(Text::KinectBudgetHalf.get(en)))));
            assert!(probe.pending.is_none(),"painting must not auto request");
        }
        probe.reconcile(true,None,now+Duration::from_secs(2));
        assert!(probe.current(now+Duration::from_secs(2)).is_none());
        assert!(sample.budget_at(now+Duration::from_secs(2)).is_none());
        let (tx,rx)=mpsc::channel();probe.pending=Some(rx);
        probe.reconcile(false,None,now);
        assert!(tx.send(Some(sample)).is_err(),"late result after driver loss/tab exit must be discarded");
        assert!(probe.pending.is_none()&&probe.current(now).is_none());
        let (tx,rx)=mpsc::channel();probe.pending=Some(rx);tx.send(None).unwrap();
        probe.reconcile(true,None,now);
        assert!(probe.current(now).is_none(),"old/malformed/timeout must stay unknown");
        let ctx=egui::Context::default();
        let output=ctx.run(egui::RawInput::default(),|ctx| {
            egui::CentralPanel::default().show(ctx,|ui|VRFusionApp::kinect_diag_card(ui,&mut probe,false,true,now));
        });
        assert!(output.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t) if t.galley.text()==Text::KinectDiagUnknown.get(true))));
        assert!(!output.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t) if t.galley.text().contains("NuiInitialize (full)"))));
    }

    #[test]
    fn sidebar_expanded_ports_do_not_reserve_an_unpainted_strip() {
        for en in [false, true] {
            for size in [egui::vec2(1920.0,1080.0),egui::vec2(860.0,580.0)] {
                let ctx=egui::Context::default();
                ctx.set_style(VRFusionApp::control_style());
                ctx.style_mut(|style|style.animation_time=0.0);
                let mut probe=port_preflight::Probe::default();
                // Repeated frames cover scrollbar appearance and retained panel state.
                for frame in 0..16 {
                    let output=ctx.run(egui::RawInput{
                        screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,size)),
                        time:Some(frame as f64/4.0),
                        events:if frame==1 || frame==2 {vec![
                            egui::Event::PointerMoved(egui::pos2(60.0,28.0)),
                            egui::Event::PointerButton{pos:egui::pos2(60.0,28.0),
                                button:egui::PointerButton::Primary,pressed:frame==1,
                                modifiers:egui::Modifiers::NONE}
                        ]} else if frame>=7 { vec![
                            egui::Event::PointerMoved(egui::pos2(80.0,100.0)),
                            egui::Event::MouseWheel{unit:egui::MouseWheelUnit::Point,
                                delta:if frame<=10 {egui::vec2(-1000.0,-2000.0)} else {egui::vec2(1000.0,0.0)},modifiers:egui::Modifiers::NONE}
                        ] } else {vec![]},
                        ..Default::default()
                    }, |ctx| {
                        let sidebar=VRFusionApp::sidebar_panel(ctx, en, |ui| {
                            probe.ui(ui,false,en); // No OS port scan in this fixture.
                            ui.label("Extended diagnostic status and additional text that should wrap inside the sidebar.");
                            // Simulate an intrinsically wide fixed widget; it must
                            // scroll inside the panel, not move the central boundary.
                            if frame>=4 { ui.allocate_space(egui::vec2(280.0,1300.0)); }
                            ui.button(Text::NavKinect.get(en)).rect
                        });
                        let central=egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx,|ui|ui.min_rect().left());
                        assert!((sidebar.response.rect.right()-195.0).abs()<0.5,"sidebar {:?}",sidebar.response.rect);
                        assert!((central.inner-sidebar.response.rect.right()).abs()<0.5,"central starts at {}",central.inner);
                        if frame<4 {
                            assert!(sidebar.inner.content_size.x<=sidebar.inner.inner_rect.width()+1.0,
                                "ordinary sidebar text overflow: {:?} vs {:?}",sidebar.inner.content_size,sidebar.inner.inner_rect);
                        } else {
                            assert!(sidebar.inner.content_size.x>=280.0 && sidebar.inner.content_size.y>580.0);
                            if frame<7 { assert!(sidebar.inner.inner.top()>=sidebar.inner.inner_rect.bottom()); }
                            if frame==10 {
                                assert!(sidebar.inner.state.offset.x>0.0 && sidebar.inner.state.offset.y>0.0);
                            }
                            if frame==15 {
                                assert!(sidebar.inner.state.offset.x<1.0 && sidebar.inner.state.offset.y>0.0);
                                assert!(sidebar.inner.inner.intersects(sidebar.inner.inner_rect),
                                    "bottom navigation remained unreachable: {:?}",sidebar.inner.inner);
                            }
                        }
                        assert!(sidebar.inner.inner_rect.right()<=195.0);
                    });
                    if frame==3 {
                        for label in [Text::LocalPortTitle.get(en),Text::LocalPortHint.get(en),Text::LocalPortRead.get(en)] {
                            let text=output.shapes.iter().find_map(|s| match &s.shape {
                                egui::Shape::Text(t) if t.galley.text()==label=>Some(t),_=>None
                            }).unwrap_or_else(||panic!("expanded local-port text {label:?} missing: {:?}",output.shapes.iter().filter_map(|s|match &s.shape {egui::Shape::Text(t)=>Some(t.galley.text()),_=>None}).collect::<Vec<_>>()));
                            assert!(text.visual_bounding_rect().right()<=195.0,"local-port label clipped: {label}");
                        }
                    }
                }
            }
        }
    }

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
    fn queue_full_notice_keeps_rejection_and_canonical_hint(){
        let now=Instant::now();let until=now+Duration::from_secs(8);
        assert!(queue_full_notice(None,now,true).is_none());
        assert!(queue_full_notice(Some(until),until,true).is_none());
        for en in [false,true]{
            let code=diagnostic::Code::CommandQueueFull;
            let (notice,hint)=queue_full_notice(Some(until),until-Duration::from_millis(1),en).unwrap();
            assert_eq!(notice,format!("{} [COMMAND_QUEUE_FULL:104]",Text::CommandQueueFull.get(en)));
            assert_eq!(hint,format!("{}\n{}",code.label(en),code.hint(en)));
            assert!(notice.contains(if en{"Command not accepted."}else{"Команда не принята."}));
        }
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
    fn legacy_binding_does_not_assert_contradictory_route() {
        let ip:Ipv4Addr="192.0.2.5".parse().unwrap();
        assert_eq!(parse_driver_binding("IMU_SESSION:BOUND=1;IP=192.0.2.5"),Some(Some(ip)));
        assert_eq!(parse_driver_binding("IMU_SESSION:BOUND=0;IP=;LEFT_MS=0;ACCEPTED=0;FUTURE=1"),Some(None));
        assert_eq!(parse_driver_binding("IMU_SESSION:BOUND=1;IP=192.0.2.5;LEFT_MS=6000;IMU_AGE"),Some(Some(ip)));
        for malformed in ["IMU_SESSION:BOUND=0;IP=192.0.2.5", "IMU_SESSION:BOUND=0;IP=;LEFT_MS=1",
            "IMU_SESSION:BOUND=1;IP=192.0.2.5;LEFT_MS=0", "IMU_SESSION:BOUND=1;IP=192.0.2.5;LEFT_MS=0600",
            "IMU_SESSION:BOUND=1;IP=192.0.2.5;LEFT_MS=1;LEFT_MS=1", "IMU_SESSION:BOUND=0;IP=;BOUND",
            "IMU_SESSION:BOUND=0;IP=;IP", "IMU_SESSION:BOUND=0;IP=;LEFT_MS",
            "IMU_SESSION:BOUND=0;IP=;INVALID", "IMU_SESSION:BOUND=0;IP=;X=é"] {
            assert_eq!(parse_driver_binding(malformed),None,"{malformed}");
        }
        assert_eq!(parse_driver_binding(&format!("IMU_SESSION:BOUND=0;IP=;X={}","x".repeat(256))),None);
    }

    #[test]
    fn malformed_route_stays_uncertain_until_valid_reply_or_driver_loss() {
        let now=Instant::now();let ip:Ipv4Addr="192.0.2.5".parse().unwrap();
        let mut st=AppState::default();st.adb_target="ExactUSB".into();
        let connected=AdbStatus::Connected{endpoint:"ExactUSB".into(),ip:None,control_ip:Some(IpAddr::V4(ip)),battery:None,charging:false};
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));app.preview=false;
        let revoker=app.profile_session.binding_revoker();
        apply_adb_snapshot(&mut st,connected.clone(),false);assert!(st.phone_connected);
        assert!(!app.selection_locked(&st,now));
        // A generic old driver failure does not masquerade as malformed route data.
        publish_binding_fault(&mut st,None,false,true,&revoker);assert!(!st.driver_binding_fault);
        let revision=st.driver_binding_revision;
        publish_binding_fault(&mut st,None,true,true,&revoker);
        assert!(st.driver_binding_fault&&st.driver_binding_revision!=revision);
        st.driver_binding=Some((now,Some(ip)));
        assert!(current_driver_binding(&st,now).is_none());
        assert!(!st.phone_connected&&st.phone_ip.is_empty());
        let fault_revision=st.driver_binding_revision;
        publish_binding_fault(&mut st,None,false,true,&revoker);
        assert!(st.driver_binding_fault&&st.driver_binding_revision==fault_revision);
        apply_adb_snapshot(&mut st,connected.clone(),false);
        assert!(!st.phone_connected&&st.phone_ip.is_empty());
        assert!(app.selection_locked(&st,now)&&start_destination(&st).is_none()&&!audio_clock_idle(&st,now));
        // A stale cloned ADB frame cannot be treated as newly verified.
        st.phone_connected=true;st.phone_ip=ip.to_string();st.serial="ExactUSB".into();
        assert!(app.phone_setting_route(&st,now,true).is_none());
        publish_binding_fault(&mut st,Some(None),false,true,&revoker);
        publish_optical_binding(&mut st,Some(None),Some(None),true,now,&revoker);
        assert!(!st.driver_binding_fault&&st.driver_binding_revision!=fault_revision);
        apply_adb_snapshot(&mut st,connected.clone(),false);assert!(st.phone_connected);
        publish_binding_fault(&mut st,None,true,true,&revoker);
        publish_binding_fault(&mut st,None,false,false,&revoker);
        assert!(!st.driver_binding_fault);
        apply_adb_snapshot(&mut st,connected,false);assert!(st.phone_connected);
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
    fn future_binding_is_neither_route_authority_nor_permission_to_switch() {
        let now=Instant::now();let received=now+Duration::from_secs(5);
        let ip:Ipv4Addr="192.168.4.5".parse().unwrap();
        let mut st=AppState::default();st.adb_target="ExactUSB".into();
        let connected=AdbStatus::Connected {endpoint:"ExactUSB".into(),ip:None,
            control_ip:Some(IpAddr::V4(ip)),battery:None,charging:false};
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));app.preview=false;
        st.driver_binding=Some((received,Some(ip)));
        assert_eq!(current_driver_binding(&st,now),None,"future bound receipt is not a current route");
        assert!(app.selection_locked(&st,now),"uncertain route must keep selection locked");
        apply_adb_snapshot(&mut st,connected.clone(),false);
        assert!(!st.phone_connected&&st.phone_ip.is_empty(),"future route must not authorize control");
        st.driver_binding=Some((received,None));
        assert!(app.selection_locked(&st,now),"future unbound receipt is not confirmed unbound");
        apply_adb_snapshot(&mut st,connected.clone(),false);
        assert!(!st.phone_connected&&st.phone_ip.is_empty());
        st.driver_binding=Some((now,Some(ip)));
        apply_adb_snapshot(&mut st,connected,false);
        assert!(st.phone_connected&&st.phone_ip==ip.to_string());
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
            "stick_deadzone": 1e309,
            "stick_sens": 9.0,
            "haptic_strength": -2.0,
            "kinect_smooth": 1e309,
            "kinect_center_z": 99.0,
            "kinect_height": -5.0,
            "cam_mode": 99,
            "ipd_shift": 500,
            "lens_scale": 1e309,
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
    fn explicit_import_preview_survives_fresh_same_epoch_not_aba_or_ttl() {
        use profile_store::{Pair,Selection,Snapshot,Intent};
        let t=Instant::now(); let past=t.checked_sub(Duration::from_secs(10)).unwrap();
        let root=std::env::temp_dir().join(format!("vrfusion-import-ui-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        let src_pair=Pair::new("00000000-0000-4000-8000-000000000001","same").unwrap();
        let dest_pair=Pair::new("00000000-0000-4000-8000-000000000002","same").unwrap();
        let source=Selection::new(src_pair.clone(),1).unwrap();
        let mut values=state_optics(&AppState::default());values.ipd_mm_x10=711;values.roll=true;values.flip=true;
        let snapshot=Snapshot::load(&root).unwrap().prepare_save(&source,values,Intent::Create).unwrap().commit(&Mutex::new(Some(source.clone()))).unwrap();
        let mut session=profile_session::ProfileSession::default();
        session.observe(Some(("lan",past+Duration::from_secs(2))),Some((dest_pair.clone(),past+Duration::from_secs(2))),past);
        let original=session.profile_permit(past).unwrap();
        session.observe(Some(("lan",t+Duration::from_secs(60))),Some((dest_pair.clone(),t+Duration::from_secs(60))),past+Duration::from_secs(1));
        let active=session.profile_permit(t).unwrap();
        assert!(!original.valid_now() && active.valid_now());
        assert!(original.send_permit().same_epoch(&active.send_permit()));
        let choices=snapshot.import_sources(active.selection());assert_eq!(choices.len(),1);
        assert!(choices[0]==src_pair && choices[0].profile_slug()=="same");
        let mut panel=ImportPanel{permit:original,catalog:snapshot,sources:choices,chosen:0,preview:None,expires:t+IMPORT_PREVIEW_TTL};
        assert!(panel.current(&active,t)); panel.build_preview(&active,Intent::Create,t).unwrap();
        assert!(panel.preview.as_ref().unwrap().values==values); assert!(panel.preview.as_ref().unwrap().prior.is_none());
        // Preview alone neither creates a destination nor changes the source.
        assert!(Snapshot::load(&root).unwrap().selected(active.selection()).is_err());
        assert!(Snapshot::load(&root).unwrap().selected(&source).unwrap()==values);
        assert!(!panel.current(&active,panel.expires));
        // Existing preview is immutable: explicit confirmation uses exact Pending,
        // current same epoch and the shorter captured deadline.
        let pending=panel.preview.take().unwrap().pending;
        let next=pending.commit_with_deadline(active.shared_selection(),active.deadline().min(panel.expires)).unwrap();
        assert!(next.selected(active.selection()).unwrap()==values && next.selected(&source).unwrap()==values);
        session.revoke();
        session.observe(Some(("lan",t+Duration::from_secs(60))),Some((dest_pair,t+Duration::from_secs(60))),t);
        let reselected=session.profile_permit(t).unwrap();assert!(!panel.current(&reselected,t));
        std::fs::remove_file(root.join(profile_store::NAME)).unwrap();std::fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn profile_legacy_optics_unchanged_on_unrelated_ui_save() {
        let mut st=AppState::default(); st.ipd_mm=71.5; st.neck_offset_cm=12.5; st.lens_scale=1.23;
        st.offset_y=-71; st.divider_px=43; st.ipd_shift=20; st.hud_scale=1.55; st.flip_180=true; st.roll_inv=true;
        let legacy=state_optics(&st); let saved=ui_json(&st);
        set_state_optics(&mut st,state_optics(&AppState::default())); st.lang_en=!st.lang_en;
        let actual=ui_json_with_legacy(&st,legacy);
        for field in ["ipd_mm","neck_offset_cm","lens_scale","offset_y","divider_px","ipd_shift","hud_scale"] {
            assert_eq!(json_num(&actual,field),json_num(&saved,field),"{field}");
        }
        for field in ["flip_180","roll_inv"] {assert_eq!(json_bool(&actual,field),json_bool(&saved,field),"{field}");}
        assert_eq!(json_bool(&actual,"lang_en"),Some(st.lang_en));
    }

    #[test]
    fn rotation_source_requires_current_selected_measured_route_and_is_localized() {
        let now=Instant::now();
        let ip="192.0.2.1".parse::<Ipv4Addr>().unwrap();
        let key=phone_hdr::PhoneKey::Wifi{target:ip.to_string(),ip:IpAddr::V4(ip),connected_serial:None};
        let mut st=AppState::default();
        st.phone_connected=true;st.phone_ip=ip.to_string();st.adb_target=ip.to_string();st.driver_binding=Some((now,Some(ip)));
        let reply=format!("IMU_SESSION:BOUND=1;IP={ip};LEFT_MS=1000;EPOCH={BINDING_EPOCH_A};REQ={BINDING_REQ};IMU_AGE=100");
        st.driver_profile_binding=parse_profile_binding(&reply,BINDING_REQ,now,now).unwrap().1;
        assert!(selected_rotation_route(&st,Some(&key),now,true));
        // The real shared AppState has no ADB-derived phone_connected/IP.
        // Its current driver proof is still valid for the frame's exact peer.
        let mut shared=AppState::default();
        shared.adb_target=st.adb_target.clone();shared.driver_binding=st.driver_binding;
        shared.driver_profile_binding=st.driver_profile_binding.clone();
        assert!(!shared.phone_connected&&shared.phone_ip.is_empty());
        assert!(shared_rotation_binding_current(&st,&shared,now));
        shared.driver_binding_revision=1;
        assert!(!shared_rotation_binding_current(&st,&shared,now));
        shared.driver_binding_revision=st.driver_binding_revision;
        let replaced=reply.replace(BINDING_EPOCH_A,BINDING_EPOCH_B);
        shared.driver_profile_binding=parse_profile_binding(&replaced,BINDING_REQ,now,now).unwrap().1;
        assert!(!shared_rotation_binding_current(&st,&shared,now));
        shared.driver_profile_binding=st.driver_profile_binding.clone();
        assert!(!shared_rotation_binding_current(&st,&shared,now+Duration::from_millis(1000)));
        shared.adb_target="192.0.2.2".into();
        assert!(!shared_rotation_binding_current(&st,&shared,now));
        assert!(!selected_rotation_route(&st,Some(&key),now,false));
        assert!(!selected_rotation_route(&st,None,now,true));
        let other_ip="192.0.2.2".parse::<Ipv4Addr>().unwrap();
        let other=phone_hdr::PhoneKey::Wifi{target:other_ip.to_string(),ip:IpAddr::V4(other_ip),connected_serial:None};
        assert!(!selected_rotation_route(&st,Some(&other),now,true));
        let wrong_serial=phone_hdr::PhoneKey::Usb{serial:"SYNTHETIC_2".into()};
        assert!(!selected_rotation_route(&st,Some(&wrong_serial),now,true));
        assert!(!selected_rotation_route(&st,Some(&key),now+Duration::from_millis(1000),true));
        st.phone_ip="192.0.2.2".into();
        assert!(!selected_rotation_route(&st,Some(&key),now,true));
        st.phone_ip=ip.to_string();st.driver_profile_binding=None;
        assert!(!selected_rotation_route(&st,Some(&key),now,true));
        let old=reply.replace(";IMU_AGE=100","");
        st.driver_profile_binding=parse_profile_binding(&old,BINDING_REQ,now,now).unwrap().1;
        assert!(!selected_rotation_route(&st,Some(&key),now,true));
        assert_eq!(format_rotation_source(Some(phone_hdr::RotationSource::Game),true),Text::PhoneRotationGame.get(true));
        assert_eq!(format_rotation_source(Some(phone_hdr::RotationSource::Fused),false),Text::PhoneRotationFused.get(false));
        assert_eq!(format_rotation_source(None,true),Text::PhoneRotationUnknown.get(true));
        assert_eq!(format_rotation_source(Some(phone_hdr::RotationSource::Unknown),false),Text::PhoneRotationUnknown.get(false));
        let mut fence=RotationRouteFence::default();
        assert_eq!(fence.observe(1,Some(&key),now,true),Some(now));
        let next=now+Duration::from_millis(10);
        assert_eq!(fence.observe(1,Some(&key),next,true),Some(now));
        // A pending request started after the old UI frame began but before
        // the actual observed replacement must still be below the new floor.
        let between=now+Duration::from_millis(5);
        let replacement_floor=fence.observe(2,Some(&key),next,true).unwrap();
        assert_eq!(replacement_floor,next); // same-address new lease
        assert!(between<replacement_floor);
        assert_eq!(fence.observe(2,Some(&key),next,false),None);
        let resumed=next+Duration::from_millis(10);
        assert_eq!(fence.observe(2,Some(&key),resumed,true),Some(resumed));
    }

    #[test]
    fn diagnostic_rotation_copy_rechecks_live_route_and_existing_fence_at_click(){
        let start=Instant::now();
        let ip="192.0.2.1".parse::<Ipv4Addr>().unwrap();
        let key=phone_hdr::PhoneKey::Wifi{target:ip.to_string(),ip:IpAddr::V4(ip),connected_serial:None};
        let mut frame=AppState::default();frame.phone_connected=true;frame.phone_ip=ip.to_string();frame.adb_target=ip.to_string();
        let mut shared=AppState::default();shared.adb_target=frame.adb_target.clone();
        let bind=|at:Instant,epoch:&str|parse_profile_binding(
            &format!("IMU_SESSION:BOUND=1;IP={ip};LEFT_MS=2000;EPOCH={epoch};REQ={BINDING_REQ};IMU_AGE=100"),
            BINDING_REQ,at,at).unwrap().1;
        frame.driver_binding=Some((start,Some(ip)));shared.driver_binding=frame.driver_binding;
        frame.driver_profile_binding=bind(start,BINDING_EPOCH_A);shared.driver_profile_binding=frame.driver_profile_binding.clone();
        let mut fence=RotationRouteFence::default();
        let sample=|at:Instant,floor:Instant| (start>=floor&&at.checked_duration_since(start).is_some_and(|age|age<Duration::from_secs(3)))
            .then_some(phone_hdr::RotationSource::Game);
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,start,true,sample),None);
        fence.observe(0,Some(&key),start,true);
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,start,true,sample),Some(phone_hdr::RotationSource::Game));
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,start,true,|_,_|Some(phone_hdr::RotationSource::Unknown)),None);
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,start,false,sample),None);
        let legacy=phone_hdr::Capabilities::parse("STAT:ROT_SOURCE=GAME").unwrap();
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,start,true,|at,floor|legacy.rotation_source_after(at,floor)),None);
        shared.driver_binding_revision=1;shared.driver_profile_binding=bind(start,BINDING_EPOCH_B);
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,start,true,sample),None);
        frame.driver_binding_revision=1;frame.driver_profile_binding=shared.driver_profile_binding.clone();
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,start,true,sample),None); // click cannot observe new epoch
        let changed=start+Duration::from_millis(1);
        fence.observe(1,Some(&key),changed,true);
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,changed,true,sample),None); // old request precedes new floor
        fence.observe(1,Some(&key),changed,false);
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,changed,true,sample),None);
        // Renew the same route at the click; packet liveness alone cannot
        // extend the earlier status request's exact three-second deadline.
        frame.driver_binding_revision=2;shared.driver_binding_revision=2;
        fence.observe(2,Some(&key),start,true);
        let expiry=start+Duration::from_secs(3);
        frame.driver_binding=Some((expiry,Some(ip)));shared.driver_binding=frame.driver_binding;
        frame.driver_profile_binding=bind(expiry,BINDING_EPOCH_A);shared.driver_profile_binding=frame.driver_profile_binding.clone();
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,expiry,true,sample),None);
        let before_expiry=expiry-Duration::from_millis(1);
        frame.driver_binding=Some((before_expiry,Some(ip)));shared.driver_binding=frame.driver_binding;
        frame.driver_profile_binding=bind(before_expiry,BINDING_EPOCH_A);shared.driver_profile_binding=frame.driver_profile_binding.clone();
        assert_eq!(rotation_source_for_copy(&frame,&shared,Some(&key),&fence,before_expiry,true,sample),Some(phone_hdr::RotationSource::Game));
    }

    #[test]
    fn diagnostic_decoder_copy_rechecks_live_route_and_whole_interval(){
        let start=Instant::now();let at=start+Duration::from_millis(2101);
        let ip="192.0.2.1".parse::<Ipv4Addr>().unwrap();
        let key=phone_hdr::PhoneKey::Wifi{target:ip.to_string(),ip:IpAddr::V4(ip),connected_serial:None};
        let mut frame=AppState::default();frame.phone_connected=true;frame.phone_ip=ip.to_string();frame.adb_target=ip.to_string();
        let mut shared=AppState::default();shared.adb_target=frame.adb_target.clone();
        let bind=|at:Instant,epoch:&str|parse_profile_binding(
            &format!("IMU_SESSION:BOUND=1;IP={ip};LEFT_MS=2000;EPOCH={epoch};REQ={BINDING_REQ};IMU_AGE=100"),
            BINDING_REQ,at,at).unwrap().1;
        frame.driver_binding=Some((at,Some(ip)));shared.driver_binding=frame.driver_binding;
        frame.driver_profile_binding=bind(at,BINDING_EPOCH_A);shared.driver_profile_binding=frame.driver_profile_binding.clone();
        let sample=decoder_activity::DecoderActivity::parse_modern("STAT:DEC_ACTIVITY_V1=4,1,100,2000,0,1,20,1,0,10,2,8",at,at).unwrap();
        let mut owner=decoder_activity::Owner::new(start);
        let mut fence=RotationRouteFence::default();fence.observe(0,Some(&key),start,true);
        assert!(owner.observe(Some(&key),Some((0,start)),None,start).is_none());
        assert_eq!(owner.observe(Some(&key),Some((0,start)),Some(sample),at),Some(sample));
        assert_eq!(decoder_for_copy(&frame,&shared,Some(&key),&fence,at,true,true,Some(&owner)),Some(sample));
        assert!(decoder_for_copy(&frame,&shared,Some(&key),&fence,at,true,false,Some(&owner)).is_none());
        assert!(decoder_for_copy(&frame,&shared,Some(&key),&fence,at,false,true,Some(&owner)).is_none());
        let outcome=Outcome{operation:Operation::Start,status:SessionStatus::Started,detail:String::new(),diagnostic:None};
        let stages=stage_telemetry::Session::default();
        assert!(decoder_owner_active(Some(&outcome),Some(&stages)));
        let copied=decoder_for_copy(&frame,&shared,Some(&key),&fence,at,true,true,Some(&owner));
        assert!(diagnostic_snapshot::Snapshot::capture(Some(&outcome),None,Some(&stages),copied,None,at,100).json().contains("\"phone_decoder_activity\":{\"route\":\"selected_lan_route\""));
        shared.driver_profile_binding=None; // legacy/unbound current raw proof
        assert!(decoder_for_copy(&frame,&shared,Some(&key),&fence,at,true,true,Some(&owner)).is_none());
        shared.driver_binding_revision=1;shared.driver_profile_binding=bind(at,BINDING_EPOCH_B);
        assert!(decoder_for_copy(&frame,&shared,Some(&key),&fence,at,true,true,Some(&owner)).is_none());
        frame.driver_binding_revision=1;frame.driver_profile_binding=shared.driver_profile_binding.clone();
        assert!(decoder_for_copy(&frame,&shared,Some(&key),&fence,at,true,true,Some(&owner)).is_none());
        fence.observe(1,Some(&key),at,true);
        assert!(decoder_for_copy(&frame,&shared,Some(&key),&fence,at,true,true,Some(&owner)).is_none());
        // Renew the original route for a time-only expiry case. The decoder
        // sample's exact four-second deadline still cannot be extended.
        frame.driver_binding_revision=0;shared.driver_binding_revision=0;
        fence.observe(0,Some(&key),start,true);
        let expiry=at+Duration::from_millis(3900);
        frame.driver_binding=Some((expiry,Some(ip)));shared.driver_binding=frame.driver_binding;
        frame.driver_profile_binding=bind(expiry,BINDING_EPOCH_A);shared.driver_profile_binding=frame.driver_profile_binding.clone();
        assert!(decoder_for_copy(&frame,&shared,Some(&key),&fence,expiry,true,true,Some(&owner)).is_none());
    }

    const BINDING_REQ:&str="0123456789abcdef";
    const BINDING_EPOCH_A:&str="0123456789abcdef0123456789abcdef";
    const BINDING_EPOCH_B:&str="1123456789abcdef0123456789abcdef";
    fn profile_proof(epoch:&str,left:u64,requested:Instant,received:Instant)->ProfileBinding {
        parse_profile_binding(&format!("IMU_SESSION:BOUND=1;IP=192.0.2.1;LEFT_MS={left};EPOCH={epoch};REQ={BINDING_REQ}"),
            BINDING_REQ,requested,received).unwrap().1.unwrap()
    }

    #[test]
    fn profile_route_requires_exact_fresh_binding_and_active_connection() {
        let now=Instant::now(); let ip=Ipv4Addr::new(192,0,2,1); let mut st=AppState::default();
        st.phone_connected=true; st.phone_ip=ip.to_string(); st.driver_binding=Some((now,Some(ip)));
        assert!(optical_route(&st,None,now,true).is_none()); // legacy status is not proof
        st.driver_profile_binding=Some(profile_proof(BINDING_EPOCH_A,500,now,now));
        let (route,deadline)=optical_route(&st,None,now,true).unwrap();
        assert_eq!(route.1,ip.to_string()); assert_eq!(deadline,now+Duration::from_millis(500));
        assert!(optical_route(&st,None,deadline,true).is_none());
        assert!(optical_route(&st,None,now,false).is_none());
        st.phone_ip="192.0.2.2".into(); assert!(optical_route(&st,None,now,true).is_none());
        st.phone_ip=ip.to_string(); st.driver_binding=Some((now+Duration::from_millis(1),Some(ip)));
        assert!(optical_route(&st,None,now,true).is_none());
    }

    #[test]
    fn modern_binding_proof_is_correlated_bounded_and_fail_closed() {
        let at=Instant::now(); let received=at+Duration::from_millis(100);
        let full=format!("IMU_SESSION:BOUND=1;IP=192.0.2.1;LEFT_MS=500;ACCEPTED=0;REJECTED=0;CMD_REJECTED=0;EPOCH={BINDING_EPOCH_A};REQ={BINDING_REQ}");
        let proof=parse_profile_binding(&full,BINDING_REQ,at,received).unwrap().1.unwrap();
        assert!(!proof.current_at(at)); assert!(proof.current_at(received));
        assert_eq!(proof.deadline,at+Duration::from_millis(500));
        assert!(!proof.current_at(proof.deadline));
        assert!(parse_profile_binding(&full,BINDING_REQ,at,proof.deadline).unwrap().1.is_none());
        assert!(parse_profile_binding(&full,BINDING_REQ,received,at).is_none());
        assert_eq!(profile_proof(BINDING_EPOCH_A,6000,at,received).deadline,at+Duration::from_secs(2));
        for malformed in [full.replace("LEFT_MS=500","LEFT_MS=0"),full.replace("LEFT_MS=500","LEFT_MS=6001"),
            full.replace("LEFT_MS=500","LEFT_MS=18446744073709551616"),full.replace("LEFT_MS=500","LEFT_MS=500;LEFT_MS=500"),
            full.replace("LEFT_MS=500;",""),full.replace("LEFT_MS=500","LEFT_MS=0500"),
            full.replace(BINDING_EPOCH_A,&BINDING_EPOCH_A.to_uppercase()),full.replace(BINDING_EPOCH_A,"00000000000000000000000000000000"),
            full.replace(&format!("EPOCH={BINDING_EPOCH_A};"),""),full.replace(BINDING_REQ,"1123456789abcdef"),
            format!("{full};REQ={BINDING_REQ}"),format!("{full};EPOCH={BINDING_EPOCH_A}")] {
            assert!(parse_profile_binding(&malformed,BINDING_REQ,at,received).is_none());
        }
        let no_epoch=full.replace(BINDING_EPOCH_A,"");
        assert!(parse_profile_binding(&no_epoch,BINDING_REQ,at,received).unwrap().1.is_none());
        let unbound=format!("IMU_SESSION:BOUND=0;IP=;LEFT_MS=0;EPOCH=;REQ={BINDING_REQ}");
        assert!(matches!(parse_profile_binding(&unbound,BINDING_REQ,at,received),Some((None,None))));
        assert!(parse_profile_binding(&unbound.replace("IP=;","IP=192.0.2.1;"),BINDING_REQ,at,received).is_none());
    }

    #[test]
    fn coherent_imu_age_is_independent_of_primary_lease_and_bounds_direct_control(){
        let at=Instant::now();let received=at+Duration::from_millis(50);
        let base=format!("IMU_SESSION:BOUND=1;IP=192.0.2.1;LEFT_MS=1800;EPOCH={BINDING_EPOCH_A};REQ={BINDING_REQ}");
        let measured=parse_profile_binding(&format!("{base};IMU_AGE=1500"),BINDING_REQ,at,received).unwrap().1.unwrap();
        assert_eq!(measured.deadline,at+Duration::from_millis(1800));
        assert_eq!(measured.imu_deadline_at(received),Some(at+Duration::from_millis(500)));
        assert!(measured.imu_deadline_at(at+Duration::from_millis(500)).is_none());
        assert!(measured.current_at(at+Duration::from_millis(501)));
        assert!(measured.imu_deadline_at(at).is_none());
        for suffix in ["",";IMU_AGE=99999",";IMU_AGE=2000",";IMU_AGE=1999",";IMU_AGE=100000",
            ";IMU_AGE=-1",";IMU_AGE=00",";IMU_AGE=0 ",";IMU_AGE",";IMU_AGE=0;IMU_AGE=0"]{
            let primary=parse_profile_binding(&format!("{base}{suffix}"),BINDING_REQ,at,received).unwrap().1.unwrap();
            assert!(primary.current_at(received),"{suffix}");
            assert!(primary.imu_deadline_at(received).is_none(),"{suffix}");
        }
        let short=base.replace("LEFT_MS=1800","LEFT_MS=100");
        let p=parse_profile_binding(&format!("{short};IMU_AGE=0"),BINDING_REQ,at,received).unwrap().1.unwrap();
        assert_eq!(p.imu_deadline_at(received),Some(at+Duration::from_millis(100)));
        let wrong=base.replace(BINDING_REQ,"1123456789abcdef");
        assert!(parse_profile_binding(&format!("{wrong};IMU_AGE=0"),BINDING_REQ,at,received).is_none());
        let unbound=format!("IMU_SESSION:BOUND=0;IP=;LEFT_MS=0;EPOCH=;REQ={BINDING_REQ};IMU_AGE=99999");
        assert!(matches!(parse_profile_binding(&unbound,BINDING_REQ,at,received),Some((None,None))));
    }

    #[test]
    fn direct_lan_requires_measured_exact_binding_but_adb_remains_independent(){
        let now=Instant::now();let ip:Ipv4Addr="192.168.4.5".parse().unwrap();
        let base=format!("IMU_SESSION:BOUND=1;IP={ip};LEFT_MS=6000;EPOCH={BINDING_EPOCH_A};REQ={BINDING_REQ}");
        let mut st=AppState::default();st.adb_target=ip.to_string();st.lan_selection=true;
        st.imu_alive=true;st.driver_binding=Some((now,Some(ip)));
        st.driver_profile_binding=parse_profile_binding(&base,BINDING_REQ,now,now).unwrap().1;
        apply_adb_snapshot(&mut st,AdbStatus::Disabled,false);
        assert!(!st.phone_connected,"legacy flag/lease alone must not infer LAN control");
        st.driver_profile_binding=parse_profile_binding(&format!("{base};IMU_AGE=100"),BINDING_REQ,now,now).unwrap().1;
        apply_adb_snapshot(&mut st,AdbStatus::Disabled,false);
        assert!(st.phone_connected&&measured_imu_deadline(&st,now).is_some());
        st.adb_target="192.168.4.6".into();apply_adb_snapshot(&mut st,AdbStatus::Disabled,false);
        assert!(!st.phone_connected&&st.phone_ip.is_empty());
        st.adb_target="ExactUSB".into();st.lan_selection=false;st.driver_profile_binding=None;st.imu_alive=false;
        let adb=AdbStatus::Connected{endpoint:"ExactUSB".into(),ip:None,control_ip:Some(IpAddr::V4(ip)),battery:None,charging:false};
        apply_adb_snapshot(&mut st,adb,false);
        assert!(st.phone_connected&&st.serial=="ExactUSB","explicit verified ADB remains independent");
    }

    #[test]
    fn phone_settings_use_measured_route_and_queue_rejects_revoked_lan_command(){
        let now=Instant::now();let ip:Ipv4Addr="192.0.2.1".parse().unwrap();
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));app.preview=false;
        let mut st=AppState::default();st.phone_connected=true;st.phone_ip=ip.to_string();st.adb_target=ip.to_string();
        let revoker=app.profile_session.binding_revoker();
        let base=format!("IMU_SESSION:BOUND=1;IP={ip};LEFT_MS=6000;EPOCH={BINDING_EPOCH_A};REQ={BINDING_REQ};IMU_AGE=500");
        let proof=parse_profile_binding(&base,BINDING_REQ,now,now).unwrap().1;
        publish_optical_binding(&mut st,Some(Some(ip)),Some(proof),true,now,&revoker);
        app.profile_session.observe_fenced(optical_route(&st,None,now,true),None,now,st.driver_binding_revision);
        let permit=match app.phone_setting_route(&st,now,false){Some(PhoneSettingRoute::Measured(p))=>p,_=>panic!("direct LAN needs measured permit")};
        let addr=phone_control_address(&st.phone_ip).unwrap();
        let cmd=OutboundCmd::GuardedPhoneReliable{addr,payload:"LANG RU\n".into(),permit:permit.clone()};
        let q=CommandQueue::new();q.push(cmd.clone()).unwrap();
        let sentinel=OutboundCmd::PhoneReliable{addr,payload:"sentinel".into()};q.push(sentinel).unwrap();
        assert!(!permit.valid_at(now+Duration::from_millis(1500)));
        app.profile_session.revoke();
        let dequeued=q.pop_wait();
        assert!(matches!(dequeued,OutboundCmd::GuardedPhoneReliable{permit,..} if !permit.valid_now()),"worker's existing send guard must reject revoked work");
        let q=CommandQueue::new();q.push(cmd).unwrap(); // stale enqueue must not enter queue
        let explicit=OutboundCmd::PhoneReliable{addr,payload:"LANG EN\n".into()};q.push(explicit.clone()).unwrap();
        assert_eq!(q.pop_wait(),explicit);
        assert!(app.phone_setting_route(&st,now,true).is_none(),"active stale route cannot fall back");
        st.serial="ExactUSB".into();st.phone_connected=true;
        assert!(matches!(app.phone_setting_route(&st,now,false),Some(PhoneSettingRoute::VerifiedAdb)));
        st.serial.clear();st.phone_connected=false;st.driver_binding=None;st.driver_profile_binding=None;
        assert!(app.phone_setting_route(&st,now,true).is_none(),"default/persisted idle target is not explicit");
        // Shared state is the actual authority, rather than only the cloned
        // UI frame. The user explicitly selects this exact endpoint now.
        {
            let mut shared=lock_unpoisoned(&app.state);
            shared.adb_target=st.adb_target.clone();shared.driver_binding_revision=st.driver_binding_revision;
            shared.driver_binding=None;shared.driver_profile_binding=None;shared.driver_sample=None;
        }
        app.explicit_phone_settings_target=app.mint_explicit_idle_token(&st.adb_target);
        assert!(matches!(app.phone_setting_route(&st,now,true),Some(PhoneSettingRoute::ExplicitIdle)));
        assert!(app.phone_setting_route(&st,now,false).is_none(),"General Apply requires connected phone");
        st.driver_binding=Some((now-Duration::from_secs(3),Some(ip)));
        assert!(app.phone_setting_route(&st,now,true).is_none(),"stale previous active binding is uncertainty");
        st.driver_binding=None;
        // A whole active→unbound transition between frames leaves no visible
        // active binding but MUST invalidate the older explicit token.
        {
            let mut shared=lock_unpoisoned(&app.state);
            publish_optical_binding(&mut shared,Some(Some(ip)),Some(None),true,now,&revoker);
            publish_optical_binding(&mut shared,Some(None),Some(None),true,now,&revoker);
            assert!(shared.driver_binding_revision!=st.driver_binding_revision);
            assert!(!app.phone_session_uncertain(&shared,now));
            assert!(!app.explicit_idle_allowed_locked(&st,&shared,now));
        }
        assert!(app.phone_setting_route(&st,now,true).is_none(),"stale prior frame cannot authorize");
        st.driver_binding_revision=lock_unpoisoned(&app.state).driver_binding_revision;
        assert!(app.phone_setting_route(&st,now,true).is_none(),"new idle frame cannot revive the old token");
        app.explicit_phone_settings_target=app.mint_explicit_idle_token(&st.adb_target);
        assert!(matches!(app.phone_setting_route(&st,now,true),Some(PhoneSettingRoute::ExplicitIdle)));
        // A newly observed binding invalidates classification and the dispatch
        // recheck even before the UI frame has updated.
        {
            let mut shared=lock_unpoisoned(&app.state);
            publish_optical_binding(&mut shared,Some(Some(ip)),Some(None),true,now,&revoker);
            assert!(!app.explicit_idle_allowed_locked(&st,&shared,now));
        }
        assert!(app.phone_setting_route(&st,now,true).is_none());
        st.serial="ExactUSB".into();st.phone_connected=true;
        assert!(matches!(app.phone_setting_route(&st,now,false),Some(PhoneSettingRoute::VerifiedAdb)));
        st.serial.clear();st.phone_connected=false;st.adb_target="192.0.2.2".into();
        assert!(app.phone_setting_route(&st,now,true).is_none(),"explicit selection cannot authorize a different target");
    }

    #[test]
    fn recenter_uses_capped_measured_permit_and_legacy_hint_only_locks_selection(){
        let now=Instant::now();let ip:Ipv4Addr="192.0.2.1".parse().unwrap();
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));app.preview=false;
        let mut st=AppState::default();st.phone_connected=true;st.phone_ip=ip.to_string();
        st.driver_sample=Some(DriverSample::parse("IMU_ALIVE=1",now));
        assert!(app.selection_locked(&st,now));
        assert!(!app.selection_locked(&st,now+Duration::from_secs(2)));
        assert!(app.measured_action_permit(&st,now).is_none());
        let revoker=app.profile_session.binding_revoker();
        let base=format!("IMU_SESSION:BOUND=1;IP={ip};LEFT_MS=6000;EPOCH={BINDING_EPOCH_A};REQ={BINDING_REQ}");
        let modern=parse_profile_binding(&format!("{base};IMU_AGE=1500"),BINDING_REQ,now,now).unwrap().1;
        publish_optical_binding(&mut st,Some(Some(ip)),Some(modern),true,now,&revoker);
        app.profile_session.observe_fenced(optical_route(&st,None,now,true),None,now,st.driver_binding_revision);
        let primary=app.profile_session.manual_permit(now).unwrap();
        let recenter=app.measured_action_permit(&st,now).unwrap();
        assert!(recenter.same_epoch(&primary));
        assert!(recenter.valid_at(now+Duration::from_millis(499)));
        assert!(!recenter.valid_at(now+Duration::from_millis(500)));
        assert!(primary.valid_at(now+Duration::from_millis(501)));
        let revision=st.driver_binding_revision;
        let missing=parse_profile_binding(&base,BINDING_REQ,now,now).unwrap().1;
        publish_optical_binding(&mut st,Some(Some(ip)),Some(missing),true,now,&revoker);
        assert_eq!(st.driver_binding_revision,revision,"missing measurement must not rotate primary lease");
        assert!(primary.valid_at(now+Duration::from_millis(600)));
        assert!(app.measured_action_permit(&st,now).is_none(),"no old measurement borrowing");
        let replaced=base.replace(BINDING_EPOCH_A,BINDING_EPOCH_B);
        let new=parse_profile_binding(&format!("{replaced};IMU_AGE=0"),BINDING_REQ,now,now).unwrap().1;
        publish_optical_binding(&mut st,Some(Some(ip)),Some(new),true,now,&revoker);
        assert!(!recenter.valid_at(now)&&!primary.valid_at(now),"same-IP new epoch revokes queued action");
    }

    #[test]
    fn profile_binding_publication_revokes_without_ui_and_rejects_stale_frame() {
        let now=Instant::now(); let ip=Ipv4Addr::new(192,0,2,1); let mut st=AppState::default();
        let mut session:profile_session::ProfileSession<OpticalRoute>=Default::default(); let revoker=session.binding_revoker();
        st.phone_connected=true; st.phone_ip=ip.to_string();
        publish_optical_binding(&mut st,Some(Some(ip)),Some(Some(profile_proof(BINDING_EPOCH_A,2000,now,now))),true,now,&revoker);
        let old_rev=st.driver_binding_revision; let old_route=optical_route(&st,None,now,true).unwrap();
        let pair=profile_store::Pair::new("00000000-0000-4000-8000-000000000001","A").unwrap();
        session.observe_fenced(Some(old_route.clone()),Some((pair.clone(),now+Duration::from_secs(3))),now,old_rev);
        let old=session.profile_permit(now).unwrap();
        publish_optical_binding(&mut st,None,None,true,now,&revoker); // No reply retains only captured proof.
        assert_eq!(st.driver_binding_revision,old_rev); assert!(old.valid_now());
        // Changed driver binding epoch at same IP must revoke before UI observes it.
        publish_optical_binding(&mut st,Some(Some(ip)),Some(Some(profile_proof(BINDING_EPOCH_B,2000,now,now))),true,now,&revoker);
        assert!(!old.valid_now() && !old.send_permit().valid_now());
        assert!(old.shared_selection().lock().unwrap().is_none());
        session.observe_fenced(Some(old_route),Some((pair.clone(),now+Duration::from_secs(3))),now,old_rev);
        assert!(session.profile_permit(now).is_none());
        session.observe_fenced(optical_route(&st,None,now,true),Some((pair.clone(),now+Duration::from_secs(3))),now,st.driver_binding_revision);
        let fresh=session.profile_permit(now).unwrap(); assert!(!old.send_permit().same_epoch(&fresh.send_permit()));
        // A shorter observed lease invalidates older queued permits before UI refresh.
        let prior_revision=st.driver_binding_revision;
        publish_optical_binding(&mut st,Some(Some(ip)),Some(Some(profile_proof(BINDING_EPOCH_B,1000,now,now))),true,now,&revoker);
        assert_ne!(st.driver_binding_revision,prior_revision); assert!(!fresh.valid_now());
        session.observe_fenced(optical_route(&st,None,now,true),Some((pair.clone(),now+Duration::from_secs(3))),now,st.driver_binding_revision);
        let fresh=session.profile_permit(now).unwrap();
        // Actual response without proof clears authority, preserving general status.
        publish_optical_binding(&mut st,Some(Some(ip)),Some(None),true,now,&revoker);
        assert!(!fresh.valid_now() && optical_route(&st,None,now,true).is_none());
        assert_eq!(current_driver_binding(&st,now),Some(ip));
        publish_optical_binding(&mut st,Some(Some(ip)),Some(Some(profile_proof(BINDING_EPOCH_B,500,now,now))),true,now,&revoker);
        session.observe_fenced(optical_route(&st,None,now,true),Some((pair.clone(),now+Duration::from_secs(3))),now,st.driver_binding_revision);
        let short=session.profile_permit(now).unwrap(); let expiry=now+Duration::from_millis(500);
        assert!(!short.send_permit().valid_at(expiry));
        let previous=st.driver_binding_revision;
        // A same-epoch response after prior authority expiry still requires a new permit.
        publish_optical_binding(&mut st,Some(Some(ip)),Some(Some(profile_proof(BINDING_EPOCH_B,2000,expiry,expiry))),true,expiry,&revoker);
        assert_ne!(st.driver_binding_revision,previous);
        session.observe_fenced(optical_route(&st,None,expiry,true),Some((pair,expiry+Duration::from_secs(3))),expiry,st.driver_binding_revision);
        let renewed=session.profile_permit(expiry).unwrap(); assert!(!short.send_permit().same_epoch(&renewed.send_permit()));
        publish_optical_binding(&mut st,Some(None),Some(None),true,expiry,&revoker);
        assert!(!renewed.valid_at(expiry) && optical_route(&st,None,expiry,true).is_none());
        publish_optical_binding(&mut st,None,None,false,expiry,&revoker);
        assert!(st.driver_profile_binding.is_none());
    }

    #[test]
    fn profile_private_root_only_created_explicitly() {
        let base=std::env::temp_dir().join(format!("vrfusion-profile-root-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&base).unwrap();
        assert!(private_profile_root(&base,false).is_err()); assert!(!base.join("VRFusion").exists());
        assert!(private_profile_root(Path::new("relative"),true).is_err());
        let root=private_profile_root(&base,true).unwrap(); assert_eq!(private_profile_root(&base,false).unwrap(),root);
        assert!(private_profile_root(&base.join(".."),true).is_err());
        std::fs::remove_dir(&root).unwrap(); std::fs::remove_dir(base.join("VRFusion")).unwrap(); std::fs::remove_dir(base).unwrap();
    }

    #[test]
    fn optics_debounce_keeps_latest_and_never_switches_target() {
        let now = Instant::now();
        let mut p = OpticsPending::default();
        let mut guard=profile_session::ProfileSession::default();
        guard.observe(Some(("synthetic",now+Duration::from_secs(2))),None,now);
        let permit=guard.manual_permit(now).unwrap();
        p.set(0,"192.0.2.1","SCALE 1.0".into(),now,permit.clone());
        p.set(0,"192.0.2.1","SCALE 1.2".into(),now+Duration::from_millis(20),permit.clone());
        assert!(p.take(0,"192.0.2.1",now+OPTICS_DEBOUNCE,false).is_none());
        assert_eq!(p.take(0,"192.0.2.1",now+OPTICS_DEBOUNCE+Duration::from_millis(20),false).map(|p|p.0).as_deref(),Some("SCALE 1.2"));
        p.set(1,"192.0.2.1","OFFSET_Y 12".into(),now,permit.clone());
        assert!(p.take(1,"192.0.2.2",now,true).is_none());
        assert!(p.take(1,"192.0.2.1",now,true).is_none());
        p.set(2,"192.0.2.1","DIVIDER 4".into(),now,permit);
        guard.revoke();
        assert!(p.take(2,"192.0.2.1",now,true).is_none());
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

    fn historical_fixture_report()->vrchat_audit::Report{
        let text=concat!(
            "2026.12.25 15:00:00 [IK Debug Log] Calibrating trackers...\n",
            "2026.12.25 15:00:00 [IK Debug Log] Applying calibration to avatar...\n",
            "2026.12.25 15:00:00 [IK Debug Log] [Steam] Avatar calibration for tracker: vrfusion_tracker_waist as 13 (primary)\n",
            "2026.12.25 15:00:00 [IK Debug Log] [Steam] Avatar calibration for tracker: vrfusion_tracker_chest as 13 (primary)\n",
            "Unrelated PRIVATE_LOG_FIXTURE content"
        );
        vrchat_audit::audit_bytes(text.as_bytes()).unwrap()
    }

    #[test]
    fn actual_historical_card_requires_analyze_click_and_never_renders_path(){
        use std::{cell::{Cell,RefCell},sync::atomic::AtomicBool};
        let ctx=egui::Context::default();
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.preview=false;app.tab=Tab::Kinect;
        let path=r"C:\PRIVATE_PATH_FIXTURE\output_log.txt";
        let (tx,rx)=mpsc::channel();
        let rx=RefCell::new(Some(rx));
        let calls=Cell::new(0);
        let token=RefCell::new(None::<Arc<AtomicBool>>);
        let mut frame=|events:Vec<egui::Event>|{
            let mut rect=(egui::Rect::NOTHING,egui::Rect::NOTHING);
            let allowed=app.historical_audit_allowed(false,false);
            let output=ctx.run(egui::RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(920.0,720.0))),
                events,..Default::default()
            },|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    rect=VRFusionApp::historical_vrchat_card(ui,true,&mut app.historical_audit,allowed,|selected,cancel|{
                        assert_eq!(selected,path);calls.set(calls.get()+1);
                        *token.borrow_mut()=Some(cancel);
                        Ok(rx.borrow_mut().take().expect("only explicit single start"))
                    });
                });
            });
            assert!(output.platform_output.copied_text.is_empty());
            for shape in &output.shapes{
                if let egui::Shape::Text(text)=&shape.shape{
                    assert!(!text.galley.text().contains("PRIVATE_PATH_FIXTURE"));
                }
            }
            rect
        };
        let input_pos=frame(Vec::new()).0.center();
        let click=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        frame(vec![egui::Event::PointerMoved(input_pos),click(input_pos,true)]);
        frame(vec![click(input_pos,false)]);
        let analyze_pos=frame(vec![egui::Event::Paste(path.into())]).1.center();
        assert_eq!(calls.get(),0); // actual paste into masked editor is inert
        frame(vec![egui::Event::Copy]); // masked input does not copy the path
        assert_eq!(calls.get(),0);
        frame(vec![egui::Event::PointerMoved(analyze_pos),click(analyze_pos,true)]);assert_eq!(calls.get(),0);
        frame(vec![click(analyze_pos,false)]);assert_eq!(calls.get(),1);
        assert!(egui::text_edit::TextEditState::load(&ctx,HistoricalAudit::editor_id()).is_none());
        frame(Vec::new());assert_eq!(calls.get(),1);
        drop(frame);
        assert!(app.historical_audit.draft.is_empty()&&app.historical_audit.busy());
        assert!(!app.historical_audit.purge_editor); // targeted reset processed in actual card
        assert!(!token.borrow().as_ref().unwrap().load(Ordering::Acquire));
        tx.send(Ok(historical_fixture_report())).unwrap();
        app.reconcile_historical_audit(&ctx,false,false);
        assert!(!app.historical_audit.busy());
        let report=app.historical_audit.result.unwrap().unwrap();
        assert_eq!(report.evidence,vrchat_audit::Evidence::ObservedMismatch);
        assert!(report.roles[0].duplicate_primary&&report.roles[1].duplicate_primary);
        for en in [false,true]{
            let out=ctx.run(egui::RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(920.0,720.0))),
                ..Default::default()
            },|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    VRFusionApp::historical_vrchat_card(ui,en,&mut app.historical_audit,true,|_,_|panic!("render is not consent"));
                });
            });
            assert!(out.platform_output.copied_text.is_empty());
            let labels:Vec<_>=out.shapes.iter().filter_map(|entry|match &entry.shape{
                egui::Shape::Text(text)=>Some(text.galley.text()),_=>None,
            }).collect();
            for label in &labels{
                assert!(!label.contains("PRIVATE_PATH_FIXTURE")&&!label.contains("PRIVATE_LOG_FIXTURE")&&!label.contains("2026.12.25"));
            }
            assert!(labels.iter().any(|label|label.contains(Text::HistoricalVrchatMismatch.get(en))));
            assert!(labels.iter().any(|label|label.contains(Text::HistoricalVrchatDuplicate.get(en))));
            assert!(labels.iter().any(|label|label.contains(Text::HistoricalVrchatMapping.get(en))));
        }
        let state=lock_unpoisoned(&app.state);
        let defaults=AppState::default();
        assert_eq!(state.pad_map,defaults.pad_map);
        assert_eq!(state.stick_axis_map,defaults.stick_axis_map);
        assert_eq!(state.adb_target,defaults.adb_target);
        assert!(!app.ui_cfg_dirty&&!app.stream_cfg_dirty&&app.config_writer.is_none());
        drop(state);
        // A newly edited selection clears the previous result, no automatic read.
        app.historical_audit.draft=r"C:\different.txt".into();
        app.historical_audit.draft_changed();assert!(app.historical_audit.result.is_none());
        app.preview=true;app.reconcile_historical_audit(&ctx,false,false);
        assert!(app.historical_audit.draft.is_empty()&&!app.historical_audit.busy());
        app.historical_audit.draft=path.into(); // even a programmatic stale draft cannot start disabled UI
        let out=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                ui.add_enabled_ui(false,|ui|{
                    VRFusionApp::historical_vrchat_card(ui,true,&mut app.historical_audit,true,|_,_|panic!("disabled card"));
                });
            });
        });
        assert!(out.platform_output.copied_text.is_empty());
        assert!(app.historical_audit.draft.is_empty()&&!app.historical_audit.busy());
    }

    #[test]
    fn actual_historical_editor_rejects_truncated_or_control_paste_even_after_same_frame_delete(){
        for (text,delete) in [
            (format!("C:\\{}", "x".repeat(HISTORICAL_PATH_CHARS+8)),false),
            (format!("C:\\{}", "x".repeat(HISTORICAL_PATH_CHARS+8)),true),
            (String::from("C:\\fixture.txt\r\n"),true),
            (String::from("C:\\fixture.txt\n"),true),
            (String::from("C:\\fixture.txt\r"),true),
            (String::from("C:\\fixture.txt\0"),true),
            (String::from("C:\\fixture.txt\t"),true),
        ]{
            let ctx=egui::Context::default();let mut audit=HistoricalAudit::default();
            let mut frame=|events:Vec<egui::Event>|{
                let mut rect=(egui::Rect::NOTHING,egui::Rect::NOTHING);
                let out=ctx.run(egui::RawInput{
                    screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(920.0,720.0))),
                    events,..Default::default()
                },|ctx|{
                    egui::CentralPanel::default().show(ctx,|ui|{
                        rect=VRFusionApp::historical_vrchat_card(ui,true,&mut audit,true,|_,_|panic!("invalid draft must not spawn"));
                    });
                });
                assert!(out.platform_output.copied_text.is_empty());
                rect
            };
            let pos=frame(Vec::new()).0.center();
            let click=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            frame(vec![egui::Event::PointerMoved(pos),click(pos,true)]);
            frame(vec![click(pos,false)]);
            let mut events=vec![egui::Event::Paste(text)];
            if delete{
                events.push(egui::Event::Key{key:egui::Key::Backspace,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::NONE});
            }
            let analyze_pos=frame(events).1.center();
            assert!(egui::text_edit::TextEditState::load(&ctx,HistoricalAudit::editor_id()).is_none());
            frame(vec![egui::Event::PointerMoved(analyze_pos),click(analyze_pos,true)]);
            frame(vec![click(analyze_pos,false)]);
            drop(frame);
            assert!(audit.draft.is_empty()&&!audit.busy());
            assert_eq!(audit.result,Some(Err(vrchat_audit_io::Error::InvalidPath)));
        }
        // Exactly the inclusive character limit is not a truncated path.
        // No actual file is inspected; this only exercises the bounded editor.
        let mut text=String::new();
        let mut buffer=HistoricalPathBuffer{text:&mut text,invalid:false};
        assert_eq!(egui::TextBuffer::insert_text(&mut buffer,&"x".repeat(HISTORICAL_PATH_CHARS),0),HISTORICAL_PATH_CHARS);
        assert!(!buffer.invalid);
    }

    #[test]
    fn historical_worker_cancel_keeps_tombstone_and_never_adopts_stale_result(){
        let mut audit=HistoricalAudit::default();
        let report=historical_fixture_report();
        audit.draft="fixture".into();
        assert!(!audit.begin_with(false,|_,_|panic!("disabled")));
        audit.draft="x".repeat(HISTORICAL_PATH_CHARS+1);
        assert!(!audit.begin_with(true,|_,_|panic!("oversized draft")));
        audit.draft="first".into();
        let (tx,rx)=mpsc::channel();let mut token=None;
        assert!(audit.begin_with(true,|path,cancel|{
            assert_eq!(path,"first");token=Some(cancel);Ok(rx)
        }));
        let token=token.unwrap();let first_ticket=audit.active_ticket.unwrap();
        audit.clear(true);assert!(token.load(Ordering::Acquire));assert!(audit.busy());
        audit.draft="second".into();
        assert!(!audit.begin_with(true,|_,_|panic!("cancelled in-flight worker still owns slot")));
        audit.reconcile(true);assert!(audit.busy()&&audit.result.is_none());
        tx.send(Ok(report)).unwrap();audit.reconcile(true);
        assert!(!audit.busy()&&audit.result.is_none());
        let(tx,rx)=mpsc::channel();
        assert!(audit.begin_with(true,|path,_|{assert_eq!(path,"second");Ok(rx)}));
        assert!(audit.active_ticket.unwrap()>first_ticket);
        tx.send(Ok(report)).unwrap();audit.reconcile(true);assert_eq!(audit.result,Some(Ok(report)));
        audit.draft="third".into();audit.draft_changed();assert!(audit.result.is_none());
        let(tx,rx)=mpsc::channel();
        assert!(audit.begin_with(true,|_,_|Ok(rx)));audit.clear(true);drop(tx);
        audit.reconcile(true);assert!(!audit.busy()&&audit.result.is_none());
        audit.draft="fourth".into();
        let(tx,rx)=mpsc::channel();
        assert!(audit.begin_with(true,|_,_|Ok(rx)));drop(tx);
        audit.reconcile(true);assert_eq!(audit.result,Some(Err(vrchat_audit_io::Error::Unavailable)));
    }

    #[test]
    fn actual_historical_app_gates_tab_preview_close_update_and_drop(){
        let ctx=egui::Context::default();let report=historical_fixture_report();
        for condition in 0..4{
            let mut app=offline_test_app(Path::new("synthetic-no-writes"));
            app.preview=false;app.tab=Tab::Kinect;
            assert!(app.historical_audit_allowed(false,false)); // no current driver or SteamVR required
            let (tx,rx)=mpsc::channel();let mut token=None;
            app.historical_audit.draft="synthetic".into();
            let allowed=app.historical_audit_allowed(false,false);
            assert!(app.historical_audit.begin_with(allowed,|_,cancel|{token=Some(cancel);Ok(rx)}));
            let token=token.unwrap();
            tx.send(Ok(report)).unwrap(); // ready result must lose to same-frame cancellation
            match condition{
                0=>{let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);app.reconcile_historical_audit(&ctx,false,false);}
                1=>{app.preview=true;app.reconcile_historical_audit(&ctx,false,false);}
                2=>app.reconcile_historical_audit(&ctx,true,false),
                _=>app.reconcile_historical_audit(&ctx,false,true),
            }
            assert!(token.load(Ordering::Acquire));assert!(!app.historical_audit.busy());
            assert!(app.historical_audit.result.is_none()&&app.historical_audit.draft.is_empty());
            app.preview=true;
        }
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.preview=false;app.tab=Tab::Kinect;
        app.historical_audit.draft="synthetic".into();
        let (tx,rx)=mpsc::channel();let mut token=None;
        assert!(app.historical_audit.begin_with(true,|_,cancel|{token=Some(cancel);Ok(rx)}));
        let token=token.unwrap();app.preview=true;drop(app);
        assert!(token.load(Ordering::Acquire));assert!(tx.send(Ok(report)).is_err());
    }

    #[test]
    fn companion_draft_retires_on_actual_app_focus_tab_update_or_session_loss(){
        let t=Instant::now();let code="0123456789abcdef0123456789abcdef";
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));app.preview=false;app.tab=Tab::Controller;
        app.companion_draft.serial="secondary".into();
        for gate in 0..5{
            app.tab=Tab::Controller;app.preview=false;app.owned_stages=None;
            app.companion_draft.prepare(Some("primary"),2,t,Some(code.into()));
            app.reconcile_companion_draft(true,false,false);assert_eq!(app.companion_draft.ready(Some("primary"),2,t),Some(code));
            match gate{
                0=>app.reconcile_companion_draft(false,false,false),
                1=>{let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);app.tab=Tab::Controller;},
                2=>app.reconcile_companion_draft(true,false,true),
                3=>app.reconcile_companion_draft(true,true,false),
                _=>{app.owned_stages=Some(stage_telemetry::Session::default());app.reconcile_companion_draft(true,false,false);app.owned_stages=None;},
            }
            app.reconcile_companion_draft(true,false,false);assert!(app.companion_draft.take(Some("primary"),2,t).is_none());
        }
        app.preview=true;
    }

    fn offline_test_app(dummy_root: &Path) -> VRFusionApp {
        VRFusionApp {
            state: Arc::new(Mutex::new(AppState::default())),
            tab: Tab::Dashboard,
            root_dir: dummy_root.display().to_string(),
            binding_vr_action: None,
            binding_prev_mask: 0,
            binding_vr_axis: None,
            binding_route:None, binding_axis_neutral:false,
            pad_route_probe:pad_route::Probe::default(),
            pad_map_work:None, pad_map_feedback:None,
            stick_wizard:stick_calibration::CaptureWizard::default(),stick_clock_origin:Instant::now(),
            last_win_sig: String::new(),
            last_win_save: Instant::now() - Duration::from_secs(2),
            preview: true,
            close_after: None,
            adb_target: "192.0.2.10:5555".into(),
            adb_setup:Default::default(),
            explicit_phone_settings_target:None,
            adb_auto: None,
            adb_inventory: Default::default(),
            lan_scan: None,
            lan_phones: Vec::new(),
            lan_results_until: None,
            lan_route_prep: lan_route_prep::Probe::default(),
            lan_scanned: false,
            lan_error: None,
            lan_verify_until: None,
            lan_idle_key: None,
            lan_next_probe_at: None,
            video_details_open: false,
            h2_preview: Default::default(),
            companion_draft:Default::default(),
            contrast_percent:20,
            audio_preferences: audio_ui::Preferences::default(),
            mic_runtime_key: None,
            audio_endpoints: Vec::new(),
            audio_scan: None,
            audio_scanned: false,
            audio_scan_error: None,
            pending_audio: None,
            session_audio: None,
            audio_clock_next:None,
            audio_clock_run:None,
            starting: None,
            owned_stages:None,
            exclusive_handoff:exclusive_retirement::Handoff::default(),
            owned_decoder:None,
            diagnostic_history:diagnostic_snapshot::PcHistory::default(),
            android_local_report:Default::default(),
            adaptive_advice:adaptive_advice::Card::default(),
            vram_history:vram_history::History::default(),
            present_cadence:present_cadence::Probe::default(),
            render_timing_evidence:render_timing_evidence::Probe::default(),
            phone_control_trip:phone_control_trip::Panel::default(),
            stopping: None,
            session_outcome: None,
            retry_stop_after_start: false,
            manual_wifi_start: false,
            vrchat_probe: None,
            historical_audit:HistoricalAudit::default(),
            phone_hdr_probe: phone_hdr::Probe::default(),
            local_port_probe: port_preflight::Probe::default(),
            firewall_probe: firewall_ui::Probe::default(),
            usb_topology_probe: usb_topology_ui::Probe::default(),
            dovi_helper_probe: phone_hdr::DoviHelperProbe::default(),
            update_probe: update_check::UpdateProbe::disabled(),
            fbt_draft: None,
            frozen_preview: fbt_preview::Preview::default(),
            kinect_select: kinect_select::Probe::default(),
            elbow_preview: elbow_preview_ui::Panel::default(),
            kinect_diag: KinectDiagProbe::default(),
            fbt_desktop: fbt_desktop::Probe::default(),
            fbt_last_profile: None,
            fbt_xyz_draft: None,
            fbt_xyz_last: None,
            fbt_avatar_code: "VRFAV1:0,550,0,800,-100,30,100,30,-100,350,100,350,-300,820,300,820".into(),
            exe_path_label: String::new(),
            hdr10plus_helper_present: false,
            audio_helper_present: false,
            last_helper_check: Instant::now(),
            optics_pending: OpticsPending::default(),
            profile_session: Default::default(), profile_binding_revision: 0, rotation_route: Default::default(), profile_slug: "default".into(), legacy_optics: state_optics(&AppState::default()),
            profile_work: None, profile_feedback: None, import_panel: None, profile_recipe: Default::default(),
            appkey_advisory: Default::default(),
            mount_alignment: Default::default(),
            seated_preview: Default::default(),
            grip_preview: Default::default(),
            floor_fit_manual: Default::default(),
            floor_gravity_manual: Default::default(),
            sole_fit_manual: Default::default(),
            twist_fit_manual: Default::default(),
            lens_fit_manual: Default::default(),
            neck_fit_manual: Default::default(),
            config_writer: None,
            config_retry: Default::default(),
            stream_presets: Default::default(),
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

    fn audio_clock_scope_fixture()->(AppState,AudioClockScope,audio_ui::Draft,Vec<audio_ui::Endpoint>){
        let ip=Ipv4Addr::new(192,168,4,5);
        let mut raw=AppState::default();raw.adb_target="fixtureUsb123".into();
        let status=AdbStatus::Connected{endpoint:raw.adb_target.clone(),ip:None,control_ip:Some(IpAddr::V4(ip)),battery:None,charging:false};
        let draft=audio_ui::Draft{playback:true,playback_endpoint:Some("fixture endpoint".into()),mic:false,mic_render_endpoint:None};
        let endpoints=vec![audio_ui::Endpoint{id:"fixture endpoint".into(),name:"Fixture output".into()}];
        let mut frame=raw.clone();let status=apply_adb_snapshot(&mut frame,status,false);
        let scope=exact_audio_clock_scope(&frame,&status,&draft,&endpoints,true,true).expect("exact USB and WLAN route");
        (raw,scope,draft,endpoints)
    }

    #[test]
    fn audio_clock_consent_exact_transport_and_async_start_revalidation(){
        let (raw,scope,draft,endpoints)=audio_clock_scope_fixture();
        let now=Instant::now();
        let consent=AudioClockConsent{scope:scope.clone(),idle_revision:raw.driver_binding_revision,issued:now,deadline:now+Duration::from_secs(30)};
        let audio=audio_ui::Selection{playback_endpoint:Some(scope.endpoint.clone()),mic:false,mic_render_endpoint:None};
        assert!(consent.matches_start(&scope,&raw,now,&scope.destination.0,&scope.destination.1,&audio));
        assert!(!consent.matches_start(&scope,&raw,consent.deadline,&scope.destination.0,&scope.destination.1,&audio));
        let mut changed=raw.clone();changed.driver_binding_revision+=2; // observed bound/unbound ABA
        assert!(!consent.matches_start(&scope,&changed,now,&scope.destination.0,&scope.destination.1,&audio));
        changed=raw.clone();changed.adb_target="other".into();
        assert!(!consent.matches_start(&scope,&changed,now,&scope.destination.0,&scope.destination.1,&audio));
        let mut other=scope.clone();other.endpoint="other output".into();
        assert!(!consent.matches_start(&other,&raw,now,&scope.destination.0,&scope.destination.1,&audio));
        let mut mic=audio.clone();mic.mic=true;
        assert!(!consent.matches_start(&scope,&raw,now,&scope.destination.0,&scope.destination.1,&mic));
        assert!(!consent.matches_start(&scope,&raw,now,&None,&scope.destination.1,&audio));
        let status=AdbStatus::Connected{endpoint:raw.adb_target.clone(),ip:None,control_ip:Some(IpAddr::V4(scope.ip)),battery:None,charging:false};
        let mut frame=raw.clone();let status=apply_adb_snapshot(&mut frame,status,false);
        for (helper,scan) in [(false,true),(true,false)]{
            assert!(exact_audio_clock_scope(&frame,&status,&draft,&endpoints,helper,scan).is_none());
        }
        let mut mic_draft=draft.clone();mic_draft.mic=true; // also reject a requested but withheld microphone
        assert!(exact_audio_clock_scope(&frame,&status,&mic_draft,&endpoints,true,true).is_none());
        assert!(exact_audio_clock_scope(&frame,&AdbStatus::Waiting,&draft,&endpoints,true,true).is_none());
        for target in ["","192.168.4.5","192.168.4.5:5555"]{
            let mut raw=AppState::default();raw.adb_target=target.into();
            let status=AdbStatus::Connected{endpoint:"192.168.4.5:5555".into(),ip:Some(IpAddr::V4(scope.ip)),control_ip:None,battery:None,charging:false};
            let mut frame=raw.clone();let status=apply_adb_snapshot(&mut frame,status,false);
            assert_eq!(exact_audio_clock_scope(&frame,&status,&draft,&endpoints,true,true).is_some(),target.ends_with(":5555"));
            frame.lan_selection=true;
            assert!(exact_audio_clock_scope(&frame,&status,&draft,&endpoints,true,true).is_none());
        }
    }

    #[test]
    fn audio_clock_route_first_binding_uses_actual_revision_and_never_rearms(){
        let (mut raw,scope,_,_)=audio_clock_scope_fixture();
        let now=Instant::now();
        let make_run=||AudioClockRun{scope:scope.clone(),idle_revision:0,binding:None,last_now:now,retired:false};
        let make_proof=|epoch:&str,at|parse_profile_binding(
            &format!("IMU_SESSION:BOUND=1;IP={};LEFT_MS=2000;EPOCH={epoch};REQ={BINDING_REQ}",scope.ip),
            BINDING_REQ,at,at).unwrap().1.unwrap();
        let session:profile_session::ProfileSession<OpticalRoute>=Default::default();
        let revoker=session.binding_revoker();
        let mut run=make_run();
        assert_eq!(run.observe(&scope,&raw,now),AudioClockRoute::Waiting);
        let at=now+Duration::from_millis(10);
        publish_optical_binding(&mut raw,Some(Some(scope.ip)),Some(Some(make_proof(BINDING_EPOCH_A,at))),true,at,&revoker);
        assert_eq!(raw.driver_binding_revision,1);
        assert!(raw.driver_profile_binding.as_ref().unwrap().imu_deadline_at(at).is_none());
        assert_eq!(run.observe(&scope,&raw,at),AudioClockRoute::Current); // not dependent on IMU samples
        let current=raw.clone();
        let expiry=at+Duration::from_secs(2);
        assert_eq!(run.observe(&scope,&raw,expiry),AudioClockRoute::Retire);
        assert_eq!(run.observe(&scope,&current,at),AudioClockRoute::Retire); // clock/route recovery cannot revive
        let mut replacement=make_run();assert_eq!(replacement.observe(&scope,&raw,at),AudioClockRoute::Current);
        publish_optical_binding(&mut raw,Some(Some(scope.ip)),Some(Some(make_proof(BINDING_EPOCH_B,at))),true,at,&revoker);
        assert_eq!(replacement.observe(&scope,&raw,at),AudioClockRoute::Retire);
        let mut unseen=make_run();assert_eq!(unseen.observe(&scope,&raw,at),AudioClockRoute::Retire);
        // Actual legacy-only positive publication is a separate revision,
        // not an eligible modern route. A later upgrade cannot rearm it.
        let (mut legacy,_,_,_)=audio_clock_scope_fixture();
        let session:profile_session::ProfileSession<OpticalRoute>=Default::default();
        let revoker=session.binding_revoker();let mut run=make_run();
        publish_optical_binding(&mut legacy,Some(Some(scope.ip)),Some(None),true,at,&revoker);
        assert_eq!(legacy.driver_binding_revision,1);
        assert_eq!(run.observe(&scope,&legacy,at),AudioClockRoute::Retire);
        publish_optical_binding(&mut legacy,Some(Some(scope.ip)),Some(Some(make_proof(BINDING_EPOCH_A,at))),true,at,&revoker);
        assert_eq!(legacy.driver_binding_revision,2);
        assert_eq!(run.observe(&scope,&legacy,at),AudioClockRoute::Retire);
    }

    #[test]
    fn actual_audio_clock_widget_is_one_shot_local_and_never_persists_draft(){
        let root=std::env::temp_dir().join(format!("vrfusion-audio-clock-ui-{}",std::process::id()));
        assert!(!root.exists());
        let (raw,scope,_,_)=audio_clock_scope_fixture();let now=Instant::now();
        let candidate=||AudioClockConsent{scope:scope.clone(),idle_revision:raw.driver_binding_revision,issued:now,deadline:now+Duration::from_secs(30)};
        for en in [false,true]{
            let ctx=egui::Context::default();ctx.set_style(VRFusionApp::control_style());
            let mut app=offline_test_app(&root);app.preview=false;
            let prefs=app.audio_preferences.clone();
            assert!(app.audio_clock_next.is_none());
            let draw=|app:&mut VRFusionApp,events,mut consent:Option<AudioClockConsent>|ctx.run(egui::RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1000.,700.))),events,..Default::default()
            },|ctx|{egui::CentralPanel::default().show(ctx,|ui|app.audio_clock_opt_in_ui(ui,en,consent.take()));});
            let pos=|out:&egui::FullOutput|out.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==Text::AudioClockOptIn.get(en)=>Some(t.visual_bounding_rect().center()),
                _=>None,
            }).expect("actual opt-in checkbox visible");
            let press=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            let p=pos(&draw(&mut app,vec![],None));
            let _=draw(&mut app,vec![egui::Event::PointerMoved(p),press(p,true)],None);
            let _=draw(&mut app,vec![press(p,false)],None);
            assert!(app.audio_clock_next.is_none());
            let p=pos(&draw(&mut app,vec![],Some(candidate())));
            let _=draw(&mut app,vec![egui::Event::PointerMoved(p),press(p,true)],Some(candidate()));
            let out=draw(&mut app,vec![press(p,false)],Some(candidate()));
            assert!(app.audio_clock_next.is_some());
            assert_eq!(app.audio_preferences,prefs);
            assert!(out.platform_output.copied_text.is_empty());
            // Actual Start handoff consumes consent even when revalidation
            // fails. No live ADB worker/helper exists in this fixture.
            assert!(app.take_audio_clock_for_start(&scope.destination.0,&scope.destination.1,&audio_ui::Selection::default()).is_none());
            assert!(app.audio_clock_next.is_none());
            app.audio_clock_next=Some(candidate());app.retire_audio_clock();
            assert!(app.audio_clock_next.is_none());
            let counts=stage_telemetry::AudioClockCounts{packets:9,pairs:2,unusable:3,no_delta:4,exact:true};
            let out=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1000.,700.))),..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|VRFusionApp::audio_clock_counts_ui(ui,en,Some(counts)));
            });
            let visible=|s:&str|out.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()==s));
            assert!(visible(Text::AudioClockReport.get(en))&&visible(Text::AudioClockExactCounts.get(en)));
            assert!(visible("9")&&visible("2")&&visible("3")&&visible("4"));
            assert!(!visible(&scope.endpoint)&&!visible(&scope.target)&&out.platform_output.copied_text.is_empty());
            assert_eq!(app.audio_preferences,prefs);
            app.preview=true;
        }
        assert!(!root.exists());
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
        let intent=||PendingStartSave{requested_at:Instant::now(),serial:None,ip:None,audio:audio_ui::Selection::default(),manual_wifi_start:false,audio_clock:None,contrast_percent:0,center_qp:false,hdr_pip:false,exclusive_primary:None,view_menu_slot:None,view_menu_reading:false,companion:None,direct_lan:false};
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
    fn expired_start_profile_save_cannot_launch_when_disk_write_succeeds() {
        let root=std::env::temp_dir().join(format!("vrfusion-expired-start-save-test-{}",std::process::id()));
        assert!(!root.exists());std::fs::create_dir(&root).unwrap();
        let mut app=offline_test_app(&root);app.preview=false;
        app.config_writer=Some(ConfigWriter::new(app.root_dir.clone()).unwrap());
        let start=Instant::now();let intent=PendingStartSave{requested_at:start,serial:None,ip:None,audio:audio_ui::Selection::default(),manual_wifi_start:false,audio_clock:None,contrast_percent:0,center_qp:false,hdr_pip:false,exclusive_primary:None,view_menu_slot:None,view_menu_reading:false,companion:None,direct_lan:false};
        // QPC-backed Windows Instant resolution is coarser than one nanosecond.
        assert!(intent.current(start+START_PROFILE_SAVE_MAX_AGE-Duration::from_millis(1)));
        assert!(!intent.current(start+START_PROFILE_SAVE_MAX_AGE));assert!(!intent.current(start-Duration::from_millis(1)));
        app.queue_start_save("h264",25,60.0,intent);
        assert!(app.pending_start_save.is_some());
        // Observe a delayed successful completion without a real launcher or sleep.
        app.config_writer.as_mut().unwrap().finish();
        app.pending_start_save.as_mut().unwrap().1.requested_at=Instant::now()-START_PROFILE_SAVE_MAX_AGE;
        app.poll_config_results(false);
        assert!(root.join("vrfusion_stream_cfg.json").is_file());
        assert!(app.pending_start_save.is_none()&&app.starting.is_none()&&app.owned_stages.is_none());
        assert!(app.start_profile_unconfirmed&&!lock_unpoisoned(&app.state).stream_cfg_save_failed);
        app.preview=true;drop(app);std::fs::remove_file(root.join("vrfusion_stream_cfg.json")).unwrap();std::fs::remove_dir(root).unwrap();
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
    fn ui_owned_exit_respects_replacement_and_explicit_stop(){
        let mut app=offline_test_app(Path::new("."));
        let accepted=||Outcome{operation:Operation::Start,status:SessionStatus::Started,detail:String::new(),diagnostic:None};
        let old=stage_telemetry::Session::default();
        let new=stage_telemetry::Session::default();
        app.owned_stages=Some(new.clone());app.session_outcome=Some(accepted());
        old.finish(stage_telemetry::OwnedExit::Failed);
        app.poll_owned_exit();
        assert_eq!(app.session_outcome.as_ref().unwrap().status,SessionStatus::Started);
        new.finish(stage_telemetry::OwnedExit::Clean);
        app.poll_owned_exit();
        assert_eq!(app.session_outcome.as_ref().unwrap().status,SessionStatus::Ended);
        assert!(app.owned_stages.is_none()&&app.owned_decoder.is_none());
        assert!(app.session_outcome.as_ref().unwrap().diagnostic.is_none());
        // Explicit Stop discards the old UI owner; late exit cannot replace Stop.
        app.session_outcome=Some(Outcome{operation:Operation::Stop,status:SessionStatus::Stopped,detail:String::new(),diagnostic:None});
        app.owned_stages=None;
        old.finish(stage_telemetry::OwnedExit::Failed);app.poll_owned_exit();
        assert_eq!(app.session_outcome.as_ref().unwrap().status,SessionStatus::Stopped);
        let uncertain=stage_telemetry::Session::default();
        app.preview=false; // only the pure selection_locked predicate is evaluated
        {
            let mut st=lock_unpoisoned(&app.state);
            st.imu_alive=false;st.driver_binding=None;
        }
        let audio=audio_ui::Selection{playback_endpoint:Some("fixture".into()),mic:false,mic_render_endpoint:None};
        app.session_audio=Some(audio.clone());
        app.owned_stages=Some(uncertain.clone());app.session_outcome=Some(accepted());
        uncertain.finish(stage_telemetry::OwnedExit::Unobserved);app.poll_owned_exit();
        assert_eq!(app.session_outcome.as_ref().unwrap().status,SessionStatus::OwnerUnobserved);
        assert_eq!(app.session_outcome.as_ref().unwrap().diagnostic,Some(diagnostic::Code::Unknown));
        assert_eq!(app.session_audio,Some(audio));
        assert!(app.selection_locked(&lock_unpoisoned(&app.state),Instant::now()));
        app.session_outcome=Some(Outcome{operation:Operation::Stop,status:SessionStatus::Stopped,detail:String::new(),diagnostic:None});
        assert!(!app.selection_locked(&lock_unpoisoned(&app.state),Instant::now()));
    }
    #[test]
    fn actual_dashboard_troubleshooting_is_typed_local_and_owner_scoped(){
        use crate::diagnostic::Code;
        let root=std::env::temp_dir().join(format!("vrfusion-troubleshooting-test-{}",std::process::id()));
        assert!(!root.exists());
        for en in [false,true]{
            let ctx=egui::Context::default();ctx.set_style(VRFusionApp::control_style());
            let mut app=offline_test_app(&root);
            app.adb_target.clear();
            {
                let mut st=lock_unpoisoned(&app.state);
                st.lang_en=en;st.adb_target.clear();st.serial.clear();st.phone_ip.clear();
                st.driver_binding=None;st.driver_sample=None;st.imu_alive=false;st.lan_selection=false;
            }
            app.last_win_save=Instant::now();app.last_helper_check=Instant::now();
            let draw=|app:&mut VRFusionApp,events|ctx.run(egui::RawInput{
                screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1600.,1200.))),events,..Default::default()
            },|ctx|app.paint(ctx));
            let shown=|out:&egui::FullOutput,text:&str|out.shapes.iter().any(|s|match &s.shape{
                egui::Shape::Text(t)=>t.galley.text()==text,_=>false,
            });
            let failure=|code|Outcome{operation:Operation::Start,status:SessionStatus::Failed,
                detail:"private sentinel path and address".into(),diagnostic:Some(code)};
            app.session_outcome=Some(failure(Code::ResourceBusy));
            assert!(!shown(&draw(&mut app,vec![]),Text::TroubleshootingTitle.get(en))); // preview
            app.preview=false;
            let (start_tx,start_rx)=mpsc::channel();app.starting=Some(start_rx);
            let pending=draw(&mut app,vec![]);
            assert!(shown(&pending,Text::TroubleshootingPending.get(en)));
            assert!(!shown(&pending,Text::TroubleshootingBusyObserved.get(en)));
            start_tx.send(failure(Code::AckTimeout)).unwrap();
            let first=draw(&mut app,vec![]);
            assert!(shown(&first,Text::TroubleshootingAckObserved.get(en)));
            assert!(!shown(&first,Text::TroubleshootingPending.get(en)));
            for (code,observed,unknown,check) in [
                (Code::AckTimeout,Text::TroubleshootingAckObserved,Text::TroubleshootingAckUnknown,Text::TroubleshootingAckCheck),
                (Code::ResourceBusy,Text::TroubleshootingBusyObserved,Text::TroubleshootingBusyUnknown,Text::TroubleshootingBusyCheck),
                (Code::AdbSelectedUnavailable,Text::TroubleshootingAdbMissingObserved,Text::TroubleshootingAdbMissingUnknown,Text::TroubleshootingAdbMissingCheck),
                (Code::AdbSelectionAmbiguous,Text::TroubleshootingAdbAmbiguousObserved,Text::TroubleshootingAdbAmbiguousUnknown,Text::TroubleshootingAdbAmbiguousCheck),
                (Code::WindowsSleepBias,Text::TroubleshootingSleepBiasObserved,Text::TroubleshootingSleepBiasUnknown,Text::TroubleshootingSleepBiasCheck),
                (Code::WindowsPowerClockUnknown,Text::TroubleshootingPowerClockObserved,Text::TroubleshootingPowerClockUnknown,Text::TroubleshootingPowerClockCheck),
                (Code::DirectLanUnavailable,Text::TroubleshootingDirectLanObserved,Text::TroubleshootingDirectLanUnknown,Text::TroubleshootingDirectLanCheck),
                (Code::VideoPeerReadyRejected,Text::TroubleshootingPeerRejectedObserved,Text::TroubleshootingPeerRejectedUnknown,Text::TroubleshootingPeerRejectedCheck),
                (Code::VideoPeerReadyTimeout,Text::TroubleshootingPeerTimeoutObserved,Text::TroubleshootingPeerTimeoutUnknown,Text::TroubleshootingPeerTimeoutCheck),
            ]{
                app.session_outcome=Some(failure(code));
                let out=draw(&mut app,vec![]);
                for label in [Text::TroubleshootingLastFailure,observed,unknown,check]{
                    assert!(shown(&out,label.get(en)),"actual Dashboard missing {}",label.get(en));
                }
                assert!(!shown(&out,"private sentinel path and address"));
                assert!(out.platform_output.copied_text.is_empty());
            }
            app.session_outcome=Some(Outcome{status:SessionStatus::TimedOut,..failure(Code::AckTimeout)});
            assert!(!shown(&draw(&mut app,vec![]),Text::TroubleshootingTitle.get(en))); // generic UI timeout
            app.session_outcome=Some(failure(Code::Unknown));
            assert!(!shown(&draw(&mut app,vec![]),Text::TroubleshootingTitle.get(en)));
            let old=stage_telemetry::Session::default();let owner=stage_telemetry::Session::default();
            app.owned_stages=Some(owner.clone());
            app.session_outcome=Some(Outcome{operation:Operation::Start,status:SessionStatus::Started,detail:String::new(),diagnostic:None});
            old.finish_with_diagnostic(stage_telemetry::OwnedExit::Failed,Some(Code::ResourceBusy));
            assert!(!shown(&draw(&mut app,vec![]),Text::TroubleshootingTitle.get(en))); // replaced owner
            owner.finish_with_diagnostic(stage_telemetry::OwnedExit::Failed,Some(Code::AdbSelectedUnavailable));
            let failed=draw(&mut app,vec![]);
            assert!(shown(&failed,Text::TroubleshootingAdbMissingObserved.get(en)));
            assert!(!shown(&failed,Text::TroubleshootingBusyObserved.get(en)));
            assert_eq!(app.session_outcome.as_ref().unwrap().status,SessionStatus::EndedWithError);
            assert!(app.owned_stages.is_none());
            // Actual existing H4 copy action; only the same schema-1 fixed code
            // fields change. There is no raw launcher detail in this export.
            let pos=failed.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==Text::DiagnosticSnapshotCopy.get(en)=>Some(t.visual_bounding_rect().center()),
                _=>None,
            }).expect("diagnostic copy button must remain visible");
            let click=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
            assert!(draw(&mut app,vec![egui::Event::PointerMoved(pos),click(true)]).platform_output.copied_text.is_empty());
            let json=draw(&mut app,vec![click(false)]).platform_output.copied_text;
            assert_eq!(json,"{\"schema_version\":1,\"scope\":\"current_snapshot\",\"last_ui_outcome\":{\"operation\":\"start\",\"status\":\"owned_launcher_error\",\"diagnostic\":{\"id\":110,\"symbol\":\"ADB_SELECTED_UNAVAILABLE\"}},\"pc\":{\"delivery_path\":null,\"publication_rate_millifps\":null,\"owned_native_stages\":null,\"last_native_adapter_failure\":null},\"phone_decoder_activity\":null,\"depth_coverage\":null,\"phone_rotation_source_last_reported\":null,\"phone_binding_evidence\":\"unknown\",\"exclusive_primary_retirement\":\"not_requested\"}");
            let (stop_tx,stop_rx)=mpsc::channel();app.stopping=Some(stop_rx);
            let pending=draw(&mut app,vec![]);
            assert!(shown(&pending,Text::TroubleshootingPending.get(en)));
            assert!(!shown(&pending,Text::TroubleshootingAdbMissingObserved.get(en)));
            stop_tx.send(Outcome{operation:Operation::Stop,status:SessionStatus::Stopped,detail:String::new(),diagnostic:None}).unwrap();
            app.owned_stages=Some(old); // late old failure must not supersede explicit Stop
            let stopped=draw(&mut app,vec![]);
            assert!(!shown(&stopped,Text::TroubleshootingTitle.get(en)));
            assert_eq!(app.session_outcome.as_ref().unwrap().operation,Operation::Stop);
            app.preview=true;
        }
        assert!(!root.exists());
    }
    #[test]
    fn actual_app_diagnostic_copy_preview_vs_enabled_output(){
        let root=std::env::temp_dir().join(format!("vrfusion-copy-ui-test-{}",std::process::id()));
        assert!(!root.exists());
        let ctx=egui::Context::default();ctx.set_style(VRFusionApp::control_style());
        let mut app=offline_test_app(&root);
        // No selected endpoint, live binding, config writer, updater or audio worker:
        // the non-preview branch is an isolated app rendering fixture, not a live session.
        app.adb_target.clear();
        {
            let mut st=lock_unpoisoned(&app.state);
            st.lang_en=true;st.adb_target.clear();st.serial.clear();st.phone_ip.clear();
            st.driver_binding=None;st.driver_sample=None;st.imu_alive=false;st.lan_selection=false;
        }
        app.last_win_save=Instant::now();app.last_helper_check=Instant::now();
        let draw=|app:&mut VRFusionApp,events|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1024.,900.))),events,..Default::default()
        },|ctx|app.paint(ctx));
        let position=|out:&egui::FullOutput|out.shapes.iter().find_map(|s|match &s.shape{
            egui::Shape::Text(text) if text.galley.text()==Text::DiagnosticSnapshotCopy.get(true)=>Some(text.visual_bounding_rect().center()),
            _=>None,
        }).expect("actual app copy button must be visible");
        let preview=draw(&mut app,vec![]);assert!(preview.platform_output.copied_text.is_empty());
        let pos=position(&preview);
        let click=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        assert!(draw(&mut app,vec![egui::Event::PointerMoved(pos),click(pos,true)]).platform_output.copied_text.is_empty());
        assert!(draw(&mut app,vec![click(pos,false)]).platform_output.copied_text.is_empty());
        app.preview=false;
        let enabled=draw(&mut app,vec![]);assert!(enabled.platform_output.copied_text.is_empty());
        let pos=position(&enabled);
        // Real VRFusionApp -> egui platform output only. No eframe integration or OS clipboard.
        assert!(draw(&mut app,vec![egui::Event::PointerMoved(pos),click(pos,true)]).platform_output.copied_text.is_empty());
        let copied=draw(&mut app,vec![click(pos,false)]).platform_output.copied_text;
        assert_eq!(copied,"{\"schema_version\":1,\"scope\":\"current_snapshot\",\"last_ui_outcome\":null,\"pc\":{\"delivery_path\":null,\"publication_rate_millifps\":null,\"owned_native_stages\":null,\"last_native_adapter_failure\":null},\"phone_decoder_activity\":null,\"depth_coverage\":null,\"phone_rotation_source_last_reported\":null,\"phone_binding_evidence\":\"unknown\",\"exclusive_primary_retirement\":\"not_requested\"}");
        {
            let mut raw=lock_unpoisoned(&app.state);
            raw.driver_ok=true;raw.driver_binding_fault=true;
            raw.driver_binding=Some((Instant::now(),Some("192.0.2.7".parse().unwrap())));
        }
        let inconsistent=draw(&mut app,vec![]);let pos=position(&inconsistent);
        assert!(draw(&mut app,vec![egui::Event::PointerMoved(pos),click(pos,true)]).platform_output.copied_text.is_empty());
        let copied=draw(&mut app,vec![click(pos,false)]).platform_output.copied_text;
        assert!(copied.contains("\"phone_binding_evidence\":\"inconsistent\""));
        assert!(!copied.contains("192.0.2.7"));
        let owner=stage_telemetry::Session::default();app.exclusive_handoff.begin(owner.clone());
        owner.finish_with_retirement(stage_telemetry::OwnedExit::Clean,None,Some(exclusive_retirement::Evidence::Verified));
        let retired=draw(&mut app,vec![]);let pos=position(&retired);
        assert!(draw(&mut app,vec![egui::Event::PointerMoved(pos),click(pos,true)]).platform_output.copied_text.is_empty());
        let copied=draw(&mut app,vec![click(pos,false)]).platform_output.copied_text;
        assert!(copied.contains("\"exclusive_primary_retirement\":\"verified_retirement\""));
        assert!(!copied.contains("192.0.2.7"));
        assert!(!root.exists());
        app.preview=true;
    }
    #[test]
    fn actual_app_pc_history_copy_and_owner_loss_without_live_driver() {
        let root=std::env::temp_dir().join(format!("vrfusion-history-ui-test-{}",std::process::id()));
        assert!(!root.exists());
        let ctx=egui::Context::default();ctx.set_style(VRFusionApp::control_style());
        let mut app=offline_test_app(&root);
        assert!(!app.diagnostic_history.enabled());
        app.adb_target.clear();
        {
            let mut st=lock_unpoisoned(&app.state);
            st.lang_en=true;st.adb_target.clear();st.serial.clear();st.phone_ip.clear();
            st.driver_binding=None;st.driver_sample=None;st.imu_alive=false;st.lan_selection=false;
        }
        app.last_win_save=Instant::now();app.last_helper_check=Instant::now();
        let owner=stage_telemetry::Session::default();
        app.owned_stages=Some(owner.clone());
        app.session_outcome=Some(Outcome{operation:Operation::Start,status:SessionStatus::Started,detail:String::new(),diagnostic:None});
        assert_eq!(app.pc_history_scope(0),None); // preview cannot collect
        app.preview=false;
        assert_eq!(app.pc_history_scope(0),Some(0));
        app.retry_stop_after_start=true;assert_eq!(app.pc_history_scope(0),None);app.retry_stop_after_start=false;
        // Prepopulate only the history fixture; shared live driver remains None,
        // so the actual paint path cannot start Kinect probes or gain samples.
        let base=Instant::now()-Duration::from_secs(2);
        app.diagnostic_history.set_enabled(true,base);
        app.diagnostic_history.reconcile(base,Some(0));
        let receipt=base+Duration::from_secs(1);
        let sample=DriverSample::parse("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS=0;SECRET=private sentinel",receipt);
        app.diagnostic_history.observe(receipt,Some(0),Some(sample));
        let draw=|app:&mut VRFusionApp,events|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1600.,1200.))),events,..Default::default()
        },|ctx|app.paint(ctx));
        let position=|out:&egui::FullOutput|out.shapes.iter().find_map(|s|match &s.shape{
            egui::Shape::Text(text) if text.galley.text()==Text::DiagnosticHistoryCopy.get(true)=>Some(text.visual_bounding_rect().center()),
            _=>None,
        }).expect("actual app history copy button visible");
        let initial=draw(&mut app,vec![]);assert!(initial.platform_output.copied_text.is_empty());
        let pos=position(&initial);
        let click=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        assert!(draw(&mut app,vec![egui::Event::PointerMoved(pos),click(pos,true)]).platform_output.copied_text.is_empty());
        let copied=draw(&mut app,vec![click(pos,false)]).platform_output.copied_text;
        assert!(copied.starts_with("{\"schema_version\":1,\"scope\":\"pc_history\",\"max_window_ms\":60000,"));
        assert!(copied.contains("\"publication_rate_millifps\":119150"));
        assert_eq!(copied.matches("age_ms").count(),1);assert!(!copied.contains("private sentinel"));
        owner.finish(stage_telemetry::OwnedExit::Clean);
        let lost=draw(&mut app,vec![]);assert!(lost.platform_output.copied_text.is_empty());
        assert!(!app.diagnostic_history.has_samples());assert!(app.diagnostic_history.enabled());
        assert_eq!(app.pc_history_scope(0),None);
        // Confirmed error with separate opt-in preserves only earlier redacted
        // observations. The same real UI copy path works after owner retirement.
        let failed_owner=stage_telemetry::Session::default();
        app.owned_stages=Some(failed_owner.clone());
        app.session_outcome=Some(Outcome{operation:Operation::Start,status:SessionStatus::Started,detail:String::new(),diagnostic:None});
        let now=Instant::now();app.diagnostic_history.set_retain_on_failure(true,now);
        app.diagnostic_history.reconcile(now,Some(0));
        let received=Instant::now()+Duration::from_millis(2);
        let sample=DriverSample::parse("GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS=0;SECRET=private sentinel",received);
        app.diagnostic_history.observe(received,Some(0),Some(sample));
        std::thread::sleep(Duration::from_millis(4));
        failed_owner.finish_with_diagnostic(stage_telemetry::OwnedExit::Failed,Some(diagnostic::Code::DeviceRemoved));
        let frozen=draw(&mut app,vec![]);assert!(app.diagnostic_history.frozen());assert!(frozen.platform_output.copied_text.is_empty());
        let pos=position(&frozen);
        assert!(draw(&mut app,vec![egui::Event::PointerMoved(pos),click(pos,true)]).platform_output.copied_text.is_empty());
        let copied=draw(&mut app,vec![click(pos,false)]).platform_output.copied_text;
        assert!(copied.contains("pc_history_after_confirmed_failure")&&copied.contains("DEVICE_REMOVED"));
        assert!(!copied.contains("private sentinel"));
        app.preview=true;
        assert!(draw(&mut app,vec![]).platform_output.copied_text.is_empty());
        assert!(!app.diagnostic_history.enabled());assert!(!root.exists());
    }
    #[test]
    fn appkey_manual_advice_retires_on_real_tab_and_optics_revocation_entry_points() {
        let root=std::env::temp_dir().join(format!("vrfusion-appkey-advice-ui-{}",std::process::id()));
        assert!(!root.exists());
        let mut app=offline_test_app(&root);
        let now=Instant::now();
        let prepare=|app:&mut VRFusionApp| {
            app.appkey_advisory.enabled=true;
            app.appkey_advisory.rule_key="fixture.App".into();
            app.appkey_advisory.hud_enabled=true;
            app.appkey_advisory.hud_scale=125;
            app.appkey_advisory.add_rule(now);
            app.appkey_advisory.candidate="fixture.App".into();
            app.appkey_advisory.preview(now);
            assert!(matches!(app.appkey_advisory.result(now),Some(appkey_advice::Outcome::Proposed(_))));
        };
        app.tab=Tab::Optics;prepare(&mut app);
        assert!(app.appkey_scene_scope().is_none()&&app.vrchat_probe.is_none());
        let before=state_optics(&lock_unpoisoned(&app.state));
        let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);
        assert!(!app.appkey_advisory.enabled);assert_eq!(app.appkey_advisory.rule_count(),0);
        assert_eq!(app.appkey_advisory.result(now),None);assert!(state_optics(&lock_unpoisoned(&app.state))==before);
        app.tab=Tab::Optics;prepare(&mut app);app.revoke_optics();
        assert!(!app.appkey_advisory.enabled);assert_eq!(app.appkey_advisory.rule_count(),0);
        assert_eq!(app.appkey_advisory.result(now),None);assert!(!root.exists());
    }

    #[test]
    fn lan_route_prep_requires_current_focused_idle_selection(){
        let mut app=offline_test_app(Path::new("synthetic-route-prep-no-writes"));app.preview=false;
        let ip="192.168.4.5";
        app.adb_target=ip.into();
        {let mut st=lock_unpoisoned(&app.state);st.lan_selection=true;st.adb_target=ip.into();}
        let now=Instant::now();
        assert_eq!(app.lan_route_prep_scope(true,now),Some(ip.parse().unwrap()));
        assert!(app.lan_route_prep_scope(false,now).is_none());
        app.adb_target="192.168.4.6".into();assert!(app.lan_route_prep_scope(true,now).is_none());
        app.adb_target=ip.into();app.tab=Tab::Optics;assert!(app.lan_route_prep_scope(true,now).is_none());
        app.tab=Tab::Dashboard;lock_unpoisoned(&app.state).driver_binding_fault=true;
        assert!(app.lan_route_prep_scope(true,now).is_none());
    }
    #[test]
    fn lan_selection_rejects_stale_and_ambiguous_discovery_rows(){
        let root=Path::new("synthetic-lan-selection-no-writes");
        let mut app=offline_test_app(root);app.preview=false;
        assert!(!app.selection_locked(&lock_unpoisoned(&app.state),Instant::now()));
        let phone=lan_discovery::Phone{ip:"192.168.4.5".parse().unwrap(),name:"synthetic".into(),width:1080,height:2400,max_hz_milli:60000,tracking:false,caps:3,route_ambiguous:false};
        let old=app.adb_target.clone();
        app.lan_phones=vec![phone.clone()];app.lan_results_until=Some(Instant::now());
        app.select_discovered_phone(&phone);assert_eq!(app.adb_target,old);
        app.lan_results_until=Some(Instant::now()+Duration::from_secs(30));app.lan_phones[0].route_ambiguous=true;
        app.select_discovered_phone(&phone);assert_eq!(app.adb_target,old);
        let ambiguous=app.lan_phones[0].clone();app.select_discovered_phone(&ambiguous);assert_eq!(app.adb_target,old);
        assert!(!root.exists());
    }
    #[test]
    fn portable_recipe_loads_only_current_draft_and_drops_queued_commands(){
        let root=Path::new("synthetic-recipe-no-writes");let mut app=offline_test_app(root);app.preview=false;app.tab=Tab::Optics;
        let now=Instant::now();let pair=profile_store::Pair::new("00000000-0000-4000-8000-000000000033","pair").unwrap();
        let route=(None,"192.0.2.10".into(),"synthetic".into(),"synthetic".into());
        app.profile_session.observe(Some((route.clone(),now+Duration::from_secs(60))),Some((pair.clone(),now+Duration::from_secs(60))),now);
        let permit=app.profile_session.profile_permit(now).unwrap();let mut st=lock_unpoisoned(&app.state).clone();
        let before=state_optics(&st);let mut recipe=before;recipe.ipd_mm_x10=711;recipe.y=-99;recipe.flip=!before.flip;recipe.roll=!before.roll;
        assert!(app.profile_recipe.open(&permit,now));app.profile_recipe.text=profile_recipe::encode(recipe).unwrap();app.profile_recipe.prepare(&permit,before,now);
        let confirm=app.profile_recipe.confirm(&permit,before,now).unwrap();
        app.optics_pending.set(0,"192.0.2.10","SET_SCALE 1.01".into(),now,permit.send_permit());assert!(app.optics_pending.slots[0].is_some());
        assert!(app.accept_portable_recipe(&mut st,confirm));let after=state_optics(&st);
        assert_eq!(after.ipd_mm_x10,711);assert_eq!(after.y,-99);assert_eq!(after.flip,before.flip);assert_eq!(after.roll,before.roll);
        assert!(state_optics(&lock_unpoisoned(&app.state))==after&&app.optics_pending.slots.iter().all(Option::is_none));
        assert!(app.legacy_optics==before&&!app.ui_cfg_dirty&&!app.stream_cfg_dirty&&!root.exists());
        // The rounded draft representation is unchanged, but the omitted
        // PC-only field must not be re-quantized by an Android recipe.
        st.ipd_mm=71.123;lock_unpoisoned(&app.state).ipd_mm=st.ipd_mm;
        assert!(app.profile_recipe.open(&permit,now));app.profile_recipe.text="VRFUSION-DISPLAY-1:120,25,4,125".into();app.profile_recipe.prepare(&permit,after,now);
        let confirm=app.profile_recipe.confirm(&permit,after,now).unwrap();
        assert!(app.accept_portable_recipe(&mut st,confirm));
        let local=state_optics(&st);
        assert!(local==profile_store::Optics{scale_x100:120,y:25,divider:4,hud_x100:125,..after});
        assert_eq!(st.ipd_mm,71.123);assert_eq!(lock_unpoisoned(&app.state).ipd_mm,71.123);
        assert!(state_optics(&lock_unpoisoned(&app.state))==local&&app.legacy_optics==before&&!app.ui_cfg_dirty&&!app.stream_cfg_dirty&&!root.exists());
        let after=local;
        assert!(app.profile_recipe.open(&permit,now));app.profile_recipe.text=profile_recipe::encode(before).unwrap();app.profile_recipe.prepare(&permit,after,now);
        let stale=app.profile_recipe.confirm(&permit,after,now).unwrap();lock_unpoisoned(&app.state).offset_y+=1;
        assert!(!app.accept_portable_recipe(&mut st,stale)&&state_optics(&st)==after);
        assert!(app.profile_recipe.open(&permit,now));app.profile_recipe.text=profile_recipe::encode(before).unwrap();app.profile_recipe.prepare(&permit,after,now);
        let stale=app.profile_recipe.confirm(&permit,after,now).unwrap();app.profile_session.revoke();
        app.profile_session.observe(Some((route,now+Duration::from_secs(60))),Some((pair,now+Duration::from_secs(60))),now);
        set_state_optics(&mut lock_unpoisoned(&app.state),after);assert!(!app.accept_portable_recipe(&mut st,stale));
        let active=app.profile_session.profile_permit(now).unwrap();assert!(app.profile_recipe.open(&active,now));app.profile_recipe.text=profile_recipe::encode(before).unwrap();
        let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);assert!(!app.profile_recipe.is_open()&&app.profile_recipe.text.is_empty()&&app.profile_recipe.purge);
    }

    #[test]
    fn manual_appkey_review_loads_only_present_fields_and_undoes_without_writes(){
        let root=Path::new("synthetic-appkey-load-no-writes");let mut app=offline_test_app(root);app.preview=false;app.tab=Tab::Optics;
        let now=Instant::now();let pair=profile_store::Pair::new("00000000-0000-4000-8000-000000000033","pair").unwrap();
        let route=(None,"192.0.2.10".into(),"synthetic".into(),"synthetic".into());
        app.profile_session.observe(Some((route.clone(),now+Duration::from_secs(60))),Some((pair.clone(),now+Duration::from_secs(60))),now);
        let permit=app.profile_session.profile_permit(now).unwrap();let mut st=lock_unpoisoned(&app.state).clone();
        st.ipd_mm=63.127;st.lens_scale=1.037;st.hud_scale=1.123;
        *lock_unpoisoned(&app.state)=st.clone();
        let before=profile_recipe::Draft::capture(&st);
        app.appkey_advisory.enabled=true;
        app.appkey_advisory.rule_key="fixture.App".into();
        app.appkey_advisory.hud_enabled=true;app.appkey_advisory.hud_scale=125;
        app.appkey_advisory.add_rule(now);
        assert!(app.appkey_advisory.manual_proposal(now).is_none());
        let review=|app:&mut VRFusionApp,st:&AppState,permit:&profile_session::ProfilePermit|{
            let at=Instant::now();
            app.appkey_advisory.candidate="fixture.App".into();app.appkey_advisory.preview(at);
            assert!(app.appkey_advisory.begin_load_review(permit,profile_recipe::Draft::capture(st),st.driver_binding_revision,at));
        };
        review(&mut app,&st,&permit);
        app.optics_pending.set(0,"192.0.2.10","SET_SCALE 1.01".into(),now,permit.send_permit());
        assert!(app.accept_manual_appkey_draft(&mut st));
        assert_eq!(st.hud_scale,1.25);
        assert_eq!(st.ipd_mm.to_bits(),63.127_f32.to_bits());
        assert_eq!(st.lens_scale.to_bits(),1.037_f32.to_bits());
        assert!(profile_recipe::Draft::capture(&lock_unpoisoned(&app.state))==profile_recipe::Draft::capture(&st));
        assert!(app.optics_pending.slots.iter().all(Option::is_none));
        assert!(!app.accept_manual_appkey_draft(&mut st));
        assert!(app.undo_portable_recipe(&mut st));assert!(profile_recipe::Draft::capture(&st)==before);
        assert!(!app.undo_portable_recipe(&mut st));
        review(&mut app,&st,&permit);
        lock_unpoisoned(&app.state).lens_scale=1.038;
        assert!(!app.accept_manual_appkey_draft(&mut st));
        *lock_unpoisoned(&app.state)=st.clone();
        review(&mut app,&st,&permit);
        app.profile_session.revoke();
        app.profile_session.observe(Some((route,now+Duration::from_secs(60))),Some((pair,now+Duration::from_secs(60))),now);
        assert!(!app.accept_manual_appkey_draft(&mut st));
        let active=app.profile_session.profile_permit(now).unwrap();
        review(&mut app,&st,&active);
        app.appkey_advisory.invalidate();assert!(!app.accept_manual_appkey_draft(&mut st));
        assert!(profile_recipe::Draft::capture(&st)==before&&!app.ui_cfg_dirty&&!app.stream_cfg_dirty&&!root.exists());
    }

    #[test]
    fn recipe_undo_exact_local_draft_one_shot_and_rejects_stale_state(){
        let root=Path::new("synthetic-recipe-undo-no-writes");let mut app=offline_test_app(root);app.preview=false;app.tab=Tab::Optics;
        let now=Instant::now();let pair=profile_store::Pair::new("00000000-0000-4000-8000-000000000033","pair").unwrap();
        let route=(None,"192.0.2.10".into(),"synthetic".into(),"synthetic".into());
        app.profile_session.observe(Some((route.clone(),now+Duration::from_secs(120))),Some((pair.clone(),now+Duration::from_secs(120))),now);
        let permit=app.profile_session.profile_permit(now).unwrap();let mut st=lock_unpoisoned(&app.state).clone();
        st.ipd_mm=63.127;st.lens_scale=1.037;st.hud_scale=1.123;
        *lock_unpoisoned(&app.state)=st.clone();
        let raw=profile_recipe::Draft::capture(&st);
        let load=|app:&mut VRFusionApp,st:&mut AppState,permit:&profile_session::ProfilePermit|{
            let now=Instant::now();let before=state_optics(st);
            assert!(app.profile_recipe.open(permit,now));
            app.profile_recipe.text="VRFUSION-DISPLAY-1:120,25,4,125".into();
            app.profile_recipe.prepare(permit,before,now);
            let confirmed=app.profile_recipe.confirm(permit,before,now).unwrap();
            assert!(app.accept_portable_recipe(st,confirmed));
        };
        load(&mut app,&mut st,&permit);
        assert!(app.undo_portable_recipe(&mut st));
        assert!(profile_recipe::Draft::capture(&st)==raw&&profile_recipe::Draft::capture(&lock_unpoisoned(&app.state))==raw);
        assert!(!app.undo_portable_recipe(&mut st)&&!app.ui_cfg_dirty&&!app.stream_cfg_dirty&&!root.exists());
        load(&mut app,&mut st,&permit);
        let after=profile_recipe::Draft::capture(&st);
        // Same rounded value but different bits is an intervening edit.
        lock_unpoisoned(&app.state).ipd_mm+=0.001;
        assert!(!app.undo_portable_recipe(&mut st)&&profile_recipe::Draft::capture(&st)==after);
        *lock_unpoisoned(&app.state)=st.clone();
        raw.restore(&mut st);raw.restore(&mut lock_unpoisoned(&app.state));
        load(&mut app,&mut st,&permit);
        assert!(!app.profile_recipe.undo_available(Some(&permit),profile_recipe::Draft::capture(&st),st.driver_binding_revision,Instant::now()+Duration::from_secs(60)));
        assert!(!app.undo_portable_recipe(&mut st));
        raw.restore(&mut st);raw.restore(&mut lock_unpoisoned(&app.state));
        load(&mut app,&mut st,&permit);
        app.profile_session.revoke();
        app.profile_session.observe(Some((route,now+Duration::from_secs(120))),Some((pair,now+Duration::from_secs(120))),now);
        assert!(!app.undo_portable_recipe(&mut st));
        assert!(profile_recipe::Draft::capture(&st)==after);
        let permit=app.profile_session.profile_permit(now).unwrap();
        raw.restore(&mut st);raw.restore(&mut lock_unpoisoned(&app.state));
        load(&mut app,&mut st,&permit);
        let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);app.select_tab(Tab::Optics,&mut pad);
        assert!(!app.undo_portable_recipe(&mut st));
    }

    #[test]
    fn mount_preview_is_discarded_by_tab_or_route_revocation_without_changing_optics(){
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.tab=Tab::Optics;
        app.mount_alignment.open(true);
        app.lens_fit_manual.open(true);app.lens_fit_manual.text="synthetic optics references".into();
        app.neck_fit_manual.open(true);app.neck_fit_manual.text="synthetic independent neck references".into();
        assert!(app.mount_alignment.edit(true,5.5,-11.0));
        let before=state_optics(&lock_unpoisoned(&app.state));
        let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);
        assert!(!app.mount_alignment.enabled());assert_eq!(app.mount_alignment.values(),(0.0,0.0));
        assert!(!app.lens_fit_manual.enabled&&app.lens_fit_manual.text.is_empty()&&app.lens_fit_manual.purge_editor);
        assert!(!app.neck_fit_manual.enabled&&app.neck_fit_manual.text.is_empty()&&app.neck_fit_manual.purge_editor);
        assert!(state_optics(&lock_unpoisoned(&app.state))==before);
        app.tab=Tab::Optics;app.mount_alignment.open(true);
        app.mount_alignment.edit(true,-10.0,15.0);app.revoke_optics();
        assert!(!app.mount_alignment.enabled());assert!(app.mount_alignment.geometry().is_none());
    }

    #[test]
    fn grip_preview_is_local_to_controller_tab_and_no_owned_session(){
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.tab=Tab::Controller;assert!(app.grip_preview.open(true));
        let i=grip_preview::Input{offset_cm:[2.,3.,-4.],angle_deg:20.,..Default::default()};
        assert!(app.grip_preview.edit(true,i));
        let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);
        assert!(!app.grip_preview.enabled());assert_eq!(app.grip_preview.input(),Default::default());
        app.tab=Tab::Controller;app.preview=false;app.grip_preview.open(true);
        app.owned_stages=Some(stage_telemetry::Session::default());
        let ctx=egui::Context::default();let allowed=app.grip_preview_allowed(&ctx,false,false);
        assert!(!allowed);app.grip_preview.reconcile(allowed);assert!(!app.grip_preview.enabled());
        assert!(!Path::new("synthetic-no-writes").exists());
    }

    #[test]
    fn floor_fit_manual_is_local_and_retires_on_tab_or_session(){
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));app.tab=Tab::Kinect;
        assert!(app.floor_fit_manual.open(true));app.floor_fit_manual.entry=[1000,30,500];app.floor_fit_manual.confirmed=true;assert!(app.floor_fit_manual.add(true));
        assert!(app.sole_fit_manual.open(true));app.sole_fit_manual.confirmed=true;assert!(app.sole_fit_manual.add(true));
        assert!(app.twist_fit_manual.open(true));app.twist_fit_manual.text="synthetic independent sweep".into();app.twist_fit_manual.confirmed=true;
        let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);assert!(!app.floor_fit_manual.enabled()&&app.floor_fit_manual.points().is_empty());
        assert!(!app.sole_fit_manual.enabled()&&app.sole_fit_manual.rows().is_empty());
        assert!(!app.twist_fit_manual.enabled&&app.twist_fit_manual.text.is_empty()&&app.twist_fit_manual.purge_editor);
        app.tab=Tab::Kinect;app.preview=false;app.floor_fit_manual.open(true);app.owned_stages=Some(stage_telemetry::Session::default());
        let ctx=egui::Context::default();let allowed=app.floor_fit_manual_allowed(&ctx,false,false);assert!(!allowed);app.floor_fit_manual.reconcile(allowed);
        assert!(!app.floor_fit_manual.enabled()&&app.floor_fit_manual.result().is_none());app.sole_fit_manual.open(true);app.sole_fit_manual.reconcile(allowed);assert!(!app.sole_fit_manual.enabled());assert!(!Path::new("synthetic-no-writes").exists());
    }

    #[test]
    fn appkey_scene_requires_exact_current_owned_binding_without_starting_runtime(){
        let mut app=offline_test_app(Path::new("synthetic-no-writes"));
        app.preview=false;
        let now=Instant::now();
        let owner=stage_telemetry::Session::default();
        app.owned_stages=Some(owner.clone());
        app.session_outcome=Some(Outcome{operation:Operation::Start,status:SessionStatus::Started,detail:String::new(),diagnostic:None});
        {
            let mut s=lock_unpoisoned(&app.state);
            s.driver_binding_revision=1;
            s.driver_sample=Some(DriverSample::parse("IMU_ALIVE=1",now));
            s.driver_binding=Some((now,Some(Ipv4Addr::new(192,0,2,1))));
        }
        assert!(app.appkey_scene_scope().is_none()); // legacy hint alone is not evidence
        lock_unpoisoned(&app.state).driver_profile_binding=Some(profile_proof(BINDING_EPOCH_A,2000,now,now));
        let scope=app.appkey_scene_scope().unwrap();
        assert!(app.vrchat_probe.is_none()); // scope computation alone does not read OpenVR
        lock_unpoisoned(&app.state).driver_binding_revision=2;
        assert!(!scope.matches(&app.appkey_scene_scope().unwrap()));
        owner.finish(stage_telemetry::OwnedExit::Clean);
        assert!(app.appkey_scene_scope().is_none());
    }

    #[test]
    fn adb_setup_actual_control_center_fill_revert_and_revocation_are_draft_only(){
        let root=std::env::temp_dir().join(format!("vrfusion-adb-setup-{}",std::process::id()));assert!(!root.exists());
        for en in [false,true] {
            let ctx=egui::Context::default();ctx.set_style(VRFusionApp::control_style());ctx.style_mut(|style|style.animation_time=0.0);
            let mut app=offline_test_app(&root);app.preview=false;app.tab=Tab::Optics;app.adb_target="USB_TEST".into();
            app.audio_scanned=true;app.vrchat_retry_at=Some(Instant::now()+Duration::from_secs(60));app.last_win_save=Instant::now();app.last_helper_check=Instant::now();
            {let mut st=lock_unpoisoned(&app.state);st.lang_en=en;st.adb_target="USB_TEST".into();st.lan_selection=false;}
            let baseline=lock_unpoisoned(&app.state).clone();let audio=app.audio_preferences.clone();
            let draw=|app:&mut VRFusionApp,events:Vec<egui::Event>,focused:bool|ctx.run(egui::RawInput{
                focused,events,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(360.,900.))),..Default::default()
            },|ctx|{
                let st=lock_unpoisoned(&app.state).clone();let locked=app.selection_locked(&st,Instant::now());
                egui::CentralPanel::default().show(ctx,|ui|app.draw_phone_connection_card(ui,&st,en,locked,false,false));
            });
            let find=|out:&egui::FullOutput,label:&str|out.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==label&&s.clip_rect.contains_rect(t.visual_bounding_rect())=>Some(t.visual_bounding_rect().center()),_=>None});
            let click=|app:&mut VRFusionApp,label:&str|{
                let mut out=draw(app,vec![],true);for _ in 0..3{if find(&out,label).is_some(){break;}out=draw(app,vec![],true);}
                let pos=find(&out,label).unwrap_or_else(||panic!("actual connection control visible: {label}"));
                let press=|pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
                let _=draw(app,vec![egui::Event::PointerMoved(pos),press(true)],true);
                draw(app,vec![press(false)],true)
            };
            let _=draw(&mut app,vec![],true);
            click(&mut app,Text::AdbSetupOpen.get(en));assert!(app.adb_setup.is_open());
            click(&mut app,"192.168.1.23");let _=draw(&mut app,vec![egui::Event::Text("192.0.2.10".into())],true);
            click(&mut app,"37123");let _=draw(&mut app,vec![egui::Event::Text("42875".into())],true);
            let _=draw(&mut app,vec![egui::Event::Key{key:egui::Key::Enter,physical_key:Some(egui::Key::Enter),pressed:true,repeat:false,modifiers:egui::Modifiers::NONE}],true);
            assert!(app.adb_setup.is_open(),"Enter in the guide must not execute raw target Save");assert_eq!(app.adb_target,"USB_TEST");
            click(&mut app,Text::AdbSetupFill.get(en));assert_eq!(app.adb_target,"192.0.2.10:42875");assert!(!app.adb_setup.is_open());
            assert_eq!(lock_unpoisoned(&app.state).adb_target,"USB_TEST");
            click(&mut app,Text::AdbSetupRevert.get(en));assert_eq!(app.adb_target,"USB_TEST");
            click(&mut app,Text::AdbSetupOpen.get(en));assert!(app.adb_setup.is_open());
            lock_unpoisoned(&app.state).driver_binding_fault=true;let _=draw(&mut app,vec![],true);assert!(!app.adb_setup.is_open());
            lock_unpoisoned(&app.state).driver_binding_fault=false;
            click(&mut app,Text::AdbSetupOpen.get(en));let _=draw(&mut app,vec![],false);assert!(!app.adb_setup.is_open());
            click(&mut app,Text::AdbSetupOpen.get(en));let mut pad=None;app.select_tab(Tab::Dashboard,&mut pad);assert!(!app.adb_setup.is_open());
            app.adb_setup.purge(&ctx);
            let st=lock_unpoisoned(&app.state);
            assert_eq!((&st.adb_target,st.lan_selection,&st.serial,&st.phone_ip),(&baseline.adb_target,baseline.lan_selection,&baseline.serial,&baseline.phone_ip));
            assert!(state_optics(&st)==state_optics(&baseline));drop(st);
            assert_eq!(app.audio_preferences,audio);assert!(app.explicit_phone_settings_target.is_none()&&app.adb_auto.is_none()&&app.config_writer.is_none());
            assert!(!app.ui_cfg_dirty&&!app.stream_cfg_dirty&&app.starting.is_none()&&app.stopping.is_none());
            app.preview=true;app.select_tab(Tab::Optics,&mut pad);let out=draw(&mut app,vec![],true);assert!(find(&out,Text::AdbSetupOpen.get(en)).is_none());
        }
        assert!(!root.exists());
    }

    #[test]
    fn settings_jump_actual_headless_click_scroll_and_cleanup_without_settings_changes() {
        let root=std::env::temp_dir().join(format!("vrfusion-settings-jump-{}",std::process::id()));
        assert!(!root.exists());
        for en in [false,true] {
            let ctx=egui::Context::default();ctx.set_style(VRFusionApp::control_style());
            ctx.style_mut(|style|style.animation_time=0.0);
            let mut app=offline_test_app(&root);app.preview=false;
            app.audio_scanned=true;app.vrchat_retry_at=Some(Instant::now()+Duration::from_secs(60));
            app.last_win_save=Instant::now();app.last_helper_check=Instant::now();
            lock_unpoisoned(&app.state).lang_en=en;
            let baseline=lock_unpoisoned(&app.state).clone();
            let audio=app.audio_preferences.clone();let adb=app.adb_target.clone();
            // No live device probe: optional Kinect fixture has no running driver.
            let (_tx,cancel,done,worker)=usb_topology_ui::Probe::fake_worker();
            if en {app.tab=Tab::Kinect;assert!(app.usb_topology_probe.start_fake_for_test(true,Instant::now(),worker));}
            let draw=|app:&mut VRFusionApp,events:Vec<egui::Event>,focused:bool|ctx.run(egui::RawInput{
                focused,events,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(860.,600.))),..Default::default()
            },|ctx|app.paint(ctx));
            let find=|out:&egui::FullOutput,label:&str|out.shapes.iter().find_map(|s|match &s.shape{
                egui::Shape::Text(t) if t.galley.text()==label&&s.clip_rect.contains_rect(t.visual_bounding_rect())=>Some(t.visual_bounding_rect()),_=>None});
            let click=|app:&mut VRFusionApp,p:egui::Pos2|{
                let mouse=|pressed|egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
                let _=draw(app,vec![egui::Event::PointerMoved(p),mouse(true)],true);
                draw(app,vec![mouse(false)],true)
            };
            let initial=draw(&mut app,vec![],true);
            let menu=find(&initial,Text::SettingsJump.get(en)).expect("jump menu fully visible at minimum window").center();
            let _=click(&mut app,menu);
            let _=draw(&mut app,vec![],true);
            let _=draw(&mut app,vec![egui::Event::Text(if en{"codec HDR"}else{"КОДЕК HDR"}.into())],true);
            let filtered=draw(&mut app,vec![],true); // settle the filtered list before interaction
            let label=format!("{} / {}",Tab::Optics.title().get(en),Text::VideoStreamCodecAudio.get(en));
            let row=find(&filtered,&label).expect("typing must expose actual matching navigation row").center();
            let _=draw(&mut app,vec![egui::Event::PointerMoved(row)],true);
            let out=click(&mut app,row);
            assert!(app.tab==Tab::Optics,"real menu selection must navigate; en={en}, row={row:?}, still visible={:?}",find(&out,&label));
            if en{assert!(cancel.load(Ordering::Acquire),"old Kinect worker retires in the navigation frame");done.store(true,Ordering::Release);}
            let mut next=draw(&mut app,vec![],true);
            for _ in 0..3{if find(&next,Text::VideoStreamCodecAudio.get(en)).is_some(){break;}next=draw(&mut app,vec![],true);}
            assert!(find(&next,Text::VideoStreamCodecAudio.get(en)).is_some(),"actual distant video card must become visible after jump; en={en}; rendered={:?}",next.shapes.iter().filter_map(|s|match &s.shape{egui::Shape::Text(t) if t.galley.text()==Text::VideoStreamCodecAudio.get(en)=>Some((t.visual_bounding_rect(),s.clip_rect)),_=>None}).collect::<Vec<_>>());
            // Scrolling manually after navigation is not overridden by leftover requests.
            // Move onto the page margin before wheeling; no slider or nested
            // result list may consume the scroll. Let egui's smooth wheel settle.
            let _=draw(&mut app,vec![egui::Event::PointerMoved(egui::pos2(220.,350.))],true);
            for _ in 0..3{let _=draw(&mut app,vec![egui::Event::MouseWheel{unit:egui::MouseWheelUnit::Point,delta:egui::vec2(0.,900.),modifiers:egui::Modifiers::NONE}],true);}
            let mut moved=draw(&mut app,vec![],true);
            for _ in 0..8{if find(&moved,Text::VideoStreamCodecAudio.get(en)).is_none(){break;}moved=draw(&mut app,vec![],true);}
            assert!(find(&moved,Text::VideoStreamCodecAudio.get(en)).is_none(),"manual scroll must move away from the target");
            let settled=draw(&mut app,vec![],true);
            assert!(find(&settled,Text::VideoStreamCodecAudio.get(en)).is_none(),"one-shot scroll must not snap back");
            let st=lock_unpoisoned(&app.state);
            assert_eq!((st.video_codec.as_str(),st.bitrate_mbps,st.stream_fps),(baseline.video_codec.as_str(),baseline.bitrate_mbps,baseline.stream_fps));
            assert!(state_optics(&st)==state_optics(&baseline));drop(st);
            assert_eq!(app.audio_preferences,audio);assert_eq!(app.adb_target,adb);
            assert!(!app.ui_cfg_dirty&&!app.stream_cfg_dirty&&app.starting.is_none()&&app.stopping.is_none());
            assert!(app.adb_auto.is_none()&&app.vrchat_probe.is_none());
            app.preview=true;
            let preview=draw(&mut app,vec![],true);assert!(find(&preview,Text::SettingsJump.get(en)).is_none());
        }
        assert!(!root.exists());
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
                        assert!(output.platform_output.copied_text.is_empty());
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

    #[test]
    fn usb_topology_focus_pending_start_and_tab_switch_retire_fake_worker() {
        let dummy_root = std::env::temp_dir().join(format!("vrf_usb_ui_{}", std::process::id()));
        assert!(!dummy_root.exists());
        let observed = usb_topology::Snapshot::Observed {
            cameras: 2,
            problem_cameras: Some(1),
            problem_codes: Some(usb_topology::ProblemCounts {
                failed_start_10: 1,
                disabled_22: 0,
                failed_post_start_43: 0,
                other: 0,
            }),
            relation: usb_topology::Relation::SharedUpstreamHub,
            adb_interfaces: Some(1),
        };
        for en in [false, true] {
            let mut app = offline_test_app(&dummy_root);
            app.preview = false;
            app.tab = Tab::Kinect;
            app.audio_scanned = true;
            // Avoid spawning unrelated VRChat probe while testing H6 gating with !preview.
            app.vrchat_retry_at = Some(Instant::now() + Duration::from_secs(60));
            lock_unpoisoned(&app.state).lang_en = en;
            let ctx = egui::Context::default();
            let paint_frame = |app: &mut VRFusionApp, focused: bool| {
                ctx.run(egui::RawInput {
                    // Tall viewport so the H6 card on Kinect tab is genuinely painted.
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 2400.0))),
                    focused,
                    ..Default::default()
                }, |ctx| app.paint(ctx))
            };
            let has_ancestor = |out: &egui::FullOutput| {
                let needle = Text::UsbTopologyAncestor.get(en);
                out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(needle)))
            };

            // 0. Positive control: valid completion while focused/idle on Kinect tab is stored and rendered.
            let (tx, cancel, done, worker) = usb_topology_ui::Probe::fake_worker();
            assert!(app.usb_topology_probe.start_fake_for_test(true, Instant::now(), worker));
            let _ = paint_frame(&mut app, true);
            assert!(app.usb_topology_probe.is_busy_for_test() && app.usb_topology_probe.is_admissible_for_test());
            assert!(!cancel.load(Ordering::Acquire));
            tx.send(observed).unwrap();
            done.store(true, Ordering::Release);
            let out = paint_frame(&mut app, true);
            assert!(!app.usb_topology_probe.is_busy_for_test());
            assert_eq!(app.usb_topology_probe.latest_for_test(), Some(observed));
            assert!(has_ancestor(&out), "positive control must render H6 result for en={en}");

            // 1. Focus loss cancels and suppresses an in-flight fake worker; result never revives.
            let (tx, cancel, done, worker) = usb_topology_ui::Probe::fake_worker();
            assert!(app.usb_topology_probe.start_fake_for_test(true, Instant::now(), worker));
            let _ = paint_frame(&mut app, true);
            assert!(app.usb_topology_probe.is_busy_for_test() && app.usb_topology_probe.is_admissible_for_test());
            assert!(!cancel.load(Ordering::Acquire));

            let _ = paint_frame(&mut app, false);
            assert!(cancel.load(Ordering::Acquire));
            assert!(app.usb_topology_probe.is_busy_for_test() && !app.usb_topology_probe.is_admissible_for_test());
            tx.send(observed).unwrap();
            done.store(true, Ordering::Release);
            let out = paint_frame(&mut app, true);
            assert!(!app.usb_topology_probe.is_busy_for_test());
            assert_eq!(app.usb_topology_probe.latest_for_test(), None);
            assert!(!has_ancestor(&out), "focus-retired USB result must not revive for en={en}");

            // 2. pending_start_save cancels and suppresses an in-flight fake worker; result never revives.
            let (tx, cancel, done, worker) = usb_topology_ui::Probe::fake_worker();
            assert!(app.usb_topology_probe.start_fake_for_test(true, Instant::now(), worker));
            let _ = paint_frame(&mut app, true);
            assert!(app.usb_topology_probe.is_admissible_for_test() && !cancel.load(Ordering::Acquire));

            app.pending_start_save = Some((1, PendingStartSave {
                requested_at:Instant::now(),
                serial: None,
                ip: None,
                audio: audio_ui::Selection::default(),
                manual_wifi_start: false,
                audio_clock: None,
                contrast_percent:0,
                center_qp:false,
                hdr_pip:false,
                exclusive_primary:None,
                view_menu_slot:None,
                view_menu_reading:false,
                companion:None,
                direct_lan:false,
            }));
            let _ = paint_frame(&mut app, true);
            assert!(cancel.load(Ordering::Acquire));
            assert!(app.usb_topology_probe.is_busy_for_test() && !app.usb_topology_probe.is_admissible_for_test());
            tx.send(observed).unwrap();
            done.store(true, Ordering::Release);
            app.pending_start_save = None;
            let out = paint_frame(&mut app, true);
            assert!(!app.usb_topology_probe.is_busy_for_test());
            assert_eq!(app.usb_topology_probe.latest_for_test(), None);
            assert!(!has_ancestor(&out), "pending_start_save-retired USB result must not revive for en={en}");

            // 3. Tab switch Kinect -> Dashboard -> Kinect cancels and suppresses an in-flight fake worker.
            let (tx, cancel, done, worker) = usb_topology_ui::Probe::fake_worker();
            assert!(app.usb_topology_probe.start_fake_for_test(true, Instant::now(), worker));
            let _ = paint_frame(&mut app, true);
            assert!(app.usb_topology_probe.is_admissible_for_test() && !cancel.load(Ordering::Acquire));

            app.tab = Tab::Dashboard;
            let _ = paint_frame(&mut app, true);
            assert!(cancel.load(Ordering::Acquire));
            assert!(app.usb_topology_probe.is_busy_for_test() && !app.usb_topology_probe.is_admissible_for_test());
            tx.send(observed).unwrap();
            done.store(true, Ordering::Release);
            app.tab = Tab::Kinect;
            let out = paint_frame(&mut app, true);
            assert!(!app.usb_topology_probe.is_busy_for_test());
            assert_eq!(app.usb_topology_probe.latest_for_test(), None);
            assert!(!has_ancestor(&out), "tab-switch-retired USB result must not revive for en={en}");

            assert!(app.vrchat_probe.is_none());
            assert!(!dummy_root.exists());
        }
    }

    #[test]
    fn dashboard_renders_vram_advisory_and_clears_on_epoch_and_finish() {
        let root = std::env::temp_dir().join(format!("vrfusion-vram-ui-test-{}", std::process::id()));
        assert!(!root.exists());
        for en in [false, true] {
            let ctx = egui::Context::default();
            ctx.set_style(VRFusionApp::control_style());
            let mut app = offline_test_app(&root);
            app.preview = false;
            app.tab = Tab::Dashboard;
            app.last_win_save = Instant::now();
            app.last_helper_check = Instant::now();
            {
                let mut st = lock_unpoisoned(&app.state);
                st.lang_en = en;
                st.driver_sample = Some(DriverSample::parse(
                    "GPU_NATIVE_ACTIVE=1;GPU_NATIVE_SCENE_FPS_MILLI=119150;GPU_NATIVE_AGE_MS=0",
                    Instant::now(),
                ));
            }
            let owner = stage_telemetry::Session::default();
            let now = stage_telemetry::ticks();
            owner.record("VRFUSION_STAGE_OWNER_V1 deadbeef 2", now);
            owner.record(&format!("VRFUSION_VRAM_V2 deadbeef 2 1 {} high 865 120 1 1 END_VRAM",now-4), now);
            app.owned_stages = Some(owner.clone());

            let draw = |app: &mut VRFusionApp| {
                ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1200.0))),
                    ..Default::default()
                }, |ctx| app.paint(ctx))
            };
            let shown = |out: &egui::FullOutput, needle: &str| out.shapes.iter().any(|s| match &s.shape {
                egui::Shape::Text(t) => t.galley.text() == needle,
                _ => false,
            });

            let label = if en { "GPU VRAM pressure (advisory)" } else { "Давление VRAM GPU (совет)" };
            let high_val = if en { "High (86.5% / -12.0%)" } else { "Высокое (86.5% / -12.0%)" };
            let advice = if en {
                "High VRAM pressure: consider lowering render scale before blaming Wi-Fi."
            } else {
                "Высокое давление VRAM: сначала проверь масштаб рендера, прежде чем винить Wi-Fi."
            };

            let out = draw(&mut app);
            assert!(shown(&out, label), "missing VRAM label for en={en}");
            assert!(shown(&out, high_val), "missing VRAM high value for en={en}");
            assert!(shown(&out, advice), "missing VRAM advice for en={en}");

            owner.record(&format!("VRFUSION_VRAM_V2 deadbeef 2 2 {} unknown 0 0 0 0 END_VRAM",now-3), stage_telemetry::ticks());
            let out_unknown = draw(&mut app);
            let unknown = if en { "Unknown" } else { "Неизвестно" };
            assert!(shown(&out_unknown, label));
            assert!(shown(&out_unknown, unknown), "missing VRAM unknown value for en={en}");
            assert!(!shown(&out_unknown, &format!("{unknown} (0.0% / -0.0%)")), "unavailable VRAM fields must not appear as measurements");
            assert!(!shown(&out_unknown, high_val));
            assert!(!shown(&out_unknown, advice));

            owner.record(&format!("VRFUSION_VRAM_V2 deadbeef 2 3 {} normal 410 0 0 0 END_VRAM",now-2), stage_telemetry::ticks());
            let out_norm = draw(&mut app);
            let norm_val = if en { "Normal (41.0% / -0.0%)" } else { "Норма (41.0% / -0.0%)" };
            assert!(shown(&out_norm, norm_val), "missing VRAM normal value for en={en}");
            assert!(!shown(&out_norm, advice), "advice must hide when normal for en={en}");

            owner.record("VRFUSION_STAGE_EPOCH_V1 deadbeef 3", stage_telemetry::ticks());
            owner.record("VRFUSION_VRAM_V1 deadbeef 3 high 950 0 1 1",stage_telemetry::ticks());
            let out_epoch = draw(&mut app);
            assert!(!shown(&out_epoch, label), "epoch bump and unverified legacy must clear VRAM line for en={en}");
            assert!(!shown(&out_epoch, advice));

            owner.record(&format!("VRFUSION_VRAM_V2 deadbeef 3 4 {} over_budget 1025 250 1 1 END_VRAM",now-1), stage_telemetry::ticks());
            owner.finish(stage_telemetry::OwnedExit::Clean);
            let out_done = draw(&mut app);
            assert!(!shown(&out_done, label), "finish must clear VRAM line for en={en}");
            assert!(!root.exists());
        }
    }
}
