"""Exercise the Android PC-owned tracking lease using real PowerShell and
a lightweight loopback socket. No Android, SteamVR, ADB or built EXEs."""
from pathlib import Path
import os
import re
import queue
import shutil
import socket
import subprocess
import tempfile
import threading
import unittest
import xml.etree.ElementTree as ET

ROOT=Path(__file__).resolve().parents[1]
PWSH=shutil.which("powershell.exe") or shutil.which("pwsh") or shutil.which("powershell")
TOKEN="0123456789abcdef0123456789abcdef"

PREAMBLE=r"""
param([string]$Launcher,[int]$Port)
$ErrorActionPreference='Stop'
$tokens=$null; $errors=$null
$ast=[System.Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$tokens,[ref]$errors)
if($errors.Count){throw $errors[0]}
foreach($node in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst]},$true)) {
    . ([scriptblock]::Create($node.Extent.Text))
}
$script:cancelled=$false
$script:sessionPowerFence=$null;$script:sessionPowerCleanup=$false
function Test-Cancelled { return $script:cancelled }
function Equal($Actual,$Expected,[string]$Why){
    if($Actual -cne $Expected){throw "$Why : expected '$Expected', got '$Actual'"}
}
"""

class ReplyPeer:
    """One exact reply per connection, recording only synthetic test tokens."""
    def __init__(self,replies):
        self.replies=list(replies)
        self.requests=[]
        self.done=threading.Event()
        self.sock=socket.socket()
        self.sock.bind(("127.0.0.1",0))
        self.sock.listen(4)
        self.sock.settimeout(.1)
        self.port=self.sock.getsockname()[1]
        self.thread=threading.Thread(target=self.serve,daemon=True)
        self.thread.start()

    def serve(self):
        while not self.done.is_set():
            try: client,_=self.sock.accept()
            except socket.timeout: continue
            except OSError: break
            with client:
                client.settimeout(.5)
                request=b""
                try:
                    while b"\n" not in request and len(request)<128:
                        part=client.recv(128)
                        if not part: break
                        request+=part
                    if not request: continue
                    self.requests.append(request)
                    if self.replies:
                        reply=self.replies.pop(0)
                        # Fragment the ACK to exercise complete-line parsing.
                        client.sendall(reply[:3]); client.sendall(reply[3:])
                except OSError: pass

    def close(self):
        self.done.set()
        self.sock.close()
        self.thread.join(1)

