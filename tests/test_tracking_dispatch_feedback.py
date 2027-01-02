#!/usr/bin/env python3
"""Local Android tracking dispatch rejection feedback, not a service receipt."""
from pathlib import Path
import re
import unittest
import xml.etree.ElementTree as ET

from test_stereo_contract import java_block

ROOT = Path(__file__).resolve().parents[1]
JAVA = ROOT / "app_src/com/vrfusion/tracker/MainActivity.java"
MODEL = JAVA.with_name("TrackingStartStatus.java")


class TrackingDispatchFeedbackTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.java = re.sub(r"//[^\n]*", "", JAVA.read_text(encoding="utf-8-sig"))
        cls.model = re.sub(r"//[^\n]*", "", MODEL.read_text(encoding="utf-8-sig"))

    def method(self, signature):
        return java_block(self.java, signature)

    def test_only_explicit_rejected_tracking_dispatch_records_failure(self):
        toggle = self.method(r"\bvoid toggleTrackingService\(\)")
        self.assertIn("ButtonActionaction=VIDEO_REQUESTS.clickAction(startButtonAction,VRFusionService.isServiceActive);if(action==null){updateStartButton();return;}trackingDispatchFeedback.clear();", toggle)
        self.assertLess(toggle.index("trackingDispatchFeedback.clear();"), toggle.index("TrackingDestination.normalize(raw)"))
        self.assertIn("if(!dispatchTrackingIntent(intent)){trackingDispatchFeedback.failed(TrackingStartStatus.DispatchFailure.STOP,VRFusionService.trackingStartPhase(),SystemClock.elapsedRealtime());videoStopHandled(token);}", toggle)
        self.assertIn("booleandispatched=dispatchTrackingIntent(intent);if(!dispatched)cancelImuPriorityConsent();if(!dispatched)trackingDispatchFeedback.failed(TrackingStartStatus.DispatchFailure.START,VRFusionService.trackingStartPhase(),SystemClock.elapsedRealtime());", toggle)
        self.assertIn("if(dispatched&&VIDEO_REQUESTS.acceptedStart())startVideoReceiver();", toggle)
        self.assertEqual(self.java.count("trackingDispatchFeedback.failed("), 2)
        self.assertNotIn("confirmLocalStop(", toggle)

    def test_actual_dispatch_and_generic_stop_cleanup_stay_authoritative(self):
        dispatch = self.method(r"\bboolean dispatchTrackingIntent\(Intent intent\)")
        self.assertIn("?startForegroundService(intent):startService(intent))!=null)returntrue;", dispatch)
        self.assertIn("catch(RuntimeExceptionfailure)", dispatch)
        self.assertIn("returnfalse;", dispatch)
        self.assertNotIn("trackingDispatchFeedback", dispatch)
        stop = self.method(r"\bvoid videoStopHandled\(long token\)")
        self.assertIn("VIDEO_REQUESTS.stopHandled(token);", stop)
        self.assertNotIn("confirmLocalStop(", stop)
        for file in ("VRFusionService.java", "VideoSession.java"):
            self.assertNotIn("trackingDispatchFeedback", JAVA.with_name(file).read_text(encoding="utf-8-sig"))

    def test_status_uses_current_service_observation_without_repeated_announce(self):
        status = self.method(r"\bvoid updateTrackingStartStatus\(\)")
        self.assertIn("TrackingStartStatus.Phasephase=VRFusionService.trackingStartPhase();booleanrunning=VRFusionService.isServiceActive;", status)
        self.assertIn("trackingDispatchFeedback.current(phase,running,SystemClock.elapsedRealtime());", status)
        self.assertIn("if(dispatchFailure==TrackingStartStatus.DispatchFailure.START){label=R.string.tracking_dispatch_start_failed;color=UI_WARN;}", status)
        self.assertIn("elseif(dispatchFailure==TrackingStartStatus.DispatchFailure.STOP){label=R.string.tracking_dispatch_stop_failed;color=UI_WARN;}", status)
        self.assertIn("setTextIfChanged(trackingStartStatus,text(label));", status)
        self.assertIn("LocalHandoffStatus.Statelocal=observeLocalHandoff();", status)
        bottom = self.method(r"\bLinearLayout buildBottomControls\(String restoredManualDraft\)")
        self.assertIn("trackingStartStatus.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);", bottom)
        self.assertNotIn("trackingStartStatus.setMaxLines(2)", bottom)
        self.assertIn("ipInput.setError(null);trackingDispatchFeedback.clearStart();cancelImuPriorityConsent();cancelH2Pairing();", bottom)
        self.assertIn("if(view!=null&&!value.contentEquals(view.getText()))view.setText(value);", self.method(r"\bvoid setTextIfChanged\(TextView view, String value\)"))
        self.assertNotIn("announceForAccessibility(", status)

    def test_receipt_is_activity_local_and_side_effect_free(self):
        self.assertIn("privatefinalTrackingStartStatus.LocalDispatchFeedbacktrackingDispatchFeedback=newTrackingStartStatus.LocalDispatchFeedback();", re.sub(r"\s+", "", self.java))
        model = java_block(self.model, r"\bstatic final class LocalDispatchFeedback")
        self.assertIn("if(now<0||now<high){clear();returnfalse;}", model)
        self.assertIn("now-failedAt>=ERROR_TTL_MS", model)
        self.assertIn("failure==DispatchFailure.STOP&&!running", model)
        self.assertIn("phase==Phase.STARTING||phase==Phase.RESOLVING||phase==Phase.ACTIVE", model)
        for forbidden in ("VRFusionService", "VideoSession", "Intent", "startService(", "requestPermissions(", "getSharedPreferences(", "confirmLocalStop(", "sendUdpToDriver("):
            self.assertNotIn(forbidden, model)
        self.assertNotIn("trackingDispatchFeedback", self.method(r"\bvoid onSaveInstanceState\(Bundle state\)"))

    def test_bilingual_explicit_non_ack_labels(self):
        def strings(directory):
            return {e.attrib["name"]: "".join(e.itertext()) for e in ET.parse(ROOT / "app_src/res" / directory / "strings.xml").getroot().findall("string")}
        en, ru = strings("values"), strings("values-ru")
        self.assertEqual(en["tracking_dispatch_start_failed"], "Start request not accepted. Tap Start to retry.")
        self.assertEqual(en["tracking_dispatch_stop_failed"], "Stop request not accepted. Tracking may still be running.")
        self.assertEqual(ru["tracking_dispatch_start_failed"], "Запрос запуска не принят. Нажми «Старт» ещё раз.")
        self.assertEqual(ru["tracking_dispatch_stop_failed"], "Запрос остановки не принят. Трекинг может продолжаться.")


if __name__ == "__main__":
    unittest.main()
