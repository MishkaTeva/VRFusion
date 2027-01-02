//! Configuration encoding and durable atomic persistence, independent of egui.
use crate::{AppState, audio_ui, exact_adb_target, send_udp, radar_alert_command,
    DRIVER_PORT, OVERLAY_PORT, RADAR_ALERT_MIN_METERS, RADAR_ALERT_MAX_METERS,
    STREAM_FPS_MIN, STREAM_FPS_MAX, KINECT_HEIGHT_MIN, KINECT_HEIGHT_MAX, lock_unpoisoned};
use std::io::{self, Read, Write};
use crate::config_schema;
use std::net::Ipv4Addr;
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(super) fn valid_profile_bitrate(codec: &str, bitrate: i32) -> bool {
    // Native P8.1 supports CBR only; zero is the user's existing CQP preference
    // for other modes. Never silently rewrite that preference when selecting DV.
    if codec == "hevc_dovi_p81" { (5..=150).contains(&bitrate) }
    else { bitrate == 0 || (5..=150).contains(&bitrate) }
}

pub(super) fn valid_fps_cap(v: f64) -> Option<f64> {
    (v.is_finite() && (STREAM_FPS_MIN..=STREAM_FPS_MAX).contains(&v))
        .then(|| (v * 1000.0).round() / 1000.0)
}

pub(super) fn saved_fps_cap(txt: &str) -> Option<f64> {
    let raw = txt.split_once("\"fps\"")?.1.trim_start().strip_prefix(':')?
        .split([',', '}']).next()?.trim();
    valid_fps_cap(raw.parse::<f64>().ok()?)
}

pub(super) fn parse_fps_cap_input(input: &str) -> Option<f64> {
    valid_fps_cap(input.trim().replace(',', ".").parse().ok()?)
}

