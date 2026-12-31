# H2 selected-peer TLS transport (candidate, off by default)

This crate provides an in-process Rustls TLS 1.2/1.3 client with an ephemeral
P-256 client certificate, selected public phone certificate and an exact
out-of-band SHA-256 pin. It does not open a socket, discover an endpoint,
perform ADB provisioning, enable downscale or dispatch real video. The
caller owns the already-selected stream and must enforce its lease, overall
handshake/read/write deadlines, cancellation and ownership lifetime.

The only trust anchor is the exact expected phone leaf. WebPKI verifies
certificate path, validity and server usage, while Rustls/ring verify the
handshake signatures. Identity is the independently obtained entire leaf,
not an unverified DNS name or a peer-supplied pin. A fresh client identity
is consumed by one attempt, requires client-certificate selection, disables
resumption and early data, and retires on an observed owner loss or I/O error.
No key material is returned through the C ABI, saved, or installed in a
system certificate store. Private key memory is managed by the cryptography
libraries; this is not a claim that arbitrary process memory cannot be read.

## Native interface

`h2_tls_abi.h` declares the static-library ABI. The native caller is
responsible for callback/context validity, serializing operations and
retiring exactly the transferred socket. The `close` callback is invoked
once when the complete valid callback table is transferred, even on a failed
handshake. A non-null identity is consumed regardless of the result.

Example Windows test build from an x64 Developer Command Prompt (not a
production consumer build):

```bat
set "RUSTFLAGS=-C target-feature=+crt-static"
cargo build --release --locked --manifest-path tools/h2_tls/Cargo.toml --target-dir build/h2-tls-test --lib
cl /nologo /std:c++17 /EHsc /utf-8 /W4 /WX /O2 /MT /Fe:build/h2-tls-test/h2-native.exe tools\native_nvenc\test_h2_tls_native.cpp /link /WX build\h2-tls-test\release\vrfusion_h2_tls.lib bcrypt.lib advapi32.lib kernel32.lib ntdll.lib userenv.lib ws2_32.lib dbghelp.lib synchronization.lib iphlpapi.lib
```

Use the static CRT setting consistently for Rust and MSVC. The test speaks
H2V1/H2A1 through the real static library to the Java fixture on an isolated
loopback port, using synthetic identities and synthetic decoder submissions.
No production native consumer or APK session is activated by these tests.
The architecture avoids Schannel's observed failure with non-persistent
private keys; it does not install keys as a workaround.

`cargo test --release --locked --manifest-path tools/h2_tls/Cargo.toml`
also exercises real Rustls mutual TLS and the ABI's failure ownership path.
The portable `java_interop` example can be exercised using
`tests/test_h2_rust_java_tls.py` and the compiled `H2TlsChannelTest` Java
classes. The example accepts only an explicit synthetic localhost fixture.

`selected_pairing` is a synthetic selected-USB public-certificate exchange
contract with one in-memory identity and a one-shot fake ADB callback. The
externally verified selection must remain current before and after the
call; the parser accepts only the bounded exact two-field Android Bundle
and independently checks DER syntax and its SHA-256. It rejects ambiguous
or unsafe-serial selection, reflected PC identity and same-serial changed
generation. `tests/test_h2_selected_pairing.py` exercises these cases using
only fixture certificates and scripted replies; no real ADB invocation,
device or route ownership, or Android stdout format has been verified yet.

The `selected_adb` module used by this example now implements a bounded
smartsocket selection and shell-v2 exchange on an existing loopback daemon.
It requires an independently verified, current daemon and selection lease
including each connected socket's owning process, USB path and transport ID.
Tests use only a fake loopback daemon; no production owner is wired, and the
example CLI does not offer a real ADB mode. The library now exposes the
Windows selected-ADB preparation boundary with a held process handle,
checked image path and creation identity, and a one-time exact accepted
socket owner check before sending. Subsequent reads check the held daemon
and selected-device epochs, not a tuple that can disappear during FIN.
The caller still supplies the independently current selection and trusted
executable path. Run the protocol and Windows owner tests with
`cargo test --release --locked --lib -- --test-threads=1`.

The locked dependency graph uses Rustls (MIT/Apache-2.0/ISC), rcgen
(MIT/Apache-2.0), ring (Apache-2.0 and ISC), time (MIT/Apache-2.0) and their
transitive dependencies. The repository is MIT; a future redistributed
native binary must include the applicable dependency license notices. The
candidate crate is not currently linked into the release bundle. Ring is
selected deliberately for classical TLS interoperability with the Android
peer, not a post-quantum claim.
