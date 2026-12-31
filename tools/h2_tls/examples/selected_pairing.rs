//! CPU-only selected USB pairing example. There is deliberately no command
//! runner, device discovery, socket, trust-store update or saved identity.
use rustls::{pki_types::CertificateDer, server::ParsedCertificate};
use std::io::{self, Read};
use vrfusion_h2_tls::{public_pin, Identity};

const MAX_DER: usize = 4096;
const MAX_REPLY: usize = 2 * MAX_DER + 128;

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").unwrap();
    }
    out
}

fn phone_leaf(stdout: &[u8]) -> Option<(Vec<u8>, [u8; 32])> {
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct SelectedUsb<'a> {
    serial: &'a str,
    generation: u64,
}

struct Prepared<'a> {
    transport: SelectedUsb<'a>,
    pc: Identity,
    phone_der: Vec<u8>,
    phone_pin: [u8; 32],
}

struct Reply {
    success: bool,
    stderr_empty: bool,
    stdout: Vec<u8>,
}

// The owner supplies a unique, already authorized USB selection. Its generation
// must change on disconnect/reselection, even when the serial is unchanged.
// The callback checks that lease (including deadline) before and after the
// one bounded call. Matching a hash supplied in stdout alone proves no origin.
fn prepare<'a>(
    pc: Identity,
    selected: &[SelectedUsb<'a>],
    current: impl Fn(SelectedUsb<'a>) -> bool,
    call: impl FnOnce(&[&str]) -> Option<Reply>,
) -> Option<Prepared<'a>> {
    let &[transport] = selected else { return None };
    let serial = transport.serial;
    if transport.generation == 0
        || !current(transport)
        || !(1..=128).contains(&serial.len())
        || !serial.as_bytes()[0].is_ascii_alphanumeric()
        || !serial
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    let pc_pin = pc.pin();
    let reply = call(&[
        "-s",
        serial,
        "shell",
        "content",
        "call",
        "--uri",
        "content://com.vrfusion.tracker.h2pairing",
        "--method",
        "prepare_h2_v1",
        "--arg",
        &hex(&pc_pin),
    ])?;
    if !reply.success || !reply.stderr_empty {
        return None;
    }
    let (phone_der, phone_pin) = phone_leaf(&reply.stdout)?;
    if phone_pin == pc_pin || !current(transport) {
        return None;
    }
    Some(Prepared {
        transport,
        pc,
        phone_der,
        phone_pin,
    })
}

// Scripted fake ADB only. All selection names are fixed test literals.
// Only the public PC certificate and synthetic argv cross the fixture pipe.
fn main() -> io::Result<()> {
    use std::cell::Cell;
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "phone" {
        let leaf = rcgen::generate_simple_self_signed(vec!["h2.selected".into()])
            .map_err(|_| io::Error::other("fixture certificate"))?;
        println!("{}", hex(leaf.cert.der()));
        return Ok(());
    }
    let serial = match mode.as_str() {
        "empty" => "",
        "unsafe" => "Demo\n-s Other",
        "option" => "-d",
        "network" => "localhost:5555",
        "second" => "Demo_B-2",
        "ok" | "missing" | "multiple" | "denied" | "replaced" | "failed" | "stderr" | "reflect" => {
            "Demo_A-1"
        }
        _ => return Err(io::Error::other("unknown fixture mode")),
    };
    let target = SelectedUsb {
        serial,
        generation: 1,
    };
    let other = SelectedUsb {
        serial: "Other",
        generation: 2,
    };
    let selections = [target, other];
    let count = match mode.as_str() {
        "missing" => 0,
        "multiple" => 2,
        _ => 1,
    };
    let owner = Cell::new(target);
    let pc = Identity::new()?;
    let public = hex(pc.public_der());
    println!("PUBLIC {public}");
    let result = prepare(
        pc,
        &selections[..count],
        |s| mode != "denied" && s == owner.get(),
        |argv| {
            println!("CALL\t{}", argv.join("\t"));
            if mode == "replaced" {
                owner.set(SelectedUsb {
                    generation: 2,
                    ..target
                });
            }
            let mut bytes = Vec::new();
            if mode == "reflect" {
                bytes = format!(
                    "Result: Bundle[{{cert_der_hex={public}, cert_sha256={}}}]",
                    argv.last()?
                )
                .into_bytes();
            } else {
                io::stdin()
                    .take((MAX_REPLY + 1) as u64)
                    .read_to_end(&mut bytes)
                    .ok()?;
            }
            Some(Reply {
                success: mode != "failed",
                stderr_empty: mode != "stderr",
                stdout: bytes,
            })
        },
    );
    match result {
        Some(p)
            if p.transport == target
                && hex(p.pc.public_der()) == public
                && public_pin(&p.phone_der) == p.phone_pin =>
        {
            println!("PREPARED")
        }
        _ => println!("REJECTED"),
    }
    Ok(())
}
