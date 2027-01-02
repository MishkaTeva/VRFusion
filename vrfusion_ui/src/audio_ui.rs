//! Session-scoped endpoint selection. Endpoint enumeration is read-only;
//! actual audio routing/launch belongs exclusively to Start_VR_Session.ps1.
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const MAX_LIST_BYTES: usize = 64 * 1024;
const MAX_ENDPOINTS: usize = 128;
const SCAN_BUDGET: Duration = Duration::from_secs(4);
use crate::CREATE_NO_WINDOW;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanError {
    Missing,
    Failed,
    TimedOut,
    Malformed,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && !id.starts_with('-')
        && id.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
}

pub fn parse_endpoints(bytes: &[u8]) -> Result<Vec<Endpoint>, ScanError> {
    if bytes.len() > MAX_LIST_BYTES { return Err(ScanError::Malformed); }
    let text = std::str::from_utf8(bytes).map_err(|_| ScanError::Malformed)?;
    let mut list: Vec<Endpoint> = Vec::new();
    for line in text.lines() {
        if line.is_empty() { continue; }
        let mut fields = line.split('\t');
        if fields.next() != Some("VRAUDIO_ENDPOINT") { return Err(ScanError::Malformed); }
        let id = fields.next().filter(|v| valid_id(v)).ok_or(ScanError::Malformed)?;
        let name = fields.next().filter(|v| !v.trim().is_empty() && v.len() <= 1024
            && !v.chars().any(|c| c.is_control())).ok_or(ScanError::Malformed)?;
        if fields.next().is_some() { return Err(ScanError::Malformed); }
        // Defense in depth: no virtual Voicemeeter routing offered by the UI.
        if name.to_lowercase().contains("voicemeeter") || id.to_ascii_lowercase().contains("voicemeeter") { continue; }
        if list.len() >= MAX_ENDPOINTS || list.iter().any(|e| e.id == id) { return Err(ScanError::Malformed); }
        list.push(Endpoint { id: id.into(), name: name.into() });
    }
    list.sort_by(|a,b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
    Ok(list)
}

/// Keep labels distinguishable at the actual selector width, not only in a
/// tooltip. IDs remain opaque selection values and never appear in labels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EndpointLabel {
    pub short: String,
    pub full: String,
}

fn truncate_label(value: &str, chars: usize) -> String {
    if value.chars().count() <= chars { value.to_owned() }
    else { format!("{}…", value.chars().take(chars.saturating_sub(1)).collect::<String>()) }
}

pub fn endpoint_labels(endpoints: &[Endpoint], max_chars: usize, none_label: &str) -> Vec<EndpointLabel> {
    let width = max_chars.clamp(10, 52);
    let mut labels: Vec<_> = endpoints.iter().map(|endpoint| EndpointLabel {
        short: truncate_label(&endpoint.name, width), full: endpoint.name.clone(),
    }).collect();
    let mut visible = std::collections::HashSet::new();
    visible.insert(truncate_label(none_label, width).to_lowercase());
    let ambiguous = labels.iter().any(|label| !visible.insert(label.short.to_lowercase()));
    if !ambiguous { return labels; }

    // Number the whole list when ambiguity exists. Otherwise an ordinary
    // friendly name like "[1] Headphones" could collide with a prefixed
    // label. Rank by exact stable ID, never by scan/display iteration order.
    let mut order: Vec<_> = (0..endpoints.len()).collect();
    order.sort_by(|&a, &b| endpoints[a].id.cmp(&endpoints[b].id));
    for (rank, index) in order.into_iter().enumerate() {
        let prefix = format!("[{}] ", rank + 1);
        let budget = width.saturating_sub(prefix.chars().count());
        labels[index] = EndpointLabel {
            short: format!("{prefix}{}", truncate_label(&endpoints[index].name, budget)),
            full: format!("{prefix}{}", endpoints[index].name),
        };
    }
    labels
}

/// Match only the user-visible, untruncated labels. Compute labels from the
/// complete list before filtering so duplicate ranks and exact IDs never change.
pub fn endpoint_filter_indices(labels: &[EndpointLabel], query: &str) -> Vec<usize> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    labels.iter().enumerate().filter_map(|(i, label)| {
        let full = label.full.to_lowercase();
        terms.iter().all(|term| full.contains(term)).then_some(i)
    }).collect()
}

pub fn helper_path(root: &Path) -> PathBuf {
    root.join("tools").join("pc_audio").join("vrfusion_audio_bridge.exe")
}

