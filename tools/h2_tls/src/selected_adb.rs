//! Selected USB H2 preparation, independent of the launcher. No daemon startup,
//! command runner, serial fallback, saved trust or TLS authentication here.
use crate::{public_pin, Identity};
#[cfg(any(windows, test))]
use crate::{video_scope::VideoScope, Client, OFFER_TTL};
use rustls::{pki_types::CertificateDer, server::ParsedCertificate};
#[cfg(any(windows, test))]
use std::{
    cell::Cell,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream},
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

const MAX_DER: usize = 4096;
pub const MAX_REPLY: usize = 2 * MAX_DER + 128;

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").unwrap();
    }
    out
}

pub fn phone_leaf(stdout: &[u8]) -> Option<(Vec<u8>, [u8; 32])> {
    if stdout.len() > MAX_REPLY {
        return None;
    }
    let text = std::str::from_utf8(stdout).ok()?;
    let line = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    let fields = line.strip_prefix("Result: Bundle[{")?.strip_suffix("}]")?;
    let (a, b) = fields.split_once(", ")?;
    // Bundle iteration order is not a protocol property. Accept either order
    // but no duplicate, unknown, whitespace-padded or additional field.
    let (der, pin) = if a.starts_with("cert_der_hex=") {
        (a, b)
    } else {
        (b, a)
    };
    let der = der.strip_prefix("cert_der_hex=")?;
    let pin = pin.strip_prefix("cert_sha256=")?;
    if !(2..=2 * MAX_DER).contains(&der.len())
        || !der.len().is_multiple_of(2)
        || !der
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let bytes = (0..der.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&der[i..i + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    let digest = public_pin(&bytes);
    if pin != hex(&digest) {
        return None;
    }
    // Syntax only. TLS peer possession, usage and validity still require Client::open.
    ParsedCertificate::try_from(&CertificateDer::from(bytes.as_slice())).ok()?;
    Some((bytes, digest))
}

/// A separate local video gesture returns only the public ephemeral port.
/// Reject unknown/duplicate fields, noncanonical numbers and extra lines.
pub fn loopback_port(stdout: &[u8]) -> Option<u16> {
    if stdout.len() > 64 {
        return None;
    }
    let s = std::str::from_utf8(stdout).ok()?;
    let s = s
        .strip_suffix("\r\n")
        .or_else(|| s.strip_suffix('\n'))
        .unwrap_or(s);
    let n = s
        .strip_prefix("Result: Bundle[{loopback_port=")?
        .strip_suffix("}]")?;
    if n.is_empty() || n.len() > 5 || n.starts_with('0') || !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    n.parse::<u16>().ok().filter(|n| *n > 0)
}

pub fn valid_serial(serial: &str) -> bool {
    (1..=128).contains(&serial.len())
        && serial.as_bytes()[0].is_ascii_alphanumeric()
        && serial
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// AOSP transport.cpp NextTransportId starts at one in each server process.
/// Neither the serial nor a matching second list proves server continuity.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Selection<'a> {
    pub serial: &'a str,
    pub usb_path: &'a str,
    pub transport_id: u64,
    pub selection_epoch: u64,
    pub daemon_epoch: u64,
}

#[cfg(any(windows, test))]
impl Selection<'_> {
    pub(crate) fn valid(self) -> bool {
        valid_serial(self.serial)
            && self.selection_epoch != 0
            && self.daemon_epoch != 0
            && self.transport_id != 0
            && self.usb_path.len() <= 128
            && self.usb_path.strip_prefix("usb:").is_some_and(|path| {
                path.split(['-', '.'])
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            })
    }

    // One authorized USB row only. A missing devpath, ambiguous list, unknown
    // field or noncanonical transport ID cannot establish this narrow route.
    fn matches(self, list: &[u8]) -> bool {
        let Some(row) = list.strip_suffix(b"\n") else {
            return false;
        };
        if !row.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
            return false;
        }
        let Ok(line) = std::str::from_utf8(row) else {
            return false;
        };
        let Some(rest) = line
            .strip_prefix(self.serial)
            .and_then(|s| s.strip_prefix(' '))
        else {
            return false;
        };
        let mut fields = rest.trim_start().split(' ');
        if fields.next() != Some("device") || fields.next() != Some(self.usb_path) {
            return false;
        }
        let expected = format!("transport_id:{}", self.transport_id);
        if fields.next_back() != Some(expected.as_str()) {
            return false;
        }
        let mut fields = fields.peekable();
        for key in ["product:", "model:", "device:"] {
            if fields
                .peek()
                .is_some_and(|f| f.starts_with(key) && f.len() > key.len())
            {
                fields.next();
            }
        }
        fields.next().is_none()
    }
}

/// Provisional only. Recheck the lease at handoff and require the TLS peer
/// to prove possession of this key before trusting or persisting anything.
#[derive(Clone, PartialEq, Eq)]
pub struct OwnedSelection {
    serial: String,
    usb_path: String,
    transport_id: u64,
    selection_epoch: u64,
    daemon_epoch: u64,
}
impl OwnedSelection {
    pub fn from_selection(s: Selection<'_>) -> Self {
        Self {
            serial: s.serial.to_owned(),
            usb_path: s.usb_path.to_owned(),
            transport_id: s.transport_id,
            selection_epoch: s.selection_epoch,
            daemon_epoch: s.daemon_epoch,
        }
    }
    pub fn view(&self) -> Selection<'_> {
        Selection {
            serial: &self.serial,
            usb_path: &self.usb_path,
            transport_id: self.transport_id,
            selection_epoch: self.selection_epoch,
            daemon_epoch: self.daemon_epoch,
        }
    }
}
pub struct Candidate {
    selected: OwnedSelection,
    pc: Identity,
    phone_der: Vec<u8>,
    phone_pin: [u8; 32],
}
impl Candidate {
    pub fn selection(&self) -> Selection<'_> {
        self.selected.view()
    }
    pub fn public_pc_pin(&self) -> [u8; 32] {
        self.pc.pin()
    }
    pub fn public_phone_pin(&self) -> [u8; 32] {
        self.phone_pin
    }
    pub fn public_phone_der(&self) -> &[u8] {
        &self.phone_der
    }
}

