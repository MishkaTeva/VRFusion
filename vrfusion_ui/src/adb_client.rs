//! Bounded read-only ADB host smartsocket queries. No shell, forwarding, connect,
//! pairing, daemon startup or arbitrary service strings are exposed by this module.
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream},
    sync::{Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};
const DEADLINE:Duration=Duration::from_millis(350);
const MAX_STATE:usize=64;
const MAX_FAILURE:usize=4096;
const MAX_DEVICE_LIST:usize=65535;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Rejection { Unauthorized, Offline, Busy, Other }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Error { Unavailable, Timeout, Busy, Protocol, Canceled, Rejected(Rejection) }

#[derive(Default)]
pub(crate) struct Cancel {
    canceled:AtomicBool,
    socket:Mutex<Option<TcpStream>>,
}
impl Cancel {
    pub(crate) fn canceled(&self)->bool { self.canceled.load(Ordering::Acquire) }
    pub(crate) fn cancel(&self) {
        self.canceled.store(true,Ordering::Release);
        self.close_socket();
    }
    pub(crate) fn close_socket(&self) {
        if let Some(stream)=crate::lock_unpoisoned(&self.socket).take(){let _=stream.shutdown(Shutdown::Both);}
    }
    pub(crate) fn attach(&self,stream:&TcpStream)->Result<(),Error>{
        let clone=stream.try_clone().map_err(|_|Error::Protocol)?;
        let mut slot=crate::lock_unpoisoned(&self.socket);
        if self.canceled(){let _=clone.shutdown(Shutdown::Both);return Err(Error::Canceled);}
        *slot=Some(clone);Ok(())
    }
    fn detach(&self) {
        crate::lock_unpoisoned(&self.socket).take();
    }
}
fn local_endpoint()->Result<SocketAddr,Error> {
    // If the CLI is configured to contact a different daemon, do not inspect
    // values or silently mix devices from the ordinary localhost server.
    if ["ADB_SERVER_SOCKET","ANDROID_ADB_SERVER_ADDRESS","ANDROID_ADB_SERVER_PORT","ADB_SERVER_PORT"]
        .iter().any(|name|std::env::var_os(name).is_some()) {return Err(Error::Unavailable);}
    Ok(SocketAddr::new(Ipv4Addr::LOCALHOST.into(),5037))
}
fn remaining(deadline:Instant,cancel:&Cancel)->Result<Duration,Error> {
    if cancel.canceled(){return Err(Error::Canceled);}
    deadline.checked_duration_since(Instant::now()).filter(|v|!v.is_zero()).ok_or(Error::Timeout)
}
fn finish_query<T>(result:Result<T,Error>,deadline:Instant,cancel:&Cancel,now:Instant)->Result<T,Error>{
    if cancel.canceled(){Err(Error::Canceled)}
    else if now>=deadline{Err(Error::Timeout)}
    else{result}
}
fn io_error(cancel:&Cancel,error:std::io::Error,otherwise:Error)->Error {
    if cancel.canceled(){Error::Canceled}
    else if matches!(error.kind(),std::io::ErrorKind::TimedOut|std::io::ErrorKind::WouldBlock){Error::Timeout}
    else {otherwise}
}
fn read_exact(stream:&mut TcpStream,mut dest:&mut [u8],deadline:Instant,cancel:&Cancel)->Result<(),Error> {
    while !dest.is_empty() {
        // An accepted connection that cannot finish its claimed frame is a
        // protocol/incomplete-response failure, not a reason to run another client.
        stream.set_read_timeout(Some(remaining(deadline,cancel)?)).map_err(|e|io_error(cancel,e,Error::Protocol))?;
        let n=stream.read(dest).map_err(|e|io_error(cancel,e,Error::Protocol))?;
        if n==0 {return Err(if cancel.canceled(){Error::Canceled}else{Error::Protocol});}
        dest=&mut dest[n..];
    }
    Ok(())
}
fn write_all(stream:&mut TcpStream,mut data:&[u8],deadline:Instant,cancel:&Cancel)->Result<(),Error>{
    while !data.is_empty(){
        stream.set_write_timeout(Some(remaining(deadline,cancel)?)).map_err(|e|io_error(cancel,e,Error::Protocol))?;
        let n=stream.write(data).map_err(|e|io_error(cancel,e,Error::Protocol))?;
        if n==0{return Err(if cancel.canceled(){Error::Canceled}else{Error::Protocol});}
        data=&data[n..];
    }
    Ok(())
}
fn payload(stream:&mut TcpStream,max:usize,deadline:Instant,cancel:&Cancel)->Result<String,Error>{
    let mut size=[0u8;4];read_exact(stream,&mut size,deadline,cancel)?;
    if !size.iter().all(u8::is_ascii_hexdigit){return Err(Error::Protocol);}
    let length=usize::from_str_radix(std::str::from_utf8(&size).map_err(|_|Error::Protocol)?,16)
        .map_err(|_|Error::Protocol)?;
    if length>max{return Err(Error::Protocol);}
    let mut bytes=vec![0;length];read_exact(stream,&mut bytes,deadline,cancel)?;
    String::from_utf8(bytes).map_err(|_|Error::Protocol)
}
pub(crate) fn classify_failure(text:&str)->Rejection {
    // Classify the status phrase, not words within an echoed device identity.
    let lowered=text.to_ascii_lowercase();
    for line in lowered.lines() {
        let mut line=line.trim();
        for prefix in ["adb:","error:"] {
            if let Some(rest)=line.strip_prefix(prefix){line=rest.trim_start();}
        }
        let line=line.trim_end_matches('.');
        match line {
            "unauthorized"|"device unauthorized"|"device is unauthorized"=>return Rejection::Unauthorized,
            "offline"|"device offline"|"device is offline"=>return Rejection::Offline,
            "busy"|"device busy"|"device is busy"|"server busy"|"server is busy"|"transport busy"|"transport is busy"=>return Rejection::Busy,
            _ if line.starts_with("failed to authenticate to ")=>return Rejection::Unauthorized,
            _=>{},
        }
    }
    Rejection::Other
}
// No general command entry point outside this module; Service constructs a fixed
// host service string from strictly validated USB identity only.
enum Service<'a>{Devices,DevicesLong,GetState(&'a str)}
fn query(address:SocketAddr,service:Service<'_>,cancel:&Cancel)->Result<String,Error>{
    if !address.ip().is_loopback()||!address.is_ipv4(){return Err(Error::Protocol);}
    let (request,max)=match service{
        Service::Devices=>("host:devices".to_owned(),MAX_DEVICE_LIST),
        Service::DevicesLong=>("host:devices-l".to_owned(),MAX_DEVICE_LIST),
        Service::GetState(serial) if crate::valid_usb_serial(serial)=>(format!("host-serial:{serial}:get-state"),MAX_STATE),
        Service::GetState(_)=>return Err(Error::Protocol),
    };
    let deadline=Instant::now()+DEADLINE;
    let mut stream=TcpStream::connect_timeout(&address,remaining(deadline,cancel)?).map_err(|e|io_error(cancel,e,Error::Unavailable))?;
    cancel.attach(&stream)?;
    let result=(||{
        let prefix=format!("{:04X}",request.len());
        write_all(&mut stream,prefix.as_bytes(),deadline,cancel)?;
        write_all(&mut stream,request.as_bytes(),deadline,cancel)?;
        let mut status=[0u8;4];read_exact(&mut stream,&mut status,deadline,cancel)?;
        match &status {
            b"OKAY"=>payload(&mut stream,max,deadline,cancel),
            b"FAIL"=>match classify_failure(&payload(&mut stream,MAX_FAILURE,deadline,cancel)?) {
                Rejection::Busy=>Err(Error::Busy),
                kind=>Err(Error::Rejected(kind)),
            },
            _=>Err(Error::Protocol),
        }
    })();
    let _=stream.shutdown(Shutdown::Both);
    cancel.detach();
    // The final read may return after its timeout was rounded or the worker
    // was descheduled. A completed late result is not fresh ADB evidence.
    finish_query(result,deadline,cancel,Instant::now())
}
fn get_state_at(address:SocketAddr,serial:&str,cancel:&Cancel)->Result<String,Error>{
    let state=query(address,Service::GetState(serial),cancel)?;
    if state.is_empty()||!state.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_'){return Err(Error::Protocol);}
    Ok(state)
}
pub(crate) fn get_state(serial:&str,cancel:&Cancel)->Result<String,Error>{
    if cancel.canceled(){return Err(Error::Canceled);}
    if !crate::valid_usb_serial(serial){return Err(Error::Protocol);}
    get_state_at(local_endpoint()?,serial,cancel)
}
#[derive(Debug,PartialEq,Eq)]
pub(crate) struct Device {pub(crate) serial:String,pub(crate) state:String}
fn devices_at(address:SocketAddr,cancel:&Cancel)->Result<Vec<Device>,Error>{
    let reply=query(address,Service::Devices,cancel)?;
    let mut list=Vec::new();
    for row in reply.lines(){
        let (serial,state)=row.split_once('\t').ok_or(Error::Protocol)?;
        // The inventory is display metadata only: wireless serials may include
        // colon/dot, but none are accepted by the USB get-state method above.
        if serial.is_empty()||serial.len()>128||!serial.bytes().all(|b|b.is_ascii_graphic())||
            state.is_empty()||state.len()>256||!state.bytes().all(|b|(0x20..=0x7e).contains(&b))||
            list.len()>=1024||list.iter().any(|d:&Device|d.serial==serial){return Err(Error::Protocol);}
        list.push(Device{serial:serial.to_owned(),state:state.to_owned()});
    }
    Ok(list)
}
// Future inventory integration can use this fixed host command. Currently only
// get_state is wired into the existing exact USB polling paths.
#[allow(dead_code)]
pub(crate) fn devices(cancel:&Cancel)->Result<Vec<Device>,Error>{devices_at(local_endpoint()?,cancel)}

