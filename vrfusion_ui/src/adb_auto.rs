use std::{
    io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Disabled,
    Waiting,
    Unauthorized,
    Offline,
    Unavailable(String),
    Connected {
        endpoint: String,
        ip: Option<IpAddr>,
        // USB serial stays the device identity; this separately verified
        // Wi-Fi address is used for control, never as an ADB serial match.
        control_ip: Option<IpAddr>,
        battery: Option<i32>,
        charging: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    serial: String,
    ip: Option<IpAddr>,
    discover_port: bool,
}

pub(crate) fn allowed_wifi_ip(ip: IpAddr) -> bool {
    let IpAddr::V4(ip) = ip else {
        return false;
    };
    let octets = ip.octets();
    octets[0] != 0 && octets[0] < 224 && !ip.is_loopback() && octets != [192, 168, 31, 124]
}

impl Target {
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        let discover_port = value.parse::<IpAddr>().is_ok();
        let endpoint = value.parse::<SocketAddr>().ok().or_else(|| {
            value
                .parse::<IpAddr>()
                .ok()
                .map(|ip| SocketAddr::new(ip, 5555))
        });
        if let Some(endpoint) = endpoint {
            let ip = endpoint.ip();
            return (endpoint.port() != 0 && allowed_wifi_ip(ip)).then(|| Self {
                serial: endpoint.to_string(),
                ip: Some(ip),
                discover_port,
            });
        }
        // USB IDs are only matched literally and never passed to adb connect.
        crate::valid_usb_serial(value).then(|| Self {
            serial: value.to_owned(),
            ip: None,
            discover_port: false,
        })
    }
}

struct State {
    target_text: String,
    target: Option<Target>,
    revision: u64,
    status: Status,
    read_cancel: Option<Arc<crate::adb_client::Cancel>>,
}

pub(crate) struct AdbAuto {
    state: Arc<Mutex<State>>,
    wake: mpsc::SyncSender<()>,
}

impl AdbAuto {
    pub(crate) fn new(adb: PathBuf) -> Self {
        let state = Arc::new(Mutex::new(State {
            target_text: String::new(),
            target: None,
            revision: 0,
            status: Status::Disabled,
            read_cancel:None,
        }));
        let (wake, rx) = mpsc::sync_channel(1);
        let shared = Arc::clone(&state);
        thread::spawn(move || worker(adb, shared, rx));
        Self { state, wake }
    }

    pub(crate) fn set_target(&self, value: &str) {
        let value = value.trim();
        let mut state = crate::lock_unpoisoned(&self.state);
        if value == state.target_text {
            return;
        }
        if let Some(cancel)=state.read_cancel.take(){cancel.cancel();}
        state.target_text = value.to_owned();
        state.target = Target::parse(value);
        state.revision = state.revision.wrapping_add(1);
        state.status = if value.is_empty() {
            Status::Disabled
        } else if state.target.is_some() {
            Status::Waiting
        } else {
            Status::Unavailable("invalid ADB endpoint".into())
        };
        let _ = self.wake.try_send(());
    }

    pub(crate) fn retry_now(&self) {
        let mut state = crate::lock_unpoisoned(&self.state);
        if state.target.is_some() {
            if let Some(cancel)=state.read_cancel.take(){cancel.cancel();}
            state.revision = state.revision.wrapping_add(1);
            state.status = Status::Waiting;
            let _ = self.wake.try_send(());
        }
    }

    pub(crate) fn status(&self) -> Status {
        crate::lock_unpoisoned(&self.state).status.clone()
    }
}

impl Drop for AdbAuto {
    fn drop(&mut self) {
        let mut state = crate::lock_unpoisoned(&self.state);
        if let Some(cancel)=state.read_cancel.take(){cancel.cancel();}
        state.revision = state.revision.wrapping_add(1);
        state.target = None;
    }
}