@unittest.skipUnless(PWSH,"PowerShell unavailable")
class PhoneTrackingLeaseTests(unittest.TestCase):
    def run_ps(self,checks,port=1):
        with tempfile.TemporaryDirectory(prefix="vrfusion pure lease ") as temp:
            path=Path(temp)/"lease.ps1"
            path.write_text(PREAMBLE+checks,encoding="utf-8-sig")
            result=subprocess.run([PWSH,"-NoProfile","-NonInteractive","-File",str(path),
                str(ROOT/"Start_VR_Session.ps1"),str(port)],
                capture_output=True,text=True,timeout=20)
            self.assertEqual(result.returncode,0,(result.stdout,result.stderr))
            return result.stdout

    @unittest.skipUnless(shutil.which("java") and shutil.which("javac"),"JVM unavailable")
    def test_actual_java_owned_video_idle_over_loopback(self):
        src=ROOT/"app_src/com/vrfusion/tracker"
        fixtures=ROOT/"tests/android"
        sources=[src/name for name in ("PcTrackingLease.java","TcpCommandLine.java","VideoSession.java","CompanionRole.java",
            "AnnexBReader.java","DolbyP81Config.java","OwnedVideoIdleQuery.java")]
        sources += [fixtures/"OwnedVideoIdleQueryTest.java",fixtures/"OwnedVideoIdleLoopback.java"]
        with tempfile.TemporaryDirectory(prefix="vrfusion-i4-lease-java-") as temp:
            out=Path(temp)/"classes";out.mkdir()
            compiled=subprocess.run([shutil.which("javac"),"--release","8","-Xlint:all,-options","-Werror",
                "-d",str(out),*map(str,sources)],capture_output=True,text=True,timeout=60)
            self.assertEqual(compiled.returncode,0,compiled.stderr)
            java=[shutil.which("java"),"-cp",str(out)]
            unit=subprocess.run(java+["com.vrfusion.tracker.OwnedVideoIdleQueryTest"],
                capture_output=True,text=True,timeout=15)
            self.assertEqual((unit.returncode,unit.stdout.strip()),(0,"OWNED_VIDEO_IDLE_QUERY_PASS"),unit.stderr)
            for scenario,expected in (("owned",r"BUSY,UNKNOWN,IDLE(?:,IDLE)*"),("owned_retry",r"BUSY,UNKNOWN,IDLE(?:,IDLE)*"),("expired",r"DENIED(?:,DENIED)*")):
                with self.subTest(scenario=scenario):
                    peer=subprocess.Popen(java+["com.vrfusion.tracker.OwnedVideoIdleLoopback",scenario],
                        stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
                    try:
                        port_line=queue.Queue(maxsize=1)
                        reader=threading.Thread(target=lambda:port_line.put(peer.stdout.readline()),daemon=True)
                        reader.start()
                        line=port_line.get(timeout=10).strip()
                        self.assertRegex(line,r"^PORT [1-9][0-9]{0,4}$")
                        port=int(line.split()[1]);self.assertLessEqual(port,65535)
                        self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef'
Confirm-PhoneTrackingLease $lease
Equal $lease.Mode 'Owned' 'actual Java lease renewal'
$probe=New-RefreshProbe '127.0.0.1' $Port
try {
    $clock=[Diagnostics.Stopwatch]::StartNew();$sample=$null
    while (!$sample -and $clock.ElapsedMilliseconds -lt 2000) {
        $sample=Poll-DisplayRefresh $probe
        if (!$sample) {Start-Sleep -Milliseconds 10}
    }
    Equal $sample.VideoIdleSupported $true 'actual Java peer status fixture'
    Observe-PhoneTrackingLeaseStatus $lease $sample
    Equal $lease.VideoIdleSupported $true 'latched support'
} finally {Close-RefreshProbe $probe}
# Keep this test independent of scheduler throughput: the PC renewal is not due.
$lease.Clock=@{ElapsedMilliseconds=1L};$lease.LastAck=1L;$lease.LastAttempt=1L
$imuSession=$null;$pcAudio=$null;$script:uiDiagnosticCode=0
$failed=$false;$idle=$false
try {$idle=Wait-OwnedVideoIdle $lease} catch {$failed=$true}
Equal $failed EXPECT_FAILED 'actual Java query verdict'
Equal $idle EXPECT_IDLE 'only exact IDLE resumes'
Equal $script:uiDiagnosticCode EXPECT_CODE 'terminal evidence'
Stop-PhoneTrackingLease $lease
""".replace("EXPECT_FAILED","$true" if scenario=="expired" else "$false")
       .replace("EXPECT_IDLE","$false" if scenario=="expired" else "$true")
       .replace("EXPECT_CODE","206" if scenario=="expired" else "0"),port)
                        stdout,stderr=peer.communicate(timeout=12)
                        self.assertEqual(peer.returncode,0,(stdout,stderr))
                        receipt=re.fullmatch(r"RESULT renew=(\d+) stop=1 owner=false observations="+expected,stdout.strip())
                        self.assertIsNotNone(receipt,stdout)
                        self.assertGreaterEqual(int(receipt.group(1)),2 if scenario=="owned_retry" else 1)
                        self.assertLessEqual(int(receipt.group(1)),16)
                    finally:
                        if peer.poll() is None:peer.kill()
                        peer.communicate(timeout=5)

    def test_typed_receipt_owns_whole_one_shot_stream_and_deadline(self):
        # In-memory ReadAsync completions exercise the actual production
        # poller in deterministic chunks and at exact clock boundaries.
        # No socket, hardware, process, or real lease is touched.
        self.run_ps(r"""
function New-ReceiptFixture([string]$Command,[string[]]$Chunks,[long]$EofAt=499,[long]$CloseAt=-1,[bool]$HoldOpen=$false) {
    $probe=New-RefreshProbe '127.0.0.1' 12345 $Command
    $clock=@{ElapsedMilliseconds=0L}
    $stream=[pscustomobject]@{Clock=$clock;Chunks=[Collections.Generic.Queue[string]]::new();EofAt=$EofAt;HoldOpen=$HoldOpen;EofCompletion=$null}
    foreach($chunk in $Chunks){$stream.Chunks.Enqueue($chunk)}
    $stream | Add-Member ScriptMethod ReadAsync {
        param([byte[]]$Buffer,[int]$Offset,[int]$Length)
        $completion=[Threading.Tasks.TaskCompletionSource[int]]::new()
        if (!$this.Chunks.Count) {
            $this.EofCompletion=$completion
            if (!$this.HoldOpen){$this.Clock.ElapsedMilliseconds=$this.EofAt;$completion.SetResult(0)}
        } else {
            $bytes=[Text.Encoding]::ASCII.GetBytes($this.Chunks.Dequeue())
            if ($bytes.Length -gt $Length){throw 'fixture bounds'}
            [Array]::Copy($bytes,0,$Buffer,$Offset,$bytes.Length)
            $completion.SetResult($bytes.Length)
        }
        return $completion.Task
    }
    $client=[pscustomobject]@{Stream=$stream;Clock=$clock;CloseAt=$CloseAt;Disposed=$false}
    $client | Add-Member ScriptMethod GetStream { return $this.Stream }
    $client | Add-Member ScriptMethod Dispose { $this.Disposed=$true;if($this.CloseAt -ge 0){$this.Clock.ElapsedMilliseconds=$this.CloseAt} }
    $probe.Clock=$clock;$probe.Client=$client;$probe.Phase='read';$probe.Deadline=500L
    $probe.Task=$stream.ReadAsync($probe.Buffer,0,$probe.Buffer.Length)
    return $probe
}
$renew='PC_RENEW 0123456789abcdef0123456789abcdef'
$stop='PC_STOP 0123456789abcdef0123456789abcdef'
$idle='PC_VIDEO_IDLE 0123456789abcdef0123456789abcdef'
$probe=New-ReceiptFixture $renew @('PC_SES',"SION:OWNED`r`n")
$client=$probe.Client
$reply=Poll-DisplayRefresh $probe
Equal $reply.SessionReply 'OWNED' 'fragmented exact receipt at 499ms'
Equal $client.Disposed $true 'one-shot socket retired'
Equal $probe.Client $null 'probe released'
foreach($case in @(
    @{Command=$renew;Chunks=@("PC_SESSION:OWNED`n","PC_SESSION:STALE`n");Field='SessionReply'},
    @{Command=$stop;Chunks=@("PC_SESSION:STOPPED`n",'garbage');Field='SessionReply'},
    @{Command=$stop;Chunks=@("PC_SESSION:STOPPED`r`r`n");Field='SessionReply'},
    @{Command=$renew;Chunks=@('PC_SESSION:OWNED');Field='SessionReply'},
    @{Command=$idle;Chunks=@("PC_VIDEO_IDLE:IDLE`n","PC_VIDEO_IDLE:BUSY`n");Field='VideoIdleReply'},
    @{Command=$idle;Chunks=@("PC_SESSION:STOPPED`n");Field='VideoIdleReply'},
    @{Command=$renew;Chunks=@("PC_VIDEO_IDLE:IDLE`n");Field='SessionReply'})) {
    $probe=New-ReceiptFixture $case.Command $case.Chunks
    $reply=Poll-DisplayRefresh $probe
    Equal $reply[$case.Field] 'INVALID' 'contradictory, malformed or wrong-family typed receipt'
    Equal $probe.Client $null 'invalid socket retired'
}
$probe=New-ReceiptFixture $idle @("PC_VIDEO_IDLE:IDLE`n")
Equal (Poll-DisplayRefresh $probe).VideoIdleReply 'IDLE' 'exact retirement EOF'
foreach($time in @(500L,501L)) {
    $probe=New-ReceiptFixture $stop @("PC_SESSION:STOPPED`n") $time
    Equal (Poll-DisplayRefresh $probe).SessionReply $null 'late EOF does not acknowledge Stop'
}
$probe=New-ReceiptFixture $renew @("PC_SESSION:OWNED`n") 499 500
Equal (Poll-DisplayRefresh $probe).SessionReply $null 'retirement crosses deadline'
$probe=New-ReceiptFixture $renew @("PC_SESSION:OWNED`n") -HoldOpen:$true
$client=$probe.Client
Equal (Poll-DisplayRefresh $probe) $null 'complete line without EOF is pending'
Equal $client.Disposed $false 'same socket remains open'
$probe.Clock.ElapsedMilliseconds=500L
$client.Stream.EofCompletion.SetResult(0)
Equal (Poll-DisplayRefresh $probe).SessionReply $null 'late EOF cannot grant owner'
$probe=New-ReceiptFixture $renew @("STAT:YAW=0;DISPLAY_HZ=60`n") -HoldOpen:$true
$reply=Poll-DisplayRefresh $probe
Equal $reply.StatusReceived $true 'ordinary legacy status remains compatible'
Equal $reply.PcLeaseAdvertised $false 'no modern marker invented'
$probe=New-ReceiptFixture 'GET_STAT' @("PC_SESSION:OWNED`n")
$reply=Poll-DisplayRefresh $probe
Equal $reply.StatusReceived $false 'ownership receipt on status is not a status'
Equal $reply.SessionReply $null 'status request cannot grant ownership'
Equal $reply.PcLeaseAdvertised $true 'modern evidence stays sticky'
""")

    def test_exact_owned_renew_and_stop_after_cancellation(self):
        peer=ReplyPeer([b"PC_SESSION:OWNED\n",b"PC_SESSION:OWNED\n",b"PC_SESSION:STOPPED\n"])
        self.addCleanup(peer.close)
        self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef'
Confirm-PhoneTrackingLease $lease
Equal $lease.Mode 'Owned' 'initial owned ACK'
$lease.Clock=@{ElapsedMilliseconds=3000L};$lease.LastAck=0L;$lease.LastAttempt=0L
Update-PhoneTrackingLease $lease
Equal $lease.LastAck 3000L 'renew ACK'
$script:cancelled=$true
Equal (Invoke-PhoneTrackingLeaseCommand $lease 'PC_RENEW') 'CANCELLED' 'stop suppresses renew'
Stop-PhoneTrackingLease $lease
""",peer.port)
        self.assertEqual(peer.requests,[f"PC_RENEW {TOKEN}\n".encode()]*2+[f"PC_STOP {TOKEN}\n".encode()])

    def test_manual_legacy_and_malformed_advertised_do_not_claim(self):
        peer=ReplyPeer([b"PC_SESSION:MANUAL\n",b"STAT:YAW=0;DISPLAY_HZ=60\n",
                        b"STAT:YAW=0;PC_SESSION_V1=1;PC_SESSION_V1=1\n",
                        b"PC_SESSION:STALE\n"])
        self.addCleanup(peer.close)
        self.run_ps(r"""
foreach($expected in @('Manual','Legacy')){
    $lease=New-PhoneTrackingLease '127.0.0.1' $Port
    Confirm-PhoneTrackingLease $lease
    Equal $lease.Mode $expected 'independent/manual classification'
    Stop-PhoneTrackingLease $lease
}
foreach($bad in @('invalid modern marker','stale lease')){
    $lease=New-PhoneTrackingLease '127.0.0.1' $Port
    $failed=$false
    try { Confirm-PhoneTrackingLease $lease } catch { $failed=$true }
    Equal $failed $true $bad
    Equal $lease.Mode 'Attempted' 'not owned after refusal'
}
""",peer.port)
        self.assertEqual(len(peer.requests),4)
        self.assertTrue(all(x.startswith(b"PC_RENEW ") for x in peer.requests))

    def test_legacy_to_modern_initial_status_requires_exact_ack_and_cleanup(self):
        legacy=b"STAT:YAW=0;DISPLAY_HZ=60\n"
        modern=b"STAT:YAW=0;DISPLAY_HZ=60;PC_SESSION_V1=1\n"
        for ack,expected in ((b"PC_SESSION:OWNED\n","Owned"),
                             (b"PC_SESSION:MANUAL\n","Manual"),
                             (b"PC_SESSION:STALE\n","Unconfirmed"),
                             (legacy,"Unconfirmed")):
            with self.subTest(ack=ack):
                peer=ReplyPeer([legacy, modern, ack, b"PC_SESSION:STALE\n"])
                self.addCleanup(peer.close)
                self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef'
