#!/usr/bin/env python3
"""Exercise the launcher's refresh wire parser and debounce without hardware.

Extract the production PowerShell functions from the AST rather than invoking
Start_VR_Session.ps1 (which can start hardware). The launcher integration test
also exercises a loopback GET_STAT peer and the actual encoder argument vector.
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
LAUNCHER = ROOT / "Start_VR_Session.ps1"
PWSH = os.environ.get("PWSH") or shutil.which("pwsh") or shutil.which("powershell")


PREAMBLE = r"""
param([string]$Launcher)
$ErrorActionPreference = 'Stop'
$tokens = $null; $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($Launcher, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw $errors[0] }
foreach ($name in @('Get-ReportedDisplayHz','Format-FrameRate','Update-RefreshRate','Get-InitialStreamFps')) {
    $nodes = @($ast.FindAll({ param($x) $x -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $x.Name -eq $name }, $false))
    if ($nodes.Count -ne 1) { throw "Expected exactly one $name function" }
    . ([scriptblock]::Create($nodes[0].Extent.Text))
}
function Assert-Equal($Actual, $Expected, [string]$Why) {
    if ($Actual -ne $Expected) { throw "$Why : expected '$Expected', got '$Actual'" }
}
"""


@unittest.skipUnless(PWSH, "requires PowerShell")
class AdaptiveRefreshContractTest(unittest.TestCase):
    def run_checks(self, checks):
        with tempfile.TemporaryDirectory(prefix="vrfusion refresh contract ") as directory:
            script = Path(directory) / "checks.ps1"
            script.write_text(PREAMBLE + checks, encoding="ascii")
            args = [PWSH, "-NoProfile", "-NonInteractive"]
            if os.name == "nt":
                args += ["-ExecutionPolicy", "Bypass"]
            result = subprocess.run(
                [*args, "-File", str(script), str(LAUNCHER)],
                capture_output=True, text=True, timeout=15,
            )
            self.assertEqual(result.returncode, 0, (result.stdout, result.stderr))

    def test_wire_values_fractional_modes_and_locale(self):
        self.run_checks(r"""
$culture = [Globalization.CultureInfo]::GetCultureInfo('ru-RU')
[Threading.Thread]::CurrentThread.CurrentCulture = $culture
foreach ($case in @(
    @{ wire='STAT:YAW=0;DISPLAY_HZ=120.00001'; expected=120.0; text='120' },
    @{ wire='STAT:DISPLAY_HZ=60.000004'; expected=60.0; text='60' },
    @{ wire='STAT:DISPLAY_HZ=90.000004;BATT=30'; expected=90.0; text='90' },
    @{ wire='STAT:DISPLAY_HZ=59.94'; expected=59.94; text='59.94' },
    @{ wire='STAT:DISPLAY_HZ=75.5'; expected=75.5; text='75.5' },
    @{ wire='STAT:DISPLAY_HZ=23.976'; expected=23.976; text='23.976' },
    @{ wire='STAT:DISPLAY_HZ=144.25'; expected=144.25; text='144.25' }
)) {
    $actual = Get-ReportedDisplayHz $case.wire
    Assert-Equal $actual $case.expected "Parse $($case.wire)"
    Assert-Equal (Format-FrameRate $actual) $case.text 'FFmpeg rate must use dot decimal'
}
""")

    def test_wire_rejects_malformed_and_legacy_replies(self):
        self.run_checks(r"""
foreach ($line in @(
    '', 'STAT:YAW=0', 'NOTSTAT:DISPLAY_HZ=90', 'STAT:display_hz=90',
    'STAT:DISPLAY_HZ=0', 'STAT:DISPLAY_HZ=-60', 'STAT:DISPLAY_HZ=+60',
    'STAT:DISPLAY_HZ=NaN', 'STAT:DISPLAY_HZ=Infinity', 'STAT:DISPLAY_HZ=1e2',
    'STAT:DISPLAY_HZ=1001', 'STAT:DISPLAY_HZ=60,0', 'STAT:DISPLAY_HZ=60 90',
    'STAT:DISPLAY_HZ=60;DISPLAY_HZ=90', 'STAT:SOMEDISPLAY_HZ=60',
    'STAT:DISPLAY_HZ= 60', 'STAT:DISPLAY_HZ=60 -i other'
)) {
    Assert-Equal (Get-ReportedDisplayHz $line) $null "Reject $line"
}
""")

    def test_initial_unknown_is_conservative_but_confirmed_rate_is_exact(self):
        self.run_checks(r"""
