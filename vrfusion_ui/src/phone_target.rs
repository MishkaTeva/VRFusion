//! Exact current phone selection and driver-binding logic.
use crate::{adb_auto, phone_hdr, valid_usb_serial, AppState};
use crate::adb_auto::Status as AdbStatus;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

pub(super) fn parse_driver_binding(text: &str) -> Option<Option<Ipv4Addr>> {
    let body = text.strip_prefix("IMU_SESSION:")?;
    let mut bound = None;
    let mut ip = None;
    for field in body.split(';') {
        if let Some(value) = field.strip_prefix("BOUND=") {
            if bound.replace(value).is_some() { return None; }
        } else if let Some(value) = field.strip_prefix("IP=") {
            if ip.replace(value).is_some() { return None; }
        }
    }
    match (bound?, ip?) {
        ("0", _) => Some(None),
        ("1", value) => value.parse::<Ipv4Addr>().ok()
            .filter(|v| adb_auto::allowed_wifi_ip(IpAddr::V4(*v))).map(Some),
        _ => None,
    }
}

pub(super) fn current_driver_binding(st: &AppState, now: Instant) -> Option<Ipv4Addr> {
    st.driver_binding.and_then(|(at, ip)| {
        (now.saturating_duration_since(at) <= Duration::from_secs(2)).then_some(ip).flatten()
    })
}

pub(super) fn apply_adb_snapshot(st: &mut AppState, status: AdbStatus, preview: bool) -> AdbStatus {
    st.serial.clear();
    st.batt = None;
    st.batt_charging = false;
    st.phone_ip.clear();
    let selected_ip = exact_adb_target(&st.adb_target).and_then(|(_, ip)| ip);
    let bound_ip = current_driver_binding(st, Instant::now());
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
    let matches_binding = bound_ip.is_none_or(|ip| control_ip == Some(IpAddr::V4(ip)));
    if !preview && matches_binding {
        if let Some(ip) = control_ip { st.phone_ip = ip.to_string(); }
    }
    st.phone_connected = !preview && matches_binding && (!st.serial.is_empty() || st.imu_alive);
    status
}

pub(super) fn start_destination(st: &AppState) -> Option<(Option<String>, Option<String>)> {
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