Confirm-PhoneTrackingLease $lease
Equal $lease.Mode 'Legacy' 'initial legacy status'
$probe=New-RefreshProbe '127.0.0.1' $Port
try {
    $clock=[Diagnostics.Stopwatch]::StartNew();$sample=$null
    while (!$sample -and $clock.ElapsedMilliseconds -lt 2000) {
        $sample=Poll-DisplayRefresh $probe
        if (!$sample) { Start-Sleep -Milliseconds 10 }
    }
    Equal $sample.PcLeaseSupported $true 'positive modern GET_STAT'
    Observe-PhoneTrackingLeaseStatus $lease $sample -AllowInitialReconfirm
    Equal $lease.ModernAdvertised $true 'sticky modern evidence'
    Equal $lease.Mode 'Unconfirmed' 'legacy revoked before encoder'
    $failed=$false
    try { Confirm-PhoneTrackingLeaseForVideo $lease $sample } catch {$failed=$true}
    Equal $lease.Mode 'EXPECTED_MODE' 'modern re-confirm outcome'
    Equal $failed EXPECT_FAILED 'exact lease required'
} finally { Close-RefreshProbe $probe }
Stop-PhoneTrackingLease $lease
""".replace("EXPECTED_MODE", expected).replace("EXPECT_FAILED", "$true" if expected=="Unconfirmed" else "$false"),peer.port)
                want=[f"PC_RENEW {TOKEN}\n".encode(),b"GET_STAT\n",f"PC_RENEW {TOKEN}\n".encode()]
                if expected!="Manual": want.append(f"PC_STOP {TOKEN}\n".encode())
                self.assertEqual(peer.requests,want)

    def test_malformed_modern_marker_sticky_across_later_markerless_status(self):
        for marker in (b"PC_SESSION_V1", b"PC_SESSION_V1=bad", b"PC_SESSION_V1=1;PC_SESSION_V1=1"):
            with self.subTest(marker=marker):
                peer=ReplyPeer([b"STAT:YAW=0\n",b"STAT:YAW=0;"+marker+b"\n",b"STAT:YAW=0\n",b"PC_SESSION:STALE\n"])
                self.addCleanup(peer.close)
                self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef'
Confirm-PhoneTrackingLease $lease
Equal $lease.Mode 'Legacy' 'legacy status'
foreach($expected in @($true,$false)){
    $probe=New-RefreshProbe '127.0.0.1' $Port
    try {
        $clock=[Diagnostics.Stopwatch]::StartNew();$sample=$null
        while (!$sample -and $clock.ElapsedMilliseconds -lt 2000) {
            $sample=Poll-DisplayRefresh $probe
            if (!$sample) { Start-Sleep -Milliseconds 10 }
        }
        Equal $sample.PcLeaseAdvertised $expected 'malformed marker presence'
        Equal $sample.PcLeaseSupported $false 'not positive modern'
        Observe-PhoneTrackingLeaseStatus $lease $sample -AllowInitialReconfirm
    } finally { Close-RefreshProbe $probe }
}
Equal $lease.ModernAdvertised $true 'modern evidence survives later markerless STAT'
$failed=$false; try { Confirm-PhoneTrackingLeaseForVideo $lease $sample } catch {$failed=$true}
Equal $failed $true 'no legacy downgrade after modern evidence'
Equal $lease.Mode 'Unconfirmed' 'no ownership claimed'
Stop-PhoneTrackingLease $lease
""",peer.port)
                self.assertEqual(peer.requests,[f"PC_RENEW {TOKEN}\n".encode(),b"GET_STAT\n",b"GET_STAT\n",f"PC_STOP {TOKEN}\n".encode()])

    def test_active_legacy_modern_evidence_aborts_without_auto_rebind(self):
        peer=ReplyPeer([b"STAT:YAW=0\n",b"STAT:YAW=0;PC_SESSION_V1=1\n",b"PC_SESSION:STALE\n"])
        self.addCleanup(peer.close)
        self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef'
