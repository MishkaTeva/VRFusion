package com.vrfusion.tracker;

import android.app.Activity;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.ScrollView;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

/** A local, nonexported, pointer-only Activity. No sensors, decoder, network
 * discovery, tracking service, mic or game/system input dispatch. */
public final class CompanionActivity extends Activity {
    private final Object owner=new Object();
    private final Handler ui=new Handler(Looper.getMainLooper());
    private UiStrings strings;
    private EditText challenge;private Button arm;private TextView setupStatus,padStatus;
    private ScrollView setupScroll;private LinearLayout padLayout;
    private Pad pad;private boolean resumed,padVisible;
    private final CompanionTouchGesture gesture=new CompanionTouchGesture();
    private long waitUntil;
    private final Runnable tick=new Runnable(){@Override public void run(){
        if(!resumed||!CompanionRole.owns(owner)){cancel();return;}
        if(VRFusionService.trackingBusy()||!CompanionProvider.interactiveUnlocked(CompanionActivity.this)){
            cancel();CompanionRole.release(owner);finish();return;
        }
        boolean idle=MainActivity.companionDecoderIdle();
        if(!idle&&android.os.SystemClock.elapsedRealtime()>=waitUntil){
            cancel();CompanionRole.release(owner);Toast.makeText(CompanionActivity.this,text(R.string.companion_busy),Toast.LENGTH_SHORT).show();finish();return;
        }
        if(!hasWindowFocus()||!idle){cancel();repaint(idle);}
        else {
            // Validate/expire the local touch scope BEFORE publishing its heartbeat.
            repaint(true);
            CompanionTransport.touch(owner,gesture.x(),gesture.y(),gesture.active());
        }
        ui.postDelayed(this,20L);
    }};
    private String text(int id){return strings.get(id);}
    private int dp(int value){return (int)(value*getResources().getDisplayMetrics().density+.5f);}
    @Override public void onCreate(Bundle state){
        super.onCreate(state);strings=new UiStrings(this);
        // The application theme is fullscreen; that prevents IME resize on
        // older Android versions. Keep this separate companion window resizable.
        getWindow().clearFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE|WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN);
        FrameLayout root=new FrameLayout(this);root.setPadding(dp(18),dp(12),dp(18),dp(12));root.setBackgroundColor(0xff101a2a);
        setupScroll=new ScrollView(this);setupScroll.setFillViewport(true);
        LinearLayout setup=new LinearLayout(this);setup.setOrientation(LinearLayout.VERTICAL);
        setupScroll.addView(setup,new ScrollView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.WRAP_CONTENT));
        root.addView(setupScroll,new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.MATCH_PARENT));
        TextView title=new TextView(this);title.setText(text(R.string.companion_title));title.setTextColor(0xff9cdbff);title.setTextSize(20);title.setGravity(Gravity.CENTER_HORIZONTAL);setup.addView(title);
        setupStatus=createStatus();setup.addView(setupStatus);
        TextView help=new TextView(this);help.setText(text(R.string.companion_help));help.setTextColor(0xffd0e0ee);help.setTextSize(13);setup.addView(help);
        challenge=new EditText(this);challenge.setSingleLine(true);challenge.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS|InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);challenge.setTextColor(0xfff0f8ff);challenge.setHintTextColor(0xff91a9c5);challenge.setHint(text(R.string.companion_challenge_hint));challenge.setSaveEnabled(false);setup.addView(challenge,new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.WRAP_CONTENT));
        LinearLayout row=new LinearLayout(this);row.setOrientation(LinearLayout.HORIZONTAL);
        arm=new Button(this);arm.setText(text(R.string.companion_arm));arm.setEnabled(false);arm.setMinHeight(dp(48));row.addView(arm,new LinearLayout.LayoutParams(0,ViewGroup.LayoutParams.WRAP_CONTENT,1));
        row.addView(createStopButton(),new LinearLayout.LayoutParams(0,ViewGroup.LayoutParams.WRAP_CONTENT,1));setup.addView(row);
        // The connected layout has only status, Stop and a weighted full-width
        // pad. Setup stays intact but consumes no area and receives no input.
        padLayout=new LinearLayout(this);padLayout.setOrientation(LinearLayout.VERTICAL);padLayout.setVisibility(View.GONE);
        LinearLayout padHeader=new LinearLayout(this);padHeader.setOrientation(LinearLayout.HORIZONTAL);padHeader.setGravity(Gravity.CENTER_VERTICAL);
        padStatus=createStatus();padHeader.addView(padStatus,new LinearLayout.LayoutParams(0,ViewGroup.LayoutParams.WRAP_CONTENT,1));
        padHeader.addView(createStopButton(),new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT,ViewGroup.LayoutParams.WRAP_CONTENT));
        padLayout.addView(padHeader);
        pad=new Pad();pad.setContentDescription(text(R.string.companion_pad));padLayout.addView(pad,new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,0,1));
        root.addView(padLayout,new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.MATCH_PARENT));setContentView(root);
        arm.setOnClickListener(v->{
            if(!resumed||!hasWindowFocus()||!CompanionRole.owns(owner)||!MainActivity.companionDecoderIdle()||VRFusionService.trackingBusy()||!CompanionProvider.interactiveUnlocked(this))return;
            String code=challenge.getText().toString();
            if(CompanionProtocol.token(code)==null){challenge.setError(text(R.string.companion_invalid));return;}
            // Every arm is a new local gesture and a never-reused challenge.
            cancel();if(!CompanionTransport.arm(owner,code)){challenge.setError(text(R.string.companion_invalid));return;}
            challenge.setText("");android.view.inputmethod.InputMethodManager ime=(android.view.inputmethod.InputMethodManager)getSystemService(INPUT_METHOD_SERVICE);if(ime!=null)ime.hideSoftInputFromWindow(challenge.getWindowToken(),0);
            repaint(true);
        });
    }
    private TextView createStatus(){
        TextView status=new TextView(this);status.setTextColor(0xffd0e0ee);status.setText(text(R.string.companion_off));return status;
    }
    private Button createStopButton(){
        Button stop=new Button(this);stop.setText(text(R.string.companion_stop));stop.setMinHeight(dp(48));stop.setMinWidth(dp(48));
        stop.setOnClickListener(v->{cancel();repaint(MainActivity.companionDecoderIdle());});return stop;
    }
    @Override protected void onResume(){
        super.onResume();resumed=true;
        if(!CompanionRole.reserve(owner,!VRFusionService.trackingBusy())){resumed=false;Toast.makeText(this,text(R.string.companion_busy),Toast.LENGTH_SHORT).show();finish();return;}
        waitUntil=android.os.SystemClock.elapsedRealtime()+2000L;ui.post(tick);
    }
    @Override protected void onPause(){resumed=false;ui.removeCallbacks(tick);cancel();CompanionRole.release(owner);super.onPause();}
    @Override protected void onDestroy(){cancel();CompanionRole.release(owner);super.onDestroy();}
    @Override public void onWindowFocusChanged(boolean focused){super.onWindowFocusChanged(focused);if(!focused)cancel();}
    private void cancel(){gesture.scope(false,android.os.SystemClock.uptimeMillis());CompanionTransport.cancel(owner);if(pad!=null)pad.invalidate();}
    private boolean padReady(){
        return padVisible&&padLayout.isShown()&&pad.isShown()&&pad.isLaidOut()
                &&!padLayout.isLayoutRequested()&&!pad.isLayoutRequested()&&pad.getWidth()>0&&pad.getHeight()>0;
    }
    private void repaint(boolean idle){
        CompanionGate.State s=CompanionTransport.status(owner);
        boolean focused=resumed&&hasWindowFocus();
        boolean showPad=CompanionPresentation.showPad(s,idle,focused);
        arm.setEnabled(CompanionPresentation.canArm(s,idle,focused));challenge.setEnabled(CompanionPresentation.canEdit(s));
        int message=!idle?R.string.companion_busy:s==CompanionGate.State.WAITING?R.string.companion_waiting:s==CompanionGate.State.CLAIMED?R.string.companion_connecting:s==CompanionGate.State.CONNECTED?R.string.companion_connected:s==CompanionGate.State.RETIRED?R.string.companion_retired:R.string.companion_off;
        TextView status=showPad?padStatus:setupStatus;
        String label=text(message);if(!label.contentEquals(status.getText()))status.setText(label);
        boolean wasActive=gesture.active();long now=android.os.SystemClock.uptimeMillis();
        if(showPad!=padVisible){
            // Never project an existing DOWN through a presentation/size change.
            // Neutralize before the visibility update, not at a later layout pass.
            gesture.scope(false,now);CompanionTransport.touch(owner,0,0,false);
            padVisible=showPad;
            setupScroll.setVisibility(showPad?View.GONE:View.VISIBLE);
            padLayout.setVisibility(showPad?View.VISIBLE:View.GONE);
            pad.invalidate();
        }
        gesture.scope(showPad&&padReady(),now);
        if(wasActive&&!gesture.active())pad.invalidate();
    }
    private final class Pad extends View {
        final Paint paint=new Paint(Paint.ANTI_ALIAS_FLAG);
        Pad(){super(CompanionActivity.this);setBackgroundColor(0xff15263e);}
        @Override protected void onSizeChanged(int w,int h,int oldw,int oldh){
            super.onSizeChanged(w,h,oldw,oldh);
            // Coordinates normalized against an old pad size are no longer valid.
            if(w!=oldw||h!=oldh){
                gesture.scope(false,android.os.SystemClock.uptimeMillis());
                CompanionTransport.touch(owner,0,0,false);invalidate();
            }
        }
        @Override public boolean onTouchEvent(MotionEvent event){
            int action=event.getActionMasked(),count=event.getPointerCount();
            boolean eligible=resumed&&hasWindowFocus()&&padReady()&&CompanionRole.owns(owner)&&
                    MainActivity.companionDecoderIdle()&&!VRFusionService.trackingBusy()&&
                    CompanionProvider.interactiveUnlocked(CompanionActivity.this)&&CompanionTransport.status(owner)==CompanionGate.State.CONNECTED;
            CompanionTouchGesture.Action kind=action==MotionEvent.ACTION_DOWN?CompanionTouchGesture.Action.DOWN:
                    action==MotionEvent.ACTION_MOVE?CompanionTouchGesture.Action.MOVE:CompanionTouchGesture.Action.END;
            // Only a one-finger event can have a meaningful pointer ID/position.
            int id=count==1?event.getPointerId(0):-1;
            // Reject outside-pad MOVE instead of pinning it to an active
            // border. Returning inside cannot re-arm this old gesture.
            double x=count==1?CompanionTouchGesture.normalized(event.getX(),getWidth()):0;
            double y=count==1?CompanionTouchGesture.normalized(event.getY(),getHeight()):0;
            gesture.event(kind,eligible,count,id,x,y,event.getDownTime(),event.getEventTime(),android.os.SystemClock.uptimeMillis());
            CompanionTransport.touch(owner,gesture.x(),gesture.y(),gesture.active());invalidate();return true;
        }
        @Override protected void onDraw(Canvas canvas){super.onDraw(canvas);paint.setColor(0xff385a7b);paint.setStrokeWidth(dp(1));canvas.drawLine(getWidth()/2f,dp(8),getWidth()/2f,getHeight()-dp(8),paint);canvas.drawLine(dp(8),getHeight()/2f,getWidth()-dp(8),getHeight()/2f,paint);
            if(gesture.active()){paint.setColor(0xff79d8fa);canvas.drawCircle((float)(gesture.x()*getWidth()),(float)(gesture.y()*getHeight()),dp(10),paint);}
        }
    }
}
