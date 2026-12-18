use std::{
    io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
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
        battery: Option<i32>,
        charging: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    serial: String,
    ip: Option<IpAddr>,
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
            });
        }
        // USB IDs are only matched literally and never passed to adb connect.
        (!value.is_empty()
            && value.len() <= 128
            && !value.starts_with('-')
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
        .then(|| Self {
            serial: value.to_owned(),
            ip: None,
        })
    }
}

struct State {
    target_text: String,
    target: Option<Target>,
    revision: u64,
    status: Status,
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
        }));
        let (wake, rx) = mpsc::sync_channel(1);
        let shared = Arc::clone(&state);
        thread::spawn(move || worker(adb, shared, rx));
        Self { state, wake }
    }

    pub(crate) fn set_target(&self, value: &str) {
        let value = value.trim();
        let mut state = self.state.lock().unwrap();
        if value == state.target_text {
            return;
        }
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
        let mut state = self.state.lock().unwrap();
        if state.target.is_some() {
            state.revision = state.revision.wrapping_add(1);
            state.status = Status::Waiting;
            let _ = self.wake.try_send(());
        }
    }

    pub(crate) fn status(&self) -> Status {
        self.state.lock().unwrap().status.clone()
    }
}

impl Drop for AdbAuto {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap();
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
        let (new_revision, target) = {
            let state = state.lock().unwrap();
            (state.revision, state.target.clone())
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
            if state.lock().unwrap().revision != revision {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "ADB target changed",
                ));
            }
            run_adb(&adb, args)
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
            let mut state = state.lock().unwrap();
            if state.revision != revision {
                continue;
            }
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
    Missing,
}

fn transport(reply: &Reply) -> Transport {
    if reply.success && reply.text.lines().any(|line| line.trim() == "device") {
        return Transport::Device;
    }
    let text = reply.text.to_ascii_lowercase();
    if text.contains("unauthorized") || text.contains("failed to authenticate") {
        Transport::Unauthorized
    } else if text.contains("offline") {
        Transport::Offline
    } else {
        Transport::Missing
    }
}

fn probe_target(target: &Target, mut adb: impl FnMut(&[&str]) -> io::Result<Reply>) -> Status {
    let get_state = ["-s", &target.serial, "get-state"];
    let result = (|| {
        let mut current = transport(&adb(&get_state)?);
        if matches!(current, Transport::Missing | Transport::Offline) && target.ip.is_some() {
            // Connect only to the explicitly configured endpoint. Do not select devices/mDNS
            // matches, change adbd mode, disconnect other transports, or attempt pairing.
            let reply = adb(&["connect", &target.serial])?;
            current = if transport(&reply) == Transport::Unauthorized {
                Transport::Unauthorized
            } else {
                transport(&adb(&get_state)?)
            };
        }
        Ok(match current {
            Transport::Unauthorized => Status::Unauthorized,
            Transport::Offline => Status::Offline,
            Transport::Missing => Status::Waiting,
            Transport::Device => {
                let (battery, charging) =
                    adb(&["-s", &target.serial, "shell", "dumpsys", "battery"])
                        .ok()
                        .filter(|reply| reply.success)
                        .map(|reply| parse_battery(&reply.text))
                        .unwrap_or_default();
                Status::Connected {
                    endpoint: target.serial.clone(),
                    ip: target.ip,
                    battery,
                    charging,
                }
            }
        })
    })();
    result.unwrap_or_else(|e: io::Error| Status::Unavailable(e.to_string()))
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

fn run_adb(adb: &Path, args: &[&str]) -> io::Result<Reply> {
    let mut command = Command::new(adb);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result.err().unwrap_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "ADB command timed out")
                }));
            }
        }
    }
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output()?;
    let mut text = String::from_utf8_lossy(&stdout).into_owned();
    if !stderr.is_empty() {
        text.push('\n');
        text.push_str(&String::from_utf8_lossy(&stderr));
    }
    Ok(Reply {
        success: status.success(),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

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
