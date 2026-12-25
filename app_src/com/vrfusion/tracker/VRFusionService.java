package com.vrfusion.tracker;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.hardware.Sensor;
import android.hardware.display.DisplayManager;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.net.wifi.WifiManager;
import android.os.BatteryManager;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;
import android.view.Display;
import java.io.BufferedReader;
import java.io.BufferedWriter;
import java.io.InputStreamReader;
import java.io.OutputStreamWriter;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;

public class VRFusionService extends Service implements SensorEventListener {
    private static final String TAG = "VRFusionService";
    private static final String BUILD_ID = "display-mode-5ac8f71b";
    private static final String CHANNEL_ID = "vrfusion_channel";
    private static final int NOTIF_ID = 1001;

    public static final String ACTION_START = "com.vrfusion.tracker.START";
    public static final String ACTION_STOP = "com.vrfusion.tracker.STOP";
    public static final String ACTION_RECENTER = "com.vrfusion.tracker.RECENTER";
    public static final String ACTION_TOGGLE_MIC = "com.vrfusion.tracker.TOGGLE_MIC";
    public static final String EXTRA_IP = "extra_ip";
    public static final int CMD_PORT = 9552;

    private PowerManager.WakeLock wakeLock;
    private WifiManager.WifiLock wifiLock;
    private SensorManager sensorManager;
    private HandlerThread sensorThread;
    private Handler sensorHandler;

    private Sensor rotVectorSensor;
    private Sensor gyroSensor;
    private volatile DatagramSocket imuSocket;
    private DatagramSocket audioSocket;
    private DatagramSocket cmdSocket;
    private Thread cmdThread;
    private ServerSocket tcpCmdServer;
    private Thread tcpCmdThread;
    private volatile InetAddress pcAddress;
    private int imuPort = 9550;
    private int audioPort = 6002;
    private static final String DEFAULT_TARGET_IP = "192.168.31.2";

    private volatile boolean isRunning = false;
    private volatile boolean isMicStreaming = false;
    private volatile boolean isScreenOff = false;
    private volatile String codecCapabilityFields = "";
    private volatile HdrStatusTelemetry.DecoderCapabilities hdrDecoderCapabilities =
            HdrStatusTelemetry.DecoderCapabilities.UNKNOWN;

    private AudioRecord audioRecord;
    private Thread audioThread;

    private final float[] curQuat = new float[]{1.0f, 0.0f, 0.0f, 0.0f};
    private final float[] curGyro = new float[]{0.0f, 0.0f, 0.0f};
    private final float[] curRotMat = new float[]{1,0,0, 0,1,0, 0,0,1};
    private final float[] correctedRotMat = new float[9];
    private float rollCorrection;
    private boolean poseInverted;
    private float lastLocalWx, lastLocalWy, lastLocalWz;

    private float yawOffset = 0.0f;
    private volatile boolean hasInitialYaw = false;
    private volatile boolean needRecenter = true;
    // The sensor HandlerThread owns these buffers; DatagramSocket.send is synchronous.
    private final float[] sensorRotationMatrix = new float[9];
    private final byte[] packetBuffer = new byte[KvriPacket.SIZE];
    private final DatagramPacket imuDatagram = new DatagramPacket(packetBuffer, KvriPacket.SIZE);
    private long packetCounter = 0;
    private long lastSendNanos = 0;

    // Public state for UI
    public static volatile boolean isServiceActive = false;
    public static volatile boolean isLandscapeFlipped = false;
    public static volatile long activePackets = 0;
    public static volatile boolean activeMic = false;
    public static volatile float yawDeg = 0;
    public static volatile float pitchDeg = 0;
    public static volatile float rollDeg = 0;
    public static volatile boolean powerSaveMode = false;
    public static volatile int batteryPercent = 100;
    public static volatile boolean invertRoll = false;
    public static volatile boolean flipYaw180 = false; // Default false: looking straight ahead at 0 deg Yaw
    static volatile boolean langEn = languageDefault();
    private UiStrings uiStrings;

    private static boolean languageDefault() {
        return !"ru".equals(java.util.Locale.getDefault().getLanguage());
    }

    static void loadLanguage(Context context) {
        langEn = context.getSharedPreferences("vr_settings", MODE_PRIVATE)
                .getBoolean("lang_en", languageDefault());
    }
    public static volatile VRFusionService activeService = null;
    private static volatile boolean staticNeedRecenter = true;
    private static volatile int recenterFlagPackets = 0;

    public static void requestRecenter() {
        staticNeedRecenter = true;
        recenterFlagPackets = 10;
    }

    public static void sendUdpToDriver(final String driverCmd) {
        new Thread(new Runnable() {
            @Override
            public void run() {
                try {
                    byte[] data = driverCmd.getBytes("UTF-8");
                    VRFusionService service = activeService;
                    InetAddress addr = service == null ? null : service.pcAddress;
                    if (addr == null) addr = InetAddress.getByName(DEFAULT_TARGET_IP);
                    DatagramPacket p = new DatagramPacket(data, data.length, addr, 9555);
                    DatagramSocket s = new DatagramSocket();
                    s.send(p);
                    s.close();
                } catch (Exception ignored) {}
            }
        }).start();
    }

