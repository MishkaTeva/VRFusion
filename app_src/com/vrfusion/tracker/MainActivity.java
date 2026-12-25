package com.vrfusion.tracker;

import android.app.Activity;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.media.MediaFormat;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.Display;
import android.view.Gravity;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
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
import com.vrfusion.tracker.VideoSession.Requests.ButtonAction;

public class MainActivity extends Activity implements SurfaceHolder.Callback, Runnable, View.OnClickListener {
    private static final String TAG = "VRFusionActivity";
    private static final int VIDEO_PORT = 6004;
    private UiStrings uiStrings;

    private String text(int id, Object... args) {
        return uiStrings.get(id, args);
    }
    private String rollLabel() {
        return VRFusionService.invertRoll ? text(R.string.roll_inverted)
                : text(R.string.roll_standard);
    }

    private static int rollColor() {
        return Color.parseColor(VRFusionService.invertRoll ? "#E65100" : "#2E7D32");
    }


    private SurfaceView surfaceView;
    private StereoGeometry.Size videoSize = new StereoGeometry.Size(
            StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
    // Activity and Surface desires are set only on the main looper. Every new worker is
    // also a generation token; the process gate survives overlapping Activity instances.
    private static final VideoSession.Gate VIDEO = new VideoSession.Gate();
    private static final VideoSession.Requests VIDEO_REQUESTS = new VideoSession.Requests();
    static final String EXTRA_VIDEO_STOP = "com.vrfusion.tracker.VIDEO_STOP_TOKEN";
    private SurfaceHolder videoHolder;
    private Surface renderSurface;
    private volatile VideoWorker videoWorker;
    private boolean videoResumed;
    private Runnable pendingVideoRecenter;

    // Dual-eye HUDs
    private TextView leftEyeHud;
    private TextView rightEyeHud;
    private TextView leftEyeStatus;
    private TextView rightEyeStatus;
    private FrameLayout leftEyeOverlay;
    private FrameLayout rightEyeOverlay;
    private LinearLayout leftEyeInfoBox;
    private LinearLayout rightEyeInfoBox;
    private TextView leftCrosshair;
    private TextView rightCrosshair;
    private FrameLayout rootLayout;
    public static volatile MainActivity activeMainActivity = null;

    private EditText ipInput;
    private Button startBtn;
    private ButtonAction startButtonAction;
    private Button centerBtn;
    private Button micBtn;
    private Button hudBtn;
    private Button flipBtn;
    private Button settingsBtn;
    private View centerDivider;
    private boolean isHudVisible = true;
    private boolean isFlippedLandscape = false;
    private LinearLayout bottomBar;
    private LinearLayout stereoContainer;

    // Eye and Display Tuning
    private float eyeScale = 1.0f;
    private float uiScale = 1.0f;
    private int eyeOffsetY = 0;
    private int dividerWidth = 0;
    private int eyeSepX = 0;
    public static volatile int camMode = 0; // 0: OFF, 1: RGB, 2: DEPTH, 3: IR, 4: PIP
    private static volatile String preferredVideoMime = MediaFormat.MIMETYPE_VIDEO_AVC;
    private static volatile boolean preferredHdr10Plus;
    private static volatile DolbyP81Config preferredDoviP81;
    public static volatile boolean phoneAudioMuted = false;
    private Button camBtn = null;
    private boolean autoRecenterOnVideo = true;
    private boolean hasAutoRecenteredOnVideo = false;
    private long lastTapTime = 0;

    // Anti-OLED Burn-in Protection
    private static final int[][] ORBIT_OFFSETS = {
        {0, 0}, {2, 1}, {1, 2}, {-1, 2}, {-2, 0}, {-1, -2}, {1, -2}, {2, -1}
    };
    private int orbitIndex = 0;
    private long lastOrbitShiftTime = 0;
    private long videoActiveStartTime = 0;
    private long hudHideTime = 0;
    private float lastStillYaw = 0, lastStillPitch = 0;
    private long lastMoveTime = 0;
    private boolean isScreenDimmed = false;
    private boolean isBrightness100Set = false;
    private long appStartTime = 0;

    private Handler uiHandler;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        VRFusionService.loadLanguage(this);
        uiStrings = new UiStrings(this);
        String savedMime = getSharedPreferences("vr_settings", MODE_PRIVATE).getString(
                "video_codec", MediaFormat.MIMETYPE_VIDEO_AVC);
        preferredVideoMime = MediaFormat.MIMETYPE_VIDEO_HEVC.equals(savedMime)
                ? MediaFormat.MIMETYPE_VIDEO_HEVC : MediaFormat.MIMETYPE_VIDEO_AVC;
        appStartTime = System.currentTimeMillis();
        hudHideTime = 0; // Always keep HUD and controls visible on startup until video begins!

        // 1. Force strict fixed Landscape (never flips upside down)
        setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);

        // 2. Keep screen ON, Fullscreen, Ignore Display Cutout (camera notch), and Show When Locked
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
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
        buildStereoVRUI();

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