fn worker(adb: PathBuf, state: Arc<Mutex<State>>, wake: mpsc::Receiver<()>) {
    const FIRST_RETRY: Duration = Duration::from_secs(2);
    const MAX_RETRY: Duration = Duration::from_secs(24);
    const HEALTH_CHECK: Duration = Duration::from_secs(10);
    let mut revision = 0;
    let mut retry = FIRST_RETRY;

    loop {
        // Collapse queued retries. The authoritative target is always the latest one.
        while wake.try_recv().is_ok() {}
        let cancel=Arc::new(crate::adb_client::Cancel::default());
        let (new_revision,target)={
            let mut state=crate::lock_unpoisoned(&state);
            if state.target.is_some(){state.read_cancel=Some(Arc::clone(&cancel));}
            (state.revision,state.target.clone())
        };
        if new_revision != revision {
            revision = new_revision;
            retry = FIRST_RETRY;
        }
        let Some(target) = target else {
            if wake.recv().is_err() {
                return;
            }
            continue;
        };
        let status = probe_target(&target, |args| {
            if crate::lock_unpoisoned(&state).revision != revision {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "ADB target changed",
                ));
            }
            run_adb(&adb,args,&cancel)
        });
        let delay = if matches!(status, Status::Connected { .. }) {
            retry = FIRST_RETRY;
            HEALTH_CHECK
        } else {
            let delay = retry;
            retry = (retry * 2).min(MAX_RETRY);
            delay
        };
        {
            let mut state = crate::lock_unpoisoned(&state);
            if state.revision != revision {
                continue;
            }
            state.read_cancel=None;
            state.status = status;
        }
        if matches!(
            wake.recv_timeout(delay),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ) {
            return;
        }
    }
}

struct Reply {
    success: bool,
    text: String,
}

#[derive(Debug, PartialEq, Eq)]
enum Transport {
    Device,
    Unauthorized,
    Offline,
    Busy,
    Missing,
}

fn transport(reply: &Reply) -> Transport {
    if reply.success && reply.text.lines().any(|line| line.trim() == "device") {
        return Transport::Device;
    }
    match crate::adb_client::classify_failure(&reply.text) {
        crate::adb_client::Rejection::Unauthorized=>Transport::Unauthorized,
        crate::adb_client::Rejection::Offline=>Transport::Offline,
        crate::adb_client::Rejection::Busy=>Transport::Busy,
        _=>Transport::Missing,
    }
}

fn wireless_service(text: &str, ip: IpAddr) -> Option<(String, String)> {
    const SERVICE: &str = "_adb-tls-connect._tcp";
    let mut matched = None;
    for row in text.lines() {
        let parts: Vec<_> = row.split_ascii_whitespace().collect();
        let [label, service, address] = parts.as_slice() else { continue };
        if service.trim_end_matches('.') != SERVICE { continue; }
        let Ok(address) = address.parse::<SocketAddr>() else { continue };
        if address.ip() != ip || address.port() == 0 { continue; }
        let label = label.trim_end_matches('.');
        if label.len() > 63 || !label.starts_with("adb-") ||
            !label.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) { continue; }
        let candidate = (format!("{label}.{SERVICE}"), address.to_string());
        if matched.as_ref().is_some_and(|existing| existing != &candidate) { return None; }
        matched = Some(candidate);
    }
    matched
}

