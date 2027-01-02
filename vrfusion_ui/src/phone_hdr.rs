//! Capability discovery from the selected phone, independent of the driver's last-known IP.
use std::{
    collections::{BTreeSet, HashSet},
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, mpsc::{self, Receiver, TryRecvError}},
    thread,
    time::{Duration, Instant, SystemTime},
};

use crate::PHONE_PORT;
use crate::decoder_activity::DecoderActivity;
const QUERY_TIMEOUT: Duration = Duration::from_millis(350);
const TCP_POLL_BUDGET: Duration = Duration::from_millis(1050);
const TCP_IDLE_LIMIT: Duration = Duration::from_millis(1750);
const TCP_LIFETIME_LIMIT: Duration = Duration::from_secs(28);
const POLL_INTERVAL: Duration = Duration::from_millis(1200);
const IDLE_USB_POLL_INTERVAL: Duration = Duration::from_secs(12);
const IDLE_USB_MAX_BACKOFF: Duration = Duration::from_secs(48);
const SAMPLE_TTL: Duration = Duration::from_secs(3);
const IDLE_CAPS_TTL: Duration = Duration::from_secs(45);
const ADB_TIMEOUT: Duration = Duration::from_millis(1800);
const DOVI_INSPECT_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DecoderCapability {
    pub(crate) supported: Option<bool>,
    pub(crate) advertised_max_millifps: Option<u64>,
}

// Software support advertised only by an exact negotiated GET_STAT.
// This is never proof of live decoder, hardware, permission or mic readiness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExtensionCaps {
    mask: u32,
    requested: Instant,
    received: Instant,
}
impl ExtensionCaps {
    fn parse(text: &str, requested: Instant, received: Instant) -> Option<Self> {
        if received.checked_duration_since(requested)? > TCP_POLL_BUDGET { return None; }
        let mut raw=None;
        for pair in text.trim_end_matches(['\r','\n']).strip_prefix("STAT:")?.split(';') {
            if pair=="EXT_CAPS_V1" { return None; }
            if let Some(("EXT_CAPS_V1",value))=pair.split_once('=') {
                if raw.replace(value).is_some() { return None; }
            }
        }
        let raw=raw?;
        if raw.is_empty() || raw.len()>10
            || (raw.len()>1 && raw.starts_with('0')) || !raw.bytes().all(|b|b.is_ascii_digit()) {
            return None;
        }
        Some(Self { mask: raw.parse().ok()?, requested, received })
    }
    fn fresh_at(self, now: Instant) -> bool {
        now >= self.received && now.checked_duration_since(self.requested).is_some_and(|age|age<=SAMPLE_TTL)
    }
    fn flags_at(self, now: Instant) -> Option<(bool,bool)> {
        self.fresh_at(now).then_some((self.mask&1!=0,self.mask&2!=0))
    }
}

/// Actual Android rotation-vector source reported by the selected live service.
/// No implication about yaw drift, accuracy, gyro freshness or pose quality.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RotationSource { Game, Fused, Unknown }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RotationSourceSample {
    source: RotationSource,
    requested: Instant,
    received: Instant,
}
impl RotationSourceSample {
    fn parse(text: &str, requested: Instant, received: Instant) -> Option<Self> {
        if received.checked_duration_since(requested)? > TCP_POLL_BUDGET { return None; }
        let mut raw=None;
        for pair in text.trim_end_matches(['\r','\n']).strip_prefix("STAT:")?.split(';') {
            let Some((name,value))=pair.split_once('=') else {
                if pair.trim()=="ROT_SOURCE" { return None; }
                continue;
            };
            if name.trim()=="ROT_SOURCE" {
                if name!="ROT_SOURCE" || raw.replace(value).is_some() { return None; }
            }
        }
        let source=match raw? {
            "GAME"=>RotationSource::Game, "FUSED"=>RotationSource::Fused,
            "UNKNOWN"=>RotationSource::Unknown, _=>return None,
        };
        Some(Self {source,requested,received})
    }
    fn current(self,now:Instant)->Option<RotationSource> {
        (now>=self.received && now.checked_duration_since(self.requested).is_some_and(|age|age<SAMPLE_TTL))
            .then_some(self.source)
    }
}

/// Pseudonymous installation identity is deliberately not printable in debug output.
/// It is profile evidence, not authentication or permission to apply settings.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct InstallId([u8;36]);
impl std::fmt::Debug for InstallId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("InstallId(<redacted>)") }
}
impl InstallId {
    // Internal profile-store key only. Never include in logs or diagnostics.
    pub(crate) fn as_str(&self) -> &str { std::str::from_utf8(&self.0).expect("validated ASCII install ID") }
    fn parse(text: &str, extension: ExtensionCaps) -> Option<Self> {
        if extension.mask & 4 == 0 { return None; }
        let mut raw=None;
        for pair in text.trim_end_matches(['\r','\n']).strip_prefix("STAT:")?.split(';') {
            if pair=="INSTALL_UUID_V1" { return None; }
            if let Some(("INSTALL_UUID_V1",value))=pair.split_once('=') {
                if raw.replace(value).is_some() { return None; }
            }
        }
        let bytes: [u8;36]=raw?.as_bytes().try_into().ok()?;
        if bytes[14]!=b'4' || !matches!(bytes[19],b'8'|b'9'|b'a'|b'b') {return None;}
        for (i,c) in bytes.iter().copied().enumerate() {
            if matches!(i,8|13|18|23) {
                if c!=b'-' { return None; }
            } else if !matches!(c,b'0'..=b'9'|b'a'..=b'f') { return None; }
        }
        Some(Self(bytes))
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Capabilities {
    hdr_types: Option<BTreeSet<u32>>,
    main10: Option<bool>,
    pub(crate) hdr10plus_decode: Option<bool>,
    pub(crate) hdr10plus_au: Option<bool>,
    pub(crate) audio_duplex: Option<bool>,
    pub(crate) dv_hw_decode: Option<bool>,
    pub(crate) dv_stream_decode: Option<bool>,
    pub(crate) dovi_p81_decode: Option<bool>,
    pub(crate) dovi_p81_max_millifps: Option<u64>,
    pub(crate) dovi_p81_au: Option<bool>,
    pub(crate) dovi_p81_requested: Option<bool>,
    pub(crate) dovi_p81_active: Option<bool>,
    pub(crate) decoder_activity:Option<DecoderActivity>,
    extension_caps:Option<ExtensionCaps>,
    rotation_source:Option<RotationSourceSample>,
    pub(crate) control_trip:Option<crate::phone_control_trip::Trip>,
    install_id:Option<InstallId>,
    pub(crate) display_millihz: Option<u64>,
    pub(crate) display_max_millihz: Option<u64>,
    pub(crate) display_dimensions: Option<(u32, u32)>,
    pub(crate) power_save: Option<bool>,
    pub(crate) h264: DecoderCapability,
    pub(crate) hevc: DecoderCapability,
    pub(crate) h264_4k: DecoderCapability,
    pub(crate) hevc_4k: DecoderCapability,
}

impl Capabilities {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let body = text.trim().strip_prefix("STAT:")?;
        // Single pass over KEY=VALUE pairs; duplicate keys become ambiguous (None).
        #[inline]
        fn set_once<'a>(slot: &mut Option<Option<&'a str>>, value: &'a str) {
            *slot = Some(if slot.is_some() { None } else { Some(value) });
        }
        let mut hdr_raw = None;
        let mut main10_raw = None;
        let mut hdr10plus_decode_raw = None;
        let mut hdr10plus_au_raw = None;
        let mut audio_duplex_raw = None;
        let mut dv_hw_raw = None;
        let mut dv_stream_raw = None;
        let mut dovi_decode_raw = None;
        let mut dovi_max_fps_raw = None;
        let mut dovi_au_raw = None;
        let mut dovi_req_raw = None;
        let mut dovi_active_raw = None;
        let mut disp_hz_raw = None;
        let mut disp_max_hz_raw = None;
        let mut disp_w_raw = None;
        let mut disp_h_raw = None;
        let mut power_save_raw = None;
        let mut h264_raw = None;
        let mut h264_fps_raw = None;
        let mut hevc_raw = None;
        let mut hevc_fps_raw = None;
        let mut h264_4k_raw = None;
        let mut h264_4k_fps_raw = None;
        let mut hevc_4k_raw = None;
        let mut hevc_4k_fps_raw = None;
        for pair in body.split(';') {
            let Some((name, value)) = pair.split_once('=') else { continue };
            match name {
                "HDR_TYPES" => set_once(&mut hdr_raw, value),
                "HEVC_MAIN10" => set_once(&mut main10_raw, value),
                "HDR10PLUS_DECODE" => set_once(&mut hdr10plus_decode_raw, value),
                "HDR10PLUS_AU" => set_once(&mut hdr10plus_au_raw, value),
                "AUDIO_DUPLEX" => set_once(&mut audio_duplex_raw, value),
                "DV_HW_DECODE" => set_once(&mut dv_hw_raw, value),
                "DV_2160X1080_DECODE" => set_once(&mut dv_stream_raw, value),
                "DOVI_P81_DECODE" => set_once(&mut dovi_decode_raw, value),
                "DOVI_P81_MAX_FPS" => set_once(&mut dovi_max_fps_raw, value),
                "DOVI_P81_AU" => set_once(&mut dovi_au_raw, value),
                "DOVI_P81_REQUESTED" => set_once(&mut dovi_req_raw, value),
                "DOVI_P81_ACTIVE" => set_once(&mut dovi_active_raw, value),
                "DISPLAY_HZ" => set_once(&mut disp_hz_raw, value),
                "DISPLAY_MAX_HZ" => set_once(&mut disp_max_hz_raw, value),
                "DISPLAY_WIDTH" => set_once(&mut disp_w_raw, value),
                "DISPLAY_HEIGHT" => set_once(&mut disp_h_raw, value),
                "POWER_SAVE" => set_once(&mut power_save_raw, value),
                "H264_DECODE" => set_once(&mut h264_raw, value),
                "H264_2160X1080_MAX_FPS" => set_once(&mut h264_fps_raw, value),
                "HEVC_DECODE" => set_once(&mut hevc_raw, value),
                "HEVC_2160X1080_MAX_FPS" => set_once(&mut hevc_fps_raw, value),
                "H264_4K_DECODE" => set_once(&mut h264_4k_raw, value),
                "H264_4K_MAX_FPS" => set_once(&mut h264_4k_fps_raw, value),
                "HEVC_4K_DECODE" => set_once(&mut hevc_4k_raw, value),
                "HEVC_4K_MAX_FPS" => set_once(&mut hevc_4k_fps_raw, value),
                _ => {}
            }
        }
        let parse_flag = |slot: Option<Option<&str>>| match slot.flatten()? { "0" => Some(false), "1" => Some(true), _ => None };
        let parse_rate = |slot: Option<Option<&str>>| {
            let hz: f64 = slot.flatten()?.parse().ok()?;
            // No display-mode list. Reject absent, nonfinite or zero values and
            // impossible overflow; preserve fractional rates to millihertz.
            let milli = (hz * 1000.0).round();
            (milli.is_finite() && milli >= 1.0 && milli < u64::MAX as f64).then_some(milli as u64)
        };
        let parse_dimension = |slot: Option<Option<&str>>| {
            let raw = slot.flatten()?;
            // Same physical-dimension sanity bounds and decimal syntax as launcher.
            if raw.is_empty() || raw.len() > 5 || raw.starts_with('0') || !raw.bytes().all(|b| b.is_ascii_digit()) { return None; }
            raw.parse::<u32>().ok().filter(|v| (4..=16384).contains(v))
        };
        let decoder = |flag: Option<Option<&str>>, rate: Option<Option<&str>>| {
            let supported = parse_flag(flag);
            let advertised_max_millifps = if supported == Some(true) { parse_rate(rate) } else { None };
            DecoderCapability { supported, advertised_max_millifps }
        };
        let hdr_types = hdr_raw.flatten().and_then(|value| {
            if value.is_empty() { return Some(BTreeSet::new()); }
            value.split(',').map(|s| s.parse::<u32>().ok().filter(|n| *n > 0)).collect()
        });
        Some(Self {
            hdr_types,
            main10: parse_flag(main10_raw),
            hdr10plus_decode: parse_flag(hdr10plus_decode_raw),
            hdr10plus_au: parse_flag(hdr10plus_au_raw),
            audio_duplex: parse_flag(audio_duplex_raw),
            dv_hw_decode: parse_flag(dv_hw_raw),
            dv_stream_decode: parse_flag(dv_stream_raw),
            dovi_p81_decode: parse_flag(dovi_decode_raw),
            dovi_p81_max_millifps: parse_rate(dovi_max_fps_raw),
            dovi_p81_au: parse_flag(dovi_au_raw),
            dovi_p81_requested: parse_flag(dovi_req_raw),
            dovi_p81_active: parse_flag(dovi_active_raw),
            decoder_activity:None,
            extension_caps:None,
            rotation_source:None,
            control_trip:None,
            install_id:None,
            display_millihz: parse_rate(disp_hz_raw),
            display_max_millihz: parse_rate(disp_max_hz_raw),
            display_dimensions: parse_dimension(disp_w_raw).zip(parse_dimension(disp_h_raw)),
            power_save: parse_flag(power_save_raw),
            h264: decoder(h264_raw, h264_fps_raw),
            hevc: decoder(hevc_raw, hevc_fps_raw),
            h264_4k: decoder(h264_4k_raw, h264_4k_fps_raw),
            hevc_4k: decoder(hevc_4k_raw, hevc_4k_fps_raw),
        })
    }

    fn parse_modern(text:&str,request:Instant,received:Instant)->Option<Self>{
        let mut caps=Self::parse(text)?;
        caps.decoder_activity=DecoderActivity::parse_modern(text,request,received);
        caps.extension_caps=ExtensionCaps::parse(text,request,received);
        caps.rotation_source=RotationSourceSample::parse(text,request,received);
        caps.install_id=caps.extension_caps.and_then(|extension|InstallId::parse(text,extension));
        // Only a recognized modern negotiated GET_STAT, never discovery/legacy fallback.
        // This duration uses the PC monotonic clock on both ends of the command.
        if caps.extension_caps.is_some() && caps.hdr_types_known() && caps.main10_known(){
            caps.control_trip=crate::phone_control_trip::Trip::new(request,received);
        }
        Some(caps)
    }

    pub(crate) fn rotation_source_after(&self,now:Instant,not_before:Instant)->Option<RotationSource> {
        let sample=self.rotation_source?;
        (sample.requested>=not_before).then_some(())?;
        sample.current(now)
    }
    #[cfg(test)]
    fn rotation_source_at(&self,now:Instant)->Option<RotationSource> {
        self.rotation_source_after(now,self.rotation_source?.requested)
    }

    pub(crate) fn extension_flags_at(&self, now: Instant) -> Option<(bool,bool)> {
        self.extension_caps?.flags_at(now)
    }