Confirm-PhoneTrackingLease $lease
$probe=New-RefreshProbe '127.0.0.1' $Port
try {
    $clock=[Diagnostics.Stopwatch]::StartNew();$sample=$null
    while (!$sample -and $clock.ElapsedMilliseconds -lt 2000) {
        $sample=Poll-DisplayRefresh $probe
        if (!$sample) { Start-Sleep -Milliseconds 10 }
    }
    $failed=$false;try { Observe-PhoneTrackingLeaseStatus $lease $sample } catch {$failed=$true}
    Equal $failed $true 'active legacy stream must stop'
    Equal $lease.Mode 'Unconfirmed' 'cleanup must use original exact token'
    Equal $lease.ModernAdvertised $true 'sticky modern evidence'
} finally { Close-RefreshProbe $probe }
Stop-PhoneTrackingLease $lease
""",peer.port)
        self.assertEqual(peer.requests,[f"PC_RENEW {TOKEN}\n".encode(),b"GET_STAT\n",f"PC_STOP {TOKEN}\n".encode()])

    def test_round2_manual_pending_video_only_preserves_independent_tracker(self):
        peer=ReplyPeer([b"PC_SESSION:PENDING\n"])
        self.addCleanup(peer.close)
        self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef'
Confirm-PhoneTrackingLease $lease
Equal $lease.Mode 'Manual' 'running manual tracker without audio is usable for video'
$lease.Clock=@{ElapsedMilliseconds=3000L};$lease.LastAck=0L;$lease.LastAttempt=0L
Update-PhoneTrackingLease $lease
Stop-PhoneTrackingLease $lease
""",peer.port)
        self.assertEqual(peer.requests,[f"PC_RENEW {TOKEN}\n".encode()])

    def test_round2_manual_pending_audio_requires_exact_offer(self):
        peer=ReplyPeer([b"PC_SESSION:PENDING\n",b"PC_SESSION:MANUAL\n",b"PC_SESSION:MANUAL\n"])
        self.addCleanup(peer.close)
        self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef';$lease.AudioRequested=$true
