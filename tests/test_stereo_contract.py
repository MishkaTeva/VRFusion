#!/usr/bin/env python3
"""Check the wire geometry shared by the independent driver, launcher and client.

The native and Java tests exercise their geometry helpers; test_session_launcher
exercises the actual FFmpeg argument vector under the launcher fixture. This
small contract test catches drift between the three language boundaries.
"""
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
DRIVER = ROOT / "driver_vrfusion/src/stereo_layout.h"
ANDROID = ROOT / "app_src/com/vrfusion/tracker/StereoGeometry.java"
LAUNCHER = ROOT / "Start_VR_Session.ps1"


def source(path):
    return path.read_text(encoding="utf-8-sig")


def initializer(text, name):
    """Read exactly one named constant initializer, ignoring surrounding whitespace."""
    matches = re.findall(
        r"^\s*(?:constexpr|static final)\s+\S+\s+" + re.escape(name) + r"\s*=\s*([^;]+);",
        text, re.MULTILINE,
    )
    if len(matches) != 1:
        raise AssertionError(f"Expected exactly one {name} constant, got {len(matches)}")
    return re.sub(r"\s+", "", matches[0])


def product(expression, constants):
    """Evaluate unsigned integer factors and previously checked constant names only."""
    total = 1
    for factor in expression.split("*"):
        cast = re.fullmatch(r"std::size_t\(([A-Za-z_][A-Za-z_0-9]*)\)", factor)
        if cast:
            factor = cast.group(1)
        if factor in constants:
            total *= constants[factor]
        elif re.fullmatch(r"[0-9]+[uUlL]*", factor):
            total *= int(factor.rstrip("uUlL"))
        else:
            raise AssertionError(f"Unsupported geometry factor: {factor!r}")
    return total


def driver_geometry():
    text = source(DRIVER)
    constants = {}
    for key in ("kEyeWidth", "kEyeHeight", "kStereoWidth", "kStereoHeight", "kStereoPitch", "kStereoFrameBytes"):
        constants[key] = product(initializer(text, key), constants)
    return constants


def java_block(text, header):
    """Extract one balanced block from Java with comments and literals masked."""
    matches = list(re.finditer(header + r"\s*\{", text))
    if len(matches) != 1:
        raise AssertionError(f"Expected one block for {header}, found {len(matches)}")
    start = matches[0].end()
    depth = 1
    for pos in range(start, len(text)):
        depth += (text[pos] == "{") - (text[pos] == "}")
        if not depth:
            return re.sub(r"\s+", "", text[start:pos])
    raise AssertionError(f"Unclosed block for {header}")