#[cfg(test)]
pub(super) fn write_file_atomic(path: &str, content: &str) -> std::io::Result<()> {
    write_file_atomic_checked(path, content, || Ok(()))
}
fn write_file_atomic_checked(path: &str, content: &str, before_rename: impl Fn() -> io::Result<()>) -> io::Result<()> {
    // Each writer owns a unique same-directory file. In particular, a second
    // Control Center (or interrupted previous writer) must not truncate our
    // staged payload or have its temporary file removed by us.
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let mut staging = None;
    for _ in 0..32 {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let tmp = format!("{path}.tmp.{}.{id}", std::process::id());
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => { staging = Some((tmp, file)); break; }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    let Some((tmp, mut file)) = staging else {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "could not reserve config temp file"));
    };
    let result = file.write_all(content.as_bytes()).and_then(|()| file.sync_all());
    drop(file); // Windows must release this handle before the rename.
    if let Err(err) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    let mut last_err = None;
    for attempt in 0..4 {
        if let Err(err)=before_rename() { last_err=Some(err); break; }
        match std::fs::rename(&tmp, path) {
            Ok(()) => { last_err = None; break; }
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied && attempt < 3 => {
                last_err = Some(err);
                thread::sleep(Duration::from_millis(15));
            }
            Err(err) => {
                last_err = Some(err);
                break;
            }
        }
    }
    if let Some(err) = last_err {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

pub(super) fn stream_json(codec: &str, bitrate: i32, fps: f64) -> std::io::Result<String> {
    let fps = valid_fps_cap(fps).ok_or_else(||
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid stream FPS"))?;
    let json = format!(
        "{{\"schema_version\":1,\"codec\":\"{}\",\"bitrate_mbps\":{},\"fps\":{}}}\n",
        codec, bitrate, fps
    );
    Ok(json)
}

#[cfg(test)]
pub(super) fn save_stream_cfg(root: &str, codec: &str, bitrate: i32, fps: f64) -> std::io::Result<()> {
    write_config(root, ConfigKind::Stream, &stream_json(codec, bitrate, fps)?)
}

pub(super) fn load_stream_cfg(root: &str, st: &mut AppState) {
    if let Some(txt) = read_config(root, ConfigKind::Stream) {
        if txt.contains("\"hevc_dovi_p81\"") {
            st.video_codec = "hevc_dovi_p81".into();
        } else if txt.contains("\"hevc_hdr10plus\"") {
            st.video_codec = "hevc_hdr10plus".into();
        } else if txt.contains("\"hevc_hdr10\"") {
            st.video_codec = "hevc_hdr10".into();
        } else if txt.contains("\"hevc_hlg\"") {
            st.video_codec = "hevc_hlg".into();
        } else if txt.contains("\"hevc10\"") {
            st.video_codec = "hevc10".into();
        } else if txt.contains("\"hevc\"") {
            st.video_codec = "hevc".into();
        } else if txt.contains("\"h264\"") {
            st.video_codec = "h264".into();
        }
        if let Some(v) = json_num(&txt, "bitrate_mbps").and_then(|s| s.parse::<i32>().ok()) {
            if v == 0 || (5..=150).contains(&v) { st.bitrate_mbps = v; }
        }
        if let Some(v) = saved_fps_cap(&txt) { st.stream_fps = v; }
    }
}

pub(super) fn state_optics(st: &AppState) -> crate::profile_store::Optics {
    crate::profile_store::Optics { ipd_mm_x10: (st.ipd_mm * 10.0).round() as i16,
        neck_cm_x10: (st.neck_offset_cm * 10.0).round() as i16,
        scale_x100: (st.lens_scale * 100.0).round() as i16, y: st.offset_y as i16,
        divider: st.divider_px as i16, ipd_shift: st.ipd_shift as i16,
        hud_x100: (st.hud_scale * 100.0).round() as i16, flip: st.flip_180, roll: st.roll_inv }
}

pub(super) fn set_state_optics(st: &mut AppState, values: crate::profile_store::Optics) {
    st.ipd_mm = values.ipd_mm_x10 as f32 / 10.0;
    st.neck_offset_cm = values.neck_cm_x10 as f32 / 10.0;
    st.lens_scale = values.scale_x100 as f32 / 100.0;
    st.offset_y = values.y as i32; st.divider_px = values.divider as i32;
    st.ipd_shift = values.ipd_shift as i32; st.hud_scale = values.hud_x100 as f32 / 100.0;
    st.flip_180 = values.flip; st.roll_inv = values.roll;
}

// Preserve legacy config values from startup on unrelated saves. Current optical
// drafts and sidecar profiles never silently migrate into the global UI file.
pub(super) fn ui_json_with_legacy(st: &AppState, legacy: crate::profile_store::Optics) -> String {
    let mut snapshot = st.clone();
    set_state_optics(&mut snapshot, legacy);
    ui_json(&snapshot)
}

/// Ask Windows for the current user's local known folder, not a mutable env var.
/// Only a local fixed drive is accepted. Path/ACL assumptions still require a
/// trusted stable per-user directory; this is not a hostile path-race guarantee.
#[cfg(windows)]
pub(super) fn local_profile_base() -> Option<std::path::PathBuf> {
    use std::{ffi::{c_void,OsString},os::windows::ffi::OsStringExt,path::{Component,Prefix}};
    #[repr(C)]
    struct Guid { a:u32,b:u16,c:u16,d:[u8;8] }
    const LOCAL_APP_DATA:Guid=Guid {a:0xf1b32785,b:0x6fba,c:0x4fcf,d:[0x9d,0x55,0x7b,0x8e,0x7f,0x15,0x70,0x91]};
    #[link(name="shell32")]
    extern "system" {fn SHGetKnownFolderPath(folder:*const Guid,flags:u32,token:*mut c_void,path:*mut *mut u16)->i32;}
    #[link(name="ole32")]
    extern "system" {fn CoTaskMemFree(ptr:*mut c_void);}
    #[link(name="kernel32")]
    extern "system" {fn GetDriveTypeW(root:*const u16)->u32;}
    struct Allocation(*mut u16);
    impl Drop for Allocation {fn drop(&mut self){if !self.0.is_null(){unsafe {CoTaskMemFree(self.0.cast())}}}}
    let mut allocation=Allocation(std::ptr::null_mut());
    // No KF_FLAG_CREATE; the known folder must already exist.
    if unsafe {SHGetKnownFolderPath(&LOCAL_APP_DATA,0,std::ptr::null_mut(),&mut allocation.0)}<0 || allocation.0.is_null(){return None;}
    let mut len=0;
    // Shell returns allocated, NUL-terminated UTF16. Bound the accepted path.
    while len<32768 && unsafe {*allocation.0.add(len)}!=0 {len+=1;}
    if len==0 || len==32768 {return None;}
    let wide=unsafe {std::slice::from_raw_parts(allocation.0,len)};
    let path=std::path::PathBuf::from(OsString::from_wide(wide));
    let drive=match path.components().next()? {Component::Prefix(prefix)=>match prefix.kind(){Prefix::Disk(drive)|Prefix::VerbatimDisk(drive)=>drive,_=>return None},_=>return None};
    let root=[drive as u16,b':' as u16,b'\\' as u16,0];
    if !path.is_absolute() || unsafe {GetDriveTypeW(root.as_ptr())}!=3 {return None;}
    Some(path)
}
#[cfg(not(windows))]
pub(super) fn local_profile_base() -> Option<std::path::PathBuf> { None }

// Use a fixed per-user catalog under LocalAppData; reject relative and redirected
// ancestors before creating anything. No fallback to a global/install directory.
pub(super) fn private_profile_root(base: &std::path::Path, create: bool) -> io::Result<std::path::PathBuf> {
    use std::{fs, path::Component};
    fn verify(path: &std::path::Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        let redirected = meta.file_type().is_symlink();
        #[cfg(windows)]
        let redirected = redirected || { use std::os::windows::fs::MetadataExt; meta.file_attributes() & 0x400 != 0 };
        if !meta.is_dir() || redirected { return Err(io::Error::new(io::ErrorKind::InvalidInput, "private profile directory unavailable")); }
        Ok(())
    }
    if !base.is_absolute() || base.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "private profile directory unavailable"));
    }
    for ancestor in base.ancestors().collect::<Vec<_>>().into_iter().rev() { verify(ancestor)?; }
    let mut target = base.to_owned();
    for component in ["VRFusion", "ProfilesV1"] {
        target.push(component);
        if create {
            match fs::create_dir(&target) { Ok(()) => {}, Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}, Err(e) => return Err(e) }
        }
        verify(&target)?;
    }
    Ok(target)
}