fn scan_remaining(started: Instant, now: Instant) -> Result<Duration, ScanError> {
    now.checked_duration_since(started).and_then(|elapsed| SCAN_BUDGET.checked_sub(elapsed))
        .filter(|left| !left.is_zero()).ok_or(ScanError::TimedOut)
}

fn enumerate(root: PathBuf, started: Instant) -> Result<Vec<Endpoint>, ScanError> {
    let path = helper_path(&root);
    if !path.is_file() { return Err(ScanError::Missing); }
    scan_remaining(started, Instant::now())?;
    let mut child = Command::new(path)
        .arg("--list-endpoints")
        .current_dir(root)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn().map_err(|_| ScanError::Failed)?;
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => { let _ = child.kill(); let _ = child.wait(); return Err(ScanError::Failed); }
    };
    let (tx, rx) = mpsc::channel();
    if thread::Builder::new().name("vrfusion-audio-list-io".into()).spawn(move || {
        let mut data = Vec::new();
        let result = stdout.take((MAX_LIST_BYTES + 1) as u64).read_to_end(&mut data)
            .map(|_| data).map_err(|_| ScanError::Failed);
        let _ = tx.send(result);
    }).is_err() {
        let _ = child.kill(); let _ = child.wait(); return Err(ScanError::Failed);
    }
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => { scan_remaining(started, Instant::now())?; break status; }
            Ok(None) => match scan_remaining(started, Instant::now()) {
                Ok(left) => thread::sleep(left.min(Duration::from_millis(30))),
                Err(error) => { let _ = child.kill(); let _ = child.wait(); return Err(error); }
            },
            Err(_) => { let _ = child.kill(); let _ = child.wait(); return Err(ScanError::Failed); }
        }
    };
    if !status.success() { return Err(ScanError::Failed); }
    // The stdout grace period must not renew the original scan budget.
    let wait = scan_remaining(started, Instant::now())?.min(Duration::from_millis(250));
    let data = rx.recv_timeout(wait).map_err(|_| ScanError::TimedOut)??;
    scan_remaining(started, Instant::now())?;
    let parsed = parse_endpoints(&data);
    scan_remaining(started, Instant::now())?;
    parsed
}

pub struct EndpointScan(Receiver<Result<Vec<Endpoint>, ScanError>>);
impl EndpointScan {
    pub fn start(root: PathBuf) -> Result<Self, ScanError> {
        let started = Instant::now();
        let (tx, rx) = mpsc::channel();
        thread::Builder::new().name("vrfusion-audio-list".into())
            .spawn(move || { let _ = tx.send(enumerate(root, started)); })
            .map_err(|_| ScanError::Failed)?;
        Ok(Self(rx))
    }
    pub fn poll(&self) -> Option<Result<Vec<Endpoint>, ScanError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(ScanError::Failed)),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Selection {
    pub playback_endpoint: Option<String>,
    pub mic: bool,
    pub mic_render_endpoint: Option<String>,
}

