//! Ordered, bounded command dispatch, independent of the UI frame.
use crate::{adb_auto, lock_unpoisoned, DRIVER_PORT, OVERLAY_PORT, PHONE_PORT};
use std::collections::VecDeque;
use std::io::Write;
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum OutboundCmd {
    LocalUdp { port: u16, msg: String },
    PhoneUdp { addr: SocketAddr, payload: String },
    PhoneReliable { addr: SocketAddr, payload: String },
}

fn coalesce_prefix(msg: &str) -> Option<&'static str> {
    if msg == "KINECT_HEIGHT_ZERO" { return Some("SET_KINECT_HEIGHT "); }
    [
        "SET_IPD ",
        "SET_NECK_OFFSET ",
        "SET_DEADZONE ",
        "SET_STICK_SENS ",
        "SET_HAPTIC ",
        "SET_SMOOTH ",
        "SET_CENTER_Z ",
        "SET_KINECT_HEIGHT ",
        "SET_KINECT_TILT ",
        "ALERT_DIST=",
        "SCALE ",
        "OFFSET_Y ",
        "DIVIDER ",
        "IPD_SHIFT ",
        "UI_SCALE ",
    ]
    .into_iter()
    .find(|prefix| msg.starts_with(prefix))
}

impl OutboundCmd {
    fn same_destination(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::LocalUdp { port: a, .. }, Self::LocalUdp { port: b, .. }) => a == b,
            (Self::PhoneUdp { addr: a, .. } | Self::PhoneReliable { addr: a, .. },
                Self::PhoneUdp { addr: b, .. } | Self::PhoneReliable { addr: b, .. }) => a == b,
            _ => false,
        }
    }

    fn coalescible(&self) -> bool {
        match self {
            Self::LocalUdp { msg, .. } => coalesce_prefix(msg).is_some(),
            Self::PhoneUdp { payload, .. } | Self::PhoneReliable { payload, .. } =>
                coalesce_prefix(payload).is_some(),
        }
    }

    fn supersedes(&self, older: &Self) -> bool {
        match (self, older) {
            (Self::LocalUdp { port: p1, msg: m1 }, Self::LocalUdp { port: p2, msg: m2 }) => {
                p1 == p2 && coalesce_prefix(m1).is_some_and(|k| coalesce_prefix(m2) == Some(k))
            }
            (Self::PhoneUdp { addr: a1, payload: m1 }, Self::PhoneUdp { addr: a2, payload: m2 })
            | (Self::PhoneReliable { addr: a1, payload: m1 }, Self::PhoneUdp { addr: a2, payload: m2 })
            | (Self::PhoneReliable { addr: a1, payload: m1 }, Self::PhoneReliable { addr: a2, payload: m2 }) => {
                a1 == a2 && coalesce_prefix(m1).is_some_and(|k| coalesce_prefix(m2) == Some(k))
            }
            _ => false,
        }
    }
}

pub(super) const MAX_COMMAND_QUEUE: usize = 512;
pub(super) static COMMAND_QUEUE_OVERLOADED: AtomicBool = AtomicBool::new(false);
pub(super) static COMMAND_WORKER_UNAVAILABLE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QueueError { WorkerUnavailable, Full }

// Coalesce only after the last ordered operation for this destination.
// E.g. SET_HAPTIC, TEST_HAPTIC, SET_HAPTIC must retain the first setting.
pub(super) fn enqueue_command(queue: &mut VecDeque<OutboundCmd>, cmd: OutboundCmd) -> bool {
    let barrier = queue.iter().rposition(|older|
        cmd.same_destination(older) && !older.coalescible()).map_or(0, |i| i + 1);
    let mut i = 0;
    queue.retain(|older| {
        let keep = i < barrier || !cmd.supersedes(older);
        i += 1;
        keep
    });
    if queue.len() >= MAX_COMMAND_QUEUE {
        // Never silently erase an already accepted toggle, reset or release.
        return false;
    }
    queue.push_back(cmd);
    true
}

pub(super) struct CommandQueue {
    queue: Mutex<VecDeque<OutboundCmd>>,
    notify: Condvar,
    available: AtomicBool,
}

impl CommandQueue {
    pub(super) fn new() -> Self {
        Self { queue: Mutex::new(VecDeque::new()), notify: Condvar::new(),
            available: AtomicBool::new(true) }
    }

    pub(super) fn push(&self, cmd: OutboundCmd) -> Result<(), QueueError> {
        if !self.available.load(Ordering::Acquire) { return Err(QueueError::WorkerUnavailable); }
        let mut q = lock_unpoisoned(&self.queue);
        if !enqueue_command(&mut q, cmd) { return Err(QueueError::Full); }
        self.notify.notify_one();
        Ok(())
    }