Assert-Equal (Get-InitialStreamFps 120 $null) 60 'unknown phone never receives startup 120fps'
Assert-Equal (Get-InitialStreamFps 48.5 $null) 48.5 'unknown preserves lower configured/source cap'
Assert-Equal (Get-InitialStreamFps 120 59.94) 59.94 'confirmed fractional rate is exact'
Assert-Equal (Get-InitialStreamFps 120 120) 120 'confirmed high refresh can start at full cap'
Assert-Equal (Get-InitialStreamFps 89.9 120) 89.9 'confirmed mode still respects cap'
$state = @{ Rate = (Get-InitialStreamFps 120 $null); Pending = $null; Count = 0 }
Assert-Equal (Update-RefreshRate $state @{ Hz=120 } 120) $false 'one late high-rate sample does not raise startup cap yet'
Assert-Equal $state.Rate 60 'unknown startup cap retained during debounce'
Assert-Equal (Update-RefreshRate $state @{ Hz=120 } 120) $true 'two confirmed samples unlock actual high rate'
Assert-Equal $state.Rate 120 'not permanently capped at 60'
""")

    def test_rate_changes_require_consistent_samples_and_never_raise_ceiling(self):
        self.run_checks(r"""
$state = @{ Rate = 120.0; Pending = $null; Count = 0 }
Assert-Equal (Update-RefreshRate $state @{ Hz=60 } 120) $false 'first low-mode sample'
Assert-Equal (Update-RefreshRate $state @{ Hz=90 } 120) $false 'different sample resets debounce'
Assert-Equal (Update-RefreshRate $state @{ Hz=60 } 120) $false 'sporadic low mode'
Assert-Equal (Update-RefreshRate $state @{ Hz=$null } 120) $false 'invalid sample resets debounce'
Assert-Equal $state.Rate 120 'no invalid or sporadic switch'
Assert-Equal (Update-RefreshRate $state @{ Hz=60 } 120) $false 'first new low-mode sample'
Assert-Equal (Update-RefreshRate $state $null 120) $false 'poll in flight is not a failed sample'
Assert-Equal (Update-RefreshRate $state @{ Hz=60 } 120) $true 'two consistent samples'
Assert-Equal $state.Rate 60 'confirmed mode applied'
Assert-Equal (Update-RefreshRate $state @{ Hz=$null } 120) $false 'legacy response'
Assert-Equal $state.Rate 60 'last confirmed mode retained'
Assert-Equal (Update-RefreshRate $state @{ Hz=75.5 } 120) $false 'first arbitrary fractional sample'
Assert-Equal (Update-RefreshRate $state @{ Hz=75.5 } 120) $true 'confirmed arbitrary fractional sample'
Assert-Equal $state.Rate 75.5 'fractional refresh preserved'
Assert-Equal (Update-RefreshRate $state @{ Hz=120 } 89.9) $false 'first higher sample'
Assert-Equal (Update-RefreshRate $state @{ Hz=144 } 89.9) $true 'two equivalent capped modes'
Assert-Equal $state.Rate 89.9 'manual/source ceiling enforced'
Assert-Equal (Update-RefreshRate $state @{ Hz=144 } 89.9) $false 'already capped mode is unchanged'
Assert-Equal $state.ConfirmedHz 144 'actual raw display mode separately confirmed above cap'
Assert-Equal (Update-RefreshRate $state @{ Hz=120 } 89.9) $false 'first same-cap display mode'
Assert-Equal $state.ConfirmedHz 144 'do not change native eligibility on one actual-Hz sample'
Assert-Equal (Update-RefreshRate $state @{ Hz=120 } 89.9) $false 'same effective output cap'
Assert-Equal $state.ConfirmedHz 120 'actual native eligibility updates independently of output cap'
""")


if __name__ == "__main__":
    unittest.main(verbosity=2)