impl Selection {
    pub fn enabled(&self) -> bool { self.playback_endpoint.is_some() || self.mic }
    pub fn valid(&self) -> bool {
        self.playback_endpoint.as_deref().map_or(true, valid_id)
            && self.mic_render_endpoint.as_deref().map_or(true, |v| self.mic && valid_id(v))
            && !(self.playback_endpoint.is_some() && self.playback_endpoint == self.mic_render_endpoint)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub playback: bool,
    pub playback_endpoint: Option<String>,
    pub mic: bool,
    pub mic_render_endpoint: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DraftError {
    PlaybackEndpoint,
    MicRenderEndpoint,
    HelperMissing,
    FeedbackRoute,
    PhoneUnverified,
    PhoneUpdateRequired,
    MicReconfirm,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneAudioSupport { Unknown, Unsupported, Supported }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MicBinding {
    Usb(String),
    Wifi(String),
}
impl MicBinding {
    pub fn from_key(key: &crate::phone_hdr::PhoneKey) -> Self {
        use crate::phone_hdr::PhoneKey;
        match key {
            PhoneKey::Usb { serial } | PhoneKey::UsbLan { serial, .. } => Self::Usb(serial.clone()),
            PhoneKey::Wifi { target, .. } => Self::Wifi(target.clone()),
        }
    }
    pub fn persistent_authorizes(&self, key: &crate::phone_hdr::PhoneKey) -> bool {
        // Only a current, selected physical USB serial is stable across CC
        // restarts. A Wi-Fi ADB endpoint/IP is a route, not a physical identity.
        matches!((self, Self::from_key(key)), (Self::Usb(a), Self::Usb(b)) if a == &b)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub draft: Draft,
    pub mic_binding: Option<MicBinding>,
}

fn hex_encode(value: Option<&str>) -> String {
    use std::fmt::Write;
    let Some(value) = value else { return "-".into() };
    let mut result = String::new();
    for byte in value.bytes() { let _ = write!(result, "{byte:02x}"); }
    result
}
fn hex_decode(value: &str) -> Option<Option<String>> {
    if value == "-" { return Some(None); }
    if value.is_empty() || value.len() > 1024 || value.len() % 2 != 0
        || !value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { return None; }
    let bytes: Vec<u8> = (0..value.len()).step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i+2],16)).collect::<Result<_,_>>().ok()?;
    Some(Some(String::from_utf8(bytes).ok()?))
}
use crate::valid_usb_serial;
fn valid_wifi_target(v: &str) -> bool {
    v.len() <= 128 && (v.parse::<std::net::IpAddr>().is_ok()
        || v.parse::<std::net::SocketAddr>().is_ok_and(|v| v.port() != 0))
}
impl Preferences {
    /// A single versioned ASCII field in the existing UI JSON. Endpoint IDs
    /// are opaque; hex encoding preserves them exactly without JSON escaping.
    pub fn encode(&self) -> String {
        let binding = self.mic_binding.as_ref().map(|binding| match binding {
            MicBinding::Usb(v) => format!("u:{v}"),
            MicBinding::Wifi(v) => format!("w:{v}"),
        });
        format!("1|{}|{}|{}|{}|{}", u8::from(self.draft.playback),
            hex_encode(self.draft.playback_endpoint.as_deref()), u8::from(self.draft.mic),
            hex_encode(self.draft.mic_render_endpoint.as_deref()), hex_encode(binding.as_deref()))
    }
    fn decode(value: &str) -> Option<Self> {
        let fields: Vec<&str> = value.split('|').collect();
        if fields.len() != 6 || fields[0] != "1" { return None; }
        let flag = |v| match v { "0" => Some(false), "1" => Some(true), _ => None };
        let endpoint = |v| {
            let id = hex_decode(v)?;
            if id.as_deref().map_or(true,valid_id) { Some(id) } else { None }
        };
        let playback = flag(fields[1])?;
        let mic = flag(fields[3])?;
        let mic_binding = match hex_decode(fields[5])? {
            None => None,
            Some(value) => {
                let (kind, key) = value.split_once(':')?;
                match kind {
                    "u" if valid_usb_serial(key) => Some(MicBinding::Usb(key.into())),
                    "w" if valid_wifi_target(key) => Some(MicBinding::Wifi(key.into())),
                    _ => return None,
                }
            }
        };
        Some(Self { draft: Draft { playback, mic, playback_endpoint: endpoint(fields[2])?,
            mic_render_endpoint: endpoint(fields[4])? }, mic_binding: if mic { mic_binding } else { None } })
    }

    pub fn from_ui_json(text: &str) -> Self {
        // No migration from legacy mic_on/audio mute. Duplicate/invalid fields
        // fail closed; only our versioned, explicitly saved key is accepted.
        let key = r#""audio_preferences_v1""#;
        let mut hits = text.match_indices(key);
        let Some((pos,_)) = hits.next() else { return Self::default() };
        if hits.next().is_some() { return Self::default(); }
        let rest = text[pos + key.len()..].trim_start();
        let value = rest.strip_prefix(':').map(str::trim_start).and_then(|v| v.strip_prefix('"'))
            .and_then(|v| v.split_once('"')).filter(|(_, trailing)| {
                let trailing = trailing.trim_start();
                trailing.starts_with(',') || trailing.starts_with('}')
            }).map(|(value,_)| value);
        value.and_then(Self::decode).unwrap_or_default()
    }

