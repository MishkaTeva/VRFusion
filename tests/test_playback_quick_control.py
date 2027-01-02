#!/usr/bin/env python3
"""Static quick playback latch UI contract; no native audio or device is used."""
from pathlib import Path
import re
import unittest
import xml.etree.ElementTree as ET

from test_stereo_contract import java_block

ROOT = Path(__file__).resolve().parents[1]
JAVA = ROOT / "app_src/com/vrfusion/tracker/MainActivity.java"
MUTE = JAVA.with_name("PlaybackMute.java")


class PlaybackQuickControlTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.java = re.sub(r"//[^\n]*", "", JAVA.read_text(encoding="utf-8-sig"))
        cls.mute = re.sub(r"//[^\n]*", "", MUTE.read_text(encoding="utf-8-sig"))

    def method(self, signature):
        return java_block(self.java, signature)

    def test_explicit_quick_control_next_to_separate_mic_and_responsive_rows(self):
        bar = self.method(r"\bLinearLayout buildBottomControls\(String restoredManualDraft\)")
        self.assertIn("micBtn=createStyledButton(text(R.string.button_mic),UI_CARD);playbackBtn=createStyledButton(text(R.string.button_playback_unmuted),UI_CARD);", bar)
        self.assertIn("for(Buttonbutton:newButton[]{centerBtn,micBtn,playbackBtn,hudBtn,flipBtn,settingsBtn,camBtn}){button.setOnClickListener(this);addWeighted(primaryActions,button,1f);}", bar)
        self.assertIn("refreshQuickPlayback();returnbar;", bar)
        fit = self.method(r"\bvoid fitControlBar\(\)")
        self.assertIn("booleanwantCompact=width<dp(720*Math.max(1f,systemFont));", fit)
        self.assertIn("newButton[]{flipBtn,settingsBtn,camBtn}", fit)
        self.assertIn("addWeighted(compactActions?secondaryActions:primaryActions,button,1f)", fit)
        self.assertIn("newButton[]{startBtn,centerBtn,micBtn,playbackBtn,hudBtn,flipBtn,settingsBtn,camBtn,updateBtn}", fit)
        touch = self.method(r"\bButton createStyledButton\(String title, int color\)")
        self.assertIn("button.setMinHeight(dp(48));button.setMinimumHeight(dp(48));", touch)
        click = self.method(r"\bvoid onClick\(View v\)")
        self.assertIn("elseif(v==micBtn){toggleMicrophone();}elseif(v==playbackBtn){toggleQuickPlayback();}", click)

    def test_exact_focused_visible_local_hud_action_not_settings_or_locked(self):
        allowed = self.method(r"\bboolean quickPlaybackAllowed\(\)")
        for gate in ("android.os.Looper.myLooper()==android.os.Looper.getMainLooper()", "isAlive(this)", "videoResumed", "isHudVisible", "hasWindowFocus()", "proximityInteractiveUnlocked()", "settingsDialog==null", "settingsPanel==null", "cameraDialog==null", "!UPDATES.busy()", "playbackBtn!=null", "playbackBtn.isShown()", "playbackBtn.getGlobalVisibleRect("):
            self.assertIn(gate, allowed)
        action = self.method(r"\bvoid toggleQuickPlayback\(\)")
        self.assertEqual(action, "if(!quickPlaybackAllowed())return;if(!PLAYBACK_MUTE.toggleLocalIf(displayedPlaybackLocalRevision)){refreshQuickPlayback();return;}notifyPlaybackMuteState();")
        for forbidden in ("toggleMicrophone", "toggleRemote", "setRemote", "setLocalGain", "setVolume", "setStreamVolume", "startAudioSession", "requestPermission", "saveDisplaySettings", "getSharedPreferences", "sendUdpToDriver"):
            self.assertNotIn(forbidden,action+allowed)

    def test_local_revision_atomic_and_independent_effective_audio_epoch(self):
        toggle = java_block(self.mute,r"\bboolean toggleLocalIf\(Object displayedRevision\)")
        self.assertEqual(toggle,"if(state.localRevision!=displayedRevision)returnfalse;returnupdate(!state.local,state.remote,state.gainPercent);")
        update = java_block(self.mute,r"\bboolean update\(boolean local,boolean remote,int percent\)")
        self.assertIn("effective!=prior.muted()?newObject():prior.epoch,local!=prior.local?newObject():prior.localRevision", update)
        state = java_block(self.mute,r"\bQuickState quickState\(\)")
        self.assertEqual(state,"returnlocal?(remote?QuickState.BOTH_MUTED:QuickState.LOCAL_MUTED):remote?QuickState.REMOTE_MUTED:gainPercent==0?QuickState.ZERO_GAIN:QuickState.UNMUTED;")
        self.assertIn("synchronizedbooleantoggleLocalIf",re.sub(r"\s+","",self.mute))

    def test_accessible_actual_mute_reason_display_never_claims_connection(self):
        update = self.method(r"\bvoid refreshQuickPlayback\(\)")
        for token in ("PlaybackMute.Snapshotmute=playbackMuteState();", "switch(mute.quickState())", "R.string.button_playback_unmuted", "R.string.button_playback_local", "R.string.button_playback_remote", "R.string.button_playback_both", "R.string.button_playback_zero", "displayedPlaybackLocalRevision=mute.localRevision;", "mute.local?R.string.ui_playback_clear_local_mute:R.string.ui_playback_local_mute", "playbackMuteText(mute)", "if(mute.gainPercent==0&&(mute.local||mute.remote))", "R.string.ui_playback_muted_gain"):
            self.assertIn(token,update)
        self.assertIn("if(!TextUtils.equals(playbackBtn.getContentDescription(),accessible))playbackBtn.setContentDescription(accessible);",update)
        self.assertIn("colorButton(playbackBtn,mute.muted()?UI_WARN:UI_CARD);",update)
        for forbidden in ("isMicActive(", "isPlaybackActive(", "setLocal(", "setLocalGain(", "setVolume(", "postDelayed(", "getRoutedDevice("):
            self.assertNotIn(forbidden,update)

    def test_existing_refresh_and_remote_notice_update_quick_control(self):
        self.assertIn("refreshQuickPlayback();",self.method(r"\bvoid refreshControlStates\(\)"))
        self.assertIn("refreshQuickPlayback();",self.method(r"\bvoid refreshPlaybackMute\(\)"))
        notify=self.method(r"\bvoid notifyPlaybackMuteState\(\)")
        self.assertIn("if(activity.settingsPanel!=null)activity.settingsPanel.refreshPlaybackMute();elseactivity.refreshQuickPlayback();",notify)
        self.assertIn("activity.showCenteredNotice(activity.playbackMuteText(playbackMuteState()));",notify)
        remote=self.method(r"\bvoid setPhoneAudioMute\(final boolean mute\)")
        self.assertIn("PLAYBACK_MUTE.setRemote(mute);notifyPlaybackMuteState();",remote)
        self.assertNotIn("toggleLocalIf",remote+notify)

    def test_bilingual_action_and_state_labels(self):
        def strings(directory):
            return {e.attrib["name"]: "".join(e.itertext()) for e in ET.parse(ROOT / "app_src/res" / directory / "strings.xml").getroot().findall("string")}
        en,ru=strings("values"),strings("values-ru")
        labels=["button_playback_unmuted","button_playback_local","button_playback_remote","button_playback_both","button_playback_zero","ui_playback_clear_local_mute"]
        self.assertEqual(len({en[key] for key in labels}),len(labels));self.assertEqual(len({ru[key] for key in labels}),len(labels))
        self.assertEqual(en["button_playback_unmuted"],"Sound: unmuted")
        self.assertEqual(ru["button_playback_unmuted"],"Звук: разрешён")
        self.assertIn("local",en["ui_playback_clear_local_mute"].lower())
        self.assertIn("локальное",ru["ui_playback_clear_local_mute"])


if __name__ == "__main__":
    unittest.main()
