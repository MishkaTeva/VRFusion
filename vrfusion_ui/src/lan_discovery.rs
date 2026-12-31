use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    sync::{atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver, TryRecvError}, Arc},
    thread,
    time::{Duration, Instant},
};

const PORT: u16 = 9553;
const TIMEOUT: Duration = Duration::from_millis(1200);
const RESULT_LEASE: Duration = Duration::from_secs(30);
const MAX_INTERFACES: usize = 8;
const MAX_PHONES: usize = 64;
const MAX_REPLY: usize = 192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Phone {
    pub(crate) ip: Ipv4Addr,
    pub(crate) name: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) max_hz_milli: u32,
    pub(crate) tracking: bool,
    /// Discovery capabilities are informational, never the codec eligibility gate.
    pub(crate) caps: u8,
    // A private address alone cannot select a physical path if local routes overlap.
    pub(crate) route_ambiguous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Interface {
    ip: Ipv4Addr,
    network: Ipv4Addr,
    broadcast: Ipv4Addr,
    mask: u32,
    interface_index: u32,
}

impl Interface {
    fn new(ip: Ipv4Addr, prefix: u8) -> Option<Self> {
        // Directed broadcasts only for RFC1918 subnets on a local physical
        // interface; never scan address ranges or send to a public broadcast.
        if !ip.is_private() || !(8..=30).contains(&prefix) { return None; }
        let mask = u32::MAX << (32 - prefix);
        let network = Ipv4Addr::from(u32::from(ip) & mask);
        let broadcast = Ipv4Addr::from(u32::from(network) | !mask);
        if !network.is_private() || !broadcast.is_private() || ip == network || ip == broadcast {
            return None;
        }
        Some(Self { ip, network, broadcast, mask, interface_index: 0 })
    }

    fn accepts(self, source: Ipv4Addr) -> bool {
        source.is_private() && source != self.ip && source != self.network && source != self.broadcast
            && (u32::from(source) & self.mask) == u32::from(self.network)
    }
}

// Fail closed for overlapping on-link physical IPv4 prefixes, even if the
// longest prefix or the first response would otherwise produce a choice.
fn unique_interface(interfaces: &[Interface], selected: Ipv4Addr) -> Option<Interface> {
    // A selected address assigned locally is never a remote phone.
    if interfaces.iter().any(|i|i.ip==selected||i.network==selected||i.broadcast==selected){return None;}
    let mut matching=interfaces.iter().copied().filter(|i|i.accepts(selected));
    let chosen=matching.next()?;
    if matching.any(|i|i!=chosen)||interfaces.iter().any(|i|i.ip==chosen.ip&&*i!=chosen) {return None;}
    Some(chosen)
}

pub(crate) fn result_selectable(phone:&Phone, known:&[Phone], expires:Option<Instant>, now:Instant)->bool{
    expires.is_some_and(|until|now<until)&&!phone.route_ambiguous&&phone.ip.is_private()
        &&known.iter().any(|candidate|candidate==phone)
}

/// Endpoint-specific local route evidence for an explicit LAN-only Start.
/// UDP connect selects a source address without sending a datagram.
pub(crate) fn direct_lan_source(selected:Ipv4Addr)->Option<Ipv4Addr>{
    let chosen=unique_interface(&physical_private_interfaces(),selected)?;
    let socket=UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED,0)).ok()?;
    socket.connect(SocketAddrV4::new(selected,9550)).ok()?;
    match socket.local_addr().ok()?{
        SocketAddr::V4(source) if *source.ip()==chosen.ip=>Some(chosen.ip),
        _=>None,
    }
}

fn valid_nonce(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn decimal(value: &str, max: u32) -> Option<u32> {
    if value.is_empty() || value.len() > 7 || !value.bytes().all(|b| b.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0')) { return None; }
    value.parse::<u32>().ok().filter(|n| *n <= max)
}

fn decode_base64url(value: &str, max_bytes: usize) -> Option<Vec<u8>> {
    // Canonical base64url without padding. A 64-byte display model needs
    // at most 86 characters; no private identifiers or address fields.
    if value.is_empty() || value.len() > (max_bytes * 4).div_ceil(3) || value.len() % 4 == 1 { return None; }
    let mut bytes = Vec::with_capacity(max_bytes);
    let mut acc = 0u16;
    let mut bits = 0u8;
    for b in value.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u16::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
            acc &= (1u16 << bits) - 1;
        }
    }
    if acc != 0 || bytes.is_empty() || bytes.len() > max_bytes { return None; }
    Some(bytes)
}

