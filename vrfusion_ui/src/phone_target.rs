//! Exact current phone selection and driver-binding logic.
use crate::{adb_auto, phone_hdr, valid_usb_serial, AppState};
use crate::adb_auto::Status as AdbStatus;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

pub(super) fn parse_driver_binding(text: &str) -> Option<Option<Ipv4Addr>> {
    if text.len()>=256 || !text.is_ascii() {return None;}
    let body = text.strip_prefix("IMU_SESSION:")?;
    let (mut bound,mut ip,mut left)=(None,None,None);
    for field in body.split(';') {
        // Modern additive IMU_AGE can be malformed without granting motion
        // evidence; retain the independently validated route/lease fields.
        if field=="IMU_AGE"{continue;}
        let (key,value)=field.split_once('=')?;
        let slot=match key {"BOUND"=>&mut bound,"IP"=>&mut ip,"LEFT_MS"=>&mut left,_=>continue};
        if slot.replace(value).is_some(){return None;}
    }
    let bound=bound?;
    if let Some(raw)=left {
        let remaining=raw.parse::<u64>().ok()?;
        if raw!=remaining.to_string() || remaining>6000 || (bound=="0")!=(remaining==0){return None;}
    }
    match (bound, ip?) {
        ("0", "") => Some(None),
        ("1", value) => value.parse::<Ipv4Addr>().ok()
            .filter(|v| adb_auto::allowed_wifi_ip(IpAddr::V4(*v))).map(Some),
        _ => None,
    }
}

// Local driver lease proof, independent of legacy status/phone selection.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ProfileBinding {
    pub(super) ip: Ipv4Addr,
    epoch: String,
    received: Instant,
    pub(super) deadline: Instant,
    // Independent coherent accepted-packet liveness; never profile lease authority.
    imu_deadline: Option<Instant>,
}
impl ProfileBinding {
    pub(super) fn current_at(&self, now: Instant) -> bool {
        self.received <= now && now < self.deadline
    }
    pub(super) fn imu_deadline_at(&self,now:Instant)->Option<Instant>{
        self.current_at(now).then_some(())?;
        self.imu_deadline.filter(|deadline|now<*deadline)
    }
    pub(super) fn same_epoch(&self, other: &Self) -> bool {
        self.ip == other.ip && self.epoch == other.epoch
    }
}

fn exact_hex(s: &str, len: usize) -> bool {
    s.len()==len && s.bytes().all(|b|matches!(b,b'0'..=b'9'|b'a'..=b'f')) && s.bytes().any(|b|b!=b'0')
}
#[cfg(windows)]
pub(super) fn binding_nonce() -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom,BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut bytes=[0u8;8];
    let status=unsafe{BCryptGenRandom(std::ptr::null_mut(),bytes.as_mut_ptr(),bytes.len() as u32,BCRYPT_USE_SYSTEM_PREFERRED_RNG)};
    (status==0 && bytes.iter().any(|v|*v!=0)).then(||bytes.iter().map(|b|format!("{b:02x}")).collect())
}
#[cfg(not(windows))]
pub(super) fn binding_nonce() -> Option<String>{None}