    private final ScreenStateReceiver screenStateReceiver = new ScreenStateReceiver(this);
    private final CommandReceiver commandReceiver = new CommandReceiver(this);

    static class ScreenStateReceiver extends BroadcastReceiver {
        private final VRFusionService service;
        ScreenStateReceiver(VRFusionService service) {
            this.service = service;
        }

        @Override
        public void onReceive(Context context, Intent intent) {
            if (intent == null || intent.getAction() == null) return;
            String action = intent.getAction();
            if (Intent.ACTION_SCREEN_OFF.equals(action)) {
                service.isScreenOff = true;
                service.powerSaveMode = true;
                service.applyPowerSavingPolicy(true);
            } else if (Intent.ACTION_SCREEN_ON.equals(action)) {
                service.isScreenOff = false;
                service.powerSaveMode = false;
                service.applyPowerSavingPolicy(false);
            } else if (Intent.ACTION_BATTERY_CHANGED.equals(action)) {
                int level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
                int scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, -1);
                if (level >= 0 && scale > 0) {
                    VRFusionService.batteryPercent = (level * 100) / scale;
                }
            }
        }
    }

    static class CommandReceiver extends BroadcastReceiver {
        private final VRFusionService service;
        CommandReceiver(VRFusionService service) {
            this.service = service;
        }

        @Override
        public void onReceive(Context context, Intent intent) {
            if (intent == null) return;
            String cmd = intent.getStringExtra("cmd");
            if (cmd != null && !cmd.isEmpty()) {
                service.handleRemoteCommand(cmd);
            }
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();
        Log.i(TAG, "VRFusion build=" + BUILD_ID);
        activeService = this;
        loadLanguage(this);
        uiStrings = new UiStrings(this);
        createNotificationChannel();
        try {
            SharedPreferences prefs = getSharedPreferences("vr_settings", Context.MODE_PRIVATE);
            invertRoll = prefs.getBoolean("invert_roll", false);
            flipYaw180 = prefs.getBoolean("flip_yaw_180", false);
        } catch (Throwable ignored) {}

        PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "VRFusion::ServiceWakeLock");
        wakeLock.setReferenceCounted(false);

        WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
        if (wm != null) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "VRFusion::WifiLock");
            } else {
                wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "VRFusion::WifiLock");
            }
            wifiLock.setReferenceCounted(false);
        }

        sensorManager = (SensorManager) getSystemService(Context.SENSOR_SERVICE);
        rotVectorSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR);
        if (rotVectorSensor == null) {
            rotVectorSensor = sensorManager.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR);
        }
        gyroSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GYROSCOPE);

        sensorThread = new HandlerThread("VRFusionSensorThread");
        sensorThread.start();
        sensorHandler = new Handler(sensorThread.getLooper());

        IntentFilter filter = new IntentFilter();
        filter.addAction(Intent.ACTION_SCREEN_OFF);
        filter.addAction(Intent.ACTION_SCREEN_ON);
        filter.addAction(Intent.ACTION_BATTERY_CHANGED);
        registerReceiver(screenStateReceiver, filter);

        IntentFilter cmdFilter = new IntentFilter("com.vrfusion.COMMAND");
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(commandReceiver, cmdFilter, Context.RECEIVER_EXPORTED);
        } else {
            registerReceiver(commandReceiver, cmdFilter);
        }

        // MediaCodecList is a one-time read-only device survey, not part of the polling
        // path or UI thread. Until complete, omit codec fields rather than guessing.
        new Thread(() -> {
            hdrDecoderCapabilities = AndroidHdrCapabilities.inspectHardwareHevc(
                    StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
            codecCapabilityFields = AndroidCodecCapabilities.inspect()
                    + AndroidHdrCapabilities.inspectDolbyDecoders(StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT)
                    + AndroidHdrCapabilities.inspectP81();
        },
                "VRFusion-HdrCapabilities").start();
    }

    private synchronized void applyPowerSavingPolicy(boolean screenOff) {
        if (!isRunning) return;
        sensorManager.unregisterListener(this);
        int delay = screenOff ? SensorManager.SENSOR_DELAY_GAME : SensorManager.SENSOR_DELAY_FASTEST;
        registerTrackingSensors(delay);
        Log.i(TAG, "Power policy updated: screenOff=" + screenOff + ", delay=" + delay);
    }

    private void createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel channel = new NotificationChannel(
                    CHANNEL_ID,
                    uiStrings.get(R.string.notification_channel),
                    NotificationManager.IMPORTANCE_LOW
            );
            channel.setDescription(uiStrings.get(R.string.notification_channel_description));
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (nm != null) nm.createNotificationChannel(channel);
        }
    }

    private Notification buildNotification(String text) {
        Intent notifIntent = new Intent(this, MainActivity.class);
        PendingIntent pendingIntent = PendingIntent.getActivity(
                this, 0, notifIntent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );

        Notification.Builder builder;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            builder = new Notification.Builder(this, CHANNEL_ID);
        } else {
            builder = new Notification.Builder(this);
        }

        return builder
                .setContentTitle(uiStrings.get(R.string.notification_title))
                .setContentText(text)
                .setSmallIcon(android.R.drawable.ic_menu_compass)
                .setContentIntent(pendingIntent)
                .setOngoing(true)
                .build();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null) return START_STICKY;

        String action = intent.getAction();
        if (ACTION_STOP.equals(action)) {
            stopTracking();
            MainActivity.videoStopHandled(intent.getLongExtra(MainActivity.EXTRA_VIDEO_STOP, 0));
            stopSelf();
            return START_NOT_STICKY;
        } else if (ACTION_RECENTER.equals(action)) {
            recenterOrientation();
            return START_STICKY;
        } else if (ACTION_TOGGLE_MIC.equals(action)) {
            toggleMic();
            return START_STICKY;
        }

        String ip = intent.getStringExtra(EXTRA_IP);
        // Keep the existing destination when a repeated start omits it.
        InetAddress current = pcAddress;
        String displayAddress = current != null ? current.getHostAddress() : DEFAULT_TARGET_IP;
        startForeground(NOTIF_ID, buildNotification(uiStrings.get(R.string.notification_starting, displayAddress, imuPort)));
        if (!startTracking(ip)) {
            stopSelf(startId);
            return START_NOT_STICKY;
        }
        if (ACTION_START.equals(action)) MainActivity.explicitVideoStart();
        InetAddress activeAddress = pcAddress;
        startForeground(NOTIF_ID, buildNotification(uiStrings.get(R.string.notification_tracking, activeAddress.getHostAddress(), imuPort)));
        return START_STICKY;
    }

    private boolean registerTrackingSensors(int delay) {
        boolean rotationRegistered = rotVectorSensor != null
                && sensorManager.registerListener(this, rotVectorSensor, delay, sensorHandler);
        if (gyroSensor != null) {
            sensorManager.registerListener(this, gyroSensor, SensorManager.SENSOR_DELAY_FASTEST, sensorHandler);
        }
        return rotationRegistered;
    }

    private synchronized boolean startTracking(String requestedIp) {
        String ip = requestedIp == null ? "" : requestedIp.trim();
        InetAddress destination = pcAddress;
        if (!isRunning || !ip.isEmpty()) {
            try {
                destination = InetAddress.getByName(ip.isEmpty() ? DEFAULT_TARGET_IP : ip);
            } catch (Exception e) {
                Log.e(TAG, "Cannot resolve requested tracking destination", e);
                return isRunning;
            }
        }
        if (isRunning) {
            pcAddress = destination;
            return true;
        }

        try {
            pcAddress = destination;
            imuSocket = new DatagramSocket();
            imuSocket.setSendBufferSize(64 * 1024);

            try {
                cmdSocket = new DatagramSocket(CMD_PORT);
                cmdSocket.setReceiveBufferSize(32 * 1024);
                cmdThread = new Thread(new CommandWorker(this, cmdSocket), "VRFusion-UDP-Commands");
                cmdThread.setDaemon(true);
            } catch (Exception ce) {
                if (cmdSocket != null) cmdSocket.close();
                cmdSocket = null;
                cmdThread = null;
                Log.w(TAG, "Command UDP port " + CMD_PORT + " bind warning: " + ce.getMessage());
            }

            try {
                tcpCmdServer = new ServerSocket(CMD_PORT);
                tcpCmdThread = new Thread(new TcpCommandWorker(this, tcpCmdServer), "VRFusion-TCP-Commands");
                tcpCmdThread.setDaemon(true);
            } catch (Exception te) {
                if (tcpCmdServer != null) {
                    try { tcpCmdServer.close(); } catch (Exception ignored) {}
                }
                tcpCmdServer = null;
                tcpCmdThread = null;
                Log.w(TAG, "Command TCP port " + CMD_PORT + " bind warning: " + te.getMessage());
            }

            if (wakeLock != null && !wakeLock.isHeld()) wakeLock.acquire();
            if (wifiLock != null && !wifiLock.isHeld()) wifiLock.acquire();

            int delay = isScreenOff ? SensorManager.SENSOR_DELAY_GAME : SensorManager.SENSOR_DELAY_FASTEST;
            if (!registerTrackingSensors(delay)) {
                throw new IllegalStateException("No rotation-vector sensor could be registered");
            }

            // Both workers read isRunning. Publish the initialized state before starting them.
            isRunning = true;
            if (cmdThread != null) cmdThread.start();
            if (tcpCmdThread != null) tcpCmdThread.start();
            isServiceActive = true;
            Log.i(TAG, "Tracking started wirelessly to " + destination.getHostAddress());
            return true;
        } catch (Exception e) {
            Log.e(TAG, "Error starting tracking", e);
            stopTracking();
            return false;
        }
    }

    private synchronized void stopTracking() {
        // Cleanup is required even if startup failed before publishing isRunning.
        isRunning = false;
        isServiceActive = false;
        sensorManager.unregisterListener(this);

        if (cmdSocket != null && !cmdSocket.isClosed()) {
            try { cmdSocket.close(); } catch (Exception ignored) {}
            cmdSocket = null;
        }
        if (cmdThread != null) {
            cmdThread.interrupt();
            cmdThread = null;
        }
        if (tcpCmdServer != null && !tcpCmdServer.isClosed()) {
            try { tcpCmdServer.close(); } catch (Exception ignored) {}
            tcpCmdServer = null;
        }
        if (tcpCmdThread != null) {
            tcpCmdThread.interrupt();
            tcpCmdThread = null;
        }

        if (wakeLock != null && wakeLock.isHeld()) wakeLock.release();
        if (wifiLock != null && wifiLock.isHeld()) wifiLock.release();

        DatagramSocket sender = imuSocket;
        imuSocket = null;
        pcAddress = null;
        if (sender != null) sender.close();

        if (isMicStreaming) toggleMic();
        stopForeground(true);
        Log.i(TAG, "Tracking stopped");
    }

    private void recenterOrientation() {
        needRecenter = true;
        recenterFlagPackets = 10;
        Log.i(TAG, "Recenter requested");
    }

    public void handleRemoteCommand(String cmd) {
        if (cmd == null) return;
        cmd = cmd.trim();
        Log.i(TAG, "Remote Command: " + cmd);
        if ("RECENTER".equalsIgnoreCase(cmd)) {
            requestRecenter();
        } else if ("FLIP_180".equalsIgnoreCase(cmd)) {
            flipYaw180 = !flipYaw180;
            requestRecenter();
            saveSettings();
        } else if (cmd.startsWith("SET_FLIP")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                boolean want = "1".equals(parts[1]) || "true".equalsIgnoreCase(parts[1]);
                if (flipYaw180 != want) {
                    flipYaw180 = want;
                    requestRecenter();
                    saveSettings();
                }
            }
        } else if ("TOGGLE_ROLL".equalsIgnoreCase(cmd)) {
            invertRoll = !invertRoll;
            saveSettings();
        } else if (cmd.startsWith("SET_ROLL") || cmd.startsWith("ROLL_INV")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                invertRoll = "1".equals(parts[1]) || "true".equalsIgnoreCase(parts[1]);
                saveSettings();
            }
        } else if (cmd.startsWith("SCALE")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                try {
                    float s = Float.parseFloat(parts[1]);
                    MainActivity.setRemoteEyeScale(s);
                } catch (Exception ignored) {}
            }
        } else if (cmd.startsWith("OFFSET_Y")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                try {
                    int off = Integer.parseInt(parts[1]);
                    MainActivity.setRemoteOffsetY(off);
                } catch (Exception ignored) {}
            }
        } else if (cmd.startsWith("UI_SCALE")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                try {
                    float u = Float.parseFloat(parts[1]);
                    MainActivity.setRemoteUiScale(u);
                } catch (Exception ignored) {}
            }
        } else if (cmd.startsWith("DIVIDER")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                try {
                    int d = Integer.parseInt(parts[1]);
                    MainActivity.setRemoteDivider(d);
                } catch (Exception ignored) {}
            }
        } else if (cmd.startsWith("IPD ")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                try {
                    float valMm = Float.parseFloat(parts[1]);
                    int shift = Math.round((valMm - 63.0f) * 12.0f);
                    MainActivity.setRemoteIpdShift(shift);
                } catch (Exception ignored) {}
            }
        } else if (cmd.startsWith("IPD_SHIFT ")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                try {
                    int shift = Integer.parseInt(parts[1]);
                    MainActivity.setRemoteIpdShift(shift);
                } catch (Exception ignored) {}
            }
        } else if (cmd.startsWith("SET_CAM_MODE ")) {
            String[] parts = cmd.split(" ");
            if (parts.length > 1) {
                try {
                    int m = Integer.parseInt(parts[1]);
                    MainActivity.setRemoteCamMode(m);
                    sendUdpToDriver(cmd);
                } catch (Exception ignored) {}
            }
        } else if ("TOGGLE_CAM_MODE".equalsIgnoreCase(cmd)) {
            MainActivity.toggleRemoteCamMode();
            sendUdpToDriver("TOGGLE_CAM_MODE");
        } else if ("TOGGLE_MIC".equalsIgnoreCase(cmd)) {
            toggleMic();
        } else if ("MIC_ON".equalsIgnoreCase(cmd)) {
            setMicEnabled(true);
        } else if ("MIC_OFF".equalsIgnoreCase(cmd)) {
            setMicEnabled(false);
        } else if ("AUDIO_MUTE".equalsIgnoreCase(cmd)) {
            MainActivity.setPhoneAudioMute(true);
        } else if ("AUDIO_UNMUTE".equalsIgnoreCase(cmd)) {
            MainActivity.setPhoneAudioMute(false);
        } else if ("AUDIO_TOGGLE".equalsIgnoreCase(cmd)) {
            MainActivity.togglePhoneAudioMute();
        } else if ("CODEC H264".equalsIgnoreCase(cmd) || "CODEC AVC".equalsIgnoreCase(cmd)) {
            MainActivity.setRemoteVideoCodec(android.media.MediaFormat.MIMETYPE_VIDEO_AVC);
        } else if (cmd.equalsIgnoreCase("CODEC DOVI_P81") || cmd.regionMatches(true,0,"CODEC DOVI_P81 ",0,15)) {
            DolbyP81Config config = DolbyP81Config.acceptCommand(cmd,
                    StereoGeometry.STREAM_WIDTH,StereoGeometry.STREAM_HEIGHT,
                    request -> AndroidHdrCapabilities.findP81Decoder(this,request) != null);
            MainActivity.setRemoteDoviP81(config);
        } else if ("CODEC HEVC_HDR10PLUS".equalsIgnoreCase(cmd)) {
            MainActivity.setRemoteVideoCodec(android.media.MediaFormat.MIMETYPE_VIDEO_HEVC, true);
        } else if ("CODEC HEVC".equalsIgnoreCase(cmd) || "CODEC H265".equalsIgnoreCase(cmd)) {
            MainActivity.setRemoteVideoCodec(android.media.MediaFormat.MIMETYPE_VIDEO_HEVC);
        } else if ("TOGGLE_HUD".equalsIgnoreCase(cmd)) {
            MainActivity.toggleRemoteHud();
        } else if ("RESET".equalsIgnoreCase(cmd)) {
            MainActivity.resetToDefaults();
        } else if ("LANG EN".equalsIgnoreCase(cmd)) {
            langEn = true;
            saveSettings();
        } else if ("LANG RU".equalsIgnoreCase(cmd)) {
            langEn = false;
            saveSettings();
        }
    }

    private void saveSettings() {
        try {
            SharedPreferences prefs = getSharedPreferences("vr_settings", Context.MODE_PRIVATE);
            prefs.edit().putBoolean("invert_roll", invertRoll)
                        .putBoolean("flip_yaw_180", flipYaw180)
                        .putBoolean("lang_en", langEn)
                        .apply();
        } catch (Throwable ignored) {}
    }

    private synchronized void toggleMic() {
        setMicEnabled(!isMicStreaming);
    }

    private synchronized void setMicEnabled(boolean enable) {
        if (enable && !isMicStreaming) {
            try {
                int sampleRate = 48000;
                int bufferSize = AudioRecord.getMinBufferSize(sampleRate,
                        AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
                audioRecord = new AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION,
                        sampleRate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, bufferSize * 2);

                audioSocket = new DatagramSocket();
                audioRecord.startRecording();
                isMicStreaming = true;
                activeMic = true;

                audioThread = new Thread(new AudioStreamer(this));
                audioThread.setPriority(Thread.MAX_PRIORITY);
                audioThread.start();
            } catch (Exception e) {
                Log.e(TAG, "Microphone start error", e);
            }
        } else if (!enable && isMicStreaming) {
            isMicStreaming = false;
            activeMic = false;
            if (audioRecord != null) {
                try { audioRecord.stop(); } catch (Exception ignored) {}
                audioRecord.release();
                audioRecord = null;
            }
            if (audioSocket != null && !audioSocket.isClosed()) {
                audioSocket.close();
                audioSocket = null;
            }
        }
    }

    @Override
    public void onAccuracyChanged(Sensor sensor, int accuracy) {}

    @Override
    public void onSensorChanged(SensorEvent event) {
        if (!isRunning) return;

        if (event.sensor.getType() == Sensor.TYPE_GYROSCOPE) {
            float wx = event.values[0];
            float wy = event.values[1];
            float wz = event.values[2];
            float hx, hy, hz;
            if (isLandscapeFlipped) {
                hx =  wy;
                hy = -wx;
                hz =  wz;
            } else {
                hx = -wy;
                hy =  wx;
                hz =  wz;
            }
            synchronized (curQuat) {
                lastLocalWx = hx; lastLocalWy = hy; lastLocalWz = hz;
                RollInversion.worldGyro(curRotMat, hx, hy, hz, poseInverted, curGyro);
            }
            return;
        }

        if (event.sensor.getType() == Sensor.TYPE_GAME_ROTATION_VECTOR ||
            event.sensor.getType() == Sensor.TYPE_ROTATION_VECTOR) {

            long now = System.nanoTime();
            if (isScreenOff && (now - lastSendNanos) < 16_000_000L) { // ~16ms = ~60Hz
                return;
            }
            lastSendNanos = now;

            float[] inR = sensorRotationMatrix;
            SensorManager.getRotationMatrixFromVector(inR, event.values);

            // Transform Android sensor frame into OpenVR world and headset frame:
            // OpenVR: +X is Right, +Y is Up (opposite gravity), -Z is Forward (line of sight).
            float r00, r01, r02;
            float r10, r11, r12;
            float r20, r21, r22;

            if (isLandscapeFlipped) {
                // Flipped Landscape (USB on left, front camera on right)
                r00 =  inR[1]; r01 = -inR[0]; r02 =  inR[2];
                r10 =  inR[7]; r11 = -inR[6]; r12 =  inR[8];
                r20 = -inR[4]; r21 =  inR[3]; r22 = -inR[5];
            } else {
                // Standard Landscape (USB on right, front camera on left)
                r00 = -inR[1]; r01 =  inR[0]; r02 =  inR[2];
                r10 = -inR[7]; r11 =  inR[6]; r12 =  inR[8];
                r20 =  inR[4]; r21 = -inR[3]; r22 = -inR[5];
            }

            // Raw yaw angle in horizontal plane
            float rawYaw = (float) Math.atan2(r02, r22);

            if (needRecenter || staticNeedRecenter || !hasInitialYaw) {
                float targetYaw = rawYaw;
                if (flipYaw180) {
                    targetYaw += (float) Math.PI;
                }
                yawOffset = targetYaw;
                hasInitialYaw = true;
                needRecenter = false;
                staticNeedRecenter = false;
                Log.i(TAG, "Recenter calibrated: yawOffset=" + Math.toDegrees(yawOffset) + ", flip180=" + flipYaw180);
            }

            // Yaw-only recenter around vertical Y axis (gravity horizon is never altered!):
            float cy = (float) Math.cos(yawOffset);
            float sy = (float) Math.sin(yawOffset);

            float c00 = cy * r00 - sy * r20;
            float c01 = cy * r01 - sy * r21;
            float c02 = cy * r02 - sy * r22;

            float c10 = r10;
            float c11 = r11;
            float c12 = r12;

            float c20 = sy * r00 + cy * r20;
            float c21 = sy * r01 + cy * r21;
            float c22 = sy * r02 + cy * r22;

            // Keep the unreflected basis for gyro math. One snapshot selects
            // both quaternion and prediction convention for this sample.
            boolean invert = invertRoll;
            synchronized (curQuat) {
                curRotMat[0] = c00; curRotMat[1] = c01; curRotMat[2] = c02;
                curRotMat[3] = c10; curRotMat[4] = c11; curRotMat[5] = c12;
                curRotMat[6] = c20; curRotMat[7] = c21; curRotMat[8] = c22;
                if (invert) {
                    rollCorrection = RollInversion.correct(curRotMat, correctedRotMat, rollCorrection);
                    c00 = correctedRotMat[0]; c01 = correctedRotMat[1]; c02 = correctedRotMat[2];
                    c10 = correctedRotMat[3]; c11 = correctedRotMat[4]; c12 = correctedRotMat[5];
                    c20 = correctedRotMat[6]; c21 = correctedRotMat[7]; c22 = correctedRotMat[8];
                } else {
                    rollCorrection = 0f;
                }
                if (invert || poseInverted) {
                    RollInversion.worldGyro(curRotMat, lastLocalWx, lastLocalWy, lastLocalWz, invert, curGyro);
                }
                poseInverted = invert;
            }

            // Numerically stable matrix-to-quaternion (Shepperd algorithm)
            float trace = c00 + c11 + c22;
            float qw, qx, qy, qz;
            if (trace > 0.0f) {
                float s = (float) Math.sqrt(trace + 1.0f) * 2.0f;
                qw = 0.25f * s;
                qx = (c21 - c12) / s;
                qy = (c02 - c20) / s;
                qz = (c10 - c01) / s;
            } else if ((c00 > c11) && (c00 > c22)) {
                float s = (float) Math.sqrt(1.0f + c00 - c11 - c22) * 2.0f;
                qw = (c21 - c12) / s;
                qx = 0.25f * s;
                qy = (c01 + c10) / s;
                qz = (c02 + c20) / s;
            } else if (c11 > c22) {
                float s = (float) Math.sqrt(1.0f + c11 - c00 - c22) * 2.0f;
                qw = (c02 - c20) / s;
                qx = (c01 + c10) / s;
                qy = 0.25f * s;
                qz = (c12 + c21) / s;
            } else {
                float s = (float) Math.sqrt(1.0f + c22 - c00 - c11) * 2.0f;
                qw = (c10 - c01) / s;
                qx = (c02 + c20) / s;
                qy = (c12 + c21) / s;
                qz = 0.25f * s;
            }

            float qlen = (float) Math.sqrt(qw * qw + qx * qx + qy * qy + qz * qz);
            if (qlen > 0.0001f) {
                qw /= qlen; qx /= qlen; qy /= qlen; qz /= qlen;
            }

            synchronized (curQuat) {
                curQuat[0] = qw;
                curQuat[1] = qx;
                curQuat[2] = qy;
                curQuat[3] = qz;
            }

            // Physical Euler angles for UI
            pitchDeg = (float) Math.toDegrees(Math.asin(Math.max(-1.0, Math.min(1.0, -c12))));
            yawDeg   = (float) Math.toDegrees(Math.atan2(c02, c22));
            rollDeg  = (float) Math.toDegrees(Math.atan2(c10, c11));

            sendImuPacket();
        }
    }

    private void sendImuPacket() {
        DatagramSocket sender = imuSocket;
        InetAddress destination = pcAddress;
        if (sender == null || destination == null) return;

        float qw, qx, qy, qz, gx, gy, gz;
        synchronized (curQuat) {
            qw = curQuat[0]; qx = curQuat[1]; qy = curQuat[2]; qz = curQuat[3];
            gx = curGyro[0]; gy = curGyro[1]; gz = curGyro[2];
        }

        short flags = 0;
        if (recenterFlagPackets > 0) {
            flags = 1;
            recenterFlagPackets--;
        }
        KvriPacket.write(packetBuffer, flags, System.nanoTime() / 1000L, qw, qx, qy, qz, gx, gy, gz);

        try {
            imuDatagram.setAddress(destination);
            imuDatagram.setPort(imuPort);
            sender.send(imuDatagram);
            packetCounter++;
            activePackets = packetCounter;
        } catch (Exception ignored) {}
    }

    @Override
    public void onDestroy() {
        if (activeService == this) activeService = null;
        try { unregisterReceiver(screenStateReceiver); } catch (Exception ignored) {}
        try { unregisterReceiver(commandReceiver); } catch (Exception ignored) {}
        stopTracking();
        if (sensorThread != null) sensorThread.quitSafely();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    static class AudioStreamer implements Runnable {
        private final VRFusionService service;
        AudioStreamer(VRFusionService service) {
            this.service = service;
        }

        @Override
        public void run() {
            byte[] buffer = new byte[1024];
            while (service.isMicStreaming) {
                if (service.audioRecord == null) break;
                int read = service.audioRecord.read(buffer, 0, buffer.length);
                InetAddress destination = service.pcAddress;
                if (read > 0 && destination != null && service.audioSocket != null) {
                    try {
                        DatagramPacket packet = new DatagramPacket(buffer, read, destination, service.audioPort);
                        service.audioSocket.send(packet);
                    } catch (Exception ignored) {}
                }
            }
        }
    }

    /**
     * Query the built-in active display on demand; never report the requested window mode.
     * Battery saver, Android thermal limits and refresh policies can change it at runtime.
     * A non-interactive/off display is not a valid new FPS request.
     */
    static float readActiveDisplayRefreshHz(Context context) {
        if (context == null) return 0f;
        try {
            PowerManager power = context.getSystemService(PowerManager.class);
            if (power == null || !power.isInteractive()) return 0f;
            DisplayManager manager = context.getSystemService(DisplayManager.class);
            Display display = manager == null ? null : manager.getDisplay(Display.DEFAULT_DISPLAY);
            if (display == null || !display.isValid()
                    || (display.getState() != Display.STATE_ON && display.getState() != Display.STATE_VR))
                return 0f;
            Display.Mode mode = display.getMode();
            return DisplayRefreshTelemetry.validHz(mode == null ? 0f : mode.getRefreshRate());
        } catch (RuntimeException e) {
            // The display may disappear/transition while the service handles a status request.
            return 0f;
        }
    }

    /** Read independent capabilities even when the screen is off; never change its policy. */
    static String displayCapabilityStatus(Context context) {
        Boolean powerSave = null;
        float maxHz = 0f;
        String physicalSize = "";
        if (context == null) return "";
        try {
            PowerManager power = context.getSystemService(PowerManager.class);
            if (power != null) powerSave = power.isPowerSaveMode();
        } catch (RuntimeException ignored) {
            // Unknown; absence is distinct from verified battery saver off.
        }
        try {
            DisplayManager manager = context.getSystemService(DisplayManager.class);
            Display display = manager == null ? null : manager.getDisplay(Display.DEFAULT_DISPLAY);
            if (display != null && display.isValid()) {
                Display.Mode current = display.getMode();
                if (current != null) {
                    physicalSize = DisplayRefreshTelemetry.physicalSizeFields(
                            current.getPhysicalWidth(), current.getPhysicalHeight());
                    Display.Mode[] supported = display.getSupportedModes();
                    if (supported != null) {
                        for (Display.Mode mode : supported) {
                            if (mode == null) continue;
                            maxHz = DisplayRefreshTelemetry.includeMode(maxHz,
                                    current.getPhysicalWidth(), current.getPhysicalHeight(),
                                    mode.getPhysicalWidth(), mode.getPhysicalHeight(), mode.getRefreshRate());
                        }
                    }
                }
            }
        } catch (RuntimeException ignored) {
            maxHz = 0f;
        }
        return DisplayRefreshTelemetry.capabilityFields(powerSave, maxHz) + physicalSize;
    }

    private static String doviRequestStatus() {
        DolbyP81Config request = MainActivity.remoteDoviP81();
        return ";DOVI_P81_AU=1;DOVI_P81_REQUESTED=" + (request == null ? "0" : "1;DOVI_P81_LEVEL=" + request.levelId)
                + ";DOVI_P81_ACTIVE=" + (MainActivity.doviP81Active() ? 1 : 0);
    }

    public static String getStatusString() {
        VRFusionService service = activeService;
        float refresh = readActiveDisplayRefreshHz(service);
        return "STAT:YAW=" + Math.round(yawDeg) +
               ";PITCH=" + Math.round(pitchDeg) +
               ";ROLL=" + Math.round(rollDeg) +
               ";ROLL_INV=" + (invertRoll ? 1 : 0) +
               ";FLIP_180=" + (flipYaw180 ? 1 : 0) +
               ";MIC=" + (activeMic ? 1 : 0) +
               ";SCALE=" + MainActivity.getRemoteEyeScale() +
               ";OFFSET_Y=" + MainActivity.getRemoteOffsetY() +
               ";UI_SCALE=" + MainActivity.getRemoteUiScale() +
               ";DIVIDER=" + MainActivity.getRemoteDivider() +
               ";BATT=" + batteryPercent +
               DisplayRefreshTelemetry.statusField(refresh) +
               displayCapabilityStatus(service) +
               ";BUILD_ID=" + BUILD_ID +
               ";HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=" + (MainActivity.remoteHdr10PlusRequested() ? 1 : 0) +
               doviRequestStatus() +
               (service == null ? "" : HdrStatusTelemetry.statusFields(
                       AndroidHdrCapabilities.displayTypes(service), service.hdrDecoderCapabilities)
                       + service.codecCapabilityFields);
    }

    static class CommandWorker implements Runnable {
        private final VRFusionService service;
        private final DatagramSocket socket;
        CommandWorker(VRFusionService service, DatagramSocket socket) {
            this.service = service;
            this.socket = socket;
        }

        @Override
        public void run() {
            byte[] buf = new byte[1024];
            while (service.isRunning && !socket.isClosed()) {
                try {
                    DatagramPacket packet = new DatagramPacket(buf, buf.length);
                    socket.receive(packet);
                    if (socket.isClosed() || !service.isRunning) break;
                    String msg = new String(packet.getData(), packet.getOffset(), packet.getLength(), "UTF-8").trim();
                    String cmd = msg.startsWith("CMD:") ? msg.substring(4).trim() : msg;
                    if (!cmd.isEmpty() && !cmd.equalsIgnoreCase("PING") && !cmd.equalsIgnoreCase("GET_STAT")) {
                        service.handleRemoteCommand(cmd);
                    }
                    String resp = getStatusString();
                    byte[] respBytes = resp.getBytes("UTF-8");
                    DatagramPacket reply = new DatagramPacket(respBytes, respBytes.length, packet.getAddress(), packet.getPort());
                    socket.send(reply);
                } catch (Exception e) {
                    if (!service.isRunning) break;
                }
            }
        }
    }

    static class TcpCommandWorker implements Runnable {
        private final VRFusionService service;
        private final ServerSocket server;
        TcpCommandWorker(VRFusionService service, ServerSocket server) {
            this.service = service;
            this.server = server;
        }

        @Override
        public void run() {
            while (service.isRunning && !server.isClosed()) {
                try {
                    Socket client = server.accept();
                    if (server.isClosed() || !service.isRunning) {
                        client.close();
                        break;
                    }
                    new Thread(new TcpClientHandler(service, client, server)).start();
                } catch (Exception e) {
                    if (!service.isRunning) break;
                }
            }
        }
    }

    static class TcpClientHandler implements Runnable {
        private final VRFusionService service;
        private final Socket socket;
        private final ServerSocket server;
        TcpClientHandler(VRFusionService service, Socket socket, ServerSocket server) {
            this.service = service;
            this.socket = socket;
            this.server = server;
        }

        @Override
        public void run() {
            try (Socket client = socket) {
                client.setSoTimeout(2000);
                BufferedReader reader = new BufferedReader(new InputStreamReader(socket.getInputStream(), "UTF-8"));
                BufferedWriter writer = new BufferedWriter(new OutputStreamWriter(socket.getOutputStream(), "UTF-8"));
                String line = reader.readLine();
                if (line != null && !server.isClosed() && service.isRunning) {
                    String msg = line.trim();
                    String cmd = msg.startsWith("CMD:") ? msg.substring(4).trim() : msg;
                    if (!cmd.isEmpty() && !cmd.equalsIgnoreCase("PING") && !cmd.equalsIgnoreCase("GET_STAT")) {
                        service.handleRemoteCommand(cmd);
                    }
                    String resp = getStatusString() + "\n";
                    writer.write(resp);
                    writer.flush();
                }
            } catch (Exception ignored) {}
        }
    }
}
