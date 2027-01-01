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
foreach ($name in @('Get-ReportedDisplayHz','Format-FrameRate','Update-RefreshRate','Get-InitialStreamFps','Read-StreamConfigText')) {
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

    def test_saved_stream_schema_is_explicit_and_unambiguous(self):
        self.run_checks(r"""
foreach ($text in @('{"fps":89.9}', '{"schema_version":1,"codec":"hevc","fps":90,"bitrate_mbps":70}')) {
    $value=Read-StreamConfigText $text
    if (!$value.fps) { throw 'Valid profile not parsed.' }
}
foreach ($bad in @('{"schema_version":2}', '{"schema_version":1.0}', '{"schema_version":"1"}',
    '{"fps":90,"fps":60}', '{"fps":60,"extra":1}', '{"fps":{"fps":60}}',
    '{"fps":NaN}', '{"fps":01}', '{"fps":1,}', '{"fps":90}{}',
    '{"codec":900}', '{"fps":"hevc"}', '{"codec":"other"}')) {
    $threw=$false
    try { $null=Read-StreamConfigText $bad } catch { $threw=$true }
    if (!$threw) { throw "Incompatible profile accepted: $bad" }
}
""")

    def test_native_quarter_gop_rounding_matches_raw_encoder(self):
        # Extract the real raw fallback assignment, not a second formula.
        self.run_checks(r"""
$assignments = @($ast.FindAll({
    param($x)
    $x -is [System.Management.Automation.Language.AssignmentStatementAst] -and
    $x.Left -is [System.Management.Automation.Language.VariableExpressionAst] -and
    $x.Left.VariablePath.UserPath -ceq 'gop'
}, $false))
Assert-Equal $assignments.Count 1 'unique actual FFmpeg GOP assignment'
$gopAssignment = [scriptblock]::Create($assignments[0].Extent.Text)
foreach ($case in @(
    @{ Rate=1.0; Frames=1 },
    @{ Rate=6.0; Frames=2 },
    @{ Rate=10.0; Frames=3 },
    @{ Rate=23.976; Frames=6 },
    @{ Rate=59.94; Frames=15 },
    @{ Rate=60.0; Frames=15 },
    @{ Rate=75.5; Frames=19 },
    @{ Rate=89.999; Frames=22 },
    @{ Rate=90.0; Frames=23 },
    @{ Rate=90.001; Frames=23 },
    @{ Rate=120.0; Frames=30 }
)) {
    $streamFps=$case.Rate
    . $gopAssignment
    Assert-Equal $gop $case.Frames "Quarter-GOP at $streamFps FPS"
}
""")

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

    def test_actual_loopback_probe_bound_and_prefix(self):
        self.run_checks(r"""
foreach($n in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and ($n.Name -in @('Initialize-RefreshProbeObserver','New-RefreshProbe','Close-RefreshProbe','Get-RefreshTypedReceipt','Complete-RefreshProbe','Poll-DisplayRefresh') -or $n.Name -like 'Get-Reported*')},$true)) {
    . ([scriptblock]::Create($n.Extent.Text))
}
if ('VrfusionTaskObserver' -as [type]) { throw 'observer already compiled before initialization fixture' }
Initialize-RefreshProbeObserver
if (!('VrfusionTaskObserver' -as [type])) { throw 'observer was not initialized before probes' }
# Disabling further Add-Type calls ensures no compiler can be invoked during cleanup.
function Add-Type { throw 'unexpected runtime Add-Type after observer initialization' }
function Probe-Line([string]$Line) {
    $listener=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0);$listener.Start()
    $peer=$null;$probe=$null
    try {
        $probe=New-RefreshProbe '127.0.0.1' $listener.LocalEndpoint.Port -RequestTimeoutMs 2500
        $accept=$listener.AcceptTcpClientAsync();$null=Poll-DisplayRefresh $probe
        if(!$accept.Wait(2000)){throw 'fixture failed to accept'}
        $peer=$accept.GetAwaiter().GetResult()
        $bytes=[Text.Encoding]::ASCII.GetBytes($Line);$peer.GetStream().Write($bytes,0,$bytes.Length)
        $clock=[Diagnostics.Stopwatch]::StartNew();$reply=$null
        while(!$reply -and $clock.ElapsedMilliseconds -lt 2500){$reply=Poll-DisplayRefresh $probe;Start-Sleep -Milliseconds 5}
        if(!$reply){throw 'probe no terminal reply'};return $reply
    } finally { if($probe){Close-RefreshProbe $probe};if($peer){$peer.Dispose()};$listener.Stop() }
}
$reply=Probe-Line ('STAT:PAD='+('x'*3000)+';DISPLAY_HZ=90;PC_SESSION_V1=1'+[char]10)
if(!$reply.StatusReceived -or !$reply.PcLeaseSupported -or $reply.Hz -ne 90){throw 'long valid STAT rejected'}
$reply=Probe-Line ('WRONG:PC_SESSION_V1=1;DISPLAY_HZ=120'+[char]10)
if($reply.StatusReceived -or $reply.PcLeaseSupported -or $null -ne $reply.Hz){throw 'invalid prefix accepted'}
$reply=Probe-Line ('STAT:PAD='+('x'*4100)+[char]10)
if($reply.StatusReceived -or $null -ne $reply.Hz){throw 'oversize accepted'}
$pending=[Threading.Tasks.TaskCompletionSource[int]]::new()
$probe=New-RefreshProbe '127.0.0.1' 1
$probe.Task=$pending.Task;$probe.Client=[Net.Sockets.TcpClient]::new();$probe.Phase='read';$probe.Used=3;$probe.Deadline=1000
Close-RefreshProbe $probe
$pending.SetException([InvalidOperationException]::new('synthetic late fault'))
if($probe.Task -or $probe.Client -or $probe.Phase -or $probe.Used -ne 0 -or $probe.Deadline -ne 0 -or $probe.Next -lt 250 -or !$pending.Task.IsFaulted){throw 'pending probe not detached and reset'}
# A disposal exception must not skip observer attachment or field reset.
$throwing=New-Object PSObject
$throwing | Add-Member -MemberType ScriptMethod -Name Dispose -Value {throw 'fixture dispose fault'}
$late=[Threading.Tasks.TaskCompletionSource[int]]::new()
$probe=New-RefreshProbe '127.0.0.1' 1
$probe.Client=$throwing;$probe.Task=$late.Task;$probe.Used=2;$probe.Phase='connect';$probe.Deadline=500
$failed=$false;try {Close-RefreshProbe $probe}catch{$failed=$true}
$late.SetException([InvalidOperationException]::new('late after disposal fault'))
if(!$failed -or $probe.Client -or $probe.Task -or $probe.Phase -or $probe.Used -ne 0 -or $probe.Deadline -ne 0 -or $probe.Next -lt 250){throw 'faulting cleanup retained probe fields'}
""")


if __name__ == "__main__":
    unittest.main(verbosity=2)