pub(crate) fn matches_connected_target(value: &str, endpoint: &str, ip: Option<IpAddr>) -> bool {
    Target::parse(value).is_some_and(|target| target.ip == ip && (target.serial == endpoint || target.discover_port && (
        endpoint.parse::<SocketAddr>().is_ok_and(|addr| Some(addr.ip()) == ip && addr.port() != 0) ||
        endpoint.strip_suffix("._adb-tls-connect._tcp").is_some_and(|label| label.starts_with("adb-") && label.len() <= 63 &&
            label.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    )))
}

fn probe_target(target: &Target, mut adb: impl FnMut(&[&str]) -> io::Result<Reply>) -> Status {
    let get_state = ["-s", &target.serial, "get-state"];
    let result = (|| {
        let mut serial = target.serial.clone();
        let mut current = transport(&adb(&get_state)?);
        if matches!(current, Transport::Missing | Transport::Offline) && target.ip.is_some() {
            // Prefer a paired, advertised TLS endpoint for bare IP input. A
            // closed legacy port 5555 must not delay an already connected phone.
            let discovered = if target.discover_port { adb(&["mdns", "services"]).ok()
                .filter(|reply| reply.success)
                .and_then(|reply| wireless_service(&reply.text, target.ip.unwrap())) } else { None };
            if let Some((service, endpoint)) = discovered {
                serial = service;
                current = transport(&adb(&["-s", &serial, "get-state"])?);
                if matches!(current, Transport::Missing | Transport::Offline) {
                    // ADB may know the same phone by either service name or IP:port.
                    current = transport(&adb(&["-s", &endpoint, "get-state"])?);
                    if matches!(current, Transport::Missing | Transport::Offline) {
                        current = if transport(&adb(&["connect", &endpoint])?) == Transport::Unauthorized {
                            Transport::Unauthorized
                        } else {
                            transport(&adb(&["-s", &endpoint, "get-state"])?)
                        };
                        // Some ADB versions expose only the mDNS name after connecting.
                        if matches!(current, Transport::Missing | Transport::Offline) {
                            current = transport(&adb(&["-s", &serial, "get-state"])?);
                        } else {
                            serial = endpoint;
                        }
                    } else {
                        serial = endpoint;
                    }
                }
            } else {
                // Explicit IP:port or legacy 5555 fallback. Never pair here.
                current = if transport(&adb(&["connect", &target.serial])?) == Transport::Unauthorized {
                    Transport::Unauthorized
                } else {
                    transport(&adb(&get_state)?)
                };
            }
        }
        Ok(match current {
            Transport::Unauthorized => Status::Unauthorized,
            Transport::Offline => Status::Offline,
            Transport::Busy => Status::Unavailable("ADB host is busy".into()),
            Transport::Missing => Status::Waiting,
            Transport::Device => {
                let (battery, charging) =
                    adb(&["-s", &serial, "shell", "dumpsys", "battery"])
                        .ok()
                        .filter(|reply| reply.success)
                        .map(|reply| parse_battery(&reply.text))
                        .unwrap_or_default();
                let control_ip = target.ip.or_else(|| {
                    adb(&["-s", &serial, "shell", "ip", "-4", "addr", "show", "wlan0"])
                        .ok().filter(|reply| reply.success)
                        .and_then(|reply| parse_usb_wifi_ip(&reply.text))
                });
                Status::Connected {
                    endpoint: serial,
                    ip: target.ip,
                    control_ip,
                    battery,
                    charging,
                }
            }
        })
    })();
    result.unwrap_or_else(|e: io::Error| Status::Unavailable(e.to_string()))
}

fn parse_usb_wifi_ip(text: &str) -> Option<IpAddr> {
    let mut ips = text.lines().filter_map(|line| {
        let (address,prefix) = line.trim().strip_prefix("inet ")?.split_whitespace().next()?.split_once('/')?;
        if prefix.parse::<u8>().ok().filter(|n| *n <= 32).is_none() { return None; }
        let ip = address.parse::<IpAddr>().ok()?;
        allowed_wifi_ip(ip).then_some(ip)
    }).collect::<Vec<_>>();
    ips.sort(); ips.dedup();
    (ips.len() == 1).then(|| ips[0])
}

fn parse_battery(text: &str) -> (Option<i32>, bool) {
    let level = text
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("level:")
                .and_then(|value| value.trim().parse::<i32>().ok())
        })
        .filter(|level| (0..=100).contains(level));
    let charging = text.lines().any(|line| {
        matches!(
            line.trim(),
            "AC powered: true" | "USB powered: true" | "Wireless powered: true"
        )
    });
    (level, charging)
}

fn smart_state_reply(result:Result<String,crate::adb_client::Error>)->io::Result<Option<Reply>> {
    use crate::adb_client::{Error,Rejection};
    match result {
        Ok(state)=>Ok(Some(Reply{success:true,text:state})),
        Err(Error::Unavailable)=>Ok(None), // only this class may use existing CLI fallback
        Err(Error::Rejected(kind))=>Ok(Some(Reply{success:false,text:match kind {
            Rejection::Unauthorized=>"unauthorized",
            Rejection::Offline=>"offline",
            Rejection::Busy=>"busy",
            Rejection::Other=>"",
        }.into()})),
        Err(Error::Timeout)=>Err(io::Error::new(io::ErrorKind::TimedOut,"ADB host response timed out")),
        Err(Error::Busy)=>Err(io::Error::new(io::ErrorKind::WouldBlock,"ADB host is busy")),
        Err(Error::Protocol)=>Err(io::Error::new(io::ErrorKind::InvalidData,"Invalid ADB host response")),
        Err(Error::Canceled)=>Err(io::Error::new(io::ErrorKind::Interrupted,"ADB target changed")),
    }
}