/// A correlated response can report a bound route even when lease proof is
/// unavailable (old/malformed/expired evidence never grants profile authority).
/// Capture the deadline at request start, not receipt; waiting cannot extend it.
pub(super) fn parse_profile_binding(text:&str, nonce:&str, requested:Instant, received:Instant)
    -> Option<(Option<Ipv4Addr>,Option<ProfileBinding>)> {
    if text.len()>=256 || !text.is_ascii() || !exact_hex(nonce,16) || received<requested {return None;}
    let body=text.strip_prefix("IMU_SESSION:")?;
    let (mut req,mut epoch,mut left,mut bound_raw,mut ip_raw)=(None,None,None,None,None);
    let mut imu_age=None;let mut imu_age_seen=false;
    for field in body.split(';') {
        if field=="IMU_AGE" {imu_age_seen=true;imu_age=None;continue;}
        let (key,value)=field.split_once('=')?;
        // Older modern drivers omit this additive field. Missing, malformed
        // or duplicate age has no measurement authority, but does not revoke
        // an otherwise valid lease-only optical/profile proof.
        if key=="IMU_AGE" {
            if imu_age_seen {imu_age=None;} else {
                imu_age=value.parse::<u64>().ok().filter(|n|*n<=99999&&value==n.to_string());
                imu_age_seen=true;
            }
            continue;
        }
        let slot=match key {"REQ"=>&mut req,"EPOCH"=>&mut epoch,"LEFT_MS"=>&mut left,"BOUND"=>&mut bound_raw,"IP"=>&mut ip_raw,_=>continue};
        if slot.replace(value).is_some(){return None;}
    }
    if req?!=nonce{return None;}
    let ip=parse_driver_binding(text)?;
    let left=left?;
    let epoch=epoch?;
    if ip.is_none() {
        // Unbound modern replies carry empty epoch and zero remaining lease.
        return (bound_raw?=="0" && ip_raw?.is_empty() && left=="0" && epoch.is_empty()).then_some((None,None));
    }
    let ip=ip?;
    if left.is_empty() || !left.bytes().all(|b|b.is_ascii_digit()) || left.starts_with('0') {return None;}
    let ms=left.parse::<u64>().ok()?;
    if !(1..=6000).contains(&ms){return None;}
    let deadline=requested.checked_add(Duration::from_millis(ms.min(2000)))?;
    if epoch.is_empty() || received>=deadline{return Some((Some(ip),None));}
    if !exact_hex(epoch,32){return None;}
    let imu_deadline=imu_age.filter(|age|*age<2000)
        .and_then(|age|requested.checked_add(Duration::from_millis((2000-age).min(ms))))
        .map(|at|at.min(deadline)).filter(|at|received<*at);
    Some((Some(ip),Some(ProfileBinding{ip,epoch:epoch.into(),received,deadline,imu_deadline})))
}

pub(super) fn current_driver_binding(st: &AppState, now: Instant) -> Option<Ipv4Addr> {
    if st.driver_binding_fault {return None;}
    st.driver_binding.and_then(|(at, ip)| {
        (now.checked_duration_since(at)? <= Duration::from_secs(2)).then_some(ip).flatten()
    })
}

pub(super) fn driver_binding_receipt_in_future(st: &AppState, now: Instant) -> bool {
    st.driver_binding.is_some_and(|(at, _)| now < at)
}

/// Only the exact modern nonce/epoch lease response can bind an accepted
/// IMU packet age to this selected phone; legacy STAT is a display hint.
pub(super) fn measured_imu_deadline(st:&AppState,now:Instant)->Option<Instant>{
    if st.driver_binding_fault {return None;}
    let ip=st.phone_ip.parse::<Ipv4Addr>().ok()?;
    let (at,bound)=st.driver_binding?;
    if bound!=Some(ip)||now.checked_duration_since(at)? >= Duration::from_secs(2){return None;}
    let proof=st.driver_profile_binding.as_ref()?;
    if proof.ip!=ip{return None;}
    proof.imu_deadline_at(now)
}

pub(super) fn apply_adb_snapshot(st: &mut AppState, status: AdbStatus, preview: bool) -> AdbStatus {
    st.serial.clear();
    st.batt = None;
    st.batt_charging = false;
    st.phone_ip.clear();
    let selected_ip = exact_adb_target(&st.adb_target).and_then(|(_, ip)| ip);
    let now=Instant::now();
    let bound_ip = current_driver_binding(st, now);
    // An explicitly selected endpoint is authoritative. A blank single-USB
    // mode may use the driver's verified bound IP, but an explicit serial
    // only gets the address confirmed by that serial's own ADB query.
    let mut control_ip = selected_ip.or_else(|| {
        if st.adb_target.is_empty() { bound_ip.map(IpAddr::V4) } else { None }
    });
    let status = if preview || st.adb_target.is_empty() || st.lan_selection { AdbStatus::Disabled } else { status };
    if let AdbStatus::Connected { endpoint, ip, control_ip: device_ip, battery, charging } = &status {
        if !adb_auto::matches_connected_target(&st.adb_target, endpoint, *ip) {
            st.phone_connected = false;
            return AdbStatus::Waiting;
        }
        st.serial.clone_from(endpoint);
        st.batt = *battery;
        st.batt_charging = *charging;
        if control_ip.is_none() { control_ip = *device_ip; }
    }
    // With another active driver/phone binding, never send settings to the
    // selected-but-inactive phone. Keep its explicit selection unchanged.
    let matches_binding = !st.driver_binding_fault && !driver_binding_receipt_in_future(st, now) && bound_ip.is_none_or(|ip| control_ip == Some(IpAddr::V4(ip)));
    if !preview && matches_binding {
        if let Some(ip) = control_ip { st.phone_ip = ip.to_string(); }
    }
    st.phone_connected = !preview && matches_binding && (!st.serial.is_empty() || measured_imu_deadline(st,now).is_some());
    status
}