#[cfg(any(windows, test))]
struct Attempt<'a, F, A> {
    selected: Selection<'a>,
    current: F,
    attest: A,
    until: Instant,
}

#[cfg(any(windows, test))]
impl<'a, F: Fn(Option<&TcpStream>) -> Option<Selection<'a>>, A: Fn(&TcpStream) -> bool>
    Attempt<'a, F, A>
{
    fn remaining(&self, stream: Option<&TcpStream>) -> Option<Duration> {
        if (self.current)(stream)? != self.selected {
            return None;
        }
        self.until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
    }

    fn connect(&self, port: u16) -> Option<TcpStream> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let timeout = self.remaining(None)?.min(Duration::from_millis(100));
        let socket = TcpStream::connect_timeout(&address, timeout).ok()?;
        socket.set_nonblocking(true).ok()?;
        // Attest this exact fresh owned socket once, BEFORE sending any host
        // command. Subsequent reads validate the lease, not an endpoint tuple
        // that could disappear after FIN while valid buffered data remains.
        if !(self.attest)(&socket) {
            return None;
        }
        self.remaining(Some(&socket))?;
        Some(socket)
    }

    // Never reset the deadline for a new byte, frame or connection. Check the
    // lease before every nonblocking operation, including partial writes.
    fn transfer(
        &self,
        socket: &TcpStream,
        mut op: impl FnMut(&TcpStream) -> io::Result<usize>,
    ) -> Option<usize> {
        loop {
            let left = self.remaining(Some(socket))?;
            match op(socket) {
                Ok(n) => return Some(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(left.min(Duration::from_millis(3)))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return None,
            }
        }
    }

    fn read(&self, socket: &TcpStream, mut buf: &mut [u8]) -> Option<()> {
        while !buf.is_empty() {
            let n = self.transfer(socket, |mut s| s.read(buf))?;
            if n == 0 {
                return None;
            }
            buf = &mut buf[n..];
        }
        Some(())
    }

    fn eof(&self, socket: &TcpStream) -> Option<()> {
        (self.transfer(socket, |mut s| s.read(&mut [0]))? == 0).then_some(())
    }

    fn request(&self, socket: &TcpStream, service: &str) -> Option<()> {
        let request = format!("{:04x}{service}", service.len());
        let mut buf = request.as_bytes();
        while !buf.is_empty() {
            let n = self.transfer(socket, |mut s| s.write(buf))?;
            if n == 0 {
                return None;
            }
            buf = &buf[n..];
        }
        let mut status = [0; 4];
        self.read(socket, &mut status)?;
        (status == *b"OKAY").then_some(())
    }

    fn verify_list(&self, port: u16) -> Option<()> {
        let socket = self.connect(port)?;
        self.request(&socket, "host:devices-l")?;
        let mut length = [0; 4];
        self.read(&socket, &mut length)?;
        if !length.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let n = usize::from_str_radix(std::str::from_utf8(&length).ok()?, 16).ok()?;
        if !(1..=4096).contains(&n) {
            return None;
        }
        let mut list = vec![0; n];
        self.read(&socket, &mut list)?;
        self.eof(&socket)?;
        self.selected.matches(&list).then_some(())
    }

    // AOSP shell_protocol.h: one channel byte and a little-endian u32.
    // Accept only bounded stdout, a single one-byte zero exit, then EOF.
    fn stdout(&self, socket: &TcpStream) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let mut channel = [0];
            let mut size = [0; 4];
            self.read(socket, &mut channel)?;
            self.read(socket, &mut size)?;
            match (channel[0], u32::from_le_bytes(size) as usize) {
                (1, n) if n > 0 && n <= MAX_REPLY - out.len() => {
                    let start = out.len();
                    out.resize(start + n, 0);
                    self.read(socket, &mut out[start..])?;
                }
                (3, 1) => {
                    let mut code = [0];
                    self.read(socket, &mut code)?;
                    if code != [0] {
                        return None;
                    }
                    self.eof(socket)?;
                    return Some(out);
                }
                _ => return None, // includes stderr, unknown channels and malformed exits
            }
        }
    }
}

#[cfg(any(windows, test))]
fn setup_deadline(budget: Duration) -> Instant {
    Instant::now() + budget.min(Duration::from_secs(5))
}

// Owner callbacks may cross the deadline, even when they return success.
// Use the checked timestamp for renewal as well as for the time left.
#[cfg(any(windows, test))]
fn confirmed_at(
    until: Instant,
    current: impl FnOnce() -> bool,
    now: impl Fn() -> Instant,
) -> Option<Instant> {
    let before = now();
    if before >= until || !current() {
        return None;
    }
    let after = now();
    (before <= after && after < until).then_some(after)
}