fn run_adb(adb: &Path, args: &[&str],cancel:&crate::adb_client::Cancel) -> io::Result<Reply> {
    if cancel.canceled(){return Err(io::Error::new(io::ErrorKind::Interrupted,"ADB target changed"));}
    if let ["-s",serial,"get-state"]=args {
        // Only exact USB IDs; Wi-Fi IP/mDNS and all shell/control actions retain
        // the existing CLI transport behavior.
        if crate::valid_usb_serial(serial) {
            if let Some(reply)=smart_state_reply(crate::adb_client::get_state(serial,cancel))?{return Ok(reply);}
            if cancel.canceled(){return Err(io::Error::new(io::ErrorKind::Interrupted,"ADB target changed"));}
        }
    }
    let out = crate::run_process_with_timeout(adb, args, Duration::from_secs(6), true)?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.stderr.is_empty() {
        text.push('\n');
        text.push_str(&String::from_utf8_lossy(&out.stderr));
    }
    Ok(Reply {
        success: out.status.success(),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    #[test]
    fn smart_state_preserves_denial_and_only_unavailable_allows_cli() {
        use crate::adb_client::{Error,Rejection};
        assert_eq!(transport(&smart_state_reply(Ok("device".into())).unwrap().unwrap()),Transport::Device);
        assert_eq!(transport(&smart_state_reply(Err(Error::Rejected(Rejection::Unauthorized))).unwrap().unwrap()),Transport::Unauthorized);
        assert_eq!(transport(&smart_state_reply(Err(Error::Rejected(Rejection::Offline))).unwrap().unwrap()),Transport::Offline);
        assert_eq!(transport(&smart_state_reply(Err(Error::Rejected(Rejection::Other))).unwrap().unwrap()),Transport::Missing);
        assert!(smart_state_reply(Err(Error::Unavailable)).unwrap().is_none());
        assert_eq!(smart_state_reply(Err(Error::Timeout)).err().unwrap().kind(),io::ErrorKind::TimedOut);
        assert_eq!(smart_state_reply(Err(Error::Busy)).err().unwrap().kind(),io::ErrorKind::WouldBlock);
        assert_eq!(transport(&Reply{success:false,text:"error: device 'offline-phone' not found".into()}),Transport::Missing);
        assert_eq!(transport(&Reply{success:false,text:"error: device 'unauthorized-phone' not found".into()}),Transport::Missing);
        assert_eq!(transport(&Reply{success:false,text:"error: device busy".into()}),Transport::Busy);
        assert!(smart_state_reply(Err(Error::Protocol)).is_err());
        assert!(smart_state_reply(Err(Error::Canceled)).is_err());
    }


    fn scripted(target: &str, responses: &[(&str, bool, &str)]) -> Status {
        let mut expected = VecDeque::from(responses.to_vec());
        let status = probe_target(&Target::parse(target).unwrap(), |args| {
            let (command, success, text) = expected.pop_front().expect("unexpected ADB call");
            assert_eq!(args.join(" "), command);
            Ok(Reply {
                success,
                text: text.into(),
            })
        });
        assert!(expected.is_empty());
        status
    }

    #[test]
    fn exact_wifi_reconnect_with_no_other_candidate() {
        let status = scripted(
            "192.0.2.6",
            &[
                (
                    "-s 192.0.2.6:5555 get-state",
                    false,
                    "error: device not found",
                ),
                ("mdns services", false, "not available"),
                (
                    "connect 192.0.2.6:5555",
                    true,
                    "connected to 192.0.2.6:5555",
                ),
                ("-s 192.0.2.6:5555 get-state", true, "device\r\n"),
                (
                    "-s 192.0.2.6:5555 shell dumpsys battery",
                    true,
                    "level: 75\nUSB powered: true",
                ),
            ],
        );
        assert_eq!(
            status,
            Status::Connected {
                endpoint: "192.0.2.6:5555".into(),
                ip: Some("192.0.2.6".parse().unwrap()),
                control_ip: Some("192.0.2.6".parse().unwrap()),
                battery: Some(75),
                charging: true,
            }
        );
    }

    #[test]
    fn unauthorized_is_not_reconnected_or_paired() {
        assert_eq!(
            scripted(
                "192.0.2.6:5555",
                &[(
                    "-s 192.0.2.6:5555 get-state",
                    false,
                    "error: device unauthorized"
                ),]
            ),
            Status::Unauthorized
        );
        assert_eq!(
            scripted(
                "192.0.2.6:5555",
                &[
                    (
                        "-s 192.0.2.6:5555 get-state",
                        false,
                        "error: device not found"
                    ),
                    (
                        "connect 192.0.2.6:5555",
                        true,
                        "failed to authenticate to 192.0.2.6:5555"
                    ),
                ]
            ),
            Status::Unauthorized
        );
    }

    #[test]
    fn bare_ip_reuses_the_authorized_wireless_service_name() {
        let rows = "adb-unrelated _adb-tls-connect._tcp. 192.0.2.60:30033\n\
                    adb-phone _adb-tls-pairing._tcp. 192.0.2.6:30011\n\
                    adb-phone _adb-tls-connect._tcp. 192.0.2.6:38587\n";
        let status = scripted("192.0.2.6", &[
            ("-s 192.0.2.6:5555 get-state", false, "not found"),
            ("mdns services", true, rows),
            ("-s adb-phone._adb-tls-connect._tcp get-state", true, "device"),
            ("-s adb-phone._adb-tls-connect._tcp shell dumpsys battery", true, "level: 55"),
        ]);
        let Status::Connected { endpoint, ip, battery, .. } = status else { panic!("not connected") };
        assert_eq!(battery, Some(55));
        assert!(matches_connected_target("192.0.2.6", &endpoint, ip));
        assert!(!matches_connected_target("192.0.2.7", &endpoint, ip));
        assert!(!matches_connected_target("192.0.2.6:5555", &endpoint, ip));
    }

    #[test]
    fn wireless_discovery_rejects_ambiguous_services_and_pairing_only() {
        let ip = "192.0.2.6".parse().unwrap();
        let one = "adb-phone _adb-tls-connect._tcp. 192.0.2.6:38587";
        assert!(wireless_service(&format!("{one}\n{one}"), ip).is_some());
        assert!(wireless_service(&format!("{one}\nadb-phone _adb-tls-connect._tcp. 192.0.2.6:38588"), ip).is_none());
        assert!(wireless_service("adb-phone _adb-tls-pairing._tcp. 192.0.2.6:38587", ip).is_none());
        assert!(wireless_service("adb-phone _adb-tls-connect._tcp. 192.0.2.60:38587", ip).is_none());
    }

    #[test]
    fn bare_ip_retries_only_the_new_advertised_port() {
        for (port, rows, read, connect, battery) in [
            (38587, "adb-phone _adb-tls-connect._tcp. 192.0.2.6:38587", "-s 192.0.2.6:38587 get-state", "connect 192.0.2.6:38587", "-s 192.0.2.6:38587 shell dumpsys battery"),
            (39501, "adb-phone _adb-tls-connect._tcp. 192.0.2.6:39501", "-s 192.0.2.6:39501 get-state", "connect 192.0.2.6:39501", "-s 192.0.2.6:39501 shell dumpsys battery"),
        ] {
            let status = scripted("192.0.2.6", &[
                ("-s 192.0.2.6:5555 get-state", false, "offline"),
                ("mdns services", true, rows),
                ("-s adb-phone._adb-tls-connect._tcp get-state", false, "not found"),
                (read, false, "not found"),
                (connect, true, "connected"),
                (read, true, "device"),
                (battery, true, "level: 55"),
            ]);
            assert!(matches!(status, Status::Connected { endpoint, .. } if endpoint == format!("192.0.2.6:{port}")));
        }
    }

    #[test]
    fn selected_usb_wifi_address_is_read_only_and_unambiguous() {
        assert_eq!(parse_usb_wifi_ip("    inet 192.168.4.5/24 scope global wlan0"),
            Some("192.168.4.5".parse().unwrap()));
        assert_eq!(parse_usb_wifi_ip("inet 192.168.4.5/24\ninet 192.168.4.6/24"), None);
        assert_eq!(parse_usb_wifi_ip("inet 192.168.4.5/bad"), None);
        let status=scripted("ExactUSB", &[
            ("-s ExactUSB get-state",true,"device"),
            ("-s ExactUSB shell dumpsys battery",true,"level: 75"),
            ("-s ExactUSB shell ip -4 addr show wlan0",true,"inet 192.168.4.5/24"),
        ]);
        assert_eq!(status,Status::Connected{endpoint:"ExactUSB".into(),ip:None,
            control_ip:Some("192.168.4.5".parse().unwrap()),battery:Some(75),charging:false});
    }

    #[test]
    fn explicit_usb_never_runs_connect() {
        assert_eq!(
            scripted(
                "TestUsb_1",
                &[("-s TestUsb_1 get-state", false, "error: device offline"),]
            ),
            Status::Offline
        );
    }

    #[test]
    fn disabled_and_invalid_targets_never_launch_adb() {
        let worker = AdbAuto::new(PathBuf::from("invalid-adb-non-existent"));
        assert_eq!(worker.status(), Status::Disabled);
        worker.set_target("--host");
        assert_eq!(
            worker.status(),
            Status::Unavailable("invalid ADB endpoint".into())
        );
        worker.retry_now();
        assert_eq!(
            worker.status(),
            Status::Unavailable("invalid ADB endpoint".into())
        );
        worker.set_target("");
        assert_eq!(worker.status(), Status::Disabled);
    }

    #[test]
    fn invalid_targets_are_not_commands() {
        for value in [
            "--host",
            "test port",
            "192.0.2.6:0",
            "0.0.0.0:5555",
            "224.0.0.1:5555",
            "127.0.0.1:5555",
            "[::1]:5555",
            "[2001:db8::1]:5555",
            "255.255.255.255:5555",
            "192.168.31.124",
            "192.168.31.124:37001",
            "",
        ] {
            assert_eq!(Target::parse(value), None, "{value}");
        }
    }
}