    pub(super) fn pop_wait(&self) -> OutboundCmd {
        let mut q = lock_unpoisoned(&self.queue);
        loop {
            if let Some(cmd) = q.pop_front() { return cmd; }
            q = self.notify.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }
}

fn connect_local_udp(port: u16) -> Option<UdpSocket> {
    let sock = UdpSocket::bind("127.0.0.1:0").ok()?;
    sock.connect(SocketAddr::from(([127, 0, 0, 1], port))).ok()?;
    let _ = sock.set_write_timeout(Some(Duration::from_millis(150)));
    Some(sock)
}

fn send_connected_udp(slot: &mut Option<UdpSocket>, port: u16, bytes: &[u8]) {
    if slot.is_none() {
        *slot = connect_local_udp(port);
    }
    if let Some(sock) = slot.as_ref() {
        if let Err(err) = sock.send(bytes) {
            if err.kind() == std::io::ErrorKind::ConnectionReset {
                // Winsock reports the previous ICMP unreachable on the next send;
                // retry once so the current datagram is actually transmitted.
                let _ = sock.send(bytes);
            } else {
                *slot = None;
            }
        }
    }
}

fn command_queue() -> &'static Arc<CommandQueue> {
    static WORKER: OnceLock<Arc<CommandQueue>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let shared = Arc::new(CommandQueue::new());
        let bg = Arc::clone(&shared);
        let spawned = thread::Builder::new().name("vrfusion-cmd-worker".into()).spawn(move || {
            let mut phone_udp_sock = UdpSocket::bind("0.0.0.0:0").ok();
            loop {
                match bg.pop_wait() {
                    // Local driver/overlay work is exclusively handled by the
                    // independent local worker and cannot wait behind TCP.
                    OutboundCmd::LocalUdp { .. } => unreachable!("local command routed to phone worker"),
                    OutboundCmd::PhoneUdp { addr, payload } => {
                        if phone_udp_sock.is_none() {
                            phone_udp_sock = UdpSocket::bind("0.0.0.0:0").ok();
                        }
                        if let Some(sock) = phone_udp_sock.as_ref() {
                            let _ = sock.send_to(payload.as_bytes(), addr);
                        }
                    }
                    OutboundCmd::PhoneReliable { addr, payload } => {
                        // Never send an explicit selected phone's controls to an unverified
                        // localhost ADB forward. Direct TCP is reliable; only connection
                        // failure permits one UDP fallback (avoid executing toggles twice).
                        match TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
                            Ok(mut stream) => {
                                let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                                let _ = stream.write_all(payload.as_bytes());
                            }
                            Err(_) => {
                                if phone_udp_sock.is_none() {
                                    phone_udp_sock = UdpSocket::bind("0.0.0.0:0").ok();
                                }
                                if let Some(sock) = phone_udp_sock.as_ref() {
                                    let _ = sock.send_to(payload.as_bytes(), addr);
                                }
                            }
                        }
                    }
                }
            }
        });
        if spawned.is_err() { shared.available.store(false, Ordering::Release); }
        shared
    })
}

fn local_command_queue() -> &'static Arc<CommandQueue> {
    static LOCAL_WORKER: OnceLock<Arc<CommandQueue>> = OnceLock::new();
    LOCAL_WORKER.get_or_init(|| {
        let shared = Arc::new(CommandQueue::new());
        let bg = Arc::clone(&shared);
        let spawned = thread::Builder::new().name("vrfusion-local-cmd".into()).spawn(move || {
            let mut driver_sock = connect_local_udp(DRIVER_PORT);
            let mut overlay_sock = connect_local_udp(OVERLAY_PORT);
            loop {
                if let OutboundCmd::LocalUdp { port, msg } = bg.pop_wait() {
                    if port == DRIVER_PORT {
                        send_connected_udp(&mut driver_sock, port, msg.as_bytes());
                    } else if port == OVERLAY_PORT {
                        send_connected_udp(&mut overlay_sock, port, msg.as_bytes());
                    } else {
                        let mut tmp = connect_local_udp(port);
                        send_connected_udp(&mut tmp, port, msg.as_bytes());
                    }
                }
            }
        });
        if spawned.is_err() { shared.available.store(false, Ordering::Release); }
        shared
    })
}

pub(super) fn enqueue_routed<'a>(cmd: OutboundCmd,
    local: impl FnOnce() -> &'a CommandQueue, phone: impl FnOnce() -> &'a CommandQueue,
) -> Result<(), QueueError> {
    if matches!(cmd, OutboundCmd::LocalUdp { .. }) { local().push(cmd) }
    else { phone().push(cmd) }
}

fn dispatch_cmd(cmd: OutboundCmd) {
    match enqueue_routed(cmd, || local_command_queue().as_ref(), || command_queue().as_ref()) {
        Ok(()) => {}
        Err(QueueError::Full) => COMMAND_QUEUE_OVERLOADED.store(true, Ordering::Release),
        Err(QueueError::WorkerUnavailable) => COMMAND_WORKER_UNAVAILABLE.store(true, Ordering::Release),
    }
}

pub(super) fn send_udp(port: u16, msg: &str) {
    dispatch_cmd(OutboundCmd::LocalUdp { port, msg: msg.to_string() });
}

pub(super) fn phone_control_address(phone_ip: &str) -> Option<SocketAddr> {
    let ip = phone_ip.parse::<IpAddr>().ok()?;
    adb_auto::allowed_wifi_ip(ip).then(|| SocketAddr::new(ip, PHONE_PORT))
}

pub(super) fn send_phone_cmd_udp(phone_ip: &str, cmd: &str) {
    let Some(addr) = phone_control_address(phone_ip) else { return; };
    dispatch_cmd(OutboundCmd::PhoneUdp { addr, payload: format!("{cmd}\n") });
}

pub(super) fn send_phone_cmd(phone_ip: &str, cmd: &str) {
    let Some(addr) = phone_control_address(phone_ip) else { return; };
    dispatch_cmd(OutboundCmd::PhoneReliable { addr, payload: format!("{cmd}\n") });
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_start_failure_is_distinct_from_full_queue() {
        let q=CommandQueue::new();
        let cmd=||OutboundCmd::LocalUdp {port:1234,msg:"TEST".into()};
        for _ in 0..MAX_COMMAND_QUEUE { assert_eq!(q.push(cmd()),Ok(())); }
        assert_eq!(q.push(cmd()),Err(QueueError::Full));
        q.available.store(false,Ordering::Release);
        assert_eq!(q.push(cmd()),Err(QueueError::WorkerUnavailable));
    }
}
