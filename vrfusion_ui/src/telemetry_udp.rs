//! One bounded, read-only local telemetry query per socket.
//! No unsolicited packets or previous query's queued replies are evidence.
use std::net::{SocketAddr,UdpSocket};
use std::time::{Duration,Instant};

pub(super) struct Observation {pub body:String,pub requested:Instant}

fn decode_reply<'a>(bytes:&'a [u8],capacity:usize,prefix:&str)->Option<&'a str>{
    if bytes.is_empty() || bytes.len()>=capacity || !bytes.iter().all(|b|matches!(*b,b' '..=b'~')){return None;}
    let body=std::str::from_utf8(bytes).ok()?.strip_prefix(prefix)?;
    if prefix.ends_with(':') {return (!body.is_empty()).then_some(body);}
    (body.is_empty()||body.starts_with(';')).then_some(body)
}

pub(super) fn query<const N:usize>(peer:SocketAddr,timeout:Duration,command:&[u8],prefix:&str)->Option<Observation>{
    if !peer.ip().is_loopback()||!(2..=4096).contains(&N)||timeout.is_zero()||timeout>Duration::from_secs(1){return None;}
    let sock=UdpSocket::bind("127.0.0.1:0").ok()?;
    sock.connect(peer).ok()?;
    let requested=Instant::now();let deadline=requested.checked_add(timeout)?;
    if sock.send(command).ok()?!=command.len(){return None;}
    let mut buffer=[0u8;N];
    let now=Instant::now();let left=deadline.checked_duration_since(now)?;
    if now<requested || left.is_zero(){return None;}
    sock.set_read_timeout(Some(left)).ok()?;
    let n=sock.recv(&mut buffer).ok()?;
    let received=Instant::now();
    if received<now||received>=deadline{return None;}
    let body=decode_reply(&buffer[..n],N,prefix)?.to_owned();
    Some(Observation{body,requested})
}

pub(super) fn pad_state(body:&str)->Option<(i32,u32)>{
    let(mut slot,mut mask)=(None,None);
    for field in body.split(';'){
        let(k,v)=field.split_once('=')?;
        match k{
            "SLOT"=>{let n=v.parse::<i32>().ok()?;if slot.replace(n).is_some()||!(-1..=3).contains(&n)||v!=n.to_string(){return None;}},
            "MASK"=>{let n=v.parse::<u32>().ok()?;if mask.replace(n).is_some()||v!=n.to_string(){return None;}},
            _=>{},
        }
    }
    let (slot,mask)=(slot?,mask?);
    (slot>=0||mask==0).then_some((slot,mask))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn bounded_reply_without_partial_or_lossy_data(){
        assert_eq!(decode_reply(b"STAT:YAW=0",32,"STAT:"),Some("YAW=0"));
        assert_eq!(decode_reply(b"STAT:",32,"STAT:"),None);
        assert_eq!(decode_reply(b"STAT:YAW=0",10,"STAT:"),None);
        assert_eq!(decode_reply(b"STAT:YAW=\xff",32,"STAT:"),None);
        assert_eq!(decode_reply(b"STAT:YAW=0\n",32,"STAT:"),None);
        assert_eq!(decode_reply(b"OVERLAY_OK",32,"OVERLAY_OK"),Some(""));
        assert_eq!(decode_reply(b"OVERLAY_OK;LIVE=1",32,"OVERLAY_OK"),Some(";LIVE=1"));
        assert_eq!(decode_reply(b"OVERLAY_OK_FAKE",32,"OVERLAY_OK"),None);
        assert_eq!(pad_state("SLOT=2;MASK=42;REQ=-1"),Some((2,42)));
        assert_eq!(pad_state("SLOT=-1;MASK=0"),Some((-1,0)));
        for invalid in ["SLOT=4;MASK=0","SLOT=-1;MASK=1","SLOT=1;MASK=1;MASK=0","SLOT=0;MASK=01","SLOT=0","SLOT=1;SLOT=2;MASK=0"]{assert_eq!(pad_state(invalid),None);}
    }
    #[test]fn actual_loopback_fresh_socket_and_wrong_source(){
        let server=UdpSocket::bind("127.0.0.1:0").unwrap();
        let endpoint=server.local_addr().unwrap();
        server.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let worker=std::thread::spawn(move||{
            let mut request=[0u8;32];
            let(n,first)=server.recv_from(&mut request).unwrap();assert_eq!(&request[..n],b"GET_STAT");
            let spoof=UdpSocket::bind("127.0.0.1:0").unwrap();spoof.send_to(b"STAT:WRONG=1",first).unwrap();
            server.send_to(b"STAT:YAW=0",first).unwrap();
            let(n,second)=server.recv_from(&mut request).unwrap();assert_eq!(&request[..n],b"GET_PAD");
            // Old reply directed to first socket cannot be accepted by second.
            if first!=second{server.send_to(b"PAD:SLOT=3;MASK=1",first).ok();}
            server.send_to(b"PAD:SLOT=1;MASK=0",second).unwrap();
        });
        let t=Instant::now();let one=query::<128>(endpoint,Duration::from_millis(500),b"GET_STAT","STAT:").unwrap();
        assert_eq!(one.body,"YAW=0");assert!(one.requested>=t);
        let two=query::<128>(endpoint,Duration::from_millis(500),b"GET_PAD","PAD:").unwrap();
        assert_eq!(pad_state(&two.body),Some((1,0)));worker.join().unwrap();
        assert!(query::<128>("192.0.2.1:9".parse().unwrap(),Duration::from_millis(10),b"PING","OVERLAY_OK").is_none());
    }
}
