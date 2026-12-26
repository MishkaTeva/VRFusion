"""Validate the live launcher capability guard without launching VR or touching ADB."""
import json
from pathlib import Path
import shutil
import subprocess
import unittest

PWSH = shutil.which('pwsh') or shutil.which('powershell')
LAUNCHER = Path(__file__).resolve().parents[1] / 'Start_VR_Session.ps1'

@unittest.skipUnless(PWSH, 'PowerShell unavailable')
class HdrLauncherTests(unittest.TestCase):
    def test_phone_capability_matrix(self):
        rows = [
            ('STAT:HDR_TYPES=2,3,4;HEVC_MAIN10=1', (True, True, True, False)),
            ('STAT:HDR_TYPES=2;HEVC_MAIN10=1', (True, True, False, False)),
            ('STAT:HDR_TYPES=3;HEVC_MAIN10=1', (True, False, True, False)),
            ('STAT:HDR_TYPES=;HEVC_MAIN10=1', (True, False, False, False)),
            ('STAT:HDR_TYPES=2,3,4;HEVC_MAIN10=0', (False, False, False, False)),
            ('STAT:HDR_TYPES=2,3,4', (False, False, False, False)),
            ('STAT:DISPLAY_HZ=120', (False, False, False, False)),
            ('STAT:HDR_TYPES=2;HDR_TYPES=3;HEVC_MAIN10=1', (True, False, False, False)),
            ('STAT:HDR_TYPES=2,garbage;HEVC_MAIN10=1', (True, False, False, False)),
            ('STAT:HDR_TYPES=2,3;HEVC_MAIN10=1;HEVC_MAIN10=0', (False, False, False, False)),
            ('STAT:HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1', (True, True, True, True)),
            ('STAT:HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=0', (True, True, True, False)),
            ('STAT:HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_DECODE=1', (True, True, True, False)),
            ('STAT:HDR_TYPES=2,3;HEVC_MAIN10=1;HDR10PLUS_DECODE=1', (True, True, True, False)),
            ('STAT:HDR_TYPES=4;HEVC_MAIN10=0;HDR10PLUS_DECODE=1', (False, False, False, False)),
            ('STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=yes', (True, False, False, False)),
            ('STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1', (True, False, False, True)),
        ]
        script = r"""
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER, [ref]$null, [ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedHdrCapabilities','Test-VerifiedUnsupportedDecoder','Test-PhoneColorMode')},$true)) {
    . ([ScriptBlock]::Create($node.Extent.Text))
}
$lines = ConvertFrom-Json $env:VRF_HDR_CASES
foreach($line in $lines) {
    $caps=Get-ReportedHdrCapabilities $line
    [pscustomobject]@{ modes=@((Test-PhoneColorMode hevc10 $caps),(Test-PhoneColorMode hevc_hdr10 $caps),(Test-PhoneColorMode hevc_hlg $caps),(Test-PhoneColorMode hevc_hdr10plus $caps)); sdr=(Test-PhoneColorMode hevc $caps) } | ConvertTo-Json -Compress
}
"""
        import os
        env = os.environ.copy()
        env.update(VRF_LAUNCHER=str(LAUNCHER), VRF_HDR_CASES=json.dumps([line for line, _ in rows]))
        result = subprocess.run([PWSH, '-NoProfile', '-NonInteractive', '-Command', script], env=env, text=True, capture_output=True, check=True, timeout=15)
        actual = [json.loads(line) for line in result.stdout.splitlines() if line.startswith('{')]
        self.assertEqual(len(actual), len(rows), result.stdout)
        for (line, expected), observed in zip(rows, actual):
            self.assertEqual(tuple(observed['modes']), expected, line)
            self.assertTrue(observed['sdr'])

    def test_verified_ordinary_decoder_negatives_and_legacy_unknown(self):
        import os
        rows = [
            ('STAT:DISPLAY_HZ=60', [True, True, False, False]),
            ('STAT:H264_DECODE=0;HEVC_DECODE=1', [False, True, True, False]),
            ('STAT:H264_DECODE=1;HEVC_DECODE=0', [True, False, False, True]),
            ('STAT:H264_DECODE=0;HEVC_DECODE=0', [False, False, True, True]),
            ('STAT:H264_DECODE=1;H264_DECODE=0;HEVC_DECODE=garbage', [True, True, False, False]),
            ('STAT:H264_DECODE=0;H264_DECODE=0;HEVC_DECODE=0;HEVC_DECODE=1', [True, True, False, False]),
            ('STAT:H264_DECODE=1;HEVC_DECODE=0;HEVC_MAIN10=1;HDR_TYPES=2,3,4;HDR10PLUS_DECODE=1', [True, False, False, True]),
        ]
        script = r"""
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER, [ref]$null, [ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedHdrCapabilities','Test-VerifiedUnsupportedDecoder','Assert-PhoneDecoderMode','Test-PhoneColorMode')},$true)) {
    . ([ScriptBlock]::Create($node.Extent.Text))
}
foreach($line in (ConvertFrom-Json $env:VRF_DECODE_CASES)) {
    $caps=Get-ReportedHdrCapabilities $line
    $h264Blocked=$false; $hevcBlocked=$false
    try { Assert-PhoneDecoderMode h264 $caps } catch {$h264Blocked=$true}
    try { Assert-PhoneDecoderMode hevc $caps } catch {$hevcBlocked=$true}
    [pscustomobject]@{ modes=@((Test-PhoneColorMode h264 $caps),(Test-PhoneColorMode hevc $caps),$h264Blocked,$hevcBlocked); hdr=@((Test-PhoneColorMode hevc10 $caps),(Test-PhoneColorMode hevc_hdr10 $caps),(Test-PhoneColorMode hevc_hlg $caps),(Test-PhoneColorMode hevc_hdr10plus $caps)) } | ConvertTo-Json -Compress
}
"""
        env = {**os.environ, 'VRF_LAUNCHER': str(LAUNCHER), 'VRF_DECODE_CASES': json.dumps([line for line, _ in rows])}
        result = subprocess.run([PWSH, '-NoProfile', '-NonInteractive','-Command', script], env=env, text=True, capture_output=True, check=True, timeout=15)
        actual = [json.loads(line) for line in result.stdout.splitlines() if line.startswith('{')]
        self.assertEqual(len(actual), len(rows), result.stdout)
        for (line, expected), observed in zip(rows, actual):
            self.assertEqual(observed['modes'], expected, line)
            if 'HEVC_MAIN10=1' in line: self.assertEqual(observed['hdr'], [True]*4, line)
            else: self.assertEqual(observed['hdr'], [False]*4, line)

    def test_codec_intent_ack_requires_exact_positive_hdr10plus_flags(self):
        import os
        rows = [
            ('STAT:DISPLAY_HZ=60', [False, True, False]),
            ('STAT:HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=1', [True, False, False]),
            ('STAT:HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=0', [False, True, True]),
            ('STAT:HDR10PLUS_AU=0;HDR10PLUS_REQUESTED=1', [False, False, False]),
            ('STAT:HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=1;HDR10PLUS_REQUESTED=0', [False, False, False]),
            ('STAT:HDR10PLUS_AU=1;HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=1', [False, False, False]),
            ('STAT:HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=yes', [False, False, False]),
            ('STAT:HDR10PLUS_AU=1', [False, False, False]),
            ('STAT:HDR10PLUS_REQUESTED=0', [False, True, True]),
        ]
        script = r"""
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER, [ref]$null, [ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedHdrCapabilities','Test-PhoneCodecIntentAck')},$true)) {
    . ([ScriptBlock]::Create($node.Extent.Text))
}
foreach($line in (ConvertFrom-Json $env:VRF_INTENT_CASES)) {
    $caps=Get-ReportedHdrCapabilities $line
    [pscustomobject]@{ modes=@((Test-PhoneCodecIntentAck hevc_hdr10plus $caps $false),(Test-PhoneCodecIntentAck hevc $caps $false),(Test-PhoneCodecIntentAck h264 $caps $true)) } | ConvertTo-Json -Compress
}
"""
        env = {**os.environ, 'VRF_LAUNCHER': str(LAUNCHER), 'VRF_INTENT_CASES': json.dumps([line for line, _ in rows])}
        result = subprocess.run([PWSH, '-NoProfile', '-NonInteractive','-Command', script], env=env, text=True, capture_output=True, check=True, timeout=15)
        actual = [json.loads(line) for line in result.stdout.splitlines() if line.startswith('{')]
        self.assertEqual(len(actual), len(rows), result.stdout)
        for (line, expected), observed in zip(rows, actual): self.assertEqual(observed['modes'], expected, line)

    def test_live_color_mode_stops_only_on_explicit_negative(self):
        import os
        rows = [
            ('hevc10', 'STAT:HEVC_MAIN10=0', True, True),
            ('hevc_hdr10', 'STAT:HDR_TYPES=3;HEVC_MAIN10=1', True, True),
            ('hevc_hlg', 'STAT:HDR_TYPES=;HEVC_MAIN10=1', True, True),
            ('hevc_hdr10plus', 'STAT:HDR10PLUS_DECODE=0', True, True),
            ('hevc_hdr10plus', 'STAT:HDR10PLUS_AU=0', False, True),
            ('hevc_hdr10plus', 'STAT:HDR10PLUS_REQUESTED=0', False, True),
            ('hevc_hdr10plus', 'STAT:HDR_TYPES=4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=1', False, False),
            ('hevc_hdr10plus', 'STAT:DISPLAY_HZ=60', False, False),
            ('hevc_hdr10plus', 'STAT:HDR_TYPES=bad;HEVC_MAIN10=0;HEVC_MAIN10=1;HDR10PLUS_REQUESTED=yes', False, False),
            ('hevc_dovi_p81', 'STAT:DOVI_P81_DECODE=0', True, True),
            ('hevc_dovi_p81', 'STAT:HDR_TYPES=2', True, True),
            ('hevc', 'STAT:HEVC_MAIN10=0;HDR_TYPES=', False, False),
        ]
        script = r"""
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER, [ref]$null, [ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedHdrCapabilities','Assert-LivePhoneColorMode')},$true)) {
    . ([ScriptBlock]::Create($node.Extent.Text))
}
foreach($row in (ConvertFrom-Json $env:VRF_LIVE_CASES)) {
    $caps=Get-ReportedHdrCapabilities $row.line
    $out=@()
    foreach($checkIntent in @($false,$true)) {
        $blocked=$false
        try { Assert-LivePhoneColorMode $row.mode $caps -IntentEstablished:$checkIntent }
        catch { if (!$_.Exception.Message.StartsWith('Phone revoked support for active ')) { throw }; $blocked=$true }
        $out+=$blocked
    }
    ConvertTo-Json -Compress -InputObject $out
}
"""
        env = {**os.environ, 'VRF_LAUNCHER': str(LAUNCHER), 'VRF_LIVE_CASES': json.dumps([{'mode': mode, 'line': line} for mode, line, *_ in rows])}
        shells = dict.fromkeys(filter(None, (shutil.which('powershell'), shutil.which('pwsh'), PWSH)))
        for shell in shells:
            with self.subTest(shell=shell):
                result = subprocess.run([shell, '-NoProfile', '-NonInteractive', '-Command', script], env=env, text=True, capture_output=True, check=True, timeout=15)
                self.assertEqual([json.loads(line) for line in result.stdout.splitlines()], [[before, after] for _, _, before, after in rows])

    def test_dolby_p81_requires_display_exact_decoder_rate_and_intent(self):
        import os
        good='STAT:HDR_TYPES=1,2;DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS=120;DOVI_P81_AU=1'
        rows=[
            (good,120,120,True), (good,59.94,60,True),
            (good,120,60,False), (good,120,None,False),
            (good,121,144,False),
            (good.replace('1,2','2,3'),60,60,False),
            (good.replace('DECODE=1','DECODE=0'),60,60,False),
            (good.replace('MAX_FPS=120','MAX_FPS=59.94'),59.94,60,True),
            (good.replace('MAX_FPS=120','MAX_FPS=59.94'),60,60,False),
            (good.replace('MAX_FPS=120','MAX_FPS=60,0'),60,60,False),
            (good.replace('MAX_FPS=120','MAX_FPS=NaN'),60,60,False),
            (good+';DOVI_P81_MAX_FPS=120',60,60,False),
            (good+';DOVI_P81_DECODE=1',60,60,False),
            (good+';DOVI_P81_AU=0',60,60,False),
            (good.replace(';DOVI_P81_AU=1',''),60,60,False),
            ('STAT:HDR_TYPES=1;DV_HW_DECODE=1;DV_2160X1080_DECODE=1;HEVC_MAIN10=1',60,60,False),
        ]
        script=r"""
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER, [ref]$null, [ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedHdrCapabilities','Test-PhoneDolbyP81')},$true)) {
    . ([ScriptBlock]::Create($node.Extent.Text))
}
foreach($row in (ConvertFrom-Json $env:VRF_DOVI_CASES)) {
    $caps=Get-ReportedHdrCapabilities $row.line
    (Test-PhoneDolbyP81 $row.rate $row.hz $caps) | ConvertTo-Json -Compress
}
"""
        env={**os.environ,'VRF_LAUNCHER':str(LAUNCHER),'VRF_DOVI_CASES':json.dumps([{'line':line,'rate':rate,'hz':hz} for line,rate,hz,_ in rows])}
        result=subprocess.run([PWSH,'-NoProfile','-NonInteractive','-Command',script],env=env,text=True,capture_output=True,check=True,timeout=15)
        self.assertEqual([json.loads(line) for line in result.stdout.splitlines()], [expected for *_,expected in rows])

    def test_dolby_intent_clears_other_modes_and_requires_independent_ack(self):
        import os
        base='STAT:HDR10PLUS_AU=1;HDR10PLUS_REQUESTED='
        rows=[
            (base+'0;DOVI_P81_AU=1;DOVI_P81_REQUESTED=1',[True,False,False]),
            (base+'1;DOVI_P81_AU=1;DOVI_P81_REQUESTED=0',[False,True,False]),
            (base+'0;DOVI_P81_AU=1;DOVI_P81_REQUESTED=0',[False,False,True]),
            (base+'0;DOVI_P81_AU=0;DOVI_P81_REQUESTED=1',[False,False,False]),
            (base+'0;DOVI_P81_AU=1;DOVI_P81_REQUESTED=1;DOVI_P81_REQUESTED=0',[False,False,False]),
            (base+'0',[False,False,False]),
            (base+'1;DOVI_P81_AU=1;DOVI_P81_REQUESTED=1',[False,False,False]),
        ]
        script=r"""
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER, [ref]$null, [ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in @('Get-ReportedHdrCapabilities','Test-PhoneCodecIntentAck')},$true)) {
    . ([ScriptBlock]::Create($node.Extent.Text))
}
foreach($line in (ConvertFrom-Json $env:VRF_DOVI_ACK_CASES)) {
    $caps=Get-ReportedHdrCapabilities $line
    @((Test-PhoneCodecIntentAck hevc_dovi_p81 $caps $true $true),(Test-PhoneCodecIntentAck hevc_hdr10plus $caps $true $true),(Test-PhoneCodecIntentAck hevc $caps $true $true)) | ConvertTo-Json -Compress
}
"""
        env={**os.environ,'VRF_LAUNCHER':str(LAUNCHER),'VRF_DOVI_ACK_CASES':json.dumps([line for line,_ in rows])}
        result=subprocess.run([PWSH,'-NoProfile','-NonInteractive','-Command',script],env=env,text=True,capture_output=True,check=True,timeout=15)
        self.assertEqual([json.loads(line) for line in result.stdout.splitlines()],[expected for _,expected in rows])

    def test_only_hdr10plus_has_60_fps_ceiling(self):
        import os
        script = r"""
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER, [ref]$null, [ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Get-StreamFpsCeiling'},$true)) {
    . ([ScriptBlock]::Create($node.Extent.Text))
}
@((Get-StreamFpsCeiling hevc_hdr10plus 120 120),(Get-StreamFpsCeiling hevc_hdr10plus 48 120),(Get-StreamFpsCeiling hevc_hdr10plus 120 59.94),(Get-StreamFpsCeiling hevc_hdr10 120 120),(Get-StreamFpsCeiling hevc 120 89.9),(Get-StreamFpsCeiling hevc_hdr10plus 120 120 $true),(Get-StreamFpsCeiling hevc_hdr10plus 120 89.9 $true)) | ConvertTo-Json -Compress
"""
        env = {**os.environ, 'VRF_LAUNCHER': str(LAUNCHER)}
        result = subprocess.run([PWSH, '-NoProfile', '-NonInteractive','-Command', script], env=env, text=True, capture_output=True, check=True, timeout=15)
        self.assertEqual(json.loads(result.stdout), [60, 48, 59.94, 120, 89.9, 120, 89.9])


    def test_native_mode_accepts_any_confirmed_rate_within_source_and_display(self):
        import os
        script = r"""
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:VRF_LAUNCHER, [ref]$null, [ref]$null)
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Test-NativeStreamMode'},$true)) {
    . ([ScriptBlock]::Create($node.Extent.Text))
}
@((Test-NativeStreamMode hevc 120 120 120 $false),(Test-NativeStreamMode hevc 120 120 $null $false),(Test-NativeStreamMode hevc 120 120 144 $false),(Test-NativeStreamMode hevc 120 60 60 $false),(Test-NativeStreamMode hevc 120 59.94 59.94 $false),(Test-NativeStreamMode hevc 90 90 90 $false),(Test-NativeStreamMode h264 120 120 120 $false),(Test-NativeStreamMode hevc_hdr10 120 120 120 $false),(Test-NativeStreamMode hevc_hdr10plus 120 120 120 $false),(Test-NativeStreamMode hevc 120 120 120 $true),(Test-NativeStreamMode hevc 120 90 90 $false),(Test-NativeStreamMode hevc 120 75.5 120 $false),(Test-NativeStreamMode hevc 120 1 60 $false),(Test-NativeStreamMode hevc 120 60 59.94 $false),(Test-NativeStreamMode hevc 120 121 144 $false),(Test-NativeStreamMode hevc 120 0 60 $false),(Test-NativeStreamMode hevc 120 60 0 $false),(Test-NativeStreamMode hevc 120 60 1001 $false),(Test-NativeStreamMode h264 120 60 60 $false $true),(Test-NativeStreamMode h264 120 59.94 59.94 $false $true),(Test-NativeStreamMode h264 120 120 $null $false $true),(Test-NativeStreamMode h264 120 60 60 $true $true),(Test-NativeStreamMode h264 120 60 59.94 $false $true),(Test-NativeStreamMode hevc10 120 60 60 $false $false $true),(Test-NativeStreamMode hevc_hdr10 120 120 120 $false $false $true),(Test-NativeStreamMode hevc_hlg 120 59.94 59.94 $false $false $true),(Test-NativeStreamMode hevc_hdr10plus 120 60 60 $false $false $true),(Test-NativeStreamMode hevc_hdr10 120 60 60 $false $false $false),(Test-NativeStreamMode hevc_hlg 120 60 60 $true $false $true),(Test-NativeStreamMode hevc_hdr10plus 120 120 120 $false $false $false $true),(Test-NativeStreamMode hevc_hdr10plus 120 59.94 59.94 $false $false $false $true),(Test-NativeStreamMode hevc_hdr10plus 120 120 $null $false $false $false $true)) | ConvertTo-Json -Compress
"""
        env = {**os.environ, 'VRF_LAUNCHER': str(LAUNCHER)}
        result = subprocess.run([PWSH, '-NoProfile', '-NonInteractive','-Command', script], env=env, text=True, capture_output=True, check=True, timeout=15)
        self.assertEqual(json.loads(result.stdout), [True,False,True,True,True,False,False,False,False,False,True,True,True,False,False,False,False,False,True,True,False,False,False,True,True,True,False,False,False,True,True,False])


if __name__ == '__main__':
    unittest.main()