class HudContractTest(unittest.TestCase):
    """Static wiring only. Android rendering and panel wear require device checks."""

    @classmethod
    def setUpClass(cls):
        text = source(ANDROID.with_name("MainActivity.java"))
        cls.java = re.sub(r'''//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*' ''',
                          " ", text, flags=re.S | re.X)
        cls.hud = cls.method("updateVRHud")

    @classmethod
    def method(cls, name):
        return java_block(cls.java, rf"\b(?:void|boolean)\s+{name}\s*\([^)]*\)")

    def test_legacy_hevc_startup_observation_is_bounded_and_diagnostic_only(self):
        worker=source(ANDROID.with_name("VideoWorker.java"))
        self.assertIn('boolean legacyHevcAu = HEVC.equals(mime) && "OMX.qcom.video.decoder.hevc".equalsIgnoreCase(codecName);',worker)
        self.assertIn("legacyHevcAu && !explicitHdrPlus ? new LegacyHevcStartupObservation(System.nanoTime()) : null",worker)
        self.assertIn("new AndroidDecoder(candidate,true,config.fps,true,false,true,null)",worker)
        self.assertEqual(worker.count("new LegacyHevcStartupObservation("),1)
        submit=java_block(worker,r"\bboolean\s+submitLegacyAu\([^)]*\)")
        self.assertEqual(submit.count("codec.dequeueInputBuffer(timeout)"),1)
        self.assertEqual(submit.count("codec.queueInputBuffer("),1)
        self.assertIn("awaitInputAdmission(admissionStarted,DIRECT_NORMAL_INPUT_NS",submit)
        self.assertIn("this::drainNow,VideoWorker.this::stopped,System::nanoTime,legacyAdmissionReceipt",submit)
        self.assertIn("legacyInputTimeout(index>=0||index==INPUT_HELD_REJECTED,observe)",submit)
        self.assertIn("inputBudgetCurrent(admissionStarted,legacyAdmissionReceipt.observedAt(),admittedAt,DIRECT_NORMAL_INPUT_NS)",submit)
        final_check="inputBudgetCurrent(admissionStarted,admittedAt,System.nanoTime(),DIRECT_NORMAL_INPUT_NS)"
        self.assertLess(submit.index(final_check),submit.index("legacyInputTimeout(true,observe)"))
        self.assertLess(submit.index("legacyInputTimeout(true,observe)"),submit.index("codec.queueInputBuffer("))
        self.assertEqual(submit.count("recoverLegacyAu(true);"),1)
        timeout=java_block(worker,r"\bboolean\s+legacyInputTimeout\([^)]*\)")
        self.assertIn("recoverLegacyAu(heldInput);",timeout)
        self.assertNotIn("queueInputBuffer(",timeout)
        session=source(ANDROID.with_name("VideoSession.java"))
        admission=java_block(session,r"\bint\s+awaitInputAdmission\([^)]*\)")
        self.assertIn("intmaxPolls=budget>DIRECT_NORMAL_INPUT_NS?32:2;",admission)
        self.assertIn("longremainingUs=(budget-(now-started))/1000L;",admission)
        self.assertIn("poll.dequeue(Math.min(10_000L,remainingUs),attempt>0)",admission)
        self.assertIn("if(!inputBudgetCurrent(started,high,now,budget))returnindex>=0?INPUT_HELD_REJECTED:-1;",admission)
        self.assertIn("if(stopped.getAsBoolean())returnindex>=0?INPUT_HELD_REJECTED:-1;",admission)
        self.assertIn("DIRECT_NORMAL_INPUT_NS=20_000_000L",re.sub(r"\s+","",session))
        fence=java_block(session,r"\bboolean\s+inputBudgetCurrent\([^)]*\)")
        self.assertIn("now>=lastObserved&&elapsed>=0&&elapsed<budget",fence)
        self.assertEqual(submit.count("auRecovery.accept(idr,parameterSets)"),1)
        self.assertLess(submit.index("auRecovery.accept(idr,parameterSets)"),submit.index("startup.begin("))
        self.assertIn("startup!=null&&startup.canBegin()",submit)
        self.assertIn("!allowed){auSkipped++;returnfalse;",submit)
        self.assertIn("observe=observe&&startup!=null&&startup.collecting();",submit)
        self.assertLess(submit.index("codec.queueInputBuffer("),submit.index("startup.queued("))
        self.assertLess(submit.index("startup.tooLarge("),submit.index("recoverLegacyAu(true);"))
        for forbidden in ("Thread.sleep(", "wait(", "codec.flush(", "codec.start(", "codec.configure("):
            self.assertNotIn(forbidden,submit)
        owner=java_block(worker,r"\bObject\s+startupOwner\(\)")
        for guard in ("!stopped()", "acceptedPeerLifetime==accepted", "peerOutput==output", "connectedPeer==peer"):
            self.assertIn(guard,owner)
        drain=java_block(worker,r"\bvoid\s+drainNow\(long\s+now\)")
        self.assertIn("startup.output(startupOwner(),outputDrain.readyFrames()>0,renderedOutputThisDrain,System.nanoTime())",drain)
        fmt=java_block(worker,r"\bvoid\s+formatChanged\(\)")
        self.assertIn("startup.format(startupOwner(),System.nanoTime())",fmt)
        report=java_block(worker,r"\bvoid\s+reportVideoSample\(\)")
        self.assertIn('Objectowner=startupOwner();startupFields=startup.finish(owner);startup=null;if(startupOwner()!=owner)startupFields="";',report)
        self.assertIn("+startupFields);",report)
        self.assertEqual(worker.count("startup.finish("),1)
        self.assertIn("startup.cancel(); startup = null;",worker)
        self.assertNotIn("LegacyHevcStartupObservation",source(ANDROID.with_name("VRFusionService.java")))

    def test_local_power_decoder_observation_is_explicit_scoped_read_only(self):
        panel = java_block(self.java, r"\bSettingsPanel\(Dialog\s+dialog\)")
        self.assertIn("readPower.setOnClickListener(v->{", panel)
        self.assertIn("observation=beginPowerDecoderObservation();", panel)
        self.assertIn("observation!=null&&powerDecoderScope==observation", panel)
        self.assertIn("observation.powerRead(sample.sampledAtMs,SystemClock.elapsedRealtime());", panel)
        allowed = self.method("powerDecoderAllowed")
        for gate in ("currentVideo(worker)", "videoResumed", "settingsPanel==this", "settingsDialog==dialog",
                     "window.getDecorView().hasWindowFocus()", "proximityInteractiveUnlocked()",
                     "renderSurface.isValid()", "!VIDEO.isQuarantined()", "!UPDATES.busy()"):
            self.assertIn(gate, allowed)
        reconciled = self.method("reconcilePowerDecoderObservation")
        self.assertIn("scope.current(now)", reconciled)
        self.assertIn("scope.observe(now)", reconciled)
        self.assertIn("s.timeouts,s.tooLarge,s.interval", reconciled)
        self.assertIn("clearPowerDecoderObservation();return;", reconciled)
        self.assertIn("reconcilePowerDecoderObservation();", self.method("refreshSwitchStates"))
        self.assertIn("panel.clearPowerDecoderObservation();", self.method("showSettingsDialog"))
        for fn in ("surfaceCreated", "surfaceChanged", "surfaceDestroyed", "stopVideoReceiver", "onPause", "onStop"):
            self.assertIn("settingsPanel.clearPowerDecoderObservation();", self.method(fn))
        worker = source(ANDROID.with_name("VideoWorker.java"))
        capture = java_block(worker, r"captureLocalDecoderObservation\(long\s+started\)")
        for gate in ("statsPeer==peer", "currentStats==window", "connectedPeer==peer.id",
                     "acceptedPeerLifetime==peer.acceptedLifetime", "peer.valid.getAsBoolean()"):
            self.assertIn(gate, capture)
        for body in (allowed, reconciled, capture):
            for write in ("startVideoReceiver(", "stopVideoReceiver(", "setRemote", "setParameters(", "send(", "applyDisplaySettings("):
                self.assertNotIn(write, body)

    def test_local_avc_readback_publishes_only_exact_retired_scope(self):
        # Static integration contract: never a native decoder, stream cache or FPS test.
        reconcile=self.method("reconcileCodecDoctor")
        self.assertIn("scope.ticket",reconcile)
        self.assertIn("scope.completion=ticket.takeCompletion(now);",reconcile)
        self.assertIn("scope.completed=scope.worker.resultFor(scope.completion,now);",reconcile)
        self.assertIn("!scope.current()",reconcile)
        self.assertIn("!scope.completion.current(ticket,now)",reconcile)
        self.assertIn("!CodecDoctorAvcFixture.SHA256.equals(result.fixtureSha256)",reconcile)
        self.assertIn("result.codecName!=null&&!result.codecName.isEmpty()",reconcile)
        self.assertIn("result.matchedFrames==CodecDoctorAvcFixture.FRAME_COUNT",reconcile)
        self.assertNotIn("resultFor(ticket.lease)",reconcile)
        clear=self.method("clearCodecDoctorView")
        self.assertIn("CODEC_DOCTOR_FLIGHT.cancel(scope.ticket);",clear)
        self.assertIn("scope.completion=null;scope.completed=null;",clear)
        worker=source(ANDROID.with_name("CodecDoctorAvcReadback.java"))
        read=java_block(worker,r"Result resultFor\(CodecDoctorDiagnosticFlight.Completion completion,long now\)")
        self.assertIn("completion.covers(owner,now)",read)
        self.assertIn("fixtureSha256=CodecDoctorAvcFixture.SHA256",worker)
        self.assertNotIn("resultFor(VideoSession.Gate.DiagnosticLease",worker)
        flight=source(ANDROID.with_name("CodecDoctorDiagnosticFlight.java"))
        self.assertIn("flight.gate.diagnosticCompletionCurrent(lease)",flight)
        gate=source(ANDROID.with_name("VideoSession.java"))
        self.assertIn("completedDiagnostic==lease&&!lease.cancelled()&&diagnosticAvailable()",gate)
        reserve=java_block(gate,r"synchronized DiagnosticLease tryReserveDiagnostic\(Requests requests,Requests.LocalStopReceipt receipt\)")
        self.assertIn("diagnostic=newDiagnosticLease(receipt);completedDiagnostic=null;",reserve)
        for forbidden in ("CodecDoctorStore", "CodecDoctorCache", "startVideoReceiver(","setFrameRate(","send("):
            self.assertNotIn(forbidden,reconcile)

    def test_surface_geometry_is_exact_selected_buffer_readback_not_negotiation(self):
        worker=source(ANDROID.with_name("VideoWorker.java"))
        output=java_block(worker,r"DecodedOutputDrain.ReleaseResult releaseSelected\(int id,boolean render,long pts,boolean enforceAge\)")
        self.assertIn("finalMediaFormatactual=codec.getOutputFormat(id);",output)
        self.assertLess(output.index("getOutputFormat(id)"),output.index("codec.releaseOutputBuffer(id,render)"))
        self.assertLess(output.index("codec.releaseOutputBuffer(id,render)"),output.index("geometry.complete("))
        self.assertIn("submittedGeometry&&currentGeometry(geometry)?size:null",output)
        readback=java_block(worker,r"DecoderSurfaceGeometry.Size submittedGeometry\(long now\)")
        self.assertIn("window.matches(output,accepted)",readback)
        self.assertIn("surfaceGeometry==window&&peerOutput==output&&acceptedPeerLifetime==accepted",readback)
        self.assertIn("isCurrentPeer(peer)&&!stopped()",readback)
        panel=self.method("updateVideoStatus")
        self.assertIn("worker.submittedGeometry(SystemClock.elapsedRealtime())",panel)
        self.assertIn("setTextIfChanged(connectionStatus,panelStatus)",panel)
        self.assertIn("setTextIfChanged(leftEyeStatus,status)",panel)
        self.assertIn("setTextIfChanged(rightEyeStatus,status)",panel)
        self.assertNotIn("H2DecoderAck",output)

    def test_local_default_display_snapshot_is_explicit_scoped_read_only(self):
        panel = java_block(self.java, r"\bSettingsPanel\(Dialog\s+dialog\)")
        self.assertIn("readPower.setOnClickListener(v->{",panel)
        self.assertIn("displayRead=beginPowerDisplayObservation();",panel)
        self.assertIn("displayRead!=null&&powerDisplayScope==displayRead",panel)
        self.assertIn("sample.display.currentAt(SystemClock.elapsedRealtime())",panel)
        allowed=self.method("powerDisplayAllowed")
        for gate in ("videoResumed","settingsPanel==this","settingsDialog==dialog","window.getDecorView().getWindowVisibility()==View.VISIBLE",
                     "window.getDecorView().hasWindowFocus()","proximityInteractiveUnlocked()","!CODEC_DOCTOR_FLIGHT.busy()"):
            self.assertIn(gate,allowed)
        self.assertIn("powerDisplayScope=null;",self.method("clearPowerDisplayObservation"))
        self.assertIn("panel.clearPowerDisplayObservation();",self.method("showSettingsDialog"))
        for fn in ("onPause","onStop","onDestroy","beginCodecDoctorReadback"):
            self.assertIn("clearPowerDisplayObservation();",self.method(fn))
        self.assertIn("previous.settingsPanel.clearPowerDisplayObservation();",self.method("makeCurrentActivity"))
        adapter=source(ANDROID.with_name("AndroidPowerDiagnostics.java"))
        read=java_block(adapter,r"\bread\(Context\s+context\)")
        self.assertIn("readLocalDisplay(context)",read)
        display=java_block(adapter,r"\breadLocalDisplay\(Context\s+context\)")
        self.assertEqual(display.count("manager.getDisplay(Display.DEFAULT_DISPLAY)"),2)
        for check in ("readSaver(power)","first.getSupportedModes()","readActiveMode(first,power,state)","last.getState()==state","readActiveMode(last,power,state)","LocalSample.observed(before,after,modes,saverBefore,saverAfter"):
            self.assertIn(check,display)
        active=java_block(adapter,r"\breadActiveMode\(Display\s+display,PowerManager\s+power,int\s+state\)")
        for check in ("display.getDisplayId()!=Display.DEFAULT_DISPLAY","display.isValid()","power.isInteractive()","Display.STATE_ON","Display.STATE_VR","localMode(display.getMode())"):
            self.assertIn(check,active)
        for body in (display,active,allowed):
            for write in ("setFrameRate(","setAttributes(","preferredDisplayModeId","registerDisplayListener(","startVideoReceiver(","send("):
                self.assertNotIn(write,body)
        self.assertNotIn("readLocalDisplay(",self.hud)
        self.assertNotIn("readLocalDisplay(",self.method("refreshSwitchStates"))

    def test_local_playback_mute_is_independent_visible_and_writer_only(self):
        panel=java_block(self.java,r"\bSettingsPanel\(Dialog\s+dialog\)")
        self.assertIn("localPlaybackMute=addSwitch(controls,R.string.ui_playback_local_mute,playbackMuteState().local,value->{",panel)
        self.assertIn("if(localPlaybackMuteAllowed()){PLAYBACK_MUTE.setLocal(value);}",panel)
        self.assertIn("refreshPlaybackMute();",self.method("refreshSwitchStates"))
        self.assertIn("if(localPlaybackGainAllowed()&&PLAYBACK_MUTE.setLocalGain(progress))saveRememberedPlaybackGain(MainActivity.this);",panel)
        self.assertIn("if(localRememberGainAllowed())setRememberPlaybackGain(MainActivity.this,value);",panel)
        remember=self.method("localRememberGainAllowed")
        for gate in ("activeMainActivity==MainActivity.this","settingsPanel==this","settingsDialog==dialog","hasWindowFocus()","proximityInteractiveUnlocked()","rememberGain.isShown()","getGlobalVisibleRect("):
            self.assertIn(gate,remember)
        load=java_block(self.java,r"\bloadPlaybackGain\(Context\s+context\)")
        self.assertIn("if(playbackGainLoaded)return;playbackGainLoaded=true;",load)
        self.assertIn("getBoolean(,false)",load)
        self.assertIn('getBoolean("remember_playback_gain",false)',source(ANDROID.with_name("MainActivity.java")))
        self.assertIn("PLAYBACK_MUTE.restoreGainOnce(rememberPlaybackGain,gain)",load)
        pref=java_block(self.java,r"\bsetRememberPlaybackGain\(Context\s+context,boolean\s+remember\)")
        self.assertIn("edit.remove()",pref)
        self.assertIn('edit.remove("remembered_playback_gain")',source(ANDROID.with_name("MainActivity.java")))
        self.assertNotIn("setLocalGain(",pref)
        self.assertNotIn("setRemote(",pref)
        service=source(ANDROID.with_name("VRFusionService.java"));self.assertIn("MainActivity.loadPlaybackGain(this);",service)
        self.assertIn("if(!fromUser)return;",panel)
        gain_allowed=self.method("localPlaybackGainAllowed")
        for gate in ("activeMainActivity==MainActivity.this","settingsPanel==this","settingsDialog==dialog","hasWindowFocus()","proximityInteractiveUnlocked()","playbackGain.isShown()","getGlobalVisibleRect("):
            self.assertIn(gate,gain_allowed)
        for forbidden in ("saveDisplaySettings(","setStreamVolume(","setVolume(","startAudioSession(","toggleLocalMic("):
            self.assertNotIn(forbidden,gain_allowed)
        self.assertIn("playbackGain.setProgress(mute.gainPercent)",self.method("refreshPlaybackMute"))
        allowed=self.method("localPlaybackMuteAllowed")
        for gate in ("videoResumed","settingsPanel==this","settingsDialog==dialog","window.getDecorView().getWindowVisibility()==View.VISIBLE",
                     "window.getDecorView().hasWindowFocus()","proximityInteractiveUnlocked()","localPlaybackMute.isShown()"):
            self.assertIn(gate,allowed)
        remote=self.method("setPhoneAudioMute")
        toggle=self.method("togglePhoneAudioMute")
        self.assertIn("PLAYBACK_MUTE.setRemote(mute);",remote)
        self.assertIn("PLAYBACK_MUTE.toggleRemote();",toggle)
        self.assertNotIn("setLocal(",remote+toggle)
        self.assertIn("playbackMuteText(playbackMuteState())",self.method("notifyPlaybackMuteState"))
        for body in (remote,toggle,allowed,self.method("notifyPlaybackMuteState")):
            for call in ("setVolume(","setStreamVolume(","startAudioSession(","toggleLocalMic(","requestPermissions(","saveDisplaySettings("):
                self.assertNotIn(call,body)
        audio=source(ANDROID.with_name("AudioDuplex.java"))
        receiver=java_block(re.sub(r"//[^\n]*","",audio),r"\brun\(\)\s*throws\s+IOException")
        self.assertLess(receiver.index("finalObjectinitialMuteEpoch=MainActivity.playbackMuteState().epoch;"),
                        receiver.index("playThread=newThread(()->playLoop(initialMuteEpoch),"))
        self.assertLess(receiver.index("playThread=newThread(()->playLoop(initialMuteEpoch),"),
                        receiver.index("playThread.start();"))
        self.assertLess(receiver.index("playThread.start();"),
                        receiver.index("AudioWire.Packetpacket=AudioWire.read(in,readHeader);"))
        self.assertLess(receiver.index("ObjectreadMuteEpoch=MainActivity.playbackMuteState().epoch;"),
                        receiver.index("AudioWire.Packetpacket=AudioWire.read(in,readHeader);"))
        # The exact sequence and strict CONTROL check now share the queue monitor.
        ingress = java_block(source(ANDROID.with_name("AudioWire.java")),
                             r"\bacceptPlaybackSequence\(int expected,int observed,long controlAt,long now\)\s*throws IOException")
        self.assertLess(ingress.index("if(observed!=expected)"), ingress.index("if(!PlaybackFadeIn.controlFresh(controlAt,now))"))
        self.assertLess(ingress.index("if(!PlaybackFadeIn.controlFresh(controlAt,now))"), ingress.index("returnexpected+1;"))
        queue_gate = 'synchronized(this){if(closed||!fresh())thrownewIOException("audiosessionexpired");'
        validation = "nextPlaybackSequence=AudioWire.acceptPlaybackSequence(nextPlaybackSequence,packet.sequence,lastControlAt,SystemClock.elapsedRealtime());"
        mute_gate = ("if(playWanted&&MainActivity.playbackMuteState().allows(readMuteEpoch)){"
                     "intdropped=playback.offerLatest(packet);PlaybackDiagnosticd=playbackDiagnostic;"
                     "if(d!=null&&diagnosticCurrent(d))d.sample.queued(SystemClock.elapsedRealtime(),packet.frames,dropped,playback.frames());notifyAll();}}")
        self.assertIn(queue_gate+validation+mute_gate,receiver)
        self.assertIn("else if(packet.type==AudioWire.PLAYBACK){packet=packet.receivedPlayback(SystemClock.elapsedRealtime());".replace(" ",""),receiver)
        self.assertIn("if(packet.type==AudioWire.CONTROL){setRemote(packet.sequence,SystemClock.elapsedRealtime());}",receiver)
        loop=java_block(audio,r"\bplayLoop\(Object\s+muteEpoch\)")
        self.assertNotIn("ObjectmuteEpoch=MainActivity.playbackMuteState().epoch;",loop)
        self.assertIn("muteEpoch!=muteState.epoch",loop)
        self.assertLess(loop.index("if(!packet.playbackFresh(SystemClock.elapsedRealtime()))"),loop.index("fade.preparePacket(packet.sequence,packet.data);"))
        guard="if(!playbackCurrent(trackEpoch,now)||!MainActivity.playbackMuteState().allows(muteEpoch)||!AudioWire.PlaybackFreshness.writeWindow(packet,startedAt,now))break;"
        self.assertLess(loop.index("longstartedAt=SystemClock.elapsedRealtime();"),loop.index(guard))
        self.assertLess(loop.index(guard),loop.index("intwritten=track.write("))
        self.assertIn("if(offset<packet.data.length&&!packet.playbackFresh(SystemClock.elapsedRealtime())){",loop)
        self.assertIn("fade.reset();discardMutedPlayback();",loop)
        self.assertIn("MainActivity.playbackMuteState().allows(muteEpoch)",loop)
        self.assertIn("lastVolume=volumeState.gain();checkedTrackVolume(track,lastVolume)",loop)
        self.assertIn("floatvolume=volumeState.gain();",loop)
        self.assertIn("if(volume!=lastVolume){checkedTrackVolume(track,volume);lastVolume=volume;}",loop)
        transition=java_block(audio,r"if\(muteEpoch!=muteState.epoch\)")
        self.assertIn("fade.reset();discardMutedPlayback();",transition)
        self.assertIn("if(trackOwner!=null){retirePlayback(trackOwner);trackOwner=null;track=null;lastVolume=-1f;}",transition)
        self.assertIn("if(!volumeState.allows(muteEpoch)||!playbackAudible(trackEpoch,muteEpoch))continue;",loop)
        self.assertIn("floatvol=muteState.gain();",loop)
        self.assertIn("track.setVolume(volume)!=AudioTrack.SUCCESS",java_block(audio,r"\bcheckedTrackVolume\([^)]*\)\s*throws IOException"))
        receipt="if(!playbackWritten(trackEpoch,muteEpoch,packet,startedAt,written/4,track)){receiptsCurrent=false;break;}"
        self.assertLess(loop.index("intwritten=track.write("),loop.index("offset+=written;"))
        self.assertLess(loop.index("offset+=written;"),loop.index(receipt))
        self.assertIn("if(receiptsCurrent&&playbackCurrent(trackEpoch)&&MainActivity.playbackMuteState().allows(muteEpoch))fade.finish();elsefade.reset();",loop)
        commit=java_block(re.sub(r"//[^\n]*","",audio),r"\bprivate synchronized boolean playbackWritten\([^)]*\)")
        self.assertLess(commit.index("!playbackCurrent(epoch,now)||!MainActivity.playbackMuteState().allows(muteEpoch)||!playbackProof.wrote(packet,startedAt,now)"),commit.index("d.sample.nativeWrite(now,frames,playback.frames());"))
        self.assertIn("playbackFailed();if(was)notifyAll();returnfalse;",commit)
        wire=source(ANDROID.with_name("AudioWire.java"))
        window=java_block(wire,r"\bstatic boolean writeWindow\([^)]*\)")
        self.assertIn("now-startedAt<WRITE_BUDGET_MS&&packet.playbackFresh(now)",window)
        wrote=java_block(wire,r"\bboolean wrote\(Packet[^)]*\)")
        self.assertLess(wrote.index("!writeWindow(packet,startedAt,now)"),wrote.index("lastWrite=now;returntrue;"))
        proof=java_block(audio,r"\bisPlaybackActive\(\)")
        self.assertIn("mute.allows(playbackMuteProofEpoch)",proof)
        self.assertNotIn("phoneAudioMuted",audio)
        service=source(ANDROID.with_name("VRFusionService.java"))
        status=java_block(service,r"\baudioStatus\(VRFusionService\s+service\)")
        self.assertIn("PlaybackMute.Snapshotmute=MainActivity.playbackMuteState();",status)
        self.assertIn("connected&&!mute.muted()&&audio.playing()",status)
        self.assertIn('";AUDIO_MUTED="+(mute.muted()?1:0)',status)

    def test_microphone_local_age_before_read_queue_and_wire(self):
        audio=source(ANDROID.with_name("AudioDuplex.java"))
        loop=java_block(audio,r"\bmicLoop\(\)")
        before="if(!fillDeadline.beforeRead(fill,SystemClock.elapsedRealtime())){if(fill>0)ageDrops.mic();fill=0;fillDeadline.reset();continue;}"
        read="intread=record.read(buffer,fill,buffer.length-fill,AudioRecord.READ_NON_BLOCKING);"
        expiry="if(!fillDeadline.fresh(SystemClock.elapsedRealtime())){if(fill>0||read>0)ageDrops.mic();fill=0;fillDeadline.reset();continue;}"
        queue="if(captureAllowed(intent)&&fillDeadline.fresh(SystemClock.elapsedRealtime())){"
        stamp="fillDeadline.stamp(newAudioWire.Packet(AudioWire.MIC,channels,AudioWire.MAX_FRAMES,0,buffer))"
        self.assertLess(loop.index(before),loop.index(read))
        self.assertLess(loop.index(read),loop.index(expiry))
        self.assertLess(loop.index(expiry),loop.index("fill+=read;"))
        self.assertLess(loop.index(queue),loop.index(stamp))
        self.assertLess(loop.index(stamp),loop.index("statusMic(channels);"))
        writer=java_block(audio,r"\bwriteLoop\(\)")
        self.assertIn("if(captureAllowed(intent)&&micChannels==packet.channels&&!micSequence.writeFresh(out,packet,writeHeader,SystemClock.elapsedRealtime()))ageDrops.mic();",writer)
        self.assertIn("finally{synchronized(this){recycleMicBuffer(packet.data);}}",writer)
        wire=java_block(source(ANDROID.with_name("AudioWire.java")),r"\bwriteFresh\([^)]*\)\s*throws IOException")
        self.assertLess(wire.index("if(!packet.micFresh(now))returnfalse;"),wire.index("writeWithSequence(out,packet,next++,headerBuf);"))

    def test_audio_age_counts_local_only_current_connection(self):
        audio=source(ANDROID.with_name("AudioDuplex.java"))
        snapshot=java_block(audio,r"\blocalAgeDrops\(\)")
        self.assertIn("AudioWire.AgeDrops.Snapshotsnapshot=c.ageDrops.snapshot();",snapshot)
        self.assertIn("fresh()&&current==c&&!c.closed&&service.ownsPlaybackDiagnostic(this)?snapshot:null",snapshot)
        service=source(ANDROID.with_name("VRFusionService.java"))
        status=java_block(service,r"\baudioStatus\(VRFusionService\s+service\)")
        self.assertNotIn("AgeDrops",status)
        self.assertNotIn("localAudioAgeDrops",status)
        local=java_block(service,r"\blocalAudioAgeDrops\(\)")
        self.assertIn("s.ownsPlaybackDiagnostic(audio)",local)
        main=source(ANDROID.with_name("MainActivity.java"))
        refresh=java_block(main,r"\brefreshPlaybackMute\(\)")
        self.assertIn("localPlaybackMuteAllowed()?VRFusionService.localAudioAgeDrops():null",refresh)
        self.assertIn("text(R.string.audio_age_counts,age.playback,age.mic)",refresh)

    def test_playback_native_owner_outlives_socket_and_exact_write_worker(self):
        # Static wiring only; real AudioTrack is not opened by these tests.
        audio=source(ANDROID.with_name("AudioDuplex.java"))
        compact=re.sub(r"\s+","",audio)
        self.assertIn("privatestaticfinalAudioWire.PlaybackOwner<AudioTrack>PLAYBACK=newAudioWire.PlaybackOwner<>(AudioDuplex::releasePlaybackTrack);",compact)
        release=java_block(audio,r"\breleasePlaybackTrack\(AudioTrack track\)")
        self.assertIn("track.setVolume(0f)!=AudioTrack.SUCCESS",release)
        self.assertLess(release.index("track.setVolume(0f)"),release.index("finally{track.release();}"))
        create=java_block(audio,r"\bcreateTrack\(AudioWire.PlaybackOwner.Lease<AudioTrack> owner,long epoch,Object muteEpoch\)")
        self.assertIn("if(!playbackAudible(epoch,muteEpoch))returnnull;returnowner.allocate(b::build);",create)
        self.assertNotIn(".release()",create)
        audible=java_block(audio,r"\bplaybackAudible\(long epoch,Object muteEpoch\)")
        self.assertEqual(audible,"returnplaybackCurrent(epoch)&&MainActivity.playbackMuteState().allows(muteEpoch);")
        loop=java_block(re.sub(r"//[^\n]*","",audio),r"\bplayLoop\(Object\s+muteEpoch\)")
        reserve_call="trackOwner=PLAYBACK.reserve(busyRetry,SystemClock::elapsedRealtime,()->playbackAudible(allocationEpoch,allocationMuteEpoch));"
        create_call="track=createTrack(trackOwner,trackEpoch,muteEpoch);"
        self.assertLess(loop.index("if(muteState.muted()){"),loop.index(reserve_call))
        self.assertIn("continue;",java_block(audio,r"if\(muteState.muted\(\)\)"))
        self.assertLess(loop.index("finalObjectallocationMuteEpoch=muteEpoch;"),loop.index(reserve_call))
        self.assertLess(loop.index(reserve_call),loop.index(create_call))
        self.assertNotIn("busyRetry.retry(",loop)
        wire=source(ANDROID.with_name("AudioWire.java"))
        reserve=java_block(wire,r"Lease<T> reserve\(BusyRetry budget,java.util.function.LongSupplier clock,java.util.function.BooleanSupplier allowed\)")
        self.assertLess(reserve.index("!allowed.getAsBoolean()||!budget.retry(clock.getAsLong())"),reserve.index("Lease<T>lease=reserveSlot(allowed);"))
        self.assertLess(reserve.index("Lease<T>lease=reserveSlot(allowed);"),reserve.index("accepted=budget.retry(clock.getAsLong())&&allowed.getAsBoolean();"))
        self.assertIn("finally{if(!accepted)lease.retire();}",reserve)
        slot=java_block(wire,r"private synchronized Lease<T> reserveSlot\(java.util.function.BooleanSupplier allowed\)")
        self.assertIn("if(uncertain||active!=null)returnnull;",slot)
        self.assertNotIn("clock",slot)
        self.assertNotIn("allowed.getAsBoolean",slot)
        allocate=java_block(wire,r"T allocate\(java.util.function.Supplier<T> factory\)")
        self.assertLess(allocate.index("if(!allowed.getAsBoolean())returnnull;"),allocate.index("resource=factory.get();"))
        self.assertLess(loop.index(create_call),loop.index("track.getState()"))
        self.assertIn(create_call+"if(!playbackAudible(trackEpoch,muteEpoch))continue;",loop)
        self.assertIn("if(!playbackAudible(trackEpoch,muteEpoch))continue;track.play();keep=playbackAudible(trackEpoch,muteEpoch);",loop)
        self.assertIn("finally{fade.reset();playbackFailed();retirePlayback(trackOwner);}",loop)
        self.assertNotIn("track.release()",loop)
        self.assertNotIn("AudioRecord",create+loop)
        close=java_block(audio,r"public synchronized void close\(\)")
        self.assertNotIn("retirePlayback",close) # socket close revokes, cannot release worker handle
        self.assertNotIn("PLAYBACK.reserve",close)

    def test_playback_queue_observation_is_explicit_local_owner_and_count_only(self):
        audio=source(ANDROID.with_name("AudioDuplex.java"))
        owner=java_block(audio,r"\bboolean\s+diagnosticCurrent\([^)]*\)")
        for gate in ("playbackDiagnostic!=d", "service.ownsPlaybackDiagnostic(AudioDuplex.this)", "current!=this", "playbackEpoch!=d.epoch", "control.remoteFlags&AudioWire.MIC_MASK", "allows(d.muteEpoch)", "!isPlaybackActive()", "retireDiagnostic()"):
            self.assertIn(gate,owner)
        begin=java_block(audio,r"\bprivate synchronized PlaybackDiagnostic beginPlaybackDiagnostic\(\)")
        self.assertIn("!isPlaybackActive()",begin)
        self.assertIn("control.remoteFlags&AudioWire.MIC_MASK",begin)
        service=source(ANDROID.with_name("VRFusionService.java"))
        self.assertEqual(java_block(service,r"\bboolean ownsPlaybackDiagnostic\([^)]*\)"),"returnactiveService==this&&isRunning&&audioDuplex==expected;")
        self.assertIn("retireDiagnostic();closed=true;",audio.replace(" ",""))
        allowed=self.method("playbackStatsAllowed")
        for gate in ("activeMainActivity==MainActivity.this", "videoResumed", "settingsPanel==this", "settingsDialog==dialog", "hasWindowFocus()", "proximityInteractiveUnlocked()", "getGlobalVisibleRect("):
            self.assertIn(gate,allowed)
        begin_ui=self.method("beginPlaybackStats")
        self.assertIn("!playbackStatsAllowed()",begin_ui)
        self.assertIn("VRFusionService.beginLocalPlaybackDiagnostic()",begin_ui)
        self.assertIn("clearPlaybackStats()",self.method("onPause"))
        self.assertIn("clearPlaybackStats()",self.method("onDestroy"))
        for forbidden in ("startAudioSession(", "toggleLocalMic(", "requestPermissions(", "setStreamVolume(", "sendToPc("):
            self.assertNotIn(forbidden,begin_ui+owner+begin)

    def test_video_divider_and_hud_are_siblings(self):
        layout = self.method("buildStereoVRUI")
        self.assertIn("surfaceView=newSurfaceView(", layout)
        self.assertIn("centerDivider=newView(", layout)
        for child in ("surfaceView", "centerDivider", "stereoContainer", "controlViewport", "videoOutputNoticeLayer"):
            self.assertEqual(re.findall(rf"(\w+)\.addView\({child}[,)]", layout), ["root"])

    def test_orbit_moves_only_info_boxes(self):
        self.assertIn(
            "applyHudOrbitOffset(hudOrbit.update(hudOrbitEnabled,isHudVisible,hudOrbitAllowed(),now));",
            self.hud,
        )
        apply_body = self.method("applyHudOrbitOffset")
        self.assertCountEqual(
            re.findall(r"(\w+)\.setTranslation([XY])\(offset\.([xy])\);", apply_body),
            [(eye + "EyeInfoBox", axis, field)
             for eye in ("left", "right") for axis, field in (("X", "x"), ("Y", "y"))],
        )
        self.assertEqual(apply_body.count("setTranslation"), 4)
        self.assertEqual(self.java.count("hudOrbit.update("), 1)
        self.assertEqual(len(re.findall(r"(?:left|right)EyeInfoBox\.setTranslation", self.java)), 4)
        reset_body = self.method("resetHudOrbit")
        self.assertIn("applyHudOrbitOffset(hudOrbit.reset(reason));", reset_body)
        allowed_body = self.method("hudOrbitAllowed")
        for guard in ("hudOrbitEnabled", "isAlive(this)", "videoResumed",
                      "hasWindowFocus()", "settingsDialog==null", "cameraDialog==null"):
            self.assertIn(guard, allowed_body)
        for body in (apply_body, reset_body, allowed_body):
            self.assertNotRegex(body, r"surfaceView|centerDivider|stereoContainer|controlViewport|"
                                      r"applyDisplaySettings|LayoutParams|StereoGeometry|[Ee]yeShift")
        self.assertIn("if(!visible)resetHudOrbit(HudOrbitPolicy.Reason.RESET_HIDDEN);",
                      self.method("setHudVisibility"))
        for name in ("surfaceCreated", "surfaceChanged", "surfaceDestroyed",
                     "startVideoReceiver", "stopVideoReceiver",
                     "onPause", "onStop", "onResume", "onDestroy"):
            self.assertRegex(self.method(name), r"resetHudOrbit\(HudOrbitPolicy\.Reason\.", name)

    def test_auto_hide_is_video_only_and_dialog_safe(self):
        hide = java_block(self.hud, r"if\(hasVideo&&settingsDialog==null&&cameraDialog==null"
                                    r"&&hudHideTime>0&&now>=hudHideTime\)")
        self.assertIn("setHudVisibility(false);", hide)
        self.assertEqual(self.hud.count("setHudVisibility(false)"), 1)
        visibility = self.method("setHudVisibility")
        self.assertCountEqual(re.findall(r"(\w+)\.setVisibility\(", visibility),
                              ["stereoContainer", "controlViewport"])
        self.assertEqual(visibility.count(".setVisibility(visible?View.VISIBLE:View.GONE)"), 2)
        for body in (hide, visibility):
            self.assertNotRegex(body, r"surfaceView|centerDivider|applyDisplaySettings|LayoutParams")

    def test_keep_screen_awake_is_window_only_and_not_idle_listener(self):
        reconcile = self.method("reconcileKeepScreenAwake")
        for part in ("isAlive(this)&&videoResumed", "getWindowVisibility()==View.VISIBLE",
                     "currentVideo(worker)", "!VIDEO.isQuarantined()", "renderSurface.isValid()",
                     "worker.hasRecentOutput(SystemClock.elapsedRealtime())", "VIDEO_REQUESTS.wanted()",
                     "VRFusionService.isServiceActive"):
            self.assertIn(part, reconcile)
        self.assertNotRegex(reconcile, r"lastPacketTime|receivingVideo|hasWindowFocus|isHudVisible|brightness|stillness")
        setter = self.method("setKeepScreenAwake")
        self.assertEqual(self.java.count("FLAG_KEEP_SCREEN_ON"), 1)
        self.assertIn("if(keep)window.addFlags(flag);elsewindow.clearFlags(flag);", setter)
        self.assertNotRegex(reconcile + setter, r"PowerManager|WakeLock|setTurnScreenOn|setShowWhenLocked|startService|postDelayed")
        for name in ("onCreate", "onPause", "onStop", "onDestroy"):
            self.assertIn("setKeepScreenAwake(false)", self.method(name), name)
        self.assertIn("previous.setKeepScreenAwake(false)", self.method("makeCurrentActivity"))
        self.assertLess(self.method("makeCurrentActivity").index("previous.setKeepScreenAwake(false)"),
                        self.method("makeCurrentActivity").index("activeMainActivity=this"))
        for name in ("updateVRHud", "onResume", "stopVideoReceiver", "videoStopHandled", "videoLocalStopAcknowledged", "explicitVideoStart"):
            self.assertIn("reconcileKeepScreenAwake()", self.method(name), name)
        focus = java_block(self.java, r"(?m)^    public void onWindowFocusChanged\s*\([^)]*\)")
        self.assertIn("reconcileKeepScreenAwake()", focus)
        manual_stop = self.method("toggleTrackingService")
        self.assertLess(manual_stop.index("VIDEO_REQUESTS.localManualStop("), manual_stop.index("stopVideoReceiver()"))
        pc_stop = self.method("pcSessionVideoStopped")
        self.assertLess(pc_stop.index("VIDEO_REQUESTS.manualStop("), pc_stop.index("stopVideoReceiver()"))

    def test_video_output_notice_local_opt_in_and_eye_layer(self):
        compact = re.sub(r"\s+", "", self.java)
        self.assertIn("privatebooleanvideoOutputNoticeEnabled;", compact)
        self.assertEqual(compact.count("videoOutputNoticeEnabled="), 1)
        self.assertIn("addSwitch(controls,R.string.video_output_notice_allow,videoOutputNoticeEnabled,value->{"
                      "clearVideoOutputNotice();videoOutputNoticeEnabled=value;});", compact)
        layout = self.method("buildStereoVRUI")
        self.assertLess(layout.index("root.addView(videoOutputNoticeLayer"), layout.index("root.addView(centerDivider"))
        layer = java_block(self.java, r"LinearLayout\s+buildVideoOutputNoticeLayer\s*\(\)")
        for required in ("for(inti=0;i<2;i++)", "eye.setClipChildren(true)", "eye.setClipToPadding(true)",
                         "layer.setClickable(false)", "layer.setFocusable(false)", "chip.setClickable(false)",
                         "chip.setFocusable(false)", "chip.setMaxLines(2)", "layer.setVisibility(View.GONE)",
                         "layer.addView(eye,newLinearLayout.LayoutParams(0,ViewGroup.LayoutParams.WRAP_CONTENT,1f))"):
            self.assertIn(required, layer)
        self.assertIn("R.string.video_output_notice", layer)
        for locale in ("values", "values-ru"):
            import xml.etree.ElementTree as ET
            strings = ET.parse(ROOT / "app_src/res" / locale / "strings.xml").getroot()
            for name in ("video_output_notice", "video_output_notice_allow", "video_output_notice_hint"):
                self.assertEqual(len(strings.findall(f"string[@name='{name}']")), 1)

    def test_video_output_notice_uses_current_owner_and_final_receipt(self):
        gate = self.method("videoOutputNoticeAllowed")
        for required in ("videoOutputNoticeEnabled", "isAlive(this)", "videoResumed", "hasWindowFocus()",
                         "!isHudVisible", "settingsDialog==null", "cameraDialog==null", "VIDEO_REQUESTS.wanted()",
                         "VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.STOP",
                         "currentVideo(worker)", "!VIDEO.isQuarantined()", "!UPDATES.busy()"):
            self.assertIn(required, gate)
        tick = self.method("updateVideoOutputNotice")
        self.assertEqual(self.hud.count("updateVideoOutputNotice();"), 1)
        self.assertEqual(tick.count("lease.observe()"), 2)
        self.assertEqual(tick.count("videoOutputNoticeAllowed(worker)"), 3)
        self.assertIn("worker.captureOutputNoticeLease()", tick)
        self.assertIn("observed.submittedAtMs,true,now<noticeUntil", tick)
        self.assertIn("verified.submittedAtMs,true,renderNow<noticeUntil", tick)
        self.assertLess(tick.index("verified=lease.observe()"), tick.index("setVideoOutputNoticeVisible(visible)"))
        self.assertIn("videoOutputNoticeLease!=lease", tick)
        for body in (gate, tick, self.method("clearVideoOutputNotice"), self.method("setVideoOutputNoticeVisible")):
            self.assertNotRegex(body, r"autoRecenterEpoch|sendUdp|saveDisplay|SharedPreferences|startService|"
                                      r"requestPermissions|setFrameRate|syncBrightness|postDelayed|noticeUntil=")
        self.assertIn("videoOutputNotice.clear()", self.method("clearVideoOutputNotice"))
        self.assertIn("videoOutputNoticeLease=null", self.method("clearVideoOutputNotice"))

    def test_video_output_notice_retires_on_observed_lifecycle(self):
        for name in ("buildStereoVRUI", "setHudVisibility", "surfaceCreated", "surfaceChanged", "surfaceDestroyed",
                     "startVideoReceiver", "stopVideoReceiver", "explicitVideoStart", "videoFormatChanged",
                     "toggleTrackingService", "showSettingsDialog", "showCameraPicker", "makeCurrentActivity",
                     "onPause", "onStop", "onDestroy"):
            self.assertIn("clearVideoOutputNotice()", self.method(name), name)
        compact = re.sub(r"\s+", "", self.java)
        focus_loss=java_block(java_block(self.java,r"(?m)^    public void onWindowFocusChanged\(boolean hasWindowFocus\)"),r"if\(!hasWindowFocus\)")
        self.assertIn("clearVideoOutputNotice();wakeStillnessDimmer();resetHudOrbit(HudOrbitPolicy.Reason.RESET_DISALLOWED);",focus_loss)
        self.assertIn("if(!readVideoDisplayInteractive()&&activeMainActivity==this)videoScreenChanged(false);",focus_loss)
        self.assertIn("activity.noticeUntil=SystemClock.elapsedRealtime()+2500;activity.clearVideoOutputNotice();", compact)
        self.assertIn("activity.stopVideoReceiver()", self.method("pcSessionVideoStopped"))
        worker = source(ANDROID.with_name("VideoWorker.java"))
        self.assertIn("acceptedPeerLifetime=new Object()", worker)
        self.assertIn("OutputLease captureOutputNoticeLease()", worker)
        self.assertIn("bound.acceptedLifetime!=accepted", worker)

    def test_alignment_is_explicit_local_and_clipped(self):
        preview = java_block(self.java, r"\bprivate\s+StereoGeometry\.Placement\s+requestedPreviewPlacement\s*\(\)")
        placement = java_block(self.java, r"\bprivate\s+StereoGeometry\.Placement\s+displayPlacement\s*\([^)]*\)")
        self.assertIn("camMode>=1&&camMode<=3?0:eyeSepX", preview)
        self.assertIn("StereoGeometry.layout(", preview)
        self.assertNotRegex(preview, r"VRFusionService|send|save|Surface|Camera")
        self.assertLess(placement.index("if(preview)returnrequestedPreviewPlacement();"),
                        placement.index("VRFusionService.freshDriverDisplay()"))
        self.assertEqual(placement.count("VRFusionService.freshDriverDisplay()"),1)
        self.assertIn("intappliedCam=applied==null?-1:applied.cameraMode;",placement)
        self.assertIn("intappliedShift=applied==null?Integer.MIN_VALUE:applied.shift;",placement)
        self.assertEqual(self.java.count("alignmentVisible = true"), 1)
        self.assertEqual(self.java.count("alignmentButton.setOnClickListener(v -> toggleAlignment())"), 1)
        self.assertEqual(self.java.count("diagram.addView(alignmentButton)"), 2)
        click = self.method("toggleAlignment")
        self.assertLess(click.index("if(!alignmentAllowed())return;"), click.index("alignmentVisible=true;"))
        self.assertIn("if(alignmentVisible){hideAlignment();return;}", click)
        draw = java_block(self.java[self.java.index("private final class CalibrationPreview"):self.java.index("private void showSettingsDialog()")],r"\bvoid\s+onDraw\s*\([^)]*\)")
        self.assertIn("panel.preview==this&&panel.reconcileAlignment()", draw)
        self.assertIn("displayPlacement(true)", draw)
        self.assertIn("if(alignment){drawAlignmentEye(canvas,p,true,unit);drawAlignmentEye(canvas,p,false,unit);}", draw)
        eye = self.method("drawAlignmentEye")
        self.assertIn("eye=left?p.leftEye:p.rightEye;", eye)
        self.assertLess(eye.index("canvas.clipRect(eye.left,eye.top,eye.right,eye.bottom)"),
                        eye.index("canvas.drawLine("))
        self.assertIn("StereoGeometry.alignmentLines(p,left)", eye)
        self.assertIn("canvas.restoreToCount(save)", eye)
        for body in (click, eye, self.method("reconcileAlignment"), self.method("hideAlignment")):
            self.assertNotRegex(body, r"sendUdp|saveDisplay|SharedPreferences|startService|requestPermissions|setFrameRate|setVisibility")

    def test_alignment_lifecycle_requires_live_idle_dialog_and_matching_layout(self):
        gate = self.method("alignmentAllowed")
        for required in ("isAlive(MainActivity.this)", "videoResumed", "settingsPanel==this",
                         "settingsDialog==dialog", "dialog.isShowing()", "window.getDecorView().hasWindowFocus()",
                         "preview.isShown()", "!VRFusionService.trackingBusy()", "!=ButtonAction.STOPPING",
                         "worker==null||worker.connectedPeer==0", "rootLayout.getWidth()>0",
                         "preview.getWidth()>dp(16)", "renderSurface.isValid()"):
            self.assertIn(required, gate)
        reconcile = self.method("reconcileAlignment")
        for required in ("!allowed", "renderSurface!=alignmentSurface", "videoHolder!=alignmentHolder",
                         "rootLayout.getWidth()!=alignmentRootWidth", "rootLayout.getHeight()!=alignmentRootHeight",
                         "preview.getWidth()!=alignmentPreviewWidth", "preview.getHeight()!=alignmentPreviewHeight",
                         "hideAlignment();"):
            self.assertIn(required, reconcile)
        self.assertIn("settingsPanel.reconcileAlignment()", self.hud)
        for name in ("onPause", "onDestroy", "surfaceCreated", "surfaceChanged", "surfaceDestroyed",
                     "startVideoReceiver", "stopVideoReceiver", "explicitVideoStart", "videoFormatChanged",
                     "videoCodecChanged", "makeCurrentActivity", "toggleTrackingService", "buildStereoVRUI"):
            self.assertIn("clearAlignmentSchematic()", self.method(name), name)
        self.assertIn("clearOwnAlignment()", java_block(self.java[self.java.index("private final class CalibrationPreview"):self.java.index("private void showSettingsDialog()")],r"\bvoid\s+onSizeChanged\s*\([^)]*\)"))
        preview = java_block(self.java, r"class\s+CalibrationPreview\s+extends\s+View")
        self.assertIn("if(!hasWindowFocus)clearOwnAlignment();", preview)
        dialog = self.method("showSettingsDialog")
        self.assertIn("dialog.setOnDismissListener(d->{panel.clearCodecAdvertisementView();panel.clearCodecDoctorView();panel.clearCalibrationPreviews();", dialog)
        self.assertIn("panel.clearCalibrationPreviews();view.setPadding(l,t,r,b);", dialog)
        self.assertIn("hideAlignment();hideFocusChart();", self.method("clearVisualCalibrationPreviews"))
        self.assertIn("clearVisualCalibrationPreviews();closeRecipe(true);",self.method("clearCalibrationPreviews"))
        self.assertIn("alignmentVisible=false;", self.method("hideAlignment"))

    def test_full_alignment_exact_window_local_lease_and_retirement(self):
        gate=self.method("fullAlignmentAllowed")
        for required in ("Looper.getMainLooper()","settingsPanel==this","settingsDialog==dialog","window.getDecorView().hasWindowFocus()","proximityInteractiveUnlocked()","!UPDATES.busy()","h2SurfaceFence==null","!VIDEO.isQuarantined()","!VRFusionService.trackingBusy()","==ButtonAction.START","worker==null||(currentVideo(worker)&&worker.connectedPeer==0)","renderSurface.isValid()"):
            self.assertIn(required,gate)
        scope=java_block(self.java,r"\bFullPanelAlignmentSession\.Scope\s+fullAlignmentScope\s*\([^)]*\)")
        for required in ("rootLayout.getLocationOnScreen(origin)","renderSurface,videoHolder,rootLayout.getWidth(),rootLayout.getHeight()","videoSize.width,videoSize.height,eyeScale,eyeOffsetY,dividerWidth,eyeSepX,camMode"):
            self.assertIn(required,scope)
        start=self.method("openFullAlignment")
        for required in ("!fullAlignmentButton.isShown()","window.findViewById(android.R.id.content)","!windowMatches(host,scope)","fullAlignment.open(scope,fullAlignmentAllowed(),SystemClock.elapsedRealtime())","underlay.setVisibility(View.INVISIBLE)","frame.addView(v,","v.postDelayed(()->closeFullAlignment(v,false),FullPanelAlignmentSession.LIMIT_MS)"):
            self.assertIn(required,start)
        self.assertIn("visible.width()==view.getWidth()&&visible.height()==view.getHeight()",self.method("windowMatches"))
        self.assertIn("fullAlignment.current(v.ticket,fullAlignmentScope(),",self.method("fullAlignmentCurrent"))
        self.assertIn("windowMatches(v,v.ticket.scope)",self.method("fullAlignmentCurrent"))
        end=self.method("closeFullAlignment")
        for required in ("fullAlignmentView!=v","fullAlignment.close(v.ticket)","setVisibility(fullAlignmentPriorVisibility)","removeView(v)"):
            self.assertIn(required,end)
        self.assertIn("closeFullAlignment(fullAlignmentView,false)",self.method("clearVisualCalibrationPreviews"))
        self.assertIn("reconcileFullAlignment();",self.method("refreshSwitchStates"))
        view=java_block(self.java,r"class\s+FullAlignmentView\s+extends\s+View")
        self.assertIn("if(!fullAlignmentCurrent(this))",view)
        self.assertIn("if(!focused&&fullAlignmentView==this)closeFullAlignment(this,false)",view)
        self.assertIn("setOnClickListener(v->closeFullAlignment(this,false))",view)
        for body in (gate,scope,start,end,view):
            self.assertNotRegex(body,r"sendUdp|saveDisplay|SharedPreferences|startService|requestPermissions|setFrameRate|KEEP_SCREEN_ON")
        renderer=source(ANDROID.with_name("FullPanelAlignmentRenderer.java"))
        self.assertIn("StereoGeometry.alignmentLines(placement,true)",renderer)
        self.assertIn("c.clipRect(rect.left,rect.top,rect.right,rect.bottom)",renderer)
        self.assertNotRegex(renderer,r"Bitmap|SurfaceTexture|MediaCodec|Camera")
        for locale in ("values","values-ru"):
            strings=source(ROOT/"app_src"/"res"/locale/"strings.xml")
            for key in ("full_alignment_open","full_alignment_hint","full_alignment_description","full_alignment_unavailable"):
                self.assertIn('name="'+key+'"', strings)

    def test_portable_recipe_android_writes_only_four_explicit_local_fields(self):
        start=self.method("openRecipe")
        for required in ("!fullAlignmentAllowed()","recipeOpen.getGlobalVisibleRect(","recipeSession.open(this,fullAlignmentScope(),localOptics(),fullAlignmentAllowed(),SystemClock.elapsedRealtime())"):
            self.assertIn(required,start)
        review=self.method("reviewRecipe")
        self.assertIn("recipeSession.prepare(recipeTicket,this,fullAlignmentScope(),localOptics(),fullAlignmentAllowed(),SystemClock.elapsedRealtime(),recipeInput.getText().toString())",review)
        self.assertIn("clearRecipeInput();recipeInput.setVisibility(View.GONE)",review)
        apply=self.method("applyRecipe")
        self.assertIn("recipeSession.consume(recipeResult,this,fullAlignmentScope(),localOptics(),fullAlignmentAllowed(),SystemClock.elapsedRealtime())",apply)
        self.assertIn("if(v==null||!fullAlignmentAllowed())",apply)
        self.assertIn("eyeScale=v.scale/100f;eyeOffsetY=v.vertical;dividerWidth=v.divider;uiScale=v.hud/100f;",apply)
        self.assertIn("applyDisplaySettings();refresh();",apply)
        raw=source(ANDROID.with_name("MainActivity.java"));raw_apply=java_block(raw,r"\bvoid\s+applyRecipe\s*\([^)]*\)")
        self.assertEqual(set(re.findall(r'\.put(?:Float|Int)\("([^""]+)"',raw_apply)),{"eye_scale","eye_offset_y","divider_width","ui_scale"})
        self.assertNotRegex(apply,r"sendUdp|sendRenderScale|setFrameRate|saveDisplaySettings|flipYaw180=|invertRoll=|eyeSepX=|linkRenderScale=")
        self.assertIn("closeRecipe(true)",self.method("clearCalibrationPreviews"))
        self.assertIn("reconcileRecipe();",self.method("refreshSwitchStates"))
        self.assertIn("recipeInput.setSaveEnabled(false)",raw)
        self.assertIn("recipeInput.setSingleLine(true)",raw)
        self.assertIn("IME_ACTION_DONE|android.view.inputmethod.EditorInfo.IME_FLAG_NO_EXTRACT_UI",raw)
        self.assertIn("IME_FLAG_NO_FULLSCREEN",raw)
        self.assertIn("event.getAction()!=android.view.KeyEvent.ACTION_UP",raw)
        editor=raw[raw.index("recipeInput.setOnEditorActionListener"):raw.index("recipeUndo=createStyledButton")]
        self.assertIn("recipeCurrent())reviewRecipe()",editor)
        self.assertIn("event.getRepeatCount()!=0",editor)
        self.assertNotIn("applyRecipe()",editor)
        self.assertNotIn("putFloat(",editor)
        self.assertIn("hideRecipeKeyboard();clearRecipeInput()",review)
        hide=self.method("hideRecipeKeyboard")
        self.assertIn("recipeInput.getWindowToken()",hide)
        self.assertIn("hideSoftInputFromWindow",hide)
        self.assertIn("hideRecipeKeyboard();clearRecipeInput()",self.method("closeRecipe"))
        self.assertIn("recipeInput.setFilters",raw)
        parser=source(ANDROID.with_name("PortableOpticsRecipe.java"));pc=source(ROOT/"vrfusion_ui/src/profile_recipe.rs")
        self.assertIn('PREFIX="VRFUSION-OPTICS-1:"',parser);self.assertIn('PREFIX:&str="VRFUSION-OPTICS-1:"',pc)
        self.assertIn("MAX_BYTES=96",parser);self.assertIn("MAX_BYTES:usize=96",pc)
        self.assertIn("new Local(values[2],values[3],values[4],values[6])",parser)
        self.assertIn("Integer.toString(v).equals(token)",parser)
        self.assertIn('LOCAL_PREFIX="VRFUSION-DISPLAY-1:"',parser)
        self.assertIn('LOCAL_PREFIX:&str="VRFUSION-DISPLAY-1:"',pc)
        copy=self.method("copyLocalRecipe")
        for required in ("recipeTicket!=null","!fullAlignmentAllowed()","recipeCopy.getGlobalVisibleRect(","PortableOpticsRecipe.encodeLocal(localOptics())","clipboard.setPrimaryClip("):
            self.assertIn(required,copy)
        self.assertNotRegex(copy,r"getPrimaryClip|SharedPreferences|sendUdp|saveDisplay|applyDisplaySettings|startService")
        self.assertIn("recipeCopy.setOnClickListener(v->copyLocalRecipe())",raw)
        self.assertIn("recipeUndo.setOnClickListener(v->undoRecipe())",raw)
        undo=self.method("undoRecipe")
        for required in ("recipeTicket==null","fullAlignmentAllowed()","recipeUndo.getGlobalVisibleRect(","recipeRollback.consume(this,fullAlignmentScope(),rawRecipeState(),allowed,SystemClock.elapsedRealtime())","clearRecipeRollback()"):
            self.assertIn(required,undo)
        self.assertLess(undo.index("recipeRollback.consume("),undo.index("getSharedPreferences("))
        raw_undo=java_block(raw,r"\bvoid\s+undoRecipe\s*\([^)]*\)")
        self.assertEqual(set(re.findall(r'\.put(?:Float|Int)\("([^""]+)"',raw_undo)),{"eye_scale","eye_offset_y","divider_width","ui_scale"})
        self.assertNotRegex(undo,r"sendUdp|sendRenderScale|setFrameRate|saveDisplaySettings|flipYaw180=|invertRoll=|eyeSepX=|linkRenderScale=")
        self.assertIn("recipeRollback.arm(this,fullAlignmentScope(),before,rawRecipeState(),fullAlignmentAllowed(),SystemClock.elapsedRealtime())",apply)
        self.assertIn("clearRecipeRollback()",start)
        self.assertIn("clearRecipeRollback()",self.method("closeRecipe"))
        for locale in ("values","values-ru"):
            strings=source(ROOT/"app_src"/"res"/locale/"strings.xml")
            for key in ("portable_optics_open","portable_optics_hint","portable_optics_compare","portable_optics_applied","portable_optics_copy","portable_optics_copied","portable_optics_undo","portable_optics_undone","portable_optics_undo_expired"):
                self.assertIn('name="'+key+'"', strings)

    def test_focus_chart_is_local_idle_schematic_and_hold_only(self):
        gate=self.method("focusChartAllowed")
        for required in ("alignmentAllowed()","proximityInteractiveUnlocked()","cameraDialog==null",
                         "!UPDATES.busy()","preview.getGlobalVisibleRect(visible)"):
            self.assertIn(required,gate)
        toggle=self.method("toggleFocusChart")
        self.assertLess(toggle.index("if(!focusChartAllowed())return;"),
                        toggle.index("focusChart.show(focusChartAllowed(),SystemClock.elapsedRealtime())"))
        touch=self.method("handleFocusChartTouch")
        self.assertIn("focusChart.press(event.getPointerId(0),panel.focusChartAllowed(),SystemClock.elapsedRealtime())",touch)
        for required in ("MotionEvent.ACTION_CANCEL","MotionEvent.ACTION_UP","MotionEvent.ACTION_POINTER_DOWN",
                         "MotionEvent.ACTION_POINTER_UP","focusChart.release()"):
            self.assertIn(required,touch)
        draw=java_block(self.java[self.java.index("private final class CalibrationPreview"):self.java.index("private void showSettingsDialog()")],r"\bvoid\s+onDraw\s*\([^)]*\)")
        self.assertLess(draw.index("focusRenderer.draw("),draw.index("displayPlacement(true)"))
        for body in (gate,toggle,touch,self.method("hideFocusChart")):
            self.assertNotRegex(body,r"sendUdp|saveDisplay|SharedPreferences|startService|requestPermissions|setFrameRate|setVisibility")
        self.assertIn("settingsPanel.clearCalibrationPreviews()",self.method("clearAlignmentSchematic"))
        renderer=source(ANDROID.with_name("FocusChartRenderer.java"))
        self.assertEqual(renderer.count("Bitmap.createBitmap("),1)
        self.assertIn("canvas.clipRect(x,top,x+side,top+side)",renderer)
        self.assertIn("side/FocusChartSession.cropSide(state)",renderer)
        for locale in ("values","values-ru"):
            strings=source(ROOT/"app_src"/"res"/locale/"strings.xml")
            for key in ("focus_chart_show","focus_chart_hide","focus_chart_description","focus_chart_hint"):
                self.assertIn(f'name="{key}"',strings)

    def test_proximity_explicit_local_scope_and_advisory_only(self):
        compact = re.sub(r"\s+", "", self.java)
        self.assertEqual(compact.count("proximityRead.setOnClickListener(v->beginProximity());"), 1)
        self.assertEqual(compact.count("localProximityProbe.start(scope)"), 1)
        self.assertEqual(compact.count("localProximityProbe=AndroidProximitySensors.create(manager);"), 1)
        begin = self.method("beginProximity")
        self.assertLess(begin.index("if(!proximityAllowed()"), begin.index("localProximityProbe.start(scope)"))
        self.assertLess(begin.index("proximityScope=scope;"), begin.index("localProximityProbe.start(scope)"))
        gate = self.method("proximityAllowed")
        for required in ("isAlive(MainActivity.this)", "videoResumed", "settingsPanel==this",
                         "settingsDialog==dialog", "dialog.isShowing()", "window.getDecorView().getWindowVisibility()==View.VISIBLE",
                         "window.getDecorView().hasWindowFocus()", "proximityRead.isShown()",
                         "proximityInteractiveUnlocked()", "!VRFusionService.trackingBusy()",
                         "VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START",
                         "(worker==null||worker.connectedPeer==0)", "!VIDEO.isQuarantined()", "!UPDATES.busy()",
                         "!gyroRestCollecting"):
            self.assertIn(required, gate)
        scope = java_block(self.java, r"private\s+final\s+class\s+ProximityScope\s+implements\s+LocalProximityProbe\.Scope")
        for required in ("proximityScope==this", "proximityAllowed()", "worker==videoWorker",
                         "holder==videoHolder", "surface==renderSurface"):
            self.assertIn(required, scope)
        self.assertIn("power.isInteractive()", self.method("proximityInteractiveUnlocked"))
        self.assertIn("!keyguard.isKeyguardLocked()", self.method("proximityInteractiveUnlocked"))
        cancel = self.method("cancelLocalProximityDiagnostic")
        self.assertLess(cancel.index("settingsPanel.clearProximityView()"), cancel.index("localProximityProbe.cancel()"))
        clear = self.method("clearProximityView")
        self.assertIn("proximityScope=null;", clear)
        reconcile = self.method("reconcileProximity")
        self.assertIn("localProximityProbe.reading()", reconcile)
        self.assertIn("reading.state==LocalProximityProbe.State.UNKNOWN", reconcile)
        self.assertIn("reading.ageNs/1_000_000L", reconcile)
        self.assertIn("!localProximityProbe.running()", reconcile)
        self.assertIn("settingsPanel.reconcileProximity()", self.hud)
        self.assertIn("reconcileProximity()", self.method("refreshSwitchStates"))
        for body in (begin, gate, scope, clear, cancel, reconcile, self.method("proximityInteractiveUnlocked")):
            self.assertNotRegex(body, r"sendUdp|sendTcp|SharedPreferences|requestPermissions|WakeLock|"
                                      r"setKeepScreenAwake|setBrightness|setTurnScreenOn|startService|"
                                      r"setMic|setDim|requestRecenter|postDelayed")
        for name in ("onPause", "onStop", "onDestroy", "makeCurrentActivity", "buildStereoVRUI",
                     "surfaceCreated", "surfaceChanged", "surfaceDestroyed", "startVideoReceiver",
                     "stopVideoReceiver", "explicitVideoStart", "videoFormatChanged", "videoCodecChanged",
                     "toggleTrackingService", "manualRecenter", "resetDisplayDefaults",
                     "showSettingsDialog", "showCameraPicker", "openAvailableUpdate", "presentUpdateState"):
            self.assertIn("cancelLocalProximityDiagnostic()", self.method(name), name)
        previous=self.method("makeCurrentActivity")
        self.assertLess(previous.index("previous.cancelLocalProximityDiagnostic()"),previous.index("activeMainActivity=this"))
        dialog=self.method("showSettingsDialog")
        self.assertIn("if(!hasFocus&&settingsDialog==dialog&&settingsPanel==panel)cancelLocalProximityDiagnostic();",dialog)
        self.assertIn("if(settingsDialog==dialog&&settingsPanel==panel)cancelLocalProximityDiagnostic();elsepanel.clearProximityView();",dialog)
        self.assertIn("settingsPanel.proximityScope!=null)cancelLocalProximityDiagnostic()",self.hud)
        self.assertIn("settingsPanel.proximityScope!=null)cancelLocalProximityDiagnostic()",self.method("updateVideoStatus"))

        adapter=source(ANDROID.with_name("AndroidProximitySensors.java"))
        adapter=re.sub(r"\s+","",adapter)
        self.assertIn("getDefaultSensor(Sensor.TYPE_PROXIMITY,false)",adapter)
        self.assertIn("getDefaultSensor(Sensor.TYPE_PROXIMITY)",adapter)
        self.assertIn("sensor.getReportingMode()!=Sensor.REPORTING_MODE_ON_CHANGE",adapter)
        self.assertIn("event.sensor!=sensor||event.sensor.getType()!=Sensor.TYPE_PROXIMITY",adapter)
        self.assertIn("target.sample(event.timestamp,distance,maxRange)",adapter)
        self.assertIn("manager.registerListener(current,sensor,SensorManager.SENSOR_DELAY_NORMAL,handler)",adapter)
        self.assertIn("manager.unregisterListener(owned)",adapter)
        self.assertIn("PROCESS_GATE.release(target,retired)",adapter)
        self.assertNotRegex(adapter,r"SharedPreferences|Socket|sendUdp|WakeLock|setScreen|setBrightness|startService|Log\.")
        probe=source(ANDROID.with_name("LocalProximityProbe.java"))
        self.assertNotRegex(probe,r"(?m)^import android\.|SharedPreferences|Socket|sendUdp|WakeLock|startService")
        for locale in ("values","values-ru"):
            messages=source(ROOT/"app_src"/"res"/locale/"strings.xml")
            for key in ("title","hint","read","cancel","idle","unknown","near","far"):
                self.assertEqual(messages.count('name="proximity_'+key+'"'),1)
            self.assertIn("%1$d",messages)

    def test_gyro_rest_explicit_local_scope_and_advisory_only(self):
        compact = re.sub(r"\s+", "", self.java)
        self.assertEqual(compact.count("gyroRestButton.setOnClickListener(v->beginGyroRest());"), 1)
        self.assertEqual(compact.count("gyroRestProbe.start(scope,"), 1)
        self.assertEqual(compact.count("gyroRestProbe=AndroidGyroRestSensors.create(manager);"), 1)
        self.assertNotIn("gyroRestProbe=null", compact)
        begin = self.method("beginGyroRest")
        self.assertLess(begin.index("if(!gyroRestAllowed()"), begin.index("gyroRestProbe.start(scope,"))
        self.assertLess(begin.index("gyroRestScope=scope;"), begin.index("gyroRestProbe.start(scope,"))
        self.assertIn("if(gyroRestProbe==null)", begin)
        self.assertIn("if(!scope.current())return;", begin)
        self.assertIn("gyroRestReport.setText(formatGyroRest(completion));", begin)
        self.assertIn("if(gyroRestScope!=scope)return;", begin)
        self.assertIn("if(!scope.current()){cancelGyroRestDiagnostic();return;}", begin)
        gate = self.method("gyroRestAllowed")
        for required in ("isAlive(MainActivity.this)", "videoResumed", "settingsPanel==this",
                         "settingsDialog==dialog", "dialog.isShowing()", "window.getDecorView().hasWindowFocus()",
                         "gyroRestButton.isShown()", "!VRFusionService.trackingBusy()",
                         "==ButtonAction.START", "worker==null||worker.connectedPeer==0", "!VIDEO.isQuarantined()", "!UPDATES.busy()"):
            self.assertIn(required, gate)
        for unnecessary in ("getTrackingDestination", "renderSurface.isValid", "preview.isShown", "getWidth()"):
            self.assertNotIn(unnecessary, gate)
        scope = java_block(self.java, r"private\s+final\s+class\s+GyroRestScope\s+implements\s+AndroidGyroRestProbe\.Scope")
        for required in ("gyroRestScope==this", "gyroRestAllowed()", "worker==videoWorker",
                         "holder==videoHolder", "surface==renderSurface"):
            self.assertIn(required, scope)
        report = java_block(self.java, r"\bString\s+formatGyroRest\s*\([^)]*\)")
        for field in ("meanX", "meanY", "meanZ", "gyroMeanNorm", "gyroRms", "accelRms", "elapsedNs", "pairCount"):
            self.assertIn("result." + field, report)
        self.assertIn("caseMOTION:", report)
        self.assertIn("R.string.gyro_rest_unknown", report)
        for body in (begin, gate, scope, report, self.method("reconcileGyroRest"),
                     self.method("clearGyroRestView"), self.method("cancelGyroRestDiagnostic")):
            self.assertNotRegex(body, r"startService|startForegroundService|sendUdp|saveDisplay|SharedPreferences|"
                                      r"requestPermissions|requestRecenter|registerListener|setSensorRate|startActivity|setFrameRate")

    def test_gyro_rest_lifecycle_retires_before_existing_actions(self):
        cancel = self.method("cancelGyroRestDiagnostic")
        self.assertLess(cancel.index("settingsPanel.clearGyroRestView()"), cancel.index("gyroRestProbe.cancel()"))
        clear = self.method("clearGyroRestView")
        self.assertIn("gyroRestScope=null;", clear)
        self.assertIn("gyroRestCollecting=false;", clear)
        self.assertIn("gyroRestReport.setText(text(R.string.gyro_rest_idle))", clear)
        reconcile = self.method("reconcileGyroRest")
        self.assertIn("!gyroRestScope.current()", reconcile)
        self.assertIn("!gyroRestProbe.running()", reconcile)
        self.assertIn("cancelGyroRestDiagnostic()", reconcile)
        self.assertIn("settingsPanel.reconcileGyroRest()", self.hud)
        self.assertIn("(activePeer!=0||trackingEpoch!=null)&&settingsPanel!=null&&(settingsPanel.gyroRestScope!=null||settingsPanel.magneticScope!=null))cancelGyroRestDiagnostic()", self.hud)
        self.assertIn("(connected||quarantined)&&settingsPanel!=null&&(settingsPanel.gyroRestScope!=null||settingsPanel.magneticScope!=null))cancelGyroRestDiagnostic()", self.method("updateVideoStatus"))
        self.assertIn("startButtonAction!=ButtonAction.START&&settingsPanel!=null&&(settingsPanel.gyroRestScope!=null||settingsPanel.magneticScope!=null))cancelGyroRestDiagnostic()", self.method("updateStartButton"))
        self.assertIn("reconcileGyroRest()", self.method("refreshSwitchStates"))
        for name in ("onPause", "onStop", "onDestroy", "makeCurrentActivity", "buildStereoVRUI",
                     "surfaceCreated", "surfaceChanged", "surfaceDestroyed", "startVideoReceiver",
                     "stopVideoReceiver", "explicitVideoStart", "videoFormatChanged", "videoCodecChanged",
                     "toggleTrackingService", "manualRecenter", "resetDisplayDefaults",
                     "showSettingsDialog", "openAvailableUpdate", "presentUpdateState"):
            self.assertIn("cancelGyroRestDiagnostic()", self.method(name), name)
        tracking = self.method("toggleTrackingService")
        self.assertLess(tracking.index("cancelGyroRestDiagnostic()"), tracking.index("dispatchTrackingIntent(intent)"))
        start_video = self.method("startVideoReceiver")
        self.assertLess(start_video.index("cancelGyroRestDiagnostic()"), start_video.index("newVideoWorker("))
        previous = self.method("makeCurrentActivity")
        self.assertLess(previous.index("previous.cancelGyroRestDiagnostic()"), previous.index("activeMainActivity=this"))
        dialog = self.method("showSettingsDialog")
        self.assertIn("if(!hasFocus&&settingsDialog==dialog&&settingsPanel==panel){cancelLocalCodecAdvertisement();cancelGyroRestDiagnostic();}", dialog)
        self.assertIn("if(settingsDialog==dialog){if(settingsPanel==panel)cancelGyroRestDiagnostic();else{panel.clearGyroRestView();panel.clearMagneticView();}settingsDialog=null;settingsPanel=null;}", dialog)
        self.assertIn("removeOnWindowFocusChangeListener(gyroFocus)", dialog)

    def test_imu_priority_is_one_shot_local_only_and_retires_marked_socket(self):
        toggle=self.method("toggleTrackingService")
        self.assertIn("ImuTrafficPriority.LOCAL_CONSENT.issue(imuPriorityOwner,destination,SystemClock.elapsedRealtime())",toggle)
        self.assertIn("if(priorityTicket!=null)intent.putExtra(VRFusionService.EXTRA_IMU_PRIORITY,priorityTicket)",toggle)
        self.assertIn("if(!dispatched)cancelImuPriorityConsent()",toggle)
        self.assertIn("cancelImuPriorityConsent()",self.method("onPause"))
        self.assertIn("cancelImuPriorityConsent()",self.method("onStop"))
        self.assertIn("cancelImuPriorityConsent()",self.method("onDestroy"))
        self.assertIn("cancelImuPriorityConsent()",self.method("buildStereoVRUI"))
        self.assertIn("cancelImuPriorityConsent()",self.method("videoScreenChanged"))
        gate=self.method("imuPriorityArmAllowed")
        for required in ("videoResumed","activeMainActivity==MainActivity.this","settingsPanel==this","settingsDialog==dialog",
                         "window.getDecorView().hasWindowFocus()","proximityInteractiveUnlocked()","!VRFusionService.trackingBusy()",
                         "==ButtonAction.START","ImuTrafficPriority.privateV4("):
            self.assertIn(required,gate)
        service=source(ANDROID.with_name("VRFusionService.java"))
        start=java_block(service,r"\bint\s+onStartCommand\s*\([^)]*\)")
        self.assertIn("if(!pcStart&&!isRunning&&!startOrder.pending()&&numericIp!=null)",start)
        self.assertIn("LOCAL_CONSENT.take(intent.getStringExtra(EXTRA_IMU_PRIORITY),ip,SystemClock.elapsedRealtime())",start)
        self.assertIn("targetHost,immediateDestination,startId,imuPriorityRequested,statusAttempt,ticket)",start)
        self.assertIn("hostToResolve,destination,startOrder.latestStartId(),false,statusAttempt,ticket)",start)
        self.assertNotIn("getBooleanExtra(EXTRA_IMU_PRIORITY",start)
        track=java_block(service,r"\bboolean\s+startTracking\s*\([^)]*\)")
        self.assertIn("imuPriorityAttempted=imuPriorityRequested&&ImuTrafficPriority.privateV4(destination.getHostAddress())",track)
        self.assertLess(track.index("ImuTrafficPriority.unmarkedReplacement(imuSocket"),track.index("imuSocket=replacement"))
        self.assertIn("publicDatagramSocketfresh()throwsjava.net.SocketException{returncreateImuSocket();}",track)
        self.assertLess(track.index("imuSocket=replacement"),track.index("updatePcAddress(destination)"))
        self.assertEqual(service.count(".setTrafficClass("),1)
        self.assertIn("selectedImu.setTrafficClass(value)",track)
        stop=java_block(service,r"\bvoid\s+stopTracking\s*\([^)]*\)")
        self.assertIn("imuPriorityReadback=ImuTrafficPriority.Readback.OFF",stop)
        self.assertIn("imuPriorityAttempted=false",stop)
        send=java_block(service,r"\bvoid\s+sendImuPacket\s*\([^)]*\)")
        self.assertLess(send.index("sender!=imuSocket||!destination.equals(pcAddress)"),send.index("sender.send(imuDatagram)"))
        self.assertEqual(send.count("sender.send(imuDatagram)"),1)
        for locale in ("values","values-ru"):
            strings=source(ROOT/"app_src"/"res"/locale/"strings.xml")
            for key in ("title","help","arm","cancel","off","armed","local_match","unknown"):
                self.assertEqual(strings.count('name="imu_priority_'+key+'"'),1)

    def test_magnetic_observation_explicit_visible_and_local_only(self):
        compact=re.sub(r"\s+","",self.java)
        self.assertEqual(compact.count("magneticRead.setOnClickListener(v->beginMagnetic());"),1)
        self.assertEqual(compact.count("magneticProbe.start(scope)"),1)
        begin=self.method("beginMagnetic")
        self.assertLess(begin.index("if(!magneticAllowed()||magneticRunning())return;"),begin.index("magneticProbe.start(scope)"))
        self.assertLess(begin.index("magneticScope=scope;"),begin.index("magneticProbe.start(scope)"))
        gate=self.method("magneticAllowed")
        for required in ("videoResumed","settingsPanel==this","settingsDialog==dialog","window.getDecorView().hasWindowFocus()",
                         "magneticRead.getGlobalVisibleRect(newandroid.graphics.Rect())","proximityInteractiveUnlocked()",
                         "!VRFusionService.trackingBusy()","==ButtonAction.START","worker==null||worker.connectedPeer==0",
                         "!VIDEO.isQuarantined()","!UPDATES.busy()","!gyroRestCollecting","!gyroRestProbe.running()"):
            self.assertIn(required,gate)
        scope=java_block(self.java,r"private\s+final\s+class\s+MagneticScope\s+implements\s+MagneticFieldProbe\.Scope")
        for required in ("magneticScope==this","magneticAllowed()","worker==videoWorker","holder==videoHolder","surface==renderSurface"):
            self.assertIn(required,scope)
        cancel=self.method("cancelGyroRestDiagnostic")
        self.assertLess(cancel.index("settingsPanel.clearMagneticView()"),cancel.index("magneticProbe.cancel()"))
        self.assertIn("magneticScope=null;",self.method("clearMagneticView"))
        self.assertIn("reconcileMagnetic()",self.method("reconcileGyroRest"))
        self.assertIn("!magneticRunning()",self.method("proximityAllowed"))
        adapter=source(ANDROID.with_name("AndroidMagneticFieldSensors.java"))
        self.assertIn("getDefaultSensor(Sensor.TYPE_MAGNETIC_FIELD,false)",adapter)
        self.assertIn("AndroidGyroRestSensors.PROCESS_GATE.acquire(target)",adapter)
        self.assertIn("AndroidGyroRestSensors.PROCESS_GATE.release(target,retired)",adapter)
        self.assertIn("manager.unregisterListener(owned)",adapter)
        for body in (begin,gate,scope,self.method("reconcileMagnetic"),adapter,source(ANDROID.with_name("MagneticFieldProbe.java"))):
            self.assertNotRegex(body,r"sendUdp|SharedPreferences|Socket|WakeLock|startService|requestPermissions|requestRecenter|TYPE_ROTATION_VECTOR|Log\.")
        for locale in ("values","values-ru"):
            strings=source(ROOT/"app_src"/"res"/locale/"strings.xml")
            for key in ("title","hint","read","idle","reading","unknown","result","low","medium","high"):
                self.assertEqual(strings.count('name="magnetic_'+key+'"'),1)
            result=re.search(r'<string name="magnetic_result">([^<]+)</string>',strings).group(1)
            self.assertEqual(re.findall(r"%\d+\$(?:\.\d+f|d|s)",result),["%1$.1f","%2$.1f","%3$d","%4$s"])

    def test_gyro_rest_ru_en_resources_have_same_fixed_format(self):
        import xml.etree.ElementTree as ET
        catalogs = []
        for folder in ("values", "values-ru"):
            tree = ET.parse(ROOT / "app_src/res" / folder / "strings.xml")
            catalogs.append({el.attrib["name"]: el.text for el in tree.getroot()
                             if el.tag == "string" and el.attrib.get("name", "").startswith("gyro_rest_")})
        self.assertEqual(set(catalogs[0]), set(catalogs[1]))
        self.assertEqual(len(catalogs[0]), 13)
        expected = ["%1$.5f", "%2$.5f", "%3$.5f", "%4$.5f", "%5$.5f", "%6$.4f", "%7$.2f", "%8$d"]
        for catalog in catalogs:
            self.assertTrue(all(catalog.values()))
            self.assertEqual(re.findall(r"%\d+\$(?:\.\d+f|d)", catalog["gyro_rest_result"]), expected)
        self.assertIn("Slow constant yaw", catalogs[0]["gyro_rest_warning"])
        self.assertIn("unobserved external transition", catalogs[0]["gyro_rest_scope_hint"])

    def test_cable_turn_explicit_local_selected_route_only(self):
        compact = re.sub(r"\s+", "", self.java)
        self.assertEqual(compact.count("cableTurnOpted=true"),1)
        self.assertEqual(compact.count("cableZero.setOnClickListener(v->beginCableTurn(this));"),1)
        self.assertIn("settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing())disableCableTurn();",compact)
        gesture=self.method("cableZeroGestureAllowed")
        for required in ("settingsPanel!=panel","settingsDialog!=panel.dialog","panel.dialog.isShowing()",
                         "panel.cableZero.isShown()","Looper.myLooper()!=android.os.Looper.getMainLooper()",
                         "window.getDecorView().hasWindowFocus()","cableTurnScopeCurrent(videoWorker)"):
            self.assertIn(required,gesture)
        scope=self.method("cableTurnScopeCurrent")
        for required in ("isAlive(this)","videoResumed","VIDEO_REQUESTS.wanted()",
                         "VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.STOP",
                         "currentVideo(worker)","!VIDEO.isQuarantined()","!UPDATES.busy()","receivingVideo("):
            self.assertIn(required,scope)
        self.assertNotRegex(scope,r"isHudVisible|settingsDialog|hasWindowFocus")
        begin=self.method("beginCableTurn")
        self.assertIn("Objectowner=newObject();",begin)
        self.assertLess(begin.index("cableRouteFresh(worker,lease)"),begin.index("requestCableTurnZero(this,owner)"))
        self.assertIn("if(handle==null||!cableZeroGestureAllowed(panel)||!cableRouteFresh(worker,lease))",begin)
        self.assertIn("VRFusionService.cancelCableTurn(handle);renderCableTurn(null);return;",begin)
        route=self.method("cableRouteFresh")
        self.assertIn("output.connected&&output.submittedAtMs>0L",route)
        self.assertIn("now>=output.submittedAtMs&&now-output.submittedAtMs<1500L",route)
        tick=self.method("updateCableTurn")
        self.assertEqual(self.hud.count("updateCableTurn();"),1)
        self.assertEqual(tick.count("VRFusionService.readCableTurn(handle)"),2)
        self.assertEqual(tick.count("cableRouteFresh(worker,lease)"),3)
        self.assertIn("cableTurnHandle!=handle||cableTurnWorker!=worker||cableTurnLease!=lease",tick)
        self.assertIn("SystemClock.elapsedRealtimeNanos()>=verified.validUntilNs",tick)
        self.assertIn("renderCableTurn(verified);",tick)
        for body in (scope,gesture,begin,route,tick,self.method("renderCableTurn"),self.method("retireCableTurn"),
                     self.method("disableCableTurn")):
            self.assertNotRegex(body,r"sendUdp|saveDisplay|SharedPreferences|startService|requestPermissions|"
                                     r"setFrameRate|postDelayed|syncBrightness|autoRecenterEpoch|SensorManager|Audio")
        self.assertIn("reading.snapshot.tenths/10.0",self.method("renderCableTurn"))

    def test_cable_turn_retirement_and_raw_service_wiring(self):
        for name in ("buildStereoVRUI","surfaceCreated","surfaceChanged","surfaceDestroyed","startVideoReceiver",
                     "stopVideoReceiver","explicitVideoStart","toggleTrackingService","makeCurrentActivity",
                     "onPause","onStop","onDestroy"):
            self.assertIn("retireCableTurn()",self.method(name),name)
        for name in ("setHudVisibility","showSettingsDialog","manualRecenter"):
            self.assertNotIn("retireCableTurn()",self.method(name),name)
        retire=self.method("retireCableTurn")
        self.assertLess(retire.index("cableTurnHandle=null"),retire.index("VRFusionService.cancelCableTurn(old)"))
        service=source(ANDROID.with_name("VRFusionService.java"))
        self.assertEqual(service.count("cableTurn.observe("),1)
        self.assertIn("event.timestamp,rotationReceipt,r02,r22",service)
        self.assertEqual(service.count("r02 =  inR[2];"),2)
        self.assertEqual(service.count("r22 = -inR[5];"),2)
        self.assertLess(service.index("commitQuaternion(curQuat"),service.index("cableTurn.observe("))
        self.assertIn("if(!acceptedMotion||isScreenOff)retireCableTurnLocked();",service)
        self.assertEqual(service.count("retireCableTurnLocked();cableSensorEpoch=new Object();"),2)
        self.assertEqual(service.count("retireCableTurnLocked();cableSensorEpoch=null;"),2)
        address=java_block(service,r"private void updatePcAddress\([^)]*\)")
        self.assertIn("booleanchanged=!java.util.Objects.equals(pcAddress,destination)",address)
        self.assertLess(address.index("tcpPeerEpoch.select("),address.index("if(changed)synchronized(curQuat){retireCableTurnLocked();}"))
        self.assertLess(address.index("retireCableTurnLocked()"),address.index("pcAddress=destination"))
        off=java_block(service,r"if \(Intent.ACTION_SCREEN_OFF.equals\(action\)\)")
        self.assertLess(off.index("service.isScreenOff=true"),off.index("service.retireCableTurnLocked()"))
        self.assertLess(off.index("service.retireCableTurnLocked()"),off.index("service.applyPowerSavingPolicy(true)"))
        zero=java_block(service,r"static CableTurnHandle requestCableTurnZero\([^)]*\)")
        self.assertIn("source.isCableZeroGestureCurrent()",zero)
        self.assertIn("synchronized(service.curQuat)",zero)
        self.assertIn("service.cableTurn.requestZero(owner,service.cableSensorEpoch,now)",zero)
        self.assertEqual(zero.count("activeService!=service||!service.isRunning||service.isScreenOff"),2)
        read=java_block(service,r"static CableTurnReading readCableTurn\([^)]*\)")
        self.assertIn("service.cableTurnOwner!=handle.owner||service.cableSensorEpoch!=handle.epoch",read)
        self.assertIn("service.cableTurn.snapshot(handle.owner,handle.epoch,now)",read)
        self.assertEqual(read.count("activeService!=service||!service.isRunning||service.isScreenOff"),2)
        cancel=java_block(service,r"static void cancelCableTurn\([^)]*\)")
        self.assertIn("service.cableTurnOwner==handle.owner&&service.cableSensorEpoch==handle.epoch",cancel)
        import xml.etree.ElementTree as ET
        catalogs=[]
        for locale in ("values","values-ru"):
            strings=ET.parse(ROOT/"app_src/res"/locale/"strings.xml").getroot()
            catalogs.append({x.attrib["name"]:x.text for x in strings.findall("string")})
        for catalog in catalogs:
            for name in ("cable_turn_title","cable_turn_zero","cable_turn_disable","cable_turn_hint",
                         "cable_turn_off","cable_turn_unknown","cable_turn_waiting","cable_turn_value"):
                self.assertTrue(catalog[name])
            self.assertIn("%1$+.1f",catalog["cable_turn_value"])
        self.assertIn("not cable twist",catalogs[0]["cable_turn_hint"])
        self.assertIn("drift",catalogs[0]["cable_turn_hint"])

    def test_local_codec_advertisement_adapter_preserves_legacy_and_no_names(self):
        codec = source(ROOT / "app_src/com/vrfusion/tracker/AndroidCodecCapabilities.java")
        hdr = source(ROOT / "app_src/com/vrfusion/tracker/AndroidHdrCapabilities.java")
        service = source(ROOT / "app_src/com/vrfusion/tracker/VRFusionService.java")
        legacy, local_and_survey = codec.split("static LocalCodecAdvertisement.Report inspectLocal(Context context)", 1)
        local, survey = local_and_survey.split("private static CodecStatusTelemetry.Survey survey(", 1)
        for hevc, uhd, mime in (("false", "false", "H264"), ("false", "true", "H264"),
                                ("true", "false", "HEVC"), ("true", "true", "HEVC")):
            self.assertIn(f'survey(infos, {hevc}, {uhd}, true).fields("{mime}", {uhd})', legacy)
            self.assertIn(f'Rate.fromSurvey(survey(infos, {hevc}, {uhd}, false))', local)
        self.assertIn("Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q", local)
        self.assertIn("if (infos != null)", local)
        self.assertIn("AndroidHdrCapabilities.inspectLocalHardwareHevc(", local)
        self.assertIn("AndroidHdrCapabilities.inspectLocalP81()", local)
        self.assertIn("DisplayTypes.fromReported(AndroidHdrCapabilities.displayTypes(context))", local)
        self.assertNotIn("inspectDolbyDecoders", local)
        self.assertNotIn("getName()", local)
        self.assertNotIn("Log.", local)
        self.assertIn('if (logExistingServiceDetails) Log.i("VRFusionCodecCaps", info.getName()', survey)
        self.assertIn("surveyP81(null, true)", hdr)
        self.assertIn("surveyP81(config, true).best", hdr)
        self.assertIn("retainDecoderName ? info.getName() : null", hdr)
        self.assertIn("if (!retainDecoderName && (!Double.isFinite(maximum) || !Float.isFinite(rate)))", hdr)
        p81 = hdr.split("static LocalCodecAdvertisement.Rate inspectLocalP81()", 1)[1].split(
            "static P81Candidate findP81Decoder", 1)[0]
        self.assertIn("surveyP81(null, false)", p81)
        self.assertNotIn("getName()", p81)
        self.assertNotIn("Log.", p81)
        h = hdr.split("static HdrStatusTelemetry.DecoderCapabilities inspectHardwareHevc", 1)[1]
        self.assertNotIn("getName()", h)
        self.assertNotIn("Log.", h)
        self.assertIn("!logExistingServiceDetails && (types == null || types.length == 0)", survey)
        self.assertIn("!logExistingServiceDetails && (candidate == null || candidate.trim().isEmpty())", survey)
        self.assertIn("if (logExistingServiceDetails) break;", survey)
        self.assertIn("!retainDecoderName && (types == null || types.length == 0)", hdr)
        self.assertIn("!retainDecoderName && (type == null || type.trim().isEmpty())", hdr)
        self.assertIn("!retainDecoderName && profile.profile <= 0", hdr)
        self.assertIn("return inspectHardwareHevc(width, height, false)", h)
        self.assertIn("return inspectHardwareHevc(width, height, true)", h)
        self.assertIn("localStrictMetadata && (types == null || types.length == 0)", h)
        self.assertIn("localStrictMetadata && (type == null || type.trim().isEmpty())", h)
        self.assertIn("if (!localStrictMetadata) break;", h)
        self.assertIn("localStrictMetadata && profile.profile <= 0", h)
        self.assertIn("getDisplay(Display.DEFAULT_DISPLAY)", hdr)
        for text in (codec, hdr):
            self.assertNotRegex(text, r"MediaCodec\s*\.\s*create")
            self.assertNotIn(".configure(", text)
        self.assertIn("AndroidCodecCapabilities.inspect()", service)
        self.assertIn("AndroidHdrCapabilities.inspectP81()", service)
        self.assertNotIn("AndroidCodecCapabilities.inspectLocal(", service)

    def test_local_codec_advertisement_explicit_single_worker_and_scope(self):
        compact = re.sub(r"\s+", "", self.java)
        self.assertEqual(compact.count("codecRead.setOnClickListener(v->beginCodecAdvertisement());"), 1)
        self.assertEqual(compact.count("AndroidCodecCapabilities.inspectLocal(app)"), 1)
        self.assertEqual(compact.count("task.worker.start();"), 1)
        self.assertIn("privatestaticfinalLocalCodecAdvertisement.FlightCODEC_ADVERTISEMENT_FLIGHT=", compact)
        worker = java_block(self.java, r"class\s+CodecAdvertisementTask")
        self.assertIn("finalThreadworker;", worker)
        self.assertIn("volatileTerminalterminal;", worker)
        self.assertIn("finally{terminal=newTerminal(reading,SystemClock.elapsedRealtime());}", worker)
        self.assertNotRegex(worker, r"MainActivity|runOnUiThread|postDelayed|Log\.|newVideoWorker|MediaCodec\.create")
        allowed = self.method("codecAdvertisementAllowed")
        for required in ("Looper.myLooper()==android.os.Looper.getMainLooper()", "isAlive(MainActivity.this)",
                         "videoResumed", "settingsPanel==this", "settingsDialog==dialog", "dialog.isShowing()",
                         "window.getDecorView().hasWindowFocus()", "cameraDialog==null", "codecRead.isShown()",
                         "!VRFusionService.trackingBusy()", "!VIDEO_REQUESTS.wanted()",
                         "VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START",
                         "currentVideo(worker)&&worker.connectedPeer==0", "!VIDEO.isQuarantined()", "!UPDATES.busy()"):
            self.assertIn(required, allowed)
        scope = java_block(self.java, r"class\s+CodecAdvertisementScope")
        for required in ("owner=newObject()", "worker=videoWorker", "holder=videoHolder", "surface=renderSurface",
                         "codecScope==this&&codecAdvertisementAllowed()", "worker==videoWorker",
                         "holder==videoHolder", "surface==renderSurface"):
            self.assertIn(required, scope)
        begin = self.method("beginCodecAdvertisement")
        self.assertIn("if(!codecAdvertisementAllowed()||CODEC_ADVERTISEMENT_FLIGHT.busy())return;", begin)
        self.assertIn("CODEC_ADVERTISEMENT_FLIGHT.begin(scope.owner,now)", begin)
        self.assertLess(begin.index("activeCodecAdvertisementTask=task"), begin.index("task.worker.start()"))
        self.assertLess(begin.index("if(!scope.current())"), begin.index("task.worker.start()"))
        self.assertIn("if(task==null||!task.worker.isAlive())", begin)
        self.assertIn("complete(ticket,scope.owner,ended,ended,false,null)", begin)
        reaper = self.method("reconcileLocalCodecAdvertisement")
        self.assertIn("if(task==null||task.worker.isAlive())return;", reaper)
        self.assertLess(reaper.index("task.worker.isAlive()"), reaper.index("CODEC_ADVERTISEMENT_FLIGHT.complete"))
        self.assertLess(reaper.index("panel.ownsCodecAdvertisement(task)"), reaper.index("CODEC_ADVERTISEMENT_FLIGHT.complete"))
        self.assertIn("terminal==null?-1L:terminal.finishedAt", reaper)
        self.assertIn("if(eligible)panel.finishCodecAdvertisement(task,report,now);", reaper)
        self.assertEqual(self.hud.count("reconcileLocalCodecAdvertisement();"), 1)
        cancel = self.method("clearCodecAdvertisementView")
        self.assertIn("CODEC_ADVERTISEMENT_FLIGHT.cancel(task.ticket)", cancel)
        self.assertIn("codecTask=null;codecScope=null;codecCollecting=false;", cancel)
        self.assertNotRegex(cancel, r"complete\(|activeCodecAdvertisementTask=|join\(|interrupt\(")
        reconcile = self.method("reconcileCodecAdvertisement")
        self.assertIn("CODEC_ADVERTISEMENT_FLIGHT.current(codecTask.ticket,codecScope.owner,SystemClock.elapsedRealtime(),true)", reconcile)
        self.assertIn("codecRead.setEnabled(codecAdvertisementAllowed()&&!CODEC_ADVERTISEMENT_FLIGHT.busy())", reconcile)
        finish = self.method("finishCodecAdvertisement")
        self.assertEqual(finish.count("ownsCodecAdvertisement(task)"), 2)
        self.assertIn("now<handoffAt||now<task.startedAt||now-task.startedAt>LocalCodecAdvertisement.MAX_AGE_MS", finish)
        self.assertLess(finish.index("now-task.startedAt"), finish.index("codecReport.setText(formatted)"))
        for body in (worker,allowed,scope,begin,reaper,cancel,reconcile,finish):
            self.assertNotRegex(body, r"sendUdp|SharedPreferences|startService|requestPermissions|setFrameRate|"
                                     r"SensorManager|Audio|postDelayed|\.join\(|\.interrupt\(|newVideoWorker")
        self.assertNotIn("beginCodecAdvertisement()", self.hud)

    def test_local_codec_advertisement_lifecycle_and_fixed_localized_rows(self):
        for name in ("buildStereoVRUI","surfaceCreated","surfaceChanged","surfaceDestroyed","startVideoReceiver",
                     "stopVideoReceiver","explicitVideoStart","toggleTrackingService","makeCurrentActivity",
                     "onPause","onStop","onDestroy","videoFormatChanged","videoCodecChanged",
                     "openAvailableUpdate","presentUpdateState","checkForUpdatesAsync"):
            self.assertIn("cancelLocalCodecAdvertisement()", self.method(name), name)
        self.assertLess(self.method("makeCurrentActivity").index("previous.cancelLocalCodecAdvertisement()"),
                        self.method("makeCurrentActivity").index("activeMainActivity=this"))
        self.assertLess(self.method("startVideoReceiver").index("cancelLocalCodecAdvertisement()"),
                        self.method("startVideoReceiver").index("newVideoWorker("))
        self.assertIn("if(activePeer!=0||trackingEpoch!=null)cancelLocalCodecAdvertisement();", self.hud)
        self.assertIn("if(connected||quarantined)cancelLocalCodecAdvertisement();", self.method("updateVideoStatus"))
        self.assertIn("if(startButtonAction!=ButtonAction.START)cancelLocalCodecAdvertisement();",self.method("updateStartButton"))
        self.assertIn("reconcileCodecAdvertisement()",self.method("refreshSwitchStates"))
        dialog=self.method("showSettingsDialog")
        self.assertIn("if(!hasFocus&&settingsDialog==dialog&&settingsPanel==panel){cancelLocalCodecAdvertisement();",dialog)
        self.assertIn("dialog.setOnDismissListener(d->{panel.clearCodecAdvertisementView();",dialog)
        formatter=java_block(self.java,r"String\s+formatCodecAdvertisement\([^)]*\)")
        expected_rows = [
            ("h264_stream", "Rate", "h264Stream"),
            ("h264_preview", "Rate", "h264Preview"),
            ("h264_uhd", "Rate", "h264Uhd"),
            ("hevc_stream", "Rate", "hevcStream"),
            ("hevc_preview", "Rate", "hevcPreview"),
            ("hevc_uhd", "Rate", "hevcUhd"),
            ("main10", "Support", "main10"),
            ("hdr10plus", "Support", "hdr10Plus"),
            ("p81", "Rate", "p81"),
            ("display_dv", "Support", "display.dolbyVision"),
            ("display_hdr10", "Support", "display.hdr10"),
            ("display_hlg", "Support", "display.hlg"),
            ("display_hdr10plus", "Support", "display.hdr10Plus"),
            ("display_other", "Support", "display.other"),
        ]
        actual_rows = re.findall(r"codecAdvertisementRow\(out,R\.string\.codec_advertisement_(\w+),"
                                 r"codecAdvertisement(Rate|Support)\(report\.([\w.]+)\)\);", formatter)
        self.assertEqual(actual_rows, expected_rows)
        self.assertEqual(formatter.count("codecAdvertisementRow("),len(expected_rows))
        self.assertNotRegex(formatter,r"getName|Build\.|getDevice|SharedPreferences|sendUdp")
        import xml.etree.ElementTree as ET
        catalogs=[]
        for locale in ("values","values-ru"):
            root=ET.parse(ROOT/"app_src/res"/locale/"strings.xml").getroot()
            matches=[(x.attrib["name"],x.text) for x in root.findall("string")
                     if x.attrib["name"].startswith("codec_advertisement_")]
            self.assertEqual(len(matches),len(dict(matches)))
            catalogs.append(dict(matches))
        self.assertEqual(catalogs[0].keys(),catalogs[1].keys())
        self.assertEqual(len(catalogs[0]),29)
        for catalog in catalogs:
            self.assertIn("%1$s",catalog["codec_advertisement_rate"])
            self.assertIn("%2$.4g",catalog["codec_advertisement_rate"])
            self.assertEqual(catalog["codec_advertisement_row"],"%1$s: %2$s")
            self.assertTrue(all(catalog.values()))
            for key, _, _ in expected_rows:
                self.assertIn("codec_advertisement_"+key,catalog)
            for key in ("h264_preview","hevc_preview"):
                self.assertIn("1440 × 720",catalog["codec_advertisement_"+key])
        self.assertIn("not tested",catalogs[0]["codec_advertisement_hint"])
        self.assertIn("does not prove",catalogs[0]["codec_advertisement_hint"])

    def test_video_peer_idle_barrier_observes_owned_eof_without_remote_reset(self):
        worker=(ROOT/"app_src/com/vrfusion/tracker/VideoWorker.java").read_text(encoding="utf-8")
        receive=java_block(worker,r"void receive\(\) throws InterruptedException")
        self.assertLess(receive.index("listener.bind("),receive.index("peerIdleBarrier.listenerReady()"))
        self.assertLess(receive.index("connectedPeer=0"),receive.index("drained=deliver(EOF)"))
        self.assertLess(receive.index("drained=deliver(EOF)"),receive.index("peerIdleBarrier.retired(drained&&!stopped(),listener.isOpen())"))
        self.assertIn("finally{peerIdleBarrier.unavailable();}",receive)
        accept=java_block(worker,r"private SocketChannel acceptNoticePeer\([^)]*\) throws IOException")
        self.assertLess(accept.index("listener.accept()"),accept.index("peerIdleBarrier.accepted()"))
        service=(ROOT/"app_src/com/vrfusion/tracker/VRFusionService.java").read_text(encoding="utf-8")
        read=java_block(service,r"private synchronized String readOwnedVideoIdle\([^)]*\)")
        self.assertIn("OwnedVideoIdleQuery.read(command,pcTrackingLease",read)
        self.assertIn("activeService==this&&isRunning&&peer!=null&&peer.getAsBoolean()",read)
        self.assertIn("SystemClock::elapsedRealtime,MainActivity::videoPeerIdleState",read)
        query=(ROOT/"app_src/com/vrfusion/tracker/OwnedVideoIdleQuery.java").read_text(encoding="utf-8")
        self.assertEqual(query.count("lease.liveOwner("),2)
        self.assertEqual(query.count("current.getAsBoolean()"),2)
        self.assertLess(query.index("lease.liveOwner("),query.index("observer.get()"))
        self.assertLess(query.index("observer.get()"),query.rindex("lease.liveOwner("))
        self.assertIn("parts.length!=2",query)
        for forbidden in (".renew(","stopVideoReceiver","retirePeer",".release(",".claim("):
            self.assertNotIn(forbidden,query+read)
        activity=java_block(self.java,r"static VideoSession.PeerIdleState videoPeerIdleState\(\)")
        for guard in ("activeMainActivity==activity","activity.videoWorker==worker","!worker.stopped()","VIDEO_REQUESTS.wanted()","!VIDEO.isQuarantined()"):
            self.assertIn(guard,activity)

    def test_video_lifecycle_retires_retained_surface_and_respects_screen(self):
        pause=self.method("onPause")
        self.assertLess(pause.index("videoResumed=false;"),pause.index("stopVideoReceiver();"))
        self.assertIn("if(videoWorker!=null)stopVideoReceiver();",self.method("onStop"))
        resume=self.method("onResume")
        self.assertLess(resume.index("videoResumed=true;"),resume.index("startVideoReceiver();"))
        start=self.method("startVideoReceiver")
        self.assertLess(start.index("readVideoDisplayInteractive()"),start.index("VideoSession.mayStartVideo("))
        self.assertIn("VIDEO_REQUESTS.wanted(),renderSurface!=null&&renderSurface.isValid()",start)
        self.assertIn("videoWorker!=null&&!videoWorker.stopped()",start)
        stop=self.method("stopVideoReceiver")
        self.assertLess(stop.index("videoWorker=null;"),stop.index("VIDEO.stop(old)"))
        self.assertNotIn("VIDEO_REQUESTS.manualStop(",stop)
        screen=self.method("videoScreenChanged")
        self.assertLess(screen.index("activity.videoDisplayInteractive=false"),screen.index("activity.stopVideoReceiver()"))
        self.assertIn("activity.startVideoReceiver();",screen)
        self.assertNotIn("acceptedStart(",screen)
        self.assertIn("videoDisplayInteractive",self.method("reconcileKeepScreenAwake"))
        service=(ROOT/"app_src/com/vrfusion/tracker/VRFusionService.java").read_text(encoding="utf-8")
        off=java_block(service,r"if \(Intent.ACTION_SCREEN_OFF.equals\(action\)\)")
        on=java_block(service,r"if \(Intent.ACTION_SCREEN_ON.equals\(action\)\)")
        self.assertLess(off.index("service.updateScreenMic(false)"),off.index("MainActivity.videoScreenChanged(false)"))
        self.assertIn("MainActivity.videoScreenChanged(true)",on)
        self.assertNotIn("requestMic",on)

    def test_brightness_order(self):
        self.assertLess(self.hud.index("updateStillnessDimmer(hasVideo);"), self.hud.index("syncBrightness(hasVideo);"))
        self.assertNotIn("lastMoveTime", self.hud)
        resume = self.method("onResume")
        touch = java_block(self.method("onTouchEvent"), r"if\(event.getAction\(\)==android.view.MotionEvent.ACTION_DOWN\)")
        self.assertIn("wakeStillnessDimmer();", touch)
        self.assertLess(resume.index("clearStillnessDimmer();"), resume.index("syncBrightness(receivingVideo("))
        self.assertLess(resume.index("videoResumed=true;"), resume.index("syncBrightness("))
        pause = self.method("onPause")
        self.assertLess(pause.index("videoResumed=false;"), pause.index("syncBrightness(false);"))
        wake = self.method("wakeStillnessDimmer")
        self.assertLess(wake.index("clearStillnessDimmer();"), wake.index("syncBrightness(receivingVideo("))
        sync = self.method("syncBrightness")
        self.assertIn("getWindow().setAttributes(lp);brightness.applied(mode);", java_block(sync, r"try"))
        self.assertEqual(sync.count("brightness.applied("), 1)

    def test_stillness_dimmer_explicit_current_local_gate(self):
        compact = re.sub(r"\s+", "", self.java)
        self.assertIn("privatebooleanstillnessDimmerEnabled;", compact)
        self.assertEqual(compact.count("stillnessDimmerEnabled="), 1)
        self.assertIn("addSwitch(controls,R.string.stillness_dimmer_allow,stillnessDimmerEnabled,value->{"
                      "stillnessDimmerEnabled=value;wakeStillnessDimmer();});", compact)
        gate = self.method("stillnessDimmerAllowed")
        for required in ("stillnessDimmerEnabled", "isAlive(this)", "videoResumed", "hasWindowFocus()",
                         "!isHudVisible", "settingsDialog==null", "cameraDialog==null", "VIDEO_REQUESTS.wanted()",
                         "VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.STOP",
                         "currentVideo(worker)", "!VIDEO.isQuarantined()", "!UPDATES.busy()", "receivingVideo("):
            self.assertIn(required, gate)
        tick = self.method("updateStillnessDimmer")
        self.assertIn("worker.captureOutputNoticeLease()", tick)
        self.assertIn("if(dim)dim=observeStillness(worker,lease);", tick)
        self.assertLess(tick.index("if(dim)dim=observeStillness(worker,lease);"), tick.index("brightness.setDimmed(dim)"))
        self.assertIn("applyNow-stillnessPoseStampNs>=VideoSession.StillnessDimmer.FRESH_NS", tick)
        self.assertIn("applyMs-stillnessOutputStampMs>=1500L", tick)
        observe = self.method("observeStillness")
        self.assertEqual(observe.count("lease.observe()"), 2)
        self.assertLess(observe.index("before=lease.observe()"), observe.index("currentStillnessMotion()"))
        self.assertLess(observe.index("currentStillnessMotion()"), observe.index("after=lease.observe()"))
        self.assertIn("stillnessDimmer.update(lease,motion.basis,sample.source,now,sample.timestamp,", observe)
        self.assertIn("stillnessPoseEpoch!=sample.epoch", observe)
        self.assertIn("stillnessOutputStampMs=Math.min(before.submittedAtMs,after.submittedAtMs)", observe)
        self.assertIn("!freshStillnessOutput(before,now)||!freshStillnessOutput(after,now)", observe)
        fresh = self.method("freshStillnessOutput")
        self.assertIn("output.connected&&output.submittedAtMs>0L", fresh)
        self.assertIn("nowMs>=output.submittedAtMs&&nowMs-output.submittedAtMs<1500L", fresh)
        for body in (gate,tick,observe,fresh,self.method("clearStillnessDimmer"),self.method("wakeStillnessDimmer")):
            self.assertNotRegex(body, r"autoRecenterEpoch|sendUdp|saveDisplay|SharedPreferences|startService|"
                                      r"requestPermissions|setFrameRate|postDelayed|Audio|SensorManager")

    def test_stillness_dimmer_clears_and_restores_observed_lifecycle(self):
        for name in ("buildStereoVRUI", "setHudVisibility", "surfaceCreated", "surfaceChanged", "surfaceDestroyed",
                     "startVideoReceiver", "stopVideoReceiver", "explicitVideoStart", "videoFormatChanged",
                     "toggleTrackingService", "showSettingsDialog", "showCameraPicker", "makeCurrentActivity",
                     "manualRecenter", "onPause", "onStop", "onResume", "onDestroy"):
            self.assertRegex(self.method(name), r"(?:clear|wake)StillnessDimmer\(\)", name)
        dispatch = self.method("dispatchTouchEvent")
        self.assertIn("if(event.getAction()==android.view.MotionEvent.ACTION_DOWN)wakeStillnessDimmer();", dispatch)
        self.assertEqual(dispatch.count("super.dispatchTouchEvent(event)"), 1)
        self.assertLess(dispatch.index("wakeStillnessDimmer();"), dispatch.index("booleanresult=super.dispatchTouchEvent(event);"))
        self.assertIn("booleanresult=super.dispatchTouchEvent(event);if(!headsetTouchHandled&&(action==android.view.MotionEvent.ACTION_DOWN||headsetTouchOwned||action==android.view.MotionEvent.ACTION_CANCEL))cancelHeadsetTap();returnresult;", dispatch)
        self.assertTrue(dispatch.endswith("returnresult;"))
        self.assertIn("brightness.setDimmed(false)", self.method("clearStillnessDimmer"))
        compact = re.sub(r"\s+", "", self.java)
        focus_loss=java_block(java_block(self.java,r"(?m)^    public void onWindowFocusChanged\(boolean hasWindowFocus\)"),r"if\(!hasWindowFocus\)")
        self.assertIn("clearVideoOutputNotice();wakeStillnessDimmer();resetHudOrbit(HudOrbitPolicy.Reason.RESET_DISALLOWED);",focus_loss)
        self.assertIn("if(!readVideoDisplayInteractive()&&activeMainActivity==this)videoScreenChanged(false);",focus_loss)
        self.assertIn("activity.clearVideoOutputNotice();activity.wakeStillnessDimmer();", compact)
        service = source(ANDROID.with_name("VRFusionService.java"))
        self.assertEqual(service.count("rotationSource.acceptPose("), 1)
        self.assertLess(service.index("commitQuaternion(curQuat"), service.index("rotationSource.acceptPose("))
        self.assertIn("event.timestamp,rotationReceipt,curQuat", service)
        self.assertIn("long rotationReceipt=SystemClock.elapsedRealtimeNanos();",service)
        self.assertLess(service.index("!KvriPacket.rotationFresh(event.timestamp,rotationReceipt)"),service.index("commitQuaternion(curQuat"))
        send=java_block(service,r"private void sendImuPacket\(long stampUs, long generation, long rotationTimestamp\)")
        self.assertIn("!KvriPacket.rotationFresh(rotationTimestamp,captureNow)",send)
        self.assertLess(send.index("!KvriPacket.rotationFresh(rotationTimestamp,sendNow)"),send.index("sender.send(imuDatagram);"))
        self.assertLess(send.index("sender.send(imuDatagram);"),send.index("recenterFlagPackets.sent(pulse);"))
        daemon=source(ANDROID.with_name("DaemonRunner.java"))
        self.assertIn("KvriPacket.sensorStampUs(event.timestamp,elapsed,uptime,lastStampUs)",daemon)
        self.assertLess(daemon.index("!KvriPacket.rotationFresh(event.timestamp,SystemClock.elapsedRealtimeNanos())"),daemon.index("socket.send(new DatagramPacket"))
        self.assertIn("stillnessAccepted=acceptedMotion;", service)
        self.assertIn("stillnessGeneration!=generation||recenter!=null", service)
        self.assertEqual(service.count("rotationSource.stop();"), 2)
        self.assertEqual(service.count("rotationSource.start(sensorEpoch.capture(started));"), 2)
        self.assertEqual(len(re.findall(r"rotationSource\.(?:stop\(\)|start\(sensorEpoch.capture\(started\)\));\s+clearStillnessMotionLocked\(\);",service)),4)
        getter = java_block(service, r"static\s+StillnessMotion\s+currentStillnessMotion\s*\(\)")
        self.assertIn("synchronized(service.curQuat)", getter)
        self.assertEqual(getter.count("service.isCurrentTracking(service.stillnessGeneration)"),2)
        self.assertIn("service.rotationSource.motionAt(SystemClock.elapsedRealtimeNanos())", getter)
        self.assertIn("returnnewStillnessMotion(service.stillnessBasis,sample)", getter)
        action = java_block(service, r"if \(ACTION_RECENTER\.equals\(action\)\)")
        self.assertTrue(action.startswith("recenterOrientation();"))
        recenter = java_block(service,r"private void recenterOrientation\(\)")
        self.assertIn("autoRecenter.manualRequest(needRecenter);synchronized(curQuat){"
                      "if(activeService==this&&isRunning)clearStillnessMotionLocked();}", recenter)
        import xml.etree.ElementTree as ET
        catalogs = []
        for locale in ("values", "values-ru"):
            strings = ET.parse(ROOT / "app_src/res" / locale / "strings.xml").getroot()
            catalogs.append({x.attrib["name"]: x.text for x in strings.findall("string")})
        self.assertIn("Off by default",catalogs[0]["stillness_dimmer_hint"])
        self.assertIn("not proof",catalogs[0]["stillness_dimmer_hint"])
        self.assertIn("45",catalogs[0]["stillness_dimmer_hint"])
        for catalog in catalogs:
            self.assertTrue(catalog["stillness_dimmer_allow"] and catalog["stillness_dimmer_hint"])