pub(super) fn ui_json(st: &AppState) -> String {
    let map_str: Vec<String> = st.pad_map.iter().map(|v| v.to_string()).collect();
    let ax_str: Vec<String> = st.stick_axis_map.iter().map(|v| v.to_string()).collect();
    let ainv_str: Vec<String> = st.stick_axis_inv.iter().map(|v| v.to_string()).collect();
    let json = format!(
        "{{\n  \"schema_version\": 1,\n  \"adb_target\": \"{}\",\n  \"lan_selection\": {},\n  \"lang_en\": {},\n  \"auto_yaw_fix\": {},\n  \"ipd_mm\": {:.1},\n  \"neck_offset_cm\": {:.1},\n  \"ctrl_orient_mode\": {},\n  \"stick_deadzone\": {:.2},\n  \"stick_sens\": {:.2},\n  \"haptic_strength\": {:.2},\n  \"kinect_smooth\": {:.2},\n  \"kinect_center_z\": {:.2},\n  \"kinect_seated\": {},\n  \"kinect_mirror\": {},\n  \"kinect_auto_tilt\": {},\n  \"kinect_motor_locked\": {},\n  \"kinect_height\": {:.2},\n  \"cam_mode\": {},\n  \"ipd_shift\": {},\n  \"lens_scale\": {:.2},\n  \"offset_y\": {},\n  \"divider_px\": {},\n  \"hud_scale\": {:.2},\n  \"flip_180\": {},\n  \"roll_inv\": {},\n  \"audio_preferences_v1\": \"{}\",\n  \"radar_mode\": {},\n  \"floor_mode\": {},\n  \"cam_vr\": {},\n  \"alert_dist\": {:.2},\n  \"xinput_slot\": {},\n  \"left_stick_src\": {},\n  \"right_stick_src\": {},\n  \"stick_axis_map\": [{}],\n  \"stick_axis_inv\": [{}],\n  \"pad_map\": [{}]\n}}\n",
        st.adb_target, st.lan_selection, st.lang_en, st.auto_yaw_fix, st.ipd_mm, st.neck_offset_cm, st.ctrl_orient_mode, st.stick_deadzone, st.stick_sens, st.haptic_strength, st.kinect_smooth, st.kinect_center_z,
        st.kinect_seated, st.kinect_mirror, st.kinect_auto_tilt, st.kinect_motor_locked, st.kinect_height, st.cam_mode,
        st.ipd_shift, st.lens_scale, st.offset_y, st.divider_px, st.hud_scale,
        st.flip_180, st.roll_inv, st.audio_preferences.encode(),
        st.radar_mode, st.floor_mode, st.cam_vr, st.alert_dist,
        st.xinput_slot, st.left_stick_src, st.right_stick_src, ax_str.join(","), ainv_str.join(","), map_str.join(",")
    );
    json
}

pub(super) fn json_num(txt: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\":", key);
    let pos = txt.find(&pat)?;
    let rest = txt[pos + pat.len()..].trim_start();
    let val = rest.split([',', '}', ']']).next()?.trim();
    if val.is_empty() { None } else { Some(val.to_owned()) }
}

fn json_f32_clamped(txt: &str, key: &str, min: f32, max: f32) -> Option<f32> {
    let v = json_num(txt, key)?.parse::<f32>().ok()?;
    v.is_finite().then(|| v.clamp(min, max))
}

fn json_i32_clamped(txt: &str, key: &str, min: i32, max: i32) -> Option<i32> {
    Some(json_num(txt, key)?.parse::<i32>().ok()?.clamp(min, max))
}

pub(super) fn json_bool(txt: &str, key: &str) -> Option<bool> {
    let pat = format!("\"{}\":", key);
    let pos = txt.find(&pat)?;
    let rest = &txt[pos + pat.len()..].trim_start();
    if rest.starts_with("true") { Some(true) }
    else if rest.starts_with("false") { Some(false) }
    else { None }
}

pub(super) fn saved_radar_alert_distance(txt: &str) -> Option<f32> {
    json_f32_clamped(txt, "alert_dist", RADAR_ALERT_MIN_METERS, RADAR_ALERT_MAX_METERS)
}

pub(super) fn load_ui_cfg(root: &str, st: &mut AppState) {
    if let Some(txt) = read_config(root, ConfigKind::Ui) {
        if let Some((_, rest)) = txt.split_once("\"adb_target\":") {
            if let Some((target, _)) = rest.trim_start().strip_prefix('"').and_then(|value| value.split_once('"')) {
                if target.is_empty() || exact_adb_target(target).is_some() { st.adb_target = target.to_owned(); }
            }
        }
        st.lan_selection = json_bool(&txt, "lan_selection").unwrap_or(false)
            && st.adb_target.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_private());
        if let Some(v) = json_bool(&txt, "lang_en") { st.lang_en = v; }
        if let Some(v) = json_bool(&txt, "auto_yaw_fix") { st.auto_yaw_fix = v; }
        if let Some(v) = json_f32_clamped(&txt, "ipd_mm", 50.0, 80.0) { st.ipd_mm = v; }
        if let Some(v) = json_f32_clamped(&txt, "neck_offset_cm", 0.0, 15.0) { st.neck_offset_cm = v; }
        if let Some(v) = json_i32_clamped(&txt, "ctrl_orient_mode", 0, 1) { st.ctrl_orient_mode = v; }
        if let Some(v) = json_f32_clamped(&txt, "stick_deadzone", 0.0, 0.30) { st.stick_deadzone = v; }
        if let Some(v) = json_f32_clamped(&txt, "stick_sens", 0.50, 1.50) { st.stick_sens = v; }
        if let Some(v) = json_f32_clamped(&txt, "haptic_strength", 0.0, 1.0) { st.haptic_strength = v; }
        if let Some(v) = json_f32_clamped(&txt, "kinect_smooth", 0.0, 0.90) { st.kinect_smooth = v; }
        if let Some(v) = json_f32_clamped(&txt, "kinect_center_z", 1.0, 3.5) { st.kinect_center_z = v; }
        if let Some(v) = json_bool(&txt, "kinect_seated") { st.kinect_seated = v; }
        if let Some(v) = json_bool(&txt, "kinect_mirror") { st.kinect_mirror = v; }
        if let Some(v) = json_bool(&txt, "kinect_auto_tilt") { st.kinect_auto_tilt = v; }
        if let Some(v) = json_bool(&txt, "kinect_motor_locked") { st.kinect_motor_locked = v; }
        // Driver g_kinectHeightOffset is a signed floor offset centered at 0.0m.
        if let Some(v) = json_f32_clamped(&txt, "kinect_height", KINECT_HEIGHT_MIN, KINECT_HEIGHT_MAX) { st.kinect_height = v; }
        if let Some(v) = json_i32_clamped(&txt, "cam_mode", 0, 4) { st.cam_mode = v; }
        if let Some(v) = json_i32_clamped(&txt, "ipd_shift", -100, 100) { st.ipd_shift = v; }
        if let Some(v) = json_f32_clamped(&txt, "lens_scale", 0.50, 1.50) { st.lens_scale = v; }
        if let Some(v) = json_i32_clamped(&txt, "offset_y", -400, 400) { st.offset_y = v; }
        if let Some(v) = json_i32_clamped(&txt, "divider_px", 0, 200) { st.divider_px = v; }
        if let Some(v) = json_f32_clamped(&txt, "hud_scale", 0.50, 1.60) { st.hud_scale = v; }
        if let Some(v) = json_bool(&txt, "flip_180") { st.flip_180 = v; }
        if let Some(v) = json_bool(&txt, "roll_inv") { st.roll_inv = v; }
        st.audio_preferences = audio_ui::Preferences::from_ui_json(&txt);
        if let Some(v) = json_i32_clamped(&txt, "radar_mode", 0, 2) { st.radar_mode = v; }
        if let Some(v) = json_i32_clamped(&txt, "floor_mode", 0, 2) { st.floor_mode = v; }
        if let Some(v) = json_bool(&txt, "cam_vr") { st.cam_vr = v; }
        if let Some(v) = saved_radar_alert_distance(&txt) { st.alert_dist = v; }
        if let Some(v) = json_i32_clamped(&txt, "xinput_slot", -1, 3) { st.xinput_slot = v; }
        if let Some(v) = json_i32_clamped(&txt, "left_stick_src", 0, 2) { st.left_stick_src = v; }
        if let Some(v) = json_i32_clamped(&txt, "right_stick_src", 0, 2) { st.right_stick_src = v; }
        if let Some(pos) = txt.find("\"stick_axis_map\":") {
            if let Some(lb) = txt[pos..].find('[') {
                if let Some(rb) = txt[pos + lb..].find(']') {
                    for (i, tok) in txt[pos + lb + 1..pos + lb + rb].split(',').enumerate() {
                        if i < 4 { if let Ok(v) = tok.trim().parse::<i32>() { st.stick_axis_map[i] = v.clamp(-1, 5); } }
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
                                st.pad_map[i] = v.clamp(0, 12);
                            }
                        }
                    }
                }
            }
        }
    }
}