    /// Only for a later explicit same-pair profile decision; never from retained or idle data.
    /// A fresher selected-peer poll is needed before confirmation/application, not an auth proof.
    #[allow(dead_code)] // integration in the next bounded profile-store phase
    pub(crate) fn install_id_at(&self, now: Instant) -> Option<InstallId> {
        self.extension_caps?.fresh_at(now).then_some(self.install_id?)
    }

    /// Exact request-derived expiry; never lengthen it when handing work to another thread.
    pub(crate) fn install_evidence_at(&self, now: Instant) -> Option<(InstallId, Instant)> {
        let extension = self.extension_caps?;
        let id = self.install_id_at(now)?;
        Some((id, extension.requested.checked_add(SAMPLE_TTL)?))
    }

    /// One square eye within the physical side-by-side display and fixed
    /// 2160×1080 transport. This is a recommended ceiling, not runtime proof.
    pub(crate) fn recommended_eye_ceiling(&self) -> Option<u32> {
        let (width, height) = self.display_dimensions?;
        let square = 2 * (1080_u32.min(width.max(height) / 2).min(width.min(height)) / 2);
        (square > 0).then_some(square)
    }

    pub(crate) fn display_reduced_in_power_save(&self) -> bool {
        // Avoid displaying a warning for tiny nominal/timing rounding differences.
        self.power_save == Some(true) && matches!((self.display_millihz, self.display_max_millihz),
            (Some(current), Some(maximum)) if maximum.saturating_sub(current) > 100)
    }

    pub(crate) fn hdr_types_known(&self) -> bool { self.hdr_types.is_some() }

    pub(crate) fn supports_hdr_type(&self, n: u32) -> bool {
        self.hdr_types.as_ref().is_some_and(|types| types.contains(&n))
    }

    pub(crate) fn supports_mode(&self, mode: &str) -> bool {
        match mode {
            // Optional new telemetry: explicit hardware decoder negatives block;
            // older services without these fields retain SDR compatibility assumptions.
            "h264" => self.h264.supported != Some(false),
            "hevc" => self.hevc.supported != Some(false),
            // Main10 is separately queried (Main SDR can be false).
            "hevc10" => self.main10 == Some(true),
            "hevc_hdr10" => self.supports_mode("hevc10") && self.supports_hdr_type(2),
            "hevc_hlg" => self.supports_mode("hevc10") && self.supports_hdr_type(3),
            "hevc_hdr10plus" => self.supports_mode("hevc10") && self.supports_hdr_type(4) && self.hdr10plus_decode == Some(true) && self.hdr10plus_au == Some(true),
            _ => false,
        }
    }

    pub(crate) fn main10_known(&self) -> bool { self.main10.is_some() }
}

pub(crate) fn mode_available(caps: Option<&Capabilities>, mode: &str) -> bool {
    caps.map_or(matches!(mode, "h264" | "hevc"), |caps| caps.supports_mode(mode))
}

/// One of the experimental helpers must be present in this installation. The launcher
/// independently checks the native capability handshake or Python/NumPy, encoder
/// availability and live phone intent; never execute helpers while drawing the UI.
pub(crate) fn hdr10plus_helper_present(root: &Path) -> bool {
    root.join("tools").join("hdr10plus").join("stream.py").is_file() ||
        root.join("tools").join("native_nvenc").join("vrfusion_gpu_consumer.exe").is_file()
}

pub(crate) fn mode_available_with_helper(caps: Option<&Capabilities>, mode: &str, helper_present: bool) -> bool {
    mode_available(caps, mode) && (mode != "hevc_hdr10plus" || helper_present)
}

/// Distinguish the two independent phone checks and prerequisites. A generic
/// DV decoder or display cannot prove support for the exact single-layer P8.1
/// profile/level/size/rate used by this stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DolbyP81Checks {
    pub(crate) display: Option<bool>,
    pub(crate) exact_decoder_rate: Option<bool>,
    pub(crate) protocol: Option<bool>,
    pub(crate) accepted_intent: Option<bool>,
    pub(crate) decoder_active: Option<bool>,
    pub(crate) production_helper: Option<bool>,
    pub(crate) requested_millifps: Option<u64>,
    pub(crate) advertised_max_millifps: Option<u64>,
}

impl DolbyP81Checks {
    pub(crate) fn evaluate(caps: Option<&Capabilities>, configured_max: f64, production_helper: Option<bool>) -> Self {
        let mut checks = Self { production_helper, ..Self::default() };
        let Some(caps) = caps else { return checks; };
        checks.display = caps.hdr_types.as_ref().map(|types| types.contains(&1));
        checks.protocol = caps.dovi_p81_au;
        checks.accepted_intent = caps.dovi_p81_requested;
        checks.decoder_active = caps.dovi_p81_active;
        // 120 is the actual current SteamVR source ceiling, not a display whitelist.
        let configured_milli = (configured_max * 1000.0).round();
        if configured_milli.is_finite() && configured_milli >= 1000.0 {
            checks.requested_millifps = caps.display_millihz.map(|hz| hz.min(120_000).min(configured_milli as u64));
        }
        if caps.dovi_p81_decode == Some(true) {
            checks.advertised_max_millifps = caps.dovi_p81_max_millifps;
        }
        checks.exact_decoder_rate = if caps.dv_hw_decode == Some(false) || caps.dv_stream_decode == Some(false) || caps.dovi_p81_decode == Some(false) {
            Some(false)
        } else if caps.dovi_p81_decode == Some(true) {
            checks.requested_millifps.zip(checks.advertised_max_millifps).map(|(rate, max)| rate <= max)
        } else { None };
        checks
    }

    /// The ACK describes current negotiated intent, not eligibility before start;
    /// the launcher must separately require a new valid ACK and exact dvvC.
    pub(crate) fn phone_eligible(self) -> bool {
        self.display == Some(true) && self.exact_decoder_rate == Some(true) && self.protocol == Some(true)
    }

    pub(crate) fn positively_eligible(self) -> bool {
        self.phone_eligible() && self.production_helper == Some(true)
    }
}

/// Keep the P8.1 selection gate separate from generic HDR helper presence.
pub(crate) fn mode_available_with_dovi(caps: Option<&Capabilities>, mode: &str, hdr10plus_helper: bool, dovi: DolbyP81Checks) -> bool {
    if mode == "hevc_dovi_p81" { dovi.positively_eligible() }
    else { mode_available_with_helper(caps, mode, hdr10plus_helper) }
}

const DOVI_CAP_TIMEOUT: Duration = Duration::from_secs(5);
const DOVI_CAP_INTERVAL: Duration = Duration::from_secs(45);
const DOVI_CAP_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Eq, PartialEq)]
struct DoviHelperFiles {
    exe: PathBuf,
    dll: PathBuf,
    exe_modified: SystemTime,
    dll_modified: SystemTime,
    exe_len: u64,
    dll_len: u64,
}

impl DoviHelperFiles {
    fn inspect(root: &Path) -> Option<Self> {
        let folder = root.join("tools").join("native_nvenc");
        let exe = folder.join("vrfusion_gpu_consumer.exe");
        let dll = folder.join("vrfusion_dovi_live.dll");
        // Both actual production artifacts are required; a generic native helper
        // or an offline proof alone must not trigger the capability query.
        let exe_meta = std::fs::symlink_metadata(&exe).ok()?;
        let dll_meta = std::fs::symlink_metadata(&dll).ok()?;
        if !exe_meta.is_file() || !dll_meta.is_file() || exe_meta.len() == 0 || dll_meta.len() == 0 { return None; }
        Some(Self { exe, dll, exe_modified: exe_meta.modified().ok()?, dll_modified: dll_meta.modified().ok()?,
            exe_len: exe_meta.len(), dll_len: dll_meta.len() })
    }
}

fn parse_dovi_helper_cap(response: &str) -> bool {
    let mut lines = response.lines();
    lines.next() == Some("GPU_NATIVE_DOVI_CAPS:P81=1") && lines.next().is_none()
}

fn query_dovi_helper_cap(files: &DoviHelperFiles) -> Option<bool> {
    // Exact read-only, tested helper capability command; never start an encoder,
    // SteamVR, ADB, or the user's live session here. Timeout and no window.
    let out = crate::run_process_with_timeout(
        &files.exe,
        &["--native-dovi-capabilities"],
        DOVI_CAP_TIMEOUT,
        false,
    ).ok()?;
    if !out.status.success() { return Some(false); }
    if out.stdout.len() > 256 { return Some(false); }
    Some(std::str::from_utf8(&out.stdout).is_ok_and(parse_dovi_helper_cap))
}

type DoviCapReply = (u64, DoviHelperFiles, Instant, Option<bool>);

#[derive(Default)]
pub(crate) struct DoviHelperProbe {
    files: Option<DoviHelperFiles>,
    generation: u64,
    sample: Option<(Instant, Option<bool>)>,
    last_query: Option<Instant>,
    last_inspect: Option<Instant>,
    last_root: Option<PathBuf>,
    pending: Option<Receiver<DoviCapReply>>,
}

impl DoviHelperProbe {
    fn select(&mut self, files: Option<DoviHelperFiles>) {
        if self.files == files { return; }
        self.files = files;
        self.generation = self.generation.wrapping_add(1);
        self.sample = None;
        self.last_query = None;
    }

    fn accept(&mut self, reply: DoviCapReply) {
        let (generation, files, at, result) = reply;
        if self.generation == generation && self.files.as_ref() == Some(&files) {
            self.sample = Some((at, result));
        }
    }

    fn current(&self, now: Instant) -> Option<bool> {
        let (at, result) = self.sample?;
        if now.checked_duration_since(at)? <= DOVI_CAP_TTL { result } else { None }
    }

    fn needs_inspect(&self, root: &Path, now: Instant) -> bool {
        self.last_root.as_deref() != Some(root)
            || self.last_inspect.is_none_or(|t| now.saturating_duration_since(t) >= DOVI_INSPECT_INTERVAL)
    }

    pub(crate) fn tick(&mut self, root: &Path, phone_ready: bool, preview: bool, now: Instant) -> Option<bool> {
        if preview { return None; }
        if self.needs_inspect(root, now) {
            self.last_root = Some(root.to_path_buf());
            self.last_inspect = Some(now);
            self.select(DoviHelperFiles::inspect(root));
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(reply) => { self.pending = None; self.accept(reply); },
                Err(TryRecvError::Disconnected) => { self.pending = None; },
                Err(TryRecvError::Empty) => {},
            }
        }
        let Some(files) = self.files.clone() else { return Some(false); };
        // Only probe when the actual selected phone proves all phone-side gates.
        // A single bounded worker, no blocking refresh or repeated per-frame process.
        if phone_ready && self.pending.is_none() && self.last_query.is_none_or(|last| now.saturating_duration_since(last) >= DOVI_CAP_INTERVAL) {
            let (tx, rx) = mpsc::sync_channel(1);
            let generation = self.generation;
            self.last_query = Some(now);
            if thread::Builder::new().name("vrfusion-dovi-cap".into()).spawn(move || {
                let result = query_dovi_helper_cap(&files);
                let _ = tx.send((generation, files, Instant::now(), result));
            }).is_ok() { self.pending = Some(rx); }
        }
        self.current(now)
    }
}

/// The selected Wi-Fi address is authoritative; the currently confirmed ADB endpoint
/// participates in the key so reconnecting to a new endpoint discards the old sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PhoneKey {
    Wifi { target: String, ip: IpAddr, connected_serial: Option<String> },
    Usb { serial: String },
    UsbLan { serial: String, ip: Ipv4Addr },
}

