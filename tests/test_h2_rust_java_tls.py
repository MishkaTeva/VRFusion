"""Real host-only rustls PC / JSSE phone interoperability fixture.
No device or user key; both test identities are independently generated.
"""
import argparse
import concurrent.futures
import subprocess
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--client", type=Path, required=True)
    parser.add_argument("--classes", type=Path, required=True)
    args = parser.parse_args()
    client = args.client.resolve(strict=True)
    classes = args.classes.resolve(strict=True)
    with subprocess.Popen(["java", "-cp", str(classes), "com.vrfusion.tracker.H2TlsChannelTest", "--rust-peer"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as phone, \
         subprocess.Popen([str(client)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as pc:
        pool = concurrent.futures.ThreadPoolExecutor(max_workers=2)
        try:
            ready_f = pool.submit(phone.stdout.readline, 17001)
            pin_f = pool.submit(pc.stdout.readline, 72)
            ready, pin = ready_f.result(timeout=20), pin_f.result(timeout=20)
            if ready.endswith(b"\r\n"):
                ready = ready[:-2] + b"\n"
            if pin.endswith(b"\r\n"):
                pin = pin[:-2] + b"\n"
            assert ready.startswith(b"READY ") and ready.endswith(b"\n") and len(ready) <= 17000
            assert pin.startswith(b"PCPIN ") and pin.endswith(b"\n") and len(pin) == 71
            phone.stdin.write(pin); phone.stdin.close(); phone.stdin = None
            pc.stdin.write(ready); pc.stdin.close(); pc.stdin = None
            f1 = pool.submit(pc.communicate, timeout=15)
            f2 = pool.submit(phone.communicate, timeout=15)
            pc_out, pc_err = f1.result(timeout=18)
            phone_out, phone_err = f2.result(timeout=18)
            assert pc.returncode == 0 and (b"H2_RUST_JAVA_TLS_PASS" in pc_out or b"H2_NATIVE_JAVA_TLS_PASS" in pc_out), (pc.returncode, pc_out, pc_err)
            assert phone.returncode == 0 and b"H2_JAVA_RUST_TLS_PASS" in phone_out, (phone.returncode, phone_out, phone_err)
        finally:
            for child in (pc, phone):
                if child.poll() is None:
                    child.kill(); child.wait(timeout=5)
            pool.shutdown(wait=True, cancel_futures=True)
    print("H2_CROSS_ENGINE_TLS_PASS rustls PC / JSSE phone / encrypted H2V1 + H2A1 / no private key exchange")


if __name__ == "__main__":
    main()
