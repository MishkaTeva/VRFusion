#!/usr/bin/env python3
"""MainActivity background tap wiring; no on-device input or hardware."""
from pathlib import Path
import re
import unittest
from test_stereo_contract import java_block

ROOT=Path(__file__).resolve().parents[1]
JAVA=ROOT/'app_src/com/vrfusion/tracker/MainActivity.java'
HELPER=JAVA.with_name('HeadsetTapGesture.java')


class HeadsetTapWiringTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.java=re.sub(r'//[^\n]*','',JAVA.read_text(encoding='utf-8-sig'))
        cls.helper=re.sub(r'//[^\n]*','',HELPER.read_text(encoding='utf-8-sig'))

    def method(self,signature):
        return java_block(self.java,signature)

    def test_down_only_wakes_and_admits_background_no_action(self):
        dispatch=self.method(r'\bboolean dispatchTouchEvent\(android.view.MotionEvent event\)')
        self.assertIn('if(event.getAction()==android.view.MotionEvent.ACTION_DOWN)wakeStillnessDimmer();',dispatch)
        self.assertIn('if(headsetControlHit(event))cancelHeadsetTap();',dispatch)
        self.assertIn('booleanresult=super.dispatchTouchEvent(event);',dispatch)
        self.assertIn('if(!headsetTouchHandled&&(action==android.view.MotionEvent.ACTION_DOWN||headsetTouchOwned||action==android.view.MotionEvent.ACTION_CANCEL))cancelHeadsetTap();',dispatch)
        touch=self.method(r'\bboolean onTouchEvent\(android.view.MotionEvent event\)')
        down=java_block(touch,r'if\(event.getAction\(\)==android.view.MotionEvent.ACTION_DOWN\)')
        self.assertIn('wakeStillnessDimmer();',down)
        self.assertIn('if(!headsetTapAllowed()||headsetControlHit(event)||event.getPointerCount()!=1)',down)
        self.assertIn('removeHeadsetTapTimeout();headsetTouchOwned=headsetTaps.down(',down)
        self.assertIn('config.getScaledTouchSlop(),config.getScaledDoubleTapSlop(),SystemClock.uptimeMillis(),true',down)
        for forbidden in ('toggleHud()', 'manualRecenter()', 'scheduleHeadsetTap()', 'requestRecenter()'):
            self.assertNotIn(forbidden,down+dispatch)
        self.assertNotIn('lastTapTime',self.java)

    def test_complete_up_only_and_historical_moves_invalidated(self):
        touch=self.method(r'\bboolean onTouchEvent\(android.view.MotionEvent event\)')
        invalid=java_block(touch,r'if\(!eligible\|\|event.getPointerCount\(\)!=1\|\|action==android.view.MotionEvent.ACTION_CANCEL\|\|action==android.view.MotionEvent.ACTION_POINTER_DOWN\|\|action==android.view.MotionEvent.ACTION_POINTER_UP\)')
        self.assertIn('headsetTaps.cancel();removeHeadsetTapTimeout();',invalid)
        self.assertNotIn('manualRecenter()',invalid)
        self.assertIn('for(inti=0;i<event.getHistorySize();i++){if(!headsetTaps.move(pointer,event.getDownTime(),event.getHistoricalEventTime(i),event.getHistoricalX(0,i),event.getHistoricalY(0,i),now,true))break;}',touch)
        up=java_block(touch,r'elseif\(action==android.view.MotionEvent.ACTION_UP\)')
        self.assertEqual(up,'headsetTouchOwned=false;HeadsetTapGesture.Actionresult=headsetTaps.up(pointer,event.getDownTime(),event.getEventTime(),event.getX(),event.getY(),now,true);if(result==HeadsetTapGesture.Action.RECENTER){manualRecenter();showCenteredNotice(text(R.string.view_recentered));enableImmersiveMode();}elsescheduleHeadsetTap();')
        self.assertNotIn('toggleHud()',touch)
        self.assertEqual(touch.count('manualRecenter();'),1)

    def test_timeout_checks_exact_receiver_focus_clock_and_action(self):
        schedule=self.method(r'\bvoid scheduleHeadsetTap\(\)')
        self.assertIn('finalHeadsetTapGesture.Ticketticket=headsetTaps.pending();if(ticket==null)return;',schedule)
        self.assertIn('if(headsetTapTimeout!=this)return;',schedule)
        self.assertIn('longnow=SystemClock.uptimeMillis();HeadsetTapGesture.Actionaction=headsetTaps.finish(ticket,now,headsetTapAllowed());',schedule)
        self.assertIn('if(action==HeadsetTapGesture.Action.TOGGLE_HUD){headsetTapTimeout=null;toggleHud();return;}',schedule)
        self.assertIn('if(headsetTaps.pending()==ticket){if(!uiHandler.postDelayed(this,ticket.remaining(now)))cancelHeadsetTap();}',schedule)
        self.assertNotIn('manualRecenter()',schedule)
        gate=self.method(r'\bboolean headsetTapAllowed\(\)')
        for required in ('Looper.myLooper()==Looper.getMainLooper()', 'isAlive(this)', 'videoResumed','hasWindowFocus()','settingsDialog==null','settingsPanel==null','cameraDialog==null','!UPDATES.busy()','proximityInteractiveUnlocked()'):
            self.assertIn(required,gate)
        cancel=self.method(r'\bvoid cancelHeadsetTap\(\)')
        self.assertEqual(cancel,'headsetTaps.cancel();removeHeadsetTapTimeout();headsetTouchOwned=false;')
        self.assertIn('uiHandler.removeCallbacks(headsetTapTimeout);',self.method(r'\bvoid removeHeadsetTapTimeout\(\)'))

    def test_input_scope_retires_on_competing_controls_lifecycle_and_display(self):
        for signature in (r'\bvoid setHudVisibility\(boolean visible\)',r'\bvoid onClick\(View v\)',r'\bvoid manualRecenter\(\)',r'\bvoid showSettingsDialog\(\)',r'\bvoid showCameraPicker\(\)',r'\bvoid onPause\(\)',r'\bvoid onStop\(\)',r'\bvoid onDestroy\(\)',r'(?m)^    public void onWindowFocusChanged\(boolean hasWindowFocus\)',r'\bvoid surfaceCreated\(SurfaceHolder holder\)',r'\bvoid surfaceChanged\(SurfaceHolder holder, int format, int width, int height\)',r'\bvoid surfaceDestroyed\(SurfaceHolder holder\)',r'\bvoid stopVideoReceiver\(\)'):
            self.assertIn('cancelHeadsetTap();',self.method(signature),signature)
        self.assertIn('previous.cancelHeadsetTap();',self.method(r'\bvoid makeCurrentActivity\(\)'))
        for signature in (r'\bvoid videoScreenChanged\(boolean interactive\)',r'\bvoid trackingStartAccepted\(\)',r'\bvoid videoLocalStopAcknowledged\(long token\)',r'\bvoid videoStopHandled\(long token\)',r'\bvoid explicitVideoStart\(\)'):
            self.assertIn('activity.cancelHeadsetTap();',self.method(signature),signature)
        build=self.method(r'\bvoid buildStereoVRUI\(String restoredManualDraft\)')
        self.assertIn('addOnGlobalFocusChangeListener((oldFocus,newFocus)->{if(oldFocus!=newFocus)cancelHeadsetTap();});',build)
        self.assertIn('root.addOnLayoutChangeListener((v,l,t,r,b,ol,ot,or,ob)->{if(l!=ol||t!=ot||r!=or||b!=ob)cancelHeadsetTap();});',build)

    def test_explicit_recenter_volume_center_and_auto_hide_unchanged(self):
        keys=self.method(r'\bboolean onKeyDown\(int keyCode, KeyEvent event\)')
        self.assertIn('if(keyCode==KeyEvent.KEYCODE_VOLUME_UP||keyCode==KeyEvent.KEYCODE_VOLUME_DOWN){if(VideoSession.RecenterRequest.firstKeyPress(event.getRepeatCount())){manualRecenter();showCenteredNotice(text(R.string.view_recentered));}returntrue;}',keys)
        click=self.method(r'\bvoid onClick\(View v\)')
        self.assertIn('elseif(v==centerBtn){manualRecenter();showCenteredNotice(text(R.string.view_recentered));}',click)
        self.assertIn('VRFusionService.requestRecenter();',self.method(r'\bvoid manualRecenter\(\)'))
        hud=self.method(r'\bvoid updateVRHud\(\)')
        self.assertIn('if(hasVideo&&settingsDialog==null&&cameraDialog==null&&hudHideTime>0&&now>=hudHideTime){hudHideTime=0;setHudVisibility(false);}',hud)

    def test_helper_has_no_runtime_or_external_authority(self):
        for token in ('import android.', 'Thread(', 'Handler(', 'setVolume(', 'sendUdpToDriver(', 'VRFusionService.', 'SharedPreferences', 'java.net.', 'java.io.'):
            self.assertNotIn(token,self.helper)
        self.assertIn('static final long WINDOW_MS = 350;',self.helper)
        finish=java_block(self.helper,r'\bAction finish\(Ticket ticket,long now,boolean eligible\)')
        self.assertIn('if(ticket==null||ticket!=pending)returnAction.NONE;',finish)
        self.assertIn('if(!clock(now,eligible))returnAction.NONE;',finish)
        self.assertIn('pending=null;returnage<MAX_SINGLE_AGE_MS?Action.TOGGLE_HUD:Action.NONE;',finish)


if __name__=='__main__':
    unittest.main()
