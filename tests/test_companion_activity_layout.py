#!/usr/bin/env python3
"""Static wiring for the separate companion setup/pad layouts.

Actual Android rendering and input geometry require a device check. The JVM
CompanionProtocolTest independently exercises the presentation truth table and
neutral gesture transitions; this checks its use at the real UI boundary.
"""
from pathlib import Path
import re
import unittest

from test_stereo_contract import java_block

ROOT = Path(__file__).resolve().parents[1]
JAVA = ROOT / "app_src/com/vrfusion/tracker/CompanionActivity.java"
PRESENTATION = JAVA.with_name("CompanionPresentation.java")


class CompanionActivityLayoutTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.java = re.sub(r"//[^\n]*", "", JAVA.read_text(encoding="utf-8-sig"))
        cls.on_create = java_block(cls.java, r"\bvoid onCreate\(Bundle state\)")

    def method(self, signature):
        return java_block(self.java, signature)

    def test_setup_scroll_and_local_ime_resize(self):
        for statement in (
            "getWindow().clearFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);",
            "getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE|WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN);",
            "setupScroll=newScrollView(this);setupScroll.setFillViewport(true);",
            "setupScroll.addView(setup,newScrollView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.WRAP_CONTENT));",
            "root.addView(setupScroll,newFrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.MATCH_PARENT));",
            "setup.addView(title);", "setup.addView(help);", "setup.addView(setupStatus);",
            "challenge.setSaveEnabled(false);setup.addView(challenge,",
            "row.addView(arm,newLinearLayout.LayoutParams(0,ViewGroup.LayoutParams.WRAP_CONTENT,1));",
            "row.addView(createStopButton(),newLinearLayout.LayoutParams(0,ViewGroup.LayoutParams.WRAP_CONTENT,1));setup.addView(row);",
        ):
            self.assertIn(statement, self.on_create)
        self.assertNotIn("setup.addView(pad,", self.on_create)

    def test_connected_pad_uses_remaining_viewport_and_keeps_stop(self):
        for statement in (
            "padLayout=newLinearLayout(this);padLayout.setOrientation(LinearLayout.VERTICAL);padLayout.setVisibility(View.GONE);",
            "padHeader.addView(padStatus,newLinearLayout.LayoutParams(0,ViewGroup.LayoutParams.WRAP_CONTENT,1));",
            "padHeader.addView(createStopButton(),newLinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT,ViewGroup.LayoutParams.WRAP_CONTENT));",
            "padLayout.addView(padHeader);",
            "padLayout.addView(pad,newLinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,0,1));",
            "root.addView(padLayout,newFrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.MATCH_PARENT));",
        ):
            self.assertIn(statement, self.on_create)
        self.assertNotIn("padLayout.addView(challenge", self.on_create)
        self.assertNotIn("padLayout.addView(help", self.on_create)
        self.assertEqual(self.on_create.count("createStopButton()"), 2)
        stop = self.method(r"\bButton createStopButton\(\)")
        self.assertIn("stop.setMinHeight(dp(48));stop.setMinWidth(dp(48));", stop)
        self.assertIn("stop.setOnClickListener(v->{cancel();repaint(MainActivity.companionDecoderIdle());});", stop)

    def test_presentation_switch_neutralizes_before_layout(self):
        repaint = self.method(r"\bvoid repaint\(boolean idle\)")
        self.assertIn("CompanionGate.States=CompanionTransport.status(owner);booleanfocused=resumed&&hasWindowFocus();", repaint)
        self.assertIn("booleanshowPad=CompanionPresentation.showPad(s,idle,focused);", repaint)
        self.assertIn("arm.setEnabled(CompanionPresentation.canArm(s,idle,focused));challenge.setEnabled(CompanionPresentation.canEdit(s));", repaint)
        self.assertIn("TextViewstatus=showPad?padStatus:setupStatus;", repaint)
        transition = self.method(r"if\(showPad!=padVisible\)")
        self.assertIn("gesture.scope(false,now);CompanionTransport.touch(owner,0,0,false);padVisible=showPad;", transition)
        self.assertIn("setupScroll.setVisibility(showPad?View.GONE:View.VISIBLE);padLayout.setVisibility(showPad?View.VISIBLE:View.GONE);", transition)
        self.assertLess(transition.index("CompanionTransport.touch(owner,0,0,false);"), transition.index("setupScroll.setVisibility"))
        self.assertIn("gesture.scope(showPad&&padReady(),now);", repaint)
        self.assertNotIn("CompanionTransport.arm(", repaint)
        self.assertNotIn("requestPermissions(", repaint)

    def test_pad_requires_real_visible_laid_out_geometry_and_existing_authority(self):
        ready = self.method(r"\bboolean padReady\(\)")
        self.assertEqual(ready, "returnpadVisible&&padLayout.isShown()&&pad.isShown()&&pad.isLaidOut()"
                                "&&!padLayout.isLayoutRequested()&&!pad.isLayoutRequested()&&pad.getWidth()>0&&pad.getHeight()>0;")
        touch = self.method(r"\bboolean onTouchEvent\(MotionEvent event\)")
        self.assertIn("booleaneligible=resumed&&hasWindowFocus()&&padReady()&&CompanionRole.owns(owner)&&MainActivity.companionDecoderIdle()&&!VRFusionService.trackingBusy()&&CompanionProvider.interactiveUnlocked(CompanionActivity.this)&&CompanionTransport.status(owner)==CompanionGate.State.CONNECTED;", touch)
        self.assertLess(touch.index("gesture.event(kind,eligible,"), touch.index("CompanionTransport.touch(owner,gesture.x(),gesture.y(),gesture.active());"))
        size = self.method(r"\bvoid onSizeChanged\(int w,int h,int oldw,int oldh\)")
        self.assertIn("if(w!=oldw||h!=oldh){gesture.scope(false,android.os.SystemClock.uptimeMillis());CompanionTransport.touch(owner,0,0,false);invalidate();}", size)
        tick = self.method(r"\bvoid run\(\)")
        self.assertIn("if(!resumed||!CompanionRole.owns(owner)){cancel();return;}", tick)
        self.assertIn("if(!hasWindowFocus()||!idle){cancel();repaint(idle);}", tick)
        self.assertLess(tick.index("repaint(true);"), tick.index("CompanionTransport.touch(owner,gesture.x(),gesture.y(),gesture.active());"))
        self.assertIn("ui.postDelayed(this,20L);", tick)

    def test_no_new_authority_in_presentation_helper_and_explicit_arm_unchanged(self):
        pure = re.sub(r"\s+", "", PRESENTATION.read_text(encoding="utf-8-sig"))
        self.assertIn("returnstate==CompanionGate.State.OFF||state==CompanionGate.State.RETIRED;", pure)
        self.assertIn("returnidle&&focused&&canEdit(state);", pure)
        self.assertIn("returnidle&&focused&&state==CompanionGate.State.CONNECTED;", pure)
        for forbidden in ("android.", "CompanionTransport", "CompanionRole.owns", "VRFusionService", "newThread", "requestPermission"):
            self.assertNotIn(forbidden, pure)
        self.assertIn("arm.setOnClickListener(v->{if(!resumed||!hasWindowFocus()||!CompanionRole.owns(owner)||!MainActivity.companionDecoderIdle()||VRFusionService.trackingBusy()||!CompanionProvider.interactiveUnlocked(this))return;", self.on_create)
        self.assertIn("cancel();if(!CompanionTransport.arm(owner,code))", self.on_create)
        self.assertEqual(self.java.count("CompanionTransport.arm("), 1)


if __name__ == "__main__":
    unittest.main()
