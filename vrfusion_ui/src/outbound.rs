//! Ordered, bounded command dispatch, independent of the UI frame.
use crate::{adb_auto, lock_unpoisoned, DRIVER_PORT, OVERLAY_PORT, PHONE_PORT};
use crate::profile_session::Permit;
use std::collections::VecDeque;
use std::io::{self, Write};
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
    GuardedLocalUdp { port: u16, msg: String, permit: Permit },
    GuardedPhoneUdp { addr: SocketAddr, payload: String, permit: Permit },
    GuardedPhoneReliable { addr: SocketAddr, payload: String, permit: Permit },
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Local(u16),
    Phone(SocketAddr),
}

impl OutboundCmd {
    fn destination(&self) -> Destination {
        match self {
            Self::LocalUdp { port, .. } | Self::GuardedLocalUdp { port, .. } =>
                Destination::Local(*port),
            Self::PhoneUdp { addr, .. } | Self::PhoneReliable { addr, .. }
            | Self::GuardedPhoneUdp { addr, .. } | Self::GuardedPhoneReliable { addr, .. } =>
                Destination::Phone(*addr),
        }
    }

    fn payload(&self) -> &str {
        match self {
            Self::LocalUdp { msg, .. } | Self::GuardedLocalUdp { msg, .. } => msg,
            Self::PhoneUdp { payload, .. } | Self::PhoneReliable { payload, .. }
            | Self::GuardedPhoneUdp { payload, .. } | Self::GuardedPhoneReliable { payload, .. } =>
                payload,
        }
    }

    fn permit(&self) -> Option<&Permit> {
        match self {
            Self::GuardedLocalUdp { permit, .. } | Self::GuardedPhoneUdp { permit, .. }
            | Self::GuardedPhoneReliable { permit, .. } => Some(permit),
            _ => None,
        }
    }

    fn reliable(&self) -> bool {
        matches!(self, Self::PhoneReliable { .. } | Self::GuardedPhoneReliable { .. })
    }

    fn same_destination(&self, other: &Self) -> bool {
        self.destination() == other.destination()
    }

