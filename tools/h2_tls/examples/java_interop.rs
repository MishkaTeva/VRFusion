//! Host-only test fixture. It exchanges public test identities with a Java
//! peer over stdin/stdout, and connects exclusively to an ephemeral loopback
//! port. No actual phone, ADB, persistent key or native consumer is used.
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::Duration,
};
use vrfusion_h2_tls::{Client, Identity};
const SCOPE: &str = "0123456789abcdef0123456789abcdef 1 2 fffffffffffffffd 4 1 1440 720 90000";
const KEY: &[u8] = &[
    0, 0, 0, 1, 0x67, 0x42, 0x55, 0, 0, 1, 0x68, 0x42, 0x55, 0, 0, 1, 0x65, 0x80, 0x55,
];
const P: &[u8] = &[0, 0, 1, 0x21, 0x80, 0x55];
fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(s: &str) -> io::Result<Vec<u8>> {
    if s.is_empty()
        || s.len() > 16384
        || !s.len().is_multiple_of(2)
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(io::Error::other("invalid public fixture hex"));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| io::Error::other("invalid hex")))
        .collect()
}
fn control(io: &mut impl Read, expected: &str) -> io::Result<()> {
    let mut b = Vec::new();
    for _ in 0..256 {
        let mut ch = [0];
        io.read_exact(&mut ch)?;
        b.push(ch[0]);
        if ch[0] == 10 {
            break;
        }
    }
    if b != expected.as_bytes() {
        return Err(io::Error::other("unexpected H2 control"));
    }
    Ok(())
}
fn au(io: &mut impl Write, n: u64, payload: &[u8]) -> io::Result<()> {
    io.write_all(b"H2A1")?;
    io.write_all(&(payload.len() as u32).to_be_bytes())?;
    io.write_all(&n.to_be_bytes())?;
    io.write_all(payload)?;
    io.flush()
}
fn main() -> io::Result<()> {
    let id = Identity::new()?;
    println!("PCPIN {}", hex(&id.pin()));
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().take(17000).read_to_string(&mut input)?;
    let fields: Vec<_> = input.trim_end_matches('\n').split(' ').collect();
    if fields.len() != 4 || fields[0] != "READY" {
        return Err(io::Error::other("invalid fixture offer"));
    }
    let port = fields[1]
        .parse::<u16>()
        .map_err(|_| io::Error::other("invalid port"))?;
    if port == 0 {
        return Err(io::Error::other("invalid port"));
    }
    let der = unhex(fields[2])?;
    let pin: [u8; 32] = unhex(fields[3])?
        .try_into()
        .map_err(|_| io::Error::other("invalid pin"))?;
    let tcp = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(2),
    )?;
    tcp.set_read_timeout(Some(Duration::from_secs(3)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut tls = Client::open(id, &der, pin, tcp, || true)?;
    tls.write_all(format!("H2V1 OFFER {SCOPE}\n").as_bytes())?;
    tls.flush()?;
    control(&mut tls, &format!("H2V1 CONFIGURED {SCOPE} 7\n"))?;
    au(&mut tls, 1, KEY)?;
    control(
        &mut tls,
        &format!("H2V1 VISIBLE {SCOPE} 7 1 1440 720 0 0 0 0 0\n"),
    )?;
    au(&mut tls, 2, P)?;
    control(&mut tls, &format!("H2V1 REVOKE {SCOPE} 7\n"))?;
    tls.retire();
    println!("H2_RUST_JAVA_TLS_PASS");
    Ok(())
}
