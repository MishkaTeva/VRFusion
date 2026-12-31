//! In-process portable H2 PC TLS transport. The selected owner supplies the
//! full public phone certificate and its independently obtained exact pin,
//! owns the connected byte stream, and enforces I/O deadlines. No sockets are
//! opened here; no system certificate store, private-key file, or legacy route.
use rcgen::{
    CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose,
    PKCS_ECDSA_P256_SHA256,
};
use ring::digest::{digest, SHA256};
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        verify_server_cert_signed_by_trust_anchor, ResolvesClientCert, Resumption,
    },
    crypto::{
        ring as tls_ring, verify_tls12_signature, verify_tls13_signature, CryptoProvider,
        WebPkiSupportedAlgorithms,
    },
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::ParsedCertificate,
    sign::CertifiedKey,
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, Error as TlsError,
    HandshakeKind, ProtocolVersion, RootCertStore, SignatureScheme, StreamOwned,
};
use std::{
    fmt,
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use time::OffsetDateTime;
mod ffi;
pub mod selected_adb;
#[cfg(windows)]
mod selected_ffi;
pub mod video_scope;
pub mod windows_adb_owner;

const MAX_CERT: usize = 8192;
const OFFER_TTL: Duration = Duration::from_secs(60);
fn failure() -> io::Error {
    io::Error::other("H2 TLS attempt refused")
}
// The pinned ring provider is deliberately classical TLS for interoperability
// with the Android API24+ peer; it has no post-quantum claim. No automatic
// provider selection or additional large crypto backend is needed here.
#[allow(deprecated)]
fn provider() -> CryptoProvider {
    tls_ring::default_provider()
}
pub fn public_pin(der: &[u8]) -> [u8; 32] {
    let mut p = [0u8; 32];
    p.copy_from_slice(digest(&SHA256, der).as_ref());
    p
}

/// Fresh in-memory P-256 client identity. Public DER and its pin are the
/// only externally exportable fields; the private key is never serialized to
/// disk or returned to the caller. Consumed on every attempted handshake.
pub struct Identity {
    key: Arc<CertifiedKey>,
    born: Instant,
}
impl Identity {
    pub fn new() -> io::Result<Self> {
        Self::create(false)
    }
    fn create(server: bool) -> io::Result<Self> {
        let pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|_| failure())?;
        let mut params =
            CertificateParams::new(vec!["h2.selected".into()]).map_err(|_| failure())?;
        params.distinguished_name.push(
            DnType::CommonName,
            if server {
                "H2 ephemeral phone fixture"
            } else {
                "H2 ephemeral PC"
            },
        );
        let now = OffsetDateTime::now_utc();
        params.not_before = now - time::Duration::minutes(1);
        params.not_after = now + time::Duration::minutes(5);
        params.is_ca = IsCa::NoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![if server {
            ExtendedKeyUsagePurpose::ServerAuth
        } else {
            ExtendedKeyUsagePurpose::ClientAuth
        }];
        let cert = params.self_signed(&pair).map_err(|_| failure())?;
        // Use the borrowed PKCS#8 view to load the in-process ring signing
        // key. rcgen owns its buffer with the zeroize feature; no DER clone
        // of the private key is exposed or stored in our outer object.
        let borrowed = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pair.serialized_der()));
        let signer = tls_ring::sign::any_supported_type(&borrowed).map_err(|_| failure())?;
        let key = CertifiedKey::new(vec![cert.der().clone()], signer);
        key.keys_match().map_err(|_| failure())?;
        Ok(Self {
            key: Arc::new(key),
            born: Instant::now(),
        })
    }
    pub fn public_der(&self) -> &[u8] {
        self.key.cert[0].as_ref()
    }
    pub fn pin(&self) -> [u8; 32] {
        public_pin(self.public_der())
    }
}