fn decode_name(value: &str) -> Option<String> {
    let name = String::from_utf8(decode_base64url(value, 64)?).ok()?;
    // Exclude controls and bidi overrides that could disguise a model/IP.
    if name.trim().is_empty() || name.chars().any(|c| c.is_control()
        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) { return None; }
    Some(name.trim().to_owned())
}

fn parse_reply(data: &[u8], source: SocketAddr, interface: Interface, nonce: &str) -> Option<Phone> {
    if data.is_empty() || data.len() > MAX_REPLY || !data.is_ascii() || !valid_nonce(nonce) { return None; }
    let SocketAddr::V4(source) = source else { return None; };
    let ip = *source.ip();
    if source.port() != PORT || !interface.accepts(ip) { return None; }
    let mut fields = std::str::from_utf8(data).ok()?.split(' ');
    if fields.next()? != "VRFUSION_PHONE_V1" || fields.next()? != nonce { return None; }
    let name = decode_name(fields.next()?)?;
    let width = decimal(fields.next()?, 16384)?;
    let height = decimal(fields.next()?, 16384)?;
    if width == 0 || height == 0 { return None; }
    let max_hz_milli = decimal(fields.next()?, 1_000_000)?;
    let tracking = match fields.next()? { "0" => false, "1" => true, _ => return None };
    let caps = decimal(fields.next()?, 127)? as u8;
    if fields.next().is_some() { return None; }
    Some(Phone { ip, name, width, height, max_hz_milli, tracking, caps, route_ambiguous:false })
}

const MAX_CAPS_REPLY: usize = 2048;

fn parse_caps_reply(data: &[u8], source: SocketAddr, selected: Ipv4Addr, nonce: &str) -> Option<String> {
    if data.is_empty() || data.len() > MAX_CAPS_REPLY || !data.is_ascii() || !valid_nonce(nonce)
        || source != SocketAddr::V4(SocketAddrV4::new(selected, PORT)) { return None; }
    let mut fields = std::str::from_utf8(data).ok()?.split(' ');
    if fields.next()? != "VRFUSION_CAPS_PHONE_V1" || fields.next()? != nonce { return None; }
    let body = decode_base64url(fields.next()?, 1500)?;
    if fields.next().is_some() || !body.is_ascii() || body.iter().any(|b| b.is_ascii_control() || *b == b' ') { return None; }
    let status = String::from_utf8(body).ok()?;
    let payload = status.strip_prefix("STAT:")?;
    let mut keys = BTreeSet::new();
    const ALLOWED: &[&str] = &["DISPLAY_HZ", "DISPLAY_MAX_HZ", "DISPLAY_WIDTH", "DISPLAY_HEIGHT", "POWER_SAVE", "HDR_TYPES", "HEVC_MAIN10", "HDR10PLUS_DECODE", "HDR10PLUS_AU", "DOVI_P81_AU", "AUDIO_DUPLEX", "DOVI_P81_DECODE", "DOVI_P81_MAX_FPS", "H264_DECODE", "H264_2160X1080_MAX_FPS", "H264_4K_DECODE", "H264_4K_MAX_FPS", "HEVC_DECODE", "HEVC_2160X1080_MAX_FPS", "HEVC_4K_DECODE", "HEVC_4K_MAX_FPS", "DV_HW_DECODE", "DV_2160X1080_DECODE", "DV_HW_PROFILES", "DV_2160X1080_PROFILES", "DV_2160X1080_MAX_FPS"];
    for field in payload.split(';') {
        let (key, value) = field.split_once('=')?;
        if !ALLOWED.contains(&key)
            || !value.bytes().all(|b| b.is_ascii_digit() || matches!(b,b'.'|b','|b':'))
            || !keys.insert(key) { return None; }
    }
    // Reject partial discovery hints masquerading as the detailed survey.
    for required in ["HDR10PLUS_AU", "DOVI_P81_AU"] {
        if !keys.contains(required) { return None; }
    }
    Some(status)
}

