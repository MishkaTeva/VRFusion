#!/usr/bin/env python3
"""Local display-reset review/confirmation wiring; no Android runtime or driver."""
from pathlib import Path
import re
import unittest
import xml.etree.ElementTree as ET
from test_stereo_contract import java_block

ROOT=Path(__file__).resolve().parents[1]
JAVA=ROOT/'app_src/com/vrfusion/tracker/MainActivity.java'
HELPER=JAVA.with_name('DisplayResetReview.java')


class DisplayResetReviewWiringTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.java=re.sub(r'//[^\n]*','',JAVA.read_text(encoding='utf-8-sig'))
        cls.helper=re.sub(r'//[^\n]*','',HELPER.read_text(encoding='utf-8-sig'))

    def method(self,signature):
        return java_block(self.java,signature)

    def test_only_local_footer_requires_review_existing_remote_still_direct(self):
        flat=re.sub(r'\s+','',self.java)
        self.assertIn('Buttonreset=createStyledButton(text(R.string.settings_reset),UI_WARN);reset.setOnClickListener(v->openDisplayResetReview(reset));',flat)
        self.assertNotIn('reset.setOnClickListener(v->resetDisplayDefaults());',flat)
        remote=self.method(r'\bclass ResetDefaultsTask implements Runnable')
        self.assertIn('if(activeMainActivity==act)act.resetDisplayDefaults();',remote)
        self.assertEqual(self.method(r'\bvoid resetToDefaults\(\)'), 'MainActivityactivity=activeMainActivity;if(activity!=null){activity.runOnUiThread(newResetDefaultsTask(activity));}')
        confirm=self.method(r'\bvoid confirmDisplayReset\(AlertDialog review,DisplayResetReview.Ticket ticket\)')
        self.assertIn('if(displayResetDialog!=review||displayResetTicket!=ticket)return;',confirm)
        self.assertIn('if(!displayReset.consume(ticket,this,review,displayResetScope(),displayResetState(),displayResetConfirmAllowed(review),SystemClock.elapsedRealtime())){rejectDisplayResetReview();return;}',confirm)
        self.assertTrue(confirm.endswith('closeDisplayResetReview();resetDisplayDefaults();'))
        self.assertEqual(flat.count('resetDisplayDefaults();'),2)

    def test_exact_snapshot_and_default_rows_match_existing_reset_semantics(self):
        snapshot=self.method(r'\bDisplayResetReview.State displayResetState\(\)')
        self.assertEqual(snapshot,'returnnewDisplayResetReview.State(eyeScale,uiScale,eyeOffsetY,dividerWidth,eyeSepX,shadePercent,camMode,linkRenderScale,VRFusionService.invertRoll,VRFusionService.flipYaw180,autoRecenterOnVideo);')
        reset=self.method(r'\bvoid resetDisplayDefaults\(\)')
        for required in ('clearShade();','eyeScale=1f;','uiScale=1f;','eyeOffsetY=dividerWidth=eyeSepX=0;','linkRenderScale=true;','VRFusionService.invertRoll=false;','VRFusionService.flipYaw180=false;','autoRecenterOnVideo=true;','selectCamMode(0,true);','VRFusionService.sendUdpToDriver("SET_IPD_SHIFT0");','manualRecenter();','applyDisplaySettings();','saveDisplaySettings();','refreshControlStates();'):
            self.assertIn(required,reset)
        self.assertIn('shadePercent=0;',self.method(r'\bvoid clearShade\(\)'))
        self.assertIn('DEFAULTS=newState(1f,1f,0,0,0,0,0,true,false,false,true);',re.sub(r'\s+','',self.helper))
        review=self.method(r'\bvoid populateResetReview\(LinearLayout list,DisplayResetReview.State before\)')
        self.assertIn('DisplayResetReview.Stateafter=DisplayResetReview.DEFAULTS;',review)
        self.assertIn('text(R.string.display_reset_effects)',review)
        self.assertEqual(review.count('addResetRow(list,'),11)
        for field in ('picture','hud','vertical','divider','shift','shade','camera','link','roll','flip','auto'):
            self.assertIn('before.'+field,review);self.assertIn('after.'+field,review)
        self.assertNotIn('destination',review)

    def test_scrollable_modal_and_exact_focused_visible_confirmation(self):
        open_method=self.method(r'\bvoid openDisplayResetReview\(Button reset\)')
        for required in ('!displayResetBaseAllowed()','!settingsNavigationAllowed()','!reset.isShown()','!reset.getGlobalVisibleRect(',
                         'finishAdjustmentInputs();DisplayResetReview.Statebefore=displayResetState();','ScrollViewscroll=newScrollView(MainActivity.this);','populateResetReview(list,before);scroll.addView(list,newScrollView.LayoutParams(-1,-2));',
                         '.setTitle(text(R.string.display_reset_title)).setView(scroll)', '.setNegativeButton(text(R.string.portable_optics_cancel),(d,w)->closeDisplayResetReview())',
                         '.setPositiveButton(text(R.string.display_reset_confirm),null)', 'displayReset.open(this,review,scope,before,displayResetBaseAllowed(),SystemClock.elapsedRealtime())',
                         'confirm.setMinHeight(dp(48));cancel.setMinHeight(dp(48));','confirm.setOnClickListener(v->confirmDisplayReset(review,ticket));',
                         'displayResetTimeout=()->{if(displayResetDialog==review)rejectDisplayResetReview();};','!uiHandler.postDelayed(displayResetTimeout,DisplayResetReview.LIMIT_MS)'):
            self.assertIn(required,open_method)
        for forbidden in ('resetDisplayDefaults();','sendUdpToDriver(','manualRecenter();','saveDisplaySettings();'):
            self.assertNotIn(forbidden,open_method)
        base=self.method(r'\bboolean displayResetBaseAllowed\(\)')
        for required in ('Looper.myLooper()==Looper.getMainLooper()','isAlive(MainActivity.this)','videoResumed','settingsPanel==this','settingsDialog==dialog','dialog.isShowing()','window.getDecorView().getWindowVisibility()==View.VISIBLE','fullAlignmentView==null','cameraDialog==null','!UPDATES.busy()','h2SurfaceFence==null','!CompanionRole.active()','proximityInteractiveUnlocked()'):
            self.assertIn(required,base)
        accept=self.method(r'\bboolean displayResetConfirmAllowed\(AlertDialog review\)')
        for required in ('review!=null','displayResetBaseAllowed()','displayResetDialog==review','review.isShowing()','window.getDecorView().getWindowVisibility()==View.VISIBLE','window.getDecorView().hasWindowFocus()','confirm.isShown()','confirm.getGlobalVisibleRect('):
            self.assertIn(required,accept)

    def test_current_tracking_scope_and_session_epoch_invalidation(self):
        scope=self.method(r'\bDisplayResetReview.Scope displayResetScope\(\)')
        for token in ('VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.STOPPING','VRFusionService.localTrackingForHandoff()','VRFusionService.activeService','VRFusionService.getTrackingDestination()',
                      'observed==LocalHandoffStatus.Tracking.ACTIVE&&VRFusionService.isServiceActive&&service!=null&&!destination.isEmpty()',
                      'observed==LocalHandoffStatus.Tracking.INACTIVE&&!VRFusionService.isServiceActive&&destination.isEmpty()',
                      'newDisplayResetReview.Scope(displayResetGeneration,service,true,destination)','newDisplayResetReview.Scope(displayResetGeneration,service,false,destination)','returnnull;'):
            self.assertIn(token,scope)
        self.assertEqual(self.method(r'\bvoid retireDisplayResetTracking\(\)'),'displayResetGeneration=newObject();if(settingsPanel!=null)settingsPanel.closeDisplayResetReview();')
        for signature in (r'\bvoid trackingStartAccepted\(\)',r'\bvoid videoLocalStopAcknowledged\(long token\)',r'\bvoid videoStopHandled\(long token\)',r'\bvoid pcSessionVideoStopped\(\)',r'\bvoid explicitVideoStart\(\)'):
            self.assertIn('activity.retireDisplayResetTracking();',self.method(signature),signature)
        for signature in (r'\bvoid onPause\(\)',r'\bvoid onStop\(\)',r'\bvoid onDestroy\(\)',r'\bvoid videoScreenChanged\(boolean interactive\)',r'\bvoid makeCurrentActivity\(\)',r'\bvoid showSettingsDialog\(\)',r'\bvoid resetDisplayDefaults\(\)'):
            self.assertIn('closeDisplayResetReview();',self.method(signature),signature)

    def test_changes_and_focus_retire_without_reset_and_cleanup_all_observers(self):
        open_method=self.method(r'\bvoid openDisplayResetReview\(Button reset\)')
        self.assertIn('displayResetPrefs.registerOnSharedPreferenceChangeListener(displayResetPrefListener);',open_method)
        self.assertIn('if(displayResetDialog==review&&displayResetPreference(key))rejectDisplayResetReview();',open_method)
        self.assertIn('elseif(displayResetHadFocus)closeDisplayResetReview();',open_method)
        self.assertIn('review.setOnDismissListener(d->{if(displayResetDialog==review)closeDisplayResetReview();});',open_method)
        for signature in (r'\bvoid saveDisplaySettings\(\)',r'\bvoid applyDisplaySettings\(\)',r'\bvoid refreshSwitchStates\(\)'):
            self.assertIn('reconcileDisplayReset();',self.method(signature))
        reconcile=self.method(r'\bvoid reconcileDisplayReset\(\)')
        self.assertIn('if(!displayReset.current(displayResetTicket,this,review,displayResetScope(),displayResetState(),displayResetBaseAllowed()&&review.isShowing(),SystemClock.elapsedRealtime()))rejectDisplayResetReview();',reconcile)
        close=self.method(r'\bvoid closeDisplayResetReview\(\)')
        for required in ('displayResetDialog=null','displayReset.close(displayResetTicket);displayResetTicket=null;','uiHandler.removeCallbacks(displayResetTimeout);','displayResetPrefs.unregisterOnSharedPreferenceChangeListener(displayResetPrefListener);','observer.removeOnWindowFocusChangeListener(displayResetFocus);','review.setOnDismissListener(null);','review.dismiss();'):
            self.assertIn(required,close)
        for forbidden in ('resetDisplayDefaults();','sendUdpToDriver(','manualRecenter();','saveDisplaySettings();'):
            self.assertNotIn(forbidden,close+reconcile+self.method(r'\bvoid rejectDisplayResetReview\(\)'))

    def test_bilingual_review_includes_explicit_pc_effects_not_ack(self):
        def strings(directory):
            return {e.attrib['name']:''.join(e.itertext()) for e in ET.parse(ROOT/'app_src/res'/directory/'strings.xml').getroot().findall('string')}
        en,ru=strings('values'),strings('values-ru')
        for key in ('display_reset_title','display_reset_effects','display_reset_transition','display_reset_confirm','display_reset_stale'):
            self.assertTrue(en[key]);self.assertTrue(ru[key])
        for term in ('camera Off','PC eye shift 0','recenter','does not confirm PC acceptance','No automatic undo'):
            self.assertIn(term,en['display_reset_effects'])
        for term in ('выключить камеру','сдвиг глаз на ПК','отцентрировать','не подтверждается','Автоматической отмены нет'):
            self.assertIn(term,ru['display_reset_effects'])
        for lang in (en,ru):
            self.assertEqual(lang['display_reset_transition'],'%1$s: %2$s → %3$s')


if __name__=='__main__':
    unittest.main()