/// The caller invalidates the selection on reselect (even the same serial)
/// or detach. The daemon attests each fresh socket before the first request.
#[cfg(windows)]
pub fn prepare_selected_windows<'a>(
    pc: Identity,
    selected: Selection<'a>,
    daemon: &crate::windows_adb_owner::DaemonOwner,
    current: impl Fn() -> Option<Selection<'a>>,
    budget: Duration,
) -> Option<Candidate> {
    let until = setup_deadline(budget);
    if [
        "ADB_SERVER_SOCKET",
        "ANDROID_ADB_SERVER_ADDRESS",
        "ANDROID_ADB_SERVER_PORT",
        "ADB_SERVER_PORT",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some())
    {
        return None;
    }
    let owner_current =
        || daemon.verify(None) == Some(selected.daemon_epoch) && current() == Some(selected);
    confirmed_at(until, owner_current, Instant::now)?;
    let result = prepare_bound(
        5037,
        pc,
        selected,
        |_| {
            if daemon.liveness_epoch()? == selected.daemon_epoch {
                current()
            } else {
                None
            }
        },
        |socket| daemon.verify(Some(socket)) == Some(selected.daemon_epoch),
        until,
    )?;
    confirmed_at(until, owner_current, Instant::now)?;
    Some(result)
}

#[cfg(test)]
fn prepare_on<'a>(
    port: u16,
    pc: Identity,
    selected: Selection<'a>,
    current: impl Fn(Option<&TcpStream>) -> Option<Selection<'a>>,
    budget: Duration,
) -> Option<Candidate> {
    prepare_bound(
        port,
        pc,
        selected,
        current,
        |_| true,
        setup_deadline(budget),
    )
}

#[cfg(any(windows, test))]
fn prepare_bound<'a>(
    port: u16,
    pc: Identity,
    selected: Selection<'a>,
    current: impl Fn(Option<&TcpStream>) -> Option<Selection<'a>>,
    attest: impl Fn(&TcpStream) -> bool,
    until: Instant,
) -> Option<Candidate> {
    if !selected.valid() {
        return None;
    }
    let attempt = Attempt {
        selected,
        current,
        attest,
        until,
    };
    attempt.verify_list(port)?;
    let socket = attempt.connect(port)?;
    attempt.request(
        &socket,
        &format!("host:transport-id:{}", selected.transport_id),
    )?;
    let pin = pc.pin();
    let service = format!(
        "shell,v2,raw:content call --uri content://com.vrfusion.tracker.h2pairing --method prepare_h2_v1 --arg {}",
        hex(&pin)
    );
    attempt.request(&socket, &service)?;
    let (phone_der, phone_pin) = phone_leaf(&attempt.stdout(&socket)?)?;
    if phone_pin == pin {
        return None;
    }
    attempt.remaining(Some(&socket))?;
    Some(Candidate {
        selected: OwnedSelection::from_selection(selected),
        pc,
        phone_der,
        phone_pin,
    })
}

#[cfg(any(windows, test))]
struct VideoLife<'a> {
    owner: Box<dyn Fn() -> bool + 'a>,
    hard: Instant,
    window: Cell<Instant>,
    retired: Cell<bool>,
    poll: Cell<bool>,
}
#[cfg(any(windows, test))]
impl VideoLife<'_> {
    fn remaining(&self) -> Option<Duration> {
        let (now, until) = self.checked_window(Instant::now)?;
        Some(until - now)
    }
    fn checked_window(&self, now: impl Fn() -> Instant) -> Option<(Instant, Instant)> {
        if self.retired.get() {
            return None;
        }
        let until = self.window.get().min(self.hard);
        let Some(at) = confirmed_at(until, &self.owner, now) else {
            self.retired.set(true);
            return None;
        };
        Some((at, until))
    }
    fn begin_window(&self, budget: Duration, now: impl Fn() -> Instant) -> bool {
        if budget.is_zero() {
            self.retired.set(true);
            return false;
        }
        let Some((at, _)) = self.checked_window(now) else {
            return false;
        };
        self.window
            .set((at + budget.min(Duration::from_secs(1))).min(self.hard));
        true
    }
}
#[cfg(any(windows, test))]
struct AdbVideoIo<'a> {
    socket: TcpStream,
    life: Rc<VideoLife<'a>>,
}
#[cfg(any(windows, test))]
impl AdbVideoIo<'_> {
    fn transfer(&self, mut op: impl FnMut(&TcpStream) -> io::Result<usize>) -> io::Result<usize> {
        loop {
            let left = self.life.remaining().ok_or_else(crate::failure)?;
            match op(&self.socket) {
                Ok(n) if self.life.remaining().is_some() => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && self.life.poll.get() => {
                    return Err(e)
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(left.min(Duration::from_millis(3)))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                _ => {
                    self.life.retired.set(true);
                    return Err(crate::failure());
                }
            }
        }
    }
}
#[cfg(any(windows, test))]
impl Read for AdbVideoIo<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.transfer(|mut s| s.read(b))
    }
}
#[cfg(any(windows, test))]
impl Write for AdbVideoIo<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.transfer(|mut s| s.write(b))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.life.remaining().map(|_| ()).ok_or_else(crate::failure)
    }
}
#[cfg(any(windows, test))]
impl Drop for AdbVideoIo<'_> {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