    pub fn mic_authorized(&self, key: Option<&crate::phone_hdr::PhoneKey>,
                          runtime_key: Option<&crate::phone_hdr::PhoneKey>) -> bool {
        let Some(key) = key else { return false };
        let Some(binding) = &self.mic_binding else { return false };
        binding.persistent_authorizes(key)
            || (binding == &MicBinding::from_key(key) && runtime_key == Some(key))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effective {
    pub selection: Selection,
    pub playback_warning: Option<DraftError>,
    pub mic_warning: Option<DraftError>,
}

impl Draft {
    pub fn effective(&self, endpoints: &[Endpoint], helper_present: bool,
                     support: PhoneAudioSupport, mic_authorized: bool) -> Effective {
        let exists = |id: &str| endpoints.iter().any(|e| e.id == id && valid_id(&e.id));
        let prerequisite = if !helper_present { Some(DraftError::HelperMissing) } else {
            match support {
                PhoneAudioSupport::Unknown => Some(DraftError::PhoneUnverified),
                PhoneAudioSupport::Unsupported => Some(DraftError::PhoneUpdateRequired),
                PhoneAudioSupport::Supported => None,
            }
        };
        let mut result = Effective::default();
        if self.playback {
            result.playback_warning = prerequisite;
            if result.playback_warning.is_none() {
                result.selection.playback_endpoint = self.playback_endpoint.as_deref()
                    .filter(|v| exists(v)).map(str::to_owned);
                if result.selection.playback_endpoint.is_none() {
                    result.playback_warning = Some(DraftError::PlaybackEndpoint);
                }
            }
        }
        if self.mic {
            result.mic_warning = prerequisite;
            if result.mic_warning.is_none() && !mic_authorized {
                result.mic_warning = Some(DraftError::MicReconfirm);
            }
            if result.mic_warning.is_none() {
                match self.mic_render_endpoint.as_deref() {
                    Some(id) if exists(id) => result.selection.mic_render_endpoint = Some(id.into()),
                    Some(_) => result.mic_warning = Some(DraftError::MicRenderEndpoint),
                    None => (),
                }
            }
            if result.mic_warning.is_none() && result.selection.playback_endpoint.is_some()
                && result.selection.playback_endpoint == result.selection.mic_render_endpoint {
                result.mic_warning = Some(DraftError::FeedbackRoute);
            }
            result.selection.mic = result.mic_warning.is_none();
            if !result.selection.mic { result.selection.mic_render_endpoint = None; }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints_are_exact_utf8_render_records_and_no_voicemeeter() {
        let devices = parse_endpoints("VRAUDIO_ENDPOINT\t{0.0.0.00000000}.{A}\tHeadphones\r\nVRAUDIO_ENDPOINT\t{B}\tVoicemeeter Input\nVRAUDIO_ENDPOINT\t{C}\tSpeakers\n".as_bytes()).unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].id, "{0.0.0.00000000}.{A}");
        for malformed in [b"bad line".as_slice(), b"VRAUDIO_ENDPOINT\t\tName", b"VRAUDIO_ENDPOINT\t-X\tName",
            b"VRAUDIO_ENDPOINT\tA\tBad\tExtra", b"VRAUDIO_ENDPOINT\tA\tName\nVRAUDIO_ENDPOINT\tA\tDup"] {
            assert_eq!(parse_endpoints(malformed), Err(ScanError::Malformed));
        }
    }
    #[test]
    fn native_endpoint_bounds_and_control_name_contract() {
        let rows: String = (0..MAX_ENDPOINTS).map(|i| format!("VRAUDIO_ENDPOINT\t{{{i}}}\tName {i}\n")).collect();
        assert_eq!(parse_endpoints(rows.as_bytes()).unwrap().len(), MAX_ENDPOINTS);
        assert_eq!(parse_endpoints(format!("{rows}VRAUDIO_ENDPOINT\t{{extra}}\tName\n").as_bytes()), Err(ScanError::Malformed));
        assert!(parse_endpoints("VRAUDIO_ENDPOINT\t{A}\tName   with spaces\n".as_bytes()).is_ok());
        assert_eq!(parse_endpoints("VRAUDIO_ENDPOINT\t{A}\tBad\u{0085}Name\n".as_bytes()), Err(ScanError::Malformed));
    }
    #[test]
    fn endpoint_picker_disambiguates_visible_labels_without_exposing_ids() {
        let fixture = |id: &str, name: &str| Endpoint { id: id.into(), name: name.into() };
        let endpoints = vec![
            fixture("fixture-A-same-tail!", "Длинные наушники USB"),
            fixture("fixture-B-same-tail!", "Длинные наушники USB"),
            fixture("fixture-C-same-tail!", "Длинные наушники HDMI"),
            fixture("fixture-D-same-tail!", "[1] Длинные наушники"),
        ];
        for width in [10, 12, 19, 52] {
            let labels = endpoint_labels(&endpoints, width, "None");
            let unique: std::collections::HashSet<_> = labels.iter().map(|v| v.short.as_str()).collect();
            assert_eq!(unique.len(), endpoints.len());
            assert!(labels.iter().all(|v| v.short.chars().count() <= width && !v.full.contains("fixture-")));
            assert!(labels[0].short.starts_with("[1] ") && labels[1].short.starts_with("[2] "));
            assert_ne!(labels[0].full, labels[1].full);
            let mut reordered = endpoints.clone();
            reordered.reverse();
            let mut relabeled = endpoint_labels(&reordered, width, "None");
            relabeled.reverse();
            assert_eq!(labels, relabeled, "same endpoints retain exact labels on refresh");
        }
        let plain = [fixture("x", "Speakers"), fixture("y", "Headphones")];
        assert_eq!(endpoint_labels(&plain, 10, "None").iter().map(|l| l.short.as_str()).collect::<Vec<_>>(),
            vec!["Speakers", "Headphones"]);
        let prefix_only = [fixture("x","Shared long name A"), fixture("y","Shared long name B")];
        assert_ne!(endpoint_labels(&prefix_only, 10, "None")[0].short, endpoint_labels(&prefix_only, 10, "None")[1].short);
        let none_collision = [fixture("x","None")];
        assert_eq!(endpoint_labels(&none_collision, 10, "None")[0].short, "[1] None");
        let case_collision = [fixture("x","Speakers"),fixture("y","SPEAKERS")];
        assert!(endpoint_labels(&case_collision,10,"None")[0].short.starts_with("[1] "));
    }
    #[test]
    fn endpoint_picker_labels_all_128_endpoints_at_minimum_width() {
        let endpoints: Vec<_> = (0..MAX_ENDPOINTS).map(|i| Endpoint {
            id: format!("ID{i:03}"), name: "Very long duplicate endpoint".into(),
        }).collect();
        let labels = endpoint_labels(&endpoints, 10, "None");
        assert!(labels.iter().all(|l| l.short.chars().count() <= 10));
        assert_eq!(labels.iter().map(|l| l.short.as_str()).collect::<std::collections::HashSet<_>>().len(), MAX_ENDPOINTS);
        assert!(labels.last().unwrap().short.starts_with("[128] "));
    }
    #[test]
    fn endpoint_scan_deadline_covers_worker_wait_and_output_without_renewal() {
        let start = Instant::now();
        assert_eq!(scan_remaining(start, start), Ok(Duration::from_secs(4)));
        assert_eq!(scan_remaining(start, start + Duration::from_millis(3750)), Ok(Duration::from_millis(250)));
        assert_eq!(scan_remaining(start, start + Duration::from_millis(3999)), Ok(Duration::from_millis(1)));
        assert_eq!(scan_remaining(start, start + SCAN_BUDGET - Duration::from_nanos(1)), Ok(Duration::from_nanos(1)));
        assert_eq!(scan_remaining(start, start + SCAN_BUDGET), Err(ScanError::TimedOut));
        assert_eq!(scan_remaining(start, start + SCAN_BUDGET + Duration::from_millis(1)), Err(ScanError::TimedOut));
        assert_eq!(scan_remaining(start, start - Duration::from_millis(1)), Err(ScanError::TimedOut));
    }
    #[test]
    fn endpoint_search_uses_full_names_without_reindexing_or_opaque_ids() {
        let endpoints = vec![
            Endpoint { id: "private-one".into(), name: "USB Headphones - long shared name".into() },
            Endpoint { id: "private-two".into(), name: "USB Headphones - long shared name".into() },
            Endpoint { id: "private-three".into(), name: "Динамики Bluetooth".into() },
        ];
        let labels = endpoint_labels(&endpoints, 10, "None");
        assert_eq!(endpoint_filter_indices(&labels, ""), vec![0, 1, 2]);
        assert_eq!(endpoint_filter_indices(&labels, "  "), vec![0, 1, 2]);
        assert_eq!(endpoint_filter_indices(&labels, "  LONG  usb  "), vec![0, 1]);
        assert_eq!(endpoint_filter_indices(&labels, "[3] shared"), vec![1]);
        assert_eq!(endpoint_filter_indices(&labels, "ДИНАМИКИ blue"), vec![2]);
        assert!(endpoint_filter_indices(&labels, "private-three").is_empty());
        assert!(endpoint_filter_indices(&labels, "speaker").is_empty());
        assert_ne!(labels[0].short, labels[1].short);
        assert_eq!(endpoints[1].id, "private-two");
    }
    #[test]
    fn selections_are_opt_in_verified_and_explicit_with_feedback_guard() {
        let devices = parse_endpoints(b"VRAUDIO_ENDPOINT\t{A}\tPlayback\nVRAUDIO_ENDPOINT\t{B}\tMic speaker\n").unwrap();
        let mut draft = Draft::default();
        let support = PhoneAudioSupport::Supported;
        assert_eq!(draft.effective(&devices, false, support, false), Effective::default());
        draft.playback = true;
        assert_eq!(draft.effective(&devices,true,support,false).playback_warning, Some(DraftError::PlaybackEndpoint));
        draft.playback_endpoint = Some("{A}".into());
        assert_eq!(draft.effective(&devices,false,support,false).playback_warning, Some(DraftError::HelperMissing));
        assert_eq!(draft.effective(&devices,true,PhoneAudioSupport::Unsupported,false).playback_warning, Some(DraftError::PhoneUpdateRequired));
        draft.mic = true;
        assert_eq!(draft.effective(&devices,true,support,false).mic_warning, Some(DraftError::MicReconfirm));
        assert!(draft.effective(&devices,true,support,false).selection.playback_endpoint.is_some());
        assert!(!draft.effective(&devices,true,support,false).selection.mic);
        assert!(draft.effective(&devices,true,support,true).selection.mic);
        draft.mic_render_endpoint = Some("{A}".into());
        assert_eq!(draft.effective(&devices,true,support,true).mic_warning, Some(DraftError::FeedbackRoute));
        draft.mic_render_endpoint = Some("{B}".into());
        assert_eq!(draft.effective(&devices,true,support,true).selection.mic_render_endpoint.as_deref(), Some("{B}"));
        // Unavailable output must not silently become receive-only.
        draft.mic_render_endpoint = Some("{missing}".into());
        let result = draft.effective(&devices,true,support,true);
        assert_eq!(result.mic_warning,Some(DraftError::MicRenderEndpoint));
        assert!(!result.selection.mic);
    }

    #[test]
    fn saved_prefs_roundtrip_and_no_legacy_migration() {
        let prefs = Preferences { draft: Draft { playback: true, mic: true,
            playback_endpoint: Some("{A}\\device".into()), mic_render_endpoint: Some("{B}".into()) },
            mic_binding: Some(MicBinding::Usb("serial_123".into())) };
        let config = format!("{{\n\"audio_preferences_v1\":\"{}\"\n}}",prefs.encode());
        assert_eq!(Preferences::from_ui_json(&config),prefs);
        assert_eq!(Preferences::from_ui_json("{\"mic_on\":true,\"phone_audio_muted\":false}"),Preferences::default());
        assert_eq!(Preferences::from_ui_json("{\"audio_preferences_v1\":\"bad\"}"),Preferences::default());
        let duplicated = format!("{{\"audio_preferences_v1\":\"{}\",\"audio_preferences_v1\":\"{}\"}}",prefs.encode(),prefs.encode());
        assert_eq!(Preferences::from_ui_json(&duplicated),Preferences::default());
    }

    #[test]
    fn mic_preference_is_bound_to_physical_usb_or_current_wifi_opt_in() {
        use crate::phone_hdr::PhoneKey;
        let usb = PhoneKey::Usb { serial: "serialA".into() };
        let usb_lan = PhoneKey::UsbLan { serial: "serialA".into(), ip: "192.168.10.2".parse().unwrap() };
        let other_usb = PhoneKey::Usb { serial: "serialB".into() };
        let wifi = PhoneKey::Wifi { target: "192.168.10.2".into(), ip: "192.168.10.2".parse().unwrap(), connected_serial: None };
        let changed_wifi = PhoneKey::Wifi { target: "192.168.10.2".into(), ip: "192.168.10.2".parse().unwrap(), connected_serial: Some("192.168.10.2:5555".into()) };
        let mut prefs = Preferences { draft: Draft { mic:true,..Default::default() }, mic_binding: Some(MicBinding::from_key(&usb)) };
        assert!(prefs.mic_authorized(Some(&usb),None));
        assert!(prefs.mic_authorized(Some(&usb_lan),None));
        assert!(!prefs.mic_authorized(Some(&other_usb),None));
        assert!(!prefs.mic_authorized(Some(&wifi),None));
        prefs.mic_binding = Some(MicBinding::from_key(&wifi));
        assert!(!prefs.mic_authorized(Some(&wifi),None));
        assert!(prefs.mic_authorized(Some(&wifi),Some(&wifi)));
        assert!(!prefs.mic_authorized(Some(&changed_wifi),Some(&wifi)));
        assert!(!prefs.mic_authorized(None,Some(&wifi)));
    }
}