// The general Apply action keeps unrelated settings usable without a selected
// sensor. Hardware-related commands require the same fresh ACTIVE evidence as
// direct UI controls; camera Off remains available as a safe release.
fn saved_driver_commands(st:&AppState,sensor_active:bool)->Vec<String>{
    let mut commands=vec![
        format!("SET_CTRL_MODE {}",st.ctrl_orient_mode),
        format!("SET_DEADZONE {:.2}",st.stick_deadzone),
        format!("SET_STICK_SENS {:.2}",st.stick_sens),
        format!("SET_HAPTIC {:.2}",st.haptic_strength),
        format!("SET_SMOOTH {:.2}",st.kinect_smooth),
        format!("SET_CENTER_Z {:.2}",st.kinect_center_z),
        format!("SET_AUTO_YAW_FIX {}",if st.auto_yaw_fix{1}else{0}),
    ];
    if sensor_active{commands.push(format!("SET_KINECT_SEATED {}",if st.kinect_seated{1}else{0}));}
    commands.push(format!("SET_KINECT_MIRROR {}",if st.kinect_mirror{1}else{0}));
    if sensor_active{
        commands.push(format!("SET_KINECT_AUTO_TILT {}",if st.kinect_auto_tilt{1}else{0}));
        commands.push(format!("SET_KINECT_MOTOR_LOCK {}",if st.kinect_motor_locked{1}else{0}));
    }
    commands.push(format!("SET_KINECT_HEIGHT {:.2}",st.kinect_height));
    if sensor_active||st.cam_mode==0{commands.push(format!("SET_CAM_MODE {}",st.cam_mode));}
    commands.push(format!("SET_XINPUT_IDX {}",st.xinput_slot));
    for i in 0..4{commands.push(format!("MAP_AXIS {} {} {}",i,st.stick_axis_map[i],st.stick_axis_inv[i]));}
    for (i,&act) in st.pad_map.iter().enumerate(){commands.push(format!("MAP_BTN {} {}",i,act));}
    commands
}
pub(super) fn apply_saved_driver_cfg(st:&AppState,sensor_active:bool){
    for command in saved_driver_commands(st,sensor_active){send_udp(DRIVER_PORT,&command);}
}
fn saved_overlay_commands(st:&AppState,sensor_active:bool)->Vec<String>{
    let mut commands=vec![format!("RADAR_MODE={}",st.radar_mode),format!("FLOOR_MODE={}",st.floor_mode)];
    if sensor_active||!st.cam_vr{commands.push(format!("CAM_VR={}",if st.cam_vr{1}else{0}));}
    commands.push(radar_alert_command(st.alert_dist));commands
}
pub(super) fn apply_saved_overlay_cfg(st:&AppState,sensor_active:bool){
    for command in saved_overlay_commands(st,sensor_active){send_udp(OVERLAY_PORT,&command);}
}
#[cfg(test)]
#[test]
fn saved_apply_sensor_commands_require_active_without_losing_other_settings(){
    let mut st=AppState::default();st.kinect_seated=true;st.kinect_auto_tilt=true;st.cam_mode=2;st.cam_vr=true;
    let gated=saved_driver_commands(&st,false);let all=saved_driver_commands(&st,true);
    let sensor=|c:&String|["SET_KINECT_SEATED ","SET_KINECT_AUTO_TILT ","SET_KINECT_MOTOR_LOCK ","SET_CAM_MODE "].iter().any(|prefix|c.starts_with(prefix));
    assert_eq!(all.iter().filter(|c|sensor(c)).count(),4);
    assert_eq!(gated,all.into_iter().filter(|c|!sensor(c)).collect::<Vec<_>>());
    assert_eq!(saved_overlay_commands(&st,false),saved_overlay_commands(&st,true).into_iter().filter(|c|c!="CAM_VR=1").collect::<Vec<_>>());
    st.cam_mode=0;st.cam_vr=false;
    assert!(saved_driver_commands(&st,false).contains(&"SET_CAM_MODE 0".into()));
    assert!(saved_overlay_commands(&st,false).contains(&"CAM_VR=0".into()));
}
// The launcher exclusively negotiates the selected video codec with the phone
// before starting (or restarting) the encoder. Reapplying unrelated phone
// settings must not asynchronously change the negotiated decoder intent.
pub(super) fn saved_phone_commands(st: &AppState) -> Vec<String> {
    vec![
        format!("SCALE {:.2}", st.lens_scale),
        format!("OFFSET_Y {}", st.offset_y),
        format!("DIVIDER {}", st.divider_px),
        format!("IPD_SHIFT {}", st.ipd_shift),
        format!("UI_SCALE {:.2}", st.hud_scale),
        if st.flip_180 { "SET_FLIP 1" } else { "SET_FLIP 0" }.into(),
        if st.roll_inv { "ROLL_INV 1" } else { "ROLL_INV 0" }.into(),
        if st.lang_en { "LANG EN" } else { "LANG RU" }.into(),
    ]
}