Confirm-PhoneTrackingLease $lease
Equal $lease.Mode 'Manual' 'explicit audio confirmed only after exact offer'
Stop-PhoneTrackingLease $lease -ReleaseAudio
""",peer.port)
        self.assertEqual(peer.requests,[f"PC_RENEW {TOKEN}\n".encode()]*2+[f"PC_STOP {TOKEN}\n".encode()])

    def test_round2_pending_audio_timeout_and_foreign_offer_fail_closed(self):
        pending=ReplyPeer([b"PC_SESSION:PENDING\n"]*100)
        self.addCleanup(pending.close)
        self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef';$lease.AudioRequested=$true
Confirm-PhoneTrackingLease $lease
Equal $lease.Mode 'Unconfirmed' 'pending audio never accepted'
""",pending.port)
        self.assertGreater(len(pending.requests),1)
        self.assertTrue(all(x==f"PC_RENEW {TOKEN}\n".encode() for x in pending.requests))
        stale=ReplyPeer([b"PC_SESSION:STALE\n",b"PC_SESSION:STALE\n"])
        self.addCleanup(stale.close)
        self.run_ps(r"""
foreach($audio in @($false,$true)){
    $lease=New-PhoneTrackingLease '127.0.0.1' $Port
    $lease.Token='0123456789abcdef0123456789abcdef';$lease.AudioRequested=$audio
    $failed=$false;try { Confirm-PhoneTrackingLease $lease } catch {$failed=$true}
    Equal $failed $true 'foreign live audio offer must not be borrowed'
    Equal $lease.Mode 'Attempted' 'stale offer must not imply manual'
}
""",stale.port)
        self.assertEqual(stale.requests,[f"PC_RENEW {TOKEN}\n".encode()]*2)

    def test_manual_tracker_audio_release_preserves_manual_owner(self):
        peer=ReplyPeer([b"PC_SESSION:MANUAL\n",b"PC_SESSION:MANUAL\n"])
        self.addCleanup(peer.close)
        self.run_ps(r"""
$lease=New-PhoneTrackingLease '127.0.0.1' $Port
$lease.Token='0123456789abcdef0123456789abcdef'
Confirm-PhoneTrackingLease $lease
Equal $lease.Mode 'Manual' 'manual tracking preserved'
Stop-PhoneTrackingLease $lease -ReleaseAudio
""",peer.port)
        self.assertEqual(peer.requests,[f"PC_RENEW {TOKEN}\n".encode(),f"PC_STOP {TOKEN}\n".encode()])

    def test_manual_audio_renewal_is_explicit_and_never_claims_tracker(self):
        self.run_ps(r"""
$script:requests=@()
$script:state='MANUAL'
function Invoke-PhoneTrackingLeaseCommand($Lease,$Verb,[int]$TimeoutMs=700,[switch]$FinishOnStop) {
    $script:requests+=@($Verb)
    return $script:state
}
$lease=New-PhoneTrackingLease '127.0.0.1' 12345
$lease.Mode='Manual';$lease.Clock=@{ElapsedMilliseconds=3000L};$lease.LastAck=0L;$lease.LastAttempt=0L
Update-PhoneTrackingLease $lease
Equal $script:requests.Count 0 'manual video-only tracker never renewed'
$lease.AudioRequested=$true
Update-PhoneTrackingLease $lease
Equal $script:requests.Count 1 'manual audio offer renewed'
Equal $lease.LastAck 3000L 'manual exact acknowledgment'
$lease.Clock.ElapsedMilliseconds=6000L;$script:state='OWNED'
$failed=$false;try { Update-PhoneTrackingLease $lease } catch [OperationCanceledException] {$failed=$true}
Equal $failed $true 'changed tracker ownership stops audio/video rather than claiming new owner'
$lease.Clock.ElapsedMilliseconds=12000L;$script:state='UNKNOWN'
$failed=$false;try { Update-PhoneTrackingLease $lease } catch [OperationCanceledException] {$failed=$true}
Equal $failed $true 'manual audio lease also expires before Android TTL'
""")

    def test_timing_loss_and_stop_outcomes(self):
        self.run_ps(r"""
$script:requests=@()
$script:state='OWNED'
function Invoke-PhoneTrackingLeaseCommand($Lease,$Verb,[int]$TimeoutMs=700,[switch]$FinishOnStop) {
    $script:requests+=@($Verb)
    return $script:state
}
$lease=New-PhoneTrackingLease '127.0.0.1' 12345
$lease.Mode='Owned';$lease.Clock=@{ElapsedMilliseconds=1000L};$lease.LastAck=0L;$lease.LastAttempt=0L
Update-PhoneTrackingLease $lease
Equal $script:requests.Count 0 'no early renewal'
$lease.Clock.ElapsedMilliseconds=2000L
Update-PhoneTrackingLease $lease
Equal $lease.LastAck 2000L 'successful heartbeat'
$script:state='UNKNOWN'
$lease.Clock.ElapsedMilliseconds=4000L
Update-PhoneTrackingLease $lease
Equal $lease.LastAck 2000L 'timeout retains confirmed heartbeat'
$lease.Clock.ElapsedMilliseconds=4250L
Update-PhoneTrackingLease $lease
Equal $script:requests.Count 2 'failed heartbeat retry throttled'
$lease.Clock.ElapsedMilliseconds=10000L
$failed=$false
try {Update-PhoneTrackingLease $lease}catch{$failed=$true}
Equal $failed $true 'stop before 15s phone expiry'
$script:state='STALE'
Stop-PhoneTrackingLease $lease
Equal $script:requests[-1] 'PC_STOP' 'stale token conditional stop only'
$script:state='UNKNOWN'
$failed=$false
try {Stop-PhoneTrackingLease $lease}catch{$failed=$true}
Equal $failed $true 'owned stop timeout is not success'
""")

    def test_phone_renewal_clock_regression_never_sends_or_accepts_old_ack(self):
        self.run_ps(r"""
$script:requests=0
function Invoke-PhoneTrackingLeaseCommand($Lease,$Verb,[int]$TimeoutMs=700,[switch]$FinishOnStop) {
    $script:requests++
    $Lease.Clock.ElapsedMilliseconds=1999L
    return 'OWNED'
}
$lease=New-PhoneTrackingLease '127.0.0.1' 12345
$lease.Mode='Owned';$lease.Clock=@{ElapsedMilliseconds=1400L};$lease.LastAck=1000L;$lease.LastAttempt=1500L
$failed=$false;try {Update-PhoneTrackingLease $lease}catch [System.OperationCanceledException] {$failed=$true}
Equal $failed $true 'regression before retry fails closed'
Equal $script:requests 0 'no command on regressed stopwatch'
$lease.Clock.ElapsedMilliseconds=2000L;$lease.LastAck=0L;$lease.LastAttempt=0L
$failed=$false;try {Update-PhoneTrackingLease $lease}catch [System.OperationCanceledException] {$failed=$true}
Equal $failed $true 'regressed ACK fails closed'
Equal $script:requests 1 'exactly one entered command'
Equal $lease.LastAck 0L 'old acknowledgement not advanced'
""")

    def test_native_capability_probes_propagate_ownership_loss(self):
        self.run_ps(r"""
function Invoke-SessionAdb { throw [System.OperationCanceledException]::new('ownership-lost-test') }
foreach($probe in @('Test-NativeH264Helper','Test-Native10BitHelper','Test-NativeHdr10PlusHelper','Test-NativeDoviHelper')){
    $failed=$false
    try { $null=& $probe 'unexecuted.exe' } catch [System.OperationCanceledException] { $failed=$true }
    Equal $failed $true "$probe failed closed on ownership loss"
}
function Invoke-SessionAdb { throw 'ordinary helper failure' }
foreach($probe in @('Test-NativeH264Helper','Test-Native10BitHelper','Test-NativeHdr10PlusHelper','Test-NativeDoviHelper')){
    Equal (& $probe 'unexecuted.exe') $false "$probe ordinary helper failure"
}
""")