pub(super) fn start_destination(st: &AppState) -> Option<(Option<String>, Option<String>)> {
    if st.driver_binding_fault {return None;}
    if st.adb_target.is_empty() {
        return Some((None, None)); // Explicit single-USB mode.
    }
    let (target, ip) = exact_adb_target(&st.adb_target)?;
    // A bare IP authorizes fresh discovery, not a particular ADB transport.
    // Android can replace the cached service name or port before Start runs.
    if let Ok(address) = st.adb_target.parse::<IpAddr>() {
        return Some((None, Some(address.to_string())));
    }
    // An explicitly configured port is a strict choice. Never turn it into
    // bare-IP discovery because the local ADB status is stale or unready.
    if let Some(address) = ip {
        return Some((Some(target), Some(address.to_string())));
    }
    let serial = adb_auto::matches_connected_target(&st.adb_target, &st.serial, ip).then(|| st.serial.clone());
    serial.map(|serial| (Some(serial), None))
}

pub(super) fn selected_phone_key(st: &AppState, preview: bool) -> Option<phone_hdr::PhoneKey> {
    if preview || st.adb_target.is_empty() { return None; }
    let (target, ip) = exact_adb_target(&st.adb_target)?;
    if let Some(ip) = ip {
        let connected_serial = (!st.lan_selection && adb_auto::matches_connected_target(&st.adb_target, &st.serial, Some(ip)))
            .then(|| st.serial.clone());
        return Some(phone_hdr::PhoneKey::Wifi { target, ip, connected_serial });
    }
    // A selected USB serial is accepted only if the current ADB status confirms it.
    adb_auto::matches_connected_target(&st.adb_target, &st.serial, None)
        .then(|| phone_hdr::PhoneKey::Usb { serial: st.serial.clone() })
}

/// The exact current ADB status is the only permissible source of a USB
/// phone's WLAN address. Never derive it from a prior driver/phone binding.
pub(super) fn capability_phone_key(st: &AppState, status: &AdbStatus, preview: bool) -> Option<phone_hdr::PhoneKey> {
    let key=selected_phone_key(st,preview)?;
    if let phone_hdr::PhoneKey::Usb {serial}=&key {
        if let AdbStatus::Connected {endpoint, ip: None, control_ip:Some(IpAddr::V4(ip)), ..}=status {
            if endpoint==serial && ip.is_private() {
                return Some(phone_hdr::PhoneKey::UsbLan {serial:serial.clone(),ip:*ip});
            }
        }
    }
    Some(key)
}

pub(super) fn exact_adb_target(value: &str) -> Option<(String, Option<IpAddr>)> {
    if let Ok(ip) = value.parse::<IpAddr>() {
        return adb_auto::allowed_wifi_ip(ip).then(|| (ip.to_string(), Some(ip)));
    }
    if let Ok(endpoint) = value.parse::<SocketAddr>() {
        return (endpoint.port() != 0 && adb_auto::allowed_wifi_ip(endpoint.ip()))
            .then(|| (endpoint.to_string(), Some(endpoint.ip())));
    }
    // A USB serial is an exact identifier, never a discovery pattern or a command flag.
    valid_usb_serial(value).then(|| (value.to_string(), None))
}
