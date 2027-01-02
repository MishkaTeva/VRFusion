package com.vrfusion.tracker;

import android.app.Activity;
import android.app.Dialog;
import android.Manifest;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.drawable.RippleDrawable;
import android.widget.SeekBar;
import android.widget.Checkable;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.text.InputType;
import android.text.TextUtils;
import android.util.TypedValue;
import java.util.ArrayList;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.IntConsumer;
import java.util.function.IntSupplier;
import android.content.Context;
import android.content.DialogInterface;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.media.MediaFormat;
import android.hardware.SensorManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Log;
import android.view.Display;
import android.view.Choreographer;
import android.view.Gravity;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.ScrollView;
import android.app.AlertDialog;
import android.content.SharedPreferences;
import android.graphics.drawable.ColorDrawable;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Window;
import com.vrfusion.tracker.VideoSession.Requests.ButtonAction;

public class MainActivity extends Activity implements SurfaceHolder.Callback, Runnable, View.OnClickListener {
    private static final String TAG = "VRFusionActivity";
    private static final int VIDEO_PORT = 6004;
    private static final AtomicBoolean POWER_DIAGNOSTICS_ACTIVE = new AtomicBoolean();
    private static final LocalCodecAdvertisement.Flight CODEC_ADVERTISEMENT_FLIGHT = new LocalCodecAdvertisement.Flight();
    // Main-looper ownership; the worker retains only app context and an opaque ticket.
    private static CodecAdvertisementTask activeCodecAdvertisementTask;
    private static final class CodecAdvertisementTask {
        final Object owner;
        final LocalCodecAdvertisement.Flight.Ticket ticket;
        final long startedAt;
        final Thread worker;
        volatile Terminal terminal;
        private static final class Terminal {
            final LocalCodecAdvertisement.Report report;
            final long finishedAt;
            Terminal(LocalCodecAdvertisement.Report report, long finishedAt) {
                this.report=report; this.finishedAt=finishedAt;
            }
        }
        CodecAdvertisementTask(Context app, Object owner, LocalCodecAdvertisement.Flight.Ticket ticket, long startedAt) {
            this.owner=owner; this.ticket=ticket; this.startedAt=startedAt;
            worker=new Thread(() -> {
                LocalCodecAdvertisement.Report reading=null;
                try { reading=AndroidCodecCapabilities.inspectLocal(app); }
                catch (RuntimeException unavailable) { reading=LocalCodecAdvertisement.Report.unknown(); }
                finally { terminal=new Terminal(reading,SystemClock.elapsedRealtime()); }
            }, "local-codec-advertisement");
            worker.setDaemon(true);
        }
    }
    private UiStrings uiStrings;