// Package version is compiled into the binary. An opt-in release identifier is
// deliberately bounded and sanitized; never query Git or launch tools at runtime.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ConfigKind { Ui, Stream, Window, Presets }
impl ConfigKind {
    pub(super) const COUNT:usize=4;
    pub(super) fn index(self) -> usize { self as usize }
    fn filename(self) -> &'static str { match self {
        Self::Ui => "vrfusion_ui_cfg.json", Self::Stream => "vrfusion_stream_cfg.json", Self::Window => "vrfusion_ui_win.json", Self::Presets => "vrfusion_stream_presets.json",
    } }
}
/// Retry only automatic writes; UI edits/explicit save/close may request an immediate write.
#[derive(Clone, Copy, Default)]
pub(super) struct SaveRetry {
    failures: u32,
    after: Option<Instant>,
}
impl SaveRetry {
    pub(super) fn ready(self, now: Instant) -> bool { self.after.is_none_or(|t| now >= t) }
    pub(super) fn record(&mut self, success: bool, now: Instant) {
        if success { *self = Self::default(); return; }
        let delay = 400u64 << self.failures.min(7);
        self.failures = self.failures.saturating_add(1);
        self.after = Some(now + Duration::from_millis(delay.min(30_000)));
    }
}

fn config_path(root: &str, kind: ConfigKind) -> String {
    format!(r"{}\{}", root, kind.filename())
}
fn invalid_config() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData,"unsupported or damaged configuration preserved")
}
fn read_existing(path:&str)->io::Result<Option<String>> {
    let meta=match std::fs::symlink_metadata(path) {
        Ok(meta)=>meta,
        Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
        Err(e)=>return Err(e),
    };
    let redirected=meta.file_type().is_symlink();
    #[cfg(windows)]
    let redirected=redirected||{use std::os::windows::fs::MetadataExt;meta.file_attributes()&0x400!=0};
    if redirected||!meta.is_file()||meta.len()>config_schema::MAX_BYTES as u64{return Err(invalid_config());}
    let mut bytes=Vec::new();
    std::fs::File::open(path)?.take(config_schema::MAX_BYTES as u64+1).read_to_end(&mut bytes)?;
    if bytes.len()>config_schema::MAX_BYTES{return Err(invalid_config());}
    String::from_utf8(bytes).map(Some).map_err(|_|invalid_config())
}
pub(super) fn read_config(root:&str,kind:ConfigKind)->Option<String> {
    let original=read_existing(&config_path(root,kind)).ok()??;
    config_schema::canonical(kind,&original,false)
}
pub(super) fn load_stream_presets(root:&str)->Result<crate::stream_presets::Set,()> {
    match read_existing(&config_path(root,ConfigKind::Presets)).map_err(|_|())? {
        None=>Ok(Default::default()),Some(text)=>crate::stream_presets::Set::parse(&text).ok_or(()),
    }
}
// Cooperating Control Centers serialize preset compare+replace with an OS
// file lock. The empty sidecar can remain after a crash; the handle lock
// itself is released by Windows. Never truncate or read a foreign lock file.
fn lock_stream_presets(root:&str)->io::Result<std::fs::File>{
    let path=format!(r"{}\vrfusion_stream_presets.lock",root);
    let regular_empty=|meta:&std::fs::Metadata|{
        let redirected=meta.file_type().is_symlink();
        #[cfg(windows)]
        let redirected=redirected||{use std::os::windows::fs::MetadataExt;meta.file_attributes()&0x400!=0};
        !redirected&&meta.is_file()&&meta.len()==0
    };
    match std::fs::symlink_metadata(&path){
        Ok(meta) if !regular_empty(&meta)=>return Err(invalid_config()),
        Ok(_)=>{},Err(err) if err.kind()==io::ErrorKind::NotFound=>{},Err(err)=>return Err(err),
    }
    let file=std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    if !regular_empty(&file.metadata()?){return Err(invalid_config());}
    file.try_lock().map_err(|_|io::Error::other("video preset file is busy"))?;
    Ok(file)
}
fn write_config(root:&str,kind:ConfigKind,payload:&str)->io::Result<()> {
    let job=if kind==ConfigKind::Presets{Some(crate::stream_presets::Set::parse_job(payload).ok_or_else(invalid_config)?)}else{None};
    let replacement;
    let payload=if let Some((_,next))=job{replacement=next.encode();replacement.as_str()}else{payload};
    config_schema::canonical(kind,payload,true).ok_or_else(invalid_config)?;
    let _preset_lock=if job.is_some(){Some(lock_stream_presets(root)?)}else{None};
    let path=config_path(root,kind);
    let previous=read_existing(&path)?;
    if let Some(ref text)=previous {config_schema::canonical(kind,text,true).ok_or_else(invalid_config)?;}
    // The panel may have been open while a second instance edited a different
    // slot. Reject a stale logical set before touching the durable file.
    if let Some((expected,_))=job{
        let actual=match previous.as_deref(){None=>Default::default(),Some(text)=>crate::stream_presets::Set::parse(text).ok_or_else(invalid_config)?};
        if actual!=expected{return Err(invalid_config());}
    }
    // Detect ordinary competing edits before each atomic rename attempt.
    // The final compare+rename is not a hostile external path-race guarantee.
    write_file_atomic_checked(&path,payload,||{
        if read_existing(&path)?!=previous {return Err(invalid_config());}
        Ok(())
    })
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Completion { pub(super) kind: ConfigKind, pub(super) ticket: u64, pub(super) success: bool }
struct Job { kind: ConfigKind, ticket: u64, payload: String }
#[derive(Default)]
struct Mailbox {
    pending: [Option<Job>; ConfigKind::COUNT], latest: [u64; ConfigKind::COUNT], finished: [u64; ConfigKind::COUNT],
    completions: [Option<Completion>; ConfigKind::COUNT], sequence: u64, closing: bool,
}

// On unexpected exit, fail every latest unfinished ticket (including a
// queued replacement). No ticket can remain pending or imply durable success.
struct WriterExit(Arc<(Mutex<Mailbox>, Condvar)>);
impl Drop for WriterExit {
    fn drop(&mut self) {
        let mut state = lock_unpoisoned(&self.0.0);
        state.closing = true;
        for kind in [ConfigKind::Ui, ConfigKind::Stream, ConfigKind::Window, ConfigKind::Presets] {
            let i = kind.index();
            state.pending[i] = None;
            let ticket = state.latest[i];
            if state.finished[i] != ticket {
                state.finished[i] = ticket;
                state.completions[i] = Some(Completion { kind, ticket, success: false });
            }
        }
        self.0.1.notify_all();
    }
}

/// One writer, four bounded latest-value slots. No state/UI lock is shared
/// with this worker. Old in-flight writes finish before newer ones of the same kind.
pub(super) struct ConfigWriter {
    shared: Arc<(Mutex<Mailbox>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}
impl ConfigWriter {
    pub(super) fn new(root: String) -> io::Result<Self> {
        Self::with_sink(move |kind, payload| write_config(&root,kind,payload))
    }
    fn with_sink(mut sink: impl FnMut(ConfigKind, &str) -> io::Result<()> + Send + 'static) -> io::Result<Self> {
        let shared = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let worker = Arc::clone(&shared);
        let handle = thread::Builder::new().name("vrfusion-config-writer".into()).spawn(move || {
            let _exit = WriterExit(Arc::clone(&worker));
            loop {
                let job = {
                    let (lock, cond) = &*worker;
                    let mut state = lock_unpoisoned(lock);
                    loop {
                        if let Some(index) = state.pending.iter().enumerate().filter_map(|(i,j)| j.as_ref().map(|j|(i,j.ticket))).min_by_key(|(_,ticket)|*ticket).map(|(i,_)|i) {
                            break state.pending[index].take().unwrap();
                        }
                        if state.closing { return; }
                        state = cond.wait(state).unwrap_or_else(|e| e.into_inner());
                    }
                };
                let success = sink(job.kind, &job.payload).is_ok(); // no lock held during I/O
                let mut state = lock_unpoisoned(&worker.0);
                let index = job.kind.index();
                if state.latest[index] == job.ticket {
                    state.finished[index] = job.ticket;
                    state.completions[index] = Some(Completion {kind:job.kind,ticket:job.ticket,success});
                    if state.closing && !success { eprintln!("VRFusion: final {:?} configuration write failed",job.kind); }
                }
            }
        })?;
        Ok(Self { shared, handle: Some(handle) })
    }
    pub(super) fn submit(&self, kind: ConfigKind, payload: String) -> Option<u64> {
        let mut state = lock_unpoisoned(&self.shared.0);
        if state.closing { return None; }
        let ticket = state.sequence.checked_add(1)?;
        state.sequence = ticket;
        let index = kind.index();
        state.latest[index] = ticket;
        state.completions[index] = None;
        state.pending[index] = Some(Job {kind,ticket,payload});
        self.shared.1.notify_one();
        Some(ticket)
    }
    pub(super) fn is_pending(&self, kind: ConfigKind) -> bool {
        let state = lock_unpoisoned(&self.shared.0);
        let i=kind.index(); state.latest[i]!=state.finished[i]
    }
    pub(super) fn is_latest(&self, kind: ConfigKind, ticket: u64) -> bool {
        lock_unpoisoned(&self.shared.0).latest[kind.index()] == ticket
    }
    pub(super) fn completions(&self) -> [Option<Completion>;ConfigKind::COUNT] {
        std::mem::take(&mut lock_unpoisoned(&self.shared.0).completions)
    }
    pub(super) fn finish(&mut self) {
        { let mut state=lock_unpoisoned(&self.shared.0); state.closing=true; self.shared.1.notify_one(); }
        if let Some(handle)=self.handle.take() {
            if handle.join().is_err() { eprintln!("VRFusion: configuration writer terminated unexpectedly"); }
            for done in lock_unpoisoned(&self.shared.0).completions.iter().flatten() {
                if !done.success { eprintln!("VRFusion: final {:?} configuration write not confirmed",done.kind); }
            }
        }
    }
}
impl Drop for ConfigWriter { fn drop(&mut self) { self.finish(); } }

/// Only an exact, successful durable acknowledgement can consume a start intent.
pub(super) fn resolve_start<T>(intent: &mut Option<(u64,T)>, completion: Completion) -> Option<T> {
    if completion.kind != ConfigKind::Stream || !intent.as_ref().is_some_and(|(ticket,_)|*ticket==completion.ticket) { return None; }
    let (_, payload)=intent.take().unwrap();
    completion.success.then_some(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    #[test]
    fn incompatible_configuration_is_preserved_instead_of_downgraded() {
        let dir=std::env::temp_dir().join(format!("vrfusion-schema-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        let root=dir.to_str().unwrap();
        let ui=dir.join("vrfusion_ui_cfg.json");
        let stream=dir.join("vrfusion_stream_cfg.json");
        let ui_future=r#"{"schema_version":2,"ipd_mm":77,"future_setting":10}"#;
        let stream_future=r#"{"schema_version":2,"codec":"hevc","fps":90,"bitrate_mbps":70}"#;
        std::fs::write(&ui,ui_future).unwrap();
        std::fs::write(&stream,stream_future).unwrap();
        let mut state=AppState::default();
        load_ui_cfg(root,&mut state);
        load_stream_cfg(root,&mut state);
        let mut writer=ConfigWriter::new(root.to_owned()).unwrap();
        writer.submit(ConfigKind::Ui,ui_json(&state)).unwrap();
        writer.submit(ConfigKind::Stream,stream_json("h264",20,60.0).unwrap()).unwrap();
        writer.finish();
        let done=writer.completions();
        let ui_after=std::fs::read_to_string(&ui).unwrap();
        let stream_after=std::fs::read_to_string(&stream).unwrap();
        std::fs::remove_file(ui).unwrap();
        std::fs::remove_file(stream).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(state.ipd_mm,AppState::default().ipd_mm);
        assert_eq!(state.video_codec,AppState::default().video_codec);
        assert_eq!(ui_after,ui_future);
        assert_eq!(stream_after,stream_future);
        assert!(!done[0].unwrap().success && !done[1].unwrap().success);
    }

    #[test]
    fn config_migration_preserves_bad_or_unknown_objects_and_supports_legacy() {
        let dir=std::env::temp_dir().join(format!("vrfusion-schema-migrate-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        let root=dir.to_str().unwrap();
        let path=dir.join("vrfusion_stream_cfg.json");
        let next=stream_json("hevc",50,90.0).unwrap();
        for bad in [r#"{"fps":60,"fps":90}"#,r#"{"fps":60,"new_setting":1}"#,
                    r#"{"fps":60"#,r#"{"fps":1e309}"#,r#"{"schema_version":2}"#] {
            std::fs::write(&path,bad).unwrap();
            assert!(write_config(root,ConfigKind::Stream,&next).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(),bad);
        }
        let legacy=format!("{}{}",char::from_u32(0xfeff).unwrap(),r#"{"codec":"h264","fps":60,"bitrate_mbps":20}"#);
        std::fs::write(&path,legacy).unwrap();
        assert!(read_config(root,ConfigKind::Stream).is_some());
        write_config(root,ConfigKind::Stream,&next).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(),next);
        assert!(next.contains("\"schema_version\":1"));
        // An intervening ordinary edit must not be overwritten by the staged job.
        let foreign=r#"{"schema_version":2,"fps":72}"#;
        let path_string=path.to_str().unwrap();
        assert!(write_file_atomic_checked(path_string,&next,||{
            std::fs::write(&path,foreign)?;
            if std::fs::read_to_string(&path)?!=next {return Err(invalid_config());}
            Ok(())
        }).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(),foreign);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(),1);
        std::fs::remove_file(path).unwrap();std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn stream_preset_file_is_independent_and_preserves_invalid_existing_data(){
        let dir=std::env::temp_dir().join(format!("vrfusion-presets-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();let root=dir.to_str().unwrap();
        let path=dir.join("vrfusion_stream_presets.json");let stream=dir.join("vrfusion_stream_cfg.json");
        let active=stream_json("h264",25,60.).unwrap();std::fs::write(&stream,&active).unwrap();
        let payload="{\"schema_version\":1,\"slot1\":\"hevc,50,59940\",\"slot2\":\"\",\"slot3\":\"\"}";
        assert_eq!(load_stream_presets(root),Ok(Default::default()));
        let set=crate::stream_presets::Set::parse(payload).unwrap();
        let mut writer=ConfigWriter::new(root.to_owned()).unwrap();let ticket=writer.submit(ConfigKind::Presets,crate::stream_presets::Set::default().write_job(set)).unwrap();writer.finish();
        assert_eq!(writer.completions()[ConfigKind::Presets.index()],Some(Completion{kind:ConfigKind::Presets,ticket,success:true}));
        assert_eq!(load_stream_presets(root).unwrap().encode(),crate::stream_presets::Set::parse(payload).unwrap().encode());
        assert_eq!(std::fs::read_to_string(&stream).unwrap(),active);
        // A second editor changes slot 2 after the first editor loaded an
        // empty set. Its write must not erase the first durable slot.
        let other=crate::stream_presets::Set::parse(&payload.replace("hevc,50,59940","").replace("\"slot2\":\"\"","\"slot2\":\"h264,25,60000\"")).unwrap();
        let mut stale=ConfigWriter::new(root.to_owned()).unwrap();let stale_ticket=stale.submit(ConfigKind::Presets,crate::stream_presets::Set::default().write_job(other)).unwrap();stale.finish();
        assert_eq!(stale.completions()[ConfigKind::Presets.index()],Some(Completion{kind:ConfigKind::Presets,ticket:stale_ticket,success:false}));
        assert_eq!(load_stream_presets(root),Ok(set));
        let held=lock_stream_presets(root).unwrap();
        assert!(write_config(root,ConfigKind::Presets,&set.write_job(other)).is_err());
        assert_eq!(load_stream_presets(root),Ok(set));drop(held);
        write_config(root,ConfigKind::Presets,&set.write_job(other)).unwrap();assert_eq!(load_stream_presets(root),Ok(other));
        let future=payload.replace("\"schema_version\":1","\"schema_version\":2");std::fs::write(&path,&future).unwrap();
        assert!(load_stream_presets(root).is_err());assert!(write_config(root,ConfigKind::Presets,&other.write_job(set)).is_err());assert_eq!(std::fs::read_to_string(&path).unwrap(),future);
        let lock=dir.join("vrfusion_stream_presets.lock");
        assert_eq!(std::fs::metadata(&lock).unwrap().len(),0);
        std::fs::remove_file(path).unwrap();std::fs::remove_file(stream).unwrap();std::fs::remove_file(lock).unwrap();std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn exponential_retry_is_bounded_and_resets() {
        let start = Instant::now();
        let mut retry = SaveRetry::default();
        for delay in [400,800,1600,3200,6400,12800,25600,30000,30000] {
            retry.record(false,start);
            assert!(!retry.ready(start+Duration::from_millis(delay-1)));
            assert!(retry.ready(start+Duration::from_millis(delay)));
        }
        retry.record(true,start);
        assert!(retry.ready(start));
        retry.record(false,start);
        assert!(retry.ready(start+Duration::from_millis(400)));
    }

    #[test]
    fn panic_guard_rejects_all_unfinished_latest_tickets() {
        let (entered_tx,entered_rx)=mpsc::channel();
        let (release_tx,release_rx)=mpsc::channel();
        let mut writer=ConfigWriter::with_sink(move |_,_| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
            panic!("synthetic writer failure");
        }).unwrap();
        let old=writer.submit(ConfigKind::Stream,"old".into()).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let latest=writer.submit(ConfigKind::Stream,"latest".into()).unwrap();
        let ui=writer.submit(ConfigKind::Ui,"ui".into()).unwrap();
        let win=writer.submit(ConfigKind::Window,"win".into()).unwrap();
        release_tx.send(()).unwrap();
        writer.finish();
        let done=writer.completions();
        for (kind,ticket) in [(ConfigKind::Ui,ui),(ConfigKind::Stream,latest),(ConfigKind::Window,win)] {
            assert_eq!(done[kind.index()],Some(Completion{kind,ticket,success:false}));
            assert!(!writer.is_pending(kind));
        }
        assert!(!writer.is_latest(ConfigKind::Stream,old));
        let mut start=Some((latest,"start"));
        assert_eq!(resolve_start(&mut start,done[1].unwrap()),None);
        assert!(start.is_none());
        assert!(writer.submit(ConfigKind::Ui,"cannot queue".into()).is_none());
    }

    #[test]
    fn blocked_writer_coalesces_latest_and_drop_flushes_all_kinds() {
        let (entered_tx,entered_rx)=mpsc::channel(); let (release_tx,release_rx)=mpsc::channel();
        let events=Arc::new(Mutex::new(Vec::new())); let seen=Arc::clone(&events);
        let mut writer=ConfigWriter::with_sink(move |kind,payload| {
            if payload=="first" { entered_tx.send(()).unwrap(); release_rx.recv_timeout(Duration::from_secs(3)).unwrap(); }
            lock_unpoisoned(&seen).push((kind,payload.to_owned())); Ok(())
        }).unwrap();
        let first=writer.submit(ConfigKind::Ui,"first".into()).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        writer.submit(ConfigKind::Ui,"obsolete".into()).unwrap();
        let latest=writer.submit(ConfigKind::Ui,"latest".into()).unwrap();
        let stream=writer.submit(ConfigKind::Stream,"profile".into()).unwrap();
        writer.submit(ConfigKind::Window,"window".into()).unwrap();
        assert!(writer.is_pending(ConfigKind::Ui)); assert!(!writer.is_latest(ConfigKind::Ui,first));
        release_tx.send(()).unwrap(); writer.finish();
        assert_eq!(*lock_unpoisoned(&events),vec![(ConfigKind::Ui,"first".into()),(ConfigKind::Ui,"latest".into()),(ConfigKind::Stream,"profile".into()),(ConfigKind::Window,"window".into())]);
        let results=writer.completions(); assert_eq!(results[0].unwrap().ticket,latest); assert_eq!(results[1].unwrap().ticket,stream);
        assert!(results.into_iter().flatten().all(|c|c.success)); assert!(!writer.is_pending(ConfigKind::Ui));
        assert!(writer.submit(ConfigKind::Ui,"closed".into()).is_none());
    }
    #[test]
    fn drop_drains_final_snapshot() {
        let seen=Arc::new(Mutex::new(Vec::new())); let sink=Arc::clone(&seen);
        {
            let writer=ConfigWriter::with_sink(move |kind,payload| {
                lock_unpoisoned(&sink).push((kind,payload.to_owned())); Ok(())
            }).unwrap();
            writer.submit(ConfigKind::Ui,"final-ui".into()).unwrap();
            writer.submit(ConfigKind::Stream,"final-stream".into()).unwrap();
            writer.submit(ConfigKind::Window,"final-window".into()).unwrap();
        }
        assert_eq!(*lock_unpoisoned(&seen),vec![(ConfigKind::Ui,"final-ui".into()),(ConfigKind::Stream,"final-stream".into()),(ConfigKind::Window,"final-window".into())]);
    }
    #[test]
    fn stale_failed_or_cancelled_start_never_launches() {
        let mut intent=Some((2,"new profile"));
        let done=|ticket,success|Completion{kind:ConfigKind::Stream,ticket,success};
        assert_eq!(resolve_start(&mut intent,done(1,true)),None);
        assert_eq!(resolve_start(&mut intent,done(2,false)),None); assert!(intent.is_none());
        intent=Some((3,"exact")); assert_eq!(resolve_start(&mut intent,done(3,true)),Some("exact"));
        assert_eq!(resolve_start(&mut intent,done(3,true)),None);
        intent=Some((4,"cancelled")); let _=intent.take(); assert_eq!(resolve_start(&mut intent,done(4,true)),None);
    }
    #[test]
    fn latest_write_failure_is_reported_without_losing_other_kind() {
        let mut writer=ConfigWriter::with_sink(|kind,_| if kind==ConfigKind::Stream {Err(io::Error::other("fixture"))} else {Ok(())}).unwrap();
        let ticket=writer.submit(ConfigKind::Stream,"bad".into()).unwrap();
        writer.submit(ConfigKind::Ui,"good".into()).unwrap(); writer.finish(); let done=writer.completions();
        assert_eq!(done[1],Some(Completion{kind:ConfigKind::Stream,ticket,success:false})); assert!(done[0].unwrap().success);
    }
}