class StereoContractTest(unittest.TestCase):
    def test_idle_service_controls_retire_before_tracking_or_audio_effect(self):
        # Static Android integration contract, not an actual service launch.
        import xml.etree.ElementTree as ET
        manifest = ET.parse(ROOT / "app_src/AndroidManifest.xml").getroot()
        ns = "{http://schemas.android.com/apk/res/android}"
        exported = next(s for s in manifest.findall(".//service")
                        if s.get(ns + "name") == ".VRFusionService")
        self.assertEqual(exported.get(ns + "exported"), "true")
        self.assertEqual(exported.get(ns + "foregroundServiceType"), "connectedDevice|microphone")
        service = source(ANDROID.with_name("VRFusionService.java"))
        service = re.sub(r"//[^\n]*|/\*.*?\*/", " ", service, flags=re.S)
        start = java_block(service, r"public int onStartCommand\(Intent intent, int flags, int startId\)")
        self.assertTrue(start.startswith("startOrder.observe(startId);"))
        nonstarter = java_block(service, r"if \(!ACTION_START\.equals\(action\) && !ACTION_PC_START\.equals\(action\)\)")
        self.assertIn("startOrder.rejectedAction(isRunning,pcTrackingLease.isPcOwned())", nonstarter)
        retirement = java_block(service, r"if \(rejected == PcTrackingLease\.StartOrder\.RejectedAction\.RETIRE_IDLE\)")
        self.assertEqual(retirement, "safeStartTrackingForeground(buildNotification(uiStrings.get(R.string.notification_tracking_not_started)),false);stopSelfResult(startId);returnSTART_NOT_STICKY;")
        self.assertLess(nonstarter.index(retirement), nonstarter.index("recenterOrientation();"))
        self.assertLess(nonstarter.index(retirement), nonstarter.index("audio.muteLocalMic();"))
        self.assertEqual(nonstarter.count("recenterOrientation();"), 1)
        self.assertEqual(nonstarter.count("audio.muteLocalMic();"), 1)
        self.assertEqual(start.count("recenterOrientation();"), 1)
        self.assertEqual(start.count("ACTION_TOGGLE_MIC.equals(action)"), 1)
        self.assertTrue(nonstarter.endswith("returnrejected==PcTrackingLease.StartOrder.RejectedAction.KEEP_PC?START_NOT_STICKY:START_STICKY;"))
        for forbidden in ("startTracking(", "startAudioSession(", "registerTrackingSensors(",
                          "prepareAudioMic(", "pcTrackingLease.claim(", "startOrder.begin(",
                          "videoLocalStopAcknowledged(", "stopTracking("):
            self.assertNotIn(forbidden, nonstarter)
        self.assertLess(start.index(nonstarter), start.index("intent.getStringExtra(EXTRA_IP)"))
        self.assertIn("Stringip=TrackingDestination.normalize(rawIp);",start)
        reject=java_block(service,r"if\(ip==null\)")
        self.assertIn("startOrder.rejectedAction(isRunning,pcTrackingLease.isPcOwned())",reject)
        self.assertLess(start.index(reject),start.index("pcTrackingLease.claim("))
        for forbidden in ("pcTrackingLease.claim(","manualStart(","startAudioSession(","startOrder.begin(","explicitVideoStart("):
            self.assertNotIn(forbidden,reject)
        self.assertNotIn("DEFAULT_TARGET_IP",service)
        self.assertLess(start.index("NumericIp.canResolveHost(hostToResolve)"),
                        start.index("TrackingDestination.firstUsable(InetAddress.getAllByName(hostToResolve))"))
        destination_source=source(ANDROID.with_name("TrackingDestination.java"))
        select=java_block(destination_source,r"static InetAddress firstUsable\(InetAddress\[\] answers\)")
        self.assertIn("for(InetAddresscandidate:answers)if(usableResolved(candidate))returncandidate;",select)
        self.assertTrue(select.endswith("returnnull;"))
        usable=java_block(destination_source,r"static boolean usableResolved\(InetAddress address\)")
        self.assertIn("if(!unicast(address))returnfalse;",usable)
        self.assertIn("address instanceof Inet6Address".replace(" ", "")+"&&address.isLinkLocalAddress()",usable)
        self.assertIn("v6.getScopeId()>0||v6.getScopedInterface()!=null",usable)
        ui=java_block(source(ANDROID.with_name("MainActivity.java")),r"\bvoid\s+toggleTrackingService\(\)")
        self.assertLess(ui.index("TrackingDestination.normalize(raw)"),ui.index("retireCableTurn()"))
        self.assertLess(ui.index("if(destination==null)"),ui.index("dispatchTrackingIntent(intent)"))
        view=java_block(source(ANDROID.with_name("MainActivity.java")),r"\bvoid\s+updateStartButton\(\)")
        self.assertIn("trackingAddressDraft.observe(active,ipInput.getText().toString(),destination)",view)
        self.assertIn("ipInput.setEnabled(!active&&startButtonAction==ButtonAction.START)",view)
        self.assertNotIn("putString(",view)

    def test_peripheral_shade_is_local_explicit_and_below_hud(self):
        ui=source(ANDROID.with_name("MainActivity.java"))
        self.assertLess(ui.index("root.addView(surfaceView"),ui.index("root.addView(shadeView"))
        self.assertLess(ui.index("root.addView(shadeView"),ui.index("root.addView(stereoContainer"))
        scope=java_block(ui,r"\bPeripheralShade\s+shadeCandidate\([^)]*\)")
        for required in ("currentVideo(worker)","lease.observe()","worker.submittedSdrGeometry(now)",
                         "VRFusionService.peekDriverDisplay()","MediaFormat.MIMETYPE_VIDEO_AVC.equals(worker.mime())",
                         "applied.cameraMode!=0","actual.width!=2L*actual.height"):
            self.assertIn(required,scope)
        self.assertNotIn("freshDriverDisplay()",scope)
        for forbidden in ("sendUdpToDriver","startVideoReceiver","saveDisplaySettings","putInt","setBrightness"):
            self.assertNotIn(forbidden,scope)
        service=source(ANDROID.with_name("VRFusionService.java"))
        peek=java_block(service,r"\bDisplayRefreshTelemetry.DriverDisplayState\s+peekDriverDisplay\(\)")
        self.assertIn("return driverDisplayState(false);".replace(" ",""),peek)
        self.assertIn("clearShade();",java_block(ui,r"\bvoid\s+stopVideoReceiver\(\)"))
        self.assertIn("if(!fromUser)return;",ui.replace(" ",""))

    def test_local_diagnostic_copy_only_on_current_typed_receipt(self):
        ui=source(ANDROID.with_name("MainActivity.java"))
        copy=java_block(ui,r"\bvoid\s+copyPlaybackStats\(\)")
        self.assertIn("LocalDiagnosticExport.playback(sample.result())",copy)
        self.assertEqual(copy.count("sample.result()"),2)
        self.assertIn("sample!=playbackDiagnostic",copy)
        self.assertIn("diagnosticCopyVisible(playbackStatsCopy)",copy)
        self.assertIn("playbackStatsAllowed()",copy)
        timeline=java_block(ui,r"\bvoid\s+copyTimeline\(\)")
        self.assertIn("timelineExport==receipt",timeline)
        self.assertEqual(timeline.count("receipt.current("),2)
        self.assertIn("timelineAllowed()",timeline)
        self.assertIn("copyLocalDiagnostic(checked)",timeline)
        clipboard=java_block(ui,r"\bboolean\s+copyLocalDiagnostic\(String json\)")
        self.assertIn("setPrimaryClip(",clipboard)
        self.assertNotIn("getPrimaryClip",clipboard)
        vsync=java_block(ui,r"\bvoid\s+copyVsync\(\)")
        self.assertIn("vsyncExport==receipt",vsync)
        self.assertEqual(vsync.count("receipt.current("),2)
        self.assertIn("vsyncAllowed()",vsync)
        self.assertIn("copyLocalDiagnostic(checked)",vsync)
        for block in (copy,timeline,vsync,clipboard):
            for forbidden in ("sendUdpToDriver","startVideoReceiver","getText()","System.currentTimeMillis"):
                self.assertNotIn(forbidden,block)

    def test_tracking_start_status_is_separate_and_ticket_fenced(self):
        service=source(ANDROID.with_name("VRFusionService.java"))
        start=java_block(service,r"\bint\s+onStartCommand\(Intent intent, int flags, int startId\)")
        self.assertLess(start.index("longticket=startOrder.begin(targetHost)"),start.index("TRACKING_STATUS.bind("))
        self.assertLess(start.index("!startOrder.finish(ticket)"),start.index("TRACKING_STATUS.failed(trackingStatusOwner,statusAttempt,ticket,true"))
        self.assertLess(start.index("if(pcStart&&!pcStartStillOwned(pcToken))"),start.index("TRACKING_STATUS.failed(trackingStatusOwner,statusAttempt,ticket,true"))
        self.assertLess(start.index("startOrder.resolutionCurrent(ticket,SystemClock.elapsedRealtime())"),
                        start.index("!startOrder.finish(ticket)"))
        self.assertLess(start.index("if(destination==null||!timely)"),
                        start.index("finishStartCommand(action,pcStart,pcToken,hostToResolve,destination"))
        self.assertLess(start.index("startOrder.armResolution(ticket,SystemClock.elapsedRealtime())"),
                        start.index("pcLeaseHandler.postDelayed(resolveDeadline,PcTrackingLease.StartOrder.RESOLUTION_TIMEOUT_MS)"))
        self.assertLess(start.index("pcLeaseHandler.postDelayed(resolveDeadline,PcTrackingLease.StartOrder.RESOLUTION_TIMEOUT_MS)"),
                        start.index("resolveExecutor.submit("))
        self.assertIn("resolveDeadline=()->complete.accept(null);",start)
        order=source(ANDROID.with_name("PcTrackingLease.java"))
        self.assertIn("RESOLUTION_TIMEOUT_MS=10_000L",re.sub(r"\s+","",order))
        timely=java_block(order,r"boolean resolutionCurrent\(long ticket,long now\)")
        self.assertIn("pending()&&ticket==generation&&resolvingSince>=0&&now>=resolvingSince",timely)
        self.assertIn("now-resolvingSince<RESOLUTION_TIMEOUT_MS",timely)
        self.assertIn("retireResolution();",start)
        finish=java_block(service,r"\bint\s+finishStartCommand\([^)]*\)")
        self.assertLess(finish.index("startTracking("),finish.index("TRACKING_STATUS.active("))
        self.assertLess(finish.index("if(pcStart&&!pcStartStillOwned(pcToken))"),finish.index("TRACKING_STATUS.active("))
        ui=source(ANDROID.with_name("MainActivity.java"))
        tracking=java_block(ui,r"\bvoid\s+updateTrackingStartStatus\(\)")
        self.assertIn("VRFusionService.trackingStartPhase()",tracking)
        self.assertNotIn("connectionStatus",tracking)
        for forbidden in ("dispatchTrackingIntent","startVideoReceiver","sendUdpToDriver","getTrackingDestination"):
            self.assertNotIn(forbidden,tracking)

    def test_driver_eye_and_pipe_geometry(self):
        geometry = driver_geometry()
        self.assertEqual((geometry["kEyeWidth"], geometry["kEyeHeight"]), (1080, 1080))
        self.assertEqual(
            (geometry["kStereoWidth"], geometry["kStereoHeight"]),
            (2 * geometry["kEyeWidth"], geometry["kEyeHeight"]),
        )
        self.assertEqual(geometry["kStereoFrameBytes"], 2160 * 1080 * 4)

    def test_launcher_rawvideo_matches_driver_rgba_pipe(self):
        geometry = driver_geometry()
        # This is the rawvideo input argument group, not the unrelated Kinect
        # camera preview. Command execution is covered by test_session_launcher.
        args = re.search(
            r"'-f'\s*,\s*'rawvideo'\s*,\s*'-pixel_format'\s*,\s*'([^']+)'\s*,"
            r"\s*'-video_size'\s*,\s*'([0-9]+)x([0-9]+)'",
            source(LAUNCHER),
        )
        self.assertIsNotNone(args, "missing launcher rawvideo geometry")
        pixel_format, width, height = args.groups()
        self.assertEqual(pixel_format, "rgba")
        self.assertEqual((int(width), int(height)), (geometry["kStereoWidth"], geometry["kStereoHeight"]))
        self.assertEqual(int(width) * int(height) * 4, geometry["kStereoFrameBytes"])
        # NVENC uses yuv420p; both dimensions must be even.
        self.assertEqual(int(width) % 2, 0)
        self.assertEqual(int(height) % 2, 0)


    def test_versioned_pipe_names_reject_old_frame_size(self):
        # The pipe carries raw bytes, with no frame-size header. An old driver
        # at the old name must not satisfy the new FFmpeg reader.
        driver = source(ROOT / "driver_vrfusion/src/driver_vrfusion.cpp")
        literals = re.findall(r'CreateNamedPipeA\(\s*"([^"]+)"', driver)
        driver_pipes = [literal.replace("\\\\", "\\") for literal in literals]
        expected_stream = r"\\.\pipe\vrfusion_stream_sbs2160"
        expected_mirror = r"\\.\pipe\vrfusion_mirror_sbs2160"
        self.assertIn(expected_stream, driver_pipes)
        self.assertIn(expected_mirror, driver_pipes)
        self.assertNotIn(r"\\.\pipe\vrfusion_stream", driver_pipes)
        self.assertNotIn(r"\\.\pipe\vrfusion_mirror", driver_pipes)

        launcher = source(LAUNCHER)
        raw_input = re.findall(r"'-i'\s*,\s*'([^']+)'", launcher)
        self.assertIn(expected_stream, raw_input)
        self.assertNotIn(r"\\.\pipe\vrfusion_stream", raw_input)
        # Match the raw input directly, not the unrelated stream config file.
        self.assertEqual(raw_input.count(expected_stream), 1)

    def test_local_vsync_callback_observation_is_explicit_and_bounded(self):
        activity = source(ROOT / "app_src/com/vrfusion/tracker/MainActivity.java")
        begin = activity.split("private void beginVsync() {", 1)[1].split("private void finishVsync", 1)[0]
        scope = activity.split("private final class VsyncScope", 1)[1].split("private void beginVsync", 1)[0]
        gate = activity.split("private boolean vsyncAllowed()", 1)[1].split("private final class VsyncScope", 1)[0]
        clear = activity.split("void clearVsyncView() {", 1)[1].split("void reconcileVsync()", 1)[0]
        self.assertIn("vsyncRead.setOnClickListener(v -> beginVsync())", activity)
        self.assertEqual(activity.count("beginVsync()"), 2)
        self.assertIn("!vsyncAllowed()", begin)
        self.assertIn("scope.handler.postDelayed(scope.timeout", begin)
        self.assertIn("vsyncScope!=this", scope)
        self.assertIn("sample.observe(frameTimeNanos,SystemClock.elapsedRealtimeNanos())", scope)
        self.assertIn("clock.removeFrameCallback(this)", scope)
        self.assertIn("handler.removeCallbacks(timeout)", scope)
        self.assertLess(clear.index("vsyncScope=null"), clear.index("scope.retire()"))
        for token in ("videoResumed", "dialog.isShowing()", "hasWindowFocus()",
                      "proximityInteractiveUnlocked()", "!VIDEO_REQUESTS.wanted()"):
            self.assertIn(token, gate)
        for lifecycle in ("protected void onPause()", "protected void onStop()", "protected void onDestroy()"):
            body = activity.split(lifecycle, 1)[1].split("super.", 1)[0]
            self.assertIn("cancelLocalProximityDiagnostic();", body)
        self.assertIn("cancelVsyncDiagnostic();", activity.split(
            "private void cancelLocalProximityDiagnostic()", 1)[1].split("private boolean", 1)[0])
        self.assertIn("panel.clearVsyncView();", activity)
        for token in ("sendUdpToDriver", "setPreferredDisplayModeId", "setRefreshRate"):
            self.assertNotIn(token, begin + scope)

    def test_preferred_frame_timeline_is_explicit_local_idle_and_api_guarded(self):
        activity=source(ROOT / "app_src/com/vrfusion/tracker/MainActivity.java")
        adapter=source(ROOT / "app_src/com/vrfusion/tracker/AndroidFrameTimeline.java")
        gate=activity.split("private boolean timelineAllowed()",1)[1].split("private final class VsyncScope",1)[0]
        for token in ("Build.VERSION.SDK_INT>=33", "timingAllowed(timelineRead)", "button.getGlobalVisibleRect", "proximityInteractiveUnlocked()", "!VRFusionService.trackingBusy()", "!VIDEO_REQUESTS.wanted()"):
            self.assertIn(token,gate)
        begin=activity.split("private void beginTimeline(){",1)[1].split("private void finishTimeline",1)[0]
        scope=activity.split("private final class TimelineScope",1)[1].split("private void beginTimeline",1)[0]
        clear=activity.split("private void clearTimelineView(){",1)[1].split("void clearVsyncView()",1)[0]
        self.assertIn("timelineRead.setOnClickListener(v -> beginTimeline())",activity)
        self.assertEqual(activity.count("beginTimeline()"),2)
        self.assertIn("vsyncScope!=null||!timelineAllowed()",begin)
        self.assertIn("timelineScope!=null||!vsyncAllowed()",activity)
        self.assertLess(begin.index("timelineScope=s"),begin.index("s.handle.start()"))
        self.assertIn("timelineScope!=this",scope)
        self.assertIn("sample.observe(id,deadline,expected,mono,receipt)",scope)
        self.assertLess(clear.index("timelineScope=null"),clear.index("s.retire()"))
        self.assertIn("clearVsyncView() {clearVsyncOnly();clearTimelineView();}",activity)
        self.assertIn("FrameTimelineSample.RESULT_TTL_NS",activity)
        self.assertIn("Build.VERSION.SDK_INT>=33?new Api33(sink):null",adapter)
        for token in ("System.nanoTime()", "SystemClock.elapsedRealtimeNanos()", "getPreferredFrameTimeline()", "getDeadlineNanos()", "getExpectedPresentationTimeNanos()", "removeVsyncCallback(a)", "flight.enter(current.ticket)", "flight.finish(current.ticket,again)", "armed!=current"):
            self.assertIn(token,adapter)
        for token in ("sendUdpToDriver", "setPreferredDisplayModeId", "setRefreshRate", "startAudioSession", "toggleLocalMic"):
            self.assertNotIn(token,begin+scope+adapter)

    def test_android_playback_route_read_is_current_and_local_only(self):
        audio=source(ANDROID.with_name("AudioDuplex.java"))
        service=source(ANDROID.with_name("VRFusionService.java"))
        ui=source(ANDROID.with_name("MainActivity.java"))
        route=java_block(audio,r"\breadPlaybackRoute\(AudioTrack\s+track\)")
        self.assertIn("track.getRoutedDevice()",route)
        self.assertIn("device.getType()",route)
        for forbidden in ("getProductName", "getAddress", "getId", "setPreferredDevice", "setCommunicationDevice", "setVolume", "track.play(", "write("):
            self.assertNotIn(forbidden,route)
        current=java_block(audio,r"\brouteCurrent\(PlaybackRouteRequest\s+r\)")
        for fence in ("current==this", "service.ownsPlaybackDiagnostic(AudioDuplex.this)", "routedTrack==r.track", "routedLifetime==r.lifetime", "playbackEpoch==r.epoch", "playbackMuteProofEpoch==r.muteEpoch", "isPlaybackActive()"):
            self.assertIn(fence,current)
        begin=java_block(service,r"\bbeginLocalPlaybackRoute\(\)")
        self.assertIn("s.ownsPlaybackDiagnostic(audio)",begin)
        request=java_block(audio,r"\bfinal class PlaybackRouteRequest")
        self.assertIn("evidence=newPlaybackRouteEvidence.Request(requested);",request)
        self.assertIn("evidence.current(SystemClock::elapsedRealtime,owner.routeCurrent(this))",request)
        self.assertIn("evidence.read(SystemClock::elapsedRealtime,()->owner.routeCurrent(this),()->readPlaybackRoute(track))",request)
        self.assertIn("voidcancel(){evidence.cancel();}",request)
        evidence=source(ANDROID.with_name("PlaybackRouteEvidence.java"))
        self.assertIn("READ_TTL_MS=3000,RESULT_TTL_MS=10000",re.sub(r"\s+","",evidence))
        temporal=java_block(evidence,r"\bboolean currentAt\(long now,boolean eligible\)")
        self.assertIn("longfrom=completed>=0?completed:requested;longttl=completed>=0?RESULT_TTL_MS:READ_TTL_MS;",temporal)
        self.assertIn("if(retired||!eligible||now<high||now<from||now-from>=ttl){cancel();returnfalse;}",temporal)
        read=java_block(evidence,r"\bKind read\(LongSupplier clock,BooleanSupplier eligible,Supplier<Kind> read\)")
        self.assertLess(read.index("reading=true;"),read.index("observed=read.get();longended=clock.getAsLong();"))
        self.assertLess(read.index("!currentAt(acceptedAt,allowed)"),read.index("completed=ended;reading=false;returnobserved;"))
        visible=java_block(ui,r"\bboolean playbackRouteVisible\(View view\)")
        self.assertEqual(visible,"returnview!=null&&view.isShown()&&view.getGlobalVisibleRect(newandroid.graphics.Rect());")
        allowed=java_block(ui,r"\bboolean playbackRouteAllowed\(\)")
        for fence in ("activeMainActivity==MainActivity.this", "isAlive(MainActivity.this)", "videoResumed", "settingsPanel==this", "settingsDialog==dialog", "dialog.isShowing()", "window.getDecorView().getWindowVisibility()==View.VISIBLE", "window.getDecorView().hasWindowFocus()", "proximityInteractiveUnlocked()", "cameraDialog==null", "!UPDATES.busy()"):
            self.assertIn(fence,allowed)
        self.assertIn("&&(playbackRouteVisible(playbackRouteRead)||playbackRouteVisible(playbackRouteReport)||playbackRouteVisible(playbackRouteCopy));",allowed)
        worker=java_block(ui,r"\bbeginPlaybackRoute\(\)")
        self.assertLess(worker.index("if(!playbackRouteAllowed()||!playbackRouteVisible(playbackRouteRead))return;"),worker.index("PlaybackRouteEvidence.LOCAL.acquire()"))
        for fence in ("VRFusionService.beginLocalPlaybackRoute()", "request.read()", "finally{PlaybackRouteEvidence.LOCAL.release(flight);}", "playbackRouteRequest!=request"):
            self.assertIn(fence,worker)
        refresh=java_block(ui,r"\brefreshPlaybackRoute\(\)")
        self.assertIn("if(!allowed||playbackRouteRequest==null||!playbackRouteRequest.current()){clearPlaybackRoute();return;}",refresh)
        clear=java_block(ui,r"\bvoid clearPlaybackRoute\(\)")
        self.assertIn("if(playbackRouteRequest!=null)playbackRouteRequest.cancel();playbackRouteRequest=null;playbackRouteKind=null;",clear)
        self.assertNotIn("getRoutedDevice",ui)
        copy=java_block(ui,r"\bcopyPlaybackRoute\(\)")
        for fence in ("request.current()", "request!=playbackRouteRequest", "kind!=playbackRouteKind", "diagnosticCopyVisible(playbackRouteCopy)", "LocalDiagnosticExport.playbackRoute(kind)", "copyLocalDiagnostic(value)"):
            self.assertIn(fence,copy)

    def test_android_language_choice_is_idle_only_and_does_not_restart(self):
        ui = source(ROOT / "app_src/com/vrfusion/tracker/MainActivity.java")
        service = source(ROOT / "app_src/com/vrfusion/tracker/VRFusionService.java")
        allowed = java_block(ui, r"\blanguageChoiceAllowed\(\)")
        for fence in ("activeMainActivity==MainActivity.this", "settingsPanel==this", "settingsDialog==dialog",
                      "window.getDecorView().hasWindowFocus()", "proximityInteractiveUnlocked()",
                      "!VRFusionService.trackingBusy()", "VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START",
                      "!CompanionRole.active()", "h2SurfaceFence==null", "!VIDEO.isQuarantined()", "!UPDATES.busy()",
                      "worker.connectedPeer==0", "!receivingVideo(SystemClock.elapsedRealtime())"):
            self.assertIn(fence, allowed)
        choose = java_block(ui, r"\bchooseLanguage\(UiLanguageChoice choice,Button button\)")
        self.assertIn("languageChoiceAllowed()&&button.isShown()&&button.getGlobalVisibleRect", choose)
        self.assertIn("VRFusionService.saveLocalLanguageChoice(MainActivity.this,choice)", choose)
        save = java_block(service, r"\bsaveLocalLanguageChoice\(Context context, UiLanguageChoice choice\)")
        self.assertIn("choice==null||trackingBusy()", save)
        self.assertIn('editor.remove("lang_en")', save)
        self.assertIn('editor.putBoolean("lang_en",value)', save)
        for forbidden in ("recreate(", "startVideoReceiver(", "stopVideoReceiver(", "startService(", "stopService(", "langEn=", "setLocale(", "sendUdpToDriver("):
            self.assertNotIn(forbidden, choose + save)
        for locale in ("values", "values-ru"):
            import xml.etree.ElementTree as ET
            names = {node.attrib.get("name") for node in ET.parse(ROOT / "app_src/res" / locale / "strings.xml").getroot()}
            self.assertTrue({"ui_language_title", "ui_language_system", "ui_language_english", "ui_language_russian", "ui_language_selected", "ui_language_hint"}.issubset(names))

    def test_android_default_geometry_matches_stream(self):
        geometry = driver_geometry()
        text = source(ANDROID)
        constants = {}
        for key in ("EYE_SIZE", "STREAM_WIDTH", "STREAM_HEIGHT"):
            constants[key] = product(initializer(text, key), constants)
        self.assertEqual(
            (constants["STREAM_WIDTH"], constants["STREAM_HEIGHT"]),
            (geometry["kStereoWidth"], geometry["kStereoHeight"]),
        )
        self.assertEqual(constants["STREAM_WIDTH"], 2 * constants["STREAM_HEIGHT"])
        worker = source(ROOT / "app_src/com/vrfusion/tracker/VideoWorker.java")
        self.assertRegex(
            worker,
            r"MediaFormat\.createVideoFormat\(\s*mime\s*,\s*StereoGeometry\.STREAM_WIDTH\s*,\s*"
            r"StereoGeometry\.STREAM_HEIGHT\s*\)",
            "MediaCodec must use the shared negotiated geometry as its initial dimensions",
        )


if __name__ == "__main__":
    unittest.main()