    private String text(int id, Object... args) {
        return uiStrings.get(id, args);
    }
    private SurfaceView surfaceView;
    private StereoGeometry.Size videoSize = new StereoGeometry.Size(
            StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
    // Activity and Surface desires are set only on the main looper. Every new worker is
    // also a generation token; the process gate survives overlapping Activity instances.
    private static final VideoSession.Gate VIDEO = new VideoSession.Gate();
    private static final VideoSession.Requests VIDEO_REQUESTS = new VideoSession.Requests();
    private static final CodecDoctorDiagnosticFlight CODEC_DOCTOR_FLIGHT =
            new CodecDoctorDiagnosticFlight(VIDEO,SystemClock::elapsedRealtime);
    static final String EXTRA_VIDEO_STOP = "com.vrfusion.tracker.VIDEO_STOP_TOKEN";
    private SurfaceHolder videoHolder;
    private Surface renderSurface;
    private volatile VideoWorker videoWorker;
    private boolean videoResumed;
    private boolean videoDisplayInteractive; // main looper; refreshed at lifecycle/screen boundaries
    private final VideoSession.AutoRecenter.Delay videoRecenterDelay = new VideoSession.AutoRecenter.Delay();

    // Dual-eye HUDs
    private TextView leftEyeTitle, rightEyeTitle;
    private HudMetric[] leftMetrics, rightMetrics;
    private TextView leftEyeStatus;
    private TextView rightEyeStatus;
    private ShadeView shadeView;
    private VideoWorker shadeWorker;
    private VideoSession.OutputLease shadeLease;
    private PeripheralShade shadeRegion;
    private int shadePercent;
    private FrameLayout leftEyeOverlay;
    private FrameLayout rightEyeOverlay;
    private LinearLayout leftEyeInfoBox;
    private LinearLayout rightEyeInfoBox;
    private TextView leftCrosshair;
    private TextView rightCrosshair;
    private FrameLayout rootLayout;
    public static volatile MainActivity activeMainActivity = null;

    private EditText ipInput;
    private static final String STATE_MANUAL_PC_DRAFT = "manual_pc_draft";
    private final TrackingAddressDraft trackingAddressDraft = new TrackingAddressDraft();
    private final TrackingStartStatus.LocalDispatchFeedback trackingDispatchFeedback = new TrackingStartStatus.LocalDispatchFeedback();
    private final Object imuPriorityOwner=new Object();
    private void cancelImuPriorityConsent(){ImuTrafficPriority.LOCAL_CONSENT.cancel(imuPriorityOwner);}
    private final Object h2PairingOwner=new Object();
    private volatile Object h2SurfaceFence;
    private H2AndroidTransport h2Transport;
    private H2SurfaceVideoSession h2VideoWorker;
    private boolean h2ClosingSettings;
    private static final java.util.concurrent.atomic.AtomicLong H2_DECODERS=new java.util.concurrent.atomic.AtomicLong();
    private void cancelH2Pairing(){
        boolean wasH2=h2SurfaceFence!=null;h2SurfaceFence=null;h2Transport=null;h2ClosingSettings=false;
        H2SurfaceVideoSession old=h2VideoWorker;h2VideoWorker=null;if(old!=null)VIDEO.stop(old);
        H2AndroidPairing.cancel(h2PairingOwner);
        if(wasH2)updateStartButton();
    }
    private boolean armH2Video(SettingsPanel panel,Dialog dialog){
        Window window=dialog.getWindow();Surface selected=renderSurface;
        if(!isAlive(this)||!videoResumed||settingsPanel!=panel||settingsDialog!=dialog||!dialog.isShowing()||window==null||!window.getDecorView().hasWindowFocus()||!proximityInteractiveUnlocked()||selected==null||!selected.isValid()||h2SurfaceFence!=null||VRFusionService.trackingBusy()||VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)!=ButtonAction.START||UPDATES.busy()||VIDEO.isQuarantined())return false;
        Object fence=new Object();h2SurfaceFence=fence;
        H2AndroidTransport transport=H2AndroidPairing.armVideo(h2PairingOwner,()->h2SurfaceFence==fence&&activeMainActivity==this&&selected.isValid(),
                (t,offer)->startH2Video(t,offer,fence,selected),this::h2VideoRetired);
        if(transport==null){h2SurfaceFence=null;return false;}
        h2Transport=transport;h2ClosingSettings=true;updateStartButton();dialog.dismiss();showCenteredNotice(text(R.string.h2_video_armed));return true;
    }
    private boolean startH2Video(H2AndroidTransport transport,H2ProvisionedOffer offer,Object fence,Surface selected){
        if(!isAlive(this)||!videoResumed||!proximityInteractiveUnlocked()||renderSurface!=selected||!selected.isValid()||h2SurfaceFence!=fence||h2Transport!=transport||!transport.current()||h2VideoWorker!=null||VRFusionService.trackingBusy()||VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)!=ButtonAction.START||UPDATES.busy()||VIDEO.isQuarantined())return false;
        long generation=H2_DECODERS.updateAndGet(v->v==Long.MAX_VALUE?v:v+1);if(generation==Long.MAX_VALUE)return false;
        // The SAME Gate retires the legacy codec before the H2 owner starts.
        VideoWorker old=videoWorker;videoWorker=null;if(old!=null)VIDEO.stop(old);
        clearVideoOutputNotice();cancelVideoRecenter();cancelLocalCodecAdvertisement();cancelGyroRestDiagnostic();cancelLocalProximityDiagnostic();
        H2SurfaceVideoSession session=new H2SurfaceVideoSession(selected,offer.scope,generation,()->h2SurfaceFence==fence&&transport.current(),transport);
        h2VideoWorker=session;VIDEO.start(session);return !session.stopped();
    }
    private void h2VideoRetired(H2AndroidTransport transport){
        if(h2Transport!=transport)return;
        h2SurfaceFence=null;h2Transport=null;h2ClosingSettings=false;
        H2SurfaceVideoSession old=h2VideoWorker;h2VideoWorker=null;if(old!=null)VIDEO.stop(old);
        updateStartButton();
        // Restore only the existing legacy request, never start tracking or
        // create a new persisted preference. Explicit Stop bypasses this callback.
        if(isAlive(this)&&videoResumed)startVideoReceiver();
    }
    private Button startBtn;
    private ButtonAction startButtonAction;
    private Button centerBtn;
    private Button micBtn;
    private Button playbackBtn;
    private Object displayedPlaybackLocalRevision;
    private Button hudBtn;
    private Button flipBtn;
    private Button settingsBtn;
    private Button updateBtn;
    private View centerDivider;
    private static final UpdateChecker.State UPDATES = new UpdateChecker.State();
    private boolean isHudVisible = true;
    private LinearLayout bottomBar;
    private ScrollView controlViewport;
    private LinearLayout primaryActions, secondaryActions;
    private boolean compactActions;
    private LinearLayout stereoContainer;
    private TextView connectionStatus,trackingStartStatus,localHandoffStatus;
    private SettingsPanel settingsPanel;
    private Dialog settingsDialog;
    // One explicit diagnostic source per Activity, never per dialog/click.
    private AndroidGyroRestProbe gyroRestProbe;
    private MagneticFieldProbe magneticProbe;
    private LocalProximityProbe localProximityProbe; // explicit local settings observation only
    private AlertDialog cameraDialog;
    private long noticeUntil;
    // Explicit, Activity-local opt-in. Never restored or saved.
    private boolean videoOutputNoticeEnabled;
    private final VideoSession.OutputNotice videoOutputNotice = new VideoSession.OutputNotice();
    private VideoWorker videoOutputNoticeWorker;
    private VideoSession.OutputLease videoOutputNoticeLease;
    private LinearLayout videoOutputNoticeLayer;
    // P4 explicit runtime-only phone yaw reference, never a cable sensor.
    private boolean cableTurnOpted;
    private VRFusionService.CableTurnHandle cableTurnHandle;
    private VideoWorker cableTurnWorker;
    private VideoSession.OutputLease cableTurnLease;
    private boolean linkRenderScale = true;
    private int lastReportedEyeShift = Integer.MIN_VALUE, lastReportedCamera = -1;
    private static final int MIC_PERMISSION_REQUEST = 41;
    private static final int UI_BG = 0xff101722, UI_CARD = 0xff192434, UI_BORDER = 0xff30445a;
    private static final int UI_TEXT = 0xfff0f5ff, UI_MUTED = 0xffa5b5c8, UI_ACCENT = 0xff176cb0;
    private static final int UI_OK = 0xff176b55, UI_WARN = 0xff9d442f;

    // Eye and Display Tuning
    private volatile float eyeScale = 1.0f;
    private volatile float uiScale = 1.0f;
    private volatile int eyeOffsetY = 0;
    private volatile int dividerWidth = 0;
    private volatile int eyeSepX = 0;
    public static volatile int camMode = 0; // 0: OFF, 1: RGB, 2: DEPTH, 3: IR, 4: PIP
    private static final VideoSession.Preferences VIDEO_PREFERENCES = new VideoSession.Preferences();
    private static final PlaybackMute PLAYBACK_MUTE=new PlaybackMute();
    private static boolean playbackGainLoaded;
    private static volatile boolean rememberPlaybackGain;
    static PlaybackMute.Snapshot playbackMuteState(){return PLAYBACK_MUTE.snapshot();}
    // Both Activity and Service initialize before creating/starting playback. Never reload a live gain.
    static synchronized void loadPlaybackGain(Context context){
        if(playbackGainLoaded)return;playbackGainLoaded=true;
        boolean remember=false;int gain=100;
        try{
            SharedPreferences p=context.getSharedPreferences("vr_settings",MODE_PRIVATE);
            remember=p.getBoolean("remember_playback_gain",false);gain=p.getInt("remembered_playback_gain",-1);
        }catch(RuntimeException ignored){remember=false;}
        rememberPlaybackGain=remember&&gain>=0&&gain<=100;
        PLAYBACK_MUTE.restoreGainOnce(rememberPlaybackGain,gain);
    }
    private static synchronized void setRememberPlaybackGain(Context context,boolean remember){
        if(!playbackGainLoaded||rememberPlaybackGain==remember)return;
        try{
            SharedPreferences.Editor edit=context.getSharedPreferences("vr_settings",MODE_PRIVATE).edit().putBoolean("remember_playback_gain",remember);
            if(remember)edit.putInt("remembered_playback_gain",PLAYBACK_MUTE.snapshot().gainPercent);
            else edit.remove("remembered_playback_gain");
            edit.apply();rememberPlaybackGain=remember;
        }catch(RuntimeException ignored){Log.w(TAG,"Playback gain preference unavailable");}
    }
    private static synchronized void saveRememberedPlaybackGain(Context context){
        if(!playbackGainLoaded||!rememberPlaybackGain)return;
        try{context.getSharedPreferences("vr_settings",MODE_PRIVATE).edit().putInt("remembered_playback_gain",PLAYBACK_MUTE.snapshot().gainPercent).apply();}
        catch(RuntimeException ignored){Log.w(TAG,"Playback gain preference unavailable");}
    }
    private Button camBtn = null;
    private boolean autoRecenterOnVideo = true;
    private final HeadsetTapGesture headsetTaps = new HeadsetTapGesture();
    private Runnable headsetTapTimeout;
    private boolean headsetTouchOwned, headsetTouchHandled;
    private Object displayResetGeneration=new Object();

    // Anti-OLED Burn-in Protection (bounded +/-2 px orbit on static eye info boxes only)
    private boolean hudOrbitEnabled = true;
    private final HudOrbitPolicy hudOrbit = new HudOrbitPolicy();
    private long videoActiveStartTime = 0;
    private long hudHideTime = 0;
    // Explicit, Activity-local opt-in. Quiet rotation never means off-head.
    private boolean stillnessDimmerEnabled;
    private final VideoSession.StillnessDimmer stillnessDimmer = new VideoSession.StillnessDimmer();
    private VideoWorker stillnessWorker;
    private VideoSession.OutputLease stillnessLease;
    private Object stillnessPoseEpoch;
    private long stillnessPoseStampNs,stillnessOutputStampMs;
    private final VideoSession.Brightness brightness = new VideoSession.Brightness();

    private Handler uiHandler;
    private ForegroundDiscoveryResponder discoveryResponder;
    private boolean discoveryVisible;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        VRFusionService.loadLanguage(this);
        loadPlaybackGain(this);
        uiStrings = new UiStrings(this);
        String savedMime = getSharedPreferences("vr_settings", MODE_PRIVATE).getString(
                "video_codec", MediaFormat.MIMETYPE_VIDEO_AVC);
        VIDEO_PREFERENCES.restore(savedMime);
        hudHideTime = 0; // Always keep HUD and controls visible on startup until video begins!

        // 1. Force strict fixed Landscape (never flips upside down)
        setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);

        // 2. Fullscreen, Ignore Display Cutout (camera notch), and Show When Locked.
        // Idle/listening is not a VR session. Let the normal screen timeout work.
        setKeepScreenAwake(false);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.layoutInDisplayCutoutMode = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R
                    ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                    : WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            getWindow().setAttributes(lp);
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            setShowWhenLocked(true);
            setTurnScreenOn(true);
        } else {
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED
                    | WindowManager.LayoutParams.FLAG_DISMISS_KEYGUARD
                    | WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON);
        }
        enableImmersiveMode();

        // 3. Request the fastest known mode at the display's current physical resolution.
        // Android power/thermal policies remain authoritative, and GET_STAT reports the actual mode.
        requestPreferredDisplayMode();

        makeCurrentActivity();
        uiHandler = new Handler(Looper.getMainLooper());
        VIDEO_REQUESTS.restore(savedInstanceState == null || savedInstanceState.getBoolean("video_requested", true));

        // 4. Build Stereo VR UI
        buildStereoVRUI(savedInstanceState == null ? null : savedInstanceState.getString(STATE_MANUAL_PC_DRAFT));

        // 5. Load custom display settings (Scale, Y Offset, IPD Divider)
        loadDisplaySettings();
    }

    private void enableImmersiveMode() {
        View decorView = getWindow().getDecorView();
        decorView.setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_FULLSCREEN
        );
    }

    private Display.Mode preferredDisplayMode() {
        try {
            Display display = getWindowManager().getDefaultDisplay();
            if (display == null || !display.isValid()) return null;
            Display.Mode current = display.getMode();
            if (current == null) return null;
            Display.Mode best = current;
            for (Display.Mode mode : display.getSupportedModes()) {
                // A refresh preference must never change physical resolution.
                if (mode.getPhysicalWidth() == current.getPhysicalWidth()
                        && mode.getPhysicalHeight() == current.getPhysicalHeight()
                        && DisplayRefreshTelemetry.validHz(mode.getRefreshRate())
                           > DisplayRefreshTelemetry.validHz(best.getRefreshRate())) {
                    best = mode;
                }
            }
            return DisplayRefreshTelemetry.validHz(best.getRefreshRate()) > 0f ? best : null;
        } catch (RuntimeException e) {
            return null;
        }
    }

    private void requestPreferredDisplayMode() {
        try {
            Display.Mode mode = preferredDisplayMode();
            if (mode != null) {
                WindowManager.LayoutParams lp = getWindow().getAttributes();
                lp.preferredDisplayModeId = mode.getModeId();
                getWindow().setAttributes(lp);
                Log.i(TAG, "Preferred display mode: " + mode.getPhysicalWidth() + "x"
                        + mode.getPhysicalHeight() + " @ " + mode.getRefreshRate() + "Hz");
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "Cannot request preferred display mode", e);
        }
    }

    private void buildStereoVRUI(String restoredManualDraft) {
        cancelImuPriorityConsent();
        cancelH2Pairing();
        retireCableTurn();
        wakeStillnessDimmer();
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        if (getWindow() != null) {
            getWindow().getDecorView().setBackgroundColor(Color.BLACK);
            getWindow().setBackgroundDrawable(new ColorDrawable(Color.BLACK));
        }

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        root.setFocusableInTouchMode(true);
        root.setFitsSystemWindows(false);
        this.rootLayout = root;

        // 1. Hardware video surface, aspect-fitted inside the physical phone panel.
        surfaceView = new SurfaceView(this);
        surfaceView.setZOrderMediaOverlay(true);
        surfaceView.getHolder().addCallback(this);
        surfaceView.getHolder().setFormat(android.graphics.PixelFormat.OPAQUE);
        FrameLayout.LayoutParams surfParams = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        surfParams.gravity = Gravity.CENTER;
        root.addView(surfaceView, surfParams);
        root.addOnLayoutChangeListener((view, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom) -> {
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) {
                wakeStillnessDimmer();
                clearVideoOutputNotice();
                cancelLocalCodecAdvertisement();
                cancelGyroRestDiagnostic();
                cancelLocalProximityDiagnostic();
                clearAlignmentSchematic();
                applyDisplaySettings();
            }
        });

        // The barrier belongs to the video, not the HUD. Hiding HUD or OLED pixel
        // orbit must never move/remove this physical-pixel mask.
        centerDivider = new View(this);
        centerDivider.setBackgroundColor(Color.BLACK);
        centerDivider.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        centerDivider.setVisibility(View.GONE);

        // Local optional shade is above video but below every HUD/notice/control.
        shadeView=new ShadeView();
        shadeView.setVisibility(View.GONE);
        root.addView(shadeView,new FrameLayout.LayoutParams(-1,-1));

        // 2. Dual-Eye Container (Side-by-Side: 50% Left Eye, 50% Right Eye)
        stereoContainer = new LinearLayout(this);
        stereoContainer.setOrientation(LinearLayout.HORIZONTAL);
        stereoContainer.setBackgroundColor(Color.TRANSPARENT);
        FrameLayout.LayoutParams stereoParams = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        root.addView(stereoContainer, stereoParams);

        // Left Eye (50% width)
        leftEyeOverlay = createEyeView(true);
        LinearLayout.LayoutParams leftParams = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1.0f);
        stereoContainer.addView(leftEyeOverlay, leftParams);

        // Right Eye (50% width)
        rightEyeOverlay = createEyeView(false);
        LinearLayout.LayoutParams rightParams = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1.0f);
        stereoContainer.addView(rightEyeOverlay, rightParams);
        // This brief paired notice is independent of the hidden HUD. It does
        // not move the video, divider or controls, and never handles input.
        videoOutputNoticeLayer = buildVideoOutputNoticeLayer();
        root.addView(videoOutputNoticeLayer, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP));
        root.addView(centerDivider, new FrameLayout.LayoutParams(0,
                ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER));

        // 3. Floating Bottom Control Bar (semi-transparent)
        bottomBar = buildBottomControls(restoredManualDraft);
        controlViewport = new ScrollView(this);
        controlViewport.setFillViewport(false);
        controlViewport.setClipToPadding(true);
        controlViewport.setVerticalScrollBarEnabled(true);
        controlViewport.addView(bottomBar, new ScrollView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        FrameLayout.LayoutParams barParams = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        barParams.gravity = Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL;
        barParams.bottomMargin = dp(8);
        barParams.leftMargin = dp(12);
        barParams.rightMargin = dp(12);
        root.addView(controlViewport, barParams);
        controlViewport.addOnLayoutChangeListener((v,l,t,r,b,ol,ot,or,ob) -> {
            if (r-l != or-ol || b-t != ob-ot) fitControlBar();
        });

        setContentView(root);
        root.getViewTreeObserver().addOnGlobalFocusChangeListener((oldFocus,newFocus)->{
            if(oldFocus!=newFocus)cancelHeadsetTap();
        });
        root.addOnLayoutChangeListener((v,l,t,r,b,ol,ot,or,ob)->{
            if(l!=ol||t!=ot||r!=or||b!=ob)cancelHeadsetTap();
        });
        root.requestFocus();
    }

    private LinearLayout buildVideoOutputNoticeLayer() {
        LinearLayout layer = new LinearLayout(this);
        layer.setOrientation(LinearLayout.HORIZONTAL);
        layer.setClipChildren(true);
        layer.setClickable(false);
        layer.setFocusable(false);
        layer.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        for (int i = 0; i < 2; i++) {
            FrameLayout eye = new FrameLayout(this);
            eye.setClipChildren(true);
            eye.setClipToPadding(true);
            eye.setPadding(dp(12), dp(12), dp(12), 0);
            TextView chip = label(text(R.string.video_output_notice), 13, UI_TEXT, true);
            chip.setGravity(Gravity.CENTER);
            chip.setMaxLines(2);
            chip.setEllipsize(TextUtils.TruncateAt.END);
            chip.setPadding(dp(8), dp(4), dp(8), dp(4));
            chip.setBackground(rounded(0xeb0b101b, UI_WARN, 8));
            chip.setClickable(false);
            chip.setFocusable(false);
            eye.addView(chip, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.CENTER_HORIZONTAL));
            layer.addView(eye, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        }
        layer.setVisibility(View.GONE);
        return layer;
    }

    private FrameLayout createEyeView(boolean left) {
        FrameLayout eye = new FrameLayout(this);
        eye.setBackgroundColor(Color.TRANSPARENT);

        // Optical Reticle (subtle modern crosshair)
        TextView crosshair = new TextView(this);
        crosshair.setText(text(R.string.crosshair));
        crosshair.setTextSize(20);
        crosshair.setTextColor(Color.parseColor("#5500D2FF"));
        crosshair.setGravity(Gravity.CENTER);
        FrameLayout.LayoutParams crossParams = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        crossParams.gravity = Gravity.CENTER;
        eye.addView(crosshair, crossParams);

        // A compact instrument card: large numerical values and separate labels.
        LinearLayout infoBox = column();
        infoBox.setPadding(dp(9), dp(6), dp(9), dp(6));
        infoBox.setBackground(rounded(0xeb0b101b, 0xff30445a, 12));

        TextView title = label(text(R.string.eye_title,
                left ? text(R.string.eye_hud_left) : text(R.string.eye_hud_right)), 14, 0xff86d6ff, true);
        title.setSingleLine(true);
        title.setEllipsize(TextUtils.TruncateAt.END);
        infoBox.addView(title);

        TextView status = label(text(R.string.video_waiting), 14, 0xffffcc78, true);
        status.setMaxLines(2);
        status.setEllipsize(TextUtils.TruncateAt.END);
        status.setPadding(0, dp(1), 0, dp(3));
        infoBox.addView(status);

        HudMetric[] metrics = new HudMetric[] {
                new HudMetric(R.string.hud_yaw), new HudMetric(R.string.hud_pitch),
                new HudMetric(R.string.hud_roll), new HudMetric(R.string.hud_battery),
                new HudMetric(R.string.hud_packets)
        };
        LinearLayout angles = row();
        for (int i = 0; i < 3; i++) addWeighted(angles, metrics[i].tile, 1f);
        infoBox.addView(angles);
        LinearLayout counters = row();
        counters.setPadding(0, dp(2), 0, 0);
        addWeighted(counters, metrics[3].tile, 1f);
        addWeighted(counters, metrics[4].tile, 1.4f);
        infoBox.addView(counters);

        FrameLayout.LayoutParams infoParams = new FrameLayout.LayoutParams(
                dp(300), ViewGroup.LayoutParams.WRAP_CONTENT);
        infoParams.gravity = Gravity.TOP | Gravity.CENTER_HORIZONTAL;
        infoParams.topMargin = dp(8);
        eye.addView(infoBox, infoParams);

        if (left) {
            leftCrosshair = crosshair;
            leftEyeTitle = title;
            leftMetrics = metrics;
            leftEyeStatus = status;
            leftEyeInfoBox = infoBox;
        } else {
            rightCrosshair = crosshair;
            rightEyeTitle = title;
            rightMetrics = metrics;
            rightEyeStatus = status;
            rightEyeInfoBox = infoBox;
        }
        updateHudMetrics();
        return eye;
    }

    private final class HudMetric {
        final LinearLayout tile;
        final TextView name, value;
        HudMetric(int resource) {
            tile = column();
            tile.setPadding(dp(3), dp(1), dp(3), dp(2));
            tile.setBackground(rounded(0xff172332, UI_BORDER, 6));
            name = label(text(resource), 11, 0xff9cb7ce, true);
            name.setGravity(Gravity.CENTER_HORIZONTAL);
            name.setSingleLine(true);
            name.setEllipsize(TextUtils.TruncateAt.END);
            name.setIncludeFontPadding(false);
            value = label("0", 22, UI_TEXT, true);
            value.setTypeface(Typeface.create("sans-serif-condensed", Typeface.BOLD));
            value.setGravity(Gravity.CENTER_HORIZONTAL);
            value.setSingleLine(true);
            value.setEllipsize(TextUtils.TruncateAt.END);
            value.setIncludeFontPadding(false);
            tile.addView(name);
            tile.addView(value);
        }
    }

    private void updateHudMetrics() {
        String[] readings = {
                ((int) VRFusionService.yawDeg) + "\u00b0",
                ((int) VRFusionService.pitchDeg) + "\u00b0",
                ((int) VRFusionService.rollDeg) + "\u00b0",
                VRFusionService.batteryPercent + "%",
                String.valueOf(VRFusionService.activePackets)
        };
        if (leftMetrics != null)
            for (int i = 0; i < readings.length; i++) setTextIfChanged(leftMetrics[i].value, readings[i]);
        if (rightMetrics != null)
            for (int i = 0; i < readings.length; i++) setTextIfChanged(rightMetrics[i].value, readings[i]);
        if (rootLayout != null && leftMetrics != null && rightMetrics != null
                && rootLayout.getWidth() > 0) {
            for (HudMetric metric : leftMetrics) {
                if (metric.value.getWidth() > 0
                        && metric.value.getPaint().measureText(metric.value.getText().toString()) > metric.value.getWidth()) {
                    fitHudCards(rootLayout.getWidth(), rootLayout.getHeight());
                    break;
                }
            }
        }
    }

    private int dp(float value) {
        return Math.max(0, Math.round(value * getResources().getDisplayMetrics().density));
    }

    private GradientDrawable rounded(int fill, int stroke, float radius) {
        GradientDrawable background = new GradientDrawable();
        background.setColor(fill);
        background.setCornerRadius(dp(radius));
        if (stroke != 0) background.setStroke(Math.max(1, dp(1)), stroke);
        return background;
    }

    private LinearLayout column() {
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        return layout;
    }

    private LinearLayout row() {
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.HORIZONTAL);
        layout.setGravity(Gravity.CENTER_VERTICAL);
        return layout;
    }

    private TextView label(String value, int size, int color, boolean bold) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextColor(color);
        view.setTextSize(size);
        view.setTypeface(Typeface.SANS_SERIF, bold ? Typeface.BOLD : Typeface.NORMAL);
        return view;
    }

    private void setTextIfChanged(TextView view, String value) {
        if (view != null && !value.contentEquals(view.getText())) view.setText(value);
    }

    private void addWeighted(LinearLayout row, View child, float weight) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(0,
                ViewGroup.LayoutParams.WRAP_CONTENT, weight);
        params.leftMargin = dp(3);
        params.rightMargin = dp(3);
        row.addView(child, params);
    }

    private LinearLayout buildBottomControls(String restoredManualDraft) {
        LinearLayout bar = column();
        bar.setPadding(dp(8), dp(5), dp(8), dp(5));
        bar.setBackground(rounded(0xf2101722, UI_BORDER, 16));

        updateBtn = createStyledButton("", 0xff1f5f78);
        updateBtn.setVisibility(View.GONE);
        updateBtn.setOnClickListener(v -> openAvailableUpdate());
        LinearLayout.LayoutParams updateLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        updateLp.bottomMargin = dp(4);
        bar.addView(updateBtn, updateLp);

        LinearLayout connectionRow = row();
        TextView name = label(text(R.string.app_name), 14, UI_TEXT, true);
        name.setPadding(dp(5), 0, dp(8), 0);
        connectionRow.addView(name);

        connectionStatus = label(text(R.string.video_waiting), 14, UI_MUTED, true);
        connectionStatus.setMaxLines(2);
        connectionStatus.setEllipsize(TextUtils.TruncateAt.END);
        connectionStatus.setGravity(Gravity.CENTER_VERTICAL);
        addWeighted(connectionRow, connectionStatus, 1.0f);

        ipInput = new EditText(this);
        ipInput.setSaveEnabled(false); // saved state below owns the manual text, not the active overlay
        ipInput.setText(TrackingAddressDraft.initialText(restoredManualDraft,
                getSharedPreferences("vr_settings", MODE_PRIVATE).getString("ui_pc_draft", "")));
        ipInput.addTextChangedListener(new android.text.TextWatcher(){
            public void beforeTextChanged(CharSequence s,int start,int count,int after){}
            public void onTextChanged(CharSequence s,int start,int before,int count){ipInput.setError(null);trackingDispatchFeedback.clearStart();cancelImuPriorityConsent();cancelH2Pairing();}
            public void afterTextChanged(android.text.Editable s){}
        });
        ipInput.setHint(text(R.string.ui_pc_address));
        ipInput.setContentDescription(text(R.string.ui_pc_address));
        ipInput.setSingleLine(true);
        ipInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        ipInput.setSelectAllOnFocus(true);
        ipInput.setTextColor(UI_TEXT);
        ipInput.setHintTextColor(UI_MUTED);
        ipInput.setTextSize(12);
        ipInput.setPadding(dp(8), 0, dp(8), 0);
        ipInput.setMinHeight(dp(48));
        ipInput.setBackground(rounded(UI_CARD, UI_BORDER, 9));
        addWeighted(connectionRow, ipInput, 1.5f);

        startBtn = createStyledButton("", UI_OK);
        startBtn.setOnClickListener(this);
        addWeighted(connectionRow, startBtn, 1.1f);
        trackingStartStatus=label(text(R.string.tracking_state_idle),12,UI_MUTED,false);
        trackingStartStatus.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        bar.addView(connectionRow);bar.addView(trackingStartStatus);
        localHandoffStatus=label(text(R.string.local_handoff_unknown),12,UI_MUTED,false);
        localHandoffStatus.setMaxLines(2);bar.addView(localHandoffStatus);
        updateStartButton();

        primaryActions = row();
        primaryActions.setPadding(0, dp(3), 0, 0);
        secondaryActions = row();
        secondaryActions.setPadding(0, dp(3), 0, 0);
        secondaryActions.setVisibility(View.GONE);
        centerBtn = createStyledButton(text(R.string.button_center), UI_CARD);
        micBtn = createStyledButton(text(R.string.button_mic), UI_CARD);
        playbackBtn = createStyledButton(text(R.string.button_playback_unmuted), UI_CARD);
        hudBtn = createStyledButton(text(R.string.button_hud), UI_CARD);
        flipBtn = createStyledButton(text(R.string.button_flip), UI_CARD);
        settingsBtn = createStyledButton(text(R.string.button_lenses), UI_ACCENT);
        camBtn = createStyledButton(text(R.string.button_camera), UI_CARD);
        for (Button button : new Button[] {centerBtn, micBtn, playbackBtn, hudBtn, flipBtn, settingsBtn, camBtn}) {
            button.setOnClickListener(this);
            addWeighted(primaryActions, button, 1f);
        }
        bar.addView(primaryActions);
        bar.addView(secondaryActions);
        updateCamButtonState();
        refreshQuickPlayback();
        return bar;
    }

    private Button createStyledButton(String title, int color) {
        Button button = new Button(this);
        button.setText(title);
        button.setContentDescription(title);
        button.setTextSize(13);
        button.setTextColor(new ColorStateList(new int[][] {
                new int[] {-android.R.attr.state_enabled}, new int[] {}
        }, new int[] {UI_MUTED, UI_TEXT}));
        button.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        button.setAllCaps(false);
        button.setMinWidth(0);
        button.setMinimumWidth(0);
        button.setMinHeight(dp(48));
        button.setMinimumHeight(dp(48));
        button.setPadding(dp(5), dp(3), dp(5), dp(3));
        button.setMaxLines(2);
        button.setGravity(Gravity.CENTER);
        colorButton(button, color);
        return button;
    }

    private void colorButton(Button button, int color) {
        if (button == null) return;
        if (Integer.valueOf(color).equals(button.getTag())) return;
        button.setTag(color);
        button.setBackground(new RippleDrawable(ColorStateList.valueOf(0x33ffffff),
                rounded(color, UI_BORDER, 9), rounded(Color.WHITE, 0, 9)));
    }

    private void fitControlBar() {
        if (rootLayout == null || controlViewport == null || rootLayout.getWidth() == 0) return;
        int available = Math.max(1, rootLayout.getWidth() - dp(24));
        int safeLeft = dp(12), safeRight = dp(12);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P && rootLayout.getRootWindowInsets() != null
                && rootLayout.getRootWindowInsets().getDisplayCutout() != null) {
            android.view.DisplayCutout cutout = rootLayout.getRootWindowInsets().getDisplayCutout();
            safeLeft = safeRight = Math.max(dp(12),
                    Math.max(cutout.getSafeInsetLeft(), cutout.getSafeInsetRight()));
            available = Math.max(1, rootLayout.getWidth() - safeLeft - safeRight);
        }
        int width = Math.min(available, dp(740 * uiScale));
        // Never shrink targets below an accessible size just to honour HUD zoom.
        width = Math.max(Math.min(available, dp(440)), width);
        FrameLayout.LayoutParams params = (FrameLayout.LayoutParams) controlViewport.getLayoutParams();
        if (params.width != width || params.leftMargin != safeLeft || params.rightMargin != safeRight) {
            params.width = width;
            params.leftMargin = safeLeft;
            params.rightMargin = safeRight;
            controlViewport.setLayoutParams(params);
        }
        float systemFont = getResources().getConfiguration().fontScale;
        // Seven controls in wide mode; keep Mic and local playback next to
        // each other in the compact four/three split.
        boolean wantCompact = width < dp(720 * Math.max(1f, systemFont));
        if (compactActions != wantCompact && primaryActions != null && secondaryActions != null) {
            compactActions = wantCompact;
            for (Button button : new Button[] {flipBtn, settingsBtn, camBtn}) {
                ((ViewGroup) button.getParent()).removeView(button);
                addWeighted(compactActions ? secondaryActions : primaryActions, button, 1f);
            }
            secondaryActions.setVisibility(compactActions ? View.VISIBLE : View.GONE);
        }
        float font = Math.max(11f, Math.min(14f, 13f * uiScale));
        if (width < dp(560)) font = Math.min(font, 12f);
        for (Button button : new Button[] {startBtn, centerBtn, micBtn, playbackBtn, hudBtn, flipBtn, settingsBtn, camBtn, updateBtn})
            if (button != null && Math.abs(button.getTextSize() / getResources().getDisplayMetrics().scaledDensity - font) > .05f)
                button.setTextSize(font);
    }

    private void refreshControlStates() {
        if (camBtn != null) {
            boolean available = hasCameraDestination() && ((remoteDoviP81() == null && !doviP81Active()) || camMode != 0);
            camBtn.setEnabled(available);
            if (!available) camBtn.setContentDescription(text(!hasCameraDestination()
                    ? R.string.ui_camera_requires_tracking : R.string.ui_camera_dovi));
            else camBtn.setContentDescription(text(R.string.ui_camera_requested) + ": " + getCamModeFullName(camMode));
        }
        if (micBtn != null) {
            boolean active = VRFusionService.isMicActive();
            boolean uncertain = AudioDuplex.captureUncertain();
            String title = text(uncertain ? R.string.ui_mic_uncertain : active ? R.string.ui_mic_active : R.string.ui_mic_inactive);
            setTextIfChanged(micBtn, title);
            micBtn.setContentDescription(title);
            colorButton(micBtn, uncertain ? 0xffad6540 : active ? UI_OK : UI_CARD);
        }
        refreshQuickPlayback();
        if (flipBtn != null) {
            String title = text(VRFusionService.flipYaw180 ? R.string.ui_flip_active : R.string.ui_flip_standard);
            setTextIfChanged(flipBtn, title);
            flipBtn.setContentDescription(title);
            colorButton(flipBtn, VRFusionService.flipYaw180 ? UI_ACCENT : UI_CARD);
        }
    }

    private boolean quickPlaybackAllowed(){
        return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                &&isAlive(this)&&videoResumed&&isHudVisible&&hasWindowFocus()
                &&settingsDialog==null&&settingsPanel==null&&cameraDialog==null&&!UPDATES.busy()
                &&playbackBtn!=null&&playbackBtn.isShown()&&playbackBtn.getGlobalVisibleRect(new android.graphics.Rect())
                &&proximityInteractiveUnlocked();
    }
    private void refreshQuickPlayback(){
        if(playbackBtn==null)return;
        PlaybackMute.Snapshot mute=playbackMuteState();
        final int label;
        switch(mute.quickState()){
            case LOCAL_MUTED:label=R.string.button_playback_local;break;
            case REMOTE_MUTED:label=R.string.button_playback_remote;break;
            case BOTH_MUTED:label=R.string.button_playback_both;break;
            case ZERO_GAIN:label=R.string.button_playback_zero;break;
            default:label=R.string.button_playback_unmuted;break;
        }
        setTextIfChanged(playbackBtn,text(label));
        String accessible=text(mute.local?R.string.ui_playback_clear_local_mute:R.string.ui_playback_local_mute)
                +". "+playbackMuteText(mute);
        if(mute.gainPercent==0&&(mute.local||mute.remote))accessible+=" "+text(R.string.ui_playback_muted_gain);
        if(!TextUtils.equals(playbackBtn.getContentDescription(),accessible))playbackBtn.setContentDescription(accessible);
        displayedPlaybackLocalRevision=mute.localRevision;
        boolean allowed=quickPlaybackAllowed();
        if(playbackBtn.isEnabled()!=allowed)playbackBtn.setEnabled(allowed);
        colorButton(playbackBtn,mute.muted()?UI_WARN:UI_CARD);
    }
    private void toggleQuickPlayback(){
        if(!quickPlaybackAllowed())return;
        if(!PLAYBACK_MUTE.toggleLocalIf(displayedPlaybackLocalRevision)){refreshQuickPlayback();return;}
        notifyPlaybackMuteState();
    }

    boolean isMicGestureCurrent(){
        return activeMainActivity==this&&videoResumed&&hasWindowFocus()&&!isFinishing()
                &&android.os.Looper.myLooper()==android.os.Looper.getMainLooper();
    }
    private void toggleMicrophone() {
        if(!isMicGestureCurrent())return;
        if (AudioDuplex.captureUncertain() && !VRFusionService.isMicActive()) {
            showCenteredNotice(text(R.string.ui_mic_uncertain));
            return;
        }
        if (!VRFusionService.isServiceActive) {
            showCenteredNotice(text(R.string.ui_mic_requires_tracking));
            return;
        }
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] { Manifest.permission.RECORD_AUDIO }, MIC_PERMISSION_REQUEST);
            return;
        }
        if (!VRFusionService.toggleMicFromVisibleActivity(this))
            showCenteredNotice(text(R.string.ui_mic_requires_pc_request));
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        if (requestCode == MIC_PERMISSION_REQUEST) {
            if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) {
                // Permission grant is not a new mic gesture; it can arrive after lock/wake.
                showCenteredNotice(text(R.string.ui_mic_permission_granted_tap));
            } else {
                showCenteredNotice(text(R.string.ui_mic_permission_denied));
            }
        }
    }

    @Override
    public void onClick(View v) {
        cancelHeadsetTap();
        hudHideTime = SystemClock.elapsedRealtime() + 10000;
        if (v == startBtn) {
            toggleTrackingService();
        } else if (v == centerBtn) {
            manualRecenter();
            showCenteredNotice(text(R.string.view_recentered));
        } else if (v == micBtn) {
            toggleMicrophone();
        } else if (v == playbackBtn) {
            toggleQuickPlayback();
        } else if (v == hudBtn) {
            toggleHud();
        } else if (v == flipBtn) {
            VRFusionService.flipYaw180 = !VRFusionService.flipYaw180;
            manualRecenter();
            saveDisplaySettings();
            refreshControlStates();
            showCenteredNotice(!VRFusionService.flipYaw180 ? text(R.string.view_standard) : text(R.string.view_flipped));
        } else if (v == settingsBtn) {
            showSettingsDialog();
        } else if (v == camBtn) {
            showCameraPicker();
        }
    }

    private boolean hasCameraDestination() {
        String destination = VRFusionService.getTrackingDestination();
        return VRFusionService.isServiceActive && destination != null && !destination.isEmpty();
    }

    public void cycleCamMode() {
        selectCamMode((camMode + 1) % 5, true);
    }

    private void selectCamMode(int requested, boolean transmit) {
        if (transmit && requested != 0 && !hasCameraDestination()) {
            showCenteredNotice(text(R.string.ui_camera_requires_tracking));
            return;
        }
        if (transmit && requested != 0 && (remoteDoviP81() != null || doviP81Active())) {
            showCenteredNotice(text(R.string.ui_camera_dovi));
            return;
        }
        camMode = Math.max(0, Math.min(4, requested));
        updateCamButtonState();
        if (transmit && hasCameraDestination()) VRFusionService.sendUdpToDriver("SET_CAM_MODE " + camMode);
        applyDisplaySettings();
        showCenteredNotice(text(R.string.camera_notice, getCamModeFullName(camMode)));
    }

    private void showCameraPicker() {
        cancelHeadsetTap();
        if (isFinishing() || isDestroyed()) return;
        if (cameraDialog != null && cameraDialog.isShowing()) return;
        if (!hasCameraDestination()) {
            showCenteredNotice(text(R.string.ui_camera_requires_tracking));
            return;
        }
        if ((remoteDoviP81() != null || doviP81Active()) && camMode == 0) {
            showCenteredNotice(text(R.string.ui_camera_dovi));
            return;
        }
        String[] choices = new String[5];
        for (int i = 0; i < choices.length; i++) choices[i] = getCamModeFullName(i);
        AlertDialog picker = new AlertDialog.Builder(this, android.R.style.Theme_Material_Dialog_Alert)
                .setTitle(text(R.string.ui_camera_requested))
                .setSingleChoiceItems(choices, Math.max(0, Math.min(4, camMode)), (dialog, selected) -> {
                    selectCamMode(selected, true);
                    dialog.dismiss();
                })
                .setNegativeButton(text(R.string.settings_close), (dialog, which) -> dialog.dismiss())
                .create();
        wakeStillnessDimmer();
        clearVideoOutputNotice();
        cancelLocalProximityDiagnostic();
        cancelCodecDoctorReadback();
        cameraDialog = picker;
        picker.setOnDismissListener(dialog -> {
            if (cameraDialog == picker) cameraDialog = null;
            enableImmersiveMode();
        });
        picker.show();
    }

    public void updateCamButtonState() {
        if (camBtn != null) {
            String title = text(R.string.camera_button, getCamModeShortName(camMode));
            setTextIfChanged(camBtn, title);
            camBtn.setContentDescription(text(R.string.ui_camera_requested) + ": " + getCamModeFullName(camMode));
            colorButton(camBtn, camMode == 0 ? UI_CARD : UI_ACCENT);
        }
    }

    private String getCamModeShortName(int mode) {
        switch (mode) {
            case 1: return text(R.string.camera_rgb);
            case 2: return text(R.string.camera_depth);
            case 3: return text(R.string.camera_ir);
            case 4: return text(R.string.camera_pip);
            default: return text(R.string.camera_off_label);
        }
    }

    private String getCamModeFullName(int mode) {
        switch (mode) {
            case 1: return text(R.string.camera_rgb_full);
            case 2: return text(R.string.camera_depth_full);
            case 3: return text(R.string.camera_ir_full);
            case 4: return text(R.string.camera_pip_full);
            default: return text(R.string.camera_off_full);
        }
    }

    private void toggleHud() {
        isHudVisible = !isHudVisible;
        hudHideTime = isHudVisible ? (SystemClock.elapsedRealtime() + 10000) : 0;
        setHudVisibility(isHudVisible);
        enableImmersiveMode();
    }

    private void toggleTrackingService() {
        if (activeMainActivity != this) return;
        if(h2SurfaceFence!=null){cancelH2Pairing();startVideoReceiver();return;}
        ButtonAction action = VIDEO_REQUESTS.clickAction(startButtonAction, VRFusionService.isServiceActive);
        if (action == null) {
            updateStartButton();
            return;
        }

        trackingDispatchFeedback.clear();
        String destination=null;
        if(action==ButtonAction.START){
            String raw=ipInput==null?"":ipInput.getText().toString();
            destination=TrackingDestination.normalize(raw);
            if(destination==null){
                int message=raw.trim().isEmpty()?R.string.ui_pc_address_required:R.string.ui_pc_address_invalid;
                if(ipInput!=null)ipInput.setError(text(message));
                showCenteredNotice(text(message));return;
            }
        }
        retireCableTurn();
        wakeStillnessDimmer();
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        Intent intent = new Intent(this, VRFusionService.class);
        cancelH2Pairing();
        if (action == ButtonAction.STOP) {
            cancelImuPriorityConsent();
            intent.setAction(VRFusionService.ACTION_STOP);
            long token = VIDEO_REQUESTS.localManualStop(SystemClock.elapsedRealtime());
            intent.putExtra(EXTRA_VIDEO_STOP, token);
            updateStartButton();
            stopVideoReceiver();
            if (!dispatchTrackingIntent(intent)) {
                trackingDispatchFeedback.failed(TrackingStartStatus.DispatchFailure.STOP,VRFusionService.trackingStartPhase(),SystemClock.elapsedRealtime());
                // The existing generic cleanup never issues a local Stop ACK.
                videoStopHandled(token);
            }
        } else {
            clearAlignmentSchematic();
            intent.setAction(VRFusionService.ACTION_START);
            getSharedPreferences("vr_settings", MODE_PRIVATE).edit().putString("ui_pc_draft", destination).apply();
            intent.putExtra(VRFusionService.EXTRA_IP, destination);
            String priorityTicket=null;
            try{if(videoResumed&&proximityInteractiveUnlocked())priorityTicket=ImuTrafficPriority.LOCAL_CONSENT.issue(imuPriorityOwner,destination,SystemClock.elapsedRealtime());}
            catch(RuntimeException unavailable){cancelImuPriorityConsent();}
            if(priorityTicket!=null)intent.putExtra(VRFusionService.EXTRA_IMU_PRIORITY,priorityTicket);
            else cancelImuPriorityConsent();
            boolean dispatched=dispatchTrackingIntent(intent);
            if(!dispatched)cancelImuPriorityConsent();
            if(!dispatched)trackingDispatchFeedback.failed(TrackingStartStatus.DispatchFailure.START,VRFusionService.trackingStartPhase(),SystemClock.elapsedRealtime());
            if (dispatched && VIDEO_REQUESTS.acceptedStart()) startVideoReceiver();
            updateStartButton();
        }
    }

    private boolean dispatchTrackingIntent(Intent intent) {
        try {
            if ((Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && VRFusionService.ACTION_START.equals(intent.getAction())
                    ? startForegroundService(intent) : startService(intent)) != null) return true;
            Log.w(TAG, "Tracking service dispatch returned no component");
        } catch (RuntimeException failure) {
            Log.w(TAG, "Tracking service dispatch failed", failure);
        }
        return false;
    }

    private LocalHandoffStatus.State observeLocalHandoff(){
        return LocalHandoffStatus.observe(VRFusionService.localTrackingForHandoff(),VIDEO.localUse(),
                VIDEO_REQUESTS.wanted(),VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.STOPPING,
                h2SurfaceFence!=null,CompanionRole.active());
    }

    private void updateTrackingStartStatus(){
        if(trackingStartStatus==null)return;
        TrackingStartStatus.Phase phase=VRFusionService.trackingStartPhase();
        boolean running=VRFusionService.isServiceActive;
        int label,color=UI_MUTED;
        switch(phase){
            case STARTING:label=running?R.string.tracking_state_retarget:R.string.tracking_state_starting;color=UI_WARN;break;
            case RESOLVING:label=running?R.string.tracking_state_resolving_previous:R.string.tracking_state_resolving;color=UI_WARN;break;
            case ACTIVE:label=R.string.tracking_state_active;color=UI_OK;break;
            case INVALID_ADDRESS:label=R.string.tracking_state_invalid;color=UI_WARN;break;
            case RESOLUTION_FAILED:label=running?R.string.tracking_state_resolve_failed_previous:R.string.tracking_state_resolve_failed;color=UI_WARN;break;
            case SETUP_FAILED:label=running?R.string.tracking_state_setup_failed_previous:R.string.tracking_state_setup_failed;color=UI_WARN;break;
            default:label=R.string.tracking_state_idle;break;
        }
        TrackingStartStatus.DispatchFailure dispatchFailure=trackingDispatchFeedback.current(phase,running,SystemClock.elapsedRealtime());
        if(dispatchFailure==TrackingStartStatus.DispatchFailure.START){label=R.string.tracking_dispatch_start_failed;color=UI_WARN;}
        else if(dispatchFailure==TrackingStartStatus.DispatchFailure.STOP){label=R.string.tracking_dispatch_stop_failed;color=UI_WARN;}
        setTextIfChanged(trackingStartStatus,text(label));trackingStartStatus.setTextColor(color);
        if(localHandoffStatus!=null){
            LocalHandoffStatus.State local=observeLocalHandoff();
            final int localLabel;
            switch(local){
                case INACTIVE:localLabel=R.string.local_handoff_idle;break;
                case ACTIVE:localLabel=R.string.local_handoff_active;break;
                case SETTLING:localLabel=R.string.local_handoff_settling;break;
                default:localLabel=R.string.local_handoff_unknown;break;
            }
            setTextIfChanged(localHandoffStatus,text(localLabel));
            localHandoffStatus.setTextColor(local==LocalHandoffStatus.State.SETTLING||local==LocalHandoffStatus.State.UNKNOWN?UI_WARN:UI_MUTED);
        }
    }

    private void updateStartButton() {
        if (startBtn == null) return;
        updateTrackingStartStatus();
        if(h2SurfaceFence!=null){
            // This is a local video-only Stop, not a tracking Start/Stop receipt.
            startButtonAction=null;String title=text(R.string.h2_video_stop);startBtn.setEnabled(true);
            setTextIfChanged(startBtn,title);startBtn.setContentDescription(title);colorButton(startBtn,UI_WARN);return;
        }
        startButtonAction = VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive);
        if (startButtonAction != ButtonAction.START) cancelLocalCodecAdvertisement();
        if (startButtonAction != ButtonAction.START && settingsPanel != null
                && (settingsPanel.gyroRestScope != null || settingsPanel.magneticScope != null)) cancelGyroRestDiagnostic();
        if (startButtonAction != ButtonAction.START && settingsPanel != null
                && settingsPanel.proximityScope != null) cancelLocalProximityDiagnostic();
        startBtn.setEnabled(startButtonAction != ButtonAction.STOPPING);
        String title;
        switch (startButtonAction) {
            case STOPPING: title = text(R.string.status_stopping); break;
            case STOP: title = text(R.string.status_stop); break;
            default: title = text(R.string.status_start); break;
        }
        setTextIfChanged(startBtn, title);
        startBtn.setContentDescription(title);
        colorButton(startBtn, startButtonAction == ButtonAction.START ? UI_OK : UI_WARN);
        if (ipInput != null) {
            boolean active = VRFusionService.isServiceActive;
            String destination = active ? VRFusionService.getTrackingDestination() : null;
            // Do not turn a PC-owned endpoint into the user's next manual Start.
            // Retire the display overlay before re-enabling editing.
            setTextIfChanged(ipInput, trackingAddressDraft.observe(active, ipInput.getText().toString(), destination));
            ipInput.setEnabled(!active && startButtonAction == ButtonAction.START);
        }
    }

    @Override
    public void run() {
        updateVRHud();
        if (uiHandler != null) {
            uiHandler.postDelayed(this, 100);
        }
    }

    private void updateVRHud() {
        if (settingsPanel != null) {
            settingsPanel.reconcileAlignment();
            settingsPanel.reconcileGyroRest();
            settingsPanel.reconcileProximity();
            settingsPanel.reconcileVsync();
        }
        boolean hudOrDialogVisible = isHudVisible || settingsDialog != null || cameraDialog != null;
        if (hudOrDialogVisible) enableImmersiveMode();

        long now = SystemClock.elapsedRealtime();
        if (VIDEO_REQUESTS.expireStop(now)) {
            updateStartButton();
            showCenteredNotice(text(R.string.status_stop_timeout));
        }
        reconcileKeepScreenAwake();
        VideoWorker activeSession = videoWorker;
        long activePeer = currentVideo(activeSession) ? activeSession.connectedPeer : 0;
        VideoSession.AutoRecenter.Epoch trackingEpoch = VRFusionService.autoRecenterEpoch();
        // Honor an already observed active peer/session even if it changes
        // again before the next diagnostic callback or HUD poll.
        if ((activePeer != 0 || trackingEpoch != null) && settingsPanel != null
                && (settingsPanel.gyroRestScope != null || settingsPanel.magneticScope != null)) cancelGyroRestDiagnostic();
        if ((activePeer != 0 || trackingEpoch != null) && settingsPanel != null
                && settingsPanel.proximityScope != null) cancelLocalProximityDiagnostic();
        if (activePeer != 0 || trackingEpoch != null) cancelLocalCodecAdvertisement();
        reconcileLocalCodecAdvertisement();
        if(settingsPanel!=null)settingsPanel.reconcileCodecDoctor();
        boolean hasVideo = receivingVideo(now);
        boolean hasDecodedVideo = trackingEpoch != null && activePeer != 0 &&
                activeSession.hasRecentOutputAfter(activePeer, now, trackingEpoch.startedAt);
        if (videoRecenterDelay.ready(trackingEpoch, activeSession, activePeer,
                hasDecodedVideo && autoRecenterOnVideo, now)) {
            // The decoder thread may have changed peers since this tick began.
            if (currentVideo(activeSession) && autoRecenterOnVideo &&
                    activeSession.hasRecentOutputAfter(activePeer, SystemClock.elapsedRealtime(), trackingEpoch.startedAt) &&
                    VRFusionService.requestAutoRecenter(trackingEpoch)) {
                videoRecenterDelay.clear();
                showCenteredNotice(text(R.string.view_auto_recentered));
            } else {
                videoRecenterDelay.clear();
            }
        }

        // 1. Anti-OLED Pixel Orbiting: bounded +/-2 px shift on static eye info boxes only
        applyHudOrbitOffset(hudOrbit.update(hudOrbitEnabled, isHudVisible, hudOrbitAllowed(), now));

        // 2. Anti-OLED Auto-Hide HUD on active video. Brightness is reconciled
        // once after the stillness policy so receiving video cannot override intentional dimming.
        if (hasVideo) {
            if (videoActiveStartTime == 0) {
                videoActiveStartTime = now;
                hudHideTime = now + 2500; // Auto-hide HUD 2.5 seconds after video begins
            }
        } else {
            videoActiveStartTime = 0;
        }

        // Auto-hide only when video is actively streaming and timer has expired
        if (hasVideo && settingsDialog == null && cameraDialog == null && hudHideTime > 0 && now >= hudHideTime) {
            hudHideTime = 0;
            setHudVisibility(false);
        }

        // Optional local brightness-only dimming, based on actually observed
        // quiet rotation during the current selected output lifetime.
        updateStillnessDimmer(hasVideo);
        syncBrightness(hasVideo);

        if (!hasCameraDestination() && camMode != 0) {
            camMode = 0;
            updateCamButtonState();
            applyDisplaySettings();
        }
        if (isHudVisible) {
            updateHudMetrics();
            updateStartButton();
            refreshControlStates();
        }
        if (isHudVisible || settingsDialog != null) {
            updateVideoStatus();
        }
        DisplayRefreshTelemetry.DriverDisplayState applied=VRFusionService.freshDriverDisplay();
        int appliedShift = applied==null?Integer.MIN_VALUE:applied.shift;
        int appliedCamera = applied==null?-1:applied.cameraMode;
        if (lastReportedEyeShift != appliedShift || lastReportedCamera != appliedCamera) {
            lastReportedEyeShift = appliedShift;
            lastReportedCamera = appliedCamera;
            applyDisplaySettings();
        }
        reconcileShade();
        if (settingsPanel != null) settingsPanel.refreshSwitchStates();
        updateCableTurn();
        updateVideoOutputNotice();
    }

    private void clearShade(){
        shadePercent=0;shadeWorker=null;shadeLease=null;shadeRegion=null;
        if(shadeView!=null)shadeView.setVisibility(View.GONE);
    }

    private PeripheralShade shadeCandidate(VideoWorker worker,VideoSession.OutputLease lease,int strength){
        if(!currentVideo(worker)||lease==null||!VIDEO_REQUESTS.wanted()||VIDEO.isQuarantined()||
                UPDATES.busy()||h2SurfaceFence!=null||camMode!=0||cameraDialog!=null||
                !MediaFormat.MIMETYPE_VIDEO_AVC.equals(worker.mime())||!proximityInteractiveUnlocked()||
                renderSurface==null||!renderSurface.isValid())return null;
        long now=SystemClock.elapsedRealtime();
        VideoSession.OutputLease.Observation observed=lease.observe();
        if(observed==null||!observed.connected||observed.submittedAtMs<0||observed.submittedAtMs>now||
                now-observed.submittedAtMs>=750L)return null;
        DecoderSurfaceGeometry.Size actual=worker.submittedSdrGeometry(now);
        DisplayRefreshTelemetry.DriverDisplayState applied=VRFusionService.peekDriverDisplay();
        if(actual==null||!actual.sdr||actual.width!=2L*actual.height||actual.width!=videoSize.width||
                actual.height!=videoSize.height||applied==null||applied.cameraMode!=0||
                applied.shift<-100||applied.shift>100||rootLayout==null)return null;
        // Exact applied shift and viewport; no default/guessed optical centre.
        StereoGeometry.Placement placement=StereoGeometry.layout(rootLayout.getWidth(),rootLayout.getHeight(),
                actual.width,actual.height,eyeScale,eyeOffsetY,dividerWidth,applied.shift);
        PeripheralShade result=PeripheralShade.create(placement,strength);
        VideoSession.OutputLease.Observation verified=lease.observe();
        return currentVideo(worker)&&verified!=null&&verified.connected?result:null;
    }
    private boolean shadeCurrent(){
        if(shadeRegion==null||shadePercent<=0)return false;
        return shadeRegion.sameGeometry(shadeCandidate(shadeWorker,shadeLease,shadePercent));
    }
    private void reconcileShade(){
        if(shadeRegion==null)return;
        // Our Settings dialog can temporarily own focus; no drawing behind it.
        if(!shadeCurrent()||(!hasWindowFocus()&&settingsDialog==null)){
            clearShade();return;
        }
        if(shadeView!=null){
            boolean visible=hasWindowFocus()&&settingsDialog==null&&cameraDialog==null;
            shadeView.setVisibility(visible?View.VISIBLE:View.GONE);
            if(visible)shadeView.invalidate();
        }
    }
    private final class ShadeView extends View{
        private final android.graphics.Paint paint=new android.graphics.Paint();
        private PeripheralShade cached;
        private android.graphics.RadialGradient left,right;
        ShadeView(){
            super(MainActivity.this);setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            setClickable(false);setFocusable(false);
        }
        private android.graphics.RadialGradient gradient(PeripheralShade.Eye eye,int alpha){
            return new android.graphics.RadialGradient(eye.x,eye.y,eye.radius,
                    new int[]{Color.TRANSPARENT,Color.TRANSPARENT,Color.argb(alpha,0,0,0)},
                    new float[]{0f,PeripheralShade.CLEAR_RADIUS,1f},android.graphics.Shader.TileMode.CLAMP);
        }
        private void drawEye(android.graphics.Canvas canvas,PeripheralShade.Eye eye,android.graphics.Shader shader){
            int save=canvas.save();canvas.clipRect(eye.clip.left,eye.clip.top,eye.clip.right,eye.clip.bottom);
            paint.setShader(shader);canvas.drawRect(eye.clip.left,eye.clip.top,eye.clip.right,eye.clip.bottom,paint);
            paint.setShader(null);canvas.restoreToCount(save);
        }
        @Override protected void onDraw(android.graphics.Canvas canvas){
            super.onDraw(canvas);
            if(!hasWindowFocus()||settingsDialog!=null||cameraDialog!=null||!shadeCurrent())return;
            PeripheralShade region=shadeRegion;
            if(cached!=region){cached=region;left=gradient(region.left,region.alpha);right=gradient(region.right,region.alpha);}
            drawEye(canvas,region.left,left);drawEye(canvas,region.right,right);
        }
    }

    private boolean videoOutputNoticeAllowed(VideoWorker worker) {
        return videoOutputNoticeEnabled && isAlive(this) && videoResumed && hasWindowFocus()
                && !isHudVisible && settingsDialog == null && cameraDialog == null
                && VIDEO_REQUESTS.wanted()
                && VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive) == ButtonAction.STOP
                && currentVideo(worker) && !VIDEO.isQuarantined() && !UPDATES.busy()
                && videoOutputNoticeLayer != null;
    }

    private void setVideoOutputNoticeVisible(boolean visible) {
        if (videoOutputNoticeLayer == null) return;
        int target = visible ? View.VISIBLE : View.GONE;
        if (videoOutputNoticeLayer.getVisibility() != target) videoOutputNoticeLayer.setVisibility(target);
    }

    private void clearVideoOutputNotice() {
        videoOutputNotice.clear();
        videoOutputNoticeWorker = null;
        videoOutputNoticeLease = null;
        setVideoOutputNoticeVisible(false);
    }

    private void updateVideoOutputNotice() {
        VideoWorker worker = videoWorker;
        if (!videoOutputNoticeAllowed(worker)) { clearVideoOutputNotice(); return; }
        if (videoOutputNoticeWorker != worker || videoOutputNoticeLease == null) {
            clearVideoOutputNotice();
            videoOutputNoticeLease = worker.captureOutputNoticeLease();
            if (videoOutputNoticeLease == null) return;
            videoOutputNoticeWorker = worker;
        }
        VideoSession.OutputLease lease = videoOutputNoticeLease;
        VideoSession.OutputLease.Observation observed = lease.observe();
        if (observed == null) { clearVideoOutputNotice(); return; }
        long now = SystemClock.elapsedRealtime();
        boolean visible = videoOutputNotice.update(lease, now, observed.submittedAtMs, true, now < noticeUntil);
        if (visible) {
            // A new peer, route loss or recovery observed before render must
            // not display an old notice. The next existing HUD tick catches
            // subsequent changes; this is not an atomic display guarantee.
            if (!videoOutputNoticeAllowed(worker) || videoOutputNoticeLease != lease) {
                clearVideoOutputNotice(); return;
            }
            VideoSession.OutputLease.Observation verified = lease.observe();
            if (verified == null) { clearVideoOutputNotice(); return; }
            long renderNow = SystemClock.elapsedRealtime();
            visible = videoOutputNotice.update(lease, renderNow, verified.submittedAtMs, true, renderNow < noticeUntil);
        }
        if (!videoOutputNoticeAllowed(worker) || videoOutputNoticeLease != lease) {
            clearVideoOutputNotice(); return;
        }
        setVideoOutputNoticeVisible(visible);
    }

    private boolean cableTurnScopeCurrent(VideoWorker worker) {
        return isAlive(this)&&videoResumed&&VIDEO_REQUESTS.wanted()
                &&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.STOP
                &&currentVideo(worker)&&!VIDEO.isQuarantined()&&!UPDATES.busy()
                &&receivingVideo(SystemClock.elapsedRealtime());
    }

    private boolean cableZeroGestureAllowed(SettingsPanel panel) {
        if(panel==null||settingsPanel!=panel||settingsDialog!=panel.dialog||!panel.dialog.isShowing()
                ||cameraDialog!=null||!panel.cableZero.isShown()
                ||android.os.Looper.myLooper()!=android.os.Looper.getMainLooper())return false;
        Window window=panel.dialog.getWindow();
        return window!=null&&window.getDecorView().hasWindowFocus()&&cableTurnScopeCurrent(videoWorker);
    }

    boolean isCableZeroGestureCurrent(){return cableZeroGestureAllowed(settingsPanel);}

    private boolean cableRouteFresh(VideoWorker worker,VideoSession.OutputLease lease) {
        if(lease==null||!cableTurnScopeCurrent(worker))return false;
        VideoSession.OutputLease.Observation output=lease.observe();
        long now=SystemClock.elapsedRealtime();
        return output!=null&&output.connected&&output.submittedAtMs>0L
                &&now>=output.submittedAtMs&&now-output.submittedAtMs<1500L
                &&cableTurnScopeCurrent(worker);
    }

    private void beginCableTurn(SettingsPanel panel) {
        if(!cableZeroGestureAllowed(panel))return;
        retireCableTurn();
        cableTurnOpted=true;
        VideoWorker worker=videoWorker;
        VideoSession.OutputLease lease=currentVideo(worker)?worker.captureOutputNoticeLease():null;
        if(!cableRouteFresh(worker,lease)){renderCableTurn(null);return;}
        Object owner=new Object(); // every explicit click owns its own zero
        VRFusionService.CableTurnHandle handle=VRFusionService.requestCableTurnZero(this,owner);
        if(handle==null||!cableZeroGestureAllowed(panel)||!cableRouteFresh(worker,lease)){
            VRFusionService.cancelCableTurn(handle);renderCableTurn(null);return;
        }
        cableTurnHandle=handle;cableTurnWorker=worker;cableTurnLease=lease;
        updateCableTurn();
    }

    private void disableCableTurn(){
        cableTurnOpted=false;
        retireCableTurn();
    }

    private void retireCableTurn(){
        VRFusionService.CableTurnHandle old=cableTurnHandle;
        cableTurnHandle=null;cableTurnWorker=null;cableTurnLease=null;
        VRFusionService.cancelCableTurn(old);
        renderCableTurn(null);
    }

    private void renderCableTurn(VRFusionService.CableTurnReading reading) {
        SettingsPanel panel=settingsPanel;
        if(panel==null||settingsDialog!=panel.dialog||!panel.dialog.isShowing())return;
        String status=text(cableTurnOpted?R.string.cable_turn_unknown:R.string.cable_turn_off);
        if(reading!=null&&reading.snapshot.state==CableTurnEstimate.State.AWAITING_ZERO)
            status=text(R.string.cable_turn_waiting);
        else if(reading!=null&&reading.snapshot.state==CableTurnEstimate.State.ESTIMATE)
            status=text(R.string.cable_turn_value,reading.snapshot.tenths/10.0);
        setTextIfChanged(panel.cableReport,status);
        panel.cableDisable.setEnabled(cableTurnOpted);
        panel.cableZero.setEnabled(cableZeroGestureAllowed(panel));
    }

    private void updateCableTurn(){
        VRFusionService.CableTurnHandle handle=cableTurnHandle;
        if(!cableTurnOpted||handle==null){renderCableTurn(null);return;}
        VideoWorker worker=cableTurnWorker;
        VideoSession.OutputLease lease=cableTurnLease;
        if(!cableRouteFresh(worker,lease)){retireCableTurn();return;}
        VRFusionService.CableTurnReading reading=VRFusionService.readCableTurn(handle);
        if(reading==null||!cableRouteFresh(worker,lease)){retireCableTurn();return;}
        // Reobserve both the raw receipt and selected peer before showing
        // a result. Hidden HUD/settings transitions alone are not loss.
        VRFusionService.CableTurnReading verified=VRFusionService.readCableTurn(handle);
        if(verified==null||cableTurnHandle!=handle||cableTurnWorker!=worker||cableTurnLease!=lease
                ||!cableRouteFresh(worker,lease)||SystemClock.elapsedRealtimeNanos()>=verified.validUntilNs){
            retireCableTurn();return;
        }
        renderCableTurn(verified);
    }

    private boolean stillnessDimmerAllowed(VideoWorker worker) {
        return stillnessDimmerEnabled && isAlive(this) && videoResumed && hasWindowFocus()
                && !isHudVisible && settingsDialog == null && cameraDialog == null
                && VIDEO_REQUESTS.wanted()
                && VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive) == ButtonAction.STOP
                && currentVideo(worker) && !VIDEO.isQuarantined() && !UPDATES.busy()
                && receivingVideo(SystemClock.elapsedRealtime());
    }

    private void clearStillnessDimmer() {
        stillnessDimmer.clear();
        stillnessWorker=null;stillnessLease=null;stillnessPoseEpoch=null;
        stillnessPoseStampNs=stillnessOutputStampMs=0L;
        brightness.setDimmed(false);
    }

    private void wakeStillnessDimmer() {
        clearStillnessDimmer();
        syncBrightness(receivingVideo(SystemClock.elapsedRealtime()));
    }

    private static boolean freshStillnessOutput(VideoSession.OutputLease.Observation output,long nowNs) {
        long nowMs=nowNs/1_000_000L;
        return output!=null && output.connected && output.submittedAtMs>0L
                && nowMs>=output.submittedAtMs && nowMs-output.submittedAtMs<1500L;
    }

    private boolean observeStillness(VideoWorker worker,VideoSession.OutputLease lease) {
        if(!stillnessDimmerAllowed(worker)||stillnessLease!=lease){clearStillnessDimmer();return false;}
        // Fence the coherent local pose read with the same selected video
        // lease. An observed new owner/peer/EOF is unknown, not quiet.
        VideoSession.OutputLease.Observation before=lease.observe();
        VRFusionService.StillnessMotion motion=VRFusionService.currentStillnessMotion();
        VideoSession.OutputLease.Observation after=lease.observe();
        long now=SystemClock.elapsedRealtimeNanos();
        if(motion==null||!freshStillnessOutput(before,now)||!freshStillnessOutput(after,now)
                ||!stillnessDimmerAllowed(worker)||stillnessLease!=lease){
            clearStillnessDimmer();return false;
        }
        RotationSourceStatus.MotionSample sample=motion.sample;
        if(stillnessPoseEpoch!=sample.epoch){
            stillnessDimmer.clear();stillnessPoseEpoch=sample.epoch;
        }
        stillnessPoseStampNs=sample.timestamp;
        stillnessOutputStampMs=Math.min(before.submittedAtMs,after.submittedAtMs);
        return stillnessDimmer.update(lease,motion.basis,sample.source,now,sample.timestamp,
                sample.w,sample.x,sample.y,sample.z,true);
    }

    private void updateStillnessDimmer(boolean hasVideo) {
        VideoWorker worker=videoWorker;
        if(!hasVideo||!stillnessDimmerAllowed(worker)){clearStillnessDimmer();return;}
        if(stillnessWorker!=worker||stillnessLease==null){
            clearStillnessDimmer();
            stillnessLease=worker.captureOutputNoticeLease();
            if(stillnessLease==null)return;
            stillnessWorker=worker;
        }
        VideoSession.OutputLease lease=stillnessLease;
        boolean dim=observeStillness(worker,lease);
        // Reobserve the exact lease and pose before applying DIM. A later
        // change is caught by the existing HUD tick, not an atomic guarantee.
        if(dim)dim=observeStillness(worker,lease);
        if(!stillnessDimmerAllowed(worker)||stillnessLease!=lease){clearStillnessDimmer();return;}
        long applyNow=SystemClock.elapsedRealtimeNanos(),applyMs=applyNow/1_000_000L;
        if(dim&&(stillnessPoseStampNs<=0L||applyNow<stillnessPoseStampNs
                ||applyNow-stillnessPoseStampNs>=VideoSession.StillnessDimmer.FRESH_NS
                ||stillnessOutputStampMs<=0L||applyMs<stillnessOutputStampMs
                ||applyMs-stillnessOutputStampMs>=1500L)){
            clearStillnessDimmer();return;
        }
        brightness.setDimmed(dim);
    }

    private void syncBrightness(boolean receiving) {
        VideoSession.Brightness.Mode mode = brightness.desired(activeMainActivity == this && videoResumed, receiving);
        if (!brightness.needsApply(mode)) return;
        try {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.screenBrightness = mode == VideoSession.Brightness.Mode.DIM ? 0.02f
                    : mode == VideoSession.Brightness.Mode.VIDEO ? 1.0f : WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE;
            getWindow().setAttributes(lp);
            brightness.applied(mode);
        } catch (Throwable ignored) {} // retry when the window is available again
    }

    /** Window-only policy. Neither an open listener nor stale packets keep the display awake. */
    private void reconcileKeepScreenAwake() {
        boolean visible = isAlive(this) && videoResumed && videoDisplayInteractive
                && getWindow().getDecorView().getWindowVisibility() == View.VISIBLE;
        VideoWorker worker = videoWorker;
        boolean decoded = visible && currentVideo(worker) && !VIDEO.isQuarantined()
                && renderSurface != null && renderSurface.isValid()
                && worker.hasRecentOutput(SystemClock.elapsedRealtime());
        // A successfully started tracking-only session still counts as active VR,
        // even during transient Surface/dialog changes. An explicit Stop vetoes
        // both branches, even if the service has not yet handled the request.
        setKeepScreenAwake(VideoSession.keepScreenAwake(visible, VIDEO_REQUESTS.wanted(),
                VRFusionService.isServiceActive, decoded));
    }

    private void setKeepScreenAwake(boolean keep) {
        Window window = getWindow();
        int flag = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON;
        if (((window.getAttributes().flags & flag) != 0) == keep) return;
        if (keep) window.addFlags(flag);
        else window.clearFlags(flag);
    }

    private boolean hudOrbitAllowed() {
        return hudOrbitEnabled && isAlive(this) && videoResumed && hasWindowFocus()
                && settingsDialog == null && cameraDialog == null;
    }

    private void applyHudOrbitOffset(HudOrbitPolicy.Offset offset) {
        if (leftEyeInfoBox != null
                && (leftEyeInfoBox.getTranslationX() != offset.x
                || leftEyeInfoBox.getTranslationY() != offset.y)) {
            leftEyeInfoBox.setTranslationX(offset.x);
            leftEyeInfoBox.setTranslationY(offset.y);
        }
        if (rightEyeInfoBox != null
                && (rightEyeInfoBox.getTranslationX() != offset.x
                || rightEyeInfoBox.getTranslationY() != offset.y)) {
            rightEyeInfoBox.setTranslationX(offset.x);
            rightEyeInfoBox.setTranslationY(offset.y);
        }
    }

    private void resetHudOrbit(HudOrbitPolicy.Reason reason) {
        applyHudOrbitOffset(hudOrbit.reset(reason));
    }

    private void setHudVisibility(boolean visible) {
        cancelHeadsetTap(); // includes auto-hide and remote HUD changes
        wakeStillnessDimmer();
        clearVideoOutputNotice();
        isHudVisible = visible;
        if (!visible) resetHudOrbit(HudOrbitPolicy.Reason.RESET_HIDDEN);
        if (stereoContainer != null) stereoContainer.setVisibility(visible ? View.VISIBLE : View.GONE);
        if (controlViewport != null) controlViewport.setVisibility(visible ? View.VISIBLE : View.GONE);
        if (visible) {
            updateHudMetrics();
            updateVideoStatus();
            updateStartButton();
            refreshControlStates();
        }
    }

    private boolean headsetTapAllowed(){
        return Looper.myLooper()==Looper.getMainLooper()&&isAlive(this)&&videoResumed
                &&hasWindowFocus()&&settingsDialog==null&&settingsPanel==null&&cameraDialog==null
                &&!UPDATES.busy()&&proximityInteractiveUnlocked();
    }

    private boolean headsetControlHit(android.view.MotionEvent event){
        if(controlViewport==null||!controlViewport.isShown())return false;
        int[] loc=new int[2];controlViewport.getLocationOnScreen(loc);
        float x=event.getRawX(),y=event.getRawY();
        return x>=loc[0]&&x<=loc[0]+controlViewport.getWidth()
                &&y>=loc[1]&&y<=loc[1]+controlViewport.getHeight();
    }

    private void removeHeadsetTapTimeout(){
        if(headsetTapTimeout!=null&&uiHandler!=null)uiHandler.removeCallbacks(headsetTapTimeout);
        headsetTapTimeout=null;
    }

    private void cancelHeadsetTap(){
        headsetTaps.cancel();removeHeadsetTapTimeout();headsetTouchOwned=false;
    }

    private void scheduleHeadsetTap(){
        removeHeadsetTapTimeout();
        final HeadsetTapGesture.Ticket ticket=headsetTaps.pending();
        if(ticket==null)return;
        if(uiHandler==null){cancelHeadsetTap();return;}
        headsetTapTimeout=new Runnable(){
            @Override public void run(){
                if(headsetTapTimeout!=this)return;
                long now=SystemClock.uptimeMillis();
                HeadsetTapGesture.Action action=headsetTaps.finish(ticket,now,headsetTapAllowed());
                if(action==HeadsetTapGesture.Action.TOGGLE_HUD){headsetTapTimeout=null;toggleHud();return;}
                if(headsetTaps.pending()==ticket){
                    if(!uiHandler.postDelayed(this,ticket.remaining(now)))cancelHeadsetTap();
                }else headsetTapTimeout=null;
            }
        };
        if(!uiHandler.postDelayed(headsetTapTimeout,ticket.remaining(SystemClock.uptimeMillis())))cancelHeadsetTap();
    }

    @Override
    public boolean dispatchTouchEvent(android.view.MotionEvent event) {
        // Wake even when a child consumes the touch. Do not steal its input.
        if(event.getAction()==android.view.MotionEvent.ACTION_DOWN)wakeStillnessDimmer();
        int action=event.getActionMasked();
        if(action==android.view.MotionEvent.ACTION_DOWN){
            headsetTouchOwned=false;
            if(headsetControlHit(event))cancelHeadsetTap();
        }
        headsetTouchHandled=false;
        boolean result=super.dispatchTouchEvent(event);
        // A child (including a scroll or address editor) may consume a new
        // sequence without ever calling Activity.onTouchEvent.
        if(!headsetTouchHandled&&(action==android.view.MotionEvent.ACTION_DOWN
                ||headsetTouchOwned||action==android.view.MotionEvent.ACTION_CANCEL))cancelHeadsetTap();
        return result;
    }

    @Override
    public boolean onTouchEvent(android.view.MotionEvent event) {
        if (event.getAction() == android.view.MotionEvent.ACTION_DOWN) {
            wakeStillnessDimmer();
            if(!headsetTapAllowed()||headsetControlHit(event)||event.getPointerCount()!=1){
                cancelHeadsetTap();return super.onTouchEvent(event);
            }
            android.view.ViewConfiguration config=android.view.ViewConfiguration.get(this);
            removeHeadsetTapTimeout();
            headsetTouchOwned=headsetTaps.down(event.getPointerId(0),event.getDownTime(),event.getEventTime(),
                    event.getX(),event.getY(),config.getScaledTouchSlop(),config.getScaledDoubleTapSlop(),
                    SystemClock.uptimeMillis(),true);
            headsetTouchHandled=headsetTouchOwned;
            return headsetTouchOwned||super.onTouchEvent(event);
        }
        if(!headsetTouchOwned)return super.onTouchEvent(event);
        headsetTouchHandled=true;
        int action=event.getActionMasked();
        boolean eligible=headsetTapAllowed()&&!headsetControlHit(event);
        if(!eligible||event.getPointerCount()!=1||action==android.view.MotionEvent.ACTION_CANCEL
                ||action==android.view.MotionEvent.ACTION_POINTER_DOWN||action==android.view.MotionEvent.ACTION_POINTER_UP){
            // Consume the remainder of an invalid sequence, but never let it
            // produce either action or become a new tap on pointer-up.
            headsetTaps.cancel();removeHeadsetTapTimeout();
            if(action==android.view.MotionEvent.ACTION_CANCEL||action==android.view.MotionEvent.ACTION_UP)headsetTouchOwned=false;
            return true;
        }
        int pointer=event.getPointerId(0);long now=SystemClock.uptimeMillis();
        // A coalesced move may have left the tap radius and returned. Inspect
        // historical points as well as the final UP/MOVE position.
        for(int i=0;i<event.getHistorySize();i++){
            if(!headsetTaps.move(pointer,event.getDownTime(),event.getHistoricalEventTime(i),
                    event.getHistoricalX(0,i),event.getHistoricalY(0,i),now,true))break;
        }
        if(action==android.view.MotionEvent.ACTION_MOVE){
            headsetTaps.move(pointer,event.getDownTime(),event.getEventTime(),event.getX(),event.getY(),now,true);
        }else if(action==android.view.MotionEvent.ACTION_UP){
            headsetTouchOwned=false;
            HeadsetTapGesture.Action result=headsetTaps.up(pointer,event.getDownTime(),event.getEventTime(),
                    event.getX(),event.getY(),now,true);
            if(result==HeadsetTapGesture.Action.RECENTER){
                manualRecenter();showCenteredNotice(text(R.string.view_recentered));enableImmersiveMode();
            }else scheduleHeadsetTap();
        }else headsetTaps.cancel();
        return true;
    }

    // в”Ђв”Ђ SurfaceHolder & MediaCodec Low-Latency H.264 Decoder в”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђв”Ђ
    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        if (holder != surfaceView.getHolder()) return;
        cancelHeadsetTap();
        resetHudOrbit(HudOrbitPolicy.Reason.RESET_REVOKED);
        if(settingsPanel!=null)settingsPanel.clearPowerDecoderObservation();
        retireCableTurn();
        wakeStillnessDimmer();
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        clearAlignmentSchematic();
        Surface next = holder.getSurface();
        stopVideoReceiver(); // CREATED is a generation boundary even if the Java Surface is reused.
        videoHolder = holder;
        renderSurface = next;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && renderSurface != null) {
            try {
                Display.Mode mode = preferredDisplayMode();
                // This hint is advisory. Do NOT lower it to the temporarily capped rate:
                // that could prevent the mode from returning to a higher Hz after saver exits.
                if (mode != null) {
                    renderSurface.setFrameRate(mode.getRefreshRate(),
                            android.view.Surface.FRAME_RATE_COMPATIBILITY_DEFAULT);
                }
            } catch (Throwable ignored) {}
        }
        startVideoReceiver();
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        if (holder == videoHolder) {
            cancelHeadsetTap();
            clearShade();
            if(h2SurfaceFence!=null){cancelH2Pairing();startVideoReceiver();}
            resetHudOrbit(HudOrbitPolicy.Reason.RESET_REVOKED);
            if(settingsPanel!=null)settingsPanel.clearPowerDecoderObservation();
            retireCableTurn();
            wakeStillnessDimmer();
            clearVideoOutputNotice();
            cancelLocalCodecAdvertisement();
            cancelGyroRestDiagnostic();
            cancelLocalProximityDiagnostic();
            clearAlignmentSchematic();
        }
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        if (holder != videoHolder) return;
        cancelHeadsetTap();
        resetHudOrbit(HudOrbitPolicy.Reason.RESET_REVOKED);
        if(settingsPanel!=null)settingsPanel.clearPowerDecoderObservation();
        retireCableTurn();
        wakeStillnessDimmer();
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        clearAlignmentSchematic();
        videoHolder = null;
        renderSurface = null;
        stopVideoReceiver(); // Surface loss is not a request to stop IMU tracking.
    }

    private boolean readVideoDisplayInteractive() {
        try {
            android.os.PowerManager power=(android.os.PowerManager)getSystemService(POWER_SERVICE);
            return power!=null && power.isInteractive();
        } catch (RuntimeException unavailable) { return false; }
    }

    /** Existing Service screen receiver and Activity callbacks run on the main
     * looper. Retire only this Activity's video owner; never stop tracking or
     * grant audio permission. The visible show-when-locked experience remains. */
    static void videoScreenChanged(boolean interactive) {
        MainActivity activity=activeMainActivity;
        if(!isAlive(activity))return;
        if(!interactive){
            if(activity.settingsPanel!=null)activity.settingsPanel.closeDisplayResetReview();
            activity.cancelHeadsetTap();
            activity.cancelImuPriorityConsent();
            activity.cancelH2Pairing();
            activity.videoDisplayInteractive=false;
            activity.stopVideoReceiver();
        } else {
            activity.startVideoReceiver(); // re-read actual display; preserve explicit Stop
            activity.reconcileKeepScreenAwake();
        }
    }

    static boolean companionDecoderIdle(){return VIDEO.isIdleForCompanion();}
    private void startVideoReceiver() {
        if(CompanionRole.active())return;
        videoDisplayInteractive=readVideoDisplayInteractive();
        if(h2SurfaceFence!=null)return;
        if (!VideoSession.mayStartVideo(isAlive(this),videoResumed,videoDisplayInteractive,
                VIDEO_REQUESTS.wanted(),renderSurface!=null&&renderSurface.isValid(),
                videoWorker!=null&&!videoWorker.stopped())) return;
        retireCableTurn();
        clearStillnessDimmer();
        resetHudOrbit(HudOrbitPolicy.Reason.RESET_REVOKED);
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        clearAlignmentSchematic();
        // Retain the last negotiated geometry across Surface loss/resume. A later
        // output-format event updates it if the incoming peer changes resolution.
        videoWorker = new VideoWorker(this, renderSurface, VIDEO_PORT, videoPreference().mime);
        VIDEO.start(videoWorker);
    }

    private void stopVideoReceiver() {
        cancelHeadsetTap();
        clearShade();
        cancelH2Pairing();
        if(settingsPanel!=null)settingsPanel.clearPowerDecoderObservation();
        retireCableTurn();
        clearStillnessDimmer();
        resetHudOrbit(HudOrbitPolicy.Reason.RESET_REVOKED);
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        clearAlignmentSchematic();
        VideoWorker old = videoWorker;
        videoWorker = null;
        if (old != null) VIDEO.stop(old);
        cancelVideoRecenter();
        syncBrightness(false);
        reconcileKeepScreenAwake();
    }

    private void manualRecenter() {
        cancelHeadsetTap();
        cancelCodecDoctorReadback();
        wakeStillnessDimmer();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        cancelVideoRecenter();
        VRFusionService.requestRecenter();
    }

    private void cancelVideoRecenter() {
        videoRecenterDelay.clear();
    }

    private boolean currentVideo(VideoWorker session) {
        return activeMainActivity == this && videoResumed && videoWorker == session && session != null && !session.stopped();
    }

    // Both Activity input and Service.onStartCommand run on the Android main looper.
    private static boolean isAlive(MainActivity activity) {
        return activity != null && activeMainActivity == activity
                && !activity.isFinishing() && !activity.isDestroyed();
    }

    static boolean isManualStopPending(long token) { return VIDEO_REQUESTS.pending(token); }

    private void retireDisplayResetTracking(){
        displayResetGeneration=new Object();
        if(settingsPanel!=null)settingsPanel.closeDisplayResetReview();
    }

    static void trackingStartAccepted() {
        VIDEO_REQUESTS.revokeDiagnosticAuthority();
        CODEC_DOCTOR_FLIGHT.cancelCurrent();
        MainActivity activity=activeMainActivity;
        if(activity!=null){activity.retireDisplayResetTracking();activity.cancelHeadsetTap();activity.cancelCodecDoctorReadback();}
        if(activity!=null&&activity.settingsPanel!=null)activity.settingsPanel.clearVsyncView();
        if(activity!=null)activity.cancelH2Pairing();
    }

    static void videoLocalStopAcknowledged(long token) {
        if(!VIDEO_REQUESTS.confirmLocalStop(token,SystemClock.elapsedRealtime()))
            VIDEO_REQUESTS.stopHandled(token);
        MainActivity activity=activeMainActivity;
        if(activity!=null){activity.retireDisplayResetTracking();activity.cancelHeadsetTap();activity.updateStartButton();activity.reconcileKeepScreenAwake();}
    }

    static void videoStopHandled(long token) {
        VIDEO_REQUESTS.stopHandled(token);
        MainActivity activity = activeMainActivity;
        if (activity != null) {
            activity.retireDisplayResetTracking();
            activity.cancelHeadsetTap();
            activity.updateStartButton();
            activity.reconcileKeepScreenAwake();
        }
    }

    /** Invoked on the main looper only after the matching PC tracking
     * lease has been released. No Surface recreate may revive its listener. */
    static void pcSessionVideoStopped() {
        CODEC_DOCTOR_FLIGHT.cancelCurrent();
        long token = VIDEO_REQUESTS.manualStop(SystemClock.elapsedRealtime());
        MainActivity activity = activeMainActivity;
        if (activity != null){activity.retireDisplayResetTracking();activity.stopVideoReceiver();}
        VIDEO_REQUESTS.stopHandled(token);
        if (activity != null) activity.updateStartButton();
    }

    static void explicitVideoStart() {
        boolean accepted = VIDEO_REQUESTS.acceptedStart();
        if(accepted)CODEC_DOCTOR_FLIGHT.cancelCurrent();
        MainActivity activity = activeMainActivity;
        if (activity != null) {
            activity.retireDisplayResetTracking();
            activity.cancelHeadsetTap();
            activity.retireCableTurn();
            activity.wakeStillnessDimmer();
            activity.clearVideoOutputNotice();
            activity.cancelLocalCodecAdvertisement();
            activity.cancelGyroRestDiagnostic();
            activity.cancelLocalProximityDiagnostic();
            if (accepted) {
                activity.clearAlignmentSchematic();
                activity.startVideoReceiver();
            }
            activity.updateStartButton();
            activity.reconcileKeepScreenAwake();
        }
    }

    private boolean receivingVideo(long now) {
        VideoWorker session = videoWorker;
        return currentVideo(session) && session.connectedPeer != 0 &&
                session.lastPacketTime != 0 && now - session.lastPacketTime < 1500;
    }

    void videoFormatChanged(VideoWorker session, long peer, StereoGeometry.Size size) {
        runOnUiThread(() -> {
            if (!isAlive(this) || videoWorker != session || session.stopped() || !session.isCurrentPeer(peer)) return;
            wakeStillnessDimmer();
            clearVideoOutputNotice();
            cancelLocalCodecAdvertisement();
            cancelGyroRestDiagnostic();
            cancelLocalProximityDiagnostic();
            clearAlignmentSchematic();
            clearShade();
            if (videoSize.width == size.width && videoSize.height == size.height) return;
            videoSize = size;
            // A valid Surface may keep decoding during a transient Activity pause.
            // Retain its geometry now, lay out the UI only when resumed.
            if (videoResumed) applyDisplaySettings();
        });
    }

    void videoCodecChanged(VideoWorker session, long peer, String mime) {
        runOnUiThread(() -> {
            if (!currentVideo(session) || !session.isCurrentPeer(peer) || !mime.equals(session.mime())) return;
            clearShade();
            cancelLocalCodecAdvertisement();
            cancelGyroRestDiagnostic();
            cancelLocalProximityDiagnostic();
            clearAlignmentSchematic();
            String label = MediaFormat.MIMETYPE_VIDEO_HEVC.equals(mime) ? text(R.string.codec_hevc_long) : text(R.string.codec_avc);
            showCenteredNotice(text(R.string.codec_notice, label));
        });
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_VOLUME_UP || keyCode == KeyEvent.KEYCODE_VOLUME_DOWN) {
            if (VideoSession.RecenterRequest.firstKeyPress(event.getRepeatCount())) {
                manualRecenter();
                showCenteredNotice(text(R.string.view_recentered));
            }
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    private void showCenteredNotice(final String text) {
        runOnUiThread(new NoticeTask(this, text));
    }

    static class NoticeTask implements Runnable {
        private final MainActivity activity;
        private final String text;
        NoticeTask(MainActivity activity, String text) {
            this.activity = activity;
            this.text = text;
        }
        @Override
        public void run() {
            if (!isAlive(activity)) return;
            activity.noticeUntil = SystemClock.elapsedRealtime() + 2500;
            activity.clearVideoOutputNotice();
            activity.wakeStillnessDimmer();
            if (activity.settingsPanel != null)
                activity.settingsPanel.notice.setText(text);
            if (activity.leftEyeStatus != null) {
                activity.leftEyeStatus.setText(text);
                activity.leftEyeStatus.setTextColor(0xff94d3ff);
            }
            if (activity.rightEyeStatus != null) {
                activity.rightEyeStatus.setText(text);
                activity.rightEyeStatus.setTextColor(0xff94d3ff);
            }
            if (activity.uiHandler != null) {
                activity.uiHandler.postDelayed(new ResetStatusTask(activity), 2500);
            }
        }
    }

    private void updateVideoStatus() {
        VideoWorker worker = videoWorker;
        String mime = worker != null ? worker.mime() : null;
        boolean quarantined = VIDEO.isQuarantined();
        boolean connected = currentVideo(worker) && worker.connectedPeer != 0;
        if (connected || quarantined) cancelLocalCodecAdvertisement();
        if ((connected || quarantined) && settingsPanel != null
                && (settingsPanel.gyroRestScope != null || settingsPanel.magneticScope != null)) cancelGyroRestDiagnostic();
        if ((connected || quarantined) && settingsPanel != null
                && settingsPanel.proximityScope != null) cancelLocalProximityDiagnostic();
        boolean submitted = connected && worker.hasRecentOutput(SystemClock.elapsedRealtime());
        String status = quarantined
                ? text(R.string.video_decoder_quarantined)
                : submitted ? text(R.string.video_submitted)
                : connected ? text(R.string.video_waiting_frame) : text(R.string.video_waiting);
        if (!quarantined && submitted && mime != null) {
            status = text(R.string.video_status_codec, status, MediaFormat.MIMETYPE_VIDEO_HEVC.equals(mime)
                    ? text(R.string.codec_hevc) : text(R.string.codec_avc));
        }
        int color = quarantined ? 0xffff8a7a : submitted ? 0xff77e4b5 : 0xffffcc78;
        // Local panel only: dimensions read from the exact selected/issued
        // output buffer. Do not treat this as physical display or H2 ACK.
        DecoderSurfaceGeometry.Size geometry=!quarantined&&submitted
                ?worker.submittedGeometry(SystemClock.elapsedRealtime()):null;
        String panelStatus=geometry==null?status:text(R.string.video_status_submitted_size,status,geometry.width,geometry.height);
        setTextIfChanged(connectionStatus, panelStatus);
        if (connectionStatus != null) connectionStatus.setTextColor(color);
        if (SystemClock.elapsedRealtime() < noticeUntil) return;
        setTextIfChanged(leftEyeStatus, status);
        setTextIfChanged(rightEyeStatus, status);
        if (leftEyeStatus != null) leftEyeStatus.setTextColor(color);
        if (rightEyeStatus != null) rightEyeStatus.setTextColor(color);
        if (settingsPanel != null) setTextIfChanged(settingsPanel.notice,
                quarantined ? text(R.string.video_decoder_quarantined) : text(R.string.ui_calibration_hint));
    }

    static class ResetStatusTask implements Runnable {
        private final MainActivity activity;
        private final VideoWorker session;
        ResetStatusTask(MainActivity activity) { this.activity = activity; session = activity.videoWorker; }
        @Override
        public void run() {
            if (isAlive(activity) && activity.videoResumed && activity.videoWorker == session)
                activity.updateVideoStatus();
        }
    }

    private void loadDisplaySettings() {
        try {
            SharedPreferences prefs = getSharedPreferences("vr_settings", MODE_PRIVATE);
            eyeScale = StereoGeometry.clampPictureScale(prefs.getFloat("eye_scale", 1.0f));
            uiScale = StereoGeometry.clampHudScale(prefs.getFloat("ui_scale", 1.0f));
            eyeOffsetY = StereoGeometry.clampVerticalOffset(prefs.getInt("eye_offset_y", 0));
            dividerWidth = StereoGeometry.clampDivider(prefs.getInt("divider_width", 0));
            eyeSepX = StereoGeometry.clampEyeShift(prefs.getInt("eye_sep_x", 0));
            linkRenderScale = prefs.getBoolean("link_render_scale", true);
            VRFusionService.flipYaw180 = prefs.getBoolean("flip_yaw_180", false);
            VRFusionService.invertRoll = prefs.getBoolean("invert_roll", false);
            autoRecenterOnVideo = prefs.getBoolean("auto_recenter_video", true);
            applyDisplaySettings();
        } catch (Throwable ignored) {}
    }

    private void saveDisplaySettings() {
        if(settingsPanel!=null)settingsPanel.reconcileDisplayReset();
        try {
            SharedPreferences prefs = getSharedPreferences("vr_settings", MODE_PRIVATE);
            prefs.edit()
                .putFloat("eye_scale", eyeScale)
                .putFloat("ui_scale", uiScale)
                .putInt("eye_offset_y", eyeOffsetY)
                .putInt("divider_width", dividerWidth)
                .putInt("eye_sep_x", eyeSepX)
                .putBoolean("invert_roll", VRFusionService.invertRoll)
                .putBoolean("flip_yaw_180", VRFusionService.flipYaw180)
                .putBoolean("link_render_scale", linkRenderScale)
                .putBoolean("auto_recenter_video", autoRecenterOnVideo)
                .apply();
        } catch (Throwable ignored) {}
    }

    private StereoGeometry.Placement requestedPreviewPlacement() {
        int effectiveShift = camMode >= 1 && camMode <= 3 ? 0 : eyeSepX;
        return StereoGeometry.layout(rootLayout == null ? 0 : rootLayout.getWidth(),
                rootLayout == null ? 0 : rootLayout.getHeight(), videoSize.width, videoSize.height,
                eyeScale, eyeOffsetY, dividerWidth, effectiveShift);
    }

    private StereoGeometry.Placement displayPlacement(boolean preview) {
        if (preview) return requestedPreviewPlacement();
        DisplayRefreshTelemetry.DriverDisplayState applied=VRFusionService.freshDriverDisplay();
        int appliedCam = applied==null?-1:applied.cameraMode;
        int appliedShift = applied==null?Integer.MIN_VALUE:applied.shift;
        int cameraMode = appliedCam >= 0 ? appliedCam : camMode;
        int sourceShift = appliedShift != Integer.MIN_VALUE ? appliedShift : eyeSepX;
        int effectiveShift = cameraMode >= 1 && cameraMode <= 3 ? 0 : sourceShift;
        return StereoGeometry.layout(rootLayout == null ? 0 : rootLayout.getWidth(),
                rootLayout == null ? 0 : rootLayout.getHeight(), videoSize.width, videoSize.height,
                eyeScale, eyeOffsetY, dividerWidth, effectiveShift);
    }

    private void applyDisplaySettings() {
        if(settingsPanel!=null)settingsPanel.reconcileDisplayReset();
        fitControlBar();
        StereoGeometry.Placement placement = displayPlacement(false);
        int screenW = rootLayout == null ? 0 : rootLayout.getWidth();
        int screenH = rootLayout == null ? 0 : rootLayout.getHeight();
        StereoGeometry.Size fitted = placement.fitted;
        if (fitted.width <= 0 || fitted.height <= 0) return;
        if (surfaceView != null) {
            FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) surfaceView.getLayoutParams();
            if (lp.width != fitted.width || lp.height != fitted.height) {
                lp.width = fitted.width;
                lp.height = fitted.height;
                surfaceView.setLayoutParams(lp);
            }
            // Keep the hardware SurfaceView and decoder path. Zoom is uniform;
            // the display viewport clips intentional magnification.
            surfaceView.setScaleX(placement.pictureScale);
            surfaceView.setScaleY(placement.pictureScale);
            surfaceView.setTranslationX(0);
            surfaceView.setTranslationY(StereoGeometry.clampVerticalOffset(eyeOffsetY));
        }
        if (centerDivider != null) {
            centerDivider.setVisibility(placement.dividerWidth > 0 ? View.VISIBLE : View.GONE);
            FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) centerDivider.getLayoutParams();
            if (lp.width != placement.dividerWidth) {
                lp.width = placement.dividerWidth;
                centerDivider.setLayoutParams(lp);
            }
        }
        // Stereo HUD halves do not participate in the divider layout.
        // Optical shift is in encoded source pixels (driver), not physical mm.
        float leftShift = placement.leftCenterX - screenW * .25f;
        float rightShift = placement.rightCenterX - screenW * .75f;
        float shiftY = placement.centerY - screenH * .5f;
        if (leftCrosshair != null) {
            leftCrosshair.setTranslationX(leftShift);
            leftCrosshair.setTranslationY(shiftY);
            leftCrosshair.setVisibility(inside(placement.leftEye, placement.leftCenterX, placement.centerY)
                    ? View.VISIBLE : View.INVISIBLE);
        }
        if (rightCrosshair != null) {
            rightCrosshair.setTranslationX(rightShift);
            rightCrosshair.setTranslationY(shiftY);
            rightCrosshair.setVisibility(inside(placement.rightEye, placement.rightCenterX, placement.centerY)
                    ? View.VISIBLE : View.INVISIBLE);
        }
        fitHudCards(screenW, screenH);
        if (settingsPanel != null) settingsPanel.refresh();
    }

    private float textPixels(float sp) {
        return TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, sp, getResources().getDisplayMetrics());
    }

    private void fitTextPixels(TextView view, float targetPx, int availablePx, String reserve) {
        if (view == null) return;
        Paint measurement = new Paint(view.getPaint());
        measurement.setTextSize(targetPx);
        float needed = Math.max(measurement.measureText(reserve),
                measurement.measureText(view.getText().toString()));
        float fitted = needed <= 0f ? targetPx : Math.min(targetPx,
                targetPx * Math.max(1f, availablePx) / needed);
        if (Math.abs(view.getTextSize() - fitted) > .25f)
            view.setTextSize(TypedValue.COMPLEX_UNIT_PX, Math.max(1f, fitted));
    }

    private void fitHudCards(int screenW, int screenH) {
        if (screenW < 2 || screenH < 1 || rootLayout == null) return;
        float scale = StereoGeometry.clampHudScale(uiScale);
        int safe = dp(12);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P && rootLayout.getRootWindowInsets() != null
                && rootLayout.getRootWindowInsets().getDisplayCutout() != null) {
            android.view.DisplayCutout cutout = rootLayout.getRootWindowInsets().getDisplayCutout();
            safe += Math.max(cutout.getSafeInsetLeft(), cutout.getSafeInsetRight());
        }
        // Keep both instrument cards inside their half-panel and out of the
        // physical center divider, even at maximum divider width/HUD scale.
        int innerMargin = Math.max(safe, (StereoGeometry.clampDivider(dividerWidth) + 1) / 2 + dp(6));
        int maxWidth = Math.max(1, screenW / 2 - 2 * innerMargin);
        float systemFont = Math.max(1f, getResources().getConfiguration().fontScale);
        int desiredWidth = dp(320f * Math.max(.74f, scale) * Math.min(1.25f, systemFont));
        int width = Math.min(maxWidth, desiredWidth);
        float titlePx = textPixels(Math.max(11f, 14f * scale));
        float labelPx = textPixels(Math.max(10f, 11f * scale));
        float valuePx = textPixels(Math.max(13f, 22f * scale));
        // Bound the vertical footprint for short landscapes / large font sizes.
        // Two metric rows and at most two lines of status text remain inside.
        float predicted = 1.24f * (3f * titlePx + 2f * labelPx + 2f * valuePx) + dp(34);
        float heightBudget = Math.max(1f, screenH * .49f);
        float heightFactor = Math.min(1f, heightBudget / Math.max(1f, predicted));
        titlePx *= heightFactor;
        labelPx *= heightFactor;
        valuePx *= heightFactor;
        fitHudCard(leftEyeInfoBox, leftEyeTitle, leftEyeStatus, leftMetrics,
                width, titlePx, labelPx, valuePx);
        fitHudCard(rightEyeInfoBox, rightEyeTitle, rightEyeStatus, rightMetrics,
                width, titlePx, labelPx, valuePx);
    }

    private void fitHudCard(LinearLayout card, TextView title, TextView status,
                            HudMetric[] metrics, int width, float titlePx, float labelPx, float valuePx) {
        if (card == null || metrics == null) return;
        FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) card.getLayoutParams();
        if (lp.width != width) {
            lp.width = width;
            card.setLayoutParams(lp);
        }
        int content = Math.max(1, width - card.getPaddingLeft() - card.getPaddingRight());
        fitTextPixels(title, titlePx, content, title.getText().toString());
        // Status allows two lines; prefer readable text over squeezing long notices.
        if (Math.abs(status.getTextSize() - titlePx) > .25f)
            status.setTextSize(TypedValue.COMPLEX_UNIT_PX, titlePx);
        int angleWidth = Math.max(1, (content - dp(18)) / 3 - dp(6));
        int batteryWidth = Math.max(1, Math.round((content - dp(12)) / 2.4f) - dp(6));
        int packetsWidth = Math.max(1, Math.round((content - dp(12)) * 1.4f / 2.4f) - dp(6));
        for (int i = 0; i < metrics.length; i++) {
            int cellWidth = i < 3 ? angleWidth : i == 3 ? batteryWidth : packetsWidth;
            HudMetric metric = metrics[i];
            fitTextPixels(metric.name, labelPx, cellWidth, metric.name.getText().toString());
            String sample = i < 3 ? "-360\u00b0" : i == 3 ? "100%" : "999999";
            fitTextPixels(metric.value, valuePx, cellWidth, sample);
        }
    }

    private static boolean inside(StereoGeometry.Rect r, float x, float y) {
        return x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    }

    private void clearAlignmentSchematic() {
        if (settingsPanel != null) settingsPanel.clearCalibrationPreviews();
    }

    private void cancelCodecDoctorReadback() {
        if(settingsPanel!=null)settingsPanel.clearCodecDoctorView();
    }

    private void cancelLocalCodecAdvertisement() {
        // Both local codec probes share these visible-session invalidation edges.
        cancelCodecDoctorReadback();
        if (settingsPanel != null) settingsPanel.clearCodecAdvertisementView();
    }

    private void reconcileLocalCodecAdvertisement() {
        if (!isAlive(this) || !videoResumed) return;
        SettingsPanel panel=settingsPanel;
        if(panel!=null)panel.reconcileCodecAdvertisement();
        CodecAdvertisementTask task=activeCodecAdvertisementTask;
        if(task==null||task.worker.isAlive())return;
        // Only actual thread termination releases the process slot. A cancelled
        // or expired worker may still be inside a vendor metadata call.
        CodecAdvertisementTask.Terminal terminal=task.terminal;
        boolean eligible=panel!=null&&panel.ownsCodecAdvertisement(task);
        long now=SystemClock.elapsedRealtime();
        LocalCodecAdvertisement.Report report=CODEC_ADVERTISEMENT_FLIGHT.complete(task.ticket,task.owner,
                terminal==null?-1L:terminal.finishedAt,now,eligible,terminal==null?null:terminal.report);
        activeCodecAdvertisementTask=null;
        if(eligible)panel.finishCodecAdvertisement(task,report,now);
        if(settingsPanel!=null)settingsPanel.reconcileCodecAdvertisement();
    }

    private void cancelGyroRestDiagnostic() {
        // Revoke the exact visible result scope before native listener retirement.
        if (settingsPanel != null) {settingsPanel.clearGyroRestView();settingsPanel.clearMagneticView();}
        if (gyroRestProbe != null) gyroRestProbe.cancel();
        if (magneticProbe != null) magneticProbe.cancel();
    }

    private void cancelVsyncDiagnostic() {
        if (settingsPanel != null) settingsPanel.clearVsyncView();
    }

    private void cancelLocalProximityDiagnostic() {
        if (settingsPanel != null) settingsPanel.clearProximityView();
        if (localProximityProbe != null) localProximityProbe.cancel();
        cancelVsyncDiagnostic();
    }

    /** Read-only additional gate for a show-when-locked Activity. */
    private boolean proximityInteractiveUnlocked() {
        try {
            android.os.PowerManager power=(android.os.PowerManager)getSystemService(POWER_SERVICE);
            android.app.KeyguardManager keyguard=(android.app.KeyguardManager)getSystemService(KEYGUARD_SERVICE);
            return power!=null && power.isInteractive() && keyguard!=null && !keyguard.isKeyguardLocked();
        } catch (RuntimeException unavailable) { return false; }
    }

    // Draw the same geometry used by the video into a bounded physical-panel
    // outline; the preview size never changes the pixel unit of a control.
    private final class CalibrationPreview extends View {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final FocusChartRenderer focusRenderer = new FocusChartRenderer();
        CalibrationPreview() {
            super(MainActivity.this);
            setContentDescription(text(R.string.ui_preview_description));
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
            setOnTouchListener((v,event)->handleFocusChartTouch(event));
        }

        private void box(Canvas canvas, StereoGeometry.Rect r, int color, float stroke) {
            if (r.width() <= 0 || r.height() <= 0) return;
            paint.setColor(color);
            paint.setStyle(stroke == 0 ? Paint.Style.FILL : Paint.Style.STROKE);
            paint.setStrokeWidth(stroke);
            canvas.drawRect(r.left, r.top, r.right, r.bottom, paint);
        }

        private void marker(Canvas canvas, float x, float y, String title, int color, float unit) {
            paint.setColor(color);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(1.6f / unit);
            float radius = dp(7) / unit;
            canvas.drawCircle(x, y, radius, paint);
            canvas.drawLine(x - radius * 1.7f, y, x + radius * 1.7f, y, paint);
            canvas.drawLine(x, y - radius * 1.7f, x, y + radius * 1.7f, paint);
            paint.setStyle(Paint.Style.FILL);
            paint.setTextSize(dp(11) / unit);
            paint.setTextAlign(Paint.Align.CENTER);
            canvas.drawText(title, x, y - radius * 2.2f, paint);
        }

        private void clearOwnAlignment() {
            SettingsPanel panel = settingsPanel;
            if (panel != null && panel.preview == this) panel.clearVisualCalibrationPreviews();
        }

        @Override protected void onSizeChanged(int w, int h, int oldw, int oldh) {
            super.onSizeChanged(w, h, oldw, oldh);
            if (w != oldw || h != oldh) clearOwnAlignment();
        }

        @Override public void onWindowFocusChanged(boolean hasWindowFocus) {
            super.onWindowFocusChanged(hasWindowFocus);
            if (!hasWindowFocus) clearOwnAlignment();
        }

        void clearFocusRenderer(){focusRenderer.clear();if(getParent()!=null)getParent().requestDisallowInterceptTouchEvent(false);}

        private boolean handleFocusChartTouch(MotionEvent event){
            SettingsPanel panel=settingsPanel;
            if(panel==null||panel.preview!=this||!panel.focusChart.visible())return false;
            int action=event.getActionMasked();
            if(action==MotionEvent.ACTION_DOWN){
                if(panel.focusChart.press(event.getPointerId(0),panel.focusChartAllowed(),SystemClock.elapsedRealtime())){
                    if(getParent()!=null)getParent().requestDisallowInterceptTouchEvent(true);
                    postInvalidateDelayed(FocusChartSession.MAX_HOLD_MS);
                }
            }else if(action==MotionEvent.ACTION_MOVE){
                int pointer=panel.focusChart.pointer(),index=event.findPointerIndex(pointer);
                boolean inside=index>=0&&event.getX(index)>=0&&event.getX(index)<getWidth()
                        &&event.getY(index)>=0&&event.getY(index)<getHeight();
                panel.focusChart.move(pointer,inside);
                if(!inside&&getParent()!=null)getParent().requestDisallowInterceptTouchEvent(false);
            }else if(action==MotionEvent.ACTION_UP||action==MotionEvent.ACTION_CANCEL
                    ||action==MotionEvent.ACTION_POINTER_DOWN||action==MotionEvent.ACTION_POINTER_UP){
                panel.focusChart.release();
                if(getParent()!=null)getParent().requestDisallowInterceptTouchEvent(false);
                if(action==MotionEvent.ACTION_UP)performClick();
            }
            invalidate();return true;
        }
        @Override public boolean performClick(){return super.performClick();}

        private void drawAlignmentEye(Canvas canvas, StereoGeometry.Placement p, boolean left, float unit) {
            StereoGeometry.Rect eye = left ? p.leftEye : p.rightEye;
            if (eye.width() <= 0 || eye.height() <= 0) return;
            int save = canvas.save();
            canvas.clipRect(eye.left, eye.top, eye.right, eye.bottom); // clip stroke too
            paint.setStyle(Paint.Style.STROKE);
            for (StereoGeometry.Line line : StereoGeometry.alignmentLines(p, left)) {
                paint.setColor(line.mark == StereoGeometry.Mark.GRID ? 0xff7492aa : 0xfff0f3f5);
                paint.setStrokeWidth(dp(line.mark == StereoGeometry.Mark.GRID ? 1f : 2f) / unit);
                canvas.drawLine(line.x1, line.y1, line.x2, line.y2, paint);
            }
            canvas.restoreToCount(save);
        }

        @Override protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            SettingsPanel panel = settingsPanel;
            boolean alignment = panel != null && panel.preview == this && panel.reconcileAlignment();
            if(panel!=null&&panel.preview==this){
                FocusChartSession.State focus=panel.reconcileFocusChart();
                if(focus!=FocusChartSession.State.HIDDEN){
                    if(focusRenderer.draw(canvas,getWidth(),getHeight(),dp(8),focus))return;
                    panel.hideFocusChart(); // allocation/layout failure: ordinary schematic
                }
            }
            int panelW = rootLayout == null ? 0 : rootLayout.getWidth();
            int panelH = rootLayout == null ? 0 : rootLayout.getHeight();
            if (panelW <= 0 || panelH <= 0 || getWidth() <= dp(16) || getHeight() <= dp(16)) return;
            StereoGeometry.Placement p = displayPlacement(true);
            float unit = Math.min((getWidth() - dp(16f)) / (float) panelW,
                    (getHeight() - dp(16f)) / (float) panelH);
            if (unit <= 0f) return;
            float left = (getWidth() - panelW * unit) * .5f;
            float top = (getHeight() - panelH * unit) * .5f;
            int save = canvas.save();
            canvas.translate(left, top);
            canvas.scale(unit, unit);
            canvas.clipRect(0, 0, panelW, panelH);
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(Color.BLACK);
            canvas.drawRect(0, 0, panelW, panelH, paint);
            box(canvas, p.leftEye, 0xff1a4c73, 0);
            box(canvas, p.rightEye, 0xff204d52, 0);
            box(canvas, p.visibleFrame, 0xff8ca4bc, 1.3f / unit);
            box(canvas, p.divider, Color.BLACK, 0);
            if (alignment) {
                drawAlignmentEye(canvas, p, true, unit);
                drawAlignmentEye(canvas, p, false, unit);
            } else {
                if (inside(p.leftEye, p.leftCenterX, p.centerY))
                    marker(canvas, p.leftCenterX, p.centerY, "L", 0xff6fd7ff, unit);
                if (inside(p.rightEye, p.rightCenterX, p.centerY))
                    marker(canvas, p.rightCenterX, p.centerY, "R", 0xff91f6c6, unit);
            }
            box(canvas, p.divider, Color.BLACK, 0);
            canvas.restoreToCount(save);
            paint.setColor(0xff6c8198);
            paint.setStrokeWidth(dp(1));
            paint.setStyle(Paint.Style.STROKE);
            canvas.drawRect(left, top, left + panelW * unit, top + panelH * unit, paint);
        }
    }

    // A non-floating full-window host uses the window manager's measured
    // safe area. A fixed-size Dialog based on the physical display can be
    // translated by landscape cutout insets while retaining the old width,
    // leaving a portion off-screen on Samsung/One UI.
    private int[] settingsInsets(View view) {
        int left = dp(12), top = dp(8), right = dp(12), bottom = dp(8);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P && view.getRootWindowInsets() != null
                && view.getRootWindowInsets().getDisplayCutout() != null) {
            android.view.DisplayCutout cutout = view.getRootWindowInsets().getDisplayCutout();
            int side = Math.max(cutout.getSafeInsetLeft(), cutout.getSafeInsetRight());
            int vertical = Math.max(cutout.getSafeInsetTop(), cutout.getSafeInsetBottom());
            left += side;
            right += side;
            top += vertical;
            bottom += vertical;
        }
        return new int[] {left, top, right, bottom};
    }

    private void showSettingsDialog() {
        cancelHeadsetTap();
        if (isFinishing() || isDestroyed()) return;
        if (settingsDialog != null && settingsDialog.isShowing()) return;
        if(h2SurfaceFence!=null){cancelH2Pairing();startVideoReceiver();}
        wakeStillnessDimmer();
        clearVideoOutputNotice();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        Dialog dialog = new Dialog(this, android.R.style.Theme_Material_NoActionBar_Fullscreen);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        SettingsPanel panel = new SettingsPanel(dialog);
        settingsPanel = panel;
        settingsDialog = dialog;

        FrameLayout host = new FrameLayout(this);
        host.setClipChildren(true);
        host.setClipToPadding(true);
        int[] padding = settingsInsets(rootLayout);
        host.setPadding(padding[0], padding[1], padding[2], padding[3]);
        host.addView(panel.contentView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER));
        host.setOnApplyWindowInsetsListener((view, insets) -> {
            int l = dp(12), t = dp(8), r = dp(12), b = dp(8);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P && insets.getDisplayCutout() != null) {
                android.view.DisplayCutout cutout = insets.getDisplayCutout();
                int side = Math.max(cutout.getSafeInsetLeft(), cutout.getSafeInsetRight());
                int vertical = Math.max(cutout.getSafeInsetTop(), cutout.getSafeInsetBottom());
                l += side; r += side; t += vertical; b += vertical;
            }
            if (view.getPaddingLeft() != l || view.getPaddingTop() != t
                    || view.getPaddingRight() != r || view.getPaddingBottom() != b) {
                panel.clearCalibrationPreviews();
                view.setPadding(l, t, r, b);
            }
            return insets;
        });
        dialog.setContentView(host);
        // The Settings window, not the underlying Activity, must own focus.
        // Opening its own dialog naturally removes the Activity's focus.
        android.view.ViewTreeObserver.OnWindowFocusChangeListener gyroFocus = hasFocus -> {
            if(!hasFocus&&settingsPanel==panel&&settingsDialog==dialog){
                panel.finishAdjustmentInputs();
                panel.closeRecipe(true);
                panel.clearVsyncView();panel.clearPlaybackStats();panel.clearPlaybackRoute();
                panel.clearPowerDecoderObservation();panel.clearPowerDisplayObservation();
            }
            if (!hasFocus && settingsDialog == dialog && settingsPanel == panel)
                cancelLocalProximityDiagnostic();
            if (!hasFocus && settingsDialog == dialog && settingsPanel == panel&&!h2ClosingSettings) cancelH2Pairing();
            if (!hasFocus && settingsDialog == dialog && settingsPanel == panel) {
                cancelLocalCodecAdvertisement();
                cancelGyroRestDiagnostic();
            }
        };
        host.getViewTreeObserver().addOnWindowFocusChangeListener(gyroFocus);
        dialog.setOnDismissListener(d -> {
            panel.clearCodecAdvertisementView();
            panel.clearCodecDoctorView();
            panel.clearCalibrationPreviews();
            panel.finishAdjustmentInputs();
            panel.closeDisplayResetReview();
            if(settingsDialog==dialog&&settingsPanel==panel){if(!h2ClosingSettings)cancelH2Pairing();h2ClosingSettings=false;}
            panel.clearPowerDecoderObservation();
            panel.clearPowerDisplayObservation();
            panel.clearVsyncView();
            panel.clearPlaybackStats();panel.clearPlaybackRoute();
            if (settingsDialog == dialog && settingsPanel == panel) cancelLocalProximityDiagnostic();
            else panel.clearProximityView();
            if (settingsDialog == dialog) {
                if (settingsPanel == panel) cancelGyroRestDiagnostic();
                else {panel.clearGyroRestView();panel.clearMagneticView();}
                settingsDialog = null;
                settingsPanel = null;
            } else {panel.clearGyroRestView();panel.clearMagneticView();}
            if (host.getViewTreeObserver().isAlive()) {
                host.getViewTreeObserver().removeOnWindowFocusChangeListener(gyroFocus);
            }
            hudHideTime = SystemClock.elapsedRealtime() + 10000;
            enableImmersiveMode();
        });
        Window window = dialog.getWindow();
        if (window != null) {
            window.setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
            window.addFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND | WindowManager.LayoutParams.FLAG_FULLSCREEN);
            window.setDimAmount(.15f);
            WindowManager.LayoutParams attrs = window.getAttributes();
            attrs.width = WindowManager.LayoutParams.MATCH_PARENT;
            attrs.height = WindowManager.LayoutParams.MATCH_PARENT;
            attrs.gravity = Gravity.FILL;
            attrs.x = 0;
            attrs.y = 0;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P)
                attrs.layoutInDisplayCutoutMode = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R
                        ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                        : WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            window.setAttributes(attrs);
            window.getDecorView().setSystemUiVisibility(getWindow().getDecorView().getSystemUiVisibility());
        }
        dialog.show();
        if (window != null) {
            // MATCH_PARENT is resolved against this dialog window, never the physical panel.
            window.setLayout(WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.MATCH_PARENT);
            window.setGravity(Gravity.FILL);
            window.getDecorView().setSystemUiVisibility(getWindow().getDecorView().getSystemUiVisibility());
        }
        host.requestApplyInsets();
        panel.refresh();
    }

    /** One accessible checkable target with separate, measured label/chip.
     * A native Switch in the legacy Android theme can draw its text directly
     * over the settings label on some One UI devices.
     */
    private final class ToggleRow extends LinearLayout implements Checkable {
        private final String title;
        private final TextView chip;
        private boolean checked;

        ToggleRow(int labelRes, boolean initial) {
            super(MainActivity.this);
            title = text(labelRes);
            setOrientation(HORIZONTAL);
            setGravity(Gravity.CENTER_VERTICAL);
            setPadding(dp(9), dp(3), dp(6), dp(3));
            setMinimumHeight(dp(54));
            setFocusable(true);
            setClickable(true);
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
            setBackground(new RippleDrawable(ColorStateList.valueOf(0x33ffffff),
                    rounded(UI_CARD, UI_BORDER, 9), rounded(Color.WHITE, 0, 9)));

            TextView labelView = label(title, 14, UI_TEXT, true);
            labelView.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            LinearLayout.LayoutParams labelLp = new LinearLayout.LayoutParams(0,
                    ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            labelLp.rightMargin = dp(10);
            addView(labelView, labelLp);

            chip = label("", 14, UI_TEXT, true);
            chip.setGravity(Gravity.CENTER);
            chip.setMinHeight(dp(48));
            chip.setMinWidth(dp(70));
            chip.setPadding(dp(10), dp(3), dp(10), dp(3));
            chip.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            addView(chip, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT));
            setChecked(initial);
        }

        @Override public boolean isChecked() { return checked; }
        @Override public void toggle() { setChecked(!checked); }
        @Override public void setChecked(boolean value) {
            checked = value;
            setSelected(value);
            String state = text(value ? R.string.ui_toggle_on : R.string.ui_toggle_off);
            setTextIfChanged(chip, state);
            chip.setBackground(rounded(value ? UI_OK : 0xff29374b, UI_BORDER, 8));
            setContentDescription(title + ": " + state);
        }
        @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
            super.onInitializeAccessibilityNodeInfo(info);
            info.setClassName("android.widget.Switch");
            info.setCheckable(true);
            info.setChecked(checked);
        }
        @Override public void onInitializeAccessibilityEvent(AccessibilityEvent event) {
            super.onInitializeAccessibilityEvent(event);
            event.setClassName("android.widget.Switch");
            event.setChecked(checked);
        }
    }

    private final class SettingsPanel {
        final Dialog dialog;
        final LinearLayout root;
        final View contentView;
        final ScrollView sectionScroll;
        final LinearLayout sectionDirectory;
        final Button sectionIndex;
        final CalibrationPreview preview;
        final TextView previewInfo;
        final TextView notice;
        final DisplayResetReview displayReset=new DisplayResetReview();
        private DisplayResetReview.Ticket displayResetTicket;
        private AlertDialog displayResetDialog;
        private Runnable displayResetTimeout;
        private ViewTreeObserver.OnWindowFocusChangeListener displayResetFocus;
        private android.content.SharedPreferences displayResetPrefs;
        private android.content.SharedPreferences.OnSharedPreferenceChangeListener displayResetPrefListener;
        private boolean displayResetOpened,displayResetHadFocus;
        final ArrayList<AdjustmentRow> adjustments = new ArrayList<>();
        final ToggleRow linkScale;
        final ToggleRow roll;
        final ToggleRow auto;
        final ToggleRow flip;
        final ToggleRow installIdentitySharing;
        final Button imuPriorityArm;
        final TextView imuPriorityReport;
        final ToggleRow localPlaybackMute,rememberGain;
        final Button languageSystem, languageEnglish, languageRussian;
        final TextView languageStatus;
        final TextView playbackMuteStatus,playbackGainValue,audioAgeStatus;
        final Button playbackRouteRead,playbackRouteCopy;
        final TextView playbackRouteReport;
        AudioDuplex.PlaybackRouteRequest playbackRouteRequest;
        PlaybackRouteEvidence.Kind playbackRouteKind;
        final SeekBar playbackGain;
        final SeekBar shadeSlider;final TextView shadeValue;
        final Button playbackStatsRead,playbackStatsCancel,playbackStatsCopy;
        final TextView playbackStatsReport;
        AudioDuplex.PlaybackDiagnostic playbackDiagnostic;
        Handler playbackStatsHandler;
        final Runnable playbackStatsTick=this::pollPlaybackStats;
        final Button camera;
        final Button livePreview;
        final Button alignmentButton;
        final Button focusChartButton;
        final Button fullAlignmentButton;
        final TextView fullAlignmentStatus;
        final Button recipeOpen,recipeCopy,recipeReview,recipeApply,recipeCancel,recipeUndo;
        final EditText recipeInput;final TextView recipeReport;
        final OpticsRecipeSession recipeSession=new OpticsRecipeSession();
        final DisplayRecipeRollback recipeRollback=new DisplayRecipeRollback();
        private OpticsRecipeSession.Ticket recipeTicket;
        private OpticsRecipeSession.Review recipeResult;
        private boolean recipeBadInput,recipeMutatingText;
        final FullPanelAlignmentSession fullAlignment=new FullPanelAlignmentSession();
        private FullAlignmentView fullAlignmentView;
        private View fullAlignmentUnderlay;
        private int fullAlignmentPriorAccessibility;
        private int fullAlignmentPriorVisibility;
        final FocusChartSession focusChart=new FocusChartSession();
        private boolean focusChartUi;
        final Button updateBtn;
        final Button cableZero,cableDisable;
        final TextView cableReport;
        final Button gyroRestButton, gyroRestCancel, gyroRestCopy;
        private LocalDiagnosticExport.TimedReceipt gyroRestExport;
        final TextView gyroRestReport;
        final Button magneticRead,magneticCancel,magneticCopy;
        final TextView magneticReport;
        private MagneticScope magneticScope;
        final Button proximityRead, proximityCancel;
        final TextView proximityReport;
        private ProximityScope proximityScope;
        final Button vsyncRead, vsyncCancel,vsyncCopy;
        private LocalDiagnosticExport.TimedReceipt vsyncExport;
        final TextView vsyncReport;
        private VsyncScope vsyncScope;
        final Button timelineRead,timelineCancel,timelineCopy,localHandoffCopy;
        private LocalDiagnosticExport.TimedReceipt timelineExport;
        final TextView timelineReport;
        private TimelineScope timelineScope;
        private long timelineFinishedAt=-1;
        final Button codecRead, codecCancel;
        final TextView codecReport;
        final Button codecDoctorRead,codecDoctorCancel;
        final TextView codecDoctorReport;
        private CodecDoctorScope codecDoctorScope;
        private CodecAdvertisementScope codecScope;
        private CodecAdvertisementTask codecTask;
        private boolean codecCollecting;
        private GyroRestScope gyroRestScope;
        private boolean gyroRestCollecting;
        private boolean alignmentVisible;
        private DecoderActivity.LocalObservation powerDecoderScope;
        private VideoWorker powerDecoderWorker;
        final TextView powerDecoderReport,powerDisplayReport;
        final Button powerCopy;
        private PowerReportReceipt powerExport;
        private Object powerDisplayScope;
        private Surface alignmentSurface;
        private SurfaceHolder alignmentHolder;
        private int alignmentRootWidth, alignmentRootHeight, alignmentPreviewWidth, alignmentPreviewHeight;
        final TextView shiftStatus, cameraStatus;
        boolean refreshing;

        SettingsPanel(Dialog dialog) {
            this.dialog = dialog;
            root = column();
            root.setPadding(dp(12), dp(8), dp(12), dp(8));
            root.setBackground(rounded(UI_BG, UI_BORDER, 16));
            float systemFont = Math.max(1f, getResources().getConfiguration().fontScale);
            int[] safe = settingsInsets(rootLayout);
            int usableWidth = Math.max(0, rootLayout.getWidth() - safe[0] - safe[2]);
            int usableHeight = Math.max(0, rootLayout.getHeight() - safe[1] - safe[3]);
            boolean wide = usableWidth >= dp(620 * Math.min(systemFont, 1.35f))
                    && usableHeight >= dp(275 * systemFont);
            ScrollView entirePanel = null;
            if (wide) {
                contentView = root;
            } else {
                // On tiny landscape viewports or large text, avoid a fixed header/footer
                // consuming the entire weighted body. Everything lives in one scroll view.
                entirePanel = new ScrollView(MainActivity.this);
                entirePanel.setFillViewport(false);
                entirePanel.setVerticalScrollBarEnabled(true);
                entirePanel.addView(root, new ScrollView.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
                contentView = entirePanel;
            }
            TextView title = label(text(R.string.settings_title), 18, UI_TEXT, true);
            title.setPadding(dp(3), 0, 0, dp(3));
            root.addView(title);
            updateBtn = createStyledButton("", 0xff1f5f78);
            updateBtn.setVisibility(View.GONE);
            updateBtn.setOnClickListener(v -> openAvailableUpdate());
            LinearLayout.LayoutParams panelUpdateLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            panelUpdateLp.topMargin = dp(2);
            panelUpdateLp.bottomMargin = dp(4);
            LinearLayout body = row();
            root.addView(body, wide ? new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
                    : new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            ScrollView controlsScroll = new ScrollView(MainActivity.this);
            controlsScroll.setFillViewport(false);
            controlsScroll.setClipToPadding(true);
            controlsScroll.setVerticalScrollBarEnabled(true);
            sectionScroll = wide ? controlsScroll : entirePanel;
            LinearLayout controls = column();
            controls.setPadding(dp(4), 0, dp(6), 0);
            // The optional, potentially multi-line update button scrolls with the controls.
            // It must not consume the fixed height of the wide dialog's body.
            controls.addView(updateBtn, panelUpdateLp);
            // A directory in the same scroll/window does not dismiss a diagnostic
            // or consume fixed space on tiny or large-font landscape displays.
            sectionIndex = createStyledButton(text(R.string.settings_sections_show), UI_CARD);
            sectionIndex.setFocusableInTouchMode(true);
            // Construct before registering the real section headings below.
            sectionDirectory = column();
            sectionDirectory.setVisibility(View.GONE);
            sectionIndex.setOnClickListener(v -> {
                if (settingsNavigationAllowed()) setSectionDirectoryVisible(sectionDirectory.getVisibility() != View.VISIBLE);
            });
            controls.addView(sectionIndex);
            controls.addView(sectionDirectory);
            if (wide) controlsScroll.addView(controls, new ScrollView.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            LinearLayout diagram = column();
            diagram.setPadding(dp(8), dp(7), dp(8), dp(7));
            diagram.setBackground(rounded(UI_CARD, UI_BORDER, 12));
            TextView diagramTitle = label(text(R.string.ui_preview_title), 15, UI_TEXT, true);
            diagram.addView(diagramTitle);
            preview = new CalibrationPreview();
            previewInfo = label("", 12, UI_MUTED, false);
            alignmentButton = createStyledButton(text(R.string.ui_alignment_show), UI_CARD);
            // Fixed line count keeps toggling the label from resizing the weighted preview.
            alignmentButton.setLines(2);
            alignmentButton.setEnabled(false);
            alignmentButton.setOnClickListener(v -> toggleAlignment());
            livePreview = createStyledButton(text(R.string.ui_live_preview), UI_CARD);
            livePreview.setOnClickListener(v -> {
                if (!receivingVideo(SystemClock.elapsedRealtime())) return;
                dialog.dismiss();
                setHudVisibility(false);
                hudHideTime = 0;
            });
            if (wide) {
                diagram.addView(preview, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
                diagram.addView(previewInfo);
                diagram.addView(alignmentButton);
                diagram.addView(livePreview);
                LinearLayout.LayoutParams left = new LinearLayout.LayoutParams(0,
                        ViewGroup.LayoutParams.MATCH_PARENT, 1f);
                left.rightMargin = dp(8);
                body.addView(diagram, left);
                body.addView(controlsScroll, new LinearLayout.LayoutParams(0,
                        ViewGroup.LayoutParams.MATCH_PARENT, 1.25f));
            } else {
                body.addView(controls, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT));
                diagram.addView(preview, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(112)));
                diagram.addView(previewInfo);
                diagram.addView(alignmentButton);
                diagram.addView(livePreview);
                controls.addView(diagram);
            }

            addSection(controls, R.string.ui_optics_section);
            shadeValue=label(text(R.string.peripheral_shade_value,shadePercent),13,UI_TEXT,true);controls.addView(shadeValue);
            shadeSlider=new SeekBar(MainActivity.this);shadeSlider.setMax(PeripheralShade.MAX_PERCENT);
            shadeSlider.setSaveEnabled(false);shadeSlider.setContentDescription(text(R.string.peripheral_shade_title));
            shadeSlider.setProgress(shadePercent);controls.addView(shadeSlider,new LinearLayout.LayoutParams(-1,dp(48)));
            shadeSlider.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener(){
                public void onProgressChanged(SeekBar bar,int progress,boolean fromUser){
                    if(!fromUser)return;
                    if(shadeGestureAllowed()){
                        if(progress==0)clearShade();
                        else{
                            VideoWorker worker=videoWorker;
                            VideoSession.OutputLease lease=shadeRegion!=null?shadeLease:
                                    (worker==null?null:worker.captureOutputNoticeLease());
                            PeripheralShade region=shadeRegion!=null&&worker!=shadeWorker?null:
                                    shadeCandidate(worker,lease,progress);
                            if(region!=null&&(shadeRegion==null||shadeRegion.sameGeometry(region))){
                                shadePercent=progress;shadeWorker=worker;shadeLease=lease;shadeRegion=region;
                            }else clearShade();
                        }
                    }
                    refreshShade();
                }
                public void onStartTrackingTouch(SeekBar bar){}
                public void onStopTrackingTouch(SeekBar bar){}
            });
            addHint(controls,R.string.peripheral_shade_hint);
            focusChartButton=createStyledButton(text(R.string.focus_chart_show),UI_CARD);
            focusChartButton.setLines(2);
            focusChartButton.setEnabled(false);
            focusChartButton.setOnClickListener(v -> toggleFocusChart());
            controls.addView(focusChartButton);
            addHint(controls,R.string.focus_chart_hint);
            fullAlignmentButton=createStyledButton(text(R.string.full_alignment_open),UI_CARD);
            fullAlignmentButton.setLines(2);fullAlignmentButton.setEnabled(false);
            fullAlignmentButton.setOnClickListener(v -> openFullAlignment());
            controls.addView(fullAlignmentButton);
            fullAlignmentStatus=label("",11,UI_MUTED,false);controls.addView(fullAlignmentStatus);
            addHint(controls,R.string.full_alignment_hint);
            recipeOpen=createStyledButton(text(R.string.portable_optics_open),UI_CARD);
            recipeOpen.setEnabled(false);recipeOpen.setOnClickListener(v->openRecipe());controls.addView(recipeOpen);
            recipeCopy=createStyledButton(text(R.string.portable_optics_copy),UI_CARD);
            recipeCopy.setEnabled(false);recipeCopy.setOnClickListener(v->copyLocalRecipe());controls.addView(recipeCopy);
            recipeInput=new EditText(MainActivity.this);
            recipeInput.setInputType(android.text.InputType.TYPE_CLASS_TEXT|android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            recipeInput.setSingleLine(true);recipeInput.setHorizontallyScrolling(true);
            recipeInput.setTextColor(UI_TEXT);recipeInput.setHint(text(R.string.portable_optics_input_hint));recipeInput.setSaveEnabled(false);
            int recipeIme=android.view.inputmethod.EditorInfo.IME_ACTION_DONE|android.view.inputmethod.EditorInfo.IME_FLAG_NO_EXTRACT_UI|android.view.inputmethod.EditorInfo.IME_FLAG_NO_FULLSCREEN;
            if(Build.VERSION.SDK_INT>=26){recipeInput.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);recipeIme|=android.view.inputmethod.EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING;}
            recipeInput.setImeOptions(recipeIme);
            recipeInput.setImeActionLabel(text(R.string.portable_optics_review),android.view.inputmethod.EditorInfo.IME_ACTION_DONE);
            recipeInput.setVisibility(View.GONE);controls.addView(recipeInput);
            LinearLayout recipeActions=row();recipeReview=createStyledButton(text(R.string.portable_optics_review),UI_CARD);
            recipeApply=createStyledButton(text(R.string.portable_optics_apply),UI_CARD);recipeCancel=createStyledButton(text(R.string.portable_optics_cancel),UI_CARD);
            for(Button b:new Button[]{recipeReview,recipeApply,recipeCancel}){b.setVisibility(View.GONE);recipeActions.addView(b,new LinearLayout.LayoutParams(0,dp(42),1f));}
            controls.addView(recipeActions);recipeReport=label("",11,UI_MUTED,false);controls.addView(recipeReport);
            // Landscape keyboards can overlay the dialog's Compare button.
            // Their explicit action performs review only; never Apply or a newline.
            recipeInput.setOnEditorActionListener((view,action,event)->{
                final boolean enter=event!=null&&event.getKeyCode()==android.view.KeyEvent.KEYCODE_ENTER;
                if(action!=android.view.inputmethod.EditorInfo.IME_ACTION_DONE&&!enter)return false;
                if(event!=null&&((event.getAction()!=android.view.KeyEvent.ACTION_DOWN&&event.getAction()!=android.view.KeyEvent.ACTION_UP)||event.getRepeatCount()!=0))return true;
                if(recipeInput.isShown()&&recipeReview.isEnabled()&&!recipeBadInput&&recipeCurrent())reviewRecipe();
                return true;
            });
            recipeUndo=createStyledButton(text(R.string.portable_optics_undo),UI_CARD);
            recipeUndo.setEnabled(false);recipeUndo.setVisibility(View.GONE);recipeUndo.setOnClickListener(v->undoRecipe());controls.addView(recipeUndo);
            recipeInput.setFilters(new android.text.InputFilter[]{(src,start,end,dest,dstart,dend)->{
                boolean valid=OpticsRecipeSession.allowedEdit(src,start,end,dest,dstart,dend);
                if(!valid){
                    recipeBadInput=true;recipeSession.edited(recipeTicket);recipeResult=null;
                    recipeReview.setEnabled(false);recipeApply.setEnabled(false);
                    setTextIfChanged(recipeReport,text(R.string.portable_optics_bad_format));
                    return OpticsRecipeSession.rejectedReplacement(dest,dstart,dend);
                }
                if(!recipeMutatingText&&recipeTicket!=null){
                    // A valid correction (even re-pasting identical text) can
                    // be reviewed again; it never restores a prior review.
                    recipeBadInput=false;recipeSession.edited(recipeTicket);recipeResult=null;
                    recipeApply.setEnabled(false);
                    recipeReview.setEnabled(dest.length()-(dend-dstart)+(end-start)>0);
                    setTextIfChanged(recipeReport,text(R.string.portable_optics_waiting));
                }
                return null;
            }});
            recipeInput.addTextChangedListener(new android.text.TextWatcher(){
                public void beforeTextChanged(CharSequence value,int start,int count,int after){}
                public void onTextChanged(CharSequence value,int start,int before,int count){if(!recipeMutatingText){recipeSession.edited(recipeTicket);recipeResult=null;recipeApply.setEnabled(false);recipeReview.setEnabled(recipeTicket!=null&&!recipeBadInput&&value.length()>0);}}
                public void afterTextChanged(android.text.Editable value){}
            });
            recipeReview.setOnClickListener(v->reviewRecipe());recipeApply.setOnClickListener(v->applyRecipe());recipeCancel.setOnClickListener(v->closeRecipe(true));
            addHint(controls,R.string.portable_optics_hint);
            addAdjustment(controls, R.string.ui_picture_scale, 50, 150, 5,
                    () -> Math.round(eyeScale * 100), v -> eyeScale = v / 100f, "%", false);
            addAdjustment(controls, R.string.ui_vertical_offset, -400, 400, 10,
                    () -> eyeOffsetY, v -> eyeOffsetY = v, " px", true);
            addAdjustment(controls, R.string.ui_eye_shift, -100, 100, 2,
                    () -> eyeSepX, v -> { eyeSepX = v; VRFusionService.sendUdpToDriver("SET_IPD_SHIFT " + v); },
                    " px", true);
            addAdjustment(controls, R.string.ui_screen_divider, 0, 200, 2,
                    () -> dividerWidth, v -> dividerWidth = v, " px", false);
            shiftStatus = label("", 11, UI_MUTED, false);
            controls.addView(shiftStatus);
            addHint(controls, R.string.ui_eye_shift_hint);
            linkScale = addSwitch(controls, R.string.ui_link_render_scale, linkRenderScale, value -> {
                linkRenderScale = value;
                saveDisplaySettings();
            });
            addHint(controls, R.string.ui_link_render_hint);

            addSection(controls, R.string.ui_interface_section);
            addHint(controls, R.string.ui_language_title);
            languageStatus = label("",12,UI_MUTED,false);
            controls.addView(languageStatus);
            languageSystem = createStyledButton(text(R.string.ui_language_system),UI_CARD);
            languageEnglish = createStyledButton(text(R.string.ui_language_english),UI_CARD);
            languageRussian = createStyledButton(text(R.string.ui_language_russian),UI_CARD);
            languageSystem.setOnClickListener(v -> chooseLanguage(UiLanguageChoice.SYSTEM,languageSystem));
            languageEnglish.setOnClickListener(v -> chooseLanguage(UiLanguageChoice.ENGLISH,languageEnglish));
            languageRussian.setOnClickListener(v -> chooseLanguage(UiLanguageChoice.RUSSIAN,languageRussian));
            controls.addView(languageSystem); controls.addView(languageEnglish); controls.addView(languageRussian);
            addHint(controls,R.string.ui_language_hint);
            addAdjustment(controls, R.string.ui_hud_scale, 50, 160, 5,
                    () -> Math.round(uiScale * 100), v -> uiScale = v / 100f, "%", false);
            addSwitch(controls, R.string.video_output_notice_allow, videoOutputNoticeEnabled, value -> {
                clearVideoOutputNotice();
                videoOutputNoticeEnabled = value;
            });
            addHint(controls, R.string.video_output_notice_hint);
            addSwitch(controls, R.string.stillness_dimmer_allow, stillnessDimmerEnabled, value -> {
                stillnessDimmerEnabled=value;
                wakeStillnessDimmer();
            });
            addHint(controls, R.string.stillness_dimmer_hint);

            addSection(controls,R.string.ui_playback_section);
            localPlaybackMute=addSwitch(controls,R.string.ui_playback_local_mute,playbackMuteState().local,value -> {
                if(localPlaybackMuteAllowed()){
                    PLAYBACK_MUTE.setLocal(value);
                }
                refreshPlaybackMute();
            });
            playbackMuteStatus=label(playbackMuteText(playbackMuteState()),12,UI_MUTED,false);
            controls.addView(playbackMuteStatus);
            audioAgeStatus=label(text(R.string.audio_age_unknown),12,UI_MUTED,false);
            controls.addView(audioAgeStatus);
            addHint(controls,R.string.ui_playback_mute_hint);
            LinearLayout gainHeader=row();
            addWeighted(gainHeader,label(text(R.string.ui_playback_gain),13,UI_TEXT,true),1);
            playbackGainValue=label(text(R.string.ui_playback_gain_value,playbackMuteState().gainPercent),13,UI_TEXT,false);
            gainHeader.addView(playbackGainValue);controls.addView(gainHeader);
            playbackGain=new SeekBar(MainActivity.this);playbackGain.setMax(100);
            playbackGain.setSaveEnabled(false);playbackGain.setContentDescription(text(R.string.ui_playback_gain));
            playbackGain.setProgress(playbackMuteState().gainPercent);controls.addView(playbackGain,new LinearLayout.LayoutParams(-1,dp(48)));
            playbackGain.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener(){
                public void onProgressChanged(SeekBar bar,int progress,boolean fromUser){
                    if(!fromUser)return;
                    if(localPlaybackGainAllowed()&&PLAYBACK_MUTE.setLocalGain(progress))saveRememberedPlaybackGain(MainActivity.this);
                    refreshPlaybackMute();
                }
                public void onStartTrackingTouch(SeekBar bar){}
                public void onStopTrackingTouch(SeekBar bar){}
            });
            addHint(controls,R.string.ui_playback_gain_hint);
            rememberGain=addSwitch(controls,R.string.ui_playback_remember_gain,rememberPlaybackGain,value->{
                if(localRememberGainAllowed())setRememberPlaybackGain(MainActivity.this,value);
                refreshPlaybackMute();
            });
            addHint(controls,R.string.ui_playback_remember_hint);
            playbackRouteRead=createStyledButton(text(R.string.playback_route_read),UI_CARD);
            playbackRouteRead.setOnClickListener(v->beginPlaybackRoute());controls.addView(playbackRouteRead);
            playbackRouteReport=label(text(R.string.playback_route_unknown),12,UI_MUTED,false);controls.addView(playbackRouteReport);
            playbackRouteCopy=createStyledButton(text(R.string.local_diag_copy),UI_CARD);playbackRouteCopy.setEnabled(false);
            playbackRouteCopy.setOnClickListener(v->copyPlaybackRoute());controls.addView(playbackRouteCopy);
            addHint(controls,R.string.playback_route_hint);
            LinearLayout playbackStatsActions=row();
            playbackStatsRead=createStyledButton(text(R.string.playback_stats_read),UI_CARD);
            playbackStatsCancel=createStyledButton(text(R.string.playback_stats_cancel),UI_CARD);
            playbackStatsActions.addView(playbackStatsRead,new LinearLayout.LayoutParams(0,dp(42),1f));
            playbackStatsActions.addView(playbackStatsCancel,new LinearLayout.LayoutParams(0,dp(42),1f));
            controls.addView(playbackStatsActions);
            playbackStatsReport=label(text(R.string.playback_stats_idle),12,UI_MUTED,false);
            controls.addView(playbackStatsReport);
            playbackStatsCopy=createStyledButton(text(R.string.local_diag_copy),UI_CARD);
            playbackStatsCopy.setEnabled(false);playbackStatsCopy.setOnClickListener(v->copyPlaybackStats());
            controls.addView(playbackStatsCopy);
            addHint(controls,R.string.local_diag_copy_hint);
            addHint(controls,R.string.playback_stats_hint);
            playbackStatsRead.setOnClickListener(v -> beginPlaybackStats());
            playbackStatsCancel.setOnClickListener(v -> clearPlaybackStats());
            playbackStatsCancel.setEnabled(false);

            addSection(controls, R.string.ui_tracking_section);
            roll = addSwitch(controls, R.string.ui_roll_inversion, VRFusionService.invertRoll, value -> {
                wakeStillnessDimmer();
                VRFusionService.invertRoll = value;
                saveDisplaySettings();
            });
            flip = addSwitch(controls, R.string.ui_flip_orientation, VRFusionService.flipYaw180, value -> {
                VRFusionService.flipYaw180 = value;
                manualRecenter();
                saveDisplaySettings();
                refreshControlStates();
            });
            auto = addSwitch(controls, R.string.ui_auto_recenter, autoRecenterOnVideo, value -> {
                autoRecenterOnVideo = value;
                if (!value) cancelVideoRecenter();
                saveDisplaySettings();
            });
            addSection(controls, R.string.ui_camera_requested);
            camera = createStyledButton("", UI_CARD);
            camera.setOnClickListener(v -> showCameraPicker());
            controls.addView(camera, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT));
            cameraStatus = label("", 11, UI_MUTED, false);
            controls.addView(cameraStatus);
            addHint(controls, R.string.ui_camera_hint);

            addSection(controls,R.string.companion_title);
            addHint(controls,R.string.companion_help);
            Button companion=createStyledButton(text(R.string.companion_open),UI_CARD);
            controls.addView(companion);
            companion.setOnClickListener(v->{
                Window window=dialog.getWindow();VideoWorker worker=videoWorker;
                if(!isAlive(MainActivity.this)||!videoResumed||settingsPanel!=this||settingsDialog!=dialog||!dialog.isShowing()||window==null||!window.getDecorView().hasWindowFocus()||!proximityInteractiveUnlocked()||VRFusionService.trackingBusy()||h2SurfaceFence!=null||UPDATES.busy()||VIDEO.isQuarantined()||(worker!=null&&worker.connectedPeer!=0)){
                    showCenteredNotice(text(R.string.companion_busy));return;
                }
                dialog.dismiss();startActivity(new Intent(MainActivity.this,CompanionActivity.class));
            });
            addSection(controls, R.string.profile_identity_title);
            installIdentitySharing = addSwitch(controls, R.string.profile_identity_allow,
                    VRFusionService.installIdentitySharingEnabled(), value -> {
                        VRFusionService.setInstallIdentitySharing(value);
                        refreshSwitchStates();
                    });
            addHint(controls, R.string.profile_identity_hint);

            addSection(controls,R.string.imu_priority_title);
            addHint(controls,R.string.imu_priority_help);
            imuPriorityArm=createStyledButton(text(R.string.imu_priority_arm),UI_CARD);
            imuPriorityArm.setEnabled(false);
            imuPriorityReport=label(text(R.string.imu_priority_off),12,UI_MUTED,false);
            controls.addView(imuPriorityArm);controls.addView(imuPriorityReport);
            imuPriorityArm.setOnClickListener(v->{
                if(!imuPriorityArmAllowed())return;
                String destination=ipInput.getText().toString().trim();long now=SystemClock.elapsedRealtime();
                if(ImuTrafficPriority.LOCAL_CONSENT.armed(imuPriorityOwner,destination,now))cancelImuPriorityConsent();
                else ImuTrafficPriority.LOCAL_CONSENT.arm(imuPriorityOwner,destination,now);
                reconcileImuPriority();
            });

            addSection(controls,R.string.h2_pairing_title);
            addHint(controls,R.string.h2_pairing_help);
            EditText h2Pin=new EditText(MainActivity.this);
            h2Pin.setSingleLine(true);h2Pin.setSaveEnabled(false);
            h2Pin.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            h2Pin.setHint(text(R.string.h2_pairing_pin));
            // Preserve an excess character so malformed paste is rejected, not silently truncated to a valid pin.
            h2Pin.setFilters(new android.text.InputFilter[]{new android.text.InputFilter.LengthFilter(65)});
            controls.addView(h2Pin,new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.WRAP_CONTENT));
            Button armH2=createStyledButton(text(R.string.h2_pairing_arm),UI_CARD);
            Button cancelH2=createStyledButton(text(R.string.h2_pairing_cancel),UI_CARD);
            Button startH2=createStyledButton(text(R.string.h2_video_start),UI_CARD);
            startH2.setEnabled(false);
            TextView pairReport=label(text(R.string.h2_pairing_off),12,UI_MUTED,false);
            final Object[] reportEpoch={null};
            controls.addView(armH2);controls.addView(cancelH2);controls.addView(startH2);controls.addView(pairReport);
            addHint(controls,R.string.h2_video_help);
            h2Pin.addTextChangedListener(new android.text.TextWatcher(){
                public void beforeTextChanged(CharSequence s,int start,int count,int after){}
                public void onTextChanged(CharSequence s,int start,int before,int count){cancelH2Pairing();reportEpoch[0]=null;startH2.setEnabled(false);pairReport.setText(text(R.string.h2_pairing_off));}
                public void afterTextChanged(android.text.Editable value){}
            });
            armH2.setOnClickListener(v->{
                Window window=dialog.getWindow();
                if(!isAlive(MainActivity.this)||!videoResumed||activeMainActivity!=MainActivity.this||settingsPanel!=this||settingsDialog!=dialog||!dialog.isShowing()||window==null||!window.getDecorView().hasWindowFocus()||!armH2.isShown()||!proximityInteractiveUnlocked()||VRFusionService.trackingBusy()||VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)!=ButtonAction.START||UPDATES.busy())return;
                String pin=h2Pin.getText().toString();
                if(!H2AndroidPairing.arm(h2PairingOwner,pin)){reportEpoch[0]=null;pairReport.setText(text(R.string.h2_pairing_invalid));return;}
                pairReport.setText(text(R.string.h2_pairing_armed));
                // Do not let an earlier timer overwrite a subsequent state.
                Object epoch=new Object();reportEpoch[0]=epoch;
                pairReport.postDelayed(new Runnable(){public void run(){
                    if(reportEpoch[0]!=epoch||settingsPanel!=SettingsPanel.this||settingsDialog!=dialog||!dialog.isShowing())return;
                    H2PairingGate.Status status=H2AndroidPairing.status(h2PairingOwner);
                    startH2.setEnabled(status==H2PairingGate.Status.EXCHANGED);
                    int message=status==H2PairingGate.Status.WAITING?R.string.h2_pairing_armed:status==H2PairingGate.Status.PREPARING?R.string.h2_pairing_preparing:status==H2PairingGate.Status.EXCHANGED?R.string.h2_pairing_exchanged:R.string.h2_pairing_off;
                    pairReport.setText(text(message));if(status!=H2PairingGate.Status.OFF)pairReport.postDelayed(this,500L);
                }},500L);
            });
            cancelH2.setOnClickListener(v->{cancelH2Pairing();reportEpoch[0]=null;startH2.setEnabled(false);pairReport.setText(text(R.string.h2_pairing_off));});
            startH2.setOnClickListener(v->{if(!armH2Video(this,dialog)){startH2.setEnabled(false);pairReport.setText(text(R.string.h2_pairing_invalid));}});

            addSection(controls, R.string.cable_turn_title);
            cableZero=createStyledButton(text(R.string.cable_turn_zero),UI_CARD);
            cableDisable=createStyledButton(text(R.string.cable_turn_disable),UI_CARD);
            cableReport=label(text(cableTurnOpted?R.string.cable_turn_unknown:R.string.cable_turn_off),12,UI_MUTED,false);
            cableZero.setEnabled(false);
            cableDisable.setEnabled(cableTurnOpted);
            cableZero.setOnClickListener(v -> beginCableTurn(this));
            cableDisable.setOnClickListener(v -> {
                if(settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing())disableCableTurn();
            });
            controls.addView(cableZero,new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.WRAP_CONTENT));
            controls.addView(cableDisable,new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.WRAP_CONTENT));
            controls.addView(cableReport);
            addHint(controls,R.string.cable_turn_hint);

            addSection(controls, R.string.power_diagnostics_title);
            Button readPower = createStyledButton(text(R.string.power_diagnostics_read), UI_CARD);
            TextView powerReport = label("", 12, UI_MUTED, false);
            final ThermalAdvisoryWindow thermalAdvice = new ThermalAdvisoryWindow();
            final PowerDiagnostics.ChargingTrend chargingTrend = new PowerDiagnostics.ChargingTrend();
            powerDecoderReport=label(text(R.string.power_decoder_unknown),12,UI_MUTED,false);
            powerDisplayReport=label(formatLocalDisplay(DisplayRefreshTelemetry.LocalSample.unknown()),12,UI_MUTED,false);
            controls.addView(readPower, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT));
            controls.addView(powerReport);
            powerCopy=createStyledButton(text(R.string.local_diag_copy),UI_CARD);
            powerCopy.setEnabled(false);
            powerCopy.setOnClickListener(v -> copyPowerReport());
            controls.addView(powerCopy);
            controls.addView(powerDisplayReport);
            controls.addView(powerDecoderReport);
            addHint(controls,R.string.power_decoder_hint);
            addHint(controls, R.string.power_diagnostics_hint);
            readPower.setOnClickListener(v -> {
                if(CODEC_DOCTOR_FLIGHT.busy())return;
                cancelCodecDoctorReadback();
                if (!POWER_DIAGNOSTICS_ACTIVE.compareAndSet(false, true)) {
                    powerReport.setText(text(R.string.power_diagnostics_other_busy));
                    return;
                }
                final DecoderActivity.LocalObservation observation=beginPowerDecoderObservation();
                final Object displayRead=beginPowerDisplayObservation();
                readPower.setEnabled(false);
                powerReport.setText(text(R.string.power_diagnostics_busy));
                try {
                    Thread worker = new Thread(() -> {
                        PowerDiagnostics.Sample reading;
                        try {
                            reading = AndroidPowerDiagnostics.read(getApplicationContext());
                        } catch (RuntimeException e) {
                            reading = new PowerDiagnostics.Sample(Integer.MIN_VALUE, Integer.MIN_VALUE,
                                    Integer.MIN_VALUE, null, null, null);
                        } finally {
                            POWER_DIAGNOSTICS_ACTIVE.set(false);
                        }
                        final PowerDiagnostics.Sample sample = reading;
                        runOnUiThread(() -> {
                            if (settingsPanel != this || !dialog.isShowing() || isFinishing() || isDestroyed()) return;
                            final long now=SystemClock.elapsedRealtime();
                            PowerDiagnostics.ChargingTrend.Observation trend=null;
                            if(powerDisplayAllowed())trend=chargingTrend.observe(sample,now);
                            else chargingTrend.clear();
                            String report=formatPowerDiagnostics(sample,thermalAdvice.observe(sample,now));
                            if(trend!=null)report+="\n"+text(R.string.power_charging_trend,
                                    trend.deltaTenthsC/10.0,trend.intervalMs/1000L);
                            powerReport.setText(report);
                            clearPowerExport();
                            PowerReportReceipt candidate=PowerReportReceipt.create(sample,now,powerDisplayAllowed()&&!UPDATES.busy());
                            powerExport=candidate;
                            if(candidate!=null){
                                powerCopy.setText(text(R.string.local_diag_copy));powerCopy.setEnabled(true);
                                powerCopy.postDelayed(() -> {if(powerExport==candidate&&candidate.current(SystemClock.elapsedRealtime(),powerDisplayAllowed()&&!UPDATES.busy())==null)clearPowerExport();},Math.max(0L,PowerReportReceipt.MAX_AGE_MS-(now-sample.sampledAtMs)));
                            }
                            if(displayRead!=null&&powerDisplayScope==displayRead){
                                if(powerDisplayAllowed()){
                                    powerDisplayScope=null;
                                    setTextIfChanged(powerDisplayReport,formatLocalDisplay(sample.display.currentAt(SystemClock.elapsedRealtime())));
                                }else clearPowerDisplayObservation();
                            }
                            if(observation!=null&&powerDecoderScope==observation){
                                observation.powerRead(sample.sampledAtMs,SystemClock.elapsedRealtime());
                                reconcilePowerDecoderObservation();
                            }
                            readPower.setEnabled(true);
                        });
                    }, "local-power-snapshot");
                    worker.setDaemon(true);
                    worker.start();
                } catch (RuntimeException e) {
                    POWER_DIAGNOSTICS_ACTIVE.set(false);
                    powerReport.setText(text(R.string.power_unknown));
                    clearPowerDecoderObservation();
                    clearPowerDisplayObservation();
                    readPower.setEnabled(true);
                }
            });

            addSection(controls, R.string.codec_advertisement_title);
            addHint(controls, R.string.codec_advertisement_hint);
            codecRead=createStyledButton(text(R.string.codec_advertisement_read),UI_CARD);
            codecCancel=createStyledButton(text(R.string.codec_advertisement_cancel),UI_CARD);
            codecReport=label(text(R.string.codec_advertisement_idle),12,UI_MUTED,false);
            codecRead.setEnabled(false);
            codecCancel.setEnabled(false);
            LinearLayout codecActions=row();
            addWeighted(codecActions,codecRead,1f);
            addWeighted(codecActions,codecCancel,1f);
            controls.addView(codecActions);
            controls.addView(codecReport);
            codecRead.setOnClickListener(v -> beginCodecAdvertisement());
            codecCancel.setOnClickListener(v -> {
                if(settingsPanel!=this||settingsDialog!=dialog||!dialog.isShowing())return;
                clearCodecAdvertisementView();
                codecReport.setText(text(R.string.codec_advertisement_cancelled));
            });

            addSection(controls,R.string.codec_doctor_readback_title);
            addHint(controls,R.string.codec_doctor_readback_hint);
            codecDoctorRead=createStyledButton(text(R.string.codec_doctor_readback_start),UI_CARD);
            codecDoctorCancel=createStyledButton(text(R.string.codec_doctor_readback_cancel),UI_CARD);
            codecDoctorReport=label(text(R.string.codec_doctor_readback_idle),12,UI_MUTED,false);
            codecDoctorRead.setEnabled(false);codecDoctorCancel.setEnabled(false);
            LinearLayout doctorActions=row();
            addWeighted(doctorActions,codecDoctorRead,1f);addWeighted(doctorActions,codecDoctorCancel,1f);
            controls.addView(doctorActions);controls.addView(codecDoctorReport);
            codecDoctorRead.setOnClickListener(v -> beginCodecDoctorReadback());
            codecDoctorCancel.setOnClickListener(v -> {
                if(settingsPanel!=this||settingsDialog!=dialog||!dialog.isShowing())return;
                clearCodecDoctorView();
                codecDoctorReport.setText(text(R.string.codec_doctor_readback_cancelled));
            });

            addSection(controls, R.string.gyro_rest_title);
            addHint(controls, R.string.gyro_rest_warning);
            addHint(controls, R.string.gyro_rest_scope_hint);
            gyroRestButton = createStyledButton(text(R.string.gyro_rest_start), UI_CARD);
            gyroRestCancel = createStyledButton(text(R.string.gyro_rest_cancel), UI_CARD);
            gyroRestCopy = createStyledButton(text(R.string.local_diag_copy), UI_CARD);gyroRestCopy.setEnabled(false);
            gyroRestReport = label(text(R.string.gyro_rest_idle), 12, UI_MUTED, false);
            gyroRestButton.setEnabled(false);
            gyroRestCancel.setEnabled(false);
            LinearLayout gyroActions = row();
            addWeighted(gyroActions, gyroRestButton, 1f);
            addWeighted(gyroActions, gyroRestCancel, 1f);
            controls.addView(gyroActions);
            controls.addView(gyroRestReport);controls.addView(gyroRestCopy);
            gyroRestCopy.setOnClickListener(v -> copyGyroRest());
            gyroRestButton.setOnClickListener(v -> beginGyroRest());
            gyroRestCancel.setOnClickListener(v -> {
                if (settingsPanel != this || settingsDialog != dialog) return;
                cancelGyroRestDiagnostic();
                gyroRestReport.setText(text(R.string.gyro_rest_cancelled));
            });

            addSection(controls,R.string.magnetic_title);
            addHint(controls,R.string.magnetic_hint);
            magneticRead=createStyledButton(text(R.string.magnetic_read),UI_CARD);
            magneticCancel=createStyledButton(text(R.string.gyro_rest_cancel),UI_CARD);
            magneticCopy=createStyledButton(text(R.string.local_diag_copy),UI_CARD);
            magneticReport=label(text(R.string.magnetic_idle),12,UI_MUTED,false);
            magneticRead.setEnabled(false);magneticCancel.setEnabled(false);magneticCopy.setEnabled(false);
            LinearLayout magneticActions=row();
            addWeighted(magneticActions,magneticRead,1f);addWeighted(magneticActions,magneticCancel,1f);
            controls.addView(magneticActions);controls.addView(magneticReport);controls.addView(magneticCopy);
            magneticCopy.setOnClickListener(v->copyMagnetic());
            magneticRead.setOnClickListener(v->beginMagnetic());
            magneticCancel.setOnClickListener(v->{
                if(settingsPanel!=this||settingsDialog!=dialog)return;
                cancelGyroRestDiagnostic();
                magneticReport.setText(text(R.string.gyro_rest_cancelled));
            });

            addSection(controls, R.string.proximity_title);
            addHint(controls, R.string.proximity_hint);
            proximityRead=createStyledButton(text(R.string.proximity_read),UI_CARD);
            proximityCancel=createStyledButton(text(R.string.proximity_cancel),UI_CARD);
            proximityReport=label(text(R.string.proximity_idle),12,UI_MUTED,false);
            proximityRead.setEnabled(false);
            proximityCancel.setEnabled(false);
            LinearLayout proximityActions=row();
            addWeighted(proximityActions,proximityRead,1f);
            addWeighted(proximityActions,proximityCancel,1f);
            controls.addView(proximityActions);
            controls.addView(proximityReport);
            proximityRead.setOnClickListener(v -> beginProximity());
            proximityCancel.setOnClickListener(v -> {
                if (settingsPanel!=this || settingsDialog!=dialog) return;
                cancelLocalProximityDiagnostic();
            });

            addSection(controls, R.string.vsync_callback_title);
            addHint(controls, R.string.vsync_callback_hint);
            vsyncRead=createStyledButton(text(R.string.vsync_callback_start),UI_CARD);
            vsyncCancel=createStyledButton(text(R.string.vsync_callback_cancel),UI_CARD);
            vsyncReport=label(text(R.string.vsync_callback_idle),12,UI_MUTED,false);
            vsyncRead.setEnabled(false);
            vsyncCancel.setEnabled(false);
            LinearLayout vsyncActions=row();
            addWeighted(vsyncActions,vsyncRead,1f);
            addWeighted(vsyncActions,vsyncCancel,1f);
            controls.addView(vsyncActions);
            controls.addView(vsyncReport);
            vsyncCopy=createStyledButton(text(R.string.local_diag_copy),UI_CARD);
            vsyncCopy.setEnabled(false);vsyncCopy.setOnClickListener(v->copyVsync());controls.addView(vsyncCopy);
            vsyncRead.setOnClickListener(v -> beginVsync());
            vsyncCancel.setOnClickListener(v -> clearVsyncView());
            timelineRead=createStyledButton(text(R.string.frame_timeline_start),UI_CARD);
            timelineCancel=createStyledButton(text(R.string.vsync_callback_cancel),UI_CARD);
            timelineReport=label(text(Build.VERSION.SDK_INT>=33?R.string.frame_timeline_idle:R.string.frame_timeline_unsupported),12,UI_MUTED,false);
            timelineRead.setEnabled(false);timelineCancel.setEnabled(false);
            LinearLayout timelineActions=row();
            addWeighted(timelineActions,timelineRead,1f);addWeighted(timelineActions,timelineCancel,1f);
            controls.addView(timelineActions);controls.addView(timelineReport);
            timelineCopy=createStyledButton(text(R.string.local_diag_copy),UI_CARD);
            timelineCopy.setEnabled(false);timelineCopy.setOnClickListener(v->copyTimeline());
            controls.addView(timelineCopy);
            localHandoffCopy=createStyledButton(text(R.string.local_handoff_copy),UI_CARD);
            localHandoffCopy.setOnClickListener(v->copyLocalHandoff());controls.addView(localHandoffCopy);
            addHint(controls,R.string.local_diag_copy_hint);
            addHint(controls,R.string.frame_timeline_hint);
            timelineRead.setOnClickListener(v -> beginTimeline());
            timelineCancel.setOnClickListener(v -> clearTimelineView());


            notice = label(text(R.string.ui_calibration_hint), 11, UI_MUTED, false);
            notice.setMaxLines(2);
            notice.setPadding(dp(3), dp(3), dp(3), 0);
            root.addView(notice);
            LinearLayout footer = row();
            Button recenter = createStyledButton(text(R.string.settings_center), UI_CARD);
            recenter.setOnClickListener(v -> {
                manualRecenter();
                showCenteredNotice(text(R.string.view_recentered));
            });
            Button reset = createStyledButton(text(R.string.settings_reset), UI_WARN);
            reset.setOnClickListener(v -> openDisplayResetReview(reset));
            Button close = createStyledButton(text(R.string.settings_close), UI_ACCENT);
            close.setOnClickListener(v -> dialog.dismiss());
            addWeighted(footer, recenter, 1f);
            addWeighted(footer, reset, 1f);
            addWeighted(footer, close, 1.2f);
            root.addView(footer);
        }

        private DisplayResetReview.State displayResetState(){
            return new DisplayResetReview.State(eyeScale,uiScale,eyeOffsetY,dividerWidth,eyeSepX,shadePercent,camMode,
                    linkRenderScale,VRFusionService.invertRoll,VRFusionService.flipYaw180,autoRecenterOnVideo);
        }
        private DisplayResetReview.Scope displayResetScope(){
            if(VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.STOPPING)return null;
            LocalHandoffStatus.Tracking observed=VRFusionService.localTrackingForHandoff();
            VRFusionService service=VRFusionService.activeService;
            String destination=VRFusionService.getTrackingDestination();
            if(observed==LocalHandoffStatus.Tracking.ACTIVE&&VRFusionService.isServiceActive&&service!=null&&!destination.isEmpty())
                return new DisplayResetReview.Scope(displayResetGeneration,service,true,destination);
            if(observed==LocalHandoffStatus.Tracking.INACTIVE&&!VRFusionService.isServiceActive&&destination.isEmpty())
                return new DisplayResetReview.Scope(displayResetGeneration,service,false,destination);
            return null; // a pending, retiring or uncertain destination is not a review scope
        }
        private boolean displayResetBaseAllowed(){
            Window window=dialog.getWindow();
            return Looper.myLooper()==Looper.getMainLooper()&&isAlive(MainActivity.this)&&videoResumed
                    &&settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().getWindowVisibility()==View.VISIBLE&&fullAlignmentView==null
                    &&cameraDialog==null&&!UPDATES.busy()&&h2SurfaceFence==null&&!CompanionRole.active()
                    &&proximityInteractiveUnlocked();
        }
        private boolean displayResetConfirmAllowed(AlertDialog review){
            Window window=review==null?null:review.getWindow();
            Button confirm=review==null?null:review.getButton(DialogInterface.BUTTON_POSITIVE);
            return review!=null&&displayResetBaseAllowed()&&displayResetDialog==review&&review.isShowing()&&window!=null
                    &&window.getDecorView().getWindowVisibility()==View.VISIBLE&&window.getDecorView().hasWindowFocus()
                    &&confirm!=null&&confirm.isShown()&&confirm.getGlobalVisibleRect(new android.graphics.Rect());
        }
        private String resetPercent(float value){return String.format(java.util.Locale.ROOT,"%.2f%%",value*100f);}
        private String resetPx(int value){return value+" px";}
        private String resetToggle(boolean value){return text(value?R.string.ui_toggle_on:R.string.ui_toggle_off);}
        private void addResetRow(LinearLayout list,int labelId,String before,String after){
            TextView value=label(text(R.string.display_reset_transition,text(labelId),before,after),14,UI_TEXT,false);
            value.setPadding(0,dp(4),0,dp(4));list.addView(value);
        }
        private void populateResetReview(LinearLayout list,DisplayResetReview.State before){
            DisplayResetReview.State after=DisplayResetReview.DEFAULTS;
            list.addView(label(text(R.string.display_reset_effects),14,UI_WARN,false));
            addResetRow(list,R.string.ui_picture_scale,resetPercent(before.picture),resetPercent(after.picture));
            addResetRow(list,R.string.ui_hud_scale,resetPercent(before.hud),resetPercent(after.hud));
            addResetRow(list,R.string.ui_vertical_offset,resetPx(before.vertical),resetPx(after.vertical));
            addResetRow(list,R.string.ui_screen_divider,resetPx(before.divider),resetPx(after.divider));
            addResetRow(list,R.string.ui_eye_shift,resetPx(before.shift),resetPx(after.shift));
            addResetRow(list,R.string.peripheral_shade_title,before.shade+"%",after.shade+"%");
            addResetRow(list,R.string.ui_camera_requested,getCamModeFullName(before.camera),getCamModeFullName(after.camera));
            addResetRow(list,R.string.ui_link_render_scale,resetToggle(before.link),resetToggle(after.link));
            addResetRow(list,R.string.ui_roll_inversion,resetToggle(before.roll),resetToggle(after.roll));
            addResetRow(list,R.string.ui_flip_orientation,resetToggle(before.flip),resetToggle(after.flip));
            addResetRow(list,R.string.ui_auto_recenter,resetToggle(before.auto),resetToggle(after.auto));
        }
        private boolean displayResetPreference(String key){
            return key==null||key.equals("eye_scale")||key.equals("ui_scale")||key.equals("eye_offset_y")
                    ||key.equals("divider_width")||key.equals("eye_sep_x")||key.equals("invert_roll")
                    ||key.equals("flip_yaw_180")||key.equals("link_render_scale")||key.equals("auto_recenter_video");
        }
        private void openDisplayResetReview(Button reset){
            if(displayResetDialog!=null||!displayResetBaseAllowed()||!settingsNavigationAllowed()
                    ||!reset.isShown()||!reset.getGlobalVisibleRect(new android.graphics.Rect()))return;
            finishAdjustmentInputs(); // settle an already explicit adjustment before snapshot
            DisplayResetReview.State before=displayResetState();
            DisplayResetReview.Scope scope=displayResetScope();
            if(scope==null||!before.valid()){setTextIfChanged(notice,text(R.string.display_reset_stale));return;}
            try{
                ScrollView scroll=new ScrollView(MainActivity.this);scroll.setFillViewport(false);
                LinearLayout list=column();list.setPadding(dp(20),dp(8),dp(20),dp(8));
                populateResetReview(list,before);scroll.addView(list,new ScrollView.LayoutParams(-1,-2));
                AlertDialog review=new AlertDialog.Builder(MainActivity.this,android.R.style.Theme_Material_Dialog_Alert)
                        .setTitle(text(R.string.display_reset_title)).setView(scroll)
                        .setNegativeButton(text(R.string.portable_optics_cancel),(d,w)->closeDisplayResetReview())
                        .setPositiveButton(text(R.string.display_reset_confirm),null).create();
                DisplayResetReview.Ticket ticket=displayReset.open(this,review,scope,before,displayResetBaseAllowed(),SystemClock.elapsedRealtime());
                if(ticket==null){setTextIfChanged(notice,text(R.string.display_reset_stale));return;}
                displayResetDialog=review;displayResetTicket=ticket;displayResetOpened=false;displayResetHadFocus=false;
                // Remote orientation changes may be saved by the Service on a
                // different thread. Revoke even an observed preference ABA.
                displayResetPrefs=getSharedPreferences("vr_settings",MODE_PRIVATE);
                displayResetPrefListener=(prefs,key)->{
                    if(displayResetDialog==review&&displayResetPreference(key))rejectDisplayResetReview();
                };
                displayResetPrefs.registerOnSharedPreferenceChangeListener(displayResetPrefListener);
                review.setOnDismissListener(d->{if(displayResetDialog==review)closeDisplayResetReview();});
                review.show();
                if(displayResetDialog!=review)return;
                Window window=review.getWindow();Button confirm=review.getButton(DialogInterface.BUTTON_POSITIVE);
                Button cancel=review.getButton(DialogInterface.BUTTON_NEGATIVE);
                if(window==null||confirm==null||cancel==null)throw new IllegalStateException("reset review window unavailable");
                confirm.setMinHeight(dp(48));cancel.setMinHeight(dp(48));
                confirm.setOnClickListener(v->confirmDisplayReset(review,ticket));
                View decor=window.getDecorView();displayResetHadFocus=decor.hasWindowFocus();
                displayResetFocus=focused->{
                    if(displayResetDialog!=review)return;
                    if(focused){displayResetHadFocus=true;reconcileDisplayReset();}
                    else if(displayResetHadFocus)closeDisplayResetReview();
                };
                decor.getViewTreeObserver().addOnWindowFocusChangeListener(displayResetFocus);
                displayResetOpened=true;
                displayResetTimeout=()->{if(displayResetDialog==review)rejectDisplayResetReview();};
                if(uiHandler==null||!uiHandler.postDelayed(displayResetTimeout,DisplayResetReview.LIMIT_MS))rejectDisplayResetReview();
                else reconcileDisplayReset();
            }catch(RuntimeException unavailable){rejectDisplayResetReview();}
        }
        private void confirmDisplayReset(AlertDialog review,DisplayResetReview.Ticket ticket){
            if(displayResetDialog!=review||displayResetTicket!=ticket)return;
            if(!displayReset.consume(ticket,this,review,displayResetScope(),displayResetState(),displayResetConfirmAllowed(review),SystemClock.elapsedRealtime())){
                rejectDisplayResetReview();return;
            }
            closeDisplayResetReview();
            resetDisplayDefaults(); // only the exact, consumed, explicit local confirmation
        }
        private void reconcileDisplayReset(){
            AlertDialog review=displayResetDialog;
            if(review==null||!displayResetOpened)return;
            if(!displayReset.current(displayResetTicket,this,review,displayResetScope(),displayResetState(),
                    displayResetBaseAllowed()&&review.isShowing(),SystemClock.elapsedRealtime()))rejectDisplayResetReview();
        }
        private void rejectDisplayResetReview(){
            closeDisplayResetReview();
            if(settingsPanel==this&&settingsDialog==dialog)setTextIfChanged(notice,text(R.string.display_reset_stale));
        }
        void closeDisplayResetReview(){
            AlertDialog review=displayResetDialog;
            displayResetDialog=null;displayResetOpened=false;displayResetHadFocus=false;
            displayReset.close(displayResetTicket);displayResetTicket=null;
            if(uiHandler!=null&&displayResetTimeout!=null)uiHandler.removeCallbacks(displayResetTimeout);
            displayResetTimeout=null;
            if(displayResetPrefs!=null&&displayResetPrefListener!=null)
                displayResetPrefs.unregisterOnSharedPreferenceChangeListener(displayResetPrefListener);
            displayResetPrefs=null;displayResetPrefListener=null;
            if(review!=null){
                Window window=review.getWindow();
                if(window!=null&&displayResetFocus!=null){ViewTreeObserver observer=window.getDecorView().getViewTreeObserver();
                    if(observer.isAlive())observer.removeOnWindowFocusChangeListener(displayResetFocus);}
                review.setOnDismissListener(null);
                if(review.isShowing())try{review.dismiss();}catch(IllegalArgumentException ignored){}
            }
            displayResetFocus=null;
        }

        private boolean powerDecoderAllowed(VideoWorker worker){
            Window window=dialog.getWindow();
            return isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this&&settingsDialog==dialog
                    &&dialog.isShowing()&&window!=null&&window.getDecorView().hasWindowFocus()
                    &&cameraDialog==null&&proximityInteractiveUnlocked()&&VIDEO_REQUESTS.wanted()
                    &&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.STOP
                    &&currentVideo(worker)&&renderSurface!=null&&renderSurface.isValid()
                    &&!VIDEO.isQuarantined()&&!UPDATES.busy();
        }
        private DecoderActivity.LocalObservation beginPowerDecoderObservation(){
            clearPowerDecoderObservation();
            VideoWorker worker=videoWorker;
            if(!powerDecoderAllowed(worker))return null;
            DecoderActivity.LocalObservation captured=worker.captureLocalDecoderObservation(SystemClock.elapsedRealtime());
            if(captured!=null&&powerDecoderAllowed(worker)){
                powerDecoderWorker=worker;powerDecoderScope=captured;
                powerDecoderReport.setText(text(R.string.power_decoder_wait));
                return captured;
            }
            return null;
        }
        void clearPowerDecoderObservation(){
            powerDecoderScope=null;powerDecoderWorker=null;
            if(powerDecoderReport!=null)setTextIfChanged(powerDecoderReport,text(R.string.power_decoder_unknown));
        }
        private void reconcilePowerDecoderObservation(){
            DecoderActivity.LocalObservation scope=powerDecoderScope;
            if(scope==null)return;
            long now=SystemClock.elapsedRealtime();
            if(!powerDecoderAllowed(powerDecoderWorker)||!scope.current(now)){
                clearPowerDecoderObservation();return;
            }
            DecoderActivity.Sample s=scope.observe(now);
            if(s==null){setTextIfChanged(powerDecoderReport,text(R.string.power_decoder_wait));return;}
            String result=text(R.string.power_decoder_observed,s.timeouts,s.tooLarge,s.interval);
            result+="\n"+(s.inputBytes>=0&&s.interval>0?
                    text(R.string.power_decoder_input_payload,s.inputBytes*8.0/(s.interval*1000.0)):
                    text(R.string.power_decoder_input_unknown));
            if(s.timeouts>0||s.tooLarge>0)result+="\n"+text(R.string.power_decoder_fault_advice);
            setTextIfChanged(powerDecoderReport,result);
        }

        private String formatPowerDiagnostics(PowerDiagnostics.Sample s, ThermalAdvisoryWindow.Advice advice) {
            String unknown = text(R.string.power_unknown);
            int plug;
            switch (s.plug) {
                case UNPLUGGED: plug = R.string.power_unplugged; break;
                case AC: plug = R.string.power_ac; break;
                case USB: plug = R.string.power_usb; break;
                case WIRELESS: plug = R.string.power_wireless; break;
                case DOCK: plug = R.string.power_dock; break;
                default: plug = R.string.power_unknown;
            }
            int charge;
            switch (s.charge) {
                case CHARGING: charge = R.string.power_charging; break;
                case DISCHARGING: charge = R.string.power_discharging; break;
                case FULL: charge = R.string.power_full; break;
                case NOT_CHARGING: charge = R.string.power_not_charging; break;
                default: charge = R.string.power_unknown;
            }
            int thermal;
            switch (s.thermal) {
                case NONE: thermal = R.string.power_thermal_none; break;
                case LIGHT: thermal = R.string.power_thermal_light; break;
                case MODERATE: thermal = R.string.power_thermal_moderate; break;
                case SEVERE: thermal = R.string.power_thermal_severe; break;
                case CRITICAL: thermal = R.string.power_thermal_critical; break;
                case EMERGENCY: thermal = R.string.power_thermal_emergency; break;
                case SHUTDOWN: thermal = R.string.power_thermal_shutdown; break;
                default: thermal = R.string.power_unknown;
            }
            String temp = s.temperatureTenthsC == null ? unknown :
                    text(R.string.power_temperature_value, s.temperatureTenthsC / 10.0);
            String voltage = s.voltageMv == null ? unknown :
                    text(R.string.power_voltage_value, s.voltageMv);
            // Report the signed API integer as-is. Android documents nominal
            // microamps; actual device scale has not been independently measured.
            String current = s.currentRaw == null ? unknown :
                    text(R.string.power_current_value, s.currentRaw);
            String headroom = s.headroom == null ? unknown :
                    text(R.string.power_headroom_value, s.headroom);
            int adviceText;
            switch (advice) {
                case WAIT: adviceText = R.string.power_advice_wait; break;
                case PENDING: adviceText = R.string.power_advice_pending; break;
                case NORMAL: adviceText = R.string.power_advice_normal; break;
                case WARM: adviceText = R.string.power_advice_warm; break;
                case HOT: adviceText = R.string.power_advice_hot; break;
                case OS_SEVERE: adviceText = R.string.power_advice_os_severe; break;
                case CRITICAL: adviceText = R.string.power_advice_critical; break;
                case OS_CRITICAL: adviceText = R.string.power_advice_os_critical; break;
                default: adviceText = R.string.power_unknown;
            }
            return text(R.string.power_diagnostics_result, temp, voltage, current,
                    text(plug), text(charge), text(thermal)) + "\n"
                    + text(R.string.power_advice_result, headroom, text(adviceText)) + "\n"
                    + formatLocalEnvironment(s.environment.currentAt(SystemClock.elapsedRealtime()));
        }

        private boolean powerDisplayAllowed(){
            Window window=dialog.getWindow();
            return isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this&&settingsDialog==dialog
                    &&dialog.isShowing()&&window!=null&&window.getDecorView().getWindowVisibility()==View.VISIBLE
                    &&window.getDecorView().hasWindowFocus()&&proximityInteractiveUnlocked()
                    &&cameraDialog==null&&!CODEC_DOCTOR_FLIGHT.busy();
        }
        private Object beginPowerDisplayObservation(){
            clearPowerDisplayObservation();
            if(!powerDisplayAllowed())return null;
            powerDisplayScope=new Object();return powerDisplayScope;
        }
        void clearPowerDisplayObservation(){
            clearPowerExport();
            powerDisplayScope=null;
            if(powerDisplayReport!=null)setTextIfChanged(powerDisplayReport,formatLocalDisplay(DisplayRefreshTelemetry.LocalSample.unknown()));
        }

        private String formatLocalDisplay(DisplayRefreshTelemetry.LocalSample sample){
            String unknown=text(R.string.power_unknown);
            String size=sample.mode==null?unknown:text(R.string.power_display_size,sample.mode.width,sample.mode.height);
            String actual=sample.actualHzText()==null?unknown:text(R.string.power_display_rate,sample.actualHzText());
            String maximum=sample.maximumHzText()==null?unknown:text(R.string.power_display_rate,sample.maximumHzText());
            String saver=sample.powerSave==null?unknown:text(sample.powerSave?R.string.ui_toggle_on:R.string.ui_toggle_off);
            String report=text(R.string.power_display_result,size,actual,maximum,saver);
            return sample.saverAndBelowMax()?report+"\n"+text(R.string.power_display_saver_correlation):report;
        }

        private String formatLocalEnvironment(PowerDiagnostics.LocalEnvironment sample){
            BestEffortWifiLock.Snapshot wifi=VRFusionService.currentLocalWifiLockSnapshot(sample.wifi);
            int lifecycle=R.string.power_unknown;
            if(wifi.service==BestEffortWifiLock.ServicePresence.ABSENT)lifecycle=R.string.power_wifi_no_service;
            else if(wifi.service==BestEffortWifiLock.ServicePresence.CURRENT&&wifi.lifecycle!=null){
                switch(wifi.lifecycle){
                    case IDLE:lifecycle=R.string.power_wifi_idle;break;
                    case HELD:lifecycle=R.string.power_wifi_acquired;break;
                    case UNAVAILABLE:lifecycle=R.string.power_wifi_unavailable;break;
                    case UNCERTAIN:lifecycle=R.string.power_wifi_uncertain;break;
                }
            }
            int framework=R.string.power_unknown;
            switch(wifi.framework){
                case HELD:framework=R.string.power_wifi_held;break;
                case NOT_HELD:framework=R.string.power_wifi_not_held;break;
                default:break;
            }
            int standby=R.string.power_unknown;
            switch(sample.standby){
                case ACTIVE:standby=R.string.power_standby_active;break;
                case WORKING_SET:standby=R.string.power_standby_working;break;
                case FREQUENT:standby=R.string.power_standby_frequent;break;
                case RARE:standby=R.string.power_standby_rare;break;
                case RESTRICTED:standby=R.string.power_standby_restricted;break;
                default:break;
            }
            int exemption=sample.exemption==PowerDiagnostics.BatteryExemption.EXEMPT?R.string.power_exemption_yes:
                    sample.exemption==PowerDiagnostics.BatteryExemption.NOT_EXEMPT?R.string.power_exemption_no:R.string.power_unknown;
            return text(R.string.power_l5_result,text(lifecycle),text(framework),text(standby),text(exemption))
                    + "\n" + text(R.string.power_l5_hint);
        }

        private boolean settingsNavigationAllowed(){
            Window window=dialog.getWindow();
            return isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this&&settingsDialog==dialog
                    &&dialog.isShowing()&&window!=null&&window.getDecorView().getWindowVisibility()==View.VISIBLE
                    &&window.getDecorView().hasWindowFocus()&&proximityInteractiveUnlocked()&&fullAlignmentView==null;
        }
        private void setSectionDirectoryVisible(boolean visible){
            sectionDirectory.setVisibility(visible?View.VISIBLE:View.GONE);
            String title=text(visible?R.string.settings_sections_hide:R.string.settings_sections_show);
            sectionIndex.setText(title);sectionIndex.setContentDescription(title);
        }
        private void focusSectionAnchor(View view,int top){
            view.requestFocus();
            sectionScroll.scrollTo(0,Math.max(0,top));
            android.view.accessibility.AccessibilityManager manager=(android.view.accessibility.AccessibilityManager)
                    getSystemService(Context.ACCESSIBILITY_SERVICE);
            if(manager!=null&&manager.isTouchExplorationEnabled())
                view.performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS,null);
        }
        private void returnToSectionIndex(){
            if(!settingsNavigationAllowed())return;
            setSectionDirectoryVisible(true);
            focusSectionAnchor(sectionIndex,0);
        }
        private void jumpToSettingsSection(LinearLayout heading,TextView section){
            if(!settingsNavigationAllowed()||sectionDirectory.getVisibility()!=View.VISIBLE
                    ||!heading.isAttachedToWindow()||!heading.isShown()||heading.getHeight()<=0)return;
            // A button is bound to the exact heading of its own panel, not a
            // cached offset or another instance of the settings window.
            android.view.ViewParent ancestor=heading.getParent();
            while(ancestor!=null&&ancestor!=sectionScroll)ancestor=ancestor.getParent();
            if(ancestor!=sectionScroll)return;
            android.graphics.Rect target=new android.graphics.Rect();
            heading.getDrawingRect(target);
            sectionScroll.offsetDescendantRectToMyCoords(heading,target);
            // Keep the directory open: collapsing it here would invalidate
            // the measured offset until another layout pass.
            focusSectionAnchor(section,target.top);
        }
        void addSection(LinearLayout parent, int id) {
            LinearLayout heading=row();
            TextView section = label(text(id), 13, 0xff87c7fe, true);
            section.setPadding(dp(3), dp(8), dp(4), dp(2));
            section.setFocusableInTouchMode(true);
            section.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
            if(Build.VERSION.SDK_INT>=28)section.setAccessibilityHeading(true);
            heading.addView(section,new LinearLayout.LayoutParams(0,ViewGroup.LayoutParams.WRAP_CONTENT,1f));
            Button back=createStyledButton(text(R.string.settings_sections_back),UI_CARD);
            back.setMinWidth(dp(48));back.setMaxLines(Integer.MAX_VALUE);
            back.setOnClickListener(v->returnToSectionIndex());
            heading.addView(back,new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT,ViewGroup.LayoutParams.WRAP_CONTENT));
            parent.addView(heading);
            Button jump=createStyledButton(text(id),UI_CARD);
            jump.setMaxLines(Integer.MAX_VALUE);
            jump.setOnClickListener(v->jumpToSettingsSection(heading,section));
            sectionDirectory.addView(jump);
        }
        void addHint(LinearLayout parent, int id) {
            TextView hint = label(text(id), 11, UI_MUTED, false);
            hint.setPadding(dp(4), dp(2), dp(4), dp(4));
            parent.addView(hint);
        }
        ToggleRow addSwitch(LinearLayout parent, int id, boolean initial,
                            java.util.function.Consumer<Boolean> setter) {
            ToggleRow toggle = new ToggleRow(id, initial);
            toggle.setOnClickListener(v -> {
                if (!refreshing) {
                    toggle.toggle();
                    setter.accept(toggle.isChecked());
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.topMargin = dp(3);
            lp.bottomMargin = dp(3);
            parent.addView(toggle, lp);
            return toggle;
        }
        void addAdjustment(LinearLayout parent, int id, int min, int max, int step,
                           IntSupplier get, IntConsumer set, String unit, boolean signed) {
            AdjustmentRow adjustment = new AdjustmentRow(id, min, max, step, get, set, unit, signed);
            adjustments.add(adjustment);
            parent.addView(adjustment.layout, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT));
        }
        private boolean codecDoctorVisibleIdle() {
            Window window=dialog.getWindow();
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    &&isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this
                    &&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().getWindowVisibility()==View.VISIBLE
                    &&window.getDecorView().hasWindowFocus()&&codecDoctorRead.isShown()
                    &&codecDoctorRead.getGlobalVisibleRect(new android.graphics.Rect())
                    &&proximityInteractiveUnlocked()&&cameraDialog==null
                    &&!VRFusionService.trackingBusy()&&!VIDEO_REQUESTS.wanted()
                    &&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START
                    &&videoWorker==null&&!UPDATES.busy()&&!CODEC_ADVERTISEMENT_FLIGHT.busy()
                    &&!POWER_DIAGNOSTICS_ACTIVE.get()&&!gyroRestCollecting&&!magneticRunning()
                    &&(gyroRestProbe==null||!gyroRestProbe.running())
                    &&(localProximityProbe==null||!localProximityProbe.running());
        }

        private boolean codecDoctorCanBegin() {
            return codecDoctorVisibleIdle()&&VIDEO_REQUESTS.localStopReceipt()!=null
                    &&!CODEC_DOCTOR_FLIGHT.busy()&&VIDEO.diagnosticAvailable();
        }

        private final class CodecDoctorScope {
            final VideoSession.Requests.LocalStopReceipt receipt=VIDEO_REQUESTS.localStopReceipt();
            final SurfaceHolder holder=videoHolder;
            final Surface surface=renderSurface;
            final CodecDoctorAvcReadback worker=new CodecDoctorAvcReadback();
            CodecDoctorDiagnosticFlight.Ticket ticket;
            CodecDoctorDiagnosticFlight.Completion completion;
            CodecDoctorAvcReadback.Result completed;
            boolean current() {
                return codecDoctorScope==this&&codecDoctorVisibleIdle()&&receipt!=null
                        &&receipt==VIDEO_REQUESTS.localStopReceipt()
                        &&holder==videoHolder&&surface==renderSurface;
            }
        }

        private void beginCodecDoctorReadback() {
            if(!codecDoctorCanBegin())return;
            clearPowerDisplayObservation();
            clearCodecDoctorView();
            CodecDoctorScope scope=new CodecDoctorScope();
            codecDoctorScope=scope;
            if(!scope.current()){clearCodecDoctorView();return;}
            // Sole native entry: explicit readback button, never service or playback callbacks.
            scope.ticket=CODEC_DOCTOR_FLIGHT.begin(VIDEO_REQUESTS,scope.receipt,scope.worker);
            if(scope.ticket==null){clearCodecDoctorView();
                codecDoctorReport.setText(text(R.string.codec_doctor_readback_unknown));return;}
            codecDoctorReport.setText(text(R.string.codec_doctor_readback_running));
            reconcileCodecDoctor();
        }

        void clearCodecDoctorView() {
            CodecDoctorScope scope=codecDoctorScope;
            codecDoctorScope=null;
            if(scope!=null){
                CODEC_DOCTOR_FLIGHT.cancel(scope.ticket);
                scope.completion=null;scope.completed=null;
                codecDoctorReport.setText(text(R.string.codec_doctor_readback_idle));
            }
            codecDoctorCancel.setEnabled(false);
        }

        void reconcileCodecDoctor() {
            CodecDoctorScope scope=codecDoctorScope;
            long now=SystemClock.elapsedRealtime();
            if(scope!=null){
                CodecDoctorDiagnosticFlight.Ticket ticket=scope.ticket;
                if(!scope.current()||ticket==null||ticket.cancelled()||!ticket.fresh(now)){
                    clearCodecDoctorView();
                } else if(ticket.release()!=null){
                    // Publish once from the exact retired worker, then retain only
                    // this local dialog/Stop/Surface scope's immutable snapshot.
                    if(scope.completion==null){
                        scope.completion=ticket.takeCompletion(now);
                        scope.completed=scope.worker.resultFor(scope.completion,now);
                    }
                    CodecDoctorAvcReadback.Result result=scope.completed;
                    if(!scope.current()){clearCodecDoctorView();}
                    else if(scope.completion==null||!scope.completion.current(ticket,now)
                            ||result==null||result.startedAt<ticket.startedAt||result.finishedAt<result.startedAt
                            ||result.finishedAt>now||!CodecDoctorAvcFixture.SHA256.equals(result.fixtureSha256)){
                        clearCodecDoctorView();codecDoctorReport.setText(text(R.string.codec_doctor_readback_unknown));
                    } else {
                        int status=R.string.codec_doctor_readback_unknown;
                        switch(result.status){
                            case PASS:
                                if(result.codecName!=null&&!result.codecName.isEmpty()
                                        &&result.matchedFrames==CodecDoctorAvcFixture.FRAME_COUNT)
                                    status=R.string.codec_doctor_readback_pass;
                                break;
                            case MISMATCH_OR_ERROR:status=R.string.codec_doctor_readback_mismatch;break;
                            case TIMED_OUT:status=R.string.codec_doctor_readback_timeout;break;
                            default:break;
                        }
                        setTextIfChanged(codecDoctorReport,text(status,result.matchedFrames));
                    }
                }
            }
            codecDoctorRead.setEnabled(codecDoctorCanBegin());
            codecDoctorCancel.setEnabled(codecDoctorScope!=null);
        }

        private boolean codecAdvertisementAllowed() {
            Window window=dialog.getWindow();
            VideoWorker worker=videoWorker;
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    &&isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this
                    &&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().hasWindowFocus()&&cameraDialog==null&&codecRead.isShown()
                    &&!VRFusionService.trackingBusy()&&!VIDEO_REQUESTS.wanted()
                    &&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START
                    &&(worker==null||(currentVideo(worker)&&worker.connectedPeer==0))
                    &&!VIDEO.isQuarantined()&&!UPDATES.busy()&&!CODEC_DOCTOR_FLIGHT.busy();
        }

        private final class CodecAdvertisementScope {
            final Object owner=new Object();
            final VideoWorker worker=videoWorker;
            final SurfaceHolder holder=videoHolder;
            final Surface surface=renderSurface;
            boolean current() {
                return codecScope==this&&codecAdvertisementAllowed()&&worker==videoWorker
                        &&holder==videoHolder&&surface==renderSurface;
            }
        }

        private void beginCodecAdvertisement() {
            if(!codecAdvertisementAllowed()||CODEC_ADVERTISEMENT_FLIGHT.busy())return;
            clearCodecDoctorView();
            clearCodecAdvertisementView();
            CodecAdvertisementScope scope=new CodecAdvertisementScope();
            codecScope=scope;
            long now=SystemClock.elapsedRealtime();
            LocalCodecAdvertisement.Flight.Ticket ticket=CODEC_ADVERTISEMENT_FLIGHT.begin(scope.owner,now);
            if(ticket==null){clearCodecAdvertisementView();return;}
            CodecAdvertisementTask task=null;
            try {
                task=new CodecAdvertisementTask(getApplicationContext(),scope.owner,ticket,now);
                codecTask=task;
                activeCodecAdvertisementTask=task;
                codecCollecting=true;
                codecReport.setText(text(R.string.codec_advertisement_reading));
                // No vendor query until the exact visible gesture and scope pass.
                if(!scope.current())throw new IllegalStateException();
                task.worker.start();
            } catch (RuntimeException | OutOfMemoryError unavailable) {
                CODEC_ADVERTISEMENT_FLIGHT.cancel(ticket);
                if(task==null||!task.worker.isAlive()){
                    long ended=SystemClock.elapsedRealtime();
                    CODEC_ADVERTISEMENT_FLIGHT.complete(ticket,scope.owner,ended,ended,false,null);
                    if(activeCodecAdvertisementTask==task)activeCodecAdvertisementTask=null;
                }
                clearCodecAdvertisementView();
                codecReport.setText(text(R.string.codec_advertisement_unavailable));
            }
            reconcileCodecAdvertisement();
        }

        boolean ownsCodecAdvertisement(CodecAdvertisementTask task) {
            return codecCollecting&&codecTask==task&&codecScope!=null&&codecScope.owner==task.owner
                    &&codecScope.current();
        }

        void clearCodecAdvertisementView() {
            CodecAdvertisementTask task=codecTask;
            if(task!=null)CODEC_ADVERTISEMENT_FLIGHT.cancel(task.ticket);
            boolean hadScope=codecScope!=null;
            codecTask=null;codecScope=null;codecCollecting=false;
            if(hadScope)codecReport.setText(text(R.string.codec_advertisement_idle));
            codecCancel.setEnabled(false);
        }

        void reconcileCodecAdvertisement() {
            if(codecScope!=null){
                if(!codecScope.current()){
                    clearCodecAdvertisementView();
                } else if(codecCollecting&&!CODEC_ADVERTISEMENT_FLIGHT.current(codecTask.ticket,
                        codecScope.owner,SystemClock.elapsedRealtime(),true)){
                    clearCodecAdvertisementView();
                    codecReport.setText(text(R.string.codec_advertisement_unavailable));
                }
            }
            codecRead.setEnabled(codecAdvertisementAllowed()&&!CODEC_ADVERTISEMENT_FLIGHT.busy());
            codecCancel.setEnabled(codecScope!=null);
        }

        void finishCodecAdvertisement(CodecAdvertisementTask task, LocalCodecAdvertisement.Report report, long handoffAt) {
            if(!ownsCodecAdvertisement(task))return;
            if(report==null){
                clearCodecAdvertisementView();
                codecReport.setText(text(R.string.codec_advertisement_unavailable));
                return;
            }
            String formatted=formatCodecAdvertisement(report);
            long now=SystemClock.elapsedRealtime();
            if(!ownsCodecAdvertisement(task)||now<handoffAt||now<task.startedAt
                    ||now-task.startedAt>LocalCodecAdvertisement.MAX_AGE_MS){
                clearCodecAdvertisementView();
                return;
            }
            codecCollecting=false;
            codecTask=null; // completed snapshot stays only in this exact valid dialog
            codecReport.setText(formatted);
        }

        private String codecAdvertisementSupport(LocalCodecAdvertisement.Support support) {
            return text(support==LocalCodecAdvertisement.Support.YES?R.string.codec_advertisement_yes:
                    support==LocalCodecAdvertisement.Support.NO?R.string.codec_advertisement_no:
                            R.string.codec_advertisement_unknown);
        }

        private String codecAdvertisementRate(LocalCodecAdvertisement.Rate rate) {
            String support=codecAdvertisementSupport(rate.support);
            return rate.maximumFps==null?support:text(R.string.codec_advertisement_rate,support,rate.maximumFps);
        }

        private void codecAdvertisementRow(StringBuilder out, int label, String status) {
            out.append('\n').append(text(R.string.codec_advertisement_row,text(label),status));
        }

        private String formatCodecAdvertisement(LocalCodecAdvertisement.Report report) {
            StringBuilder out=new StringBuilder(text(R.string.codec_advertisement_snapshot));
            codecAdvertisementRow(out,R.string.codec_advertisement_h264_stream,codecAdvertisementRate(report.h264Stream));
            codecAdvertisementRow(out,R.string.codec_advertisement_h264_preview,codecAdvertisementRate(report.h264Preview));
            codecAdvertisementRow(out,R.string.codec_advertisement_h264_uhd,codecAdvertisementRate(report.h264Uhd));
            codecAdvertisementRow(out,R.string.codec_advertisement_hevc_stream,codecAdvertisementRate(report.hevcStream));
            codecAdvertisementRow(out,R.string.codec_advertisement_hevc_preview,codecAdvertisementRate(report.hevcPreview));
            codecAdvertisementRow(out,R.string.codec_advertisement_hevc_uhd,codecAdvertisementRate(report.hevcUhd));
            codecAdvertisementRow(out,R.string.codec_advertisement_main10,codecAdvertisementSupport(report.main10));
            codecAdvertisementRow(out,R.string.codec_advertisement_hdr10plus,codecAdvertisementSupport(report.hdr10Plus));
            codecAdvertisementRow(out,R.string.codec_advertisement_p81,codecAdvertisementRate(report.p81));
            out.append('\n').append(text(R.string.codec_advertisement_display));
            codecAdvertisementRow(out,R.string.codec_advertisement_display_dv,codecAdvertisementSupport(report.display.dolbyVision));
            codecAdvertisementRow(out,R.string.codec_advertisement_display_hdr10,codecAdvertisementSupport(report.display.hdr10));
            codecAdvertisementRow(out,R.string.codec_advertisement_display_hlg,codecAdvertisementSupport(report.display.hlg));
            codecAdvertisementRow(out,R.string.codec_advertisement_display_hdr10plus,codecAdvertisementSupport(report.display.hdr10Plus));
            codecAdvertisementRow(out,R.string.codec_advertisement_display_other,codecAdvertisementSupport(report.display.other));
            return out.toString();
        }

        // This is an observed local eligibility check, not an exclusive
        // physical sensor/peer lock. Brief unobserved external transitions
        // cannot be established from the existing Activity status alone.
        private boolean gyroRestAllowed() {
            Window window = dialog.getWindow();
            VideoWorker worker = videoWorker;
            return isAlive(MainActivity.this) && videoResumed && settingsPanel == this
                    && settingsDialog == dialog && dialog.isShowing() && window != null
                    && window.getDecorView().hasWindowFocus() && gyroRestButton.isShown()
                    && !VRFusionService.trackingBusy()
                    && VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive) == ButtonAction.START
                    && (worker == null || worker.connectedPeer == 0)
                    && !VIDEO.isQuarantined() && !UPDATES.busy() && !CODEC_DOCTOR_FLIGHT.busy();
        }

        private final class GyroRestScope implements AndroidGyroRestProbe.Scope {
            final VideoWorker worker = videoWorker;
            final SurfaceHolder holder = videoHolder;
            final Surface surface = renderSurface;

            @Override public boolean current() {
                return gyroRestScope == this && gyroRestAllowed() && worker == videoWorker
                        && holder == videoHolder && surface == renderSurface;
            }
        }

        private void beginGyroRest() {
            if (!gyroRestAllowed() || gyroRestCollecting || magneticRunning()
                    || (gyroRestProbe != null && gyroRestProbe.running())) return;
            clearCodecDoctorView();
            cancelGyroRestDiagnostic();
            cancelLocalProximityDiagnostic();
            GyroRestScope scope = new GyroRestScope();
            gyroRestScope = scope;
            gyroRestCollecting = true;
            gyroRestReport.setText(text(R.string.gyro_rest_reading));
            AndroidGyroRestProbe.Start started;
            try {
                if (gyroRestProbe == null) {
                    SensorManager manager = (SensorManager) getSystemService(SENSOR_SERVICE);
                    gyroRestProbe = AndroidGyroRestSensors.create(manager);
                }
                // Sole start call: explicit visible local button. No service,
                // pose, recenter, permission, config or network interaction.
                started = gyroRestProbe.start(scope, completion -> {
                    if (!scope.current()) return;
                    gyroRestCollecting = false;
                    gyroRestReport.setText(formatGyroRest(completion));
                    if(completion.end==AndroidGyroRestProbe.End.MEASURED&&completion.result!=null&&gyroRestExportAllowed()){
                        LocalDiagnosticExport.TimedReceipt candidate=LocalDiagnosticExport.gyroRestReceipt(completion.result,SystemClock.elapsedRealtimeNanos());
                        gyroRestExport=candidate;
                        gyroRestCopy.postDelayed(() -> {if(gyroRestExport==candidate&&candidate.current(SystemClock.elapsedRealtimeNanos(),gyroRestExportAllowed())==null)clearGyroRestExport();},FrameTimelineSample.RESULT_TTL_NS/1_000_000L);
                    }
                    reconcileGyroRest();
                });
            } catch (RuntimeException unavailable) {
                if (gyroRestProbe != null) gyroRestProbe.cancel();
                started = AndroidGyroRestProbe.Start.UNAVAILABLE;
            }
            if (gyroRestScope != scope) return;
            if (!scope.current()) {
                cancelGyroRestDiagnostic();
                return;
            }
            if (started != AndroidGyroRestProbe.Start.STARTED) {
                gyroRestCollecting = false;
                gyroRestReport.setText(text(started == AndroidGyroRestProbe.Start.INELIGIBLE
                        ? R.string.gyro_rest_requires_idle : R.string.gyro_rest_unavailable));
            }
            reconcileGyroRest();
        }

        private String formatGyroRest(AndroidGyroRestProbe.Completion completion) {
            switch (completion.end) {
                case MEASURED:
                    GyroRestDiagnostic.Result result = completion.result;
                    if (result == null) return text(R.string.gyro_rest_unknown);
                    return text(R.string.gyro_rest_result, result.meanX, result.meanY, result.meanZ,
                            result.gyroMeanNorm, result.gyroRms, result.accelRms,
                            result.elapsedNs / 1_000_000_000.0, result.pairCount);
                case MOTION: return text(R.string.gyro_rest_motion);
                case UNAVAILABLE: return text(R.string.gyro_rest_unavailable);
                default: return text(R.string.gyro_rest_unknown);
            }
        }

        private boolean gyroRestExportAllowed(){
            return gyroRestScope!=null&&gyroRestScope.current()&&!gyroRestCollecting&&!magneticRunning()&&
                    (gyroRestProbe==null||!gyroRestProbe.running())&&proximityInteractiveUnlocked()&&cameraDialog==null;
        }
        private void clearGyroRestExport(){
            if(gyroRestExport!=null)gyroRestExport.clear();gyroRestExport=null;
            if(gyroRestCopy!=null){gyroRestCopy.setEnabled(false);gyroRestCopy.setText(text(R.string.local_diag_copy));}
        }
        private void copyGyroRest(){
            LocalDiagnosticExport.TimedReceipt receipt=gyroRestExport;
            if(receipt==null)return;
            String value=receipt.current(SystemClock.elapsedRealtimeNanos(),gyroRestExportAllowed()&&diagnosticCopyVisible(gyroRestCopy));
            String checked=receipt.current(SystemClock.elapsedRealtimeNanos(),gyroRestExport==receipt&&gyroRestExportAllowed()&&diagnosticCopyVisible(gyroRestCopy));
            boolean copied=value!=null&&value.equals(checked)&&copyLocalDiagnostic(checked);
            clearGyroRestExport();if(copied)gyroRestCopy.setText(text(R.string.local_diag_copied));
        }
        void clearGyroRestView() {
            clearGyroRestExport();
            gyroRestScope = null;
            gyroRestCollecting = false;
            gyroRestReport.setText(text(R.string.gyro_rest_idle));
            gyroRestButton.setEnabled(false);
            gyroRestCancel.setEnabled(false);
        }

        void reconcileGyroRest() {
            if (gyroRestScope != null && (!gyroRestScope.current()
                    || (gyroRestCollecting && (gyroRestProbe == null || !gyroRestProbe.running())))) {
                if (settingsPanel == this && settingsDialog == dialog) cancelGyroRestDiagnostic();
                else clearGyroRestView();
            }
            boolean allowed = gyroRestAllowed();
            gyroRestButton.setEnabled(allowed && !gyroRestCollecting && !magneticRunning()
                    && (gyroRestProbe == null || !gyroRestProbe.running()));
            gyroRestCancel.setEnabled(gyroRestScope != null);
            boolean copyReady=gyroRestExport!=null&&gyroRestExport.current(SystemClock.elapsedRealtimeNanos(),gyroRestExportAllowed())!=null;
            if(gyroRestExport!=null&&!copyReady)clearGyroRestExport();
            gyroRestCopy.setEnabled(copyReady);
            reconcileMagnetic();
        }

        private boolean magneticRunning(){return magneticProbe!=null&&magneticProbe.running();}

        private boolean magneticAllowed(){
            Window window=dialog.getWindow();VideoWorker worker=videoWorker;
            return isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this&&settingsDialog==dialog
                    &&dialog.isShowing()&&window!=null&&window.getDecorView().getWindowVisibility()==View.VISIBLE
                    &&window.getDecorView().hasWindowFocus()&&magneticRead.isShown()
                    &&magneticRead.getGlobalVisibleRect(new android.graphics.Rect())&&proximityInteractiveUnlocked()
                    &&cameraDialog==null&&!VRFusionService.trackingBusy()
                    &&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START
                    &&(worker==null||worker.connectedPeer==0)&&!VIDEO.isQuarantined()&&!UPDATES.busy()
                    &&!CODEC_DOCTOR_FLIGHT.busy()&&!CODEC_ADVERTISEMENT_FLIGHT.busy()&&!POWER_DIAGNOSTICS_ACTIVE.get()
                    &&!gyroRestCollecting&&(gyroRestProbe==null||!gyroRestProbe.running())
                    &&(localProximityProbe==null||!localProximityProbe.running());
        }
        private final class MagneticScope implements MagneticFieldProbe.Scope {
            final VideoWorker worker=videoWorker;final SurfaceHolder holder=videoHolder;final Surface surface=renderSurface;
            public boolean current(){return magneticScope==this&&magneticAllowed()&&worker==videoWorker&&holder==videoHolder&&surface==renderSurface;}
        }
        private void beginMagnetic(){
            if(!magneticAllowed()||magneticRunning())return;
            clearCodecDoctorView();clearCalibrationPreviews();cancelGyroRestDiagnostic();cancelLocalProximityDiagnostic();
            MagneticScope scope=new MagneticScope();magneticScope=scope;
            MagneticFieldProbe.Start started;
            try{
                if(magneticProbe==null)magneticProbe=AndroidMagneticFieldSensors.create((SensorManager)getSystemService(SENSOR_SERVICE));
                started=magneticProbe.start(scope);
            }catch(RuntimeException unavailable){if(magneticProbe!=null)magneticProbe.cancel();started=MagneticFieldProbe.Start.UNAVAILABLE;}
            if(magneticScope!=scope)return;
            if(!scope.current()){cancelGyroRestDiagnostic();return;}
            if(started!=MagneticFieldProbe.Start.STARTED){magneticScope=null;setTextIfChanged(magneticReport,text(R.string.magnetic_unknown));}
            reconcileMagnetic();
        }
        private void copyMagnetic(){
            MagneticScope scope=magneticScope;MagneticFieldProbe owner=magneticProbe;
            if(scope==null||owner==null||!scope.current()||!diagnosticCopyVisible(magneticCopy))return;
            String value=LocalDiagnosticExport.magnetic(owner.takeExportReading());
            boolean copied=value!=null&&magneticScope==scope&&magneticProbe==owner&&scope.current()&&
                    diagnosticCopyVisible(magneticCopy)&&copyLocalDiagnostic(value);
            magneticCopy.setEnabled(false);if(copied)magneticCopy.setText(text(R.string.local_diag_copied));
        }
        void clearMagneticView(){
            magneticScope=null;setTextIfChanged(magneticReport,text(R.string.magnetic_idle));
            magneticRead.setEnabled(false);magneticCancel.setEnabled(false);magneticCopy.setEnabled(false);
            magneticCopy.setText(text(R.string.local_diag_copy));
        }
        private void reconcileMagnetic(){
            MagneticScope scope=magneticScope;
            if(scope!=null&&!scope.current()){
                if(settingsPanel==this&&settingsDialog==dialog)cancelGyroRestDiagnostic();else clearMagneticView();
            }else if(scope!=null&&magneticProbe!=null){
                MagneticFieldProbe.Reading value=magneticProbe.reading();
                if(magneticScope==scope&&scope.current()){
                    String report;
                    if(value.state==MagneticFieldProbe.State.MEASURED){
                        int quality=value.lowestAccuracy==3?R.string.magnetic_high:value.lowestAccuracy==2?R.string.magnetic_medium:R.string.magnetic_low;
                        report=text(R.string.magnetic_result,value.mean,value.spread,value.samples,text(quality));
                    }else report=text(value.state==MagneticFieldProbe.State.COLLECTING?R.string.magnetic_reading:R.string.magnetic_unknown);
                    setTextIfChanged(magneticReport,report);
                }
            }
            magneticRead.setEnabled(magneticAllowed()&&!magneticRunning());
            magneticCancel.setEnabled(magneticScope!=null);
            magneticCopy.setEnabled(magneticScope!=null&&magneticProbe!=null&&magneticProbe.exportReady());
        }

        private boolean proximityAllowed() {
            Window window=dialog.getWindow();
            VideoWorker worker=videoWorker;
            return isAlive(MainActivity.this) && videoResumed && settingsPanel==this
                    && settingsDialog==dialog && dialog.isShowing() && window!=null
                    && window.getDecorView().getWindowVisibility()==View.VISIBLE
                    && window.getDecorView().hasWindowFocus() && proximityRead.isShown()
                    && proximityInteractiveUnlocked()
                    && !VRFusionService.trackingBusy()
                    && VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START
                    && (worker==null || worker.connectedPeer==0)
                    && !VIDEO.isQuarantined() && !UPDATES.busy() && !CODEC_DOCTOR_FLIGHT.busy()
                    && !gyroRestCollecting && !magneticRunning() && (gyroRestProbe==null || !gyroRestProbe.running());
        }

        private final class ProximityScope implements LocalProximityProbe.Scope {
            final VideoWorker worker=videoWorker;
            final SurfaceHolder holder=videoHolder;
            final Surface surface=renderSurface;

            @Override public boolean current() {
                return proximityScope==this && proximityAllowed() && worker==videoWorker
                        && holder==videoHolder && surface==renderSurface;
            }
        }

        private void beginProximity() {
            if (!proximityAllowed() || (localProximityProbe!=null && localProximityProbe.running())) return;
            clearCodecDoctorView();
            cancelGyroRestDiagnostic();
            cancelLocalProximityDiagnostic();
            ProximityScope scope=new ProximityScope();
            proximityScope=scope;
            LocalProximityProbe.Start started;
            try {
                if (localProximityProbe==null) {
                    SensorManager manager=(SensorManager)getSystemService(SENSOR_SERVICE);
                    localProximityProbe=AndroidProximitySensors.create(manager);
                }
                // Sole start call: explicit visible settings observation.
                started=localProximityProbe.start(scope);
            } catch (RuntimeException unavailable) {
                if (localProximityProbe!=null) localProximityProbe.cancel();
                started=LocalProximityProbe.Start.UNAVAILABLE;
            }
            if (proximityScope!=scope) return;
            if (!scope.current()) { cancelLocalProximityDiagnostic(); return; }
            if (started!=LocalProximityProbe.Start.STARTED) {
                proximityScope=null;
                setTextIfChanged(proximityReport,text(R.string.proximity_unknown));
            }
            reconcileProximity();
        }

        void clearProximityView() {
            proximityScope=null;
            setTextIfChanged(proximityReport,text(R.string.proximity_idle));
            proximityRead.setEnabled(false);
            proximityCancel.setEnabled(false);
        }

        void reconcileProximity() {
            ProximityScope scope=proximityScope;
            if (scope!=null) {
                if (!scope.current()) {
                    if (settingsPanel==this && settingsDialog==dialog) cancelLocalProximityDiagnostic();
                    else clearProximityView();
                } else {
                    LocalProximityProbe.Reading reading=localProximityProbe==null?null:localProximityProbe.reading();
                    if (!scope.current()) {
                        if (settingsPanel==this && settingsDialog==dialog) cancelLocalProximityDiagnostic();
                        else clearProximityView();
                        return;
                    }
                    if (reading==null || reading.state==LocalProximityProbe.State.UNKNOWN)
                        setTextIfChanged(proximityReport,text(R.string.proximity_unknown));
                    else setTextIfChanged(proximityReport,text(reading.state==LocalProximityProbe.State.NEAR
                            ? R.string.proximity_near:R.string.proximity_far,reading.ageNs/1_000_000L));
                    if (localProximityProbe==null || !localProximityProbe.running()) proximityScope=null;
                }
            }
            proximityRead.setEnabled(proximityAllowed() && proximityScope==null
                    && (localProximityProbe==null || !localProximityProbe.running()));
            proximityCancel.setEnabled(proximityScope!=null);
        }

        // A visible, explicitly requested software callback sample only. No
        // physical scanout, display-mode changes, driver messages or persistence.
        private boolean vsyncAllowed() {return timingAllowed(vsyncRead);}
        private boolean timelineAllowed() {return Build.VERSION.SDK_INT>=33&&timingAllowed(timelineRead);}
        private boolean timingAllowed(View button) {
            Window window=dialog.getWindow();
            VideoWorker worker=videoWorker;
            return activeMainActivity==MainActivity.this && isAlive(MainActivity.this)
                    &&videoResumed&&settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()
                    &&window!=null&&window.getDecorView().getWindowVisibility()==View.VISIBLE
                    &&window.getDecorView().hasWindowFocus()&&button.isShown()
                    &&button.getGlobalVisibleRect(new android.graphics.Rect())
                    &&proximityInteractiveUnlocked()&&cameraDialog==null&&uiHandler!=null
                    &&!VRFusionService.trackingBusy()&&!VIDEO_REQUESTS.wanted()
                    &&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START
                    &&(worker==null||worker.connectedPeer==0)&&!VIDEO.isQuarantined()
                    &&!UPDATES.busy()&&!CODEC_DOCTOR_FLIGHT.busy()&&!CODEC_ADVERTISEMENT_FLIGHT.busy()
                    &&!POWER_DIAGNOSTICS_ACTIVE.get()&&!gyroRestCollecting&&!magneticRunning()
                    &&(gyroRestProbe==null||!gyroRestProbe.running())
                    &&(localProximityProbe==null||!localProximityProbe.running());
        }

        private final class VsyncScope implements Choreographer.FrameCallback {
            final Choreographer clock=Choreographer.getInstance();
            final Handler handler=uiHandler;
            final VsyncCallbackSample sample=new VsyncCallbackSample(SystemClock.elapsedRealtimeNanos());
            final Runnable timeout=this::onTimeout;
            private void onTimeout() {
                if (vsyncScope!=this) return;
                if (!vsyncAllowed()) { clearVsyncView(); return; }
                long now=SystemClock.elapsedRealtimeNanos();
                if (sample.expire(now)==VsyncCallbackSample.State.COLLECTING) {
                    // Handler uses uptime, not elapsedRealtime. Repost if early.
                    handler.postDelayed(this.timeout,50);
                } else finishVsync(this);
            }
            @Override public void doFrame(long frameTimeNanos) {
                if (vsyncScope!=this) return;
                if (!vsyncAllowed()) { clearVsyncView(); return; }
                VsyncCallbackSample.State state=sample.observe(frameTimeNanos,SystemClock.elapsedRealtimeNanos());
                if (state==VsyncCallbackSample.State.COLLECTING) clock.postFrameCallback(this);
                else finishVsync(this);
            }
            void retire() {
                clock.removeFrameCallback(this);
                handler.removeCallbacks(timeout);
            }
        }

        private void beginVsync() {
            if (vsyncScope!=null||timelineScope!=null||!vsyncAllowed()) return;
            clearTimelineView();vsyncExport=null;vsyncCopy.setEnabled(false);setTextIfChanged(vsyncCopy,text(R.string.local_diag_copy));
            VsyncScope scope=new VsyncScope();
            vsyncScope=scope;
            vsyncReport.setText(text(R.string.vsync_callback_running));
            scope.handler.postDelayed(scope.timeout,VsyncCallbackSample.TIMEOUT_NS/1_000_000L);
            scope.clock.postFrameCallback(scope);
            reconcileVsync();
        }

        private void finishVsync(VsyncScope scope) {
            if (vsyncScope!=scope) return;
            if (!vsyncAllowed()) { clearVsyncView(); return; }
            vsyncScope=null;
            scope.retire();
            VsyncCallbackSample.Result result=scope.sample.result();
            vsyncExport=result==null?null:LocalDiagnosticExport.vsyncReceipt(result,SystemClock.elapsedRealtimeNanos());
            vsyncReport.setText(result==null?text(R.string.vsync_callback_unknown):
                    text(R.string.vsync_callback_result,result.callbackHz,result.medianMs,result.jitterP95Ms));
            reconcileVsync();
        }

        private final class TimelineScope {
            final Handler handler=uiHandler;
            final FrameTimelineSample sample=new FrameTimelineSample(SystemClock.elapsedRealtimeNanos());
            AndroidFrameTimeline.Handle handle;
            final Runnable timeout=this::onTimeout;
            private void onTimeout(){
                if(timelineScope!=this)return;
                if(!timelineAllowed()){clearTimelineView();return;}
                long now=SystemClock.elapsedRealtimeNanos();
                if(sample.expire(now)==FrameTimelineSample.State.COLLECTING){if(!handler.postDelayed(timeout,50))clearTimelineView();}
                else finishTimeline(this,now);
            }
            boolean onSample(long id,long deadline,long expected,long mono,long receipt){
                if(timelineScope!=this)return false;
                if(!timelineAllowed()){clearTimelineView();return false;}
                if(sample.observe(id,deadline,expected,mono,receipt)==FrameTimelineSample.State.COLLECTING)return true;
                finishTimeline(this,receipt);return false;
            }
            void retire(){if(handle!=null)handle.cancel();handler.removeCallbacks(timeout);}
        }
        private void beginTimeline(){
            if(timelineScope!=null||vsyncScope!=null||!timelineAllowed())return;
            clearVsyncOnly();
            TimelineScope s=new TimelineScope();timelineScope=s;timelineFinishedAt=-1;timelineExport=null;
            timelineCopy.setEnabled(false);setTextIfChanged(timelineCopy,text(R.string.local_diag_copy));
            timelineReport.setText(text(R.string.frame_timeline_running));
            try{
                s.handle=AndroidFrameTimeline.create(s::onSample);
                if(s.handle==null||!s.handler.postDelayed(s.timeout,FrameTimelineSample.TIMEOUT_NS/1_000_000L))throw new IllegalStateException("timeline unavailable");
                s.handle.start();
            }catch(RuntimeException unavailable){finishTimeline(s,SystemClock.elapsedRealtimeNanos());}
            reconcileVsync();
        }
        private void finishTimeline(TimelineScope s,long receipt){
            if(timelineScope!=s)return;
            if(!timelineAllowed()){clearTimelineView();return;}
            timelineScope=null;s.retire();timelineFinishedAt=receipt;
            FrameTimelineSample.Result r=s.sample.result();
            timelineExport=r==null?null:LocalDiagnosticExport.timelineReceipt(r,receipt);
            setTextIfChanged(timelineReport,r==null?text(R.string.frame_timeline_unknown):text(R.string.frame_timeline_result,r.minSlackMs,r.medianSlackMs,r.deadlineReached,FrameTimelineSample.COUNT,r.medianExpectedGapMs));
            reconcileVsync();
        }
        private void clearTimelineView(){
            TimelineScope s=timelineScope;timelineScope=null;timelineFinishedAt=-1;timelineExport=null;
            if(s!=null)s.retire();
            setTextIfChanged(timelineReport,text(Build.VERSION.SDK_INT>=33?R.string.frame_timeline_idle:R.string.frame_timeline_unsupported));
            timelineRead.setEnabled(false);timelineCancel.setEnabled(false);
            timelineCopy.setEnabled(false);setTextIfChanged(timelineCopy,text(R.string.local_diag_copy));
        }
        void clearVsyncView() {clearVsyncOnly();clearTimelineView();}
        private void clearVsyncOnly() {
            VsyncScope scope=vsyncScope;
            vsyncScope=null;vsyncExport=null;
            if (scope!=null) scope.retire();
            setTextIfChanged(vsyncReport,text(R.string.vsync_callback_idle));
            vsyncRead.setEnabled(false);
            vsyncCancel.setEnabled(false);vsyncCopy.setEnabled(false);setTextIfChanged(vsyncCopy,text(R.string.local_diag_copy));
        }

        void reconcileVsync() {
            boolean allowed=vsyncAllowed(),timeline=timelineAllowed();
            long now=SystemClock.elapsedRealtimeNanos();
            if(!allowed||(vsyncExport!=null&&vsyncExport.current(now,vsyncScope==null&&timelineScope==null)==null))clearVsyncOnly();
            else {vsyncRead.setEnabled(vsyncScope==null&&timelineScope==null);vsyncCancel.setEnabled(vsyncScope!=null);}
            vsyncCopy.setEnabled(vsyncExport!=null&&vsyncExport.current(now,allowed&&vsyncScope==null&&timelineScope==null)!=null);
            if(!timeline||(timelineFinishedAt>=0&&(now<timelineFinishedAt||now-timelineFinishedAt>=FrameTimelineSample.RESULT_TTL_NS)))clearTimelineView();
            if(timeline){timelineRead.setEnabled(timelineScope==null&&vsyncScope==null);timelineCancel.setEnabled(timelineScope!=null);}
            timelineCopy.setEnabled(timelineExport!=null&&timelineExport.current(now,timeline&&timelineScope==null&&vsyncScope==null)!=null);
        }

        private boolean diagnosticCopyVisible(View button){
            Window window=dialog.getWindow();
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()&&
                    isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this&&settingsDialog==dialog&&
                    dialog.isShowing()&&window!=null&&window.getDecorView().hasWindowFocus()&&
                    proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy()&&
                    button.isShown()&&button.getGlobalVisibleRect(new android.graphics.Rect());
        }
        private boolean copyLocalDiagnostic(String json){
            if(json==null)return false;
            try{
                android.content.ClipboardManager clipboard=(android.content.ClipboardManager)getSystemService(CLIPBOARD_SERVICE);
                if(clipboard==null)return false;
                clipboard.setPrimaryClip(android.content.ClipData.newPlainText("VRFusion local diagnostic",json));
                return true;
            }catch(RuntimeException unavailable){return false;}
        }
        private void copyLocalHandoff(){
            if(!diagnosticCopyVisible(localHandoffCopy))return;
            LocalHandoffStatus.State observed=observeLocalHandoff();
            String value=LocalDiagnosticExport.handoff(observed);
            if(value!=null&&diagnosticCopyVisible(localHandoffCopy)&&observed==observeLocalHandoff()&&copyLocalDiagnostic(value))
                setTextIfChanged(localHandoffCopy,text(R.string.local_diag_copied));
        }
        private void clearPowerExport(){
            if(powerExport!=null)powerExport.clear();powerExport=null;
            if(powerCopy!=null){powerCopy.setEnabled(false);powerCopy.setText(text(R.string.local_diag_copy));}
        }
        private void copyPowerReport(){
            PowerReportReceipt receipt=powerExport;
            if(receipt==null)return;
            boolean allowed=diagnosticCopyVisible(powerCopy)&&powerDisplayAllowed()&&!POWER_DIAGNOSTICS_ACTIVE.get();
            String value=receipt.current(SystemClock.elapsedRealtime(),allowed);
            boolean valid=powerExport==receipt&&diagnosticCopyVisible(powerCopy)&&powerDisplayAllowed()&&!POWER_DIAGNOSTICS_ACTIVE.get();
            String checked=receipt.current(SystemClock.elapsedRealtime(),valid);
            if(value!=null&&value.equals(checked)&&copyLocalDiagnostic(checked)){
                clearPowerExport();powerCopy.setText(text(R.string.local_diag_copied));
            }else clearPowerExport();
        }
        private void copyTimeline(){
            LocalDiagnosticExport.TimedReceipt receipt=timelineExport;
            if(receipt==null||!diagnosticCopyVisible(timelineCopy))return;
            boolean allowed=timelineAllowed()&&vsyncScope==null&&timelineScope==null;
            String value=receipt.current(SystemClock.elapsedRealtimeNanos(),allowed);
            boolean valid=timelineExport==receipt&&diagnosticCopyVisible(timelineCopy)&&timelineAllowed()&&
                    vsyncScope==null&&timelineScope==null;
            String checked=receipt.current(SystemClock.elapsedRealtimeNanos(),valid);
            if(value!=null&&value.equals(checked)&&copyLocalDiagnostic(checked))
                setTextIfChanged(timelineCopy,text(R.string.local_diag_copied));
            else reconcileVsync();
        }

        private void copyVsync(){
            LocalDiagnosticExport.TimedReceipt receipt=vsyncExport;
            if(receipt==null||!diagnosticCopyVisible(vsyncCopy))return;
            boolean allowed=vsyncAllowed()&&vsyncScope==null&&timelineScope==null;
            String value=receipt.current(SystemClock.elapsedRealtimeNanos(),allowed);
            boolean valid=vsyncExport==receipt&&diagnosticCopyVisible(vsyncCopy)&&vsyncAllowed()&&
                    vsyncScope==null&&timelineScope==null;
            String checked=receipt.current(SystemClock.elapsedRealtimeNanos(),valid);
            if(value!=null&&value.equals(checked)&&copyLocalDiagnostic(checked))
                setTextIfChanged(vsyncCopy,text(R.string.local_diag_copied));
            else reconcileVsync();
        }

        private boolean alignmentAllowed() {
            Window window = dialog.getWindow();
            VideoWorker worker = videoWorker;
            return isAlive(MainActivity.this) && videoResumed && settingsPanel == this
                    && settingsDialog == dialog && dialog.isShowing() && window != null
                    && window.getDecorView().hasWindowFocus() && preview.isShown()
                    && !VRFusionService.trackingBusy()
                    && VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive) != ButtonAction.STOPPING
                    && (worker == null || worker.connectedPeer == 0)
                    && rootLayout != null && rootLayout.getWidth() > 0 && rootLayout.getHeight() > 0
                    && preview.getWidth() > dp(16) && preview.getHeight() > dp(16)
                    && videoHolder != null && renderSurface != null && renderSurface.isValid();
        }

        private void toggleAlignment() {
            if (alignmentVisible) { hideAlignment(); return; }
            if (!alignmentAllowed()) return;
            closeRecipe(true);hideFocusChart();
            alignmentSurface = renderSurface;
            alignmentHolder = videoHolder;
            alignmentRootWidth = rootLayout.getWidth();
            alignmentRootHeight = rootLayout.getHeight();
            alignmentPreviewWidth = preview.getWidth();
            alignmentPreviewHeight = preview.getHeight();
            alignmentVisible = true;
            setTextIfChanged(alignmentButton, text(R.string.ui_alignment_hide));
            alignmentButton.setContentDescription(text(R.string.ui_alignment_hide));
            preview.setContentDescription(text(R.string.ui_alignment_description));
            preview.invalidate();
        }

        boolean reconcileAlignment() {
            boolean allowed = alignmentAllowed();
            if (alignmentVisible && (!allowed || renderSurface != alignmentSurface || videoHolder != alignmentHolder
                    || rootLayout.getWidth() != alignmentRootWidth || rootLayout.getHeight() != alignmentRootHeight
                    || preview.getWidth() != alignmentPreviewWidth || preview.getHeight() != alignmentPreviewHeight)) {
                hideAlignment();
            }
            if (alignmentButton.isEnabled() != allowed) alignmentButton.setEnabled(allowed);
            return alignmentVisible;
        }

        void hideAlignment() {
            if (!alignmentVisible) return;
            alignmentVisible = false;
            alignmentSurface = null;
            alignmentHolder = null;
            setTextIfChanged(alignmentButton, text(R.string.ui_alignment_show));
            alignmentButton.setContentDescription(text(R.string.ui_alignment_show));
            preview.setContentDescription(text(R.string.ui_preview_description));
            preview.invalidate();
        }

        private boolean focusChartAllowed(){
            android.graphics.Rect visible=new android.graphics.Rect();
            return alignmentAllowed()&&proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy()
                    &&preview.getGlobalVisibleRect(visible)&&visible.width()>dp(16)&&visible.height()>dp(16);
        }

        private void toggleFocusChart(){
            if(focusChartUi){hideFocusChart();return;}
            if(!focusChartAllowed())return;
            closeRecipe(true);hideAlignment();
            if(!focusChart.show(focusChartAllowed(),SystemClock.elapsedRealtime()))return;
            focusChartUi=true;
            setTextIfChanged(focusChartButton,text(R.string.focus_chart_hide));
            preview.setContentDescription(text(R.string.focus_chart_description));
            // Leave the weighted diagram's info label unchanged: changing its
            // height would resize the preview and immediately cancel the chart.
            preview.invalidate();
        }

        FocusChartSession.State reconcileFocusChart(){
            boolean allowed=focusChartAllowed();
            FocusChartSession.State state=focusChart.poll(allowed,SystemClock.elapsedRealtime());
            if(state==FocusChartSession.State.HIDDEN&&focusChartUi)hideFocusChart();
            if(focusChartButton.isEnabled()!=allowed)focusChartButton.setEnabled(allowed);
            return state;
        }

        void hideFocusChart(){
            focusChart.hide();
            if(!focusChartUi)return;
            focusChartUi=false;
            setTextIfChanged(focusChartButton,text(R.string.focus_chart_show));
            preview.clearFocusRenderer();
            preview.setContentDescription(text(alignmentVisible?R.string.ui_alignment_description:R.string.ui_preview_description));
            preview.invalidate();
        }

        // This chart uses the actual Settings window only if its pixel extent AND
        // origin equal the current video root. No guessed physical panel geometry.
        private FullPanelAlignmentSession.Scope fullAlignmentScope(){
            if(rootLayout==null||videoSize==null||videoHolder==null||renderSurface==null)return null;
            int[] origin=new int[2];rootLayout.getLocationOnScreen(origin);
            return new FullPanelAlignmentSession.Scope(renderSurface,videoHolder,rootLayout.getWidth(),rootLayout.getHeight(),origin[0],origin[1],
                    videoSize.width,videoSize.height,eyeScale,eyeOffsetY,dividerWidth,eyeSepX,camMode);
        }
        private boolean fullAlignmentAllowed(){
            Window window=dialog.getWindow();VideoWorker worker=videoWorker;
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    &&isAlive(MainActivity.this)&&videoResumed&&activeMainActivity==MainActivity.this
                    &&settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().getWindowVisibility()==View.VISIBLE&&window.getDecorView().hasWindowFocus()
                    &&proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy()&&h2SurfaceFence==null&&!VIDEO.isQuarantined()
                    &&!VRFusionService.trackingBusy()&&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START
                    &&(worker==null||(currentVideo(worker)&&worker.connectedPeer==0))
                    &&rootLayout!=null&&videoHolder!=null&&renderSurface!=null&&renderSurface.isValid();
        }
        private boolean windowMatches(View view,FullPanelAlignmentSession.Scope scope){
            if(view==null||scope==null)return false;
            int[] origin=new int[2];view.getLocationOnScreen(origin);
            android.graphics.Rect visible=new android.graphics.Rect();
            return view.getGlobalVisibleRect(visible)&&visible.width()==view.getWidth()&&visible.height()==view.getHeight()
                    &&scope.matchesWindow(view.getWidth(),view.getHeight(),origin[0],origin[1]);
        }
        private final class FullAlignmentView extends View {
            final FullPanelAlignmentSession.Ticket ticket;
            final FullPanelAlignmentRenderer renderer;
            FullAlignmentView(FullPanelAlignmentSession.Ticket ticket){
                super(MainActivity.this);this.ticket=ticket;renderer=new FullPanelAlignmentRenderer(ticket.scope);
                setBackgroundColor(Color.BLACK);setContentDescription(text(R.string.full_alignment_description));
                setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
                setFocusable(true);setFocusableInTouchMode(true);
                setOnClickListener(v->closeFullAlignment(this,false));
            }
            @Override protected void onDraw(Canvas c){
                super.onDraw(c);
                if(!fullAlignmentCurrent(this)){c.drawColor(Color.BLACK);post(()->closeFullAlignment(this,true));return;}
                renderer.draw(c);
            }
            @Override public void onWindowFocusChanged(boolean focused){
                super.onWindowFocusChanged(focused);if(!focused&&fullAlignmentView==this)closeFullAlignment(this,false);
            }
            @Override protected void onSizeChanged(int w,int h,int ow,int oh){
                super.onSizeChanged(w,h,ow,oh);if(ow>0&&(w!=ow||h!=oh)&&fullAlignmentView==this)post(()->closeFullAlignment(this,true));
            }
            @Override protected void onDetachedFromWindow(){
                super.onDetachedFromWindow();fullAlignment.close(ticket);
                if(fullAlignmentView==this)post(()->closeFullAlignment(this,false));
            }
        }
        private boolean fullAlignmentCurrent(FullAlignmentView v){
            return fullAlignmentView==v&&v.isAttachedToWindow()&&v.isShown()&&fullAlignment.current(v.ticket,fullAlignmentScope(),
                    fullAlignmentAllowed()&&windowMatches(v,v.ticket.scope),SystemClock.elapsedRealtime());
        }
        private void openFullAlignment(){
            if(fullAlignmentView!=null||!fullAlignmentAllowed()||!fullAlignmentButton.isShown()||!fullAlignmentButton.getGlobalVisibleRect(new android.graphics.Rect()))return;
            Window window=dialog.getWindow();View host=window==null?null:window.findViewById(android.R.id.content);
            FullPanelAlignmentSession.Scope scope=fullAlignmentScope();
            if(!(host instanceof FrameLayout)||((FrameLayout)host).getChildCount()!=1||!windowMatches(host,scope)){
                setTextIfChanged(fullAlignmentStatus,text(R.string.full_alignment_unavailable));return;
            }
            FrameLayout frame=(FrameLayout)host;View underlay=frame.getChildAt(0);
            closeRecipe(true);hideAlignment();hideFocusChart();
            FullPanelAlignmentSession.Ticket ticket=fullAlignment.open(scope,fullAlignmentAllowed(),SystemClock.elapsedRealtime());
            if(ticket==null){setTextIfChanged(fullAlignmentStatus,text(R.string.full_alignment_unavailable));return;}
            try{
                FullAlignmentView v=new FullAlignmentView(ticket);
                fullAlignmentView=v;fullAlignmentUnderlay=underlay;
                fullAlignmentPriorAccessibility=underlay.getImportantForAccessibility();fullAlignmentPriorVisibility=underlay.getVisibility();
                underlay.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
                // The covered settings must not receive focus, keyboard or accessibility actions.
                underlay.setVisibility(View.INVISIBLE);
                frame.addView(v,new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,ViewGroup.LayoutParams.MATCH_PARENT));
                v.requestFocus();setTextIfChanged(fullAlignmentStatus,"");
                v.postDelayed(()->closeFullAlignment(v,false),FullPanelAlignmentSession.LIMIT_MS);
            }catch(RuntimeException|OutOfMemoryError unavailable){
                fullAlignment.close(ticket);closeFullAlignment(fullAlignmentView,true);
                setTextIfChanged(fullAlignmentStatus,text(R.string.full_alignment_unavailable));
            }
        }
        private void closeFullAlignment(FullAlignmentView v,boolean unavailable){
            if(v==null||fullAlignmentView!=v)return;
            fullAlignmentView=null;fullAlignment.close(v.ticket);
            if(fullAlignmentUnderlay!=null){fullAlignmentUnderlay.setImportantForAccessibility(fullAlignmentPriorAccessibility);fullAlignmentUnderlay.setVisibility(fullAlignmentPriorVisibility);fullAlignmentUnderlay=null;}
            if(v.getParent() instanceof ViewGroup)((ViewGroup)v.getParent()).removeView(v);
            if(unavailable)setTextIfChanged(fullAlignmentStatus,text(R.string.full_alignment_unavailable));
        }
        void reconcileFullAlignment(){
            FullAlignmentView v=fullAlignmentView;
            if(v!=null&&v.getWidth()>0&&!fullAlignmentCurrent(v))closeFullAlignment(v,false);
            boolean allowed=fullAlignmentAllowed();
            if(fullAlignmentButton.isEnabled()!=allowed)fullAlignmentButton.setEnabled(allowed);
        }
        private PortableOpticsRecipe.Local localOptics(){return new PortableOpticsRecipe.Local(Math.round(eyeScale*100),eyeOffsetY,dividerWidth,Math.round(uiScale*100));}
        private DisplayRecipeRollback.State rawRecipeState(){return new DisplayRecipeRollback.State(eyeScale,eyeOffsetY,dividerWidth,uiScale);}
        private boolean recipeCurrent(){return recipeSession.current(recipeTicket,this,fullAlignmentScope(),localOptics(),fullAlignmentAllowed(),SystemClock.elapsedRealtime());}
        private void clearRecipeInput(){recipeMutatingText=true;recipeInput.setText("");recipeMutatingText=false;}
        private void hideRecipeKeyboard(){
            if(recipeInput.getVisibility()!=View.VISIBLE||recipeInput.getWindowToken()==null)return;
            android.view.inputmethod.InputMethodManager ime=(android.view.inputmethod.InputMethodManager)getSystemService(INPUT_METHOD_SERVICE);
            if(ime!=null)ime.hideSoftInputFromWindow(recipeInput.getWindowToken(),0);
            recipeInput.clearFocus();
        }
        private void copyLocalRecipe(){
            if(recipeTicket!=null||!fullAlignmentAllowed()||!recipeCopy.isShown()||!recipeCopy.getGlobalVisibleRect(new android.graphics.Rect()))return;
            String value=PortableOpticsRecipe.encodeLocal(localOptics());
            if(value==null)return;
            try{
                android.content.ClipboardManager clipboard=(android.content.ClipboardManager)getSystemService(CLIPBOARD_SERVICE);
                if(clipboard==null){setTextIfChanged(recipeReport,text(R.string.portable_optics_copy_failed));return;}
                clipboard.setPrimaryClip(android.content.ClipData.newPlainText("VRFusion display recipe",value));
                setTextIfChanged(recipeReport,text(R.string.portable_optics_copied));
            }catch(RuntimeException unavailable){setTextIfChanged(recipeReport,text(R.string.portable_optics_copy_failed));}
        }
        private void openRecipe(){
            if(recipeTicket!=null||!fullAlignmentAllowed()||!recipeOpen.isShown()||!recipeOpen.getGlobalVisibleRect(new android.graphics.Rect()))return;
            clearRecipeRollback();clearVisualCalibrationPreviews();recipeTicket=recipeSession.open(this,fullAlignmentScope(),localOptics(),fullAlignmentAllowed(),SystemClock.elapsedRealtime());
            if(recipeTicket==null)return;recipeBadInput=false;recipeResult=null;clearRecipeInput();recipeInput.setVisibility(View.VISIBLE);
            recipeReview.setVisibility(View.VISIBLE);recipeReview.setEnabled(false);recipeApply.setVisibility(View.GONE);recipeCancel.setVisibility(View.VISIBLE);
            recipeOpen.setEnabled(false);recipeCopy.setEnabled(false);setTextIfChanged(recipeReport,text(R.string.portable_optics_waiting));
        }
        private void reviewRecipe(){
            if(!recipeCurrent()){closeRecipe(false);setTextIfChanged(recipeReport,text(R.string.portable_optics_invalid));return;}
            if(recipeBadInput){setTextIfChanged(recipeReport,text(R.string.portable_optics_bad_format));return;}
            recipeResult=recipeSession.prepare(recipeTicket,this,fullAlignmentScope(),localOptics(),fullAlignmentAllowed(),SystemClock.elapsedRealtime(),recipeInput.getText().toString());
            if(recipeResult==null){
                recipeApply.setEnabled(false);recipeApply.setVisibility(View.GONE);
                if(!recipeCurrent()){closeRecipe(false);setTextIfChanged(recipeReport,text(R.string.portable_optics_invalid));}
                else setTextIfChanged(recipeReport,text(R.string.portable_optics_bad_format));
                return;
            }
            hideRecipeKeyboard();clearRecipeInput();recipeInput.setVisibility(View.GONE);recipeReview.setVisibility(View.GONE);
            PortableOpticsRecipe.Local a=recipeTicket.before,b=recipeResult.after;
            setTextIfChanged(recipeReport,text(R.string.portable_optics_compare,a.scale,b.scale,a.vertical,b.vertical,a.divider,b.divider,a.hud,b.hud));
            recipeApply.setVisibility(View.VISIBLE);recipeApply.setEnabled(true);
        }
        private void applyRecipe(){
            DisplayRecipeRollback.State before=rawRecipeState();
            PortableOpticsRecipe.Local v=recipeSession.consume(recipeResult,this,fullAlignmentScope(),localOptics(),fullAlignmentAllowed(),SystemClock.elapsedRealtime());
            closeRecipe(false);if(v==null||!fullAlignmentAllowed()){setTextIfChanged(recipeReport,text(R.string.portable_optics_invalid));return;}
            // Exactly four Android-local settings. No driver shifts, IPD, neck,
            // orientation, render-scale link or tracking/transport commands.
            try{
                getSharedPreferences("vr_settings",MODE_PRIVATE).edit().putFloat("eye_scale",v.scale/100f)
                        .putInt("eye_offset_y",v.vertical).putInt("divider_width",v.divider).putFloat("ui_scale",v.hud/100f).apply();
                eyeScale=v.scale/100f;eyeOffsetY=v.vertical;dividerWidth=v.divider;uiScale=v.hud/100f;
                applyDisplaySettings();refresh();
                recipeRollback.arm(this,fullAlignmentScope(),before,rawRecipeState(),fullAlignmentAllowed(),SystemClock.elapsedRealtime());
                reconcileRecipe();setTextIfChanged(recipeReport,text(R.string.portable_optics_applied));
            }catch(RuntimeException unavailable){setTextIfChanged(recipeReport,text(R.string.portable_optics_invalid));}
        }
        private void clearRecipeRollback(){
            recipeRollback.clear();recipeUndo.setEnabled(false);recipeUndo.setVisibility(View.GONE);
        }
        private void undoRecipe(){
            boolean allowed=recipeTicket==null&&fullAlignmentAllowed()&&recipeUndo.isShown()
                    &&recipeUndo.getGlobalVisibleRect(new android.graphics.Rect());
            DisplayRecipeRollback.State old=recipeRollback.consume(this,fullAlignmentScope(),rawRecipeState(),allowed,SystemClock.elapsedRealtime());
            clearRecipeRollback();
            if(old==null||!fullAlignmentAllowed()){setTextIfChanged(recipeReport,text(R.string.portable_optics_undo_expired));return;}
            try{
                getSharedPreferences("vr_settings",MODE_PRIVATE).edit().putFloat("eye_scale",old.scale)
                        .putInt("eye_offset_y",old.vertical).putInt("divider_width",old.divider).putFloat("ui_scale",old.hud).apply();
                eyeScale=old.scale;eyeOffsetY=old.vertical;dividerWidth=old.divider;uiScale=old.hud;
                applyDisplaySettings();refresh();setTextIfChanged(recipeReport,text(R.string.portable_optics_undone));
            }catch(RuntimeException unavailable){setTextIfChanged(recipeReport,text(R.string.portable_optics_undo_expired));}
        }
        void closeRecipe(boolean clearReport){
            if(recipeTicket!=null){recipeSession.close(recipeTicket);recipeTicket=null;recipeResult=null;recipeBadInput=false;hideRecipeKeyboard();clearRecipeInput();
                recipeInput.setVisibility(View.GONE);recipeReview.setVisibility(View.GONE);recipeApply.setVisibility(View.GONE);recipeCancel.setVisibility(View.GONE);}
            if(clearReport){clearRecipeRollback();setTextIfChanged(recipeReport,"");}
        }
        private void reconcileRecipe(){
            if(recipeTicket!=null&&!recipeCurrent())closeRecipe(true);
            boolean allowed=recipeTicket==null&&fullAlignmentAllowed();if(recipeOpen.isEnabled()!=allowed)recipeOpen.setEnabled(allowed);
            boolean canCopy=allowed&&localOptics().valid();if(recipeCopy.isEnabled()!=canCopy)recipeCopy.setEnabled(canCopy);
            boolean canUndo=recipeRollback.current(this,fullAlignmentScope(),rawRecipeState(),allowed,SystemClock.elapsedRealtime());
            if(recipeUndo.isEnabled()!=canUndo)recipeUndo.setEnabled(canUndo);
            if(recipeUndo.getVisibility()!=(canUndo?View.VISIBLE:View.GONE))recipeUndo.setVisibility(canUndo?View.VISIBLE:View.GONE);
        }
        void clearVisualCalibrationPreviews(){hideAlignment();hideFocusChart();closeFullAlignment(fullAlignmentView,false);}
        void clearCalibrationPreviews(){clearVisualCalibrationPreviews();closeRecipe(true);}

        private void refreshPreviewInfo(){
            if(rootLayout!=null)setTextIfChanged(previewInfo,text(R.string.ui_preview_size,
                    rootLayout.getWidth(),rootLayout.getHeight(),videoSize.width,videoSize.height));
        }

        void refresh() {
            refreshing = true;
            for (AdjustmentRow adjustment : adjustments) adjustment.refresh();
            refreshing = false;
            refreshSwitchStates();
            refreshPreviewInfo();
            preview.invalidate();
        }
        private boolean playbackRouteVisible(View view){
            return view!=null&&view.isShown()&&view.getGlobalVisibleRect(new android.graphics.Rect());
        }
        private boolean playbackRouteAllowed(){
            Window window=dialog.getWindow();
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    &&activeMainActivity==MainActivity.this&&isAlive(MainActivity.this)&&videoResumed
                    &&settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().getWindowVisibility()==View.VISIBLE&&window.getDecorView().hasWindowFocus()
                    &&proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy()&&uiHandler!=null
                    &&(playbackRouteVisible(playbackRouteRead)||playbackRouteVisible(playbackRouteReport)||playbackRouteVisible(playbackRouteCopy));
        }
        private void beginPlaybackRoute(){
            // Acquisition still requires the actual Read control, not simply
            // another visible piece of this adjacent report section.
            if(!playbackRouteAllowed()||!playbackRouteVisible(playbackRouteRead))return;
            Object flight=PlaybackRouteEvidence.LOCAL.acquire();if(flight==null)return;
            AudioDuplex.PlaybackRouteRequest request=VRFusionService.beginLocalPlaybackRoute();
            if(request==null){PlaybackRouteEvidence.LOCAL.release(flight);clearPlaybackRoute();return;}
            clearPlaybackRoute();playbackRouteRequest=request;refreshPlaybackRoute();
            if(playbackRouteRequest!=request){PlaybackRouteEvidence.LOCAL.release(flight);return;}
            Handler handler=uiHandler;
            try{new Thread(()->{
                PlaybackRouteEvidence.Kind result;
                try{result=request.read();}finally{PlaybackRouteEvidence.LOCAL.release(flight);}
                handler.post(()->{if(playbackRouteRequest!=request)return;playbackRouteKind=result;refreshPlaybackRoute();});
            },"VRFusion-playback-route-read").start();}catch(RuntimeException e){PlaybackRouteEvidence.LOCAL.release(flight);clearPlaybackRoute();}
        }
        private void clearPlaybackRoute(){
            if(playbackRouteRequest!=null)playbackRouteRequest.cancel();
            playbackRouteRequest=null;playbackRouteKind=null;
            if(playbackRouteReport!=null)setTextIfChanged(playbackRouteReport,text(R.string.playback_route_unknown));
            if(playbackRouteCopy!=null){playbackRouteCopy.setEnabled(false);setTextIfChanged(playbackRouteCopy,text(R.string.local_diag_copy));}
        }
        private void copyPlaybackRoute(){
            AudioDuplex.PlaybackRouteRequest request=playbackRouteRequest;PlaybackRouteEvidence.Kind kind=playbackRouteKind;
            if(request==null||!playbackRouteAllowed()||!diagnosticCopyVisible(playbackRouteCopy)||!request.current())return;
            String value=LocalDiagnosticExport.playbackRoute(kind);
            if(value==null||request!=playbackRouteRequest||kind!=playbackRouteKind||!playbackRouteAllowed()||
                    !diagnosticCopyVisible(playbackRouteCopy)||!request.current())return;
            if(copyLocalDiagnostic(value))setTextIfChanged(playbackRouteCopy,text(R.string.local_diag_copied));
        }
        private void refreshPlaybackRoute(){
            if(playbackRouteRead==null||playbackRouteReport==null||playbackRouteCopy==null)return;
            boolean allowed=playbackRouteAllowed();
            playbackRouteRead.setEnabled(allowed&&playbackRouteVisible(playbackRouteRead)&&!PlaybackRouteEvidence.LOCAL.busy());
            if(!allowed||playbackRouteRequest==null||!playbackRouteRequest.current()){clearPlaybackRoute();return;}
            playbackRouteCopy.setEnabled(LocalDiagnosticExport.playbackRoute(playbackRouteKind)!=null);
            if(playbackRouteKind==null){setTextIfChanged(playbackRouteReport,text(R.string.playback_route_running));return;}
            int value;
            switch(playbackRouteKind){
                case SPEAKER:value=R.string.playback_route_speaker;break;
                case EARPIECE:value=R.string.playback_route_earpiece;break;
                case WIRED:value=R.string.playback_route_wired;break;
                case BLUETOOTH:value=R.string.playback_route_bluetooth;break;
                case USB:value=R.string.playback_route_usb;break;
                case HDMI:value=R.string.playback_route_hdmi;break;
                case OTHER:value=R.string.playback_route_other;break;
                default:setTextIfChanged(playbackRouteReport,text(R.string.playback_route_unknown));return;
            }
            setTextIfChanged(playbackRouteReport,text(R.string.playback_route_result,text(value)));
        }
        private boolean playbackStatsAllowed(){
            Window window=dialog.getWindow();
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    &&activeMainActivity==MainActivity.this&&isAlive(MainActivity.this)&&videoResumed
                    &&settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().getWindowVisibility()==View.VISIBLE&&window.getDecorView().hasWindowFocus()
                    &&proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy()&&uiHandler!=null
                    &&playbackStatsRead.isShown()&&playbackStatsRead.getGlobalVisibleRect(new android.graphics.Rect());
        }
        private void beginPlaybackStats(){
            if(!playbackStatsAllowed()||playbackDiagnostic!=null)return;
            playbackDiagnostic=VRFusionService.beginLocalPlaybackDiagnostic();
            if(playbackDiagnostic==null){setTextIfChanged(playbackStatsReport,text(R.string.playback_stats_unknown));return;}
            playbackStatsHandler=uiHandler;
            setTextIfChanged(playbackStatsReport,text(R.string.playback_stats_running));
            playbackStatsRead.setEnabled(false);playbackStatsCancel.setEnabled(true);
            playbackStatsCopy.setEnabled(false);setTextIfChanged(playbackStatsCopy,text(R.string.local_diag_copy));
            playbackStatsHandler.post(playbackStatsTick);
        }
        private void pollPlaybackStats(){
            if(playbackDiagnostic==null)return;
            if(!playbackStatsAllowed()){clearPlaybackStats();return;}
            PlaybackQueueSample.State state=playbackDiagnostic.poll();
            if(state==PlaybackQueueSample.State.UNKNOWN){
                clearPlaybackStats();setTextIfChanged(playbackStatsReport,text(R.string.playback_stats_unknown));return;
            }
            if(state==PlaybackQueueSample.State.COMPLETE){
                PlaybackQueueSample.Result r=playbackDiagnostic.result();
                if(r==null){clearPlaybackStats();setTextIfChanged(playbackStatsReport,text(R.string.playback_stats_unknown));return;}
                setTextIfChanged(playbackStatsReport,text(R.string.playback_stats_result,r.offeredFrames,r.overflowFrames,
                        r.writtenFrames,r.minQueueFrames,r.maxQueueFrames));
                playbackStatsCopy.setEnabled(LocalDiagnosticExport.playback(r)!=null);
            }
            if(playbackStatsHandler!=null)playbackStatsHandler.postDelayed(playbackStatsTick,100);
        }
        private void clearPlaybackStats(){
            AudioDuplex.PlaybackDiagnostic old=playbackDiagnostic;playbackDiagnostic=null;
            if(old!=null)old.cancel();
            if(playbackStatsHandler!=null){playbackStatsHandler.removeCallbacks(playbackStatsTick);playbackStatsHandler=null;}
            setTextIfChanged(playbackStatsReport,text(R.string.playback_stats_idle));
            playbackStatsRead.setEnabled(true);playbackStatsCancel.setEnabled(false);
            playbackStatsCopy.setEnabled(false);setTextIfChanged(playbackStatsCopy,text(R.string.local_diag_copy));
        }

        private void copyPlaybackStats(){
            AudioDuplex.PlaybackDiagnostic sample=playbackDiagnostic;
            if(sample==null||!diagnosticCopyVisible(playbackStatsCopy)||!playbackStatsAllowed())return;
            String value=LocalDiagnosticExport.playback(sample.result());
            if(value==null||sample!=playbackDiagnostic||!diagnosticCopyVisible(playbackStatsCopy)||
                    !playbackStatsAllowed())return;
            String checked=LocalDiagnosticExport.playback(sample.result());
            if(value.equals(checked)&&copyLocalDiagnostic(checked))
                setTextIfChanged(playbackStatsCopy,text(R.string.local_diag_copied));
        }

        private boolean shadeGestureAllowed(){
            Window window=dialog.getWindow();
            return isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this&&settingsDialog==dialog&&
                    dialog.isShowing()&&window!=null&&window.getDecorView().hasWindowFocus()&&
                    shadeSlider.isShown()&&shadeSlider.getGlobalVisibleRect(new android.graphics.Rect())&&
                    proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy();
        }
        private void refreshShade(){
            if(shadeSlider.getProgress()!=shadePercent)shadeSlider.setProgress(shadePercent);
            setTextIfChanged(shadeValue,text(R.string.peripheral_shade_value,shadePercent));
        }
        private boolean localPlaybackMuteAllowed(){
            Window window=dialog.getWindow();
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    &&isAlive(MainActivity.this)&&videoResumed&&settingsPanel==this&&settingsDialog==dialog
                    &&dialog.isShowing()&&window!=null&&window.getDecorView().getWindowVisibility()==View.VISIBLE
                    &&window.getDecorView().hasWindowFocus()&&proximityInteractiveUnlocked()&&cameraDialog==null
                    &&localPlaybackMute.isShown()&&localPlaybackMute.getGlobalVisibleRect(new android.graphics.Rect())&&!UPDATES.busy();
        }
        private boolean localPlaybackGainAllowed(){
            Window window=dialog.getWindow();
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    &&isAlive(MainActivity.this)&&videoResumed&&activeMainActivity==MainActivity.this
                    &&settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().getWindowVisibility()==View.VISIBLE&&window.getDecorView().hasWindowFocus()
                    &&proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy()
                    &&playbackGain.isShown()&&playbackGain.getGlobalVisibleRect(new android.graphics.Rect());
        }
        private boolean localRememberGainAllowed(){
            Window window=dialog.getWindow();
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    &&isAlive(MainActivity.this)&&videoResumed&&activeMainActivity==MainActivity.this
                    &&settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().getWindowVisibility()==View.VISIBLE&&window.getDecorView().hasWindowFocus()
                    &&proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy()&&rememberGain!=null
                    &&rememberGain.isShown()&&rememberGain.getGlobalVisibleRect(new android.graphics.Rect());
        }
        private void refreshPlaybackMute(){
            PlaybackMute.Snapshot mute=playbackMuteState();
            refreshQuickPlayback();
            if(playbackDiagnostic!=null&&!playbackStatsAllowed())clearPlaybackStats();
            if(localPlaybackMute.isChecked()!=mute.local)localPlaybackMute.setChecked(mute.local);
            if(rememberGain!=null&&rememberGain.isChecked()!=rememberPlaybackGain)rememberGain.setChecked(rememberPlaybackGain);
            setTextIfChanged(playbackMuteStatus,playbackMuteText(mute));
            AudioWire.AgeDrops.Snapshot age=localPlaybackMuteAllowed()?VRFusionService.localAudioAgeDrops():null;
            setTextIfChanged(audioAgeStatus,age==null?text(R.string.audio_age_unknown):
                    text(R.string.audio_age_counts,age.playback,age.mic));
            if(playbackGain.getProgress()!=mute.gainPercent)playbackGain.setProgress(mute.gainPercent);
            setTextIfChanged(playbackGainValue,text(R.string.ui_playback_gain_value,mute.gainPercent));
            refreshPlaybackRoute();
        }

        private boolean imuPriorityArmAllowed(){
            Window window=dialog.getWindow();
            return isAlive(MainActivity.this)&&videoResumed&&activeMainActivity==MainActivity.this
                    &&settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    &&window.getDecorView().hasWindowFocus()&&imuPriorityArm.isShown()&&proximityInteractiveUnlocked()
                    &&!VRFusionService.trackingBusy()&&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START
                    &&!UPDATES.busy()&&ipInput!=null&&ImuTrafficPriority.privateV4(ipInput.getText().toString().trim());
        }
        private void reconcileImuPriority(){
            String destination=ipInput==null?"":ipInput.getText().toString().trim();
            boolean armed=ImuTrafficPriority.LOCAL_CONSENT.armed(imuPriorityOwner,destination,SystemClock.elapsedRealtime());
            setTextIfChanged(imuPriorityArm,text(armed?R.string.imu_priority_cancel:R.string.imu_priority_arm));
            imuPriorityArm.setEnabled(imuPriorityArmAllowed());
            ImuTrafficPriority.Readback current=VRFusionService.currentImuPriorityReadback();
            int report=armed?R.string.imu_priority_armed:current==ImuTrafficPriority.Readback.LOCAL_MATCH
                    ?R.string.imu_priority_local_match:current==ImuTrafficPriority.Readback.NOT_CONFIRMED
                    ?R.string.imu_priority_unknown:R.string.imu_priority_off;
            setTextIfChanged(imuPriorityReport,text(report));
        }
        private boolean languageChoiceAllowed() {
            Window window=dialog.getWindow();
            VideoWorker worker=videoWorker;
            return android.os.Looper.myLooper()==android.os.Looper.getMainLooper()
                    && activeMainActivity==MainActivity.this&&isAlive(MainActivity.this)&&videoResumed
                    && settingsPanel==this&&settingsDialog==dialog&&dialog.isShowing()&&window!=null
                    && window.getDecorView().getWindowVisibility()==View.VISIBLE&&window.getDecorView().hasWindowFocus()
                    && proximityInteractiveUnlocked()&&cameraDialog==null&&!UPDATES.busy()
                    && !VRFusionService.trackingBusy()&&VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive)==ButtonAction.START
                    && !CompanionRole.active()&&h2SurfaceFence==null&&!VIDEO.isQuarantined()
                    && (worker==null||worker.connectedPeer==0)&&!receivingVideo(SystemClock.elapsedRealtime());
        }
        private int languageChoiceLabel(UiLanguageChoice choice) {
            switch(choice) {
                case ENGLISH: return R.string.ui_language_english;
                case RUSSIAN: return R.string.ui_language_russian;
                default: return R.string.ui_language_system;
            }
        }
        private void chooseLanguage(UiLanguageChoice choice,Button button) {
            // Preference only, no Activity recreation, session stop/start or device locale change.
            if(languageChoiceAllowed()&&button.isShown()&&button.getGlobalVisibleRect(new android.graphics.Rect()))
                VRFusionService.saveLocalLanguageChoice(MainActivity.this,choice);
            refreshLanguageChoice();
        }
        private void refreshLanguageChoice() {
            if(languageSystem==null||languageEnglish==null||languageRussian==null||languageStatus==null)return;
            UiLanguageChoice saved=VRFusionService.savedLanguageChoice(MainActivity.this);
            boolean allowed=languageChoiceAllowed();
            languageSystem.setEnabled(allowed&&saved!=UiLanguageChoice.SYSTEM);
            languageEnglish.setEnabled(allowed&&saved!=UiLanguageChoice.ENGLISH);
            languageRussian.setEnabled(allowed&&saved!=UiLanguageChoice.RUSSIAN);
            setTextIfChanged(languageStatus,text(R.string.ui_language_selected,text(languageChoiceLabel(saved))));
        }
        void refreshSwitchStates() {
            reconcileDisplayReset();
            refreshLanguageChoice();
            refreshShade();
            refreshPlaybackMute();
            reconcileImuPriority();
            reconcilePowerDecoderObservation();
            reconcileAlignment();
            reconcileFocusChart();
            reconcileFullAlignment();
            reconcileRecipe();
            reconcileGyroRest();
            reconcileProximity();
            reconcileCodecAdvertisement();
            reconcileCodecDoctor();
            refreshing = true;
            livePreview.setEnabled(receivingVideo(SystemClock.elapsedRealtime()));
            if (linkScale.isChecked() != linkRenderScale) linkScale.setChecked(linkRenderScale);
            if (roll.isChecked() != VRFusionService.invertRoll) roll.setChecked(VRFusionService.invertRoll);
            if (flip.isChecked() != VRFusionService.flipYaw180) flip.setChecked(VRFusionService.flipYaw180);
            if (auto.isChecked() != autoRecenterOnVideo) auto.setChecked(autoRecenterOnVideo);
            installIdentitySharing.setEnabled(VRFusionService.canShareInstallIdentity());
            boolean shareId = VRFusionService.installIdentitySharingEnabled();
            if (installIdentitySharing.isChecked() != shareId) installIdentitySharing.setChecked(shareId);
            setTextIfChanged(camera, getCamModeFullName(camMode));
            camera.setEnabled(hasCameraDestination() && ((remoteDoviP81() == null && !doviP81Active()) || camMode != 0));
            camera.setContentDescription(text(R.string.ui_camera_requested) + ": " + getCamModeFullName(camMode));
            DisplayRefreshTelemetry.DriverDisplayState applied=VRFusionService.freshDriverDisplay();
            int appliedShift = applied==null?Integer.MIN_VALUE:applied.shift;
            setTextIfChanged(shiftStatus, appliedShift == Integer.MIN_VALUE
                    ? text(R.string.ui_driver_pending)
                    : text(R.string.ui_driver_shift, appliedShift));
            int appliedCam = applied==null?-1:applied.cameraMode;
            String status = !hasCameraDestination() ? text(R.string.ui_camera_requires_tracking)
                    : (remoteDoviP81() != null || doviP81Active()) ? text(R.string.ui_camera_dovi)
                    : appliedCam < 0 ? text(R.string.ui_driver_pending)
                    : appliedCam == 0 ? text(R.string.ui_camera_driver_off)
                    : text(applied!=null&&applied.cameraReady ? R.string.ui_camera_driver_ready : R.string.ui_camera_driver_waiting,
                            getCamModeShortName(appliedCam));
            setTextIfChanged(cameraStatus, status);
            applyUpdateButton(updateBtn);
            refreshing = false;
        }

        private boolean adjustmentInputAllowed(View control){
            return !refreshing&&settingsNavigationAllowed()&&control.isEnabled()&&control.isShown()
                    &&control.getGlobalVisibleRect(new android.graphics.Rect());
        }
        private void persistAdjustmentIfCurrent(boolean requested){
            // Focus may already have left during an interrupted drag. Save
            // accepted values only if this exact Activity/panel still owns them.
            if(requested&&activeMainActivity==MainActivity.this&&settingsPanel==this&&settingsDialog==dialog)
                saveDisplaySettings();
        }
        void finishAdjustmentInputs(){
            boolean dirty=false;
            for(AdjustmentRow row:adjustments)dirty|=row.input.finishTouch();
            persistAdjustmentIfCurrent(dirty);
        }
        final class AdjustmentRow {
            final AdjustmentInputSession input=new AdjustmentInputSession();
            final LinearLayout layout;
            final TextView value;
            final SeekBar slider;
            final Button minus, plus;
            final int min, max, step;
            final IntSupplier get;
            final IntConsumer set;
            final String unit,title;
            final boolean signed;
            AdjustmentRow(int id, int min, int max, int step, IntSupplier get, IntConsumer set,
                          String unit, boolean signed) {
                this.min = min; this.max = max; this.step = step; this.get = get; this.set = set;
                this.unit = unit; this.signed = signed; this.title = text(id);
                layout = column();
                layout.setPadding(dp(2), dp(2), dp(2), dp(3));
                LinearLayout header = row();
                TextView name = label(title, 13, UI_TEXT, true);
                addWeighted(header, name, 1);
                value = label("", 13, 0xff94d3ff, true);
                value.setGravity(Gravity.END);
                header.addView(value);
                layout.addView(header);
                LinearLayout adjust = row();
                minus = createStyledButton("-", UI_CARD);
                plus = createStyledButton("+", UI_CARD);
                minus.setContentDescription(text(R.string.ui_decrease, title));
                plus.setContentDescription(text(R.string.ui_increase, title));
                adjust.addView(minus, new LinearLayout.LayoutParams(dp(48), dp(48)));
                slider = new SeekBar(MainActivity.this){
                    @Override public boolean performAccessibilityAction(int action,Bundle args){
                        // Native scroll accessibility steps are range-relative.
                        // Match the existing +/- step, without changing direct
                        // set-progress or other native accessibility actions.
                        if(action==AccessibilityNodeInfo.ACTION_SCROLL_FORWARD||action==AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD)
                            return stepBy(this,action==AccessibilityNodeInfo.ACTION_SCROLL_FORWARD?step:-step);
                        return super.performAccessibilityAction(action,args);
                    }
                };
                slider.setContentDescription(title);
                slider.setMax(max - min);
                slider.setKeyProgressIncrement(step);
                slider.setSaveEnabled(false);
                slider.setPadding(dp(8), 0, dp(8), 0);
                slider.setProgressTintList(ColorStateList.valueOf(0xff6cb8f7));
                slider.setThumbTintList(ColorStateList.valueOf(0xff94d3ff));
                adjust.addView(slider, new LinearLayout.LayoutParams(0, dp(48), 1f));
                adjust.addView(plus, new LinearLayout.LayoutParams(dp(48), dp(48)));
                layout.addView(adjust);
                minus.setOnClickListener(v -> stepBy(minus,-step));
                plus.setOnClickListener(v -> stepBy(plus,step));
                slider.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
                    public void onProgressChanged(SeekBar bar, int progress, boolean fromUser) {
                        if(!fromUser||refreshing)return;
                        if(!adjustmentInputAllowed(slider)){refresh();return;}
                        // Keyboard and accessibility changes have no touch-stop
                        // callback. Persist a changed discrete value immediately.
                        persistAdjustmentIfCurrent(input.changed(change(min + progress)));
                    }
                    public void onStartTrackingTouch(SeekBar bar) {
                        if(adjustmentInputAllowed(slider))input.beginTouch();
                    }
                    public void onStopTrackingTouch(SeekBar bar) {
                        persistAdjustmentIfCurrent(input.finishTouch());
                    }
                });
            }
            private boolean stepBy(View control,int delta){
                if(!adjustmentInputAllowed(control))return false;
                boolean changed=change(get.getAsInt()+delta);
                persistAdjustmentIfCurrent(input.discrete(changed));
                return changed;
            }
            boolean change(int requested) {
                int next = Math.max(min, Math.min(max, requested));
                if (next == get.getAsInt()) return false;
                clearRecipeRollback();set.accept(next);
                applyDisplaySettings();
                return true;
            }
            void refresh() {
                int current = Math.max(min, Math.min(max, get.getAsInt()));
                if (slider.getProgress() != current - min) slider.setProgress(current - min);
                String displayed=(signed && current > 0 ? "+" : "") + current + unit;
                setTextIfChanged(value,displayed);
                if(!TextUtils.equals(value.getContentDescription(),displayed))value.setContentDescription(displayed);
                // Native progress is offset from min and may be announced as a
                // percentage. Report the same real units/value shown in the row.
                if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.R){
                    if(!TextUtils.equals(slider.getStateDescription(),displayed))slider.setStateDescription(displayed);
                }else{
                    String accessible=title+": "+displayed;
                    if(!TextUtils.equals(slider.getContentDescription(),accessible))slider.setContentDescription(accessible);
                }
                minus.setEnabled(current > min);
                plus.setEnabled(current < max);
            }
        }
    }

    private void resetDisplayDefaults() {
        if(settingsPanel!=null)settingsPanel.closeDisplayResetReview();
        clearShade();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        if(settingsPanel!=null)settingsPanel.clearRecipeRollback();
        eyeScale = 1f;
        uiScale = 1f;
        eyeOffsetY = dividerWidth = eyeSepX = 0;
        linkRenderScale = true;
        VRFusionService.invertRoll = false;
        VRFusionService.flipYaw180 = false;
        autoRecenterOnVideo = true;
        selectCamMode(0, true);
        VRFusionService.sendUdpToDriver("SET_IPD_SHIFT 0");
        manualRecenter();
        applyDisplaySettings();
        saveDisplaySettings();
        refreshControlStates();
        showCenteredNotice(text(R.string.settings_reset_notice));
    }

    private void makeCurrentActivity() {
        MainActivity previous = activeMainActivity;
        if (previous != null && previous != this) {
            previous.cancelHeadsetTap();
            if(previous.settingsPanel!=null)previous.settingsPanel.closeDisplayResetReview();
            if(previous.settingsPanel!=null)previous.settingsPanel.finishAdjustmentInputs();
            previous.cancelImuPriorityConsent();
            previous.cancelH2Pairing();
            previous.retireCableTurn();
            previous.clearStillnessDimmer();
            previous.clearVideoOutputNotice();
            if(previous.settingsPanel!=null)previous.settingsPanel.clearPowerDisplayObservation();
            previous.cancelLocalCodecAdvertisement();
            previous.cancelGyroRestDiagnostic();
            previous.cancelLocalProximityDiagnostic();
            previous.clearAlignmentSchematic();
            previous.stopVideoReceiver();
            previous.stopDiscovery();
            previous.setKeepScreenAwake(false);
        }
        activeMainActivity = this;
    }

    @Override
    protected void onStart() {
        super.onStart();
        // Discovery is available while the app is visible, even without tracking.
        // It never starts the tracking service or requests any sensor/mic.
        discoveryVisible = true;
        makeCurrentActivity();
        ensureDiscovery();
    }

    private void ensureDiscovery() {
        if (discoveryVisible && activeMainActivity == this && discoveryResponder == null) {
            discoveryResponder = new ForegroundDiscoveryResponder(this);
            discoveryResponder.start();
        }
    }

    private void stopDiscovery() {
        ForegroundDiscoveryResponder old = discoveryResponder;
        discoveryResponder = null;
        if (old != null) old.close();
    }

    @Override
    protected void onStop() {
        if(settingsPanel!=null)settingsPanel.closeDisplayResetReview();
        cancelHeadsetTap();
        cancelImuPriorityConsent();
        cancelH2Pairing();
        videoResumed=false;
        if(videoWorker!=null)stopVideoReceiver();
        if(settingsPanel!=null){settingsPanel.clearPowerDecoderObservation();settingsPanel.clearPowerDisplayObservation();settingsPanel.clearPlaybackStats();settingsPanel.clearPlaybackRoute();}
        setKeepScreenAwake(false);
        retireCableTurn();
        clearStillnessDimmer();
        resetHudOrbit(HudOrbitPolicy.Reason.RESET_DISALLOWED);
        syncBrightness(false);
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        // Identity consent is local and visible-session-only, never restored.
        VRFusionService.setInstallIdentitySharing(false);
        discoveryVisible = false;
        stopDiscovery();
        super.onStop();
    }

    @Override
    protected void onResume() {
        super.onResume();
        makeCurrentActivity(); // a previous Activity can return from the back stack
        ensureDiscovery(); // handles an overlapping visible Activity returning to the foreground
        videoResumed = true;
        clearStillnessDimmer();
        resetHudOrbit(HudOrbitPolicy.Reason.RESET_REVOKED);
        startVideoReceiver();
        applyDisplaySettings();
        syncBrightness(receivingVideo(SystemClock.elapsedRealtime()));
        reconcileKeepScreenAwake();
        updateStartButton();
        enableImmersiveMode();
        presentUpdateState();
        checkForUpdatesAsync(false);
        if (uiHandler != null) uiHandler.post(this);
    }

    @Override
    public void onWindowFocusChanged(boolean hasWindowFocus) {
        super.onWindowFocusChanged(hasWindowFocus);
        if (!hasWindowFocus) {
            cancelHeadsetTap();
            if(shadeView!=null)shadeView.setVisibility(View.GONE);
            if(settingsDialog==null)clearShade();
            clearVideoOutputNotice(); wakeStillnessDimmer(); resetHudOrbit(HudOrbitPolicy.Reason.RESET_DISALLOWED);
            // Ordinary dialogs/focus changes keep the live receiver. A real
            // noninteractive display revokes it even if the Surface survives.
            if(!readVideoDisplayInteractive()&&activeMainActivity==this)videoScreenChanged(false);
        } else if(activeMainActivity==this) {
            startVideoReceiver();
        }
        reconcileKeepScreenAwake();
    }

    @Override
    protected void onPause() {
        if(settingsPanel!=null)settingsPanel.closeDisplayResetReview();
        cancelHeadsetTap();
        if(settingsPanel!=null)settingsPanel.finishAdjustmentInputs();
        cancelImuPriorityConsent();
        cancelH2Pairing();
        if(settingsPanel!=null){settingsPanel.clearPowerDecoderObservation();settingsPanel.clearPowerDisplayObservation();settingsPanel.clearPlaybackStats();settingsPanel.clearPlaybackRoute();}
        videoResumed = false;
        setKeepScreenAwake(false);
        // Pause retires the transport/decoder generation without changing the
        // remembered video request. Resume starts a fresh worker, not stale output.
        stopVideoReceiver();
        retireCableTurn();
        clearStillnessDimmer();
        resetHudOrbit(HudOrbitPolicy.Reason.RESET_DISALLOWED);
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        super.onPause();
        clearAlignmentSchematic();
        syncBrightness(false);
        cancelVideoRecenter();
        if (uiHandler != null) uiHandler.removeCallbacks(this);
    }

    @Override
    protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putBoolean("video_requested", VIDEO_REQUESTS.wanted());
        if (ipInput != null) {
            String draft = trackingAddressDraft.manualForRecreation(ipInput.getText().toString());
            if (draft != null) state.putString(STATE_MANUAL_PC_DRAFT, draft);
        }
    }

    @Override
    protected void onDestroy() {
        if(settingsPanel!=null)settingsPanel.closeDisplayResetReview();
        cancelHeadsetTap();
        cancelImuPriorityConsent();
        cancelH2Pairing();
        if(settingsPanel!=null){settingsPanel.clearPowerDisplayObservation();settingsPanel.clearPlaybackStats();settingsPanel.clearPlaybackRoute();}
        setKeepScreenAwake(false);
        retireCableTurn();
        clearStillnessDimmer();
        resetHudOrbit(HudOrbitPolicy.Reason.RESET_REVOKED);
        clearVideoOutputNotice();
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        clearAlignmentSchematic();
        discoveryVisible = false;
        stopDiscovery();
        if (activeMainActivity == this) activeMainActivity = null;
        if (cameraDialog != null) {
            try { cameraDialog.dismiss(); } catch (IllegalArgumentException ignored) {}
            cameraDialog = null;
        }
        if (settingsDialog != null) {
            try { settingsDialog.dismiss(); } catch (IllegalArgumentException ignored) {}
            settingsDialog = null;
            settingsPanel = null;
        }
        stopVideoReceiver();
        if (uiHandler != null) uiHandler.removeCallbacksAndMessages(null);
        super.onDestroy();
    }

    public static float getRemoteEyeScale() {
        MainActivity activity = activeMainActivity;
        return activity != null ? activity.eyeScale : 1.0f;
    }
    public static int getRemoteOffsetY() {
        MainActivity activity = activeMainActivity;
        return activity != null ? activity.eyeOffsetY : 0;
    }
    public static float getRemoteUiScale() {
        MainActivity activity = activeMainActivity;
        return activity != null ? activity.uiScale : 1.0f;
    }
    public static int getRemoteDivider() {
        MainActivity activity = activeMainActivity;
        return activity != null ? activity.dividerWidth : 0;
    }
    public static int getRemoteIpdShift() {
        MainActivity activity = activeMainActivity;
        return activity != null ? activity.eyeSepX : 0;
    }
    public static int getRemoteCamMode() {
        return camMode;
    }

    static class SetEyeScaleTask implements Runnable {
        private final MainActivity act;
        private final float scale;
        SetEyeScaleTask(MainActivity act, float scale) { this.act = act; this.scale = scale; }
        @Override
        public void run() {
            if (activeMainActivity != act) return;
            if(act.settingsPanel!=null)act.settingsPanel.clearRecipeRollback();
            act.eyeScale = StereoGeometry.clampPictureScale(scale);
            act.applyDisplaySettings();
            act.saveDisplaySettings();
        }
    }

    static class SetOffsetYTask implements Runnable {
        private final MainActivity act;
        private final int offY;
        SetOffsetYTask(MainActivity act, int offY) { this.act = act; this.offY = offY; }
        @Override
        public void run() {
            if (activeMainActivity != act) return;
            if(act.settingsPanel!=null)act.settingsPanel.clearRecipeRollback();
            act.eyeOffsetY = StereoGeometry.clampVerticalOffset(offY);
            act.applyDisplaySettings();
            act.saveDisplaySettings();
        }
    }

    static class SetUiScaleTask implements Runnable {
        private final MainActivity act;
        private final float ui;
        SetUiScaleTask(MainActivity act, float ui) { this.act = act; this.ui = ui; }
        @Override
        public void run() {
            if (activeMainActivity != act) return;
            if(act.settingsPanel!=null)act.settingsPanel.clearRecipeRollback();
            act.uiScale = StereoGeometry.clampHudScale(ui);
            act.applyDisplaySettings();
            act.saveDisplaySettings();
        }
    }

    static class SetDividerTask implements Runnable {
        private final MainActivity act;
        private final int div;
        SetDividerTask(MainActivity act, int div) { this.act = act; this.div = div; }
        @Override
        public void run() {
            if (activeMainActivity != act) return;
            if(act.settingsPanel!=null)act.settingsPanel.clearRecipeRollback();
            act.dividerWidth = StereoGeometry.clampDivider(div);
            act.applyDisplaySettings();
            act.saveDisplaySettings();
        }
    }

    static class SetIpdShiftTask implements Runnable {
        private final MainActivity act;
        private final int shift;
        SetIpdShiftTask(MainActivity act, int shift) { this.act = act; this.shift = shift; }
        @Override
        public void run() {
            if (activeMainActivity != act) return;
            act.eyeSepX = StereoGeometry.clampEyeShift(shift);
            act.applyDisplaySettings();
            act.saveDisplaySettings();
        }
    }

    static class ToggleHudTask implements Runnable {
        private final MainActivity act;
        ToggleHudTask(MainActivity act) { this.act = act; }
        @Override
        public void run() {
            if (activeMainActivity != act) return;
            act.toggleHud();
        }
    }

    static class ResetDefaultsTask implements Runnable {
        private final MainActivity act;
        ResetDefaultsTask(MainActivity act) { this.act = act; }
        @Override public void run() { if (activeMainActivity == act) act.resetDisplayDefaults(); }
    }

    public static void setRemoteEyeScale(float scale) {
        MainActivity activity = activeMainActivity;
        VRFusionService service = VRFusionService.activeService;
        if (activity != null) {
            activity.runOnUiThread(new SetEyeScaleTask(activity, scale));
        } else if (service != null) {
            try {
                service.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putFloat("eye_scale", StereoGeometry.clampPictureScale(scale)).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteOffsetY(int offY) {
        MainActivity activity = activeMainActivity;
        VRFusionService service = VRFusionService.activeService;
        if (activity != null) {
            activity.runOnUiThread(new SetOffsetYTask(activity, offY));
        } else if (service != null) {
            try {
                service.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putInt("eye_offset_y", StereoGeometry.clampVerticalOffset(offY)).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteUiScale(float ui) {
        MainActivity activity = activeMainActivity;
        VRFusionService service = VRFusionService.activeService;
        if (activity != null) {
            activity.runOnUiThread(new SetUiScaleTask(activity, ui));
        } else if (service != null) {
            try {
                service.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putFloat("ui_scale", StereoGeometry.clampHudScale(ui)).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteDivider(int div) {
        MainActivity activity = activeMainActivity;
        VRFusionService service = VRFusionService.activeService;
        if (activity != null) {
            activity.runOnUiThread(new SetDividerTask(activity, div));
        } else if (service != null) {
            try {
                service.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putInt("divider_width", StereoGeometry.clampDivider(div)).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteIpdShift(int shift) {
        MainActivity activity = activeMainActivity;
        VRFusionService service = VRFusionService.activeService;
        if (activity != null) {
            activity.runOnUiThread(new SetIpdShiftTask(activity, shift));
        } else if (service != null) {
            try {
                service.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putInt("eye_sep_x", StereoGeometry.clampEyeShift(shift)).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteCamMode(final int mode) {
        int requested = Math.max(0, Math.min(4, mode));
        int previous = camMode;
        camMode = requested;
        MainActivity activity = activeMainActivity;
        if (activity != null) activity.runOnUiThread(() -> {
            if (activeMainActivity == activity && camMode == requested) {
                if (requested == 0 && previous == 0) {
                    activity.updateCamButtonState();
                    return;
                }
                activity.selectCamMode(requested, false);
            }
        });
    }

    public static void toggleRemoteCamMode() {
        MainActivity activity = activeMainActivity;
        if (activity != null) activity.runOnUiThread(() -> {
            if (activeMainActivity == activity) activity.cycleCamMode();
        }); else {
            camMode = (camMode + 1) % 5;
            VRFusionService.sendUdpToDriver("SET_CAM_MODE " + camMode);
        }
    }

    public static void toggleRemoteHud() {
        MainActivity activity = activeMainActivity;
        if (activity != null) {
            activity.runOnUiThread(new ToggleHudTask(activity));
        }
    }

    public static void resetToDefaults() {
        MainActivity activity = activeMainActivity;
        if (activity != null) {
            activity.runOnUiThread(new ResetDefaultsTask(activity));
        }
    }

    static VideoSession.VideoPreference videoPreference() { return VIDEO_PREFERENCES.get(); }
    static String getPreferredVideoMime() { return videoPreference().mime; }
    static boolean remoteHdr10PlusRequested() { return videoPreference().hdr10Plus; }
    static DolbyP81Config remoteDoviP81() { return videoPreference().dovi; }
    // TCP read-only observation. A retired or replaced Activity/worker cannot
    // authorize an encoder restart, regardless of its prior IDLE receipt.
    static VideoSession.PeerIdleState videoPeerIdleState(){
        MainActivity activity=activeMainActivity;
        VideoWorker worker=activity==null?null:activity.videoWorker;
        if(worker==null||worker.stopped()||!VIDEO_REQUESTS.wanted()||VIDEO.isQuarantined())
            return VideoSession.PeerIdleState.UNKNOWN;
        VideoSession.PeerIdleState state=worker.peerIdleState();
        return activeMainActivity==activity&&activity.videoWorker==worker&&!worker.stopped()
            &&VIDEO_REQUESTS.wanted()&&!VIDEO.isQuarantined()&&worker.peerIdleState()==state
            ?state:VideoSession.PeerIdleState.UNKNOWN;
    }

    static String decoderActivityStatus(long now) {
        MainActivity activity=activeMainActivity;
        VideoWorker worker=activity==null?null:activity.videoWorker;
        if(worker==null)return "";
        String status=worker.decoderActivityStatus(now);
        return activeMainActivity==activity&&activity.videoWorker==worker&&!worker.stopped()?status:"";
    }
    static boolean doviP81Active() {
        MainActivity activity = activeMainActivity;
        VideoWorker worker = activity == null ? null : activity.videoWorker;
        return worker != null && !worker.stopped() && worker.connectedPeer != 0 && worker.doviDecoderStarted;
    }
    static void setRemoteDoviP81(DolbyP81Config config) {
        VIDEO_PREFERENCES.dolby(config);
        if (config != null) {
            MainActivity activity = activeMainActivity;
            android.content.Context ctx = activity != null ? activity : VRFusionService.activeService;
            if (ctx != null) {
                try {
                    ctx.getSharedPreferences("vr_settings", MODE_PRIVATE).edit()
                            .putString("video_codec", MediaFormat.MIMETYPE_VIDEO_HEVC).apply();
                } catch (Throwable ignored) {}
            }
        }
    }

    public static void setRemoteVideoCodec(final String mime) {
        setRemoteVideoCodec(mime, false);
    }

    public static void setRemoteVideoCodec(final String mime, boolean hdr10Plus) {
        if (mime == null) return;
        // Applies only to a new TCP peer. Never change a live decoder due to a PC preference.
        if (!VideoSession.AVC.equals(mime) && !VideoSession.HEVC.equals(mime)) return;
        if (mime.equals(VIDEO_PREFERENCES.codec(mime, hdr10Plus).mime)) return;
        MainActivity activity = activeMainActivity;
        android.content.Context ctx = activity != null ? activity : VRFusionService.activeService;
        if (ctx != null) {
            try {
                ctx.getSharedPreferences("vr_settings", MODE_PRIVATE).edit().putString("video_codec", mime).apply();
            } catch (Throwable ignored) {}
        }
        // A PC selection is a preference, not proof the encoder changed. Until a new
        // SPS/VPS arrives, keep decoding the existing stream with the existing decoder.
    }

    private String playbackMuteText(PlaybackMute.Snapshot mute){
        return text(mute.local?(mute.remote?R.string.ui_playback_muted_both:R.string.ui_playback_muted_local)
                :mute.remote?R.string.ui_playback_muted_remote:mute.gainPercent==0?R.string.ui_playback_muted_gain:R.string.ui_playback_not_muted);
    }
    public static void setPhoneAudioMute(final boolean mute) {
        PLAYBACK_MUTE.setRemote(mute);
        notifyPlaybackMuteState();
    }
    private static void notifyPlaybackMuteState(){
        // VRFusion's AudioTrack owns gain. No Android system volume, route or mic effect.
        final MainActivity activity=activeMainActivity;
        if(activity!=null)activity.runOnUiThread(() -> {
            if(isAlive(activity)){
                if(activity.settingsPanel!=null)activity.settingsPanel.refreshPlaybackMute();
                else activity.refreshQuickPlayback();
                // Read the current effective state, not a delayed remote command's old parameter.
                activity.showCenteredNotice(activity.playbackMuteText(playbackMuteState()));
            }
        });
    }

    private String currentAppVersionName() {
        try {
            String version = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
            return UpdateChecker.parseSemver(version) != null
                    ? version : UpdateChecker.CURRENT_VERSION_FALLBACK;
        } catch (Throwable ignored) {
            return UpdateChecker.CURRENT_VERSION_FALLBACK;
        }
    }

    private void applyUpdateButton(Button button) {
        if (button == null) return;
        // Expired release metadata revokes install authority, not the live
        // transfer controls. Keep the owned download cancellable until it retires.
        UPDATES.fresh(SystemClock.elapsedRealtime());
        UpdateChecker.UpdateInfo transfer = UPDATES.downloadInfo();
        UpdateChecker.UpdateInfo info = transfer != null ? transfer : UPDATES.info();
        if (info == null) {
            button.setVisibility(View.GONE);
            return;
        }
        int percent=UPDATES.downloadPercent();
        String label=UPDATES.cancelling()?text(R.string.update_cancelling,info.tag):
                percent==100?text(R.string.update_verifying,info.tag):percent>=0?text(R.string.update_downloading_progress,info.tag,percent):
                UPDATES.busy()?text(R.string.update_downloading,info.tag):text(R.string.update_available_button,info.tag);
        button.setEnabled(transfer!=null?!UPDATES.cancelling():!UPDATES.busy());
        setTextIfChanged(button, label);
        button.setContentDescription(label);
        button.setVisibility(View.VISIBLE);
    }

    private void applyAvailableUpdate() {
        applyUpdateButton(updateBtn);
        if (settingsPanel != null) applyUpdateButton(settingsPanel.updateBtn);
    }

    private void presentUpdateState() {
        if (!isAlive(this) || !videoResumed) return;
        UpdateChecker.State.Completion completion = UPDATES.takeCompletion();
        applyAvailableUpdate();
        switch (completion) {
            case NONE: return;
            case CHECK_AVAILABLE: showCenteredNotice(text(R.string.update_check_available)); return;
            case CHECK_CURRENT: showCenteredNotice(text(R.string.update_check_current)); return;
            case CHECK_FAILED: showCenteredNotice(text(R.string.update_check_failed)); return;
            case FAILED: showCenteredNotice(text(R.string.update_download_failed)); return;
            case CANCELLED: showCenteredNotice(text(R.string.update_cancelled)); return;
            case READY: break;
        }
        if (!UpdateApkProvider.available(this)) {
            showCenteredNotice(text(R.string.update_download_failed));
            return;
        }
        if (!UPDATES.fresh(SystemClock.elapsedRealtime())) {
            checkForUpdatesAsync(true);
            return;
        }
        // Completion is consumed: stopping tracking or granting permission later
        // never opens a package installer without another explicit update tap.
        if (updateInstallBlocked(false)) return;
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        try {
            Intent install = new Intent(Intent.ACTION_VIEW);
            install.setDataAndType(UpdateApkProvider.APK_URI, UpdateApkProvider.APK_MIME);
            install.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(install); // regular Android package installer; never install in background
        } catch (RuntimeException ignored) {
            showCenteredNotice(text(R.string.ui_action_failed));
        }
    }

    private void openAvailableUpdate() {
        if (!isAlive(this) || !videoResumed) return;
        if (UPDATES.cancelDownload()) {
            applyAvailableUpdate();
            return; // worker owns its bounded shutdown; no second download yet
        }
        if (UPDATES.busy()) return;
        cancelLocalCodecAdvertisement();
        cancelGyroRestDiagnostic();
        cancelLocalProximityDiagnostic();
        long now = SystemClock.elapsedRealtime();
        if (!UPDATES.fresh(now)) {
            checkForUpdatesAsync(true); // an expired result may never initiate an install
            return;
        }
        UpdateChecker.UpdateInfo info = UPDATES.info();
        if (!info.hasApk()) {
            try { startActivity(new Intent(Intent.ACTION_VIEW, android.net.Uri.parse(info.url))); }
            catch (RuntimeException ignored) { showCenteredNotice(text(R.string.update_open_failed)); }
            return;
        }
        if (updateInstallBlocked(true)) return;
        if (!UPDATES.beginDownload(now)) return;
        applyAvailableUpdate();
        try { startUpdateDownload(getApplicationContext(), info,UPDATES.downloadTicket()); }
        catch (RuntimeException ignored) {
            UPDATES.finishDownload(false);
            presentUpdateState();
        }
    }

    private boolean updateInstallBlocked(boolean userGesture) {
        boolean allowed;
        try {
            allowed = Build.VERSION.SDK_INT < Build.VERSION_CODES.O || getPackageManager().canRequestPackageInstalls();
        } catch (RuntimeException unavailable) {
            allowed = false;
        }
        switch (UpdateChecker.State.installBlock(VRFusionService.trackingBusy(), allowed)) {
            case NONE: return false;
            case TRACKING:
                showCenteredNotice(text(R.string.update_stop_tracking));
                return true;
            case PERMISSION:
                showCenteredNotice(text(R.string.update_allow_install));
                if (userGesture && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    try {
                        startActivity(new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                android.net.Uri.parse("package:" + getPackageName())));
                    } catch (RuntimeException ignored) { showCenteredNotice(text(R.string.ui_action_failed)); }
                }
                return true;
            default: return true;
        }
    }

    private static void postUpdateResult(Runnable result) {
        new Handler(Looper.getMainLooper()).post(() -> {
            result.run();
            MainActivity target = activeMainActivity;
            if (isAlive(target) && target.videoResumed) target.presentUpdateState();
        });
    }

    private static void startUpdateDownload(android.content.Context application,UpdateChecker.UpdateInfo info,UpdateChecker.State.DownloadTicket ticket) {
        if(ticket==null||ticket.source!=info)throw new IllegalStateException("update ticket missing");
        Handler main=new Handler(Looper.getMainLooper());
        Thread thread=new Thread(()->{
            boolean ok=false;
            try{ok=UpdateApkProvider.download(application,info,bytes->main.post(()->{
                if(!UPDATES.reportProgress(ticket,bytes))return;
                MainActivity target=activeMainActivity;if(isAlive(target)&&target.videoResumed)target.applyAvailableUpdate();
            }),ticket.cancellation);}
            finally{final boolean verified=ok;postUpdateResult(()->UPDATES.finishDownload(ticket,verified));}
        },"vrfusion-apk-dl");
        thread.setDaemon(true);
        thread.start();
    }

    private static void startUpdateCheck(String version) {
        Thread thread = new Thread(() -> {
            UpdateChecker.CheckResult result = UpdateChecker.CheckResult.FAILED;
            try { result = UpdateChecker.fetchLatest(version,SystemClock::elapsedRealtimeNanos); }
            finally {
                final UpdateChecker.CheckResult latest = result;
                postUpdateResult(() -> UPDATES.finishCheck(SystemClock.elapsedRealtime(), latest));
            }
        }, "vrfusion-update-check");
        thread.setDaemon(true);
        thread.start();
    }

    private void checkForUpdatesAsync(boolean explicit) {
        if (!UPDATES.beginCheck(SystemClock.elapsedRealtime(), explicit)) {
            applyAvailableUpdate();
            return;
        }
        cancelLocalCodecAdvertisement();
        applyAvailableUpdate();
        if (explicit) showCenteredNotice(text(R.string.update_checking));
        try { startUpdateCheck(currentAppVersionName()); }
        catch (RuntimeException ignored) {
            UPDATES.finishCheck(SystemClock.elapsedRealtime(), UpdateChecker.CheckResult.FAILED);
            presentUpdateState();
        }
    }

    public static void togglePhoneAudioMute() {
        PLAYBACK_MUTE.toggleRemote();notifyPlaybackMuteState();
    }
}
