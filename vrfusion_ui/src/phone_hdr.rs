//! Capability discovery from the selected phone, independent of the driver's last-known IP.
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant, SystemTime},
};

use crate::PHONE_PORT;
const QUERY_TIMEOUT: Duration = Duration::from_millis(350);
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
        if now.saturating_duration_since(at) <= DOVI_CAP_TTL { result } else { None }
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
                retained.dovi_p81_requested=None; retained.dovi_p81_active=None;
                self.last_verified=Some((at,retained));
            }
            self.sample = caps.map(|caps| (at, caps));
        }
    }

    fn retained(&self) -> Option<&Capabilities> {
        self.last_verified.as_ref().map(|(_, caps)| caps)
    }

    fn current(&self, now: Instant) -> Option<&Capabilities> {
        let (at, caps) = self.sample.as_ref()?;
        (now.saturating_duration_since(*at) <= if self.idle { IDLE_CAPS_TTL } else { SAMPLE_TTL }).then_some(caps)
    }
}

type ProbeReply = (u64, PhoneKey, Instant, Option<Capabilities>);

#[derive(Default)]
pub(crate) struct Probe {
    cache: Cache,
    pending: Option<Receiver<ProbeReply>>,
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

    pub(crate) fn last_verified(&self) -> Option<Capabilities> { self.cache.retained().cloned() }

    pub(crate) fn clear_selection(&mut self) {
        self.cache.select(None);
        self.reset_idle_refresh();
    }

    pub(crate) fn reset_idle_refresh(&mut self) {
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
        let changed = self.cache.select(key.clone());
        if changed || self.cache.idle != idle {
            self.cache.idle = idle;
            self.cache.sample = None;
            self.last_query = None;
            self.idle_failures = 0;
            self.generation = self.generation.wrapping_add(1);
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((generation, key, at, caps)) => {
                    self.pending = None;
                    if generation == self.generation {
                        if caps.is_some() {
                            self.idle_failures = 0;
                        } else if idle && matches!(key, PhoneKey::Usb { .. }) {
                            self.idle_failures = self.idle_failures.saturating_add(1);
                        }
                        self.cache.update(key, at, caps);
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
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
                    if thread::Builder::new().name("vrfusion-phone-hdr".into()).spawn(move || {
                        let caps = if idle {
                            match &key {
                                PhoneKey::Usb { serial } => query_usb(&adb, serial),
                                PhoneKey::UsbLan { serial, .. } => key
                                    .idle_caps_ip()
                                    .and_then(crate::lan_discovery::query_selected_caps)
                                    .and_then(|status| Capabilities::parse(&status))
                                    .or_else(|| query_usb(&adb, serial)),
                                PhoneKey::Wifi { .. } => key
                                    .idle_caps_ip()
                                    .and_then(crate::lan_discovery::query_selected_caps)
                                    .and_then(|status| Capabilities::parse(&status)),
                            }
                        } else {
                            query_phone(&adb, &key)
                        };
                        let _ = tx.send((generation, key, Instant::now(), caps));
                    }).is_ok() { self.pending = Some(rx); }
                }
            }
        }
        self.cache.current(now).cloned()
    }
}

fn query_tcp(address: SocketAddr) -> Option<Capabilities> {
    let mut stream = TcpStream::connect_timeout(&address, QUERY_TIMEOUT).ok()?;
    stream.set_write_timeout(Some(QUERY_TIMEOUT)).ok()?;
    stream.write_all(b"GET_STAT\n").ok()?;
    let deadline = Instant::now() + QUERY_TIMEOUT;
    let mut reply = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if remaining.is_zero() { return None; }
        stream.set_read_timeout(Some(remaining)).ok()?;
        let n = stream.read(&mut buf).ok()?;
        if n == 0 { break; }
        reply.extend_from_slice(&buf[..n]);
        if reply.len() > 4096 { return None; }
        if let Some(i) = reply.iter().position(|b| *b == b'\n') {
            reply.truncate(i);
            break;
        }
    }
    Capabilities::parse(std::str::from_utf8(&reply).ok()?)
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

fn query_phone(adb: &Path, key: &PhoneKey) -> Option<Capabilities> {
    match key {
        PhoneKey::Wifi { ip, .. } => {
            let addr = SocketAddr::new(*ip, PHONE_PORT);
            query_tcp(addr).or_else(|| query_udp(addr))
        }
        PhoneKey::Usb { serial } | PhoneKey::UsbLan { serial, .. } => query_usb(adb, serial),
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

fn query_usb(adb: &Path, serial: &str) -> Option<Capabilities> {
    query_usb_with(serial, |args| run_adb(adb, args), query_tcp)
}

fn query_usb_with(
    serial: &str,
    mut run: impl FnMut(&[&str]) -> Option<String>,
    mut query: impl FnMut(SocketAddr) -> Option<Capabilities>,
) -> Option<Capabilities> {
    // Reconfirm the exact selected transport; never guess a device or reuse another's forward.
    if run(&["-s", serial, "get-state"]).as_deref() != Some("device") { return None; }
    if run(&["forward", "--list"]).as_deref().is_some_and(|text| confirmed_forward(text, serial, PHONE_PORT)) {
        return query(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), PHONE_PORT));
    }
    // ADB allocates an unused local port. Only the exact confirmed created port is removed.
    let port = run(&["-s", serial, "forward", "--no-rebind", "tcp:0", "tcp:9552"])?
        .parse::<u16>().ok().filter(|port| *port >= 1024 && *port != PHONE_PORT)?;
    let address = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
    let forward = format!("tcp:{port}");
    let result = query(address);
    let _ = run(&["-s", serial, "forward", "--remove", &forward]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let reply = query_usb_with("USB1", |args| {
            commands.push(args.iter().map(|arg| arg.to_string()).collect());
            match args {
                ["-s", "USB1", "get-state"] => Some("device".into()),
                ["forward", "--list"] => Some("OTHER tcp:9552 tcp:9552".into()),
                ["-s", "USB1", "forward", "--no-rebind", "tcp:0", "tcp:9552"] => Some("49152".into()),
                ["-s", "USB1", "forward", "--remove", "tcp:49152"] => Some(String::new()),
                _ => panic!("unexpected {args:?}"),
            }
        }, |addr| {
            assert_eq!(addr, "127.0.0.1:49152".parse().unwrap());
            None
        });
        assert!(reply.is_none());
        assert_eq!(commands.len(), 4);
        let caps = query_usb_with("USB1", |args| match args {
            ["-s", "USB1", "get-state"] => Some("device".into()),
            ["forward", "--list"] => Some("USB1 tcp:9552 tcp:9552".into()),
            _ => panic!("existing forward must not be modified: {args:?}"),
        }, |addr| {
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