/// Authenticated direct ADB device-local TCP stream, with one public scope
/// and challenge. Keep all accesses on the owning thread; the current lease
/// and absolute per-record I/O deadline are enforced even during TLS I/O.
#[cfg(any(windows, test))]
pub struct SelectedVideo<'a> {
    channel: Client<AdbVideoIo<'a>, Box<dyn Fn() -> bool + 'a>>,
    life: Rc<VideoLife<'a>>,
    scope: VideoScope,
    challenge: [u8; 16],
}
#[cfg(any(windows, test))]
impl SelectedVideo<'_> {
    pub fn scope(&self) -> VideoScope {
        self.scope
    }
    pub fn challenge(&self) -> [u8; 16] {
        self.challenge
    }
    pub fn offer_record(&self) -> String {
        self.scope.offer(self.challenge).expect("validated scope")
    }
    /// Begin one bounded complete control record/AU transaction. No extension
    /// of an expired window or of the fixed 30-second test lifetime.
    pub fn begin_io_window(&mut self, budget: Duration) -> bool {
        if !self.channel.is_current() || !self.life.begin_window(budget, Instant::now) {
            self.channel.retire();
            return false;
        }
        true
    }
    pub fn is_current(&mut self) -> bool {
        self.channel.is_current()
    }
    /// Nonblocking peek at authenticated plaintext. A partial TLS record
    /// stays inside the same Rustls session; no application ACK is invented.
    pub fn poll_read(&mut self, b: &mut [u8]) -> io::Result<Option<usize>> {
        self.life.poll.set(true);
        let result = self.channel.poll_read(b);
        self.life.poll.set(false);
        result
    }
    pub fn retire(&mut self) {
        self.life.retired.set(true);
        self.channel.retire();
    }
}
#[cfg(any(windows, test))]
impl Read for SelectedVideo<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.channel.read(b)
    }
}
#[cfg(any(windows, test))]
impl Write for SelectedVideo<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.channel.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.channel.flush()
    }
}

#[cfg(windows)]
pub fn open_selected_video_windows<'a>(
    candidate: Candidate,
    scope: VideoScope,
    daemon: &'a crate::windows_adb_owner::DaemonOwner,
    current: impl Fn() -> Option<Selection<'a>> + 'a,
    scope_current: impl Fn() -> bool + 'a,
    budget: Duration,
) -> Option<SelectedVideo<'a>> {
    let until = setup_deadline(budget);
    if [
        "ADB_SERVER_SOCKET",
        "ANDROID_ADB_SERVER_ADDRESS",
        "ANDROID_ADB_SERVER_PORT",
        "ADB_SERVER_PORT",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some())
    {
        return None;
    }
    let selected = candidate.selected.clone();
    let epoch = selected.daemon_epoch;
    confirmed_at(
        until,
        || {
            daemon.verify(None) == Some(epoch)
                && current() == Some(selected.view())
                && scope_current()
        },
        Instant::now,
    )?;
    open_video_bound(
        5037,
        candidate,
        scope,
        Box::new(move || {
            daemon.liveness_epoch() == Some(epoch)
                && current() == Some(selected.view())
                && scope_current()
        }),
        |socket| daemon.verify(Some(socket)) == Some(epoch),
        || daemon.verify(None) == Some(epoch),
        until,
    )
}

/// Same owned Windows route, suitable for a native opaque handle that must
/// not borrow its own strings or process object. The callback must enforce
/// the precise selected-device generation and source scope throughout.
#[cfg(windows)]
pub(crate) fn open_selected_video_owned_windows(
    candidate: Candidate,
    scope: VideoScope,
    daemon: Rc<crate::windows_adb_owner::DaemonOwner>,
    current: Rc<dyn Fn() -> bool>,
    budget: Duration,
) -> Option<SelectedVideo<'static>> {
    let until = setup_deadline(budget);
    if [
        "ADB_SERVER_SOCKET",
        "ANDROID_ADB_SERVER_ADDRESS",
        "ANDROID_ADB_SERVER_PORT",
        "ADB_SERVER_PORT",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some())
    {
        return None;
    }
    let epoch = candidate.selection().daemon_epoch;
    confirmed_at(
        until,
        || daemon.verify(None) == Some(epoch) && current(),
        Instant::now,
    )?;
    let held = daemon.clone();
    open_video_bound(
        5037,
        candidate,
        scope,
        Box::new(move || held.liveness_epoch() == Some(epoch) && current()),
        |socket| daemon.verify(Some(socket)) == Some(epoch),
        || daemon.verify(None) == Some(epoch),
        until,
    )
}