impl PhoneKey {
    /// Idle discovery only targets private IPv4 endpoints. Exact USB/WLAN
    /// ties its address to the selected current ADB serial.
    pub(crate) fn idle_caps_ip(&self) -> Option<Ipv4Addr> {
        match self {
            Self::Wifi {ip: IpAddr::V4(ip), ..} | Self::UsbLan {ip, ..} if ip.is_private() => Some(*ip),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Cache {
    key: Option<PhoneKey>,
    sample: Option<(Instant, Capabilities)>,
    last_verified: Option<(Instant, Capabilities)>,
    idle: bool,
}

impl Cache {
    fn select(&mut self, key: Option<PhoneKey>) -> bool {
        if self.key == key { return false; }
        self.key = key;
        self.sample = None;
        self.last_verified = None;
        true
    }

    fn update(&mut self, key: PhoneKey, at: Instant, caps: Option<Capabilities>) {
        if self.key.as_ref() == Some(&key) {
            if let Some(caps)=caps.as_ref().filter(|c| c.hdr_types_known() && c.main10_known()) {
                let mut retained=caps.clone();
                // A retained hardware survey is never proof of current negotiated intent or decoder activity.
                retained.dovi_p81_requested=None; retained.dovi_p81_active=None;retained.decoder_activity=None;retained.extension_caps=None;retained.install_id=None;retained.rotation_source=None;retained.control_trip=None;
                self.last_verified=Some((at,retained));
            }
            self.sample = caps.map(|mut caps| {if self.idle{caps.decoder_activity=None;caps.extension_caps=None;caps.install_id=None;caps.rotation_source=None;caps.control_trip=None;} (at, caps)});
        }
    }

    fn retained(&self) -> Option<&Capabilities> {
        self.last_verified.as_ref().map(|(_, caps)| caps)
    }

    fn current(&self, now: Instant) -> Option<&Capabilities> {
        let (at, caps) = self.sample.as_ref()?;
        (now.checked_duration_since(*at)? <= if self.idle { IDLE_CAPS_TTL } else { SAMPLE_TTL }).then_some(caps)
    }
}

// Only one currently selected background query owns a socket. Closing the cloned
// handle cancels its bounded TCP I/O immediately, without skipping ADB cleanup.
#[derive(Default)]
struct ProbeCancel {
    phone: crate::adb_client::Cancel,
    adb: crate::adb_client::Cancel,
}
impl ProbeCancel {
    fn canceled(&self) -> bool { self.phone.canceled() }
    fn attach(&self, stream: &TcpStream) -> Option<()> { self.phone.attach(stream).ok() }
    fn close_socket(&self) { self.phone.close_socket(); }
    fn cancel(&self) { self.phone.cancel(); self.adb.cancel(); }
}

struct LiveTcp {
    stream: TcpStream,
    opened: Instant,
    last_used: Instant,
    commands: usize,
}
#[derive(Default)]
struct PhoneTcp {
    address: Option<SocketAddr>,
    hello_after: Option<Instant>,
    hello_failures: u8,
    live: Option<LiveTcp>,
}
impl PhoneTcp {
    fn close_live(&mut self) {
        if let Some(live) = self.live.take() { let _ = live.stream.shutdown(Shutdown::Both); }
    }
    fn reset(&mut self) {
        self.close_live();
        self.address = None;
        self.hello_after=None;
        self.hello_failures=0;
    }
    fn defer_hello(&mut self, now:Instant, old_stat:bool) {
        self.hello_failures=self.hello_failures.saturating_add(1);
        // Actual old STAT responses merit a longer cooldown. A modern server's
        // temporary refusal or a timeout is not permanent lack of support.
        let secs=if old_stat{60}else{(4u64 << self.hello_failures.saturating_sub(1).min(3)).min(30)};
        self.hello_after=Some(now+Duration::from_secs(secs));
    }
    fn query(&mut self, address: SocketAddr, cancel: &ProbeCancel) -> Option<Capabilities> {
        self.query_at(address,cancel,Instant::now())
    }
    fn query_at(&mut self,address:SocketAddr,cancel:&ProbeCancel,poll_now:Instant)->Option<Capabilities>{
        self.query_at_with_connect(address,cancel,poll_now,connect_checked)
    }
    fn query_at_with_connect(&mut self,address:SocketAddr,cancel:&ProbeCancel,poll_now:Instant,
        mut connect:impl FnMut(SocketAddr,Instant,&ProbeCancel)->Option<TcpStream>)->Option<Capabilities>{
        if self.address != Some(address) {
            self.reset();
            self.address = Some(address);
        }
        let deadline = Instant::now() + TCP_POLL_BUDGET;
        if cancel.canceled() { self.close_live(); return None; }
        let now = Instant::now();
        if self.live.as_ref().is_some_and(|live| {
            now.saturating_duration_since(live.opened) >= TCP_LIFETIME_LIMIT ||
            now.saturating_duration_since(live.last_used) >= TCP_IDLE_LIMIT ||
            live.commands >= 126
        }) { self.close_live(); }
        if let Some(live) = self.live.as_mut() {
            if cancel.attach(&live.stream).is_some() {
                let request=Instant::now();
                if let Some(caps) = command_reply(&mut live.stream,b"GET_STAT\n",deadline,cancel)
                    .and_then(|line| Capabilities::parse_modern(std::str::from_utf8(&line).ok()?,request,Instant::now()))
                {
                    live.last_used=Instant::now();
                    live.commands+=1;
                    return Some(caps);
                }
            }
            self.close_live(); // bounded read-only reconnect after EOF/timeout
        }
        if self.hello_after.is_none_or(|after|poll_now>=after) && !cancel.canceled() {
            let opened=Instant::now();
            let mut old_stat=false;
            let Some(mut stream)=connect(address,deadline,cancel) else {
                // No negotiation took place. A second connect to exactly the
                // same endpoint cannot recover a legacy protocol rejection.
                if !cancel.canceled(){self.defer_hello(poll_now,false);}
                return None;
            };
            let negotiated=(|| {
                let ack=command_reply(&mut stream,b"HELLO_V2\n",deadline,cancel)?;
                if ack!=b"KEEPALIVE" {
                    old_stat=std::str::from_utf8(&ack).ok().and_then(Capabilities::parse)
                        .is_some_and(|caps|caps.hdr_types_known()||caps.main10_known()||caps.display_millihz.is_some());
                    return None;
                }
                let request=Instant::now();
                let line=command_reply(&mut stream,b"GET_STAT\n",deadline,cancel)?;
                let caps=Capabilities::parse_modern(std::str::from_utf8(&line).ok()?,request,Instant::now())?;
                Some(caps)
            })();
            if let Some(caps)=negotiated {
                self.live=Some(LiveTcp { stream,opened,last_used:Instant::now(),commands:2 });
                self.hello_after=None;self.hello_failures=0;
                return Some(caps);
            }
            // Never send a legacy request on a socket that declined negotiation.
            // Bound re-probes even if the single fresh read-only fallback also fails.
            // Explicitly retire the original connected socket before releasing
            // the cancellation handle. A dropped handle alone need not close
            // the underlying connection while another clone still exists.
            let _=stream.shutdown(Shutdown::Both);
            drop(stream);
            cancel.close_socket();
            if cancel.canceled(){return None;}
            self.defer_hello(poll_now,old_stat);
            return query_tcp_connected(connect(address,deadline,cancel)?,deadline,cancel);
        }
        query_tcp_connected(connect(address,deadline,cancel)?,deadline,cancel)
    }
}
impl Drop for PhoneTcp { fn drop(&mut self) { self.close_live(); } }

type ProbeReply = (u64, PhoneKey, Instant, Option<Capabilities>, PhoneTcp);

#[derive(Default)]
pub(crate) struct Probe {
    cache: Cache,
    pending: Option<Receiver<ProbeReply>>,
    pending_cancel: Option<Arc<ProbeCancel>>,
    tcp: PhoneTcp,
    last_query: Option<Instant>,
    idle_failures: u32,
    generation: u64,
}

fn poll_interval_for(key: &PhoneKey, idle: bool, idle_failures: u32) -> Duration {
    if idle && matches!(key, PhoneKey::Usb { .. }) {
        let secs = IDLE_USB_POLL_INTERVAL.as_secs().saturating_mul(1u64 << idle_failures.min(2));
        Duration::from_secs(secs.min(IDLE_USB_MAX_BACKOFF.as_secs()))
    } else {
        POLL_INTERVAL
    }
}

impl Probe {
    pub(crate) fn idle_verified(&self, now: Instant) -> bool { self.cache.idle && self.cache.current(now).is_some() }

    // Read-only, exact current idle observation; retained HDR hints are not
    // consent evidence. The caller captures this existing deadline before
    // the ordinary Start path changes the probe from idle to active.
    pub(crate) fn audio_clock_evidence_deadline(&self,key:&PhoneKey,now:Instant)->Option<Instant>{
        if !self.cache.idle||self.cache.key.as_ref()!=Some(key)||self.temporary_forward_uncertain(){return None;}
        let (received,caps)=self.cache.sample.as_ref()?;
        if caps.audio_duplex!=Some(true)||now.checked_duration_since(*received)? >= IDLE_CAPS_TTL{return None;}
        received.checked_add(IDLE_CAPS_TTL)
    }

    pub(crate) fn last_verified(&self) -> Option<Capabilities> { self.cache.retained().cloned() }

    pub(crate) fn clear_selection(&mut self) {
        self.cache.select(None);
        self.reset_idle_refresh();
    }

    fn pause_transport(&mut self) {
        self.tcp.close_live();
        if let Some(cancel)=&self.pending_cancel { cancel.cancel(); }
    }
    fn invalidate_transport(&mut self) {
        self.tcp.reset();
        if let Some(cancel)=&self.pending_cancel { cancel.cancel(); }
    }
    pub(crate) fn temporary_forward_uncertain(&self) -> bool {
        match self.cache.key.as_ref() {
            Some(PhoneKey::Usb{serial}|PhoneKey::UsbLan{serial,..})=>forward_uncertain(ephemeral_uncertain(),serial),
            _=>false,
        }
    }

    pub(crate) fn reset_idle_refresh(&mut self) {
        self.invalidate_transport();
        self.cache.sample = None;
        self.generation = self.generation.wrapping_add(1);
        self.last_query = None;
        self.idle_failures = 0;
    }

    fn poll_due(&self, key: &PhoneKey, idle: bool, now: Instant) -> bool {
        if idle && self.cache.current(now).is_some() {
            return false;
        }
        if self.pending.is_some() {
            return false;
        }
        let interval = poll_interval_for(key, idle, self.idle_failures);
        self.last_query.is_none_or(|last| now.saturating_duration_since(last) >= interval)
    }

    pub(crate) fn tick_controlled(&mut self, key: Option<PhoneKey>, now: Instant, adb: PathBuf, allow_poll: bool, idle: bool) -> Option<Capabilities> {
        self.tick_controlled_with_spawn(key,now,adb,allow_poll,idle,|job| {
            thread::Builder::new().name("vrfusion-phone-hdr".into()).spawn(job).map(|_| ())
        })
    }

    fn tick_controlled_with_spawn(&mut self, key: Option<PhoneKey>, now: Instant, adb: PathBuf, allow_poll: bool, idle: bool,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>) -> Option<Capabilities> {
        let changed = self.cache.select(key.clone());
        if changed || self.cache.idle != idle {
            self.invalidate_transport();
            self.cache.idle = idle;
            self.cache.sample = None;
            self.last_query = None;
            self.idle_failures = 0;
            self.generation = self.generation.wrapping_add(1);
        }
        if !allow_poll {
            self.pause_transport();
            // Paused status is not evidence that local identity sharing remains enabled.
            if let Some((_,caps))=&mut self.cache.sample { caps.install_id=None;caps.rotation_source=None;caps.control_trip=None; }
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((generation, key, at, caps, mut tcp)) => {
                    self.pending = None;
                    let canceled=self.pending_cancel.take().is_some_and(|c|c.canceled());
                    if generation == self.generation && self.cache.key.as_ref()==Some(&key) {
                        // A suspended poll may return its scheduling history,
                        // but no canceled sample or live handle is published.
                        if canceled || idle || !allow_poll {tcp.close_live();}
                        self.tcp=tcp;
                        if !canceled && allow_poll {
                            if caps.is_some() {
                                self.idle_failures = 0;
                            } else if idle && matches!(key, PhoneKey::Usb { .. }) {
                                self.idle_failures = self.idle_failures.saturating_add(1);
                            }
                            self.cache.update(key, at, caps);
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.pending_cancel.take();
                    self.cache.sample = None;
                    if idle && matches!(key.as_ref(), Some(PhoneKey::Usb { .. })) {
                        self.idle_failures = self.idle_failures.saturating_add(1);
                    }
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        // At most one background query. Switch selection invalidates old results immediately;
        // the bounded old worker can finish without ever updating the new phone's capabilities.
        if allow_poll {
            if let Some(key) = key {
                if self.poll_due(&key, idle, now) {
                    let (tx, rx) = mpsc::sync_channel(1);
                    self.last_query = Some(now);
                    let generation = self.generation;
                    let cancel=Arc::new(ProbeCancel::default());
                    let worker_cancel=Arc::clone(&cancel);
                    // Builder::spawn drops its closure on failure. Keep the
                    // transport recoverable until a worker actually takes it;
                    // a failed spawn must not erase HELLO_V2 cooldown or the
                    // current connection's ownership.
                    let handoff=Arc::new(Mutex::new(Some(std::mem::take(&mut self.tcp))));
                    let worker_handoff=Arc::clone(&handoff);
                    if spawn(Box::new(move || {
                        let mut tcp=crate::lock_unpoisoned(&worker_handoff).take().expect("single transport handoff");
                        let caps = if idle {
                            match &key {
                                PhoneKey::Usb { serial } => query_usb(&adb, serial,None,&worker_cancel),
                                PhoneKey::UsbLan { serial, .. } => key
                                    .idle_caps_ip()
                                    .and_then(crate::lan_discovery::query_selected_caps)
                                    .and_then(|status| Capabilities::parse(&status))
                                    .or_else(|| query_usb(&adb, serial,None,&worker_cancel)),
                                PhoneKey::Wifi { .. } => key
                                    .idle_caps_ip()
                                    .and_then(crate::lan_discovery::query_selected_caps)
                                    .and_then(|status| Capabilities::parse(&status)),
                            }
                        } else {
                            query_phone(&adb, &key,&mut tcp,&worker_cancel)
                        };
                        let caps=if worker_cancel.canceled() { tcp.close_live();None } else { caps };
                        let _ = tx.send((generation, key, Instant::now(), caps,tcp));
                    })).is_ok() {
                        self.pending=Some(rx);
                        self.pending_cancel=Some(cancel);
                    } else {
                        // No worker was started. Keep last_query's ordinary
                        // throttle, but neither a pending result nor cancel
                        // token may be published for this failed attempt.
                        self.tcp=crate::lock_unpoisoned(&handoff).take().expect("failed spawn retains transport");
                    }
                }
            }
        }
        self.cache.current(now).cloned()
    }
}

impl Drop for Probe { fn drop(&mut self) { self.invalidate_transport(); } }

fn io_time_left(deadline: Instant,cancel: &ProbeCancel) -> Option<Duration> {
    if cancel.canceled() { return None; }
    let remaining=deadline.checked_duration_since(Instant::now())?.min(QUERY_TIMEOUT);
    (!remaining.is_zero()).then_some(remaining)
}
fn connect_checked(address:SocketAddr,deadline:Instant,cancel:&ProbeCancel)->Option<TcpStream> {
    let stream=TcpStream::connect_timeout(&address,io_time_left(deadline,cancel)?).ok()?;
    cancel.attach(&stream)?;
    Some(stream)
}
fn command_reply(stream:&mut TcpStream,command:&[u8],poll_deadline:Instant,cancel:&ProbeCancel)->Option<Vec<u8>> {
    let deadline=poll_deadline.min(Instant::now()+QUERY_TIMEOUT);
    let mut sent=0;
    while sent<command.len() {
        stream.set_write_timeout(Some(io_time_left(deadline,cancel)?)).ok()?;
        let n=stream.write(&command[sent..]).ok()?;
        if n==0 {return None;}
        sent+=n;
    }
    let mut reply=Vec::new();
    let mut buf=[0u8;512];
    loop {
        stream.set_read_timeout(Some(io_time_left(deadline,cancel)?)).ok()?;
        let n=stream.read(&mut buf).ok()?;
        if n==0 { return None; }
        if let Some(i)=buf[..n].iter().position(|b|*b==b'\n') {
            // One in-flight request: any extra unsolicited bytes are a protocol error.
            if reply.len()+i>=4096||i+1!=n {return None;}
            reply.extend_from_slice(&buf[..i]);return Some(reply);
        }
        if reply.len()+n>=4096 {return None;}
        reply.extend_from_slice(&buf[..n]);
    }
}
fn query_tcp_deadline(address:SocketAddr,deadline:Instant,cancel:&ProbeCancel)->Option<Capabilities> {
    query_tcp_connected(connect_checked(address,deadline,cancel)?,deadline,cancel)
}
fn query_tcp_connected(mut stream:TcpStream,deadline:Instant,cancel:&ProbeCancel)->Option<Capabilities> {
    let result=command_reply(&mut stream,b"GET_STAT\n",deadline,cancel)
        .and_then(|line|Capabilities::parse(std::str::from_utf8(&line).ok()?));
    let _=stream.shutdown(Shutdown::Both);
    result
}
#[cfg(test)]
fn query_tcp(address:SocketAddr)->Option<Capabilities> {
    query_tcp_deadline(address,Instant::now()+TCP_POLL_BUDGET,&ProbeCancel::default())
}

fn query_udp(address: SocketAddr) -> Option<Capabilities> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect(address).ok()?; // replies from other phones are ignored by the socket.
    socket.set_read_timeout(Some(QUERY_TIMEOUT)).ok()?;
    socket.set_write_timeout(Some(QUERY_TIMEOUT)).ok()?;
    socket.send(b"GET_STAT\n").ok()?;
    let mut reply = [0u8; 4097];
    let n = socket.recv(&mut reply).ok()?;
    if n > 4096 { return None; }
    Capabilities::parse(std::str::from_utf8(&reply[..n]).ok()?)
}

fn query_phone(adb: &Path, key: &PhoneKey,tcp:&mut PhoneTcp,cancel:&ProbeCancel) -> Option<Capabilities> {
    match key {
        PhoneKey::Wifi { ip, .. } => {
            let addr = SocketAddr::new(*ip, PHONE_PORT);
            tcp.query(addr,cancel).or_else(|| if cancel.canceled(){None}else{query_udp(addr)})
        }
        PhoneKey::Usb { serial } | PhoneKey::UsbLan { serial, .. } => query_usb(adb,serial,Some(tcp),cancel),
    }
}

fn run_adb(adb: &Path, args: &[&str]) -> Option<String> {
    let out = crate::run_process_with_timeout(adb, args, ADB_TIMEOUT, false).ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn confirmed_forward(text: &str, serial: &str, local_port: u16) -> bool {
    let local = format!("tcp:{local_port}");
    text.lines().any(|line| {
        let fields: Vec<_> = line.split_whitespace().collect();
        fields == [serial, local.as_str(), "tcp:9552"]
    })
}

fn ephemeral_uncertain()->&'static Mutex<HashSet<String>> {
    static EPHEMERAL_UNCERTAIN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    EPHEMERAL_UNCERTAIN.get_or_init(|| Mutex::new(HashSet::new()))
}
fn forward_uncertain(fence:&Mutex<HashSet<String>>,serial:&str)->bool {
    // Unlike the cancel socket, an uncertain allocation fence must stay
    // fail-closed if a previous owner panicked while modifying this set.
    fence.lock().map_or(true,|set|set.contains(serial))
}
fn fence_forward(fence:&Mutex<HashSet<String>>,serial:&str) {
    crate::lock_unpoisoned(fence).insert(serial.to_owned());
}
enum AdbRun { Skipped, Failed, Output(String) }
impl AdbRun {
    fn output(self)->Option<String> {if let Self::Output(text)=self{Some(text)}else{None}}
}
fn query_usb(adb: &Path, serial: &str,tcp:Option<&mut PhoneTcp>,cancel:&ProbeCancel) -> Option<Capabilities> {
    // A failed or uncertain allocation/cleanup fences only this serial.
    query_usb_poll_with(serial,ephemeral_uncertain(),tcp,cancel,
        |args| {
            // Never skip removal of a port already created by this worker.
            let cleanup=args.get(2)==Some(&"forward")&&args.get(3)==Some(&"--remove");
            if cancel.canceled()&&!cleanup {return AdbRun::Skipped;}
            if let ["-s",selected,"get-state"]=args {
                if crate::valid_usb_serial(selected) {
                    match crate::adb_client::get_state(selected,&cancel.adb) {
                        Ok(state)=>return AdbRun::Output(state),
                        Err(crate::adb_client::Error::Unavailable) if !cancel.canceled()=>{},
                        Err(_)=>return AdbRun::Failed, // refusal, malformed response or cancellation
                    }
                }
            }
            match run_adb(adb,args) {Some(output)=>AdbRun::Output(output),None=>AdbRun::Failed}
        })
}
fn query_usb_poll_with(serial:&str,fence:&Mutex<HashSet<String>>,mut tcp:Option<&mut PhoneTcp>,cancel:&ProbeCancel,
    run:impl FnMut(&[&str])->AdbRun)->Option<Capabilities> {
    let result=query_usb_with_outcome(serial,fence,run,|addr,stable| {
            if stable {
                if let Some(tcp)=tcp.as_deref_mut() {return tcp.query(addr,cancel);}
            } else if let Some(tcp)=tcp.as_deref_mut() {tcp.close_live();}
            query_tcp_deadline(addr,Instant::now()+TCP_POLL_BUDGET,cancel)
        });
    if result.is_none() { if let Some(tcp)=tcp {tcp.close_live();} }
    result
}

#[cfg(test)]
fn query_usb_with(serial:&str,fence:&Mutex<HashSet<String>>,mut run:impl FnMut(&[&str])->Option<String>,query:impl FnMut(SocketAddr,bool)->Option<Capabilities>)->Option<Capabilities> {
    query_usb_with_outcome(serial,fence,|args|match run(args){Some(text)=>AdbRun::Output(text),None=>AdbRun::Failed},query)
}
fn query_usb_with_outcome(
    serial: &str,
    ephemeral_uncertain: &Mutex<HashSet<String>>,
    mut run: impl FnMut(&[&str]) -> AdbRun,
    mut query: impl FnMut(SocketAddr,bool) -> Option<Capabilities>,
) -> Option<Capabilities> {
    // Reconfirm the exact selected transport; never guess a device or reuse another's forward.
    if run(&["-s", serial, "get-state"]).output().as_deref() != Some("device") { return None; }
    let forwards=run(&["forward", "--list"]).output()?;
    if confirmed_forward(&forwards, serial, PHONE_PORT) {
        return query(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), PHONE_PORT),true);
    }
    if forward_uncertain(ephemeral_uncertain,serial) { return None; }
    // A timed-out/malformed allocation may have already created a forward.
    // Do not infer the port or retry mutation; record the exact serial fence.
    let reply=run(&["-s", serial, "forward", "--no-rebind", "tcp:0", "tcp:9552"]);
    let port=match reply {
        AdbRun::Skipped=>return None,
        AdbRun::Failed=>None,
        AdbRun::Output(text) if !text.is_empty() && text.bytes().all(|b|b.is_ascii_digit())=>text.parse::<u16>().ok().filter(|port| *port >= 1024 && *port != PHONE_PORT),
        AdbRun::Output(_)=>None,
    };
    let Some(port)=port else {fence_forward(ephemeral_uncertain,serial);return None;};
    let address = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
    let forward = format!("tcp:{port}");
    let result = query(address,false);
    if run(&["-s", serial, "forward", "--remove", &forward]).output().is_none() {
        fence_forward(ephemeral_uncertain,serial);
        return None;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_poll_spawn_preserves_owned_transport_history() {
        let now=Instant::now();
        let key=PhoneKey::Usb{serial:"SYNTHETIC_TEST".into()};
        let mut probe=Probe::default();
        probe.cache.select(Some(key.clone()));
        let address="127.0.0.1:12345".parse::<SocketAddr>().unwrap();
        probe.tcp.address=Some(address);
        probe.tcp.defer_hello(now,false);
        probe.tcp.defer_hello(now,false);
        let mut attempts=0;
        let mut fail=|job: Box<dyn FnOnce()+Send>| {
            attempts+=1;
            drop(job); // precise Builder failure ownership behavior; no network or ADB
            Err(std::io::Error::other("synthetic spawn error"))
        };
        assert!(probe.tick_controlled_with_spawn(Some(key.clone()),now,PathBuf::new(),true,false,&mut fail).is_none());
        assert_eq!(probe.tcp.address,Some(address));
        assert_eq!(probe.tcp.hello_after,Some(now+Duration::from_secs(8)));
        assert_eq!(probe.tcp.hello_failures,2);
        assert!(probe.pending.is_none()&&probe.pending_cancel.is_none());
        assert_eq!(probe.last_query,Some(now));
        assert!(probe.tick_controlled_with_spawn(Some(key.clone()),now+Duration::from_millis(100),PathBuf::new(),true,false,&mut fail).is_none());
        assert!(probe.tick_controlled_with_spawn(Some(key),now+POLL_INTERVAL,PathBuf::new(),true,false,&mut fail).is_none());
        assert_eq!(attempts,2); // no spin, ordinary next interval may attempt
        assert_eq!(probe.tcp.address,Some(address));
        assert_eq!(probe.tcp.hello_after,Some(now+Duration::from_secs(8)));
        assert_eq!(probe.tcp.hello_failures,2);
        assert!(probe.pending.is_none()&&probe.pending_cancel.is_none());
        probe.tick_controlled(Some(PhoneKey::Usb{serial:"SYNTHETIC_CHANGE".into()}),now,PathBuf::new(),false,false);
        assert!(probe.tcp.address.is_none()&&probe.tcp.hello_after.is_none());
        assert_eq!(probe.tcp.hello_failures,0);
    }

    #[test]
    fn audio_capability_is_static_optional_and_duplicate_closed() {
        assert_eq!(Capabilities::parse("STAT:AUDIO_DUPLEX=1").unwrap().audio_duplex, Some(true));
        assert_eq!(Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1").unwrap().audio_duplex, None);
        assert_eq!(Capabilities::parse("STAT:AUDIO_DUPLEX=0").unwrap().audio_duplex, Some(false));
        assert_eq!(Capabilities::parse("STAT:AUDIO_DUPLEX=1;AUDIO_DUPLEX=0").unwrap().audio_duplex, None);
    }

    #[test]
    fn actual_modes_require_decoder_and_relevant_display_type() {
        let caps = Capabilities::parse("STAT:YAW=0;HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1").unwrap();
        for mode in ["h264", "hevc", "hevc10", "hevc_hdr10", "hevc_hlg", "hevc_hdr10plus"] {
            assert!(mode_available(Some(&caps), mode), "{mode}");
        }
        assert!(caps.supports_hdr_type(4));
        assert_eq!(caps.hdr10plus_decode, Some(true));
        for mode in ["dolby_vision", "unknown"] {
            assert!(!mode_available(Some(&caps), mode), "{mode}");
        }
        let sdr = Capabilities::parse("STAT:HDR_TYPES=;HEVC_MAIN10=1;HDR10PLUS_DECODE=0").unwrap();
        assert!(sdr.hdr_types_known());
        assert!(sdr.supports_mode("hevc10"));
        assert!(!sdr.supports_mode("hevc_hdr10"));
        assert!(!sdr.supports_mode("hevc_hlg"));
        let hdr = Capabilities::parse("STAT:HDR_TYPES=2,3;HEVC_MAIN10=0").unwrap();
        assert!(!hdr.supports_mode("hevc10"));
        assert!(!hdr.supports_mode("hevc_hdr10"));
    }

    #[test]
    fn dolby_vision_display_is_informational_and_never_enables_fake_hdr() {
        let caps = Capabilities::parse("STAT:HDR_TYPES=1;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1;DV_HW_DECODE=0;DV_2160X1080_DECODE=0").unwrap();
        assert!(caps.supports_hdr_type(1));
        assert_eq!(caps.dv_hw_decode, Some(false));
        assert_eq!(caps.dv_stream_decode, Some(false));
        assert!(mode_available_with_helper(Some(&caps), "hevc10", true));
        for mode in ["dolby_vision", "hevc_dv", "hevc_dolby_vision", "hevc_hdr10", "hevc_hlg", "hevc_hdr10plus"] {
            assert!(!mode_available_with_helper(Some(&caps), mode, true), "{mode}");
        }
        let old = Capabilities::parse("STAT:HDR_TYPES=1;HEVC_MAIN10=1").unwrap();
        assert_eq!(old.dv_hw_decode, None);
        assert_eq!(old.dv_stream_decode, None);
        let invalid = Capabilities::parse("STAT:HDR_TYPES=1;DV_HW_DECODE=1;DV_HW_DECODE=0;DV_2160X1080_DECODE=yes").unwrap();
        assert_eq!(invalid.dv_hw_decode, None);
        assert_eq!(invalid.dv_stream_decode, None);
        let other_hdr = Capabilities::parse("STAT:HDR_TYPES=1,2,3;HEVC_MAIN10=1;DV_HW_DECODE=1;DV_2160X1080_DECODE=1").unwrap();
        assert_eq!(other_hdr.dv_hw_decode, Some(true));
        assert_eq!(other_hdr.dv_stream_decode, Some(true));
        assert!(mode_available(Some(&other_hdr), "hevc_hdr10"));
        assert!(mode_available(Some(&other_hdr), "hevc_hlg"));
        assert!(!mode_available(Some(&other_hdr), "dolby_vision"));
    }

    #[test]
    fn exact_dolby_p81_requires_display_decoder_rate_protocol_and_production_helper() {
        let check = |stat: &str, cap: f64, helper: Option<bool>| DolbyP81Checks::evaluate(Capabilities::parse(stat).as_ref(), cap, helper);
        let good = "STAT:HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=120;DOVI_P81_AU=1;DOVI_P81_REQUESTED=0;DOVI_P81_ACTIVE=0;DISPLAY_HZ=120;DV_HW_DECODE=1;DV_2160X1080_DECODE=1";
        let valid = check(good, 120.0, Some(true));
        assert_eq!(valid.display, Some(true));
        assert_eq!(valid.exact_decoder_rate, Some(true));
        assert_eq!(valid.accepted_intent, Some(false));
        assert_eq!(valid.decoder_active, Some(false));
        assert!(valid.positively_eligible()); // actual ACK checked independently by launcher at start
        for helper in [None, Some(false)] { assert!(!check(good, 120.0, helper).positively_eligible()); }
        let redmi = check("STAT:HDR_TYPES=1;DV_HW_DECODE=0;DV_2160X1080_DECODE=0;DISPLAY_HZ=120", 120.0, Some(true));
        assert_eq!(redmi.display, Some(true));
        assert_eq!(redmi.exact_decoder_rate, Some(false));
        assert!(!redmi.positively_eligible());
        let decoder_only = check("STAT:HDR_TYPES=2;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=120;DOVI_P81_AU=1;DISPLAY_HZ=120", 120.0, Some(true));
        assert_eq!(decoder_only.display, Some(false));
        assert_eq!(decoder_only.exact_decoder_rate, Some(true));
        assert!(!decoder_only.positively_eligible());
        let level_negative = check("STAT:HDR_TYPES=1;DV_HW_DECODE=1;DV_2160X1080_DECODE=1;DOVI_P81_DECODE=0;DISPLAY_HZ=60;DOVI_P81_AU=1", 60.0, Some(true));
        assert_eq!(level_negative.exact_decoder_rate, Some(false));
        let fractional = "STAT:HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=59.94;DOVI_P81_AU=1;DISPLAY_HZ=120";
        assert_eq!(check(fractional, 60.0, Some(true)).exact_decoder_rate, Some(false));
        assert!(check(fractional, 59.94, Some(true)).positively_eligible());
        let legacy = check("STAT:HDR_TYPES=1;DV_HW_DECODE=1;DV_2160X1080_DECODE=1;DISPLAY_HZ=60", 60.0, Some(true));
        assert_eq!(legacy.exact_decoder_rate, None);
        assert_eq!(legacy.protocol, None);
        for malformed in [
            "STAT:HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=NaN;DISPLAY_HZ=60;DOVI_P81_AU=1",
            "STAT:HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=60;DOVI_P81_AU=1",
            "STAT:HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=60;DISPLAY_HZ=60;DOVI_P81_AU=0",
            "STAT:HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_DECODE=0;DOVI_P81_MAX_FPS=60;DISPLAY_HZ=60;DOVI_P81_AU=1",
            "STAT:HDR_TYPES=1;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=60;DISPLAY_HZ=60;DOVI_P81_AU=1;DOVI_P81_AU=0",
        ] { assert!(!check(malformed, 60.0, Some(true)).positively_eligible(), "{malformed}"); }
        let caps = Capabilities::parse(good).unwrap();
        assert!(mode_available_with_dovi(Some(&caps), "hevc_dovi_p81", false, valid));
        assert!(!mode_available_with_dovi(Some(&caps), "hevc_dovi_p81", true, check(good, 120.0, None)));
        assert!(!mode_available_with_dovi(Some(&caps), "hevc_dovi_p81", true, redmi));
        assert!(mode_available_with_dovi(Some(&caps), "hevc", false, redmi));
    }

    #[test]
    fn future_capability_receipts_are_not_current() {
        let now=Instant::now();let received=now+Duration::from_millis(1);
        let files=DoviHelperFiles {exe:"mock.exe".into(),dll:"mock.dll".into(),
            exe_modified:SystemTime::UNIX_EPOCH,dll_modified:SystemTime::UNIX_EPOCH,exe_len:1,dll_len:2};
        let mut probe=DoviHelperProbe::default();probe.select(Some(files.clone()));
        probe.accept((probe.generation,files,received,Some(true)));
        assert_eq!(probe.current(now),None,"future helper receipt cannot enable Dolby");
        assert_eq!(probe.current(received),Some(true));
        assert_eq!(probe.current(received+DOVI_CAP_TTL),Some(true));
        assert_eq!(probe.current(received+DOVI_CAP_TTL+Duration::from_millis(1)),None);
        let key=PhoneKey::Usb{serial:"synthetic".into()};
        let caps=Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1;HEVC_DECODE=1").unwrap();
        let mut cache=Cache::default();cache.select(Some(key.clone()));
        cache.update(key,received,Some(caps));
        assert!(cache.current(now).is_none(),"future phone receipt cannot authorize a mode");
        assert!(cache.current(received).is_some());
        assert!(cache.current(received+SAMPLE_TTL).is_some());
        assert!(cache.current(received+SAMPLE_TTL+Duration::from_millis(1)).is_none());
        cache.idle=true;
        assert!(cache.current(now).is_none(),"future idle receipt is unknown too");
        assert!(cache.current(received+IDLE_CAPS_TTL).is_some());
    }
    #[test]
    fn native_dovi_capability_result_is_exact_and_expires_on_artifact_change() {
        assert!(parse_dovi_helper_cap("GPU_NATIVE_DOVI_CAPS:P81=1\n"));
        assert!(parse_dovi_helper_cap("GPU_NATIVE_DOVI_CAPS:P81=1\r\n"));
        for invalid in ["GPU_NATIVE_DOVI_CAPS:P81=0", "GPU_NATIVE_DOVI_CAPS:P81=1;OTHER=1", " GPU_NATIVE_DOVI_CAPS:P81=1", "GPU_NATIVE_DOVI_CAPS:P81=1\nextra", "", "GPU_NATIVE_DOVI_CAPS:P81=1\n\n"] {
            assert!(!parse_dovi_helper_cap(invalid), "{invalid}");
        }
        let files = DoviHelperFiles { exe: "mock.exe".into(), dll: "mock.dll".into(), exe_modified: SystemTime::UNIX_EPOCH,
            dll_modified: SystemTime::UNIX_EPOCH, exe_len: 1, dll_len: 2 };
        let mut probe = DoviHelperProbe::default();
        let now = Instant::now();
        probe.select(Some(files.clone()));
        let generation = probe.generation;
        probe.accept((generation, files.clone(), now, Some(true)));
        assert_eq!(probe.current(now), Some(true));
        assert_eq!(probe.current(now + DOVI_CAP_TTL + Duration::from_millis(1)), None);
        let changed = DoviHelperFiles { dll_len: 3, ..files.clone() };
        probe.select(Some(changed.clone()));
        assert_eq!(probe.current(now), None);
        probe.accept((generation, files, now, Some(true)));
        assert_eq!(probe.current(now), None);
        probe.accept((probe.generation, changed, now, Some(false)));
        assert_eq!(probe.current(now), Some(false));
        probe.select(None);
        assert_eq!(probe.current(now), None);
    }

    #[test]
    fn hardware_decoder_negatives_block_sdr_presets_but_main10_is_independent() {
        let caps = Capabilities::parse("STAT:H264_DECODE=0;HEVC_DECODE=1;HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1;H264_4K_DECODE=0;HEVC_4K_DECODE=1;HEVC_2160X1080_MAX_FPS=120;HEVC_4K_MAX_FPS=59.94").unwrap();
        assert!(!mode_available(Some(&caps), "h264"));
        for mode in ["hevc", "hevc10", "hevc_hdr10", "hevc_hlg", "hevc_hdr10plus"] { assert!(mode_available(Some(&caps), mode)); }
        assert_eq!(caps.hevc.advertised_max_millifps, Some(120000));
        assert_eq!(caps.hevc_4k.advertised_max_millifps, Some(59940));
        assert_eq!(caps.h264_4k.supported, Some(false));
        let contradictory = Capabilities::parse("STAT:H264_DECODE=1;HEVC_DECODE=0;HEVC_2160X1080_MAX_FPS=120;HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1").unwrap();
        assert!(mode_available(Some(&contradictory), "h264"));
        assert_eq!(contradictory.hevc.advertised_max_millifps, None);
        assert!(!mode_available(Some(&contradictory), "hevc"));
        for mode in ["hevc10", "hevc_hdr10", "hevc_hlg", "hevc_hdr10plus"] { assert!(mode_available(Some(&contradictory), mode)); }
        let legacy = Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1").unwrap();
        assert!(mode_available(Some(&legacy), "h264"));
        assert!(mode_available(Some(&legacy), "hevc_hdr10"));
        let malformed = Capabilities::parse("STAT:H264_DECODE=1;H264_DECODE=0;HEVC_4K_DECODE=1;HEVC_4K_MAX_FPS=NaN").unwrap();
        assert_eq!(malformed.h264.supported, None);
        assert_eq!(malformed.hevc_4k.advertised_max_millifps, None);
        assert!(mode_available(Some(&malformed), "h264"));
        let no_4k = Capabilities::parse("STAT:H264_DECODE=1;H264_4K_DECODE=0;HEVC_DECODE=0").unwrap();
        assert!(mode_available(Some(&no_4k), "h264"));
        assert!(!mode_available(Some(&no_4k), "hevc"));
    }

    #[test]
    fn physical_display_recommended_eye_ceiling_is_orientation_independent_and_bounded() {
        for (width, height, expected) in [(2400,1080,1080), (1080,2400,1080), (1920,1080,960), (1080,1920,960), (1280,720,640), (3200,1440,1080), (2511,720,720), (1501,1000,750), (1503,1000,750)] {
            let status = format!("STAT:DISPLAY_WIDTH={width};DISPLAY_HEIGHT={height}");
            let caps = Capabilities::parse(&status).unwrap();
            assert_eq!(caps.display_dimensions, Some((width,height)));
            assert_eq!(caps.recommended_eye_ceiling(), Some(expected));
        }
        for invalid in ["STAT:DISPLAY_HZ=60", "STAT:DISPLAY_WIDTH=1920", "STAT:DISPLAY_HEIGHT=1080", "STAT:DISPLAY_WIDTH=-1;DISPLAY_HEIGHT=1080", "STAT:DISPLAY_WIDTH=1920;DISPLAY_HEIGHT=0", "STAT:DISPLAY_WIDTH=1920.5;DISPLAY_HEIGHT=1080", "STAT:DISPLAY_WIDTH=+1920;DISPLAY_HEIGHT=1080", "STAT:DISPLAY_WIDTH=01920;DISPLAY_HEIGHT=1080", "STAT:DISPLAY_WIDTH=16385;DISPLAY_HEIGHT=1080", "STAT:DISPLAY_WIDTH=1920;DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=1080"] {
            let caps = Capabilities::parse(invalid).unwrap();
            assert_eq!(caps.display_dimensions, None, "{invalid}");
            assert_eq!(caps.recommended_eye_ceiling(), None, "{invalid}");
        }
        let tiny = Capabilities::parse("STAT:DISPLAY_WIDTH=1;DISPLAY_HEIGHT=1").unwrap();
        assert_eq!(tiny.recommended_eye_ceiling(), None);
    }

    #[test]
    fn display_refresh_and_power_save_are_current_independent_status_fields() {
        let reduced = Capabilities::parse("STAT:DISPLAY_HZ=59.94;DISPLAY_MAX_HZ=120;POWER_SAVE=1").unwrap();
        assert_eq!(reduced.display_millihz, Some(59940));
        assert_eq!(reduced.display_max_millihz, Some(120000));
        assert!(reduced.display_reduced_in_power_save());
        assert!(!reduced.supports_mode("hevc10"));
        for status in [
            "STAT:DISPLAY_HZ=75.5;DISPLAY_MAX_HZ=120;POWER_SAVE=0",
            "STAT:DISPLAY_HZ=90;DISPLAY_MAX_HZ=90;POWER_SAVE=1",
            "STAT:DISPLAY_HZ=119.95;DISPLAY_MAX_HZ=120;POWER_SAVE=1",
            "STAT:DISPLAY_HZ=60;DISPLAY_MAX_HZ=120",
            "STAT:DISPLAY_HZ=60;POWER_SAVE=1",
            "STAT:DISPLAY_MAX_HZ=120;POWER_SAVE=1",
        ] { assert!(!Capabilities::parse(status).unwrap().display_reduced_in_power_save(), "{status}"); }
        let malformed = Capabilities::parse("STAT:DISPLAY_HZ=NaN;DISPLAY_MAX_HZ=inf;POWER_SAVE=yes").unwrap();
        assert_eq!(malformed.display_millihz, None);
        assert_eq!(malformed.display_max_millihz, None);
        assert_eq!(malformed.power_save, None);
        let duplicate = Capabilities::parse("STAT:DISPLAY_HZ=60;DISPLAY_HZ=90;DISPLAY_MAX_HZ=120;POWER_SAVE=1").unwrap();
        assert_eq!(duplicate.display_millihz, None);
        assert!(!duplicate.display_reduced_in_power_save());
    }

    #[test]
    fn experimental_hdr10plus_requires_display_decoder_au_and_helper() {
        let supported = Capabilities::parse("STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1").unwrap();
        assert!(mode_available_with_helper(Some(&supported), "hevc_hdr10plus", true));
        assert!(!mode_available_with_helper(Some(&supported), "hevc_hdr10plus", false));
        assert!(mode_available_with_helper(Some(&supported), "hevc", false));
        assert!(!mode_available_with_helper(None, "hevc_hdr10plus", true));
        for status in [
            "STAT:HDR_TYPES=2,3;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1",
            "STAT:HDR_TYPES=4;HEVC_MAIN10=0;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1",
            "STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=0",
            "STAT:HDR_TYPES=4;HEVC_MAIN10=1",
            "STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1",
            "STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=0",
            "STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1;HDR10PLUS_AU=0",
            "STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1;HDR10PLUS_DECODE=0",
            "STAT:HDR_TYPES=4,bad;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1",
        ] {
            let caps = Capabilities::parse(status).unwrap();
            assert!(!mode_available_with_helper(Some(&caps), "hevc_hdr10plus", true), "{status}");
        }
    }

    #[test]
    fn either_hdr10plus_helper_artifact_is_sufficient_for_launcher_validation() {
        let root = std::env::temp_dir().join(format!("vrfusion-hdr-helper-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let tools = root.join("tools");
        let python = tools.join("hdr10plus");
        let native = tools.join("native_nvenc");
        std::fs::create_dir_all(&python).unwrap();
        std::fs::create_dir_all(&native).unwrap();
        assert!(!hdr10plus_helper_present(&root));
        let raw = python.join("stream.py");
        let exe = native.join("vrfusion_gpu_consumer.exe");
        std::fs::write(&raw, b"test placeholder; not executed").unwrap();
        assert!(hdr10plus_helper_present(&root));
        std::fs::remove_file(raw).unwrap();
        std::fs::write(&exe, b"test placeholder; not executed").unwrap();
        assert!(hdr10plus_helper_present(&root));
        std::fs::remove_file(exe).unwrap();
        for folder in [&python, &native, &tools, &root] { std::fs::remove_dir(folder).unwrap(); }
    }

    #[test]
    fn old_malformed_or_ambiguous_status_does_not_enable_hdr() {
        for text in [
            "STAT:YAW=0;BATT=70",
            "STAT:HDR_TYPES=2,bad;HEVC_MAIN10=1",
            "STAT:HDR_TYPES=2;HDR_TYPES=3;HEVC_MAIN10=1",
            "STAT:HDR_TYPES=2;HEVC_MAIN10=yes",
            "STAT:HDR_TYPES=2;HEVC_MAIN10=1;HEVC_MAIN10=0",
        ] {
            assert!(!Capabilities::parse(text).unwrap().supports_mode("hevc_hdr10"), "{text}");
        }
        assert!(Capabilities::parse("unrelated response").is_none());
        assert!(!mode_available(None, "hevc10"));
        assert!(mode_available(None, "hevc"));
    }

    #[test]
    fn switching_target_or_transport_and_expiration_discard_samples() {
        let now = Instant::now();
        let old = PhoneKey::Wifi { target:"192.0.2.6".into(), ip:"192.0.2.6".parse().unwrap(), connected_serial:Some("old".into()) };
        let reconnected = PhoneKey::Wifi { target:"192.0.2.6".into(), ip:"192.0.2.6".parse().unwrap(), connected_serial:Some("new".into()) };
        let new = PhoneKey::Usb { serial: "new_usb".into() };
        let caps = Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1").unwrap();
        let mut cache = Cache::default();
        cache.select(Some(old.clone()));
        cache.update(old.clone(), now, Some(caps.clone()));
        assert!(cache.current(now).unwrap().supports_mode("hevc_hdr10"));
        assert!(cache.current(now + SAMPLE_TTL + Duration::from_millis(1)).is_none());
        cache.select(Some(reconnected.clone()));
        cache.update(old, now, Some(caps.clone())); // late reply from disconnected phone
        assert!(cache.current(now).is_none());
        cache.update(reconnected, now, Some(caps.clone()));
        assert!(cache.current(now).is_some());
        cache.select(Some(new.clone()));
        cache.update(new.clone(), now, Some(caps));
        cache.update(new, now, None); // failed probe clears previously successful status
        assert!(cache.current(now).is_none());
        cache.select(None);
        assert!(cache.current(now).is_none());
    }

    #[test]
    fn idle_capability_cache_is_short_lived_and_exactly_selected() {
        let now=Instant::now(); let mut cache=Cache::default(); cache.idle=true;
        let key=PhoneKey::Wifi {target:"192.168.4.5".into(),ip:"192.168.4.5".parse().unwrap(),connected_serial:None};
        let other=PhoneKey::Wifi {target:"192.168.4.6".into(),ip:"192.168.4.6".parse().unwrap(),connected_serial:None};
        let caps=Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1").unwrap();
        cache.select(Some(key.clone())); cache.update(key.clone(),now,Some(caps.clone()));
        assert!(cache.current(now+Duration::from_secs(10)).unwrap().supports_mode("hevc_hdr10"));
        assert!(cache.current(now+IDLE_CAPS_TTL+Duration::from_millis(1)).is_none());
        cache.select(Some(other)); cache.update(key,now,Some(caps)); assert!(cache.current(now).is_none());
    }
    #[test]
    fn audio_clock_consent_deadline_is_current_exact_idle_sample_only(){
        let now=Instant::now();
        let key=PhoneKey::Wifi{target:"192.168.4.5:5555".into(),ip:"192.168.4.5".parse().unwrap(),connected_serial:Some("192.168.4.5:5555".into())};
        let other=PhoneKey::Wifi{target:"192.168.4.5:5555".into(),ip:"192.168.4.5".parse().unwrap(),connected_serial:None};
        let mut probe=Probe::default();probe.cache.idle=true;probe.cache.select(Some(key.clone()));
        probe.cache.update(key.clone(),now,Capabilities::parse("STAT:AUDIO_DUPLEX=1;HDR_TYPES=2;HEVC_MAIN10=1"));
        assert_eq!(probe.audio_clock_evidence_deadline(&key,now),Some(now+IDLE_CAPS_TTL));
        assert_eq!(probe.audio_clock_evidence_deadline(&key,now+IDLE_CAPS_TTL-Duration::from_millis(1)),Some(now+IDLE_CAPS_TTL));
        assert!(probe.audio_clock_evidence_deadline(&key,now+IDLE_CAPS_TTL).is_none());
        assert!(probe.audio_clock_evidence_deadline(&key,now-Duration::from_millis(1)).is_none());
        assert!(probe.audio_clock_evidence_deadline(&other,now).is_none());
        probe.cache.idle=false;assert!(probe.audio_clock_evidence_deadline(&key,now).is_none());
        probe.cache.idle=true;probe.cache.sample=None;
        assert!(probe.last_verified().is_some());assert!(probe.audio_clock_evidence_deadline(&key,now).is_none());
        probe.cache.update(key.clone(),now,Capabilities::parse("STAT:AUDIO_DUPLEX=0"));
        assert!(probe.audio_clock_evidence_deadline(&key,now).is_none());
    }
    #[test]
    fn live_to_stop_retains_only_selected_hardware_not_runtime_proof() {
        let now=Instant::now();
        let key=PhoneKey::Wifi {target:"192.168.4.5".into(),ip:"192.168.4.5".parse().unwrap(),connected_serial:None};
        let other=PhoneKey::Wifi {target:"192.168.4.6".into(),ip:"192.168.4.6".parse().unwrap(),connected_serial:None};
        let changed_route=PhoneKey::Wifi {target:"192.168.4.5".into(),ip:"192.168.4.5".parse().unwrap(),connected_serial:Some("new-port".into())};
        let caps=Capabilities::parse("STAT:HDR_TYPES=1,2,3;HEVC_MAIN10=1;DOVI_P81_REQUESTED=1;DOVI_P81_ACTIVE=1;DISPLAY_HZ=120;DISPLAY_MAX_HZ=120;DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=2400").unwrap();
        let mut probe=Probe::default(); probe.cache.select(Some(key.clone())); probe.cache.update(key.clone(),now,Some(caps.clone()));
        assert!(probe.cache.current(now).unwrap().dovi_p81_active==Some(true));
        assert!(probe.tick_controlled(Some(key.clone()),now,PathBuf::new(),false,true).is_none());
        assert!(probe.last_verified().unwrap().supports_mode("hevc_hdr10"));
        assert_eq!(probe.last_verified().unwrap().dovi_p81_active,None);
        assert_eq!(probe.last_verified().unwrap().dovi_p81_requested,None);
        assert!(!probe.idle_verified(now));
        probe.cache.update(key.clone(),now,None); // phone closes after Stop
        assert!(probe.last_verified().unwrap().supports_mode("hevc_hlg"));
        probe.reset_idle_refresh(); // fresh selected CAPS verification does not erase last good sample
        assert!(probe.last_verified().is_some());
        let negative=Capabilities::parse("STAT:HDR_TYPES=;HEVC_MAIN10=0").unwrap();
        probe.cache.update(key.clone(),now,Some(negative));
        assert!(!probe.last_verified().unwrap().supports_mode("hevc_hdr10"));
        assert!(probe.tick_controlled(Some(changed_route),now,PathBuf::new(),false,true).is_none());
        assert!(probe.last_verified().is_none());
        probe.cache.update(key.clone(),now,Some(caps.clone())); // late old reply ignored
        assert!(probe.last_verified().is_none());
        probe.tick_controlled(Some(key.clone()),now,PathBuf::new(),false,true);
        probe.cache.update(key,now,Some(caps));
        probe.tick_controlled(Some(other),now,PathBuf::new(),false,true);
        assert!(probe.last_verified().is_none());
        assert!(probe.pending.is_none()); // no network in fixture/preview
    }
    #[test]
    fn usb_forward_is_reused_only_for_exact_transport() {
        let list = "OTHER tcp:9552 tcp:9552\nUSB1 tcp:9999 tcp:9552\nUSB1 tcp:12345 tcp:12345";
        assert!(!confirmed_forward(list, "USB1", 9552));
        assert!(confirmed_forward(list, "USB1", 9999));
        assert!(!confirmed_forward(list, "USB1", 12345));
        assert!(!confirmed_forward(list, "USB", 9999));
    }

    #[test]
    fn usb_probe_uses_owned_ephemeral_forward_and_cleans_up_on_failure() {
        let mut commands = Vec::<Vec<String>>::new();
        let reply = query_usb_with("USB1", &Mutex::new(HashSet::new()), |args| {
            commands.push(args.iter().map(|arg| arg.to_string()).collect());
            match args {
                ["-s", "USB1", "get-state"] => Some("device".into()),
                ["forward", "--list"] => Some("OTHER tcp:9552 tcp:9552".into()),
                ["-s", "USB1", "forward", "--no-rebind", "tcp:0", "tcp:9552"] => Some("49152".into()),
                ["-s", "USB1", "forward", "--remove", "tcp:49152"] => Some(String::new()),
                _ => panic!("unexpected {args:?}"),
            }
        }, |addr,stable| {
            assert!(!stable);
            assert_eq!(addr, "127.0.0.1:49152".parse().unwrap());
            None
        });
        assert!(reply.is_none());
        assert_eq!(commands.len(), 4);
        let caps = query_usb_with("USB1", &Mutex::new(HashSet::new()), |args| match args {
            ["-s", "USB1", "get-state"] => Some("device".into()),
            ["forward", "--list"] => Some("USB1 tcp:9552 tcp:9552".into()),
            _ => panic!("existing forward must not be modified: {args:?}"),
        }, |addr,stable| {
            assert!(stable);
            assert_eq!(addr, "127.0.0.1:9552".parse().unwrap());
            Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1")
        }).unwrap();
        assert!(caps.supports_mode("hevc_hdr10"));
    }

    #[test]
    fn idle_usb_backs_off_while_active_stays_responsive() {
        let usb = PhoneKey::Usb { serial: "USB_TEST".into() };
        assert_eq!(poll_interval_for(&usb, true, 0), Duration::from_secs(12));
        assert_eq!(poll_interval_for(&usb, true, 1), Duration::from_secs(24));
        assert_eq!(poll_interval_for(&usb, true, 2), Duration::from_secs(48));
        assert_eq!(poll_interval_for(&usb, true, 9), Duration::from_secs(48));
        assert_eq!(poll_interval_for(&usb, false, 9), POLL_INTERVAL);
        let now = Instant::now();
        let mut probe = Probe::default();
        probe.cache.select(Some(usb.clone()));
        probe.cache.idle = true;
        assert!(probe.poll_due(&usb, true, now));
        probe.last_query = Some(now);
        assert!(!probe.poll_due(&usb, true, now + Duration::from_secs(5)));
        assert!(probe.poll_due(&usb, true, now + Duration::from_secs(12)));
        probe.idle_failures = 1;
        assert!(!probe.poll_due(&usb, true, now + Duration::from_secs(12)));
        assert!(probe.poll_due(&usb, true, now + Duration::from_secs(24)));
        let caps = Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1").unwrap();
        probe.cache.update(usb.clone(), now, Some(caps));
        assert!(!probe.poll_due(&usb, true, now + Duration::from_secs(30)));
        probe.reset_idle_refresh();
        assert!(probe.poll_due(&usb, true, now));
        assert!(probe.poll_due(&usb, false, now));
    }

    #[test]
    fn dovi_helper_inspect_is_throttled() {
        let mut probe = DoviHelperProbe::default();
        let root = Path::new(r"C:\nonexistent-vrfusion-test-root");
        let now = Instant::now();
        assert!(probe.needs_inspect(root, now));
        assert_eq!(probe.tick(root, false, false, now), Some(false));
        assert!(!probe.needs_inspect(root, now + Duration::from_millis(500)));
        assert!(probe.needs_inspect(root, now + DOVI_INSPECT_INTERVAL));
    }

    #[test]
    fn tcp_probe_rejects_truncated_or_oversized_status() {
        for response in [b"STAT:HDR_TYPES=2;HEVC_MAIN10=1".to_vec(), {
            let mut v = b"STAT:HDR_TYPES=2;HEVC_MAIN10=1;".to_vec();
            v.resize(4096, b'x'); v.push(b'\n'); v
        }] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let worker = thread::spawn(move || {
                let (mut client, _) = listener.accept().unwrap();
                let mut request = [0; 9]; client.read_exact(&mut request).unwrap();
                let _ = client.write_all(&response);
            });
            assert!(query_tcp(address).is_none());
            worker.join().unwrap();
        }
    }

    #[test]
    fn usb_failed_ephemeral_remove_has_no_capability_result() {
        let uncertain = Mutex::new(HashSet::new());
        let reply = query_usb_with("USB1", &uncertain, |args| match args {
            ["-s", "USB1", "get-state"] => Some("device".into()),
            ["forward", "--list"] => Some(String::new()),
            ["-s", "USB1", "forward", "--no-rebind", "tcp:0", "tcp:9552"] => Some("49152".into()),
            ["-s", "USB1", "forward", "--remove", "tcp:49152"] => None,
            _ => panic!("unexpected {args:?}"),
        }, |_,_| Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1"));
        assert!(reply.is_none() && uncertain.lock().unwrap().contains("USB1"));
        assert!(query_usb_with("USB1", &uncertain, |args| match args {
            ["-s", "USB1", "get-state"] => Some("device".into()),
            ["forward", "--list"] => Some(String::new()),
            _ => panic!("must not allocate more forwards: {args:?}"),
        }, |_,_| panic!("uncertain forward must not be queried")).is_none());
        // A different physical serial still gets a normal owned temporary forward.
        assert!(query_usb_with("USB2", &uncertain, |args| match args {
            ["-s", "USB2", "get-state"] => Some("device".into()),
            ["forward", "--list"] => Some(String::new()),
            ["-s", "USB2", "forward", "--no-rebind", "tcp:0", "tcp:9552"] => Some("49153".into()),
            ["-s", "USB2", "forward", "--remove", "tcp:49153"] => Some(String::new()),
            _ => panic!("unexpected other-device command: {args:?}"),
        }, |addr,stable| {
            assert!(!stable);
            assert_eq!(addr, "127.0.0.1:49153".parse().unwrap());
            Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1")
        }).is_some());
        // An explicitly verified shared mapping on the fenced serial is safe to use;
        // it must not clear the fence or allocate/modify forwards.
        assert!(query_usb_with("USB1", &uncertain, |args| match args {
            ["-s", "USB1", "get-state"] => Some("device".into()),
            ["forward", "--list"] => Some("USB1 tcp:9552 tcp:9552".into()),
            _ => panic!("must not modify verified forward: {args:?}"),
        }, |addr,stable| {
            assert!(stable);
            assert_eq!(addr, "127.0.0.1:9552".parse().unwrap());
            Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1")
        }).is_some());
        assert_eq!(*uncertain.lock().unwrap(), HashSet::from(["USB1".to_owned()]));
    }

    #[test]
    fn failed_or_malformed_forward_is_fenced_but_skipped_allocation_is_not() {
        let fence=Mutex::new(HashSet::new());
        for (serial,allocation,blocked) in [
            ("FAIL",AdbRun::Failed,true),
            ("BAD",AdbRun::Output("unexpected port".into()),true),
            ("SHARED",AdbRun::Output(PHONE_PORT.to_string()),true),
            ("SKIPPED",AdbRun::Skipped,false),
        ] {
            let mut allocation=Some(allocation);
            let mut attempts=0;
            assert!(query_usb_with_outcome(serial,&fence,|args|match args {
                ["-s",selected,"get-state"] if *selected==serial=>AdbRun::Output("device".into()),
                ["forward","--list"]=>AdbRun::Output(String::new()),
                ["-s",selected,"forward","--no-rebind","tcp:0","tcp:9552"] if *selected==serial=>{
                    attempts+=1;allocation.take().unwrap()
                },
                _=>panic!("unexpected mutation"),
            },|_,_|panic!("unknown forwarded port")).is_none());
            assert_eq!(attempts,1);
            assert_eq!(forward_uncertain(&fence,serial),blocked);
        }
        assert!(!forward_uncertain(&fence,"OTHER"));
        // Failed read-only list must not allocate a blind temporary forward.
        assert!(query_usb_with_outcome("OTHER",&fence,|args|match args {
            ["-s","OTHER","get-state"]=>AdbRun::Output("device".into()),
            ["forward","--list"]=>AdbRun::Failed,
            _=>panic!("unverified list must not mutate"),
        },|_,_|panic!("no verified port")).is_none());
        assert!(!forward_uncertain(&fence,"OTHER"));
    }

    #[test]
    fn transient_pause_retains_selected_hello_schedule_but_never_canceled_caps() {
        let key=PhoneKey::Usb{serial:"TEST_PAUSE".into()};
        let now=Instant::now();let address="127.0.0.1:9552".parse().unwrap();
        let mut probe=Probe::default();probe.cache.select(Some(key.clone()));
        probe.tcp.address=Some(address);probe.tcp.defer_hello(now,false);
        probe.tick_controlled(Some(key.clone()),now,PathBuf::new(),false,false);
        assert_eq!(probe.tcp.hello_after,Some(now+Duration::from_secs(4)));
        // Simulate cancellation while a worker owns the same cooldown. No ADB
        // command, socket or thread is needed to exercise result adoption.
        let tcp=std::mem::take(&mut probe.tcp);let (tx,rx)=mpsc::sync_channel(1);
        probe.pending=Some(rx);probe.pending_cancel=Some(Arc::new(ProbeCancel::default()));
        assert!(tx.send((probe.generation,key.clone(),now,Capabilities::parse("STAT:HDR_TYPES=2;HEVC_MAIN10=1"),tcp)).is_ok());
        assert!(probe.tick_controlled(Some(key.clone()),now,PathBuf::new(),false,false).is_none());
        assert_eq!(probe.tcp.hello_after,Some(now+Duration::from_secs(4)));
        assert_eq!(probe.tcp.hello_failures,1);assert!(probe.cache.sample.is_none());
        probe.tick_controlled(Some(PhoneKey::Usb{serial:"OTHER_PAUSE".into()}),now,PathBuf::new(),false,false);
        assert!(probe.tcp.hello_after.is_none());assert_eq!(probe.tcp.hello_failures,0);
    }

    #[test]
    fn usb_state_and_list_failure_keep_hello_cooldown_without_touching_device() {
        let now=Instant::now();let fence=Mutex::new(HashSet::new());let cancel=ProbeCancel::default();
        let mut tcp=PhoneTcp::default();tcp.address=Some("127.0.0.1:9552".parse().unwrap());tcp.defer_hello(now,false);
        for state_ok in [false,true] {
            assert!(query_usb_poll_with("TEST_USB",&fence,Some(&mut tcp),&cancel,|args|match args {
                ["-s","TEST_USB","get-state"] if state_ok=>AdbRun::Output("device".into()),
                ["-s","TEST_USB","get-state"]|["forward","--list"]=>AdbRun::Failed,
                _=>panic!("failed read-only probe must not allocate"),
            }).is_none());
            assert_eq!(tcp.hello_after,Some(now+Duration::from_secs(4)));assert_eq!(tcp.hello_failures,1);
        }
        assert!(!forward_uncertain(&fence,"TEST_USB"));
    }

    #[test]
    fn failed_hello_connect_never_immediately_retries_same_endpoint() {
        let mut tcp=PhoneTcp::default();let now=Instant::now();let cancel=ProbeCancel::default();
        let address="127.0.0.1:1".parse().unwrap();let mut attempts=0;
        assert!(tcp.query_at_with_connect(address,&cancel,now,|_,_,_|{attempts+=1;None}).is_none());
        assert_eq!(attempts,1);assert_eq!(tcp.hello_after,Some(now+Duration::from_secs(4)));
    }

    fn expect_command(stream:&mut TcpStream,cmd:&[u8]) {
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut received=vec![0;cmd.len()];
        stream.read_exact(&mut received).unwrap();
        assert_eq!(received,cmd);
    }
    const MOCK_STAT:&[u8]=b"STAT:HDR_TYPES=2;HEVC_MAIN10=1;HDR10PLUS_DECODE=0\n";

    #[test]
    fn decoder_activity_requires_negotiated_modern_and_is_not_retained(){
        const ACTIVITY:&[u8]=b"STAT:HDR_TYPES=2;HEVC_MAIN10=1;EXT_CAPS_V1=3;DEC_ACTIVITY_V1=4,1,100,2000,1,0,20,1,0,10,2,8;DEC_INPUT_BYTES_V1=4,1,1000000;ROT_SOURCE=GAME\n";
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr=listener.local_addr().unwrap();
        let worker=thread::spawn(move||{
            let(mut socket,_)=listener.accept().unwrap();
            expect_command(&mut socket,b"HELLO_V2\n");socket.write_all(b"KEEPALIVE\n").unwrap();
            expect_command(&mut socket,b"GET_STAT\n");socket.write_all(ACTIVITY).unwrap();
            drop(socket);
            let(mut legacy,_)=listener.accept().unwrap();
            expect_command(&mut legacy,b"GET_STAT\n");legacy.write_all(ACTIVITY).unwrap();
        });
        let mut tcp=PhoneTcp::default();
        let current=tcp.query(addr,&ProbeCancel::default()).unwrap();
        assert_eq!(current.decoder_activity.unwrap().input_bytes,Some(1000000));
        assert_eq!(current.extension_flags_at(Instant::now()),Some((true,true)));
        assert_eq!(current.rotation_source_at(Instant::now()),Some(RotationSource::Game));
        // Unnegotiated legacy parses existing capabilities but strips this grouped field.
        let legacy=query_tcp_deadline(addr,Instant::now()+TCP_POLL_BUDGET,&ProbeCancel::default()).unwrap();
        assert!(legacy.decoder_activity.is_none());
        assert_eq!(legacy.extension_flags_at(Instant::now()),None);
        assert_eq!(legacy.rotation_source_at(Instant::now()),None);
        worker.join().unwrap();
        let key=PhoneKey::Usb{serial:"TEST".into()};
        let mut cache=Cache::default();cache.select(Some(key.clone()));
        cache.update(key.clone(),Instant::now(),Some(current.clone()));
        assert!(cache.retained().unwrap().decoder_activity.is_none());
        assert_eq!(cache.retained().unwrap().extension_flags_at(Instant::now()),None);
        cache.idle=true;cache.update(key,Instant::now(),Some(current));
        assert!(cache.current(Instant::now()).unwrap().decoder_activity.is_none());
        assert_eq!(cache.current(Instant::now()).unwrap().extension_flags_at(Instant::now()),None);
        cache.select(Some(PhoneKey::Usb{serial:"OTHER".into()}));
        assert!(cache.current(Instant::now()).is_none());
    }
    #[test]
    fn rotation_source_is_modern_exact_and_request_bound() {
        let start=Instant::now();
        let reply=start+Duration::from_millis(100);
        for (raw,expected) in [("GAME",RotationSource::Game),("FUSED",RotationSource::Fused),("UNKNOWN",RotationSource::Unknown)] {
            let text=format!("STAT:ROT_SOURCE={raw}");
            let caps=Capabilities::parse_modern(&text,start,reply).unwrap();
            assert_eq!(caps.rotation_source_at(reply),Some(expected));
            assert_eq!(caps.rotation_source_at(start),None);
            assert_eq!(caps.rotation_source_at(start+SAMPLE_TTL-Duration::from_millis(1)),Some(expected));
            assert_eq!(caps.rotation_source_at(start+SAMPLE_TTL),None);
            assert_eq!(caps.rotation_source_after(reply,start),Some(expected));
            assert_eq!(caps.rotation_source_after(reply,start+Duration::from_millis(1)),None);
            assert_eq!(caps.rotation_source_at(start+SAMPLE_TTL+Duration::from_millis(1)),None);
            assert_eq!(Capabilities::parse(&text).unwrap().rotation_source_at(reply),None);
        }
        for text in ["STAT:DISPLAY_HZ=60","STAT:ROT_SOURCE=","STAT:ROT_SOURCE=game","STAT:ROT_SOURCE=GAME ",
                     "STAT:ROT_SOURCE= GAME","STAT:ROT_SOURCE=vendor-123","STAT:ROT_SOURCE=GAME;ROT_SOURCE=GAME",
                     "STAT:ROT_SOURCE=GAME;ROT_SOURCE=FUSED","STAT:ROT_SOURCE;ROT_SOURCE=GAME","STAT:ROT_SOURCE =FUSED;ROT_SOURCE=GAME"] {
            assert_eq!(Capabilities::parse_modern(text,start,reply).unwrap().rotation_source_at(reply),None);
        }
        assert_eq!(Capabilities::parse_modern("STAT:ROT_SOURCE=GAME",reply,start).unwrap().rotation_source_at(reply),None);
        assert_eq!(Capabilities::parse_modern("STAT:ROT_SOURCE=GAME",start,start+TCP_POLL_BUDGET+Duration::from_millis(1)).unwrap().rotation_source_at(reply),None);
    }

    #[test]
    fn rotation_source_not_retained_idle_paused_or_other_phone() {
        let now=Instant::now();
        let caps=Capabilities::parse_modern("STAT:HDR_TYPES=2;HEVC_MAIN10=1;ROT_SOURCE=GAME",now,now).unwrap();
        let key=PhoneKey::Usb{serial:"SYNTHETIC_1".into()};
        let mut probe=Probe::default();probe.cache.select(Some(key.clone()));
        probe.cache.update(key.clone(),now,Some(caps.clone()));
        assert_eq!(probe.cache.current(now).unwrap().rotation_source_at(now),Some(RotationSource::Game));
        assert_eq!(probe.cache.retained().unwrap().rotation_source_at(now),None);
        let paused=probe.tick_controlled(Some(key.clone()),now,PathBuf::new(),false,false).unwrap();
        assert_eq!(paused.rotation_source_at(now),None);
        probe.cache.idle=true;probe.cache.update(key.clone(),now,Some(caps));
        assert_eq!(probe.cache.current(now).unwrap().rotation_source_at(now),None);
        probe.cache.select(Some(PhoneKey::Usb{serial:"SYNTHETIC_2".into()}));
        assert!(probe.cache.current(now).is_none());
    }

    #[test]
    fn control_trip_is_modern_current_only_not_retained_or_idle(){
        let t=Instant::now();let received=t+Duration::from_millis(10);
        let text="STAT:HDR_TYPES=2;HEVC_MAIN10=1;EXT_CAPS_V1=7";
        let caps=Capabilities::parse_modern(text,t,received).unwrap();
        assert!(caps.control_trip.unwrap().current_after(received,t).is_some());
        assert!(caps.control_trip.unwrap().current_after(received,t+Duration::from_millis(1)).is_none());
        assert!(Capabilities::parse(text).unwrap().control_trip.is_none());
        assert!(Capabilities::parse_modern("STAT:HDR_TYPES=2;HEVC_MAIN10=1",t,received).unwrap().control_trip.is_none());
        assert!(Capabilities::parse_modern("STAT:HDR_TYPES=2;HEVC_MAIN10=1;EXT_CAPS_V1=7;EXT_CAPS_V1=7",t,received).unwrap().control_trip.is_none());
        assert!(Capabilities::parse_modern(text,t,t+Duration::from_millis(351)).unwrap().control_trip.is_none());
        let key=PhoneKey::Usb{serial:"SYNTHETIC_1".into()};let mut p=Probe::default();p.cache.select(Some(key.clone()));p.cache.update(key.clone(),received,Some(caps.clone()));
        assert!(p.cache.current(received).unwrap().control_trip.is_some());assert!(p.cache.retained().unwrap().control_trip.is_none());
        assert!(p.tick_controlled(Some(key.clone()),received,PathBuf::new(),false,false).unwrap().control_trip.is_none());
        p.cache.idle=true;p.cache.update(key.clone(),received,Some(caps));assert!(p.cache.current(received).unwrap().control_trip.is_none());
        p.cache.select(Some(PhoneKey::Usb{serial:"SYNTHETIC_OTHER".into()}));assert!(p.cache.current(received).is_none());
    }

    #[test]
    fn actual_negotiated_get_stat_timing_no_extra_queries(){
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();let address=listener.local_addr().unwrap();
        let worker=thread::spawn(move||{let(mut s,_)=listener.accept().unwrap();expect_command(&mut s,b"HELLO_V2\n");s.write_all(b"KEEPALIVE\n").unwrap();
            for _ in 0..2{expect_command(&mut s,b"GET_STAT\n");s.write_all(b"STAT:HDR_TYPES=2;HEVC_MAIN10=1;EXT_CAPS_V1=7\n").unwrap();}
            let mut end=[0u8;1];assert_eq!(s.read(&mut end).unwrap(),0);
            let(mut legacy,_)=listener.accept().unwrap();expect_command(&mut legacy,b"GET_STAT\n");legacy.write_all(b"STAT:HDR_TYPES=2;HEVC_MAIN10=1;EXT_CAPS_V1=7\n").unwrap();});
        let mut tcp=PhoneTcp::default();let before=Instant::now();let a=tcp.query(address,&ProbeCancel::default()).unwrap().control_trip.unwrap();
        let b=tcp.query(address,&ProbeCancel::default()).unwrap().control_trip.unwrap();assert_ne!(a,b);assert!(a.current_after(Instant::now(),before).is_some());assert!(b.current_after(Instant::now(),before).is_some());
        tcp.reset();assert!(query_tcp(address).unwrap().control_trip.is_none());worker.join().unwrap();
    }

    #[test]
    fn extension_bitmap_is_strict_and_age_is_request_bound() {
        let start=Instant::now();
        let reply=start+Duration::from_millis(100);
        for (raw,expected) in [("0",(false,false)),("1",(true,false)),("2",(false,true)),("3",(true,true)),("4294967295",(true,true))] {
            let text=format!("STAT:EXT_CAPS_V1={raw}");
            let caps=Capabilities::parse_modern(&text,start,reply).unwrap();
            assert_eq!(caps.extension_flags_at(reply),Some(expected));
            assert_eq!(caps.extension_flags_at(start+SAMPLE_TTL),Some(expected));
            assert_eq!(caps.extension_flags_at(start+SAMPLE_TTL+Duration::from_millis(1)),None);
            assert_eq!(caps.extension_flags_at(start),None);
            assert_eq!(Capabilities::parse(&text).unwrap().extension_flags_at(reply),None);
        }
        for text in ["STAT:EXT_CAPS_V2=3","STAT:EXT_CAPS_V1=03","STAT:EXT_CAPS_V1=+3","STAT:EXT_CAPS_V1=4294967296",
                     "STAT:EXT_CAPS_V1=3;EXT_CAPS_V1=3","STAT:EXT_CAPS_V1;EXT_CAPS_V1=3","STAT:EXT_CAPS_V1=",
                     "STAT:EXT_CAPS_V1=3x","STAT:EXT_CAPS_V1=-1","STAT:EXT_CAPS_V1=3 "] {
            assert_eq!(Capabilities::parse_modern(text,start,reply).unwrap().extension_flags_at(reply),None);
        }
        let text="STAT:EXT_CAPS_V1=3";
        assert_eq!(Capabilities::parse_modern(text,reply,start).unwrap().extension_flags_at(reply),None);
        assert_eq!(Capabilities::parse_modern(text,start,start+TCP_POLL_BUDGET+Duration::from_millis(1)).unwrap().extension_flags_at(reply),None);

    }
    #[test]
    fn install_identity_requires_modern_capability_exact_uuid_and_request_freshness() {
        const A:&str="12345678-9abc-4def-8123-456789abcdef";
        let start=Instant::now();let received=start+Duration::from_millis(100);
        let good=format!("STAT:HDR_TYPES=2;HEVC_MAIN10=1;EXT_CAPS_V1=7;INSTALL_UUID_V1={A}");
        let caps=Capabilities::parse_modern(&good,start,received).unwrap();
        assert!(caps.install_id_at(received).is_some());
        assert_eq!(caps.install_id_at(received),caps.install_id_at(start+SAMPLE_TTL));
        assert!(caps.install_id_at(start).is_none());
        assert!(caps.install_id_at(start+SAMPLE_TTL+Duration::from_millis(1)).is_none());
        assert!(!format!("{caps:?}").contains(A));
        assert!(Capabilities::parse(&good).unwrap().install_id_at(received).is_none());
        for bad in [format!("STAT:INSTALL_UUID_V1={A}"),format!("STAT:EXT_CAPS_V1=3;INSTALL_UUID_V1={A}"),
                    format!("{good};INSTALL_UUID_V1={A}"),format!("{good};INSTALL_UUID_V1"),
                    format!("{good};EXT_CAPS_V1=7"),format!("STAT:EXT_CAPS_V1=7;INSTALL_UUID_V1= {A}"),
                    format!("{good} "),good.replace("-4def-","-1def-"),good.replace("-8123-","-7123-"),
                    good.replace(A,&A.to_ascii_uppercase()),good.replace("EXT_CAPS_V1","EXT_CAPS_V2")] {
            assert!(Capabilities::parse_modern(&bad,start,received).unwrap().install_id_at(received).is_none());
        }
        assert!(Capabilities::parse_modern(&good,received,start).unwrap().install_id_at(received).is_none());
        assert!(Capabilities::parse_modern(&good,start,start+TCP_POLL_BUDGET+Duration::from_millis(1)).unwrap().install_id_at(received).is_none());
    }

    #[test]
    fn install_identity_never_retained_idle_paused_or_cross_selection() {
        const A:&str="12345678-9abc-4def-8123-456789abcdef";
        const B:&str="abcdef01-2345-4678-9abc-def012345678";
        let now=Instant::now();
        let key=PhoneKey::Usb{serial:"TEST_INSTALL_1".into()};
        let other=PhoneKey::Usb{serial:"TEST_INSTALL_2".into()};
        let text=|id:&str|format!("STAT:HDR_TYPES=2;HEVC_MAIN10=1;EXT_CAPS_V1=7;INSTALL_UUID_V1={id}");
        let fresh=|id:&str|Capabilities::parse_modern(&text(id),now,now);
        let mut probe=Probe::default();probe.cache.select(Some(key.clone()));
        probe.cache.update(key.clone(),now,fresh(A));
        let a=probe.cache.current(now).unwrap().install_id_at(now).unwrap();
        assert!(probe.cache.retained().unwrap().install_id_at(now).is_none());
        probe.cache.update(key.clone(),now,fresh(B)); // same route, different installation
        assert_ne!(probe.cache.current(now).unwrap().install_id_at(now),Some(a));
        probe.cache.update(key.clone(),now,Capabilities::parse_modern("STAT:HDR_TYPES=2;HEVC_MAIN10=1;EXT_CAPS_V1=7",now,now));
        assert!(probe.cache.current(now).unwrap().install_id_at(now).is_none()); // revoked/omitted
        probe.cache.update(key.clone(),now,fresh(A));
        assert!(probe.tick_controlled(Some(key.clone()),now,PathBuf::new(),false,false).unwrap().install_id_at(now).is_none());
        probe.cache.idle=true;probe.cache.update(key.clone(),now,fresh(A));
        assert!(probe.cache.current(now).unwrap().install_id_at(now).is_none());
        probe.cache.select(Some(other));probe.cache.update(key,now,fresh(A));
        assert!(probe.cache.current(now).is_none() && probe.cache.retained().is_none());
    }

    #[test]
    fn tcp_keepalive_reuses_only_negotiated_selected_stream_and_closes_on_reset() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address=listener.local_addr().unwrap();
        let worker=thread::spawn(move || {
            let (mut client,_)=listener.accept().unwrap();
            expect_command(&mut client,b"HELLO_V2\n");
            client.write_all(b"KEEP").unwrap();client.write_all(b"ALIVE\n").unwrap();
            for _ in 0..2 {
                expect_command(&mut client,b"GET_STAT\n");
                client.write_all(MOCK_STAT).unwrap();
            }
            // Explicit selection reset must close the retained stream.
            let mut end=[0u8;1];assert_eq!(client.read(&mut end).unwrap(),0);
        });
        let mut probe=Probe::default();
        for _ in 0..2 {
            assert!(probe.tcp.query(address,&ProbeCancel::default()).unwrap().supports_mode("hevc_hdr10"));
        }
        assert!(probe.tcp.live.is_some());
        probe.clear_selection();
        assert!(probe.tcp.live.is_none()&&probe.tcp.address.is_none());
        worker.join().unwrap();
    }
    #[test]
    fn tcp_keepalive_busy_recovers_after_cooldown_without_poll_handshake_storm() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address=listener.local_addr().unwrap();
        let worker=thread::spawn(move || {
            let (mut first,_)=listener.accept().unwrap();
            expect_command(&mut first,b"HELLO_V2\n");first.write_all(b"HELLO_V2:UNAVAILABLE\n").unwrap();
            let mut end=[0u8;1];assert_eq!(first.read(&mut end).unwrap(),0);
            for _ in 0..2 {
                let (mut legacy,_)=listener.accept().unwrap();
                expect_command(&mut legacy,b"GET_STAT\n");legacy.write_all(MOCK_STAT).unwrap();
            }
            // After the synthetic scheduling clock advances, a newly available
            // persistent slot is negotiated and reused on the same connection.
            let (mut modern,_)=listener.accept().unwrap();
            expect_command(&mut modern,b"HELLO_V2\n");modern.write_all(b"KEEPALIVE\n").unwrap();
            for _ in 0..2 {expect_command(&mut modern,b"GET_STAT\n");modern.write_all(MOCK_STAT).unwrap();}
        });
        let mut tcp=PhoneTcp::default();let now=Instant::now();
        assert!(tcp.query_at(address,&ProbeCancel::default(),now).is_some());
        assert_eq!(tcp.hello_after,Some(now+Duration::from_secs(4)));
        assert!(tcp.query_at(address,&ProbeCancel::default(),now+Duration::from_secs(2)).is_some());
        assert!(tcp.live.is_none());
        assert!(tcp.query_at(address,&ProbeCancel::default(),now+Duration::from_secs(4)).is_some());
        assert!(tcp.live.is_some()&&tcp.hello_after.is_none()&&tcp.hello_failures==0);
        assert!(tcp.query_at(address,&ProbeCancel::default(),now+Duration::from_secs(5)).is_some());
        worker.join().unwrap();
    }
    #[test]
    fn tcp_keepalive_actual_legacy_stat_is_slowly_reprobed_not_permanently_latched() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address=listener.local_addr().unwrap();
        let worker=thread::spawn(move || {
            for _ in 0..2 {
                let (mut first,_)=listener.accept().unwrap();
                expect_command(&mut first,b"HELLO_V2\n");first.write_all(MOCK_STAT).unwrap();
                let mut end=[0u8;1];assert_eq!(first.read(&mut end).unwrap(),0);
                let (mut legacy,_)=listener.accept().unwrap();
                expect_command(&mut legacy,b"GET_STAT\n");legacy.write_all(MOCK_STAT).unwrap();
            }
        });
        let mut tcp=PhoneTcp::default();let now=Instant::now();
        assert!(tcp.query_at(address,&ProbeCancel::default(),now).is_some());
        assert_eq!(tcp.hello_after,Some(now+Duration::from_secs(60)));
        assert!(tcp.query_at(address,&ProbeCancel::default(),now+Duration::from_secs(60)).is_some());
        assert_eq!(tcp.hello_after,Some(now+Duration::from_secs(120)));
        worker.join().unwrap();
    }
    #[test]
    fn tcp_failed_negotiations_backoff_is_bounded_even_without_fallback_success() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address=listener.local_addr().unwrap();
        let worker=thread::spawn(move || {
            let (mut first,_)=listener.accept().unwrap();
            expect_command(&mut first,b"HELLO_V2\n");first.write_all(b"malformed\n").unwrap();
            let (mut fallback,_)=listener.accept().unwrap();
            expect_command(&mut fallback,b"GET_STAT\n");
            let _=fallback.shutdown(Shutdown::Both);
            let (mut only_stat,_)=listener.accept().unwrap();
            expect_command(&mut only_stat,b"GET_STAT\n");only_stat.write_all(MOCK_STAT).unwrap();
        });
        let mut tcp=PhoneTcp::default();let now=Instant::now();
        assert!(tcp.query_at(address,&ProbeCancel::default(),now).is_none());
        assert_eq!(tcp.hello_after,Some(now+Duration::from_secs(4)));
        assert!(tcp.query_at(address,&ProbeCancel::default(),now+Duration::from_secs(1)).is_some());
        worker.join().unwrap();
        for secs in [8,16,30,30,30] {
            tcp.defer_hello(now,false);assert_eq!(tcp.hello_after,Some(now+Duration::from_secs(secs)));
        }
        tcp.reset();assert!(tcp.hello_after.is_none()&&tcp.hello_failures==0);
    }
    #[test]
    fn tcp_hello_timeout_uses_one_fresh_stat_with_transient_cooldown() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address=listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let (ready_tx,ready_rx)=mpsc::channel();
        let worker=thread::spawn(move || {
            // Bound fixture accept as well as command reads, so a failed client
            // cannot leave an indefinitely blocked fixture thread.
            let accept=|| {
                let deadline=Instant::now()+Duration::from_secs(2);
                loop {
                    match listener.accept() {
                        Ok((socket,_))=>{socket.set_nonblocking(false).unwrap();break socket;}
                        Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{
                            assert!(Instant::now()<deadline,"fixture accept timed out");
                            thread::sleep(Duration::from_millis(1));
                        }
                        Err(e)=>panic!("fixture accept failed: {e}"),
                    }
                }
            };
            ready_tx.send(()).unwrap();
            let mut delayed=accept();
            expect_command(&mut delayed,b"HELLO_V2\n");
            // Never acknowledge HELLO. Verify the abandoned socket closes
            // independently; waiting for its close must not consume the fresh
            // STAT budget. Windows may report a reset instead of a FIN here.
            let closed=thread::spawn(move || {
                let mut end=[0u8;1];
                match delayed.read(&mut end) {
                    Ok(0)=>{},
                    Err(e) if e.kind()==std::io::ErrorKind::ConnectionReset=>{},
                    result=>panic!("expected abandoned HELLO close without further bytes: {result:?}"),
                }
            });
            let mut fresh=accept();
            expect_command(&mut fresh,b"GET_STAT\n");
            fresh.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
            fresh.write_all(MOCK_STAT).unwrap();
            let mut end=[0u8;1];assert_eq!(fresh.read(&mut end).unwrap(),0);
            closed.join().unwrap();
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let mut tcp=PhoneTcp::default();let now=Instant::now();
        let mut attempts=0;
        assert!(tcp.query_at_with_connect(address,&ProbeCancel::default(),now,|addr,deadline,cancel|{
            attempts+=1;
            connect_checked(addr,deadline,cancel)
        }).is_some());
        assert_eq!(attempts,2); // one HELLO connection, one fresh STAT connection
        assert!(tcp.live.is_none());
        assert_eq!(tcp.hello_after,Some(now+Duration::from_secs(4)));
        worker.join().unwrap();
    }
    #[test]
    fn abandoned_hello_closes_original_even_without_cancel_clone() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address=listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let worker=thread::spawn(move||{
            let next=||{
                let deadline=Instant::now()+Duration::from_secs(2);
                loop{
                    match listener.accept(){
                        Ok((socket,_))=>{socket.set_nonblocking(false).unwrap();break socket;}
                        Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{
                            assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(1));
                        }
                        Err(e)=>panic!("fixture accept: {e}"),
                    }
                }
            };
            let mut hello=next();
            expect_command(&mut hello,b"HELLO_V2\n");
            let check=thread::spawn(move||{
                let mut end=[0u8;1];
                match hello.read(&mut end){
                    Ok(0)=>{},
                    Err(e) if e.kind()==std::io::ErrorKind::ConnectionReset=>{},
                    result=>panic!("original negotiation socket not closed: {result:?}"),
                }
            });
            let mut stat=next();
            expect_command(&mut stat,b"GET_STAT\n");
            stat.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
            stat.write_all(MOCK_STAT).unwrap();
            check.join().unwrap();
        });
        let mut tcp=PhoneTcp::default();
        let mut held=None;
        let mut attempts=0;
        let cancel=ProbeCancel::default();
        assert!(tcp.query_at_with_connect(address,&cancel,Instant::now(),|addr,deadline,cancel|{
            attempts+=1;
            if attempts==1 {
                let stream=TcpStream::connect_timeout(&addr,io_time_left(deadline,cancel)?).ok()?;
                held=Some(stream.try_clone().ok()?);
                Some(stream)
            }else{connect_checked(addr,deadline,cancel)}
        }).is_some());
        assert_eq!(attempts,2);
        assert!(held.is_some());
        worker.join().unwrap();
        drop(held); // still held when the server observed EOF
    }
    #[test]
    fn tcp_keepalive_eof_reconnects_with_new_negotiation() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address=listener.local_addr().unwrap();
        let worker=thread::spawn(move || {
            for _ in 0..2 {
                let (mut client,_)=listener.accept().unwrap();
                expect_command(&mut client,b"HELLO_V2\n");client.write_all(b"KEEPALIVE\n").unwrap();
                expect_command(&mut client,b"GET_STAT\n");client.write_all(MOCK_STAT).unwrap();
                let _=client.shutdown(Shutdown::Both);
            }
        });
        let mut tcp=PhoneTcp::default();
        assert!(tcp.query(address,&ProbeCancel::default()).is_some());
        assert!(tcp.query(address,&ProbeCancel::default()).is_some());
        worker.join().unwrap();
    }
    #[test]
    fn tcp_pending_selection_cancel_interrupts_read_and_does_not_fallback() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address=listener.local_addr().unwrap();
        let (ready_tx,ready_rx)=mpsc::channel();
        let server=thread::spawn(move || {
            let (mut client,_)=listener.accept().unwrap();
            expect_command(&mut client,b"HELLO_V2\n");ready_tx.send(()).unwrap();
            let mut end=[0u8;1];assert_eq!(client.read(&mut end).unwrap(),0);
        });
        let cancel=Arc::new(ProbeCancel::default());let worker_cancel=Arc::clone(&cancel);
        let worker=thread::spawn(move || PhoneTcp::default().query(address,&worker_cancel));
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let mut probe=Probe::default();probe.pending_cancel=Some(cancel);
        probe.clear_selection();
        assert!(worker.join().unwrap().is_none());
        server.join().unwrap();
    }

    #[test]
    fn tcp_probe_reads_status_from_mock_selected_endpoint() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            let mut request = [0; 9];
            client.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"GET_STAT\n");
            client.write_all(b"STAT:HDR_TYPES=2;HEVC_MAIN10=1;HDR10PLUS_DECODE=0\n").unwrap();
        });
        assert!(query_tcp(address).unwrap().supports_mode("hevc_hdr10"));
        worker.join().unwrap();
    }
}
