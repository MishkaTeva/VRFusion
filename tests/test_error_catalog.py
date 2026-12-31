import json
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CATALOG_JSON = ROOT / "tools" / "diagnostics" / "error_catalog.json"
CATALOG_HEADER = ROOT / "driver_vrfusion" / "src" / "error_catalog.h"

ALLOWED_KEYS = {
    "code_id", "symbol", "severity", "origin", "retry_class",
    "remediation_key", "capability_impact", "label_ru", "label_en",
    "hint_ru", "hint_en",
}
FORBIDDEN_SUBSTRINGS = ("raw_detail", "exception", "message", "path", "hostname", "token", "serial", "ip_addr")
SEVERITIES = {"info", "warn", "error", "critical"}
ORIGINS = {"unknown", "transport_control", "video_pipeline", "audio_pipeline", "tracking_input"}
RETRY_CLASSES = {"none", "immediate_once", "backoff", "user_action", "fatal_stop"}
IMPACTS = {"none", "degraded_video", "degraded_audio", "degraded_tracking", "session_stopped", "unknown"}


class ErrorCatalogTests(unittest.TestCase):
    def test_schema_uniqueness_and_sanitization(self):
        data = json.loads(CATALOG_JSON.read_text(encoding="utf-8"))
        self.assertEqual(set(data.keys()), {"schema_version", "entries"})
        self.assertIs(type(data["schema_version"]), int)
        self.assertEqual(data["schema_version"], 1)
        entries = data["entries"]
        self.assertEqual(len(entries), 31)

        seen_ids, seen_syms, seen_keys = set(), set(), set()
        for e in entries:
            self.assertEqual(set(e.keys()), ALLOWED_KEYS)
            for k in e.keys():
                for bad in FORBIDDEN_SUBSTRINGS:
                    self.assertNotIn(bad, k.lower())

            cid = e["code_id"]
            self.assertIs(type(cid), int)
            self.assertTrue(0 <= cid <= 65535)
            self.assertNotIn(cid, seen_ids)
            seen_ids.add(cid)

            sym = e["symbol"]
            self.assertRegex(sym, r"^[A-Z0-9_]+$")
            self.assertNotIn(sym, seen_syms)
            seen_syms.add(sym)

            rkey = e["remediation_key"]
            self.assertRegex(rkey, r"^diag\.remediation\.[a-z0-9_]+$")
            self.assertNotIn(rkey, seen_keys)
            seen_keys.add(rkey)

            self.assertIn(e["severity"], SEVERITIES)
            self.assertIn(e["origin"], ORIGINS)
            self.assertIn(e["retry_class"], RETRY_CLASSES)
            self.assertIn(e["capability_impact"], IMPACTS)

            for loc in ("label_ru", "label_en", "hint_ru", "hint_en"):
                val = e[loc]
                self.assertIsInstance(val, str)
                self.assertTrue(val.strip())
                # Ensure no synthetic/private markers ever slip into static catalog text.
                for leak in (r"C:\Users", "198.51.100.7", "192.168.", "deadbeef", "USB_SERIAL_TEST"):
                    self.assertNotIn(leak, val)

        # Confirm explicit boundary invariants & reserved stable ID map.
        reserved = {
            "UNKNOWN": 0,
            "ACK_TIMEOUT": 100, "LEASE_EXPIRED": 101, "LEASE_STALE_EPOCH": 102,
            "FOREIGN_OWNER_DENIED": 103, "COMMAND_QUEUE_FULL": 104,
            "UDP_SILENT_CAUSE_UNKNOWN": 105, "INVALID_INPUT": 106,
            "RESOURCE_BUSY": 107, "OWNERSHIP_UNKNOWN": 108,
            "SKIPPED_ACTIVE_SESSION": 109,
            "ADB_SELECTED_UNAVAILABLE": 110, "ADB_SELECTION_AMBIGUOUS": 111,
            "WINDOWS_SLEEP_BIAS": 112, "WINDOWS_POWER_CLOCK_UNKNOWN": 113, "DIRECT_LAN_UNAVAILABLE": 114,
            "NO_NVIDIA_ADAPTER": 200, "ADAPTER_LUID_MISMATCH": 201,
            "DEVICE_REMOVED": 202, "NVENC_INIT_FAILED": 203,
            "DECODER_CONFIG_FAILED": 204, "COLOR_MODE_REVOKED": 205,
            "VIDEO_PEER_READY_REJECTED": 206, "VIDEO_PEER_READY_TIMEOUT": 207,
            "LEASE_PIPE_REJECTED": 300, "CAPTURE_BUSY_TIMEOUT": 301,
            "CAPTURE_UNCERTAIN_QUARANTINE": 302, "MIC_PERMISSION_OR_FGS_DENIED": 303,
            "IMU_SESSION_UNBOUND": 400, "KINECT_UNAVAILABLE": 401,
            "FLOOR_UNMEASURED_OR_NO_DEPTH": 402,
        }
        by_sym = {e["symbol"]: e for e in entries}
        self.assertEqual({s: e["code_id"] for s, e in by_sym.items()}, reserved)
        self.assertEqual(by_sym["UNKNOWN"]["code_id"], 0)
        self.assertNotEqual(by_sym["ACK_TIMEOUT"]["code_id"], by_sym["LEASE_EXPIRED"]["code_id"])
        self.assertEqual(by_sym["UDP_SILENT_CAUSE_UNKNOWN"]["origin"], "transport_control")
        self.assertEqual(by_sym["LEASE_EXPIRED"]["capability_impact"], "unknown")
        self.assertEqual(by_sym["RESOURCE_BUSY"]["capability_impact"], "unknown")
        self.assertIn("SKIPPED_ACTIVE_SESSION", by_sym)

    def test_cpp_header_matches_json_and_fails_closed(self):
        data = json.loads(CATALOG_JSON.read_text(encoding="utf-8"))
        hdr = CATALOG_HEADER.read_text(encoding="utf-8")

        self.assertIn(f"kDiagnosticSchemaVersion = {data['schema_version']}", hdr)
        # Extract entries from kDiagnosticCatalog initializer.
        pat = re.compile(
            r'\{\s*DiagnosticCode::([A-Z0-9_]+),\s*"([A-Z0-9_]+)",\s*DiagnosticSeverity::([A-Za-z]+),'
            r'\s*DiagnosticOrigin::([A-Za-z]+),\s*DiagnosticRetryClass::([A-Za-z]+),'
            r'\s*"([^"]+)",\s*DiagnosticCapabilityImpact::([A-Za-z]+)\s*\}'
        )
        enum_pat = re.compile(r'^\s*([A-Z0-9_]+)\s*=\s*(\d+),', re.MULTILINE)
        enum_ids = {m.group(1): int(m.group(2)) for m in enum_pat.finditer(hdr)}
        rows = pat.findall(hdr)
        self.assertEqual(len(rows), len(data["entries"]))

        def norm(s):
            return re.sub(r"_", "", s).lower()

        for row, e in zip(rows, data["entries"]):
            enum_name, sym, sev, orig, retry, rkey, imp = row
            self.assertEqual(enum_name, e["symbol"])
            self.assertEqual(sym, e["symbol"])
            self.assertEqual(enum_ids[enum_name], e["code_id"])
            self.assertEqual(norm(sev), norm(e["severity"]))
            self.assertEqual(norm(orig), norm(e["origin"]))
            self.assertEqual(norm(retry), norm(e["retry_class"]))
            self.assertEqual(rkey, e["remediation_key"])
            self.assertEqual(norm(imp), norm(e["capability_impact"]))

        # Compile and run lookup sanity + sanitization negative control if MSVC/g++ available.
        cxx = shutil.which("cl") or shutil.which("g++")
        if not cxx:
            self.skipTest("C++17 compiler not on PATH")

        fixture = r'''
#include <cassert>
#include <cstdint>
#include <cstring>
#include <string>
#include "error_catalog.h"
int main() {
    using namespace vrfusion;
    static_assert(kDiagnosticSchemaVersion == 1);
    static_assert(LookupDiagnosticError(9999).code == DiagnosticCode::UNKNOWN);
    static_assert(LookupDiagnosticError(100).code == DiagnosticCode::ACK_TIMEOUT);
    static_assert(LookupDiagnosticError(101).code == DiagnosticCode::LEASE_EXPIRED);
    // Checked boundary rejects narrowing traps and schema mismatches.
    static_assert(LookupDiagnosticErrorChecked(-1, 1).code == DiagnosticCode::UNKNOWN);
    static_assert(LookupDiagnosticErrorChecked(65536, 1).code == DiagnosticCode::UNKNOWN);
    static_assert(LookupDiagnosticErrorChecked(65636, 1).code == DiagnosticCode::UNKNOWN);
    static_assert(LookupDiagnosticErrorChecked(100, 0).code == DiagnosticCode::UNKNOWN);
    static_assert(LookupDiagnosticErrorChecked(100, 2).code == DiagnosticCode::UNKNOWN);
    static_assert(LookupDiagnosticErrorChecked(100, 1).code == DiagnosticCode::ACK_TIMEOUT);
    // Verify all catalog entries round-trip through checked lookup.
    for (const auto& entry : kDiagnosticCatalog) {
        const auto id = static_cast<int64_t>(static_cast<uint16_t>(entry.code));
        const auto& found = LookupDiagnosticErrorChecked(id, kDiagnosticSchemaVersion);
        assert(found.code == entry.code);
        assert(std::strcmp(found.symbol, entry.symbol) == 0);
        assert(std::strcmp(found.remediationKey, entry.remediationKey) == 0);
        assert(std::strcmp(DiagnosticSymbolChecked(id, kDiagnosticSchemaVersion), entry.symbol) == 0);
    }
    assert(std::strcmp(DiagnosticSymbolChecked(-1, 1), "UNKNOWN") == 0);
    assert(std::strcmp(DiagnosticSymbolChecked(65636, 1), "UNKNOWN") == 0);
    assert(std::strcmp(DiagnosticSymbolChecked(101, 99), "UNKNOWN") == 0);
    assert(std::strcmp(DiagnosticSymbol(0), "UNKNOWN") == 0);
    assert(std::strcmp(DiagnosticSymbol(65535), "UNKNOWN") == 0);
    // Negative sanitization check: caller-supplied markers never appear in catalog symbols/keys
    // even when passed alongside a lookup boundary call.
    auto formatFromUntrusted = [](int64_t rawCode, uint32_t ver, const char* /*untrustedDetail*/) -> const char* {
        return DiagnosticSymbolChecked(rawCode, ver);
    };
    const char* leaks[] = {
        "C:\\Users\\SyntheticUser",
        "198.51.100.7",
        "deadbeefdeadbeefdeadbeefdeadbeef",
        "USB_SERIAL_TEST"
    };
    for (const char* marker : leaks) {
        const std::string out = formatFromUntrusted(65636, 1, marker);
        assert(out == "UNKNOWN");
        assert(out.find(marker) == std::string::npos);
    }
    for (const auto& entry : kDiagnosticCatalog) {
        for (const char* marker : leaks) {
            assert(std::string(entry.symbol).find(marker) == std::string::npos);
            assert(std::string(entry.remediationKey).find(marker) == std::string::npos);
        }
    }
    return 0;
}
'''
        with tempfile.TemporaryDirectory(prefix="vrfusion-i1-") as tmp:
            src = Path(tmp) / "i1_test.cpp"
            exe = Path(tmp) / ("i1_test.exe" if Path(cxx).name.lower().startswith("cl") else "i1_test")
            src.write_text(fixture, encoding="utf-8")
            if Path(cxx).name.lower().startswith("cl"):
                cmd = [cxx, "/nologo", "/W4", "/WX", "/O2", "/EHsc", "/std:c++17", "/utf-8",
                       f"/I{ROOT / 'driver_vrfusion' / 'src'}", str(src),
                       f"/Fo:{Path(tmp) / 'i1_test.obj'}", f"/Fe:{exe}"]
            else:
                cmd = [cxx, "-std=c++17", "-Wall", "-Wextra", "-Werror", "-O2",
                       f"-I{ROOT / 'driver_vrfusion' / 'src'}", str(src), "-o", str(exe)]
            res = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=60)
            if res.returncode != 0:
                self.fail(f"C++ compile failed ({res.returncode}):\n{res.stdout}")
            subprocess.run([str(exe)], check=True, timeout=15)


if __name__ == "__main__":
    unittest.main()