#[cfg(any(windows, test))]
fn open_video_bound<'a>(
    port: u16,
    candidate: Candidate,
    scope: VideoScope,
    owner: Box<dyn Fn() -> bool + 'a>,
    attest: impl Fn(&TcpStream) -> bool,
    final_owner: impl Fn() -> bool,
    until: Instant,
) -> Option<SelectedVideo<'a>> {
    use ring::rand::{SecureRandom, SystemRandom};
    if !scope.valid()
        || !candidate.selected.view().valid()
        || candidate.pc.born.elapsed() >= OFFER_TTL
        || confirmed_at(until, &owner, Instant::now).is_none()
    {
        return None;
    }
    let mut challenge = [0u8; 16];
    SystemRandom::new().fill(&mut challenge).ok()?;
    let arg = scope.provision_argument(candidate.pc.pin(), challenge)?;
    let now = Instant::now();
    let selected = candidate.selected.view();
    let life = Rc::new(VideoLife {
        owner,
        hard: now + Duration::from_secs(30),
        window: Cell::new(until),
        retired: Cell::new(false),
        poll: Cell::new(false),
    });
    let socket = {
        let attempt = Attempt {
            selected,
            current: |_: Option<&TcpStream>| life.remaining().map(|_| selected),
            attest,
            until,
        };
        attempt.verify_list(port)?;
        let shell = attempt.connect(port)?;
        let transport = format!("host:transport-id:{}", selected.transport_id);
        attempt.request(&shell, &transport)?;
        let service=format!("shell,v2,raw:content call --uri content://com.vrfusion.tracker.h2pairing --method open_h2_v1 --arg {arg}");
        attempt.request(&shell, &service)?;
        let phone_port = loopback_port(&attempt.stdout(&shell)?)?;
        drop(shell);
        let stream = attempt.connect(port)?;
        attempt.request(&stream, &transport)?;
        // AOSP local service tcp:<port>: phone localhost only. No forwarding
        // rule, persistent listener, alternate hostname, or serial fallback.
        attempt.request(&stream, &format!("tcp:{phone_port}"))?;
        attempt.remaining(Some(&stream))?;
        stream
    };
    if !final_owner() || life.remaining().is_none() {
        return None;
    }
    let io = AdbVideoIo {
        socket,
        life: life.clone(),
    };
    let check = life.clone();
    let channel = Client::open(
        candidate.pc,
        &candidate.phone_der,
        candidate.phone_pin,
        io,
        Box::new(move || check.remaining().is_some()) as Box<dyn Fn() -> bool + 'a>,
    )
    .ok()?;
    if !life.begin_window(Duration::from_secs(1), Instant::now) {
        return None;
    }
    Some(SelectedVideo {
        channel,
        life,
        scope,
        challenge,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        net::TcpListener,
        sync::atomic::{AtomicU8, Ordering::SeqCst},
    };

    const ROUTE: Selection<'static> = Selection {
        serial: "Demo_A-1",
        usb_path: "usb:1-4.2",
        transport_id: 17,
        daemon_epoch: 7,
        selection_epoch: 3,
    };
    const ROW: &str =
        "Demo_A-1               device usb:1-4.2 product:test model:X device:Y transport_id:17\n";
    const LIMIT: Duration = Duration::from_secs(3);
    const EXIT: &[u8] = &[3, 1, 0, 0, 0, 0];

    const VIDEO_SCOPE: VideoScope = VideoScope {
        attempt: 7,
        revision: 8,
        generation: u64::MAX - 2,
        epoch: 9,
        codec: 1,
        width: 1600,
        height: 800,
        fps_milli: 60000,
    };

    fn read_service(s: &mut TcpStream) -> String {
        let mut size = [0; 4];
        s.read_exact(&mut size).unwrap();
        let n = usize::from_str_radix(std::str::from_utf8(&size).unwrap(), 16).unwrap();
        assert!((1..=1024).contains(&n));
        let mut b = vec![0; n];
        s.read_exact(&mut b).unwrap();
        String::from_utf8(b).unwrap()
    }

    fn scope_request(stream: &mut TcpStream, pin: [u8; 32]) -> [u8; 16] {
        expect(stream, "host:transport-id:17");
        stream.write_all(b"OKAY").unwrap();
        let service = read_service(stream);
        let arg=service.strip_prefix("shell,v2,raw:content call --uri content://com.vrfusion.tracker.h2pairing --method open_h2_v1 --arg ").unwrap();
        let c = arg.split(':').nth(1).unwrap();
        assert_eq!(c.len(), 32);
        let mut challenge = [0; 16];
        for i in 0..16 {
            challenge[i] = u8::from_str_radix(&c[i * 2..i * 2 + 2], 16).unwrap();
        }
        assert_eq!(arg, VIDEO_SCOPE.provision_argument(pin, challenge).unwrap());
        stream.write_all(b"OKAY").unwrap();
        challenge
    }

    fn accept(listener: &TcpListener) -> TcpStream {
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < LIMIT, "missing fake connection");
            match listener.accept() {
                Ok((s, peer)) => {
                    assert!(peer.ip().is_loopback());
                    s.set_nonblocking(false).unwrap();
                    s.set_read_timeout(Some(LIMIT)).unwrap();
                    s.set_write_timeout(Some(LIMIT)).unwrap();
                    return s;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1))
                }
                Err(e) => panic!("{e}"),
            }
        }
    }

    fn expect(s: &mut TcpStream, service: &str) {
        let request = format!("{:04x}{service}", service.len());
        let mut buf = vec![0; request.len()];
        s.read_exact(&mut buf).unwrap();
        assert_eq!(buf, request.as_bytes());
    }

    fn expect_closed(s: &mut TcpStream) {
        // Windows may reset or abort when the client drops unread status bytes.
        match s.read(&mut [0]) {
            Ok(0) => (),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                ) => {}
            result => panic!("expected close without another request, got {result:?}"),
        }
    }

    fn listing(listener: &TcpListener, response: &[u8]) {
        let mut s = accept(listener);
        expect(&mut s, "host:devices-l");
        s.write_all(response).unwrap();
    }

    fn route(listener: &TcpListener) -> TcpStream {
        listing(listener, format!("OKAY{:04X}{ROW}", ROW.len()).as_bytes());
        let mut s = accept(listener);
        expect(&mut s, "host:transport-id:17");
        s
    }

    fn shell(listener: &TcpListener, pin: &str) -> TcpStream {
        let mut s = route(listener);
        s.write_all(b"OKAY").unwrap();
        expect(&mut s, &format!("shell,v2,raw:content call --uri content://com.vrfusion.tracker.h2pairing --method prepare_h2_v1 --arg {pin}"));
        s
    }

    fn frame(bytes: &[u8]) -> Vec<u8> {
        [&[1][..], &(bytes.len() as u32).to_le_bytes(), bytes].concat()
    }

    fn bundle(phone: &[u8]) -> String {
        format!(
            "Result: Bundle[{{cert_der_hex={}, cert_sha256={}}}]\n",
            hex(phone),
            hex(&public_pin(phone))
        )
    }

    fn run(
        budget: Duration,
        server: impl FnOnce(&TcpListener, &AtomicU8, &str, &[u8]) + Send,
    ) -> Option<Candidate> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_ne!(port, 5037);
        let epoch = AtomicU8::new(0);
        let pc = Identity::new().unwrap();
        let public = pc.public_der().to_vec();
        let pin = hex(&public_pin(&public));
        thread::scope(|scope| {
            let fake = scope.spawn(|| server(&listener, &epoch, &pin, &public));
            let result = prepare_on(
                port,
                pc,
                ROUTE,
                |socket| {
                    if let Some(s) = socket {
                        assert_eq!(
                            s.peer_addr().unwrap(),
                            SocketAddr::from((Ipv4Addr::LOCALHOST, port))
                        );
                    }
                    match epoch.load(SeqCst) {
                        0 => Some(ROUTE),
                        1 => Some(Selection {
                            selection_epoch: 4,
                            ..ROUTE
                        }),
                        2 => Some(Selection {
                            daemon_epoch: 8,
                            ..ROUTE
                        }),
                        _ => None,
                    }
                },
                budget,
            );
            fake.join().unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock,
                "unexpected extra connection"
            );
            if let Some(c) = &result {
                assert!(c.selected.view() == ROUTE);
                assert_eq!(c.pc.public_der(), public);
            }
            result
        })
    }

    #[test]
    fn owner_check_cannot_renew_expired_window() {
        let tick = Duration::from_nanos(1);
        let end = Instant::now() + LIMIT;
        for (window, hard) in [(end, end + LIMIT), (end + LIMIT, end)] {
            for after in [end, end + tick] {
                let clock = Cell::new(end - tick);
                let life = VideoLife {
                    owner: Box::new(|| {
                        clock.set(after);
                        true
                    }),
                    hard,
                    window: Cell::new(window),
                    retired: Cell::new(false),
                    poll: Cell::new(false),
                };
                assert!(!life.begin_window(LIMIT, || clock.get()));
                assert_eq!(life.window.get(), window);
                assert!(life.retired.get());
                assert!(!life.begin_window(LIMIT, || end - tick));
            }
        }
    }

    #[test]
    fn renewal_uses_confirmed_time_and_never_exceeds_hard_stop() {
        let tick = Duration::from_nanos(1);
        let end = Instant::now() + LIMIT;
        let clock = Cell::new(end - tick - tick);
        let life = VideoLife {
            owner: Box::new(|| {
                clock.set(clock.get() + tick);
                true
            }),
            hard: end + Duration::from_secs(1),
            window: Cell::new(end),
            retired: Cell::new(false),
            poll: Cell::new(false),
        };
        assert!(life.begin_window(LIMIT, || clock.get()));
        assert_eq!(life.window.get(), end - tick + Duration::from_secs(1));
        clock.set(life.hard - tick - tick - tick);
        assert!(life.begin_window(LIMIT, || clock.get()));
        assert_eq!(life.window.get(), life.hard);
        clock.set(life.hard - tick);
        assert!(life.checked_window(|| clock.get()).is_none());
        assert!(life.retired.get());
    }

    #[test]
    fn expired_setup_cannot_publish_after_successful_owner_check() {
        let end = Instant::now() + LIMIT;
        let clock = Cell::new(end - Duration::from_nanos(1));
        assert!(confirmed_at(
            end,
            || {
                clock.set(end);
                true
            },
            || clock.get()
        )
        .is_none());
        assert!(confirmed_at(end, || panic!("already expired"), || end).is_none());
        assert!(confirmed_at(end, || false, Instant::now).is_none());
    }

    #[test]
    fn expired_setup_cannot_start_video_route() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let phone = Identity::create(true).unwrap();
        let candidate = Candidate {
            selected: OwnedSelection::from_selection(ROUTE),
            pc: Identity::new().unwrap(),
            phone_der: phone.public_der().to_vec(),
            phone_pin: phone.pin(),
        };
        assert!(open_video_bound(
            listener.local_addr().unwrap().port(),
            candidate,
            VIDEO_SCOPE,
            Box::new(|| panic!("owner queried after expiry")),
            |_| panic!("unexpected socket"),
            || panic!("unexpected handoff"),
            Instant::now(),
        )
        .is_none());
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn exact_pin_fragmented_stdout_and_exit() {
        let phone = Identity::new().unwrap();
        let text = bundle(phone.public_der());
        let c = run(LIMIT, |listener, _, pin, _| {
            let mut s = shell(listener, pin);
            let reply = [
                b"OKAY".as_slice(),
                &frame(&text.as_bytes()[..9]),
                &frame(&text.as_bytes()[9..]),
                EXIT,
            ]
            .concat();
            for chunk in reply.chunks(3) {
                s.write_all(chunk).unwrap()
            }
        })
        .unwrap();
        assert_eq!(c.phone_der, phone.public_der());
        assert_eq!(c.phone_pin, phone.pin());
    }

    #[test]
    fn require_exact_unique_authorized_usb_row() {
        assert!(ROUTE.matches(ROW.as_bytes()));
        for row in [
            ROW.repeat(2),
            ROW.replace("device ", "unauthorized "),
            ROW.replace("device ", "offline "),
            ROW.replace("Demo_A-1", "Demo_A-11"),
            ROW.replace("usb:1-4.2 ", ""),
            ROW.replace("usb:1-4.2", "usb:1-4.3"),
            ROW.replace("usb:1-4.2", "local"),
            ROW.replace("transport_id:17", ""),
            ROW.replace("id:17", "id:017"),
            ROW.replace("id:17", "id:18"),
            ROW.replace("id:17", "id:17 transport_id:17"),
            ROW.replace("model:X", "usb:1-4.2"),
            ROW.replace("model:X", "model:X\0"),
            ROW.trim_end().to_owned(),
        ] {
            assert!(!ROUTE.matches(row.as_bytes()));
        }
        for r in [
            Selection {
                selection_epoch: 0,
                ..ROUTE
            },
            Selection {
                daemon_epoch: 0,
                ..ROUTE
            },
            Selection {
                transport_id: 0,
                ..ROUTE
            },
            Selection {
                serial: "x:5555",
                ..ROUTE
            },
            Selection {
                usb_path: "",
                ..ROUTE
            },
            Selection {
                usb_path: "usb:1 x",
                ..ROUTE
            },
        ] {
            assert!(!r.valid())
        }
    }

    #[test]
    fn no_connection_without_lease_or_remaining_budget() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        for (lease, budget) in [(None, LIMIT), (Some(ROUTE), Duration::ZERO)] {
            assert!(prepare_on(port, Identity::new().unwrap(), ROUTE, |_| lease, budget).is_none());
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        }
    }

    #[test]
    fn no_command_on_fresh_unattested_socket() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        thread::scope(|scope| {
            let server = scope.spawn(|| {
                let stream = accept(&listener);
                stream.set_read_timeout(Some(LIMIT)).unwrap();
                match (&stream).read(&mut [0]) {
                    Ok(0) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                        ) => {}
                    other => panic!("attestation failure must send no byte: {other:?}"),
                }
            });
            assert!(prepare_bound(
                port,
                Identity::new().unwrap(),
                ROUTE,
                |_| Some(ROUTE),
                |_| false,
                setup_deadline(LIMIT)
            )
            .is_none());
            server.join().unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        });
    }

    #[test]
    fn strict_video_port_reply() {
        assert_eq!(
            loopback_port(b"Result: Bundle[{loopback_port=65535}]\r\n"),
            Some(65535)
        );
        for bad in [
            "Result: Bundle[{loopback_port=0}]",
            "Result: Bundle[{loopback_port=0655}]",
            "Result: Bundle[{loopback_port=65536}]",
            "Result: Bundle[{loopback_port=-1}]",
            "Result: Bundle[{loopback_port=12, extra=4}]",
            "Result: Bundle[{loopback_port=12, loopback_port=12}]",
            "Result: Bundle[{loopback_port=12}]\n\n",
            "Result: Bundle[{loopback_port=12}] ",
            "Result: null",
        ] {
            assert_eq!(loopback_port(bad.as_bytes()), None);
        }
    }

    #[test]
    fn selected_direct_video_real_mutual_tls() {
        use crate::{provider, RootCertStore, StreamOwned};
        use rustls::{
            server::WebPkiClientVerifier, sign::SingleCertAndKey, ServerConfig, ServerConnection,
        };
        use std::{
            cell::Cell,
            sync::{atomic::AtomicBool, Arc},
        };
        let pc = Identity::new().unwrap();
        let phone = Identity::create(true).unwrap();
        let pin = pc.pin();
        let mut roots = RootCertStore::empty();
        roots.add(pc.key.cert[0].clone()).unwrap();
        let p = Arc::new(provider());
        let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), p.clone())
            .build()
            .unwrap();
        let config = Arc::new(
            ServerConfig::builder_with_provider(p)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_client_cert_verifier(verifier)
                .with_cert_resolver(Arc::new(SingleCertAndKey::from(phone.key.clone()))),
        );
        let public_reply = bundle(phone.public_der());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let live = Arc::new(AtomicBool::new(true));
        let reply_allowed = AtomicBool::new(false);
        let attestations = Cell::new(0);
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let mut first = shell(&listener, &hex(&pin));
                first
                    .write_all(
                        &[b"OKAY".as_slice(), &frame(public_reply.as_bytes()), EXIT].concat(),
                    )
                    .unwrap();
                drop(first);
                listing(&listener, format!("OKAY{:04X}{ROW}", ROW.len()).as_bytes());
                let mut provision = accept(&listener);
                let challenge = scope_request(&mut provision, pin);
                provision
                    .write_all(
                        &[&frame(b"Result: Bundle[{loopback_port=45777}]\n")[..], EXIT].concat(),
                    )
                    .unwrap();
                drop(provision);
                let mut raw = accept(&listener);
                expect(&mut raw, "host:transport-id:17");
                raw.write_all(b"OKAY").unwrap();
                expect(&mut raw, "tcp:45777");
                raw.write_all(b"OKAY").unwrap();
                let mut tls = StreamOwned::new(ServerConnection::new(config).unwrap(), raw);
                let offer = VIDEO_SCOPE.offer(challenge).unwrap();
                let mut b = vec![0; offer.len()];
                tls.read_exact(&mut b).unwrap();
                assert_eq!(b, offer.as_bytes());
                let until = Instant::now() + LIMIT;
                while !reply_allowed.load(SeqCst) {
                    assert!(Instant::now() < until);
                    thread::sleep(Duration::from_millis(1));
                }
                tls.write_all(b"ready").unwrap();
                tls.flush().unwrap();
            });
            let candidate = prepare_bound(
                port,
                pc,
                ROUTE,
                |_| Some(ROUTE),
                |_| {
                    attestations.set(attestations.get() + 1);
                    true
                },
                setup_deadline(LIMIT),
            )
            .unwrap();
            let check = live.clone();
            let mut video = open_video_bound(
                port,
                candidate,
                VIDEO_SCOPE,
                Box::new(move || check.load(SeqCst)),
                |_| {
                    attestations.set(attestations.get() + 1);
                    true
                },
                || true,
                setup_deadline(LIMIT),
            )
            .unwrap();
            assert_eq!(attestations.get(), 5);
            assert!(video.scope() == VIDEO_SCOPE && video.is_current());
            let offer = video.offer_record();
            video.write_all(offer.as_bytes()).unwrap();
            video.flush().unwrap();
            let mut b = [0; 5];
            let poll_started = Instant::now();
            assert_eq!(video.poll_read(&mut b).unwrap(), None);
            assert!(poll_started.elapsed() < Duration::from_millis(250) && video.is_current());
            reply_allowed.store(true, SeqCst);
            video.read_exact(&mut b).unwrap();
            assert_eq!(&b, b"ready");
            live.store(false, SeqCst);
            assert!(!video.is_current());
            live.store(true, SeqCst);
            assert!(!video.is_current());
            worker.join().unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        });
    }

    #[test]
    fn no_second_connection_after_stale_or_ambiguous_list() {
        for row in [
            ROW.repeat(2),
            ROW.replace("id:17", "id:18"),
            ROW.replace("device ", "offline "),
        ] {
            assert!(run(LIMIT, |l, _, _, _| {
                listing(l, format!("OKAY{:04x}{row}", row.len()).as_bytes());
            })
            .is_none());
        }
        assert!(run(LIMIT, |l, epoch, _, _| {
            let mut s = accept(l);
            expect(&mut s, "host:devices-l");
            s.write_all(format!("OKAY{:04x}{ROW}", ROW.len()).as_bytes())
                .unwrap();
            // Same row and ID, new daemon before the list socket closes.
            epoch.store(2, SeqCst);
        })
        .is_none());
    }

    #[test]
    fn cancellation_interrupts_a_stalled_frame() {
        assert!(run(LIMIT, |l, epoch, pin, _| {
            let mut s = shell(l, pin);
            s.write_all(b"OKAY\x01\x12").unwrap();
            s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            thread::sleep(Duration::from_millis(30));
            epoch.store(3, SeqCst);
            expect_closed(&mut s);
        })
        .is_none());
    }

    #[test]
    fn reject_bad_list_framing_or_transport_status() {
        for bytes in [
            "FAIL0000",
            "OKAY+001a",
            "OKAYffff",
            "OKAY0001",
            "OKAY0001ab",
            "OKAY0000",
        ] {
            assert!(run(LIMIT, |l, _, _, _| listing(l, bytes.as_bytes())).is_none());
        }
        assert!(run(LIMIT, |l, _, _, _| {
            let mut s = route(l);
            s.write_all(b"FAIL0000").unwrap();
            expect_closed(&mut s);
        })
        .is_none());
    }

    #[test]
    fn malformed_shell_cannot_publish_even_valid_bundle() {
        let phone = Identity::new().unwrap();
        let good = frame(bundle(phone.public_der()).as_bytes());
        for tail in [
            &[][..],
            &[3, 1, 0, 0, 0, 1],
            &[3, 1, 0, 0, 0],
            &[3, 0, 0, 0, 0],
            &[3, 2, 0, 0, 0, 0, 0],
            &[2, 1, 0, 0, 0, b'!', 3, 1, 0, 0, 0, 0],
            &[9, 0, 0, 0, 0, 3, 1, 0, 0, 0, 0],
            &[1, 255, 255, 255, 255],
            &[3, 1, 0, 0, 0, 0, 3, 1, 0, 0, 0, 0],
            &[3, 1, 0, 0, 0, 0, b'x'],
        ] {
            assert!(run(LIMIT, |l, _, pin, _| {
                shell(l, pin)
                    .write_all(&[b"OKAY".as_slice(), &good, tail].concat())
                    .unwrap();
            })
            .is_none());
        }
        for malformed in [
            b"FAIL0000".to_vec(),
            [
                b"OKAY".as_slice(),
                &frame(&vec![1; MAX_REPLY]),
                &frame(b"x"),
                EXIT,
            ]
            .concat(),
        ] {
            assert!(run(LIMIT, |l, _, pin, _| shell(l, pin)
                .write_all(&malformed)
                .unwrap())
            .is_none());
        }
    }

    #[test]
    fn reject_reflection_wrong_hash_and_malformed_der() {
        for mode in 0..3 {
            assert!(run(LIMIT, |l, _, pin, pc| {
                let text = match mode {
                    0 => bundle(pc),
                    1 => bundle(b"invalid"),
                    _ => bundle(Identity::new().unwrap().public_der())
                        .replace("cert_sha256=", "cert_sha256=0"),
                };
                shell(l, pin)
                    .write_all(&[b"OKAY".as_slice(), &frame(text.as_bytes()), EXIT].concat())
                    .unwrap();
            })
            .is_none());
        }
    }

    #[test]
    fn reselect_restart_or_cancel_before_shell_sends_no_command() {
        for change in 1..=3 {
            assert!(run(LIMIT, |l, epoch, _, _| {
                let mut s = route(l);
                epoch.store(change, SeqCst);
                let _ = s.write_all(b"OKAY");
                expect_closed(&mut s);
            })
            .is_none());
        }
    }

    #[test]
    fn revoked_after_dispatch_discards_even_valid_result() {
        let text = bundle(Identity::new().unwrap().public_der());
        for change in 1..=3 {
            assert!(run(LIMIT, |l, epoch, pin, _| {
                let mut s = shell(l, pin);
                s.write_all(&[b"OKAY".as_slice(), &frame(text.as_bytes())].concat())
                    .unwrap();
                epoch.store(change, SeqCst);
                let _ = s.write_all(EXIT);
            })
            .is_none());
        }
    }

    #[test]
    fn deadline_covers_all_fragments_and_eof() {
        let text = bundle(Identity::new().unwrap().public_der());
        assert!(run(Duration::from_millis(300), |l, _, pin, _| {
            let mut s = shell(l, pin);
            let _ = s.write_all(&[b"OKAY".as_slice(), &frame(text.as_bytes())].concat());
            for b in EXIT {
                thread::sleep(Duration::from_millis(65));
                if s.write_all(&[*b]).is_err() {
                    break;
                }
            }
        })
        .is_none());
    }
}