struct PinnedVerifier {
    cert: CertificateDer<'static>,
    roots: RootCertStore,
    algs: WebPkiSupportedAlgorithms,
}
impl fmt::Debug for PinnedVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("H2 exact peer verifier")
    }
}
impl PinnedVerifier {
    fn new(der: &[u8], pin: [u8; 32], algs: WebPkiSupportedAlgorithms) -> io::Result<Self> {
        if der.is_empty() || der.len() > MAX_CERT || public_pin(der) != pin {
            return Err(failure());
        }
        let cert = CertificateDer::from(der.to_vec());
        let mut roots = RootCertStore::empty();
        roots.add(cert.clone()).map_err(|_| failure())?;
        Ok(Self { cert, roots, algs })
    }
}
impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        if end.as_ref() != self.cert.as_ref() || !intermediates.is_empty() {
            return Err(TlsError::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ));
        }
        // Authoritative identity is an exact independently pinned leaf, not
        // its DNS name. Still let WebPKI verify validity, server role and
        // signature against the ONLY selected trust anchor. No public roots.
        let parsed = ParsedCertificate::try_from(end)?;
        verify_server_cert_signed_by_trust_anchor(
            &parsed,
            &self.roots,
            intermediates,
            now,
            self.algs.all,
        )?;
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(message, cert, dss, &self.algs)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(message, cert, dss, &self.algs)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

struct ExactClient {
    key: Arc<CertifiedKey>,
    selected: Arc<AtomicBool>,
}
impl fmt::Debug for ExactClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("H2 ephemeral client identity")
    }
}
impl ResolvesClientCert for ExactClient {
    fn resolve(&self, _roots: &[&[u8]], schemes: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        self.key.key.choose_scheme(schemes)?;
        self.selected.store(true, Ordering::Release);
        Some(self.key.clone())
    }
    fn has_certs(&self) -> bool {
        true
    }
}