    private void buildStereoVRUI() {
        if (getWindow() != null) {
            getWindow().getDecorView().setBackgroundColor(Color.BLACK);
            getWindow().setBackgroundDrawable(new ColorDrawable(Color.BLACK));
        }

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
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
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop)
                applyDisplaySettings();
        });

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

        // Center Divider (adjustable width to isolate lenses)
        centerDivider = new View(this);
        centerDivider.setBackgroundColor(Color.BLACK);
        LinearLayout.LayoutParams divParams = new LinearLayout.LayoutParams(dividerWidth, ViewGroup.LayoutParams.MATCH_PARENT);
        stereoContainer.addView(centerDivider, divParams);

        // Right Eye (50% width)
        rightEyeOverlay = createEyeView(false);
        LinearLayout.LayoutParams rightParams = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1.0f);
        stereoContainer.addView(rightEyeOverlay, rightParams);

        // 3. Floating Bottom Control Bar (semi-transparent)
        bottomBar = buildBottomControls();
        FrameLayout.LayoutParams barParams = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        barParams.gravity = Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL;
        barParams.bottomMargin = 20;
        root.addView(bottomBar, barParams);

        setContentView(root);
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

        // Modern Glassmorphic Eye HUD Card
        LinearLayout infoBox = new LinearLayout(this);
        infoBox.setOrientation(LinearLayout.VERTICAL);
        infoBox.setPadding(28, 18, 28, 18);

        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.parseColor("#CC0B101B"));
        bg.setCornerRadius(24);
        bg.setStroke(2, Color.parseColor("#4500D2FF"));
        infoBox.setBackground(bg);

        TextView title = new TextView(this);
        title.setText(text(R.string.eye_title, left ? text(R.string.eye_left) : text(R.string.eye_right)));
        title.setTextSize(11);
        title.setTypeface(Typeface.SANS_SERIF, Typeface.BOLD);
        title.setTextColor(Color.parseColor("#38BDF8"));
        infoBox.addView(title);

        TextView status = new TextView(this);
        status.setText(text(R.string.video_waiting));
        status.setTextSize(10);
        status.setTypeface(Typeface.SANS_SERIF, Typeface.BOLD);
        status.setTextColor(Color.parseColor("#FBBF24"));
        status.setPadding(0, 4, 0, 4);
        infoBox.addView(status);

        TextView hud = new TextView(this);
        hud.setText(hudText());
        hud.setTextSize(10);
        hud.setTypeface(Typeface.MONOSPACE);
        hud.setTextColor(Color.parseColor("#E2E8F0"));
        infoBox.addView(hud);

        FrameLayout.LayoutParams infoParams = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        infoParams.gravity = Gravity.TOP | Gravity.CENTER_HORIZONTAL;
        infoParams.topMargin = 30;
        eye.addView(infoBox, infoParams);

        if (left) {
            leftCrosshair = crosshair;
            leftEyeHud = hud;
            leftEyeStatus = status;
            leftEyeInfoBox = infoBox;
        } else {
            rightCrosshair = crosshair;
            rightEyeHud = hud;
            rightEyeStatus = status;
            rightEyeInfoBox = infoBox;
        }

        return eye;
    }

    private LinearLayout buildBottomControls() {
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(18, 12, 18, 12);

        GradientDrawable barBg = new GradientDrawable();
        barBg.setColor(Color.parseColor("#E60D121D"));
        barBg.setCornerRadius(32);
        barBg.setStroke(2, Color.parseColor("#5500D2FF"));
        bar.setBackground(barBg);

        ipInput = new EditText(this);
        ipInput.setText("192.168.31.2");
        ipInput.setTextColor(Color.parseColor("#E2E8F0"));
        ipInput.setTextSize(11);
        ipInput.setPadding(16, 8, 16, 8);
        ipInput.setTypeface(Typeface.MONOSPACE);
        GradientDrawable ipBg = new GradientDrawable();
        ipBg.setColor(Color.parseColor("#1E293B"));
        ipBg.setCornerRadius(16);
        ipInput.setBackground(ipBg);
        bar.addView(ipInput);

        startBtn = createStyledButton("", Color.parseColor("#059669"));
        startBtn.setOnClickListener(this);
        updateStartButton();
        bar.addView(startBtn);

        centerBtn = createStyledButton(text(R.string.button_center), Color.parseColor("#0284C7"));
        centerBtn.setOnClickListener(this);
        bar.addView(centerBtn);

        micBtn = createStyledButton(text(R.string.button_mic), Color.parseColor("#334155"));
        micBtn.setOnClickListener(this);
        bar.addView(micBtn);

        hudBtn = createStyledButton(text(R.string.button_hud), Color.parseColor("#6366F1"));
        hudBtn.setOnClickListener(this);
        bar.addView(hudBtn);

        flipBtn = createStyledButton(text(R.string.button_flip), Color.parseColor("#D97706"));
        flipBtn.setOnClickListener(this);
        bar.addView(flipBtn);

        settingsBtn = createStyledButton(text(R.string.button_lenses), Color.parseColor("#EA580C"));
        settingsBtn.setOnClickListener(this);
        bar.addView(settingsBtn);

        camBtn = createStyledButton(text(R.string.button_camera), Color.parseColor("#0F766E"));
        camBtn.setOnClickListener(this);
        bar.addView(camBtn);

        return bar;
    }

    private Button createStyledButton(String text, int color) {
        Button btn = new Button(this);
        btn.setText(text);
        btn.setTextSize(10);
        btn.setTextColor(Color.WHITE);
        btn.setTypeface(Typeface.SANS_SERIF, Typeface.BOLD);
        btn.setAllCaps(false);
        btn.setPadding(22, 10, 22, 10);

        GradientDrawable gd = new GradientDrawable();
        gd.setColor(color);
        gd.setCornerRadius(22);
        btn.setBackground(gd);

        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.leftMargin = 8;
        btn.setLayoutParams(lp);
        return btn;
    }

    @Override
    public void onClick(View v) {
        hudHideTime = System.currentTimeMillis() + 10000;
        if (v == startBtn) {
            toggleTrackingService();
        } else if (v == centerBtn) {
            VRFusionService.requestRecenter();
            showCenteredNotice(text(R.string.view_recentered));
        } else if (v == micBtn) {
            Intent intent = new Intent(this, VRFusionService.class);
            intent.setAction(VRFusionService.ACTION_TOGGLE_MIC);
            startService(intent);
        } else if (v == hudBtn) {
            toggleHud();
        } else if (v == flipBtn) {
            VRFusionService.flipYaw180 = !VRFusionService.flipYaw180;
            VRFusionService.requestRecenter();
            saveDisplaySettings();
            showCenteredNotice(!VRFusionService.flipYaw180 ? text(R.string.view_standard) : text(R.string.view_flipped));
        } else if (v == settingsBtn) {
            showSettingsDialog();
        } else if (v == camBtn) {
            cycleCamMode();
        }
    }

    public void cycleCamMode() {
        camMode = (camMode + 1) % 5;
        updateCamButtonState();
        showCenteredNotice(text(R.string.camera_notice, getCamModeFullName(camMode)));
        VRFusionService.sendUdpToDriver("SET_CAM_MODE " + camMode);
    }

    public void updateCamButtonState() {
        if (camBtn != null) {
            camBtn.setText(text(R.string.camera_button, getCamModeShortName(camMode)));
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
        hudHideTime = isHudVisible ? (System.currentTimeMillis() + 10000) : 0;
        setHudVisibility(isHudVisible);
        enableImmersiveMode();
    }

    private void toggleTrackingService() {
        if (activeMainActivity != this) return;
        ButtonAction action = VIDEO_REQUESTS.clickAction(startButtonAction, VRFusionService.isServiceActive);
        if (action == null) {
            updateStartButton();
            return;
        }

        Intent intent = new Intent(this, VRFusionService.class);
        if (action == ButtonAction.STOP) {
            intent.setAction(VRFusionService.ACTION_STOP);
            long token = VIDEO_REQUESTS.manualStop();
            intent.putExtra(EXTRA_VIDEO_STOP, token);
            updateStartButton();
            stopVideoReceiver();
            if (!dispatchTrackingIntent(intent)) videoStopHandled(token);
        } else {
            intent.setAction(VRFusionService.ACTION_START);
            intent.putExtra(VRFusionService.EXTRA_IP, ipInput.getText().toString().trim());
            if (dispatchTrackingIntent(intent) && VIDEO_REQUESTS.acceptedStart()) startVideoReceiver();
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

    private void updateStartButton() {
        if (startBtn == null) return;
        startButtonAction = VIDEO_REQUESTS.buttonAction(VRFusionService.isServiceActive);
        startBtn.setEnabled(startButtonAction != ButtonAction.STOPPING);
        switch (startButtonAction) {
            case STOPPING: startBtn.setText(text(R.string.status_stopping)); break;
            case STOP: startBtn.setText(text(R.string.status_stop)); break;
            case START: startBtn.setText(text(R.string.status_start)); break;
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
        enableImmersiveMode();

        long now = System.currentTimeMillis();
        boolean hasVideo = receivingVideo(now);
        if (hasVideo && autoRecenterOnVideo && !hasAutoRecenteredOnVideo && pendingVideoRecenter == null) {
            final VideoWorker session = videoWorker;
            final long peer = session.connectedPeer;
            pendingVideoRecenter = () -> {
                pendingVideoRecenter = null;
                if (!currentVideo(session) || peer == 0 || peer != session.connectedPeer ||
                        !receivingVideo(System.currentTimeMillis()) || !autoRecenterOnVideo) return;
                hasAutoRecenteredOnVideo = true;
                VRFusionService.requestRecenter();
                showCenteredNotice(text(R.string.view_auto_recentered));
            };
            uiHandler.postDelayed(pendingVideoRecenter, 1500);
        }

        // 1. Anti-OLED Pixel Orbiting: Shift static HUD by +/- 2 pixels every 25 seconds
        if (now - lastOrbitShiftTime > 25000) {
            orbitIndex = (orbitIndex + 1) % ORBIT_OFFSETS.length;
            if (stereoContainer != null) {
                stereoContainer.setTranslationX(ORBIT_OFFSETS[orbitIndex][0]);
                stereoContainer.setTranslationY(ORBIT_OFFSETS[orbitIndex][1]);
            }
            lastOrbitShiftTime = now;
        }

        // 2. Anti-OLED Auto-Hide HUD & 100% Brightness on active video
        if (hasVideo) {
            if (!isBrightness100Set) {
                isBrightness100Set = true;
                setScreenBrightness(1.0f); // 100% brightness on video connection!
            }
            if (videoActiveStartTime == 0) {
                videoActiveStartTime = now;
                hudHideTime = now + 2500; // Auto-hide HUD 2.5 seconds after video begins
            }
        } else {
            isBrightness100Set = false;
            videoActiveStartTime = 0;
        }

        // Auto-hide only when video is actively streaming and timer has expired
        if (hasVideo && hudHideTime > 0 && now >= hudHideTime) {
            hudHideTime = 0;
            setHudVisibility(false);
        }

        // 3. Anti-OLED Stillness Dimmer (headset put on table)
        float dyaw = Math.abs(VRFusionService.yawDeg - lastStillYaw);
        float dpitch = Math.abs(VRFusionService.pitchDeg - lastStillPitch);
        if (dyaw > 1.0f || dpitch > 1.0f) {
            lastStillYaw = VRFusionService.yawDeg;
            lastStillPitch = VRFusionService.pitchDeg;
            lastMoveTime = now;
            if (isScreenDimmed) {
                isScreenDimmed = false;
                setScreenDim(false);
            }
        } else {
            if (!isScreenDimmed && lastMoveTime > 0 && (now - lastMoveTime > 45000)) {
                isScreenDimmed = true;
                setScreenDim(true);
            }
        }

        String hudText = hudText();

        if (leftEyeHud != null) leftEyeHud.setText(hudText);
        if (rightEyeHud != null) rightEyeHud.setText(hudText);

        updateVideoStatus(hasVideo);

        updateStartButton();
    }

    private void setScreenBrightness(float brightness) {
        try {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.screenBrightness = brightness;
            getWindow().setAttributes(lp);
        } catch (Throwable ignored) {}
    }

    private void setScreenDim(boolean dim) {
        setScreenBrightness(dim ? 0.02f : (isBrightness100Set ? 1.0f : WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE));
    }

    private void setHudVisibility(boolean visible) {
        isHudVisible = visible;
        if (stereoContainer != null) stereoContainer.setVisibility(visible ? View.VISIBLE : View.GONE);
        if (bottomBar != null) bottomBar.setVisibility(visible ? View.VISIBLE : View.GONE);
    }

    @Override
    public boolean onTouchEvent(android.view.MotionEvent event) {
        if (event.getAction() == android.view.MotionEvent.ACTION_DOWN) {
            if (isScreenDimmed) {
                isScreenDimmed = false;
                setScreenDim(false);
            }
            setScreenBrightness(1.0f);

            long now = System.currentTimeMillis();
            if (now - lastTapTime < 350) {
                VRFusionService.requestRecenter();
                showCenteredNotice(text(R.string.view_recentered));
                lastTapTime = 0;
                enableImmersiveMode();
                return true;
            }
            lastTapTime = now;

            // If click landed on bottomBar, let the buttons handle it directly
            if (bottomBar != null && bottomBar.getVisibility() == View.VISIBLE) {
                int[] loc = new int[2];
                bottomBar.getLocationOnScreen(loc);
                float x = event.getRawX();
                float y = event.getRawY();
                if (x >= loc[0] && x <= (loc[0] + bottomBar.getWidth()) &&
                    y >= loc[1] && y <= (loc[1] + bottomBar.getHeight())) {
                    return super.onTouchEvent(event);
                }
            }

            toggleHud();
            enableImmersiveMode();
            return true;
        }
        return super.onTouchEvent(event);
    }

    // ── SurfaceHolder & MediaCodec Low-Latency H.264 Decoder ────────────────
    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        if (holder != surfaceView.getHolder()) return;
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
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {}

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        if (holder != videoHolder) return;
        videoHolder = null;
        renderSurface = null;
        stopVideoReceiver(); // Surface loss is not a request to stop IMU tracking.
    }

    private void startVideoReceiver() {
        if (activeMainActivity != this || !videoResumed || !VIDEO_REQUESTS.wanted() || renderSurface == null ||
                !renderSurface.isValid() || (videoWorker != null && !videoWorker.stopped())) return;
        // Retain the last negotiated geometry across Surface loss/resume. A later
        // output-format event updates it if the incoming peer changes resolution.
        videoWorker = new VideoWorker(this, renderSurface, VIDEO_PORT, preferredVideoMime);
        VIDEO.start(videoWorker);
    }

    private void stopVideoReceiver() {
        VideoWorker old = videoWorker;
        videoWorker = null;
        if (old != null) VIDEO.stop(old);
        cancelVideoRecenter();
    }

    private void cancelVideoRecenter() {
        if (pendingVideoRecenter != null) uiHandler.removeCallbacks(pendingVideoRecenter);
        pendingVideoRecenter = null;
    }

    private boolean currentVideo(VideoWorker session) {
        return activeMainActivity == this && videoResumed && videoWorker == session && session != null && !session.stopped();
    }

    // Both Activity input and Service.onStartCommand run on the Android main looper.
    static void videoStopHandled(long token) {
        VIDEO_REQUESTS.stopHandled(token);
        if (activeMainActivity != null) activeMainActivity.updateStartButton();
    }

    static void explicitVideoStart() {
        boolean accepted = VIDEO_REQUESTS.acceptedStart();
        if (activeMainActivity != null) {
            if (accepted) activeMainActivity.startVideoReceiver();
            activeMainActivity.updateStartButton();
        }
    }

    private String hudText() {
        return text(R.string.telemetry_hud, (int) VRFusionService.yawDeg, (int) VRFusionService.pitchDeg,
                (int) VRFusionService.rollDeg, VRFusionService.batteryPercent, VRFusionService.activePackets);
    }

    private boolean receivingVideo(long now) {
        VideoWorker session = videoWorker;
        return currentVideo(session) && session.connectedPeer != 0 &&
                session.lastPacketTime != 0 && now - session.lastPacketTime < 1500;
    }

    void videoFormatChanged(VideoWorker session, StereoGeometry.Size size) {
        runOnUiThread(() -> {
            if (!currentVideo(session)) return;
            if (videoSize.width == size.width && videoSize.height == size.height) return;
            videoSize = size;
            applyDisplaySettings();
        });
    }

    void videoCodecChanged(VideoWorker session, String mime) {
        runOnUiThread(() -> {
            if (!currentVideo(session) || !mime.equals(session.mime())) return;
            String label = MediaFormat.MIMETYPE_VIDEO_HEVC.equals(mime) ? text(R.string.codec_hevc_long) : text(R.string.codec_avc);
            showCenteredNotice(text(R.string.codec_notice, label));
        });
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_VOLUME_UP || keyCode == KeyEvent.KEYCODE_VOLUME_DOWN) {
            VRFusionService.requestRecenter();
            showCenteredNotice(text(R.string.view_recentered));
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
            if (activity.leftEyeStatus != null) {
                activity.leftEyeStatus.setText(activity.text(R.string.notice_success, text));
                activity.leftEyeStatus.setTextColor(Color.parseColor("#00E676"));
            }
            if (activity.rightEyeStatus != null) {
                activity.rightEyeStatus.setText(activity.text(R.string.notice_success, text));
                activity.rightEyeStatus.setTextColor(Color.parseColor("#00E676"));
            }
            if (activity.uiHandler != null) {
                activity.uiHandler.postDelayed(new ResetStatusTask(activity), 2500);
            }
        }
    }

    private String dividerLabel() {
        return dividerWidth == 0 ? text(R.string.divider_off)
                : text(R.string.divider_value, dividerWidth);
    }

    private String autoRecenterLabel() {
        return autoRecenterOnVideo ? text(R.string.auto_recenter_on)
                : text(R.string.auto_recenter_off);
    }

    private void updateVideoStatus(boolean receiving) {
        String mime = videoWorker != null ? videoWorker.mime() : null;
        String status = receiving
                ? text(R.string.video_receiving)
                : text(R.string.video_waiting);
        if (receiving && mime != null) {
            status = text(R.string.video_status_codec, status, MediaFormat.MIMETYPE_VIDEO_HEVC.equals(mime)
                    ? text(R.string.codec_hevc) : text(R.string.codec_avc));
        }
        int color = Color.parseColor(receiving ? "#00E676" : "#FFB800");
        if (leftEyeStatus != null) {
            leftEyeStatus.setText(status);
            leftEyeStatus.setTextColor(color);
        }
        if (rightEyeStatus != null) {
            rightEyeStatus.setText(status);
            rightEyeStatus.setTextColor(color);
        }
    }

    static class ResetStatusTask implements Runnable {
        private final MainActivity activity;
        private final VideoWorker session;
        ResetStatusTask(MainActivity activity) { this.activity = activity; session = activity.videoWorker; }
        @Override
        public void run() {
            if (activeMainActivity == activity && activity.videoResumed && activity.videoWorker == session)
                activity.updateVideoStatus(activity.receivingVideo(System.currentTimeMillis()));
        }
    }

    private void loadDisplaySettings() {
        try {
            SharedPreferences prefs = getSharedPreferences("vr_settings", MODE_PRIVATE);
            eyeScale = prefs.getFloat("eye_scale", 1.0f);
            uiScale = prefs.getFloat("ui_scale", 1.0f);
            eyeOffsetY = prefs.getInt("eye_offset_y", 0);
            dividerWidth = prefs.getInt("divider_width", 0);
            eyeSepX = prefs.getInt("eye_sep_x", 0);
            VRFusionService.invertRoll = prefs.getBoolean("invert_roll", false);
            autoRecenterOnVideo = prefs.getBoolean("auto_recenter_video", true);
            applyDisplaySettings();
        } catch (Throwable ignored) {}
    }

    private void saveDisplaySettings() {
        try {
            SharedPreferences prefs = getSharedPreferences("vr_settings", MODE_PRIVATE);
            prefs.edit()
                .putFloat("eye_scale", eyeScale)
                .putFloat("ui_scale", uiScale)
                .putInt("eye_offset_y", eyeOffsetY)
                .putInt("divider_width", dividerWidth)
                .putInt("eye_sep_x", eyeSepX)
                .putBoolean("invert_roll", VRFusionService.invertRoll)
                .putBoolean("auto_recenter_video", autoRecenterOnVideo)
                .apply();
        } catch (Throwable ignored) {}
    }

    private void applyDisplaySettings() {
        int screenW = rootLayout != null ? rootLayout.getWidth() : 0;
        int screenH = rootLayout != null ? rootLayout.getHeight() : 0;
        StereoGeometry.Size fitted = StereoGeometry.fit(screenW, screenH, videoSize.width, videoSize.height);
        if (surfaceView != null) {
            if (fitted.width > 0 && fitted.height > 0) {
                FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) surfaceView.getLayoutParams();
                if (lp.width != fitted.width || lp.height != fitted.height) {
                    lp.width = fitted.width;
                    lp.height = fitted.height;
                    surfaceView.setLayoutParams(lp);
                }
            }
            // User zoom is uniform, relative to the aspect-fitted frame.
            surfaceView.setScaleX(eyeScale);
            surfaceView.setScaleY(eyeScale);
            surfaceView.setTranslationY(eyeOffsetY);
        }
        if (bottomBar != null) {
            bottomBar.setPivotX(bottomBar.getWidth() / 2.0f);
            bottomBar.setPivotY(bottomBar.getHeight());
            bottomBar.setScaleX(uiScale);
            bottomBar.setScaleY(uiScale);
        }
        if (centerDivider != null) {
            if (dividerWidth <= 0) {
                if (centerDivider.getVisibility() != View.GONE) {
                    centerDivider.setVisibility(View.GONE);
                }
            } else {
                if (centerDivider.getVisibility() != View.VISIBLE) {
                    centerDivider.setVisibility(View.VISIBLE);
                    centerDivider.setBackgroundColor(Color.BLACK);
                }
                LinearLayout.LayoutParams lp = (LinearLayout.LayoutParams) centerDivider.getLayoutParams();
                if (lp != null && lp.width != dividerWidth) {
                    lp.width = dividerWidth;
                    centerDivider.setLayoutParams(lp);
                }
            }
        }

        if (fitted.width <= 0 || fitted.height <= 0) return; // root layout callback will finish setup
        // The driver applies IPD shift in source pixels; transform it with the same
        // fit and zoom as the image so reticles stay over the shifted stereo content.
        float panelEyeShift = StereoGeometry.sourceOffsetToPanel(eyeSepX, videoSize.width, fitted.width, eyeScale);
        float leftEyeVideoCenterX = StereoGeometry.eyeCenterX(screenW, fitted.width, eyeScale, true) - panelEyeShift;
        float rightEyeVideoCenterX = StereoGeometry.eyeCenterX(screenW, fitted.width, eyeScale, false) + panelEyeShift;

        // Compute from the requested divider immediately, rather than stale measured children.
        int available = screenW - Math.max(0, Math.min(screenW, dividerWidth));
        int leftW = available / 2;
        int rightW = available - leftW;

        float leftOverlayCenterX = leftW * 0.5f;
        float rightOverlayCenterX = (screenW - rightW) + rightW * 0.5f;

        float leftShiftX = leftEyeVideoCenterX - leftOverlayCenterX;
        float rightShiftX = rightEyeVideoCenterX - rightOverlayCenterX;

        if (leftCrosshair != null) {
            leftCrosshair.setTranslationX(leftShiftX);
            leftCrosshair.setTranslationY(eyeOffsetY);
            leftCrosshair.setScaleX(1.0f);
            leftCrosshair.setScaleY(1.0f);
        }
        if (rightCrosshair != null) {
            rightCrosshair.setTranslationX(rightShiftX);
            rightCrosshair.setTranslationY(eyeOffsetY);
            rightCrosshair.setScaleX(1.0f);
            rightCrosshair.setScaleY(1.0f);
        }

        if (leftEyeInfoBox != null) {
            leftEyeInfoBox.setTranslationX(leftShiftX);
            leftEyeInfoBox.setPivotX(leftEyeInfoBox.getWidth() / 2.0f);
            leftEyeInfoBox.setPivotY(0.0f);
            leftEyeInfoBox.setScaleX(uiScale);
            leftEyeInfoBox.setScaleY(uiScale);
        }
        if (rightEyeInfoBox != null) {
            rightEyeInfoBox.setTranslationX(rightShiftX);
            rightEyeInfoBox.setPivotX(rightEyeInfoBox.getWidth() / 2.0f);
            rightEyeInfoBox.setPivotY(0.0f);
            rightEyeInfoBox.setScaleX(uiScale);
            rightEyeInfoBox.setScaleY(uiScale);
        }
    }

    private void showSettingsDialog() {
        AlertDialog.Builder builder = new AlertDialog.Builder(this);
        final ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        layout.setPadding(36, 26, 36, 26);

        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.parseColor("#F50B101B"));
        bg.setCornerRadius(28);
        bg.setStroke(2, Color.parseColor("#6600D2FF"));
        layout.setBackground(bg);

        TextView title = new TextView(this);
        title.setText(text(R.string.settings_title));
        title.setTextColor(Color.parseColor("#38BDF8"));
        title.setTextSize(14);
        title.setTypeface(Typeface.SANS_SERIF, Typeface.BOLD);
        title.setGravity(Gravity.CENTER);
        title.setPadding(0, 0, 0, 14);
        layout.addView(title);

        // 1. Scale Row
        TextView scaleLabel = new TextView(this);
        scaleLabel.setTextColor(Color.WHITE);
        scaleLabel.setTextSize(11);
        scaleLabel.setTypeface(Typeface.MONOSPACE);
        scaleLabel.setText(text(R.string.display_scale, Math.round(eyeScale * 100)));
        layout.addView(scaleLabel);

        LinearLayout scaleRow = new LinearLayout(this);
        scaleRow.setOrientation(LinearLayout.HORIZONTAL);
        scaleRow.setPadding(0, 4, 0, 10);

        Button btnScaleMinus = createStyledButton(text(R.string.scale_minus), Color.parseColor("#37474F"));
        Button btnScalePlus = createStyledButton(text(R.string.scale_plus), Color.parseColor("#37474F"));
        scaleRow.addView(btnScaleMinus);
        scaleRow.addView(btnScalePlus);
        layout.addView(scaleRow);

        // 2. UI Scale Row (Interface size)
        TextView uiLabel = new TextView(this);
        uiLabel.setTextColor(Color.WHITE);
        uiLabel.setTextSize(11);
        uiLabel.setTypeface(Typeface.MONOSPACE);
        uiLabel.setText(text(R.string.hud_scale, Math.round(uiScale * 100)));
        layout.addView(uiLabel);

        LinearLayout uiRow = new LinearLayout(this);
        uiRow.setOrientation(LinearLayout.HORIZONTAL);
        uiRow.setPadding(0, 4, 0, 10);

        Button btnUiMinus = createStyledButton(text(R.string.hud_minus), Color.parseColor("#37474F"));
        Button btnUiPlus = createStyledButton(text(R.string.hud_plus), Color.parseColor("#37474F"));
        uiRow.addView(btnUiMinus);
        uiRow.addView(btnUiPlus);
        layout.addView(uiRow);

        // 3. Vertical Offset (Y)
        TextView yLabel = new TextView(this);
        yLabel.setTextColor(Color.WHITE);
        yLabel.setTextSize(11);
        yLabel.setTypeface(Typeface.MONOSPACE);
        yLabel.setText(text(R.string.offset_y, eyeOffsetY));
        layout.addView(yLabel);

        LinearLayout yRow = new LinearLayout(this);
        yRow.setOrientation(LinearLayout.HORIZONTAL);
        yRow.setPadding(0, 4, 0, 10);

        Button btnYUp = createStyledButton(text(R.string.offset_up), Color.parseColor("#37474F"));
        Button btnYDown = createStyledButton(text(R.string.offset_down), Color.parseColor("#37474F"));
        yRow.addView(btnYUp);
        yRow.addView(btnYDown);
        layout.addView(yRow);

        // 4. IPD Separation (True Eye Optical Center Distance)
        TextView ipdLabel = new TextView(this);
        ipdLabel.setTextColor(Color.WHITE);
        ipdLabel.setTextSize(11);
        ipdLabel.setTypeface(Typeface.MONOSPACE);
        float currentIpdMm = 63.0f + (eyeSepX / 12.0f);
        ipdLabel.setText(text(R.string.ipd_value, currentIpdMm, eyeSepX));
        layout.addView(ipdLabel);

        LinearLayout ipdRow = new LinearLayout(this);
        ipdRow.setOrientation(LinearLayout.HORIZONTAL);
        ipdRow.setPadding(0, 4, 0, 10);

        Button btnIpdMinus = createStyledButton(text(R.string.ipd_minus), Color.parseColor("#37474F"));
        Button btnIpdPlus = createStyledButton(text(R.string.ipd_plus), Color.parseColor("#37474F"));
        ipdRow.addView(btnIpdMinus);
        ipdRow.addView(btnIpdPlus);
        layout.addView(ipdRow);

        // 5. Divider Width (Center Barrier Line)
        TextView divLabel = new TextView(this);
        divLabel.setTextColor(Color.WHITE);
        divLabel.setTextSize(11);
        divLabel.setTypeface(Typeface.MONOSPACE);
        divLabel.setText(dividerLabel());
        layout.addView(divLabel);

        LinearLayout divRow = new LinearLayout(this);
        divRow.setOrientation(LinearLayout.HORIZONTAL);
        divRow.setPadding(0, 4, 0, 10);

        Button btnDivMinus = createStyledButton(text(R.string.divider_minus), Color.parseColor("#37474F"));
        Button btnDivPlus = createStyledButton(text(R.string.divider_plus), Color.parseColor("#37474F"));
        divRow.addView(btnDivMinus);
        divRow.addView(btnDivPlus);
        layout.addView(divRow);

        // 6. Kinect Camera Mode
        Button btnCamMode = createStyledButton(text(R.string.camera_settings, getCamModeShortName(camMode)), Color.parseColor("#00838F"));
        LinearLayout.LayoutParams camLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        camLp.topMargin = 4;
        camLp.bottomMargin = 8;
        btnCamMode.setLayoutParams(camLp);
        layout.addView(btnCamMode);

        // 7. Roll Inversion
        Button btnRoll = createStyledButton(rollLabel(), rollColor());
        LinearLayout.LayoutParams rollLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rollLp.topMargin = 4;
        rollLp.bottomMargin = 8;
        btnRoll.setLayoutParams(rollLp);
        layout.addView(btnRoll);

        // 8. Auto-Recenter on Video Start Toggle
        Button btnAutoRecenter = createStyledButton(autoRecenterLabel(),
                autoRecenterOnVideo ? Color.parseColor("#0288D1") : Color.parseColor("#546E7A"));
        LinearLayout.LayoutParams autoLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        autoLp.bottomMargin = 14;
        btnAutoRecenter.setLayoutParams(autoLp);
        layout.addView(btnAutoRecenter);

        // 9. Action buttons: Recenter Now, Reset, Close
        LinearLayout actRow = new LinearLayout(this);
        actRow.setOrientation(LinearLayout.HORIZONTAL);
        actRow.setGravity(Gravity.CENTER);

        Button btnRecenterNow = createStyledButton(text(R.string.settings_center), Color.parseColor("#00B0FF"));
        Button btnReset = createStyledButton(text(R.string.settings_reset), Color.parseColor("#D32F2F"));
        Button btnClose = createStyledButton(text(R.string.settings_close), Color.parseColor("#455A64"));

        actRow.addView(btnRecenterNow);
        actRow.addView(btnReset);
        actRow.addView(btnClose);
        layout.addView(actRow);

        scroll.addView(layout);
        builder.setView(scroll);

        final AlertDialog dialog = builder.create();
        if (dialog.getWindow() != null) {
            dialog.getWindow().setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
        }

        new SettingsDialogController(this, dialog, scroll, scaleLabel, uiLabel, yLabel, ipdLabel, divLabel,
                btnRoll, btnAutoRecenter, btnCamMode, btnScaleMinus, btnScalePlus,
                btnUiMinus, btnUiPlus, btnYUp, btnYDown, btnIpdMinus, btnIpdPlus,
                btnDivMinus, btnDivPlus, btnRecenterNow, btnReset, btnClose);

        dialog.show();
        updateDialogSize(dialog, scroll);
    }

    public void updateDialogSize(AlertDialog dialog, View scroll) {
        if (dialog == null || dialog.getWindow() == null) return;
        int screenW = getResources().getDisplayMetrics().widthPixels;
        int screenH = getResources().getDisplayMetrics().heightPixels;
        int targetW = Math.min((int)(screenW * 0.72f), 1450);
        int targetH = Math.min((int)(screenH * 0.88f), 940);
        dialog.getWindow().setLayout(targetW, targetH);
        if (scroll != null) {
            scroll.setScaleX(1.0f);
            scroll.setScaleY(1.0f);
        }
    }

    static class SettingsDialogController implements View.OnClickListener {
        final MainActivity act;
        final AlertDialog dialog;
        final ScrollView scroll;
        final TextView scaleLabel;
        final TextView uiLabel;
        final TextView yLabel;
        final TextView ipdLabel;
        final TextView divLabel;
        final Button btnRoll;
        final Button btnAutoRecenter;
        final Button btnCamMode;
        final Button btnScaleMinus;
        final Button btnScalePlus;
        final Button btnUiMinus;
        final Button btnUiPlus;
        final Button btnYUp;
        final Button btnYDown;
        final Button btnIpdMinus;
        final Button btnIpdPlus;
        final Button btnDivMinus;
        final Button btnDivPlus;
        final Button btnRecenterNow;
        final Button btnReset;
        final Button btnClose;

        SettingsDialogController(MainActivity act, AlertDialog dialog, ScrollView scroll,
                                 TextView scaleLabel, TextView uiLabel, TextView yLabel, TextView ipdLabel, TextView divLabel,
                                 Button btnRoll, Button btnAutoRecenter, Button btnCamMode,
                                 Button btnScaleMinus, Button btnScalePlus,
                                 Button btnUiMinus, Button btnUiPlus,
                                 Button btnYUp, Button btnYDown,
                                 Button btnIpdMinus, Button btnIpdPlus,
                                 Button btnDivMinus, Button btnDivPlus,
                                 Button btnRecenterNow, Button btnReset, Button btnClose) {
            this.act = act;
            this.dialog = dialog;
            this.scroll = scroll;
            this.scaleLabel = scaleLabel;
            this.uiLabel = uiLabel;
            this.yLabel = yLabel;
            this.ipdLabel = ipdLabel;
            this.divLabel = divLabel;
            this.btnRoll = btnRoll;
            this.btnAutoRecenter = btnAutoRecenter;
            this.btnCamMode = btnCamMode;
            this.btnScaleMinus = btnScaleMinus;
            this.btnScalePlus = btnScalePlus;
            this.btnUiMinus = btnUiMinus;
            this.btnUiPlus = btnUiPlus;
            this.btnYUp = btnYUp;
            this.btnYDown = btnYDown;
            this.btnIpdMinus = btnIpdMinus;
            this.btnIpdPlus = btnIpdPlus;
            this.btnDivMinus = btnDivMinus;
            this.btnDivPlus = btnDivPlus;
            this.btnRecenterNow = btnRecenterNow;
            this.btnReset = btnReset;
            this.btnClose = btnClose;

            btnScaleMinus.setOnClickListener(this);
            btnScalePlus.setOnClickListener(this);
            btnUiMinus.setOnClickListener(this);
            btnUiPlus.setOnClickListener(this);
            btnYUp.setOnClickListener(this);
            btnYDown.setOnClickListener(this);
            btnIpdMinus.setOnClickListener(this);
            btnIpdPlus.setOnClickListener(this);
            btnDivMinus.setOnClickListener(this);
            btnDivPlus.setOnClickListener(this);
            btnCamMode.setOnClickListener(this);
            btnRoll.setOnClickListener(this);
            btnAutoRecenter.setOnClickListener(this);
            btnRecenterNow.setOnClickListener(this);
            btnReset.setOnClickListener(this);
            btnClose.setOnClickListener(this);
        }

        @Override
        public void onClick(View v) {
            if (v == btnScaleMinus) {
                act.eyeScale = Math.max(0.70f, Math.round((act.eyeScale - 0.05f) * 100.0f) / 100.0f);
                scaleLabel.setText(act.text(R.string.display_scale, Math.round(act.eyeScale * 100)));
                act.applyDisplaySettings();
                act.saveDisplaySettings();
            } else if (v == btnScalePlus) {
                act.eyeScale = Math.min(1.50f, Math.round((act.eyeScale + 0.05f) * 100.0f) / 100.0f);
                scaleLabel.setText(act.text(R.string.display_scale, Math.round(act.eyeScale * 100)));
                act.applyDisplaySettings();
                act.saveDisplaySettings();
            } else if (v == btnUiMinus) {
                act.uiScale = Math.max(0.60f, Math.round((act.uiScale - 0.10f) * 100.0f) / 100.0f);
                uiLabel.setText(act.text(R.string.hud_scale, Math.round(act.uiScale * 100)));
                act.updateDialogSize(dialog, scroll);
                act.applyDisplaySettings();
                act.saveDisplaySettings();
            } else if (v == btnUiPlus) {
                act.uiScale = Math.min(1.60f, Math.round((act.uiScale + 0.10f) * 100.0f) / 100.0f);
                uiLabel.setText(act.text(R.string.hud_scale, Math.round(act.uiScale * 100)));
                act.updateDialogSize(dialog, scroll);
                act.applyDisplaySettings();
                act.saveDisplaySettings();
            } else if (v == btnYUp) {
                act.eyeOffsetY = Math.max(-300, act.eyeOffsetY - 10);
                yLabel.setText(act.text(R.string.offset_y, act.eyeOffsetY));
                act.applyDisplaySettings();
                act.saveDisplaySettings();
            } else if (v == btnYDown) {
                act.eyeOffsetY = Math.min(300, act.eyeOffsetY + 10);
                yLabel.setText(act.text(R.string.offset_y, act.eyeOffsetY));
                act.applyDisplaySettings();
                act.saveDisplaySettings();
            } else if (v == btnIpdMinus) {
                act.eyeSepX = Math.max(-100, act.eyeSepX - 6);
                float ipdMm = 63.0f + (act.eyeSepX / 12.0f);
                ipdLabel.setText(act.text(R.string.ipd_value, ipdMm, act.eyeSepX));
                act.applyDisplaySettings();
                act.saveDisplaySettings();
                VRFusionService.sendUdpToDriver("SET_IPD_SHIFT " + act.eyeSepX);
            } else if (v == btnIpdPlus) {
                act.eyeSepX = Math.min(100, act.eyeSepX + 6);
                float ipdMm = 63.0f + (act.eyeSepX / 12.0f);
                ipdLabel.setText(act.text(R.string.ipd_value, ipdMm, act.eyeSepX));
                act.applyDisplaySettings();
                act.saveDisplaySettings();
                VRFusionService.sendUdpToDriver("SET_IPD_SHIFT " + act.eyeSepX);
            } else if (v == btnDivMinus) {
                act.dividerWidth = Math.max(0, act.dividerWidth - 2);
                divLabel.setText(act.dividerLabel());
                act.applyDisplaySettings();
                act.saveDisplaySettings();
            } else if (v == btnDivPlus) {
                act.dividerWidth = Math.min(100, act.dividerWidth + 2);
                divLabel.setText(act.dividerLabel());
                act.applyDisplaySettings();
                act.saveDisplaySettings();
            } else if (v == btnCamMode) {
                act.cycleCamMode();
                btnCamMode.setText(act.text(R.string.camera_settings, act.getCamModeShortName(camMode)));
            } else if (v == btnRoll) {
                VRFusionService.invertRoll = !VRFusionService.invertRoll;
                btnRoll.setText(act.rollLabel());
                GradientDrawable gd = new GradientDrawable();
                gd.setColor(rollColor());
                gd.setCornerRadius(14);
                btnRoll.setBackground(gd);
                act.saveDisplaySettings();
            } else if (v == btnAutoRecenter) {
                act.autoRecenterOnVideo = !act.autoRecenterOnVideo;
                btnAutoRecenter.setText(act.autoRecenterLabel());
                GradientDrawable gd = new GradientDrawable();
                gd.setColor(act.autoRecenterOnVideo ? Color.parseColor("#0288D1") : Color.parseColor("#546E7A"));
                gd.setCornerRadius(14);
                btnAutoRecenter.setBackground(gd);
                act.saveDisplaySettings();
            } else if (v == btnRecenterNow) {
                VRFusionService.requestRecenter();
                act.showCenteredNotice(act.text(R.string.view_recentered));
            } else if (v == btnReset) {
                act.eyeScale = 1.0f;
                act.uiScale = 1.0f;
                act.eyeOffsetY = 0;
                act.dividerWidth = 0;
                act.eyeSepX = 0;
                camMode = 0;
                VRFusionService.invertRoll = false;
                act.autoRecenterOnVideo = true;
                scaleLabel.setText(act.text(R.string.display_scale, Math.round(act.eyeScale * 100)));
                uiLabel.setText(act.text(R.string.hud_scale, Math.round(act.uiScale * 100)));
                yLabel.setText(act.text(R.string.offset_y, act.eyeOffsetY));
                ipdLabel.setText(act.text(R.string.ipd_value, 63.0f, act.eyeSepX));
                divLabel.setText(act.dividerLabel());
                btnCamMode.setText(act.text(R.string.camera_settings, act.getCamModeShortName(camMode)));
                btnRoll.setText(act.rollLabel());
                GradientDrawable gdRoll = new GradientDrawable();
                gdRoll.setColor(rollColor());
                gdRoll.setCornerRadius(14);
                btnRoll.setBackground(gdRoll);
                btnAutoRecenter.setText(act.autoRecenterLabel());
                GradientDrawable gdAuto = new GradientDrawable();
                gdAuto.setColor(Color.parseColor("#0288D1"));
                gdAuto.setCornerRadius(14);
                btnAutoRecenter.setBackground(gdAuto);
                act.updateDialogSize(dialog, scroll);
                act.applyDisplaySettings();
                act.saveDisplaySettings();
                act.updateCamButtonState();
                VRFusionService.sendUdpToDriver("SET_IPD_SHIFT 0");
                VRFusionService.sendUdpToDriver("SET_CAM_MODE 0");
            } else if (v == btnClose) {
                dialog.dismiss();
                act.enableImmersiveMode();
            }
        }
    }

    private void makeCurrentActivity() {
        MainActivity previous = activeMainActivity;
        if (previous != null && previous != this) previous.stopVideoReceiver();
        activeMainActivity = this;
    }

    @Override
    protected void onResume() {
        super.onResume();
        makeCurrentActivity(); // a previous Activity can return from the back stack
        videoResumed = true;
        startVideoReceiver();
        updateStartButton();
        enableImmersiveMode();
        if (uiHandler != null) uiHandler.post(this);
    }

    @Override
    protected void onPause() {
        super.onPause();
        videoResumed = false;
        cancelVideoRecenter();
        if (uiHandler != null) uiHandler.removeCallbacks(this);
    }

    @Override
    protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putBoolean("video_requested", VIDEO_REQUESTS.wanted());
    }

    @Override
    protected void onDestroy() {
        if (activeMainActivity == this) activeMainActivity = null;
        stopVideoReceiver();
        if (uiHandler != null) uiHandler.removeCallbacksAndMessages(null);
        super.onDestroy();
    }

    public static float getRemoteEyeScale() {
        return activeMainActivity != null ? activeMainActivity.eyeScale : 1.0f;
    }
    public static int getRemoteOffsetY() {
        return activeMainActivity != null ? activeMainActivity.eyeOffsetY : 0;
    }
    public static float getRemoteUiScale() {
        return activeMainActivity != null ? activeMainActivity.uiScale : 1.0f;
    }
    public static int getRemoteDivider() {
        return activeMainActivity != null ? activeMainActivity.dividerWidth : 0;
    }
    public static int getRemoteIpdShift() {
        return activeMainActivity != null ? activeMainActivity.eyeSepX : 0;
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
            act.eyeScale = Math.max(0.5f, Math.min(1.5f, scale));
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
            act.eyeOffsetY = Math.max(-400, Math.min(400, offY));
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
            act.uiScale = Math.max(0.5f, Math.min(1.6f, ui));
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
            act.dividerWidth = Math.max(0, Math.min(200, div));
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
            act.eyeSepX = Math.max(-100, Math.min(100, shift));
            act.applyDisplaySettings();
            act.saveDisplaySettings();
        }
    }

    static class ToggleHudTask implements Runnable {
        private final MainActivity act;
        ToggleHudTask(MainActivity act) { this.act = act; }
        @Override
        public void run() {
            act.toggleHud();
        }
    }

    static class ResetDefaultsTask implements Runnable {
        private final MainActivity act;
        ResetDefaultsTask(MainActivity act) { this.act = act; }
        @Override
        public void run() {
            act.eyeScale = 1.0f;
            act.uiScale = 1.0f;
            act.eyeOffsetY = 0;
            act.dividerWidth = 0;
            act.eyeSepX = 0;
            camMode = 0;
            VRFusionService.invertRoll = false;
            VRFusionService.flipYaw180 = false;
            VRFusionService.requestRecenter();
            act.applyDisplaySettings();
            act.saveDisplaySettings();
            act.updateCamButtonState();
            VRFusionService.sendUdpToDriver("SET_IPD_SHIFT 0");
            VRFusionService.sendUdpToDriver("SET_CAM_MODE 0");
            act.showCenteredNotice(act.text(R.string.settings_reset_notice));
        }
    }

    public static void setRemoteEyeScale(float scale) {
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new SetEyeScaleTask(activeMainActivity, scale));
        } else if (VRFusionService.activeService != null) {
            try {
                VRFusionService.activeService.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putFloat("eye_scale", Math.max(0.5f, Math.min(1.5f, scale))).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteOffsetY(int offY) {
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new SetOffsetYTask(activeMainActivity, offY));
        } else if (VRFusionService.activeService != null) {
            try {
                VRFusionService.activeService.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putInt("eye_offset_y", Math.max(-400, Math.min(400, offY))).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteUiScale(float ui) {
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new SetUiScaleTask(activeMainActivity, ui));
        } else if (VRFusionService.activeService != null) {
            try {
                VRFusionService.activeService.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putFloat("ui_scale", Math.max(0.5f, Math.min(1.6f, ui))).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteDivider(int div) {
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new SetDividerTask(activeMainActivity, div));
        } else if (VRFusionService.activeService != null) {
            try {
                VRFusionService.activeService.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putInt("divider_width", Math.max(0, Math.min(200, div))).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteIpdShift(int shift) {
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new SetIpdShiftTask(activeMainActivity, shift));
        } else if (VRFusionService.activeService != null) {
            try {
                VRFusionService.activeService.getSharedPreferences("vr_settings", MODE_PRIVATE)
                    .edit().putInt("eye_sep_x", Math.max(-100, Math.min(100, shift))).apply();
            } catch (Throwable ignored) {}
        }
    }

    public static void setRemoteCamMode(final int mode) {
        camMode = mode;
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    activeMainActivity.updateCamButtonState();
                    activeMainActivity.showCenteredNotice(activeMainActivity.text(R.string.camera_notice, activeMainActivity.getCamModeFullName(camMode)));
                }
            });
        }
    }

    public static void toggleRemoteCamMode() {
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    activeMainActivity.cycleCamMode();
                }
            });
        } else {
            camMode = (camMode + 1) % 5;
            VRFusionService.sendUdpToDriver("SET_CAM_MODE " + camMode);
        }
    }

    public static void toggleRemoteHud() {
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new ToggleHudTask(activeMainActivity));
        }
    }

    public static void resetToDefaults() {
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new ResetDefaultsTask(activeMainActivity));
        }
    }

    static boolean remoteHdr10PlusRequested() { return preferredHdr10Plus; }
    static DolbyP81Config remoteDoviP81() { return preferredDoviP81; }
    static boolean doviP81Active() {
        MainActivity activity = activeMainActivity;
        VideoWorker worker = activity == null ? null : activity.videoWorker;
        return worker != null && !worker.stopped() && worker.connectedPeer != 0 && worker.doviDecoderStarted;
    }
    static void setRemoteDoviP81(DolbyP81Config config) {
        preferredHdr10Plus = false;
        preferredDoviP81 = config;
        if (config != null) preferredVideoMime = MediaFormat.MIMETYPE_VIDEO_HEVC;
    }

    public static void setRemoteVideoCodec(final String mime) {
        setRemoteVideoCodec(mime, false);
    }

    public static void setRemoteVideoCodec(final String mime, boolean hdr10Plus) {
        if (mime == null) return;
        // Applies only to a new TCP peer. Never change a live decoder due to a PC preference.
        preferredDoviP81 = null;
        preferredHdr10Plus = hdr10Plus && MediaFormat.MIMETYPE_VIDEO_HEVC.equals(mime);
        if (mime == null || mime.equals(preferredVideoMime)) return;
        preferredVideoMime = mime;
        android.content.Context ctx = activeMainActivity != null ? activeMainActivity : VRFusionService.activeService;
        if (ctx != null) {
            try {
                ctx.getSharedPreferences("vr_settings", MODE_PRIVATE).edit().putString("video_codec", mime).apply();
            } catch (Throwable ignored) {}
        }
        // A PC selection is a preference, not proof the encoder changed. Until a new
        // SPS/VPS arrives, keep decoding the existing stream with the existing decoder.
    }

    public static void setPhoneAudioMute(final boolean mute) {
        phoneAudioMuted = mute;
        android.content.Context ctx = activeMainActivity != null ? activeMainActivity : VRFusionService.activeService;
        if (ctx != null) {
            try {
                android.media.AudioManager am = (android.media.AudioManager) ctx.getSystemService(android.content.Context.AUDIO_SERVICE);
                if (am != null) {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        am.adjustStreamVolume(
                            android.media.AudioManager.STREAM_MUSIC,
                            mute ? android.media.AudioManager.ADJUST_MUTE : android.media.AudioManager.ADJUST_UNMUTE,
                            0
                        );
                    } else {
                        am.setStreamMute(android.media.AudioManager.STREAM_MUSIC, mute);
                    }
                }
            } catch (Throwable ignored) {}
        }
        if (activeMainActivity != null) {
            activeMainActivity.runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    activeMainActivity.showCenteredNotice(mute ? activeMainActivity.text(R.string.audio_muted) : activeMainActivity.text(R.string.audio_on));
                }
            });
        }
    }

    public static void togglePhoneAudioMute() {
        setPhoneAudioMute(!phoneAudioMuted);
    }
}
