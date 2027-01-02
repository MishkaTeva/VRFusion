#!/usr/bin/env python3
"""Android settings section navigation: exact static UI wiring, no device required.

The fixture checks the production layout/anchor/lifetime implementation, not a
mock assertion that a particular Android viewport or TalkBack actually scrolled.
"""
from pathlib import Path
import re
import unittest
import xml.etree.ElementTree as ET

from test_stereo_contract import java_block

ROOT = Path(__file__).resolve().parents[1]
MAIN = ROOT / "app_src/com/vrfusion/tracker/MainActivity.java"
EXPECTED_SECTIONS = (
    "ui_optics_section", "ui_interface_section", "ui_playback_section",
    "ui_tracking_section", "ui_camera_requested", "companion_title",
    "profile_identity_title", "imu_priority_title", "h2_pairing_title",
    "cable_turn_title", "power_diagnostics_title", "codec_advertisement_title",
    "codec_doctor_readback_title", "gyro_rest_title", "magnetic_title",
    "proximity_title", "vsync_callback_title",
)


def string_values(folder):
    root = ET.parse(ROOT / "app_src/res" / folder / "strings.xml").getroot()
    return {entry.attrib["name"]: "".join(entry.itertext())
            for entry in root.findall("string")}


class SettingsNavigationTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Strip comments so a textual explanation cannot satisfy a runtime gate.
        cls.java = re.sub(r"//[^\n]*", "", MAIN.read_text(encoding="utf-8-sig"))
        cls.panel = java_block(cls.java, r"\bSettingsPanel\(Dialog\s+dialog\)")

    def method(self, signature):
        return java_block(self.java, signature)

    def test_every_real_section_registers_one_exact_jump_and_return(self):
        sections = re.findall(r"addSection\(controls,R\.string\.(\w+)\);", self.panel)
        self.assertEqual(list(EXPECTED_SECTIONS), sections)
        self.assertEqual(len(sections), len(set(sections)))
        self.assertEqual(self.java.count("addSection(controls"), len(sections))
        heading = self.method(r"\bvoid addSection\(LinearLayout parent, int id\)")
        for statement in (
            "LinearLayoutheading=row();", "TextViewsection=label(text(id),",
            "heading.addView(section,", "back.setOnClickListener(v->returnToSectionIndex());",
            "heading.addView(back,", "parent.addView(heading);",
            "Buttonjump=createStyledButton(text(id),UI_CARD);",
            "jump.setOnClickListener(v->jumpToSettingsSection(heading,section));",
            "sectionDirectory.addView(jump);",
        ):
            self.assertIn(statement, heading)
        self.assertEqual(heading.count("sectionDirectory.addView(jump);"), 1)
        self.assertEqual(heading.count("parent.addView(heading);"), 1)
        self.assertLess(self.panel.index("controls.addView(sectionDirectory);"),
                        self.panel.index("addSection(controls,R.string.ui_optics_section);"))

    def test_wide_and_narrow_use_the_actual_existing_scroll_owner(self):
        self.assertIn("ScrollViewentirePanel=null;if(wide){contentView=root;}else{entirePanel=newScrollView(MainActivity.this);", self.panel)
        self.assertIn("entirePanel.addView(root,newScrollView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.WRAP_CONTENT));contentView=entirePanel;", self.panel)
        self.assertIn("sectionScroll=wide?controlsScroll:entirePanel;", self.panel)
        self.assertIn("if(wide)controlsScroll.addView(controls,newScrollView.LayoutParams(", self.panel)
        self.assertIn("body.addView(controlsScroll,newLinearLayout.LayoutParams(0,ViewGroup.LayoutParams.MATCH_PARENT,1.25f));", self.panel)
        self.assertIn("else{body.addView(controls,newLinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.WRAP_CONTENT));", self.panel)
        self.assertIn("controls.addView(sectionIndex);controls.addView(sectionDirectory);", self.panel)
        self.assertNotIn("root.addView(sectionDirectory)", self.panel)

    def test_directory_collapsed_default_and_user_toggles_only_directory(self):
        self.assertIn("sectionDirectory=column();sectionDirectory.setVisibility(View.GONE);", self.panel)
        self.assertIn("sectionIndex.setOnClickListener(v->{if(settingsNavigationAllowed())setSectionDirectoryVisible(sectionDirectory.getVisibility()!=View.VISIBLE);});", self.panel)
        visible = self.method(r"\bvoid setSectionDirectoryVisible\(boolean visible\)")
        self.assertEqual(visible, "sectionDirectory.setVisibility(visible?View.VISIBLE:View.GONE);"
                                 "Stringtitle=text(visible?R.string.settings_sections_hide:R.string.settings_sections_show);"
                                 "sectionIndex.setText(title);sectionIndex.setContentDescription(title);")
        self.assertEqual(self.panel.count("sectionDirectory.setVisibility("), 1)
        self.assertNotIn("sectionScroll.scrollTo", visible)

    def test_navigation_denies_stale_detached_hidden_and_other_window(self):
        allowed = self.method(r"\bboolean settingsNavigationAllowed\(\)")
        for gate in ("isAlive(MainActivity.this)", "videoResumed", "settingsPanel==this",
                     "settingsDialog==dialog", "dialog.isShowing()", "window!=null",
                     "window.getDecorView().getWindowVisibility()==View.VISIBLE",
                     "window.getDecorView().hasWindowFocus()", "proximityInteractiveUnlocked()",
                     "fullAlignmentView==null"):
            self.assertIn(gate, allowed)
        jump = self.method(r"\bvoid jumpToSettingsSection\(LinearLayout heading,TextView section\)")
        self.assertTrue(jump.startswith("if(!settingsNavigationAllowed()||sectionDirectory.getVisibility()!=View.VISIBLE||!heading.isAttachedToWindow()||!heading.isShown()||heading.getHeight()<=0)return;"))
        self.assertIn("while(ancestor!=null&&ancestor!=sectionScroll)ancestor=ancestor.getParent();if(ancestor!=sectionScroll)return;", jump)
        self.assertLess(jump.index("if(ancestor!=sectionScroll)return;"), jump.index("heading.getDrawingRect(target);"))
        back = self.method(r"\bvoid returnToSectionIndex\(\)")
        self.assertEqual(back, "if(!settingsNavigationAllowed())return;setSectionDirectoryVisible(true);focusSectionAnchor(sectionIndex,0);")

    def test_jump_measures_current_heading_does_not_collapse_or_queue_action(self):
        jump = self.method(r"\bvoid jumpToSettingsSection\(LinearLayout heading,TextView section\)")
        self.assertIn("heading.getDrawingRect(target);sectionScroll.offsetDescendantRectToMyCoords(heading,target);focusSectionAnchor(section,target.top);", jump)
        self.assertNotIn("setSectionDirectoryVisible", jump)
        self.assertNotIn("setVisibility(", jump)
        focus = self.method(r"\bvoid focusSectionAnchor\(View view,int top\)")
        self.assertIn("view.requestFocus();sectionScroll.scrollTo(0,Math.max(0,top));", focus)
        self.assertIn("manager!=null&&manager.isTouchExplorationEnabled()", focus)
        self.assertIn("view.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS,null);", focus)
        for block in (jump, focus, self.method(r"\bvoid returnToSectionIndex\(\)"),
                      self.method(r"\bvoid setSectionDirectoryVisible\(boolean visible\)")):
            for forbidden in ("performClick(", "ACTION_CLICK", "post(", "postDelayed(", "startActivity(",
                              "requestPermissions(", "setStreamVolume(", "toggleLocalMic(", "sendToPc(",
                              "getSharedPreferences(", "saveDisplaySettings(", "newAlertDialog", "newDialog(",
                              "dialog.dismiss(", "dismiss()", "cancelH2Pairing("):
                self.assertNotIn(forbidden, block)

    def test_localized_labels_heading_and_touch_target(self):
        en, ru = string_values("values"), string_values("values-ru")
        self.assertEqual(en["settings_title"], "VRFusion settings")
        self.assertEqual(ru["settings_title"], "Настройки VRFusion")
        for key in (*EXPECTED_SECTIONS, "settings_sections_show", "settings_sections_hide", "settings_sections_back"):
            self.assertTrue(en[key]); self.assertTrue(ru[key])
        heading = self.method(r"\bvoid addSection\(LinearLayout parent, int id\)")
        self.assertIn("section.setFocusableInTouchMode(true);section.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);if(Build.VERSION.SDK_INT>=28)section.setAccessibilityHeading(true);", heading)
        self.assertIn("back.setMinWidth(dp(48));back.setMaxLines(Integer.MAX_VALUE);", heading)
        self.assertIn("jump.setMaxLines(Integer.MAX_VALUE);", heading)
        button = self.method(r"\bButton createStyledButton\(String title, int color\)")
        self.assertIn("button.setMinHeight(dp(48));button.setMinimumHeight(dp(48));", button)
        self.assertIn("sectionIndex.setFocusableInTouchMode(true);", self.panel)


if __name__ == "__main__":
    unittest.main()
