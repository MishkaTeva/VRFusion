#!/usr/bin/env python3
"""Static source wiring only; real codec and UI hardware remain untested."""
from pathlib import Path
import re
import unittest
import xml.etree.ElementTree as ET
from test_stereo_contract import java_block

ROOT=Path(__file__).resolve().parents[1]
JAVA=ROOT/'app_src/com/vrfusion/tracker'
def code(file):
    s=(JAVA/file).read_text(encoding='utf-8-sig')
    return re.sub(r"//[^\n]*|/\*.*?\*/|\"(?:\\.|[^\"\\])*\"|'(?:\\.|[^'\\])*'",' ',s,flags=re.S)
def method(s,name):
    return java_block(s,r'(?m)^\s*(?:(?:private|public|protected|static|synchronized|final) )*[\w.<>]+\s+'+name+r'\s*\([^)]*\)')

class CodecDoctorRuntimeWiring(unittest.TestCase):
    def setUp(self):
        self.activity=code('MainActivity.java'); self.service=code('VRFusionService.java')
        self.flight=code('CodecDoctorDiagnosticFlight.java')
    def test_exact_local_stop_and_accepted_start(self):
        local=method(self.activity,'toggleTrackingService')
        self.assertIn('VIDEO_REQUESTS.localManualStop(SystemClock.elapsedRealtime())',local)
        self.assertIn('if(!dispatchTrackingIntent(intent)){trackingDispatchFeedback.failed(TrackingStartStatus.DispatchFailure.STOP,VRFusionService.trackingStartPhase(),SystemClock.elapsedRealtime());videoStopHandled(token);}',local)
        self.assertNotIn('confirmLocalStop',method(self.activity,'videoStopHandled'))
        ack=method(self.activity,'videoLocalStopAcknowledged')
        self.assertIn('VIDEO_REQUESTS.confirmLocalStop(token,SystemClock.elapsedRealtime())',ack)
        self.assertIn('VIDEO_REQUESTS.stopHandled(token)',ack)
        service=method(self.service,'onStartCommand')
        self.assertLess(service.index('stopTracking();MainActivity.videoLocalStopAcknowledged(stopToken)'),service.index('MainActivity.trackingStartAccepted()'))
        self.assertLess(service.index('MainActivity.trackingStartAccepted()'),service.index('finallongticket=startOrder.begin'))
        self.assertIn('VIDEO_REQUESTS.revokeDiagnosticAuthority()',method(self.activity,'trackingStartAccepted'))
        self.assertIn('CODEC_DOCTOR_FLIGHT.cancelCurrent()',method(self.activity,'trackingStartAccepted'))
    def test_only_explicit_local_scope_and_cleanup_before_result(self):
        compact=re.sub(r'\s+','',self.activity)
        self.assertEqual(compact.count('CODEC_DOCTOR_FLIGHT.begin('),1)
        self.assertEqual(compact.count('beginCodecDoctorReadback()'),2)
        self.assertIn('codecDoctorRead.setOnClickListener(v->beginCodecDoctorReadback())',compact)
        gate=method(self.activity,'codecDoctorVisibleIdle')
        for part in ('isAlive(MainActivity.this)','videoResumed','settingsPanel==this','settingsDialog==dialog',
                     'dialog.isShowing()','getWindowVisibility()==View.VISIBLE','hasWindowFocus()',
                     'codecDoctorRead.getGlobalVisibleRect(','proximityInteractiveUnlocked()',
                     '!VRFusionService.trackingBusy()','!VIDEO_REQUESTS.wanted()','videoWorker==null',
                     '!UPDATES.busy()','!CODEC_ADVERTISEMENT_FLIGHT.busy()','!POWER_DIAGNOSTICS_ACTIVE.get()'):
            self.assertIn(part,gate)
        self.assertIn('VIDEO.diagnosticAvailable()',method(self.activity,'codecDoctorCanBegin'))
        self.assertIn('VIDEO_REQUESTS.localStopReceipt()!=null',method(self.activity,'codecDoctorCanBegin'))
        begin=method(self.activity,'beginCodecDoctorReadback')
        self.assertLess(begin.index('scope.current()'),begin.index('CODEC_DOCTOR_FLIGHT.begin('))
        render=method(self.activity,'reconcileCodecDoctor')
        # A raw lease is not completion evidence. The UI obtains the one-shot
        # receipt only after terminal release, then revalidates the current
        # dialog/receipt and exact Gate completion before presenting anything.
        self.assertLess(render.index('ticket.release()!=null'),render.index('scope.completion=ticket.takeCompletion(now)'))
        self.assertLess(render.index('scope.completion=ticket.takeCompletion(now)'),render.index('scope.completed=scope.worker.resultFor(scope.completion,now)'))
        self.assertLess(render.index('scope.completed=scope.worker.resultFor(scope.completion,now)'),render.index('!scope.completion.current(ticket,now)'))
        self.assertLess(render.index('!scope.completion.current(ticket,now)'),render.index('setTextIfChanged(codecDoctorReport,'))
        self.assertNotIn('resultFor(ticket.lease',compact)
        self.assertIn('result.codecName!=null&&!result.codecName.isEmpty()&&result.matchedFrames==CodecDoctorAvcFixture.FRAME_COUNT',render)
        readback=code('CodecDoctorAvcReadback.java')
        self.assertRegex(readback,r'resultFor\(CodecDoctorDiagnosticFlight\.Completion\s+completion,long\s+now\)')
        self.assertIn('completion!=null&&completion.covers(owner,now)',method(readback,'resultFor'))
        take=method(self.flight,'takeCompletion')
        self.assertIn('if(completionTaken||!deliverable(now))returnnull',take)
        self.assertLess(take.index('completionTaken=true'),take.index('returnnewCompletion(this)'))
        deliver=method(self.flight,'deliverable')
        self.assertIn('release!=VideoSession.Gate.DiagnosticRelease.RETIRED',deliver)
        self.assertIn('!flight.gate.diagnosticCompletionCurrent(lease)',deliver)
        video=code('VideoSession.java')
        self.assertIn('completedDiagnostic==lease&&!lease.cancelled()&&diagnosticAvailable()',method(video,'diagnosticCompletionCurrent'))
        reap=method(video,'reapDiagnostic')
        self.assertLess(reap.index('lease.worker.getState()!=Thread.State.TERMINATED'),reap.index('lease.terminal&&lease.cleanupConfirmed'))
        self.assertLess(reap.index('lease.terminal&&lease.cleanupConfirmed'),reap.index('if(publish&&diagnosticAvailable())completedDiagnostic=lease'))
        self.assertIn('completedDiagnostic=null',method(video,'tryReserveDiagnostic'))
        self.assertIn('receipt==VIDEO_REQUESTS.localStopReceipt()',compact)
        self.assertIn('holder==videoHolder&&surface==renderSurface',compact)
    def test_lifecycle_and_diagnostics(self):
        for name in ('surfaceCreated','surfaceChanged','surfaceDestroyed','onPause','onStop','onDestroy',
                     'makeCurrentActivity','startVideoReceiver','stopVideoReceiver','checkForUpdatesAsync',
                     'openAvailableUpdate','videoFormatChanged','videoCodecChanged'):
            self.assertIn('cancelLocalCodecAdvertisement()',method(self.activity,name),name)
        self.assertIn('cancelCodecDoctorReadback()',method(self.activity,'cancelLocalCodecAdvertisement'))
        show=method(self.activity,'showSettingsDialog')
        self.assertIn('panel.clearCodecDoctorView()',show)
        self.assertIn('cancelLocalCodecAdvertisement()',show)
        for name in ('codecAdvertisementAllowed','gyroRestAllowed','proximityAllowed'):
            self.assertIn('!CODEC_DOCTOR_FLIGHT.busy()',method(self.activity,name),name)
        self.assertIn('CODEC_DOCTOR_FLIGHT.cancel(scope.ticket)',method(self.activity,'clearCodecDoctorView'))
    def test_process_reaper_precedes_native_worker(self):
        begin=method(self.flight,'begin')
        self.assertLess(begin.index('launcher.launch('),begin.index('gate.startDiagnostic('))
        self.assertIn('cancel(ticket);active=null;ticket.attempted.countDown();returnnull',begin)
        reaper=method(self.flight,'reap')
        self.assertIn('ticket.lease.awaitWorkerTermination(200)',reaper)
        self.assertIn('gate.reapDiagnostic(ticket.lease)',reaper)
        self.assertIn('if(outcome==VideoSession.Gate.DiagnosticRelease.PENDING)return',reaper)
        self.assertNotRegex(self.flight,r'android\.|Activity\s+|Thread\.stop')
    def test_translations(self):
        ids=[]
        for lang in ('values','values-ru'):
            root=ET.parse(ROOT/'app_src/res'/lang/'strings.xml').getroot()
            ids.append({e.attrib['name'] for e in root.findall('string') if e.attrib.get('name','').startswith('codec_doctor_readback_')})
        self.assertEqual(ids[0],ids[1]); self.assertEqual(len(ids[0]),11)

if __name__=='__main__':unittest.main()
