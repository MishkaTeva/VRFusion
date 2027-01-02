#!/usr/bin/env python3
"""Android optics adjustment UI wiring; JVM session test covers save intent.

No Android device, input injection, driver commands or preference writes here.
"""
from pathlib import Path
import re
import unittest

from test_stereo_contract import java_block

ROOT = Path(__file__).resolve().parents[1]
JAVA = ROOT / "app_src/com/vrfusion/tracker/MainActivity.java"
SESSION = JAVA.with_name("AdjustmentInputSession.java")


class AdjustmentInputWiringTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.java = re.sub(r"//[^\n]*", "", JAVA.read_text(encoding="utf-8-sig"))
        cls.row = java_block(cls.java, r"\bfinal class AdjustmentRow")

    def method(self, signature):
        return java_block(self.java, signature)

    def test_native_user_progress_and_touch_lifecycle_use_persistence_session(self):
        self.assertIn("finalAdjustmentInputSessioninput=newAdjustmentInputSession();", self.row)
        progress = self.method(r"\bvoid onProgressChanged\(SeekBar bar, int progress, boolean fromUser\)")
        self.assertEqual(progress, "if(!fromUser||refreshing)return;"
                                   "if(!adjustmentInputAllowed(slider)){refresh();return;}"
                                   "persistAdjustmentIfCurrent(input.changed(change(min+progress)));")
        start = self.method(r"\bvoid onStartTrackingTouch\(SeekBar bar\)\s+")
        self.assertEqual(start, "if(adjustmentInputAllowed(slider))input.beginTouch();")
        stop = self.method(r"\bvoid onStopTrackingTouch\(SeekBar bar\)\s+")
        self.assertEqual(stop, "persistAdjustmentIfCurrent(input.finishTouch());")
        self.assertIn("slider.setSaveEnabled(false);", self.row)
        self.assertNotIn("saveDisplaySettings()", self.row)

    def test_keyboard_buttons_and_accessibility_scroll_share_existing_step(self):
        self.assertIn("slider.setKeyProgressIncrement(step);", self.row)
        self.assertIn("minus.setOnClickListener(v->stepBy(minus,-step));plus.setOnClickListener(v->stepBy(plus,step));", self.row)
        a11y = self.method(r"\bboolean performAccessibilityAction\(int action,Bundle args\)")
        self.assertEqual(a11y, "if(action==AccessibilityNodeInfo.ACTION_SCROLL_FORWARD||action==AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD)"
                               "returnstepBy(this,action==AccessibilityNodeInfo.ACTION_SCROLL_FORWARD?step:-step);"
                               "returnsuper.performAccessibilityAction(action,args);")
        step = self.method(r"\bboolean stepBy\(View control,int delta\)")
        self.assertEqual(step, "if(!adjustmentInputAllowed(control))returnfalse;booleanchanged=change(get.getAsInt()+delta);"
                               "persistAdjustmentIfCurrent(input.discrete(changed));returnchanged;")

    def test_existing_clamped_setters_and_driver_command_stay_in_place(self):
        change = self.method(r"\bboolean change\(int requested\)")
        self.assertEqual(change, "intnext=Math.max(min,Math.min(max,requested));if(next==get.getAsInt())returnfalse;"
                                 "clearRecipeRollback();set.accept(next);applyDisplaySettings();returntrue;")
        panel = self.method(r"\bSettingsPanel\(Dialog dialog\)")
        for setter in (
            'addAdjustment(controls,R.string.ui_picture_scale,50,150,5,()->Math.round(eyeScale*100),v->eyeScale=v/100f,"%",false);',
            'addAdjustment(controls,R.string.ui_vertical_offset,-400,400,10,()->eyeOffsetY,v->eyeOffsetY=v,"px",true);',
            'addAdjustment(controls,R.string.ui_eye_shift,-100,100,2,()->eyeSepX,v->{eyeSepX=v;VRFusionService.sendUdpToDriver("SET_IPD_SHIFT"+v);},"px",true);',
            'addAdjustment(controls,R.string.ui_screen_divider,0,200,2,()->dividerWidth,v->dividerWidth=v,"px",false);',
            'addAdjustment(controls,R.string.ui_hud_scale,50,160,5,()->Math.round(uiScale*100),v->uiScale=v/100f,"%",false);',
        ):
            self.assertIn(setter,panel)
        self.assertNotIn("sendUdpToDriver(", self.row)

    def test_actual_units_and_programmatic_refresh_no_write(self):
        self.assertIn('Stringdisplayed=(signed&&current>0?"+":"")+current+unit;',self.row)
        self.assertIn("setTextIfChanged(value,displayed);", self.row)
        self.assertIn("if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.R){if(!TextUtils.equals(slider.getStateDescription(),displayed))slider.setStateDescription(displayed);}", self.row)
        self.assertIn('else{Stringaccessible=title+":"+displayed;if(!TextUtils.equals(slider.getContentDescription(),accessible))slider.setContentDescription(accessible);}', self.row)
        refresh = self.row[self.row.index("voidrefresh(){"):]
        for forbidden in ("saveDisplaySettings(", "persistAdjustmentIfCurrent(", "set.accept(", "input.changed(", "sendUdpToDriver("):
            self.assertNotIn(forbidden, refresh)
        self.assertIn("slider.setProgress(current-min);", refresh)

    def test_exact_live_panel_gate_and_interrupted_drag_flush(self):
        allowed = self.method(r"\bboolean adjustmentInputAllowed\(View control\)")
        self.assertEqual(allowed, "return!refreshing&&settingsNavigationAllowed()&&control.isEnabled()&&control.isShown()&&control.getGlobalVisibleRect(newandroid.graphics.Rect());")
        owner = self.method(r"\bboolean settingsNavigationAllowed\(\)")
        for gate in ("isAlive(MainActivity.this)", "videoResumed", "settingsPanel==this", "settingsDialog==dialog", "dialog.isShowing()", "window.getDecorView().hasWindowFocus()", "proximityInteractiveUnlocked()", "fullAlignmentView==null"):
            self.assertIn(gate, owner)
        persist = self.method(r"\bvoid persistAdjustmentIfCurrent\(boolean requested\)")
        self.assertEqual(persist, "if(requested&&activeMainActivity==MainActivity.this&&settingsPanel==this&&settingsDialog==dialog)saveDisplaySettings();")
        finish = self.method(r"\bvoid finishAdjustmentInputs\(\)")
        self.assertEqual(finish, "booleandirty=false;for(AdjustmentRowrow:adjustments)dirty|=row.input.finishTouch();persistAdjustmentIfCurrent(dirty);")
        dialog = self.method(r"\bvoid showSettingsDialog\(\)")
        self.assertIn("if(!hasFocus&&settingsPanel==panel&&settingsDialog==dialog){panel.finishAdjustmentInputs();", dialog)
        self.assertIn("dialog.setOnDismissListener(d->{panel.clearCodecAdvertisementView();panel.clearCodecDoctorView();panel.clearCalibrationPreviews();panel.finishAdjustmentInputs();", dialog)
        self.assertLess(dialog.index("panel.clearCalibrationPreviews();panel.finishAdjustmentInputs();"),dialog.index("settingsDialog=null;settingsPanel=null;"))
        pause = self.method(r"\bvoid onPause\(\)")
        self.assertLess(pause.index("if(settingsPanel!=null)settingsPanel.finishAdjustmentInputs();"), pause.index("videoResumed=false;"))
        switch = self.method(r"\bvoid makeCurrentActivity\(\)")
        self.assertLess(switch.index("previous.settingsPanel.finishAdjustmentInputs();"), switch.index("activeMainActivity=this;"))

    def test_session_is_only_save_intent_no_settings_or_device_authority(self):
        pure = re.sub(r"\s+", "", SESSION.read_text(encoding="utf-8-sig"))
        self.assertIn("voidbeginTouch(){touching=true;}", pure)
        self.assertIn("if(!changed)returnfalse;if(touching){dirty=true;returnfalse;}returntrue;", pure)
        self.assertIn("booleandiscrete(booleanchanged){if(changed)dirty=false;returnchanged;}", pure)
        self.assertIn("booleanpersist=dirty;touching=false;dirty=false;returnpersist;", pure)
        for forbidden in ("android.", "VRFusionService", "SharedPreferences", "saveDisplaySettings", "AudioTrack", "setVolume", "requestPermission", "sendUdpToDriver"):
            self.assertNotIn(forbidden, pure)


if __name__ == "__main__":
    unittest.main()