/// Transport is only valid for the one external owner. The supplied I/O
/// implementation must bound reads/writes and allow owner cancellation;
/// dropping it must retire the exact owned connection, never another socket.
pub struct Client<T: Read + Write, F> {
    stream: Option<StreamOwned<ClientConnection, T>>,
    current: F,
}
impl<T: Read + Write, F: Fn() -> bool> Client<T, F> {
    pub fn open(
        identity: Identity,
        peer_der: &[u8],
        peer_pin: [u8; 32],
        io: T,
        current: F,
    ) -> io::Result<Self> {
        if identity.born.elapsed() >= OFFER_TTL || !current() || identity.pin() == peer_pin {
            return Err(failure());
        }
        let provider = Arc::new(provider());
        let verifier = Arc::new(PinnedVerifier::new(
            peer_der,
            peer_pin,
            provider.signature_verification_algorithms,
        )?);
        let selected = Arc::new(AtomicBool::new(false));
        let resolver = Arc::new(ExactClient {
            key: identity.key,
            selected: selected.clone(),
        });
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
            .map_err(|_| failure())?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_client_cert_resolver(resolver);
        config.resumption = Resumption::disabled();
        config.enable_early_data = false;
        config.enable_sni = false;
        let conn = ClientConnection::new(
            Arc::new(config),
            ServerName::try_from("h2.selected").map_err(|_| failure())?,
        )
        .map_err(|_| failure())?;
        let mut stream = StreamOwned::new(conn, io);
        while stream.conn.is_handshaking() {
            if !current() {
                return Err(failure());
            }
            let (r, w) = stream
                .conn
                .complete_io(&mut stream.sock)
                .map_err(|_| failure())?;
            if r == 0 && w == 0 && stream.conn.is_handshaking() {
                return Err(failure());
            }
        }
        if !current()
            || !selected.load(Ordering::Acquire)
            || matches!(
                stream.conn.handshake_kind(),
                None | Some(HandshakeKind::Resumed)
            )
            || !matches!(
                stream.conn.protocol_version(),
                Some(ProtocolVersion::TLSv1_2 | ProtocolVersion::TLSv1_3)
            )
            || !stream
                .conn
                .peer_certificates()
                .is_some_and(|c| c.len() == 1 && c[0].as_ref() == peer_der)
        {
            return Err(failure());
        }
        Ok(Self {
            stream: Some(stream),
            current,
        })
    }
    pub fn retire(&mut self) {
        self.stream.take();
    }
    pub fn is_current(&mut self) -> bool {
        if self.stream.is_none() {
            return false;
        }
        if !(self.current)() {
            self.retire();
        }
        self.stream.is_some()
    }
    /// Only for an I/O adapter explicitly put into nonblocking poll mode.
    /// Retain the same TLS state for WouldBlock (including partial records);
    /// EOF, other errors, deadline or owner loss still retire the channel.
    #[cfg(any(windows, test))]
    pub(crate) fn poll_read(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        if buf.is_empty() {
            return Ok(Some(0));
        }
        if !self.is_current() {
            return Err(failure());
        }
        let result = self.stream.as_mut().ok_or_else(failure)?.read(buf);
        if !(self.current)() {
            self.retire();
            return Err(failure());
        }
        match result {
            Ok(0) => {
                self.retire();
                Ok(Some(0))
            }
            Ok(n) => Ok(Some(n)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(_) => {
                self.retire();
                Err(failure())
            }
        }
    }
    fn operation<R>(
        &mut self,
        f: impl FnOnce(&mut StreamOwned<ClientConnection, T>) -> io::Result<R>,
    ) -> io::Result<R> {
        if !self.is_current() {
            return Err(failure());
        }
        let result = f(self.stream.as_mut().ok_or_else(failure)?);
        if result.is_err() || !(self.current)() {
            self.retire();
            return Err(failure());
        }
        result
    }
}
impl<T: Read + Write, F: Fn() -> bool> Read for Client<T, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = self.operation(|s| s.read(buf))?;
        if n == 0 {
            self.retire();
        }
        Ok(n)
    }
}
impl<T: Read + Write, F: Fn() -> bool> Write for Client<T, F> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = self.operation(|s| s.write(buf))?;
        if n == 0 {
            self.retire();
            return Err(failure());
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.operation(|s| s.flush())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_and_pin_are_exact() {
        let a = Identity::new().unwrap();
        let b = Identity::new().unwrap();
        assert_ne!(a.pin(), b.pin());
        let alg = provider().signature_verification_algorithms;
        assert!(PinnedVerifier::new(a.public_der(), b.pin(), alg).is_err());
        assert!(PinnedVerifier::new(a.public_der(), a.pin(), alg).is_ok());
    }
    #[test]
    fn real_mutual_tls_no_store() {
        use rustls::{
            server::WebPkiClientVerifier, sign::SingleCertAndKey, ServerConfig, ServerConnection,
        };
        use std::{
            net::{Ipv4Addr, TcpListener, TcpStream},
            thread,
        };
        let id = Identity::new().unwrap();
        let server = Identity::create(true).unwrap();
        let der = server.public_der().to_vec();
        let pin = server.pin();
        let mut roots = RootCertStore::empty();
        roots.add(id.key.cert[0].clone()).unwrap();
        let provider = Arc::new(provider());
        let check = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
            .build()
            .unwrap();
        let config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_client_cert_verifier(check)
            .with_cert_resolver(Arc::new(SingleCertAndKey::from(server.key.clone())));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            tcp.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut s = StreamOwned::new(ServerConnection::new(Arc::new(config)).unwrap(), tcp);
            let mut b = [0];
            s.read_exact(&mut b).unwrap();
            assert_eq!(b, [123]);
            s.write_all(&[45]).unwrap();
            s.flush().unwrap();
        });
        let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        tcp.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
        let live = AtomicBool::new(true);
        let mut c = Client::open(id, &der, pin, tcp, || live.load(Ordering::Acquire)).unwrap();
        c.write_all(&[123]).unwrap();
        c.flush().unwrap();
        let mut b = [0];
        c.read_exact(&mut b).unwrap();
        assert_eq!(b, [45]);
        live.store(false, Ordering::Release);
        assert!(!c.is_current());
        live.store(true, Ordering::Release);
        assert!(!c.is_current());
        worker.join().unwrap();
    }
}