    fn same_authority(&self, other: &Self) -> bool {
        match (self.permit(), other.permit()) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_epoch(b),
            _ => false,
        }
    }

    fn coalescible(&self) -> bool {
        coalesce_prefix(self.payload()).is_some()
    }

    fn supersedes(&self, older: &Self) -> bool {
        self.same_destination(older)
            && self.same_authority(older)
            // A mere UDP update cannot replace a queued reliable command.
            && (!older.reliable() || self.reliable())
            && coalesce_prefix(self.payload()).is_some_and(|k| coalesce_prefix(older.payload()) == Some(k))
    }

    fn valid_now(&self) -> bool {
        permit_live(self.permit())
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
    // A different guard/epoch is also an ordering barrier for this destination.
    let barrier = queue.iter().rposition(|older|
        cmd.same_destination(older)
            && (!older.coalescible() || !cmd.same_authority(older))).map_or(0, |i| i + 1);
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
        // Never allow an expired update to displace an accepted command.
        if !cmd.valid_now() { return Ok(()); }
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

// A check immediately precedes each actual send/write attempt. A kernel operation
// already entered cannot be recalled; a revocation never enables retries or fallback.
fn permit_live(permit: Option<&Permit>) -> bool {
    permit.is_none_or(Permit::valid_now)
}

// Return false only for a non-reset failure that requires replacing the socket.
// The retry itself must pass the same immutable permit again.
fn retry_connected_send(permit: Option<&Permit>, mut send: impl FnMut() -> io::Result<usize>) -> bool {
    if !permit_live(permit) { return true; }
    match send() {
        Ok(_) => true,
        Err(err) if err.kind() == io::ErrorKind::ConnectionReset => {
            // Winsock reports the previous ICMP unreachable on the next send.
            if permit_live(permit) { let _ = send(); }
            true
        }
        Err(_) => false,
    }
}

fn send_connected_udp(slot: &mut Option<UdpSocket>, port: u16, bytes: &[u8], permit: Option<&Permit>) {
    if !permit_live(permit) { return; }
    if slot.is_none() {
        *slot = connect_local_udp(port);
    }
    if let Some(sock) = slot.as_ref() {
        if !retry_connected_send(permit, || sock.send(bytes)) {
            *slot = None;
        }
    }
}

fn send_phone_udp(slot: &mut Option<UdpSocket>, addr: SocketAddr, bytes: &[u8], permit: Option<&Permit>) {
    if !permit_live(permit) { return; }
    if slot.is_none() {
        *slot = UdpSocket::bind("0.0.0.0:0").ok();
    }
    if let Some(sock) = slot.as_ref() {
        if permit_live(permit) { let _ = sock.send_to(bytes, addr); }
    }
}

// Connection failure alone allows UDP fallback. In particular, revocation after
// connect must never cause a write or fallback that could execute a stale toggle.
fn reliable_send<T>(permit: Option<&Permit>, connect: impl FnOnce() -> io::Result<T>,
    write: impl FnOnce(T), fallback: impl FnOnce()) {
    if !permit_live(permit) { return; }
    match connect() {
        Ok(stream) => {
            if permit_live(permit) { write(stream); }
        }
        Err(_) => {
            if permit_live(permit) { fallback(); }
        }
    }
}

fn write_phone_payload(stream: &mut impl Write, mut bytes: &[u8], permit: Option<&Permit>) {
    if permit.is_none() {
        let _ = stream.write_all(bytes);
        return;
    }
    // A partial TCP write may need another syscall. Recheck before each attempt,
    // including Interrupted retry. Abandon the stream, never fallback after writing.
    while !bytes.is_empty() && permit_live(permit) {
        match stream.write(bytes) {
            Ok(0) => break,
            Ok(n) => bytes = &bytes[n..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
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
                let cmd = bg.pop_wait();
                if !cmd.valid_now() { continue; }
                let Destination::Phone(addr) = cmd.destination() else {
                    unreachable!("local command routed to phone worker");
                };
                let bytes = cmd.payload().as_bytes();
                let permit = cmd.permit();
                if cmd.reliable() {
                    // Never send controls to an unverified localhost ADB forward.
                    // Direct TCP is reliable; only connection failure permits UDP.
                    reliable_send(permit,
                        || TcpStream::connect_timeout(&addr, Duration::from_millis(200)),
                        |mut stream| {
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                            write_phone_payload(&mut stream, bytes, permit);
                        },
                        || send_phone_udp(&mut phone_udp_sock, addr, bytes, permit));
                } else {
                    send_phone_udp(&mut phone_udp_sock, addr, bytes, permit);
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
                let cmd = bg.pop_wait();
                if !cmd.valid_now() { continue; }
                if let Destination::Local(port) = cmd.destination() {
                    let bytes = cmd.payload().as_bytes();
                    let permit = cmd.permit();
                    if port == DRIVER_PORT {
                        send_connected_udp(&mut driver_sock, port, bytes, permit);
                    } else if port == OVERLAY_PORT {
                        send_connected_udp(&mut overlay_sock, port, bytes, permit);
                    } else {
                        let mut tmp = None;
                        send_connected_udp(&mut tmp, port, bytes, permit);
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
    if matches!(cmd.destination(), Destination::Local(_)) { local().push(cmd) }
    else { phone().push(cmd) }
}

fn dispatch_cmd(cmd: OutboundCmd) {
    if !cmd.valid_now() { return; }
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

pub(super) fn send_udp_guarded(port: u16, msg: &str, permit: &Permit) {
    dispatch_cmd(OutboundCmd::GuardedLocalUdp { port, msg: msg.to_string(), permit: permit.clone() });
}

pub(super) fn send_phone_cmd_udp_guarded(phone_ip: &str, cmd: &str, permit: &Permit) {
    let Some(addr) = phone_control_address(phone_ip) else { return; };
    dispatch_cmd(OutboundCmd::GuardedPhoneUdp { addr, payload: format!("{cmd}\n"), permit: permit.clone() });
}

pub(super) fn send_phone_cmd_guarded(phone_ip: &str, cmd: &str, permit: &Permit) {
    let Some(addr) = phone_control_address(phone_ip) else { return; };
    dispatch_cmd(OutboundCmd::GuardedPhoneReliable { addr, payload: format!("{cmd}\n"), permit: permit.clone() });
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    #[test]
    fn neutral_confirmation_is_ordered_not_coalesced() {
        let local=|msg:&str|OutboundCmd::LocalUdp{port:DRIVER_PORT,msg:msg.into()};
        let mut queue=VecDeque::new();
        let a=local("SET_IPD .061");
        let click=local("CONFIRM_YAW_NEUTRAL 1000");
        let b=local("SET_IPD .063");
        let click2=local("CONFIRM_YAW_NEUTRAL 1010");
        assert!(!click.coalescible()&&!click2.coalescible());
        for cmd in [&a,&click,&b,&click2]{assert!(enqueue_command(&mut queue,cmd.clone()));}
        assert_eq!(queue.into_iter().collect::<Vec<_>>(),vec![a,click,b,click2]);
    }
    #[test]
    fn worker_start_failure_is_distinct_from_full_queue() {
        let q=CommandQueue::new();
        let cmd=||OutboundCmd::LocalUdp {port:1234,msg:"TEST".into()};
        for _ in 0..MAX_COMMAND_QUEUE { assert_eq!(q.push(cmd()),Ok(())); }
        assert_eq!(q.push(cmd()),Err(QueueError::Full));
        q.available.store(false,Ordering::Release);
        assert_eq!(q.push(cmd()),Err(QueueError::WorkerUnavailable));
    }

    // Real session permits, but no network or device access in these tests.
    fn session() -> (crate::profile_session::ProfileSession<u8>, Permit) {
        let now = Instant::now();
        let mut session = crate::profile_session::ProfileSession::default();
        assert!(session.observe(Some((1, now + Duration::from_secs(60))), None, now));
        let permit = session.manual_permit(now).unwrap();
        (session, permit)
    }

    #[test]
    fn guarded_queue_coalesces_only_same_epoch_and_respects_ordering() {
        let (mut owner, old) = session();
        let (_foreign_owner, foreign) = session();
        let addr: SocketAddr = "192.0.2.1:9552".parse().unwrap();
        let guarded = |permit: &Permit, payload: &str| OutboundCmd::GuardedPhoneUdp {
            addr, payload: payload.into(), permit: permit.clone(),
        };
        let reliable = |permit: &Permit, payload: &str| OutboundCmd::GuardedPhoneReliable {
            addr, payload: payload.into(), permit: permit.clone(),
        };
        let mut q = VecDeque::new();

        let a = guarded(&old, "SCALE 1.0");
        let b = reliable(&old, "SCALE 1.1");
        let c = guarded(&old, "SCALE 1.2");
        assert!(enqueue_command(&mut q, a));
        assert!(enqueue_command(&mut q, b.clone()));
        assert!(enqueue_command(&mut q, c.clone()));
        assert_eq!(q, VecDeque::from([b.clone(), c]));

        // The ordered toggle is a barrier even for the same authority.
        let toggle = reliable(&old, "FLIP");
        let after = reliable(&old, "SCALE 1.3");
        assert!(enqueue_command(&mut q, toggle.clone()));
        assert!(enqueue_command(&mut q, after.clone()));
        assert_eq!(q.len(), 4);
        assert_eq!(q[0], b);

        // A distinct owner and a same-address reselection must never supersede.
        let other = reliable(&foreign, "SCALE 1.4");
        assert!(enqueue_command(&mut q, other.clone()));
        owner.revoke();
        let now = Instant::now();
        assert!(owner.observe(Some((1, now + Duration::from_secs(60))), None, now));
        let new = owner.manual_permit(now).unwrap();
        let later = reliable(&new, "SCALE 1.5");
        assert!(enqueue_command(&mut q, later.clone()));

        // Neither the unguarded update nor a later guarded update may jump the barrier.
        let ordinary = OutboundCmd::PhoneReliable { addr, payload: "SCALE 1.6".into() };
        assert!(enqueue_command(&mut q, ordinary.clone()));
        let latest = reliable(&new, "SCALE 1.7");
        assert!(enqueue_command(&mut q, latest.clone()));
        assert_eq!(q.len(), 8);
        assert_eq!(q[2], toggle);
        assert_eq!(q[3], after);
        assert_eq!(q[4], other);
        assert_eq!(q[5], later);
        assert_eq!(q[6], ordinary);
        assert_eq!(q[7], latest);
    }

    #[test]
    fn guarded_routing_and_stale_enqueue_do_not_send_or_displace() {
        let (mut owner, old) = session();
        let local = CommandQueue::new();
        let phone = CommandQueue::new();
        let local_cmd = OutboundCmd::GuardedLocalUdp {
            port: DRIVER_PORT, msg: "SET_IPD .061".into(), permit: old.clone(),
        };
        let phone_cmd = OutboundCmd::GuardedPhoneUdp {
            addr: "192.0.2.1:9552".parse().unwrap(),
            payload: "SCALE 1.1".into(), permit: old.clone(),
        };
        assert_eq!(enqueue_routed(local_cmd.clone(), || &local, || &phone), Ok(()));
        assert_eq!(enqueue_routed(phone_cmd.clone(), || &local, || &phone), Ok(()));
        assert_eq!(*lock_unpoisoned(&local.queue), VecDeque::from([local_cmd.clone()]));
        assert_eq!(*lock_unpoisoned(&phone.queue), VecDeque::from([phone_cmd.clone()]));
        owner.revoke();
        assert!(!local_cmd.valid_now() && !phone_cmd.valid_now());
        assert_eq!(local.push(OutboundCmd::GuardedLocalUdp {
            port: DRIVER_PORT, msg: "SET_IPD .065".into(), permit: old,
        }), Ok(()));
        // A stale attempted enqueue must not displace anything already accepted.
        assert_eq!(*lock_unpoisoned(&local.queue), VecDeque::from([local_cmd]));
    }

    #[test]
    fn reliable_guard_rechecked_after_connect_success_and_failure() {
        use std::cell::Cell;
        for connect_ok in [true, false] {
            let (mut owner, permit) = session();
            let connects = Cell::new(0);
            let writes = Cell::new(0);
            let fallbacks = Cell::new(0);
            reliable_send(Some(&permit), || {
                connects.set(connects.get() + 1);
                owner.revoke();
                if connect_ok { Ok(()) } else { Err(io::Error::from(io::ErrorKind::ConnectionRefused)) }
            }, |_| writes.set(writes.get() + 1), || fallbacks.set(fallbacks.get() + 1));
            assert_eq!((connects.get(), writes.get(), fallbacks.get()), (1, 0, 0));
            reliable_send(Some(&permit), || {
                connects.set(connects.get() + 1); Ok(())
            }, |_| writes.set(writes.get() + 1), || fallbacks.set(fallbacks.get() + 1));
            assert_eq!((connects.get(), writes.get(), fallbacks.get()), (1, 0, 0));
        }

        let (_owner, permit) = session();
        let writes = Cell::new(0);
        let fallbacks = Cell::new(0);
        reliable_send(Some(&permit), || Ok(()),
            |_| writes.set(writes.get() + 1), || fallbacks.set(fallbacks.get() + 1));
        reliable_send(Some(&permit), || Err::<(), _>(io::Error::from(io::ErrorKind::ConnectionRefused)),
            |_| writes.set(writes.get() + 1), || fallbacks.set(fallbacks.get() + 1));
        assert_eq!((writes.get(), fallbacks.get()), (1, 1));
    }

    #[test]
    fn udp_guard_rechecked_after_connection_reset() {
        let (mut owner, permit) = session();
        let mut sends = 0;
        assert!(retry_connected_send(Some(&permit), || {
            sends += 1;
            owner.revoke();
            Err(io::Error::from(io::ErrorKind::ConnectionReset))
        }));
        assert_eq!(sends, 1);
        assert!(retry_connected_send(Some(&permit), || { sends += 1; Ok(1) }));
        assert_eq!(sends, 1);
        // Existing unguarded retry behavior is unchanged.
        assert!(retry_connected_send(None, || {
            sends += 1;
            if sends == 2 { Err(io::Error::from(io::ErrorKind::ConnectionReset)) } else { Ok(1) }
        }));
        assert_eq!(sends, 3);
    }

    #[test]
    fn tcp_guard_rechecked_on_partial_or_interrupted_write() {
        struct RevokingWriter<'a> {
            owner: &'a mut crate::profile_session::ProfileSession<u8>,
            calls: usize,
            interrupted: bool,
        }
        impl Write for RevokingWriter<'_> {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                self.calls += 1;
                self.owner.revoke();
                if self.interrupted { Err(io::Error::from(io::ErrorKind::Interrupted)) } else { Ok(1) }
            }
            fn flush(&mut self) -> io::Result<()> { Ok(()) }
        }
        for interrupted in [true, false] {
            let (mut owner, permit) = session();
            let mut writer = RevokingWriter { owner: &mut owner, calls: 0, interrupted };
            write_phone_payload(&mut writer, b"SCALE 1.1\n", Some(&permit));
            assert_eq!(writer.calls, 1);
        }
    }

    #[test]
    fn binding_only_setting_permit_rechecked_at_queue_and_connect() {
        let now=Instant::now();let owner=crate::profile_session::ProfileSession::<u8>::default();
        let revoker=owner.binding_revoker();
        let permit=owner.binding_send_permit(0,now).unwrap();
        assert!(owner.manual_permit(now).is_none());
        assert!(permit.valid_at(now)&&!permit.valid_at(now+Duration::from_millis(500)));
        assert!(!permit.valid_at(now.checked_sub(Duration::from_millis(1)).unwrap()));
        let cmd=OutboundCmd::GuardedPhoneReliable{addr:"192.0.2.1:9552".parse().unwrap(),payload:"LANG RU".into(),permit:permit.clone()};
        assert!(cmd.valid_now());
        let phone=CommandQueue::new();assert_eq!(phone.push(cmd.clone()),Ok(()));
        // A fault/new route revision during TCP connect invalidates the queued permit;
        // it must neither write nor fall back to UDP.
        reliable_send(Some(&permit),||{revoker.invalidate();Ok(())},|_|panic!("stale settings write"),||panic!("stale settings fallback"));
        assert!(!cmd.valid_now());
        assert!(owner.binding_send_permit(0,now).is_none());
        assert!(owner.binding_send_permit(1,now).is_some());
        let mut active=crate::profile_session::ProfileSession::default();
        assert!(active.observe(Some((1u8,now+Duration::from_secs(2))),None,now));
        let optical=active.manual_permit(now).unwrap();
        let binding=active.binding_send_permit(0,now).unwrap();
        assert!(!binding.same_epoch(&optical));
        active.revoke();assert!(!binding.valid_at(now));
    }

    #[test]
    fn expired_permit_never_connects_sends_or_writes() {
        let now = Instant::now();
        let mut owner = crate::profile_session::ProfileSession::default();
        // Issue the permit against a synthetic earlier request; no sleeps.
        let earlier = now.checked_sub(Duration::from_secs(2)).unwrap();
        assert!(owner.observe(Some((1u8, earlier + Duration::from_secs(1))), None, earlier));
        let permit = owner.manual_permit(earlier).unwrap();
        assert!(!permit_live(Some(&permit)));
        reliable_send(Some(&permit), || -> io::Result<()> { panic!("expired connect") },
            |_| panic!("expired write"), || panic!("expired fallback"));
        assert!(retry_connected_send(Some(&permit), || panic!("expired UDP")));
        let mut bytes = Vec::new();
        write_phone_payload(&mut bytes, b"stale", Some(&permit));
        assert!(bytes.is_empty());
    }
}