/// The selected private IPv4 address is the only destination; no broadcast,
/// ADB, service start, or request to any other phone. Nonce is fresh each poll.
pub(crate) fn query_selected_caps(selected: Ipv4Addr) -> Option<String> {
    let interface = unique_interface(&physical_private_interfaces(),selected)?;
    let nonce = random_nonce()?;
    let address = SocketAddrV4::new(selected, PORT);
    let socket = UdpSocket::bind(SocketAddrV4::new(interface.ip, 0)).ok()?;
    socket.connect(address).ok()?;
    socket.set_write_timeout(Some(Duration::from_millis(450))).ok()?;
    socket.send(format!("VRFUSION_CAPS_V1 {nonce} {selected}").as_bytes()).ok()?;
    let deadline = Instant::now()+Duration::from_millis(700);
    let mut buf = [0u8; MAX_CAPS_REPLY+1];
    for _ in 0..16 {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if remaining.is_zero() { return None; }
        socket.set_read_timeout(Some(remaining)).ok()?;
        let (len,source)=socket.recv_from(&mut buf).ok()?;
        if let Some(status)=parse_caps_reply(&buf[..len],source,selected,&nonce) { return Some(status); }
    }
    None
}

fn insert_phone(phones: &mut BTreeMap<Ipv4Addr, Phone>, phone: Phone) {
    // Stable first metadata per actual UDP source. A later ambiguous
    // observation may only retire selection, including when the table is full.
    if let Some(existing)=phones.get_mut(&phone.ip) {
        existing.route_ambiguous|=phone.route_ambiguous;
    } else if phones.len()<MAX_PHONES {
        phones.insert(phone.ip,phone);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScanError { NoInterface, NoSocket, Unavailable, Cancelled, Expired }

pub(crate) struct Scan {
    cancelled: Arc<AtomicBool>,
    result: Receiver<Result<Vec<Phone>, ScanError>>,
    expires: Instant,
}

impl Scan {
    pub(crate) fn start() -> Result<Self, ScanError> {
        let expires=Instant::now()+RESULT_LEASE;
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        let (tx, result) = mpsc::sync_channel(1);
        thread::Builder::new().name("vrfusion-lan-discovery".into()).spawn(move || {
            let _ = tx.send(discover(&flag));
        }).map_err(|_| ScanError::Unavailable)?;
        Ok(Self { cancelled, result, expires })
    }

    pub(crate) fn expires(&self)->Instant{self.expires}

    pub(crate) fn poll(&self) -> Option<Result<Vec<Phone>, ScanError>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(ScanError::Unavailable)),
        }
    }
}

impl Drop for Scan {
    fn drop(&mut self) { self.cancelled.store(true, Ordering::Release); }
}