class LeaseWiringTests(unittest.TestCase):
    def test_modern_evidence_observed_before_camera_or_render_cap_failure(self):
        launcher=(ROOT/"Start_VR_Session.ps1").read_text(encoding="utf-8-sig")
        # The steady-state poll may see a modern marker and a reduced display
        # size together; exact-token cleanup authority must be recorded before
        # any camera/render-cap check can throw (even when no encoder restarts).
        self.assertRegex(launcher, r"\$reply = Poll-DisplayRefresh \$refreshProbe\s+"
                         r"Observe-PhoneTrackingLeaseStatus \$phoneTrackingLease \$reply\s+"
                         r"\$cameraPathChanged=\$false")
        self.assertEqual(len(re.findall(r"\$cameraPathChanged=\$false",launcher)),1)

    def test_package_scoped_action_and_stop_before_forward_release(self):
        manifest=ET.parse(ROOT/"app_src/AndroidManifest.xml")
        ns="{http://schemas.android.com/apk/res/android}"
        service=manifest.find(".//service")
        self.assertEqual(service.get(ns+"exported"),"true")
        actions=[a.get(ns+"name") for a in service.findall("./intent-filter/action")]
        self.assertIn("com.vrfusion.tracker.PC_START",actions)
        launcher=(ROOT/"Start_VR_Session.ps1").read_text(encoding="utf-8-sig")
        self.assertIn("-a com.vrfusion.tracker.PC_START -p com.vrfusion.tracker --es extra_pc_session",launcher)
        self.assertNotIn("-a com.vrfusion.tracker.START -n com.vrfusion.tracker/.VRFusionService",launcher)
        # Final cleanup must retain the original audio-release authority even
        # after a native transport failure disarms live audio for this session.
        # Scope the check to the final owned cleanup, not e.g. a function
        # definition, comment or another loop elsewhere in the script.
        # The unique top-level finally owns the teardown. It may now
        # first revoke a pending diagnostic marker on observed cancellation.
        cleanup_starts=list(re.finditer(r"(?m)^}[ \t]*finally[ \t]*\{[ \t]*$",launcher))
        self.assertEqual(len(cleanup_starts),1)
        cleanup=launcher[cleanup_starts[0].end():]
        owned_starts=list(re.finditer(r"(?m)^    if\s*\(\s*\$owned\s*\)\s*\{",cleanup))
        self.assertEqual(len(owned_starts),1)
        cleanup=cleanup[owned_starts[0].end():]
        end=re.search(r"(?m)^[ \t]*if\s*\(\s*\$isWindowsHost\s*\)\s*\{",cleanup)
        self.assertIsNotNone(end)
        cleanup=cleanup[:end.start()]
        stop=re.search(
            r"(?m)^[ \t]*try\s*\{\s*Stop-PhoneTrackingLease\s+\$phoneTrackingLease\s+"
            r"-ReleaseAudio\s*:\s*\$audioCleanupRequested\s+-RequireOwnedAck\s*:\s*\$strictRetirement\s*\}\s*catch\s*\{",cleanup)
        forward=re.search(r"(?m)^[ \t]*foreach\s*\(\s*\$port\s+in\s+\$forwards\s*\)\s*\{",cleanup)
        remove=re.search(
            r"(?m)^[ \t]*\$reply\s*=\s*Invoke-SessionAdb\s+\$adb\s+@\(\s*'-s'\s*,\s*\$serial\s*,"
            r"\s*'forward'\s*,\s*'--remove'\s*,\s*\"tcp:\$port\"\s*\)",cleanup)
        self.assertIsNotNone(stop); self.assertIsNotNone(forward); self.assertIsNotNone(remove)
        strict=re.search(r"(?m)^\s*\$strictRetirement\s*=\s*\(\s*\$ExclusivePrimary\s+-and\s+\$imuSession\s+-and\s+\$imuSession\.Bound\s*\)",cleanup)
        idle=re.search(r"(?m)^\s*try\s*\{\s*Confirm-ExclusiveVideoRetirement\s+\$phoneTrackingLease\s*\}\s*catch",cleanup)
        unbind=re.search(r"(?m)^\s*try\s*\{\s*Stop-ImuSession\s+\$imuSession\s*\}\s*catch",cleanup)
        self.assertIsNotNone(strict); self.assertIsNotNone(idle); self.assertIsNotNone(unbind)
        self.assertLess(strict.start(),idle.start())
        self.assertLess(idle.start(),stop.start())
        self.assertLess(stop.start(),unbind.start())
        self.assertLess(unbind.start(),forward.start())
        self.assertLess(stop.start(),forward.start())
        self.assertLess(forward.start(),remove.start())
        # Cleanup intent is initialized and snapshots the explicit request only
        # once; live disarming must not overwrite it before the final stop.
        assignments=list(re.finditer(r"(?m)^[ \t]*\$audioCleanupRequested\s*=\s*([^\r\n;#]+)",launcher))
        self.assertEqual([m.group(1).strip() for m in assignments],["$false","$audioRequested"])
        disarms=list(re.finditer(r"(?m)^[ \t]*\$audioRequested\s*=\s*\$false\s*$",launcher))
        self.assertTrue(any(assignments[1].end()<m.start()<cleanup_starts[0].start() for m in disarms))
        self.assertNotIn("am force-stop com.vrfusion.tracker",launcher)
        self.assertNotIn("am stopservice --user 0 -n com.vrfusion.tracker/.VRFusionService",launcher)

if __name__=="__main__":
    unittest.main(verbosity=2)
