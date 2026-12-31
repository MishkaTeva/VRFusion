"""CPU-only fake ADB transcript tests. Pass the built selected_pairing example as --client."""
import argparse
import hashlib
from pathlib import Path
import re
import subprocess


def run(client, mode, reply=b""):
    result = subprocess.run([client, mode], input=reply, capture_output=True, timeout=10)
    if result.returncode or result.stderr:
        raise AssertionError(f"fixture process failed in {mode}")
    return result.stdout


def bundle(der, pin, reverse=False):
    fields = [b"cert_der_hex=" + der, b"cert_sha256=" + pin]
    if reverse:
        fields.reverse()
    return b"Result: Bundle[{" + b", ".join(fields) + b"}]"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--client", type=Path, required=True)
    client = parser.parse_args().client.resolve(strict=True)
    # Fresh fixture certificate only. Hash independently of the Rust adapter.
    der = run(client, "phone").rstrip(b"\r\n")
    pin = hashlib.sha256(bytes.fromhex(der.decode("ascii"))).hexdigest().encode()
    valid = bundle(der, pin)
    seen = set()

    def check(mode, response, *, accepted=False, called=True):
        lines = run(client, mode, response).splitlines()
        if len(lines) != 2 + int(called) or not re.fullmatch(rb"PUBLIC (?:[0-9a-f]{2}){1,4096}", lines[0]):
            raise AssertionError(f"unexpected output or call count in {mode}")
        pc = bytes.fromhex(lines[0][7:].decode("ascii"))
        digest = hashlib.sha256(pc).hexdigest().encode()
        if digest in seen:
            raise AssertionError("reused PC identity")
        seen.add(digest)
        if called:
            serial = b"Demo_B-2" if mode == "second" else b"Demo_A-1"
            expected = [b"CALL", b"-s", serial, b"shell", b"content", b"call", b"--uri",
                        b"content://com.vrfusion.tracker.h2pairing", b"--method",
                        b"prepare_h2_v1", b"--arg", digest]
            if lines[1].split(b"\t") != expected:
                raise AssertionError(f"incorrect selected transport or public pin in {mode}")
        if lines[-1] != (b"PREPARED" if accepted else b"REJECTED"):
            raise AssertionError(f"incorrect outcome for case {len(seen)} ({mode})")

    check("ok", valid + b"\n", accepted=True)
    check("second", bundle(der, pin, reverse=True) + b"\r\n", accepted=True)
    check("ok", valid, accepted=True)
    for mode in ("missing", "multiple", "empty", "option", "network", "unsafe", "denied"):
        check(mode, valid, called=False)
    for mode in ("replaced", "failed", "stderr", "reflect"):
        check(mode, valid)
    other = b"0" if pin[:1] != b"0" else b"1"
    for malformed in (
        b"", b"Result: null", b"Result: Bundle[{}]", b"error\n" + valid,
        valid + b"\n" + valid, valid + b"\n\n", valid + b"\x00", valid + b" ",
        valid + b"\r", valid + b"\xff", valid.replace(b", ", b","),
        valid[:-2] + b", extra=0}]", valid[:-2] + b", cert_sha256=" + pin + b"}]",
        valid.replace(b"cert_sha256", b"cert_der_hex"),
        valid.replace(b"cert_der_hex", b"cert_sha256"),
        valid.replace(b", cert_sha256=" + pin, b""),
        valid.replace(b"cert_der_hex=" + der + b", ", b""),
        bundle(der, other + pin[1:]), bundle(der, b"A" + pin[1:]),
        bundle(der, pin[:-1]), bundle(der, pin + b"0"),
        bundle(b"A" + der[1:], pin), bundle(der[:-1], pin), bundle(b"gg", pin),
    ):
        check("ok", malformed)
    # Even a matching hash cannot excuse empty, malformed, padded or oversized DER.
    for bad in (b"", b"\x00", b"\x30\x00", bytes.fromhex(der.decode()) + b"\x00",
                bytes(4096), bytes(4097), bytes(5000)):
        check("ok", bundle(bad.hex().encode(), hashlib.sha256(bad).hexdigest().encode()))
    print(f"H2_SELECTED_PAIRING_PASS {len(seen)} synthetic cases")


if __name__ == "__main__":
    main()