fn discover(cancelled: &AtomicBool) -> Result<Vec<Phone>, ScanError> {
    if cancelled.load(Ordering::Acquire) { return Err(ScanError::Cancelled); }
    let interfaces = physical_private_interfaces();
    if interfaces.is_empty() { return Err(ScanError::NoInterface); }
    let nonce = random_nonce().ok_or(ScanError::Unavailable)?;
    let request = format!("VRFUSION_DISCOVER_V1 {nonce}");
    let mut sockets = Vec::new();
    for interface in interfaces.iter().copied().take(MAX_INTERFACES) {
        if cancelled.load(Ordering::Acquire) { return Err(ScanError::Cancelled); }
        let Ok(socket) = UdpSocket::bind(SocketAddrV4::new(interface.ip, 0)) else { continue; };
        if socket.set_broadcast(true).is_err() || socket.set_nonblocking(true).is_err() { continue; }
        if socket.send_to(request.as_bytes(), SocketAddrV4::new(interface.broadcast, PORT)).is_ok() {
            sockets.push((interface, socket));
        }
    }
    if sockets.is_empty() { return Err(ScanError::NoSocket); }
    let deadline = Instant::now() + TIMEOUT;
    let mut phones = BTreeMap::new();
    let mut buf = [0u8; MAX_REPLY + 1]; // oversized datagrams are rejected
    while Instant::now() < deadline {
        if cancelled.load(Ordering::Acquire) { return Err(ScanError::Cancelled); }
        for (interface, socket) in &sockets {
            // Bound work per tick even with an untrusted, busy LAN.
            for _ in 0..16 {
                match socket.recv_from(&mut buf) {
                    Ok((length, source)) => {
                        if let Some(mut phone) = parse_reply(&buf[..length], source, *interface, &nonce) {
                            // The interface snapshot is fixed for this scan. Classify
                            // each admitted source only once, not every duplicate packet.
                            if phones.contains_key(&phone.ip)||phones.len()>=MAX_PHONES{continue;}
                            phone.route_ambiguous=unique_interface(&interfaces,phone.ip)!=Some(*interface);
                            insert_phone(&mut phones, phone);
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(phones.into_values().collect())
}

#[cfg(windows)]
fn random_nonce() -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut bytes = [0u8; 16];
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    (status == 0).then(|| bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(not(windows))]
fn random_nonce() -> Option<String> { None }

#[cfg(windows)]
fn physical_private_interfaces() -> Vec<Interface> {
    use windows_sys::Win32::NetworkManagement::{IpHelper::*, Ndis::{IfOperStatusUp, MediaConnectStateConnected}};
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    // IP Helper supplies the struct layouts. Use aligned, bounded storage;
    // no adapter names, MAC addresses, credentials or user identifiers are read.
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER | GAA_FLAG_SKIP_FRIENDLY_NAME;
    let mut required = 16_384u32;
    let mut buffer = vec![0u64; (required as usize).div_ceil(8)];
    let mut status = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, std::ptr::null(), buffer.as_mut_ptr().cast(), &mut required) };
    if status == 111 && required > 0 && required <= 1_048_576 {
        buffer.resize((required as usize).div_ceil(8), 0);
        status = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, std::ptr::null(), buffer.as_mut_ptr().cast(), &mut required) };
    }
    if status != 0 { return Vec::new(); }
    let mut found = BTreeSet::new();
    let mut adapter: *const IP_ADAPTER_ADDRESSES_LH = buffer.as_ptr().cast();
    for _ in 0..128 {
        let Some(value) = (unsafe { adapter.as_ref() }) else { break; };
        adapter = value.Next;
        if !matches!(value.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
            || value.OperStatus != IfOperStatusUp { continue; }
        let mut row = MIB_IF_ROW2::default();
        row.InterfaceLuid = value.Luid;
        if unsafe { GetIfEntry2(&mut row) } != 0 { continue; }
        // MIB_IF_ROW2 flags: bit0 HardwareInterface, bit1 FilterInterface,
        // bit4 NotMediaConnected, bit5 Paused, bit7 EndPointInterface.
        let bits = row.InterfaceAndOperStatusFlags._bitfield;
        if bits & 1 == 0 || bits & (2 | 16 | 32 | 128) != 0
            || row.OperStatus != IfOperStatusUp || row.MediaConnectState != MediaConnectStateConnected
            || !matches!(row.Type, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211) { continue; }
        let mut address = value.FirstUnicastAddress;
        for _ in 0..128 {
            let Some(entry) = (unsafe { address.as_ref() }) else { break; };
            address = entry.Next;
            let raw = entry.Address.lpSockaddr;
            if raw.is_null() || entry.Address.iSockaddrLength < std::mem::size_of::<SOCKADDR_IN>() as i32 { continue; }
            let sockaddr = unsafe { &*raw.cast::<SOCKADDR_IN>() };
            if sockaddr.sin_family != AF_INET { continue; }
            let ip = Ipv4Addr::from(unsafe { sockaddr.sin_addr.S_un.S_addr }.to_ne_bytes());
            if let Some(mut interface) = Interface::new(ip, entry.OnLinkPrefixLength) {
                interface.interface_index=row.InterfaceIndex;found.insert(interface);
            }
        }
        // Do not certify uniqueness from a truncated address enumeration.
        if !address.is_null(){return Vec::new();}
    }
    if !adapter.is_null(){return Vec::new();}
    // Inspect the entire bounded enumeration for overlap; only broadcasts are capped.
    found.into_iter().collect()
}

#[cfg(not(windows))]
fn physical_private_interfaces() -> Vec<Interface> { Vec::new() }

#[cfg(test)]
mod tests {
    use super::*;
    const NONCE: &str = "0123456789abcdef0123456789abcdef";
    fn interface() -> Interface { Interface::new("192.168.4.2".parse().unwrap(), 24).unwrap() }
    fn reply(name: &str, tail: &str) -> String { format!("VRFUSION_PHONE_V1 {NONCE} {name} {tail}") }
    fn parse(text: &str) -> Option<Phone> { parse_reply(text.as_bytes(), "192.168.4.5:9553".parse().unwrap(), interface(), NONCE) }

    #[test]
    fn exact_ascii_and_nonce_no_advertised_address() {
        let valid = reply("U2Ftc3VuZw", "1080 2400 120000 0 63");
        let phone = parse(&valid).unwrap();
        assert_eq!((phone.name.as_str(), phone.ip, phone.tracking, phone.caps),
                   ("Samsung", "192.168.4.5".parse().unwrap(), false, 63));
        for text in [valid.replace(NONCE, "0123456789abcdef0123456789abcdee"), valid.replace(NONCE, &NONCE.to_uppercase()),
            format!("{valid}\n"), format!(" {valid}"), format!("{valid} 192.168.4.9"), valid.replace(" 1080", "  1080"),
            valid.replace("VRFUSION_PHONE_V1", "VRFUSION_PHONE_V2"), reply("U2Ftc3VuZw=", "1080 2400 120000 0 63"),
            reply("U2Ftc3VuZx", "1080 2400 120000 0 63"), reply("x", "1080 2400 120000 0 63"),
            reply("AA", "1080 2400 120000 0 63"), reply("Zm9v", "0 2400 120000 0 63"),
            reply("Zm9v", "1080 16385 120000 0 63"), reply("Zm9v", "1080 2400 1000001 0 63"),
            reply("Zm9v", "1080 2400 120000 2 63"), reply("Zm9v", "1080 2400 120000 0 128"),
            reply("Zm9v", "01080 2400 120000 0 63"), reply("Zm9v", "1080 2400 -1 0 63"),
            reply("Zm9v", "1080 2400 120000 0 63 extra")] {
            assert!(parse(&text).is_none(), "{text}");
        }
        assert_eq!(parse(&reply("0KLQtdGB0YI", "1 16384 0 1 127")).unwrap().name, "Тест");
        assert!(parse_reply(&vec![b'A'; MAX_REPLY + 1], "192.168.4.5:9553".parse().unwrap(), interface(), NONCE).is_none());
    }
    #[test]
    fn only_direct_private_udp_sender_and_valid_broadcast() {
        assert_eq!(interface().broadcast, "192.168.4.255".parse::<Ipv4Addr>().unwrap());
        for (ip,prefix) in [("8.8.8.8",24),("127.0.0.1",24),("169.254.1.2",16),("172.16.0.1",8),("192.168.4.2",31),("192.168.4.0",24)] {
            assert!(Interface::new(ip.parse().unwrap(),prefix).is_none());
        }
        let text=reply("Zm9v","1080 2400 120000 1 3");
        for sender in ["192.168.5.5:9553","192.168.4.5:1234","192.168.4.255:9553","192.168.4.0:9553",
                       "192.168.4.2:9553","8.8.8.8:9553","[::1]:9553"] {
            assert!(parse_reply(text.as_bytes(),sender.parse().unwrap(),interface(),NONCE).is_none(),"{sender}");
        }
    }
    #[test]
    fn selected_caps_reject_wrong_nonce_source_or_partial_payload() {
        fn encode(bytes: &[u8]) -> String {
            let chars=b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut out=String::new(); let mut bits=0; let mut acc=0u32;
            for b in bytes { acc=(acc<<8)|u32::from(*b); bits+=8; while bits>=6 { bits-=6; out.push(chars[((acc>>bits)&63) as usize] as char); } }
            if bits>0 { out.push(chars[((acc<<(6-bits))&63) as usize] as char); } out
        }
        let ip="192.168.4.5".parse::<Ipv4Addr>().unwrap(); let src="192.168.4.5:9553".parse().unwrap();
        let status="STAT:HDR_TYPES=2,3;HEVC_MAIN10=1;HDR10PLUS_AU=1;DOVI_P81_AU=1;DV_HW_PROFILES=32:4,64:8";
        let message=|status:&str| format!("VRFUSION_CAPS_PHONE_V1 {NONCE} {}",encode(status.as_bytes()));
        let good=message(status);
        assert_eq!(parse_caps_reply(good.as_bytes(),src,ip,NONCE).as_deref(),Some(status));
        assert!(parse_caps_reply(good.as_bytes(),"192.168.4.6:9553".parse().unwrap(),ip,NONCE).is_none());
        assert!(parse_caps_reply(good.as_bytes(),"192.168.4.5:9552".parse().unwrap(),ip,NONCE).is_none());
        assert!(parse_caps_reply(good.as_bytes(),src,ip,"0123456789abcdef0123456789abcdee").is_none());
        for bad in ["STAT:HDR_TYPES=2;HEVC_MAIN10=1", "STAT:HDR10PLUS_AU=1;DOVI_P81_AU=1;HDR_TYPES=1;HDR_TYPES=2", "STAT:HDR10PLUS_AU=1;DOVI_P81_AU=1;DOVI_P81_ACTIVE=1", "STAT:HDR10PLUS_AU=1;DOVI_P81_AU=1;HDR_TYPES=1\n", "STAT:HDR10PLUS_AU=1;DOVI_P81_AU=1;IP=192.168.4.6"] {
            assert!(parse_caps_reply(message(bad).as_bytes(),src,ip,NONCE).is_none(),"{bad}");
        }
        assert!(parse_caps_reply(format!("{good}=").as_bytes(),src,ip,NONCE).is_none());
        assert!(parse_caps_reply(&vec![b'A';MAX_CAPS_REPLY+1],src,ip,NONCE).is_none());
        assert!(parse_caps_reply(message("STAT:HDR_TYPES=;HDR10PLUS_AU=1;DOVI_P81_AU=1").as_bytes(),src,ip,NONCE).is_some());
    }
    #[test]
    fn ambiguous_physical_routes_and_expired_rows_fail_closed(){
        let a=interface();let selected="192.168.4.5".parse().unwrap();
        let other=Interface::new("192.168.4.3".parse().unwrap(),24).unwrap();
        let broad=Interface::new("192.168.10.2".parse().unwrap(),16).unwrap();
        let unrelated=Interface::new("10.0.0.2".parse().unwrap(),24).unwrap();
        let same_local_other_adapter=Interface{interface_index:2,..a};
        assert_eq!(unique_interface(&[a,unrelated],selected),Some(a));
        assert_eq!(unique_interface(&[a,other],selected),None);
        assert_eq!(unique_interface(&[a,broad],selected),None);
        assert_eq!(unique_interface(&[a,same_local_other_adapter],selected),None);
        assert_eq!(unique_interface(&[unrelated],selected),None);
        let local_conflict=Interface::new(selected,16).unwrap();
        assert_eq!(unique_interface(&[a,local_conflict],selected),None);
        let narrow=Interface::new("192.168.4.6".parse().unwrap(),30).unwrap();
        assert_eq!(unique_interface(&[a,narrow],"192.168.4.7".parse().unwrap()),None);
        let mut phone=parse(&reply("Zm9v","1080 2400 120000 0 3")).unwrap();
        let known=vec![phone.clone()];let now=Instant::now();let expiry=now+RESULT_LEASE;
        assert!(result_selectable(&phone,&known,Some(expiry),now));
        assert!(!result_selectable(&phone,&known,Some(expiry),expiry));
        assert!(!result_selectable(&phone,&known,None,now));
        phone.route_ambiguous=true;
        assert!(!result_selectable(&phone,&known,Some(expiry),now));
        let mut found=BTreeMap::new();insert_phone(&mut found,known[0].clone());insert_phone(&mut found,phone.clone());
        assert!(found[&phone.ip].route_ambiguous);
        insert_phone(&mut found,known[0].clone());
        assert!(found[&phone.ip].route_ambiguous);
        assert!(!result_selectable(&known[0],&found.into_values().collect::<Vec<_>>(),Some(expiry),now));
    }
    #[test]
    fn zero_one_multiple_and_duplicate_sources() {
        let mut found=BTreeMap::new();
        assert_eq!(found.len(),0);
        let phone=parse(&reply("Zm9v","1080 2400 120000 0 3")).unwrap();
        insert_phone(&mut found,phone.clone());
        assert_eq!(found.len(),1);
        let mut duplicate=phone.clone(); duplicate.name="other".into();
        insert_phone(&mut found,duplicate);
        assert_eq!(found.get(&phone.ip),Some(&phone));
        let mut other=phone.clone(); other.ip="192.168.4.6".parse().unwrap();
        insert_phone(&mut found,other);
        assert_eq!(found.len(),2);
    }
}