// Discovery is not authentication. The native selected route must independently
// prove the held daemon identity and repeat this exact inventory before use.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SelectedUsb {
    pub(crate) serial: String,
    pub(crate) usb: String,
    pub(crate) transport: u64,
}
fn parse_selected_usb(reply: &str, serial: &str) -> Result<SelectedUsb, Error> {
    let bad = Error::Protocol;
    if !crate::valid_usb_serial(serial) || !serial.as_bytes()[0].is_ascii_alphanumeric() {
        return Err(bad);
    }
    let row = reply.strip_suffix('\n').ok_or(bad)?;
    if !row.bytes().all(|b| b.is_ascii_graphic() || b == b' ') { return Err(bad); }
    let rest = row.strip_prefix(serial).and_then(|s| s.strip_prefix(' ')).ok_or(bad)?;
    let mut fields = rest.trim_start().split(' ');
    if fields.next() != Some("device") { return Err(bad); }
    let usb = fields.next().ok_or(bad)?;
    if usb.len() > 128 || !usb.strip_prefix("usb:").is_some_and(|path|
        path.split(['-', '.']).all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))) {
        return Err(bad);
    }
    let id = fields.next_back().and_then(|s| s.strip_prefix("transport_id:")).ok_or(bad)?;
    let transport: u64 = id.parse().map_err(|_| bad)?;
    if transport == 0 || transport > i64::MAX as u64 || id != transport.to_string() { return Err(bad); }
    let mut fields = fields.peekable();
    for key in ["product:", "model:", "device:"] {
        if fields.peek().is_some_and(|field| field.starts_with(key) && field.len() > key.len()) {
            fields.next();
        }
    }
    if fields.next().is_some() { return Err(bad); }
    Ok(SelectedUsb { serial: serial.to_owned(), usb: usb.to_owned(), transport })
}
pub(crate) fn selected_usb(serial: &str, cancel: &Cancel) -> Result<SelectedUsb, Error> {
    if !crate::valid_usb_serial(serial) { return Err(Error::Protocol); }
    parse_selected_usb(&query(local_endpoint()?, Service::DevicesLong, cancel)?, serial)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener,thread,sync::{Arc,mpsc}};
    #[test]
    fn completed_result_does_not_cross_deadline_or_cancellation(){
        let at=Instant::now();let deadline=at+Duration::from_secs(1);let cancel=Cancel::default();
        assert_eq!(finish_query(Ok("device"),deadline,&cancel,deadline-Duration::from_nanos(1)),Ok("device"));
        assert_eq!(finish_query(Ok("device"),deadline,&cancel,deadline),Err(Error::Timeout));
        assert_eq!(finish_query(Err::<String,_>(Error::Protocol),deadline,&cancel,at),Err(Error::Protocol));
        cancel.cancel();assert_eq!(finish_query(Ok("device"),deadline,&cancel,at),Err(Error::Canceled));
    }
    #[test]
    fn selected_usb_requires_exact_single_authorized_route() {
        let row = "USB_1   device usb:1-4.2 product:test model:X device:Y transport_id:17\n";
        let selected = parse_selected_usb(row, "USB_1").unwrap();
        assert_eq!(selected.transport, 17);
        assert_eq!(selected.usb, "usb:1-4.2");
        for bad in [row.replace("USB_1", "USB_2"), row.replace("device usb", "offline usb"),
            row.replace("usb:1-4.2", "usb:1..2"), row.replace("17", "017"),
            row.replace("17", "0"), row.replace("17", "9223372036854775808"),
            row.replace("model:X", "model:X model:Y"), row.replace("17", "17 "),
            format!("{row}{row}"), row.trim_end().to_owned()] {
            assert!(parse_selected_usb(&bad, "USB_1").is_err());
        }
    }
    fn request(stream:&mut TcpStream,expected:&str){
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut prefix=[0;4];stream.read_exact(&mut prefix).unwrap();
        let len=usize::from_str_radix(std::str::from_utf8(&prefix).unwrap(),16).unwrap();
        assert_eq!(len,expected.len());let mut body=vec![0;len];stream.read_exact(&mut body).unwrap();
        assert_eq!(body,expected.as_bytes());
    }
    fn reply(listener:TcpListener,service:&'static str,bytes:Vec<u8>)->thread::JoinHandle<()>{
        thread::spawn(move||{
            let (mut stream,_)=listener.accept().unwrap();request(&mut stream,service);
            for chunk in bytes.chunks(2){if stream.write_all(chunk).is_err(){break;}}
        })
    }
    #[test]
    fn strict_framing_reads_fragmented_usb_state_and_inventory(){
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let address=listener.local_addr().unwrap();
        let t=reply(listener,"host-serial:USB_1:get-state",b"OKAY0006device".to_vec());
        assert_eq!(get_state_at(address,"USB_1",&Cancel::default()),Ok("device".into()));t.join().unwrap();
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let address=listener.local_addr().unwrap();
        let body=b"USB_1\tdevice\n127.0.0.1:5555\toffline\n";
        let bytes=format!("OKAY{:04x}",body.len()).into_bytes().into_iter().chain(body.iter().copied()).collect();
        let t=reply(listener,"host:devices",bytes);
        let list=devices_at(address,&Cancel::default()).unwrap();assert_eq!(list.len(),2);
        assert_eq!(list[0],Device{serial:"USB_1".into(),state:"device".into()});
        assert_eq!(list[1].state,"offline");t.join().unwrap();
    }
    #[test]
    fn malformed_rejected_and_truncated_results_are_not_transport_fallback(){
        for (bytes,expected) in [
            (b"BAD!0006device".as_slice(),Error::Protocol),
            (b"OKAYzzzz".as_slice(),Error::Protocol),
            (b"OKAY0041".as_slice(),Error::Protocol),
            (b"OKAY0006dev".as_slice(),Error::Protocol),
            (b"FAIL000cunauthorized".as_slice(),Error::Rejected(Rejection::Unauthorized)),
            (b"FAIL0007offline".as_slice(),Error::Rejected(Rejection::Offline)),
            (b"FAIL000bdevice busy".as_slice(),Error::Busy),
        ] {
            let listener=TcpListener::bind("127.0.0.1:0").unwrap();let address=listener.local_addr().unwrap();
            let t=reply(listener,"host-serial:USB:get-state",bytes.to_vec());
            assert_eq!(get_state_at(address,"USB",&Cancel::default()),Err(expected));t.join().unwrap();
        }
    }
    #[test]
    fn status_phrases_do_not_match_echoed_serial_and_timeout_is_distinct(){
        for text in ["device 'offline-phone' not found","device 'unauthorized-phone' not found"] {
            assert_eq!(classify_failure(text),Rejection::Other);
        }
        assert_eq!(classify_failure("adb: error: device unauthorized.\nAdditional detail"),Rejection::Unauthorized);
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let address=listener.local_addr().unwrap();
        let t=thread::spawn(move||{let (mut s,_)=listener.accept().unwrap();request(&mut s,"host-serial:USB:get-state");
            s.write_all(b"OKAY0006dev").unwrap();let mut b=[0];assert_eq!(s.read(&mut b).unwrap(),0);});
        assert_eq!(get_state_at(address,"USB",&Cancel::default()),Err(Error::Timeout));t.join().unwrap();
    }
    #[test]
    fn invalid_serial_and_canceled_request_never_connect(){
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let address=listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        for serial in ["","-USB","x:y","USB\nfoo","USB shell"]{
            assert_eq!(get_state_at(address,serial,&Cancel::default()),Err(Error::Protocol));
        }
        let cancel=Cancel::default();cancel.cancel();
        assert_eq!(get_state_at(address,"USB",&cancel),Err(Error::Canceled));
        assert_eq!(listener.accept().unwrap_err().kind(),std::io::ErrorKind::WouldBlock);
    }
    #[test]
    fn cancellation_shuts_blocked_read(){
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let address=listener.local_addr().unwrap();
        let (ready_tx,ready_rx)=mpsc::channel();
        let t=thread::spawn(move||{let (mut s,_)=listener.accept().unwrap();request(&mut s,"host-serial:USB:get-state");
            ready_tx.send(()).unwrap();let mut b=[0];assert_eq!(s.read(&mut b).unwrap(),0);});
        let cancel=Arc::new(Cancel::default());let worker_cancel=Arc::clone(&cancel);
        let worker=thread::spawn(move||get_state_at(address,"USB",&worker_cancel));
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();cancel.cancel();
        assert_eq!(worker.join().unwrap(),Err(Error::Canceled));t.join().unwrap();
    }
}
