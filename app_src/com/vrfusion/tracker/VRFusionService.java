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
import android.net.wifi.WifiManager;
import android.os.BatteryManager;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.Process;
import android.os.SystemClock;
import android.util.Log;
import android.view.Display;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.Collections;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.Semaphore;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

public class VRFusionService extends Service implements SensorEventListener {
    private static final String TAG = "VRFusionService";
    private static final String BUILD_ID = "audio-2.2.0-fresh-92c7e4b1";
    private static final String CHANNEL_ID = "vrfusion_channel";
    private static final int NOTIF_ID = 1001;

    public static final String ACTION_START = "com.vrfusion.tracker.START";
    public static final String ACTION_PC_START = "com.vrfusion.tracker.PC_START";
    public static final String ACTION_STOP = "com.vrfusion.tracker.STOP";
    public static final String ACTION_RECENTER = "com.vrfusion.tracker.RECENTER";
    public static final String ACTION_TOGGLE_MIC = "com.vrfusion.tracker.TOGGLE_MIC";
    public static final String EXTRA_IP = "extra_ip";
    public static final String EXTRA_PC_SESSION = "extra_pc_session";
    static final String EXTRA_IMU_PRIORITY = "extra_imu_priority_ticket";
    public static final int CMD_PORT = 9552;

    private PowerManager.WakeLock wakeLock;
    private volatile BestEffortWifiLock wifiLock;
    private SensorManager sensorManager;
    private HandlerThread sensorThread;
    private Handler sensorHandler;

    private Sensor rotVectorSensor;
    private Sensor gyroSensor;
    private volatile DatagramSocket imuSocket;
    // Under the service monitor. An attempted socket is retired before a
    // different peer, even if its local traffic-class readback failed.
    private boolean imuPriorityAttempted;
    private ImuTrafficPriority.Readback imuPriorityReadback=ImuTrafficPriority.Readback.OFF;
    private DatagramSocket cmdSocket;
    private Thread cmdThread;
    private ServerSocket tcpCmdServer;
    private Thread tcpCmdThread;
    private volatile InetAddress pcAddress;
    private volatile String pcRequestedHost;
    private final InstallIdentity.ShareGate installSharing = new InstallIdentity.ShareGate();
    private final Object installIdentityLock = new Object();
    // Null means not attempted; empty means unavailable for this service lifetime.
    // Kept private: never part of generic STAT, discovery, or diagnostic logs.
    private String installIdentityField;

    static ImuTrafficPriority.Readback currentImuPriorityReadback(){
        VRFusionService s=activeService;
        if(s==null)return ImuTrafficPriority.Readback.OFF;
        synchronized(s){return activeService==s&&s.isRunning&&s.imuSocket!=null&&!s.imuSocket.isClosed()?s.imuPriorityReadback:ImuTrafficPriority.Readback.OFF;}
    }

    static boolean canShareInstallIdentity() {
        VRFusionService s = activeService;
        return s != null && s.isRunning && s.pcAddress != null;
    }

    static boolean installIdentitySharingEnabled() {
        VRFusionService s = activeService;
        return s != null && s.isRunning && s.installSharing.enabled();
    }

    /** Local Settings action only; no preference restore and no remote command route. */
    static boolean setInstallIdentitySharing(boolean enabled) {
        VRFusionService s = activeService;
        if (s == null) return false;
        synchronized (s) {
            return s.installSharing.setEnabled(enabled && activeService == s
                    && s.isRunning && s.pcAddress != null);
        }
    }

    private String selectedInstallIdentityStatus(InetAddress source, BooleanSupplier currentPeer) {
        if (activeService != this || !isRunning || !currentPeer.getAsBoolean()) return "";
        Object permit = installSharing.permit(source);
        if (permit == null) return "";
        String field;
        synchronized (installIdentityLock) {
            // Avoid touching persistent storage for a revoked request waiting on another reader.
            if (activeService != this || !isRunning || !currentPeer.getAsBoolean()
                    || !installSharing.current(permit, source)) return "";
            if (installIdentityField == null) {
                try {
                    installIdentityField = InstallIdentity.statusField(
                            InstallIdentity.loadOrCreate(getNoBackupFilesDir()));
                } catch (RuntimeException unavailable) {
                    installIdentityField = "";
                }
            }
            field = installIdentityField;
        }
        // Recheck local consent, exact source and negotiated peer generation after IO.
        // A reply already being sent cannot be retracted; later requests have no permit.
        return activeService == this && isRunning && currentPeer.getAsBoolean()
                && installSharing.current(permit, source) ? field : "";
    }
    private int imuPort = 9550;
    private static final long WAKELOCK_TIMEOUT_MS = 12L * 60L * 60L * 1000L;
    private static final int MAX_TCP_CLIENTS = 8;
    private final Set<Socket> activeTcpClients = Collections.newSetFromMap(new ConcurrentHashMap<>());
    // Includes an accepted STOP's isolated reply socket even after it leaves activeTcpClients.
    private final Set<Socket> tcpHandlerSockets = Collections.newSetFromMap(new ConcurrentHashMap<>());
    private final TcpCommandLine.PeerEpoch tcpPeerEpoch = new TcpCommandLine.PeerEpoch();
    private final ExecutorService tcpClientExecutor = TcpCommandLine.clientExecutor(MAX_TCP_CLIENTS);
    private final Semaphore tcpPersistentSlots = TcpCommandLine.persistentSlots();
    private final ScheduledThreadPoolExecutor tcpWriteDeadlines = TcpCommandLine.writeDeadlines();
    // Native DNS may ignore interruption. Keep two bounded resolver workers
    // (one superseded lookup cannot block its replacement), with one queued
    // request at most. Only the exact main-looper generation may publish.
    private final ThreadPoolExecutor resolveExecutor = new ThreadPoolExecutor(2,2,0L,TimeUnit.MILLISECONDS,
            new ArrayBlockingQueue<>(1),r -> {
        Thread t = new Thread(r, "VRFusion-ResolveHost");
        t.setDaemon(true);
        return t;
    });
    private Future<?> resolveWork; // main looper only
    private Runnable resolveDeadline;

    private volatile boolean isRunning = false;
    private final PcTrackingLease pcTrackingLease = new PcTrackingLease();
    // Android startIds protect stopSelfResult; only accepted tracking intents
    // supersede an asynchronous resolver callback.
    private final PcTrackingLease.StartOrder startOrder = new PcTrackingLease.StartOrder();
    private static final TrackingStartStatus TRACKING_STATUS=new TrackingStartStatus();
    private final Object trackingStatusOwner=new Object();
    static TrackingStartStatus.Phase trackingStartPhase(){
        VRFusionService s=activeService;
        return TRACKING_STATUS.read(s==null?null:s.trackingStatusOwner,
                s!=null&&s.isRunning,SystemClock.elapsedRealtime());
    }
    /** Main-looper, local owner observation only; no token, network or lease renewal. */
    static LocalHandoffStatus.Tracking localTrackingForHandoff(){
        if(Looper.myLooper()!=Looper.getMainLooper())return LocalHandoffStatus.Tracking.UNKNOWN;
        VRFusionService s=activeService;
        if(s==null)return isServiceActive?LocalHandoffStatus.Tracking.UNKNOWN:LocalHandoffStatus.Tracking.INACTIVE;
        synchronized(s){
            if(activeService!=s)return LocalHandoffStatus.Tracking.UNKNOWN;
            if(s.startOrder.pending())return LocalHandoffStatus.Tracking.TRANSITION;
            if(s.isRunning||isServiceActive||s.pcTrackingLease.isPcOwned()||s.audioDuplex!=null)return LocalHandoffStatus.Tracking.ACTIVE;
            return LocalHandoffStatus.Tracking.INACTIVE;
        }
    }
    private final Handler pcLeaseHandler = new Handler(Looper.getMainLooper());
    private final Runnable pcLeaseWatchdog = new Runnable() {
        @Override public void run() {
            if (!expirePcTrackingLease(SystemClock.elapsedRealtime())
                    && pcTrackingLease.isPcOwned() && (isRunning || startOrder.pending())) {
                pcLeaseHandler.postDelayed(this, 500L);
            }
        }
    };
    private synchronized boolean expirePcTrackingLease(long now) {
        if (!pcTrackingLease.expire(now)) return false;
        Log.i(TAG, "PC tracking lease expired; stopping owned service and video");
        int stoppedStartId = startOrder.latestStartId();
        stopTracking();
        MainActivity.pcSessionVideoStopped();
        stopSelfResult(stoppedStartId);
        return true;
    }
    private void schedulePcLeaseWatchdog() {
        pcLeaseHandler.removeCallbacks(pcLeaseWatchdog);
        if (pcTrackingLease.isPcOwned()) pcLeaseHandler.postDelayed(pcLeaseWatchdog, 500L);
    }

    /** Retire only the current resolver work; no join on the main looper. */
    private void retireResolution() {
        if(resolveDeadline!=null)pcLeaseHandler.removeCallbacks(resolveDeadline);
        resolveDeadline=null;
        if(resolveWork!=null)resolveWork.cancel(true);
        resolveWork=null;
        resolveExecutor.purge();
    }

    private boolean pcStartStillOwned(String token) {
        final long now = SystemClock.elapsedRealtime();
        if (pcTrackingLease.liveOwner(token, now)) return true;
        // A DNS completion must not activate an expired lease between watchdog ticks.
        if (!expirePcTrackingLease(now) && !isRunning && !pcTrackingLease.isPcOwned()) {
            stopTracking();
            stopSelfResult(startOrder.latestStartId());
        }
        return false;
    }
    private volatile AudioDuplex audioDuplex;
    private final Runnable audioLeaseWatchdog = new Runnable() {
        @Override public void run() { checkAudioLease(); }
    };
    private synchronized void checkAudioLease() {
        AudioDuplex audio=audioDuplex;
        if (audio==null) return;
        if (audio.expire(SystemClock.elapsedRealtime())) {
            Log.i(TAG,"PC audio lease expired; closing audio only");
            stopAudioSession();
        } else pcLeaseHandler.postDelayed(audioLeaseWatchdog,500L);
    }
    private volatile boolean isScreenOff = false;
    private final AudioWire.ScreenMicGate screenMicGate=new AudioWire.ScreenMicGate();
    private volatile boolean screenMicReceiverReady;
    private static final class CodecCapabilitySnapshot {
        static final CodecCapabilitySnapshot UNKNOWN =
                new CodecCapabilitySnapshot(HdrStatusTelemetry.DecoderCapabilities.UNKNOWN, "");
        final HdrStatusTelemetry.DecoderCapabilities hdr;
        final String fields;
        CodecCapabilitySnapshot(HdrStatusTelemetry.DecoderCapabilities hdr, String fields) {
            this.hdr = hdr;
            this.fields = fields;
        }
    }
    private volatile CodecCapabilitySnapshot codecCapabilities = CodecCapabilitySnapshot.UNKNOWN;
    private static final class DisplayCapabilitySnapshot {
        static final DisplayCapabilitySnapshot UNKNOWN=new DisplayCapabilitySnapshot("",null);
        final String fields;
        final int[] hdrTypes;
        DisplayCapabilitySnapshot(String fields,int[] hdrTypes){this.fields=fields;this.hdrTypes=hdrTypes==null?null:hdrTypes.clone();}
    }
    private final DisplayRefreshTelemetry.TimedCache<DisplayCapabilitySnapshot> displayCapabilityCache=
            new DisplayRefreshTelemetry.TimedCache<>(1000L);
    private volatile boolean displayCacheEnabled;
    private DisplayManager displayManager;
    private void updateLandscapeOrientation() {
        if (displayManager == null) return;
        try {
            Display display = displayManager.getDisplay(Display.DEFAULT_DISPLAY);
            if (display == null) return;
            int rot = display.getRotation();
            if (rot == android.view.Surface.ROTATION_270 || rot == android.view.Surface.ROTATION_90) {
                boolean flipped = (rot == android.view.Surface.ROTATION_270);
                synchronized(curQuat){
                    if(activeService!=this||!gyroFreshness.changeLandscape(flipped,SystemClock.elapsedRealtimeNanos()))return;
                    isLandscapeFlipped=flipped;
                    // Both axes change sign: an old transformed gyro cannot be
                    // paired with the next landscape quaternion, even if fresh.
                    poseLandscape=null;
                    lastLocalWx=lastLocalWy=lastLocalWz=0f;
                    curGyro[0]=curGyro[1]=curGyro[2]=0f;
                    lastSendNanos=0L;
                    // A calibration flag burst belongs to its committed pose,
                    // not the old landscape after this boundary. A reliable
                    // new horizontal recenter will arm its own ten packets.
                    recenterFlagPackets.clear();
                    // Recenter is intentional for the new sensor frame. Keep
                    // its request in the same commit fence as the orientation;
                    // a stale service cannot consume another tracking lifetime.
                    if(isRunning)autoRecenter.manualRequest(needRecenter);
                    else needRecenter.request();
                    clearStillnessMotionLocked();
                }
            }
        } catch (RuntimeException ignored) {}
    }

    private final DisplayManager.DisplayListener displayListener=new DisplayManager.DisplayListener(){
        private void invalidate(int id){if(id==Display.DEFAULT_DISPLAY){displayCapabilityCache.invalidate();updateLandscapeOrientation();}}
        @Override public void onDisplayAdded(int id){invalidate(id);}
        @Override public void onDisplayRemoved(int id){invalidate(id);}
        @Override public void onDisplayChanged(int id){invalidate(id);}
    };
    private DisplayCapabilitySnapshot displayCapabilities(){
        if(activeService!=this)return DisplayCapabilitySnapshot.UNKNOWN;
        final boolean cached=displayCacheEnabled;
        java.util.function.Supplier<DisplayCapabilitySnapshot> read=()->new DisplayCapabilitySnapshot(
                displayCapabilityStatus(this),AndroidHdrCapabilities.displayTypes(this));
        DisplayCapabilitySnapshot value=cached?displayCapabilityCache.get(SystemClock::elapsedRealtime,read)
                :displayCapabilityCache.getUncached(SystemClock::elapsedRealtime,read);
        return value==null||activeService!=this||cached!=displayCacheEnabled?DisplayCapabilitySnapshot.UNKNOWN:value;
    }
    private DisplayRefreshTelemetry.DriverDisplayReceipt driverDisplayReceipt;
    private volatile long driverDisplayNextPoll;
    private volatile long driverDisplayGeneration;
    private volatile boolean driverDisplayPollQueued;


    private final float[] curQuat = new float[]{1.0f, 0.0f, 0.0f, 0.0f};
    private final float[] curGyro = new float[]{0.0f, 0.0f, 0.0f};
    private final float[] curRotMat = new float[]{1,0,0, 0,1,0, 0,0,1};
    // Candidate arrays belong to the sensor HandlerThread; invalid samples never publish them.
    private final float[] candidateRotMat = new float[9];
    private final float[] correctedRotMat = new float[9];
    // Guarded by curQuat: stop/start invalidates in-flight work and old queued sensor events.
    private final VideoSession.RecenterRequest.SensorEpoch sensorEpoch = new VideoSession.RecenterRequest.SensorEpoch();
    // Guarded by the service lock, like sensor registration itself.
    private final SensorRateTransition sensorRate = new SensorRateTransition();
    private float rollCorrection;
    private boolean poseInverted;
    private float lastLocalWx, lastLocalWy, lastLocalWz;
    // Confined to curQuat; cleared with the sensor epoch. Never age gyro by packet time.
    private final GyroFreshness gyroFreshness = new GyroFreshness(VRFusionService.isLandscapeFlipped);
    private GyroFreshness.LandscapeStamp poseLandscape; // exact committed pose under curQuat
    private final RotationSourceStatus rotationSource = new RotationSourceStatus(); // curQuat lock
    // Actual accepted rotation basis for the local brightness-only diagnostic.
    // These fields never participate in pose, audio, packet or rate policy.
    private Object stillnessBasis;
    private long stillnessGeneration=VideoSession.RecenterRequest.SensorEpoch.INVALID;
    private boolean stillnessAccepted,stillnessFlip,stillnessRoll,stillnessLandscape;
    // P4 local advisory only, under curQuat. Distinct from corrected pose
    // and stillness basis; software recenter/flip/roll do not change raw yaw.
    private final CableTurnEstimate cableTurn = new CableTurnEstimate();
    private Object cableSensorEpoch,cableTurnOwner;

    private float yawOffset = 0.0f;
    private volatile boolean hasInitialYaw = false;
    private final VideoSession.RecenterRequest needRecenter = new VideoSession.RecenterRequest();
    // The sensor HandlerThread owns these buffers; DatagramSocket.send is synchronous.
    private final float[] sensorRotationMatrix = new float[9];
    private final byte[] packetBuffer = new byte[KvriPacket.SIZE];
    private final DatagramPacket imuDatagram = new DatagramPacket(packetBuffer, KvriPacket.SIZE);
    private long packetCounter = 0;
    private volatile long lastSendNanos = 0;
    private long lastImuStampUs; // sensor-thread confined; do not reset on screen power policy

    // Public state for UI
    public static volatile boolean isServiceActive = false;
    public static volatile boolean isLandscapeFlipped = false;
    public static volatile long activePackets = 0;
    public static volatile float yawDeg = 0;
    public static volatile float pitchDeg = 0;
    public static volatile float rollDeg = 0;
    public static volatile int batteryPercent = 100;
    public static volatile boolean invertRoll = false;
    public static volatile boolean flipYaw180 = false; // Default false: looking straight ahead at 0 deg Yaw
    static volatile boolean langEn = languageDefault();
    private UiStrings uiStrings;

    private static boolean languageDefault() {
        return !"ru".equals(java.util.Locale.getDefault().getLanguage());
    }

    static UiLanguageChoice savedLanguageChoice(Context context) {
        android.content.SharedPreferences prefs = context.getSharedPreferences("vr_settings", MODE_PRIVATE);
        try {
            return UiLanguageChoice.fromStored(prefs.contains("lang_en") ? prefs.getBoolean("lang_en", false) : null);
        } catch (ClassCastException invalidLegacyValue) {
            return UiLanguageChoice.SYSTEM;
        }
    }

    static void loadLanguage(Context context) {
        langEn = savedLanguageChoice(context).english(languageDefault());
    }

    /** Local choice affects the next opening; no active service or global locale mutation. */
    static boolean saveLocalLanguageChoice(Context context, UiLanguageChoice choice) {
        if (choice == null || trackingBusy()) return false;
        android.content.SharedPreferences.Editor editor = context.getSharedPreferences("vr_settings", MODE_PRIVATE).edit();
        Boolean value = choice.storedValue();
        if (value == null) editor.remove("lang_en"); else editor.putBoolean("lang_en", value);
        editor.apply();
        return true;
    }
    public static volatile VRFusionService activeService = null;
    private static final VideoSession.RecenterRequest staticNeedRecenter = new VideoSession.RecenterRequest();
    private static final VideoSession.AutoRecenter autoRecenter = new VideoSession.AutoRecenter();
    private final VideoSession.RecenterRequest.PacketFlags recenterFlagPackets =
            new VideoSession.RecenterRequest.PacketFlags();

    public static void requestRecenter() {
        autoRecenter.manualRequest(staticNeedRecenter);
        retireStillnessMotion();
    }
    static VideoSession.AutoRecenter.Epoch autoRecenterEpoch() {
        return isServiceActive ? autoRecenter.eligible() : null;
    }
    static boolean requestAutoRecenter(VideoSession.AutoRecenter.Epoch epoch) {
        boolean accepted=isServiceActive && autoRecenter.tryRequest(epoch, staticNeedRecenter);
        if(accepted)retireStillnessMotion();
        return accepted;
    }

    /** Explicit local diagnostic owner; no service/connection activation. */
    boolean ownsPlaybackDiagnostic(AudioDuplex expected){return activeService==this&&isRunning&&audioDuplex==expected;}
    static AudioDuplex.PlaybackDiagnostic beginLocalPlaybackDiagnostic(){
        VRFusionService s=activeService;
        AudioDuplex audio=s==null?null:s.audioDuplex;
        return s!=null&&activeService==s&&s.isRunning&&audio!=null?audio.beginPlaybackDiagnostic():null;
    }

    static AudioDuplex.PlaybackRouteRequest beginLocalPlaybackRoute(){
        VRFusionService s=activeService;AudioDuplex audio=s==null?null:s.audioDuplex;
        return s!=null&&audio!=null&&s.ownsPlaybackDiagnostic(audio)?audio.beginPlaybackRoute():null;
    }

    /** Local settings-only count snapshot; no listener, route or permission mutation. */
    static AudioWire.AgeDrops.Snapshot localAudioAgeDrops(){
        VRFusionService s=activeService;
        AudioDuplex audio=s==null?null:s.audioDuplex;
        return s!=null&&s.ownsPlaybackDiagnostic(audio)&&audio!=null?audio.localAgeDrops():null;
    }

    /** Display actual local streaming state, not the last requested toggle. */
    public static boolean isMicActive() {
        VRFusionService service = activeService;
        AudioDuplex audio = service == null ? null : service.audioDuplex;
        return service != null && service.isRunning && audio != null && audio.micChannels() > 0;
    }

    /** Main-looper only: a pending/owned session must not be disrupted by the updater. */
    static boolean trackingBusy() {
        VRFusionService service = activeService;
        return isServiceActive || (service != null && (service.isRunning
                || service.startOrder.pending() || service.pcTrackingLease.isPcOwned()));
    }

    /** Empty when there is no active tracking destination. */
    public static String getTrackingDestination() {
        VRFusionService service = activeService;
        InetAddress address = service != null && service.isRunning ? service.pcAddress : null;
        return address == null ? "" : address.getHostAddress();
    }

    // One ordered sender avoids reordering rapid camera selections. Never route
    // an inactive/stale phone's command to an unrelated PC.
    private static final ExecutorService driverCommandExecutor = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "VRFusion-DriverCommands");
        t.setDaemon(true);
        return t;
    });
    private static DatagramSocket driverUdpSocket; // owned exclusively by driverCommandExecutor
    private static final class PendingDriverCmd {
        final VRFusionService service;
        final InetAddress address;
        final long generation;
        final String cmd;
        PendingDriverCmd(VRFusionService service, InetAddress address, long generation, String cmd) {
            this.service = service;
            this.address = address;
            this.generation = generation;
            this.cmd = cmd;
        }
    }
    private static final AtomicReference<PendingDriverCmd> pendingIpdShift = new AtomicReference<>();
    private static final AtomicBoolean ipdFlushQueued = new AtomicBoolean();

    private static DatagramSocket ensureDriverSocket() throws Exception {
        if (driverUdpSocket == null || driverUdpSocket.isClosed()) {
            driverUdpSocket = new DatagramSocket();
            driverUdpSocket.setSoTimeout(180);
        }
        return driverUdpSocket;
    }

    private static void resetDriverSocket() {
        if (driverUdpSocket != null) {
            try { driverUdpSocket.close(); } catch (Exception ignored) {}
            driverUdpSocket = null;
        }
    }

    private static void sendDriverPacket(VRFusionService service, InetAddress address,
            long generation, String driverCmd) {
        if (service != activeService || !service.isRunning
                || generation != service.driverDisplayGeneration || !address.equals(service.pcAddress)) return;
        try {
            DatagramSocket socket = ensureDriverSocket();
            byte[] data = driverCmd.getBytes("UTF-8");
            socket.send(new DatagramPacket(data, data.length, address, 9555));
        } catch (Exception ignored) {
            resetDriverSocket();
        }
    }

    static DisplayRefreshTelemetry.DriverDisplayState freshDriverDisplay() {
        return driverDisplayState(true);
    }

    /** Consume existing proof only; display overlays must not request packets. */
    static DisplayRefreshTelemetry.DriverDisplayState peekDriverDisplay() {
        return driverDisplayState(false);
    }

    private static DisplayRefreshTelemetry.DriverDisplayState driverDisplayState(boolean poll) {
        VRFusionService service = activeService;
        if (service == null) return null;
        synchronized(service) {
            if (activeService != service || !service.isRunning || service.pcAddress == null) return null;
            if(poll)service.scheduleDriverDisplayPoll();
            DisplayRefreshTelemetry.DriverDisplayReceipt receipt=service.driverDisplayReceipt;
            return receipt==null?null:receipt.currentAt(service.pcAddress,service.driverDisplayGeneration,SystemClock.elapsedRealtime());
        }
    }

    public static int getCameraAppliedMode() {
        DisplayRefreshTelemetry.DriverDisplayState state = freshDriverDisplay();
        return state == null ? -1 : state.cameraMode;
    }

    public static int getAppliedEyeShift() {
        DisplayRefreshTelemetry.DriverDisplayState state = freshDriverDisplay();
        return state == null ? Integer.MIN_VALUE : state.shift;
    }

    public static boolean isCameraReady() {
        DisplayRefreshTelemetry.DriverDisplayState state = freshDriverDisplay();
        return state != null && state.cameraMode != 0 && state.cameraReady;
    }

    private synchronized void resetDriverDisplayState() {
        driverDisplayGeneration++;
        driverDisplayReceipt = null;
        driverDisplayNextPoll = 0;
    }

    private synchronized void scheduleDriverDisplayPoll() {
        final long now = SystemClock.elapsedRealtime();
        final InetAddress address = pcAddress;
        if (!isRunning || address == null || driverDisplayPollQueued || now < driverDisplayNextPoll) return;
        driverDisplayNextPoll = now + 500;
        driverDisplayPollQueued = true;
        final long generation = driverDisplayGeneration;
        driverCommandExecutor.execute(() -> {
            try {
                if (activeService != this || !isRunning || generation != driverDisplayGeneration || !address.equals(pcAddress)) return;
                DisplayRefreshTelemetry.DriverDisplayReceipt receipt=DriverDisplayQuery.query(address,9555,generation,SystemClock::elapsedRealtime);
                // Publish atomically with selection reset and only for the current peer.
                // A failed poll leaves the prior receipt to its original TTL.
                synchronized(this) {
                    if (receipt!=null && activeService==this && isRunning
                            && receipt.currentAt(pcAddress,driverDisplayGeneration,SystemClock.elapsedRealtime())!=null) {
                        driverDisplayReceipt=receipt;
                    }
                }
            } finally { driverDisplayPollQueued = false; }
        });
    }

    public static void sendUdpToDriver(final String driverCmd) {
        if (driverCmd == null) return;
        final VRFusionService service = activeService;
        final InetAddress address = service != null && service.isRunning ? service.pcAddress : null;
        if (address == null) return;
        final long generation = service.driverDisplayGeneration;
        if (driverCmd.startsWith("SET_IPD_SHIFT ")) {
            pendingIpdShift.set(new PendingDriverCmd(service, address, generation, driverCmd));
            if (ipdFlushQueued.compareAndSet(false, true)) {
                driverCommandExecutor.execute(() -> {
                    for (;;) {
                        ipdFlushQueued.set(false);
                        PendingDriverCmd next = pendingIpdShift.getAndSet(null);
                        if (next == null) break;
                        sendDriverPacket(next.service, next.address, next.generation, next.cmd);
                        if (pendingIpdShift.get() == null || !ipdFlushQueued.compareAndSet(false, true)) break;
                    }
                });
            }
            return;
        }
        driverCommandExecutor.execute(() -> sendDriverPacket(service, address, generation, driverCmd));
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
                // Publish privacy revocation before taking a connection or sensor lock.
                service.updateScreenMic(false);
                service.isScreenOff = true;
                MainActivity.videoScreenChanged(false);
                // Even a no-op sensor rate transition after screen-off
                // retires the local reference. Wake never re-arms it.
                synchronized(service.curQuat){service.retireCableTurnLocked();}
                service.displayCapabilityCache.invalidate();
                service.applyPowerSavingPolicy(true);
            } else if (Intent.ACTION_SCREEN_ON.equals(action)) {
                service.updateScreenMic(service.screenMicInteractiveUnlocked()); // no automatic rearm
                service.displayCapabilityCache.invalidate();
                service.isScreenOff = false;
                service.applyPowerSavingPolicy(false);
                MainActivity.videoScreenChanged(true);
            } else if (Intent.ACTION_USER_PRESENT.equals(action)) {
                // A service started behind the keyguard may not receive another SCREEN_ON.
                // Unlock only makes a local gesture eligible; it never grants an approval.
                service.updateScreenMic(service.screenMicInteractiveUnlocked());
            } else if (PowerManager.ACTION_POWER_SAVE_MODE_CHANGED.equals(action)) {
                service.displayCapabilityCache.invalidate();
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
            final String raw;
            try { raw = intent.getStringExtra("cmd"); }
            catch(RuntimeException invalidExtra){ return; }
            String cmd = TcpCommandLine.validateBroadcastCommand(raw);
            if (cmd != null) service.handleRemoteCommand(cmd);
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();
        Log.i(TAG, "VRFusion build=" + BUILD_ID);
        activeService = this;
        TRACKING_STATUS.install(trackingStatusOwner,SystemClock.elapsedRealtime());
        loadLanguage(this);
        MainActivity.loadPlaybackGain(this);
        uiStrings = new UiStrings(this);
        createNotificationChannel();
        try {
            SharedPreferences prefs = getSharedPreferences("vr_settings", Context.MODE_PRIVATE);
            invertRoll = prefs.getBoolean("invert_roll", false);
            flipYaw180 = prefs.getBoolean("flip_yaw_180", false);
        } catch (Throwable ignored) {}

        PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
        if (pm != null) {
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "VRFusion::ServiceWakeLock");
            wakeLock.setReferenceCounted(false);
        }

        wifiLock = BestEffortWifiLock.create(() -> {
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm == null) return null;
            int mode = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
                    ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
            final WifiManager.WifiLock lock = wm.createWifiLock(mode, "VRFusion::WifiLock");
            if (lock == null) return null;
            return new BestEffortWifiLock.Lock() {
                public void configure() { lock.setReferenceCounted(false); }
                public boolean isHeld() { return lock.isHeld(); }
                public void acquire() { lock.acquire(); }
                public void release() { lock.release(); }
            };
        });

        sensorManager = (SensorManager) getSystemService(Context.SENSOR_SERVICE);
        if (sensorManager != null) {
            rotVectorSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR);
            if (rotVectorSensor == null) {
                rotVectorSensor = sensorManager.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR);
            }
            gyroSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GYROSCOPE);
        }

        sensorThread = new HandlerThread("VRFusionSensorThread", Process.THREAD_PRIORITY_URGENT_DISPLAY);
        sensorThread.start();
        sensorHandler = new Handler(sensorThread.getLooper());

        IntentFilter filter = new IntentFilter();
        filter.addAction(Intent.ACTION_SCREEN_OFF);
        filter.addAction(Intent.ACTION_SCREEN_ON);
        filter.addAction(Intent.ACTION_USER_PRESENT);
        filter.addAction(Intent.ACTION_BATTERY_CHANGED);
        filter.addAction(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED);
        try {
            registerReceiver(screenStateReceiver, filter);
            screenMicReceiverReady=true;
        } catch(RuntimeException unavailable){Log.w(TAG,"Screen receiver unavailable; microphone disabled");}
        // Register first, then sample current state on the same main looper.
        // No service START can create an audio peer before onCreate returns.
        boolean interactive=false;
        try { interactive=pm!=null&&pm.isInteractive(); } catch(RuntimeException unavailable) { /* fail closed */ }
        isScreenOff=!interactive;
        screenMicGate.initialize(screenMicReceiverReady&&interactive&&screenMicInteractiveUnlocked());
        try {
            displayManager=getSystemService(DisplayManager.class);
            if(displayManager!=null){displayManager.registerDisplayListener(displayListener,pcLeaseHandler);displayCacheEnabled=true;updateLandscapeOrientation();}
        }catch(RuntimeException ignored){displayCacheEnabled=false;}

        IntentFilter cmdFilter = new IntentFilter("com.vrfusion.COMMAND");
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(commandReceiver, cmdFilter, Context.RECEIVER_EXPORTED);
        } else {
            registerReceiver(commandReceiver, cmdFilter);
        }

        // MediaCodecList is a one-time read-only device survey, not part of the polling
        // path or UI thread. Until complete, omit codec fields rather than guessing.
        new Thread(() -> {
            HdrStatusTelemetry.DecoderCapabilities hdr = AndroidHdrCapabilities.inspectHardwareHevc(
                    StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
            String fields = AndroidCodecCapabilities.inspect()
                    + AndroidHdrCapabilities.inspectDolbyDecoders(StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT)
                    + AndroidHdrCapabilities.inspectP81();
            codecCapabilities = new CodecCapabilitySnapshot(hdr, fields);
        },
                "VRFusion-HdrCapabilities").start();
    }

    private synchronized void applyPowerSavingPolicy(boolean screenOff) {
        if (!isRunning || sensorManager == null) return;
        int delay = screenOff ? SensorManager.SENSOR_DELAY_GAME : SensorManager.SENSOR_DELAY_FASTEST;
        SensorRateTransition.Result result = sensorRate.transition(delay, new SensorRateTransition.Port() {
            public void retire() {
                synchronized (curQuat) {
                    sensorEpoch.stop();
                    rotationSource.stop();
                    clearStillnessMotionLocked();
                    retireCableTurnLocked();cableSensorEpoch=null;
                    // Preserve last calibrated pose/yaw and pending recenter requests.
                    // Invalidate only old delivery timing and angular-velocity evidence.
                    lastSendNanos = 0;
                    lastLocalWx = lastLocalWy = lastLocalWz = 0f;
                    gyroFreshness.reset();poseLandscape=null;
                    curGyro[0] = curGyro[1] = curGyro[2] = 0f;
                }
            }
            public void unregister() { sensorManager.unregisterListener(VRFusionService.this); }
            public boolean register(int rate) { return registerTrackingSensors(rate); }
            public void publish() {
                synchronized (curQuat) {
                    long started=SystemClock.elapsedRealtimeNanos();
                    sensorEpoch.start(started);
                    rotationSource.start(sensorEpoch.capture(started));
                    clearStillnessMotionLocked();
                    retireCableTurnLocked();cableSensorEpoch=new Object();
                }
            }
        });
        if (result == SensorRateTransition.Result.CHANGED) {
            Log.i(TAG, "Power policy updated: screenOff=" + screenOff + ", delay=" + sensorRate.activeDelay());
        } else if (result == SensorRateTransition.Result.REFENCED) {
            Log.i(TAG, "Power policy refreshed sensor epoch without re-registration");
        } else if (result == SensorRateTransition.Result.RESTORED) {
            Log.w(TAG, "Sensor rate change unavailable; previous registration restored");
        } else if (result == SensorRateTransition.Result.FAILED || result == SensorRateTransition.Result.INACTIVE) {
            Log.w(TAG, "Sensor rate registration unavailable; stopping tracking");
            int stoppedStartId = startOrder.latestStartId();
            stopTracking();
            stopSelfResult(stoppedStartId);
        }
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
        notifIntent.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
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
        startOrder.observe(startId);
        if (intent == null) return START_NOT_STICKY;

        String action = intent.getAction();
        // A locally selected companion is not a primary HMD. Refuse all
        // service intents while it owns the role; never activate sensors/mic.
        if (CompanionRole.active()) {
            if(!isRunning&&!startOrder.pending()&&!pcTrackingLease.isPcOwned()){
                safeStartTrackingForeground(buildNotification(uiStrings.get(R.string.notification_tracking_not_started)), false);
                stopSelfResult(startId);
            }
            return START_NOT_STICKY;
        }
        if (ACTION_STOP.equals(action)) {
            long stopToken=intent.getLongExtra(MainActivity.EXTRA_VIDEO_STOP,0);
            if(stopToken!=0&&!MainActivity.isManualStopPending(stopToken)) {
                if(!isRunning&&!pcTrackingLease.isPcOwned()&&!startOrder.pending()) {
                    stopSelfResult(startId); // stale START/STOP must not leave an empty service alive
                    return START_NOT_STICKY;
                }
                return pcTrackingLease.isPcOwned()?START_NOT_STICKY:START_STICKY;
            }
            ImuTrafficPriority.LOCAL_CONSENT.clear();
            TRACKING_STATUS.clear(trackingStatusOwner);
            stopTracking();
            MainActivity.videoLocalStopAcknowledged(stopToken);
            stopSelfResult(startId);
            return START_NOT_STICKY;
        }

        // Only explicit tracking starts may read a destination or change
        // ownership. An unknown/non-null Intent (including null action)
        // must not become an independent manual start.
        if (!ACTION_START.equals(action) && !ACTION_PC_START.equals(action)) {
            PcTrackingLease.StartOrder.RejectedAction rejected =
                    startOrder.rejectedAction(isRunning, pcTrackingLease.isPcOwned());
            if (rejected == PcTrackingLease.StartOrder.RejectedAction.RETIRE_IDLE) {
                // Match invalid PC_START retirement: satisfy a possible
                // startForegroundService obligation, then retire only this
                // exact Android startId (a newer queued start wins).
                safeStartTrackingForeground(buildNotification(uiStrings.get(R.string.notification_tracking_not_started)), false);
                stopSelfResult(startId);
                return START_NOT_STICKY;
            }
            // Controls may affect an existing or pending tracking session, but
            // cannot themselves create one or leave an empty sticky service.
            if (ACTION_RECENTER.equals(action)) {
                recenterOrientation();
            } else if (ACTION_TOGGLE_MIC.equals(action)) {
                // Exported service intents are not proof of a visible local user gesture.
                AudioDuplex audio=audioDuplex;if(audio!=null)audio.muteLocalMic();
            }
            return rejected == PcTrackingLease.StartOrder.RejectedAction.KEEP_PC ? START_NOT_STICKY : START_STICKY;
        }

        String rawIp = intent.getStringExtra(EXTRA_IP);
        String ip = TrackingDestination.normalize(rawIp);
        if(ip==null){
            // Reject before claiming ownership, starting sensors/audio or
            // replacing an active or pending destination. No implicit PC.
            PcTrackingLease.StartOrder.RejectedAction rejected =
                    startOrder.rejectedAction(isRunning,pcTrackingLease.isPcOwned());
            if(rejected==PcTrackingLease.StartOrder.RejectedAction.RETIRE_IDLE){
                TRACKING_STATUS.invalidIdle(trackingStatusOwner,SystemClock.elapsedRealtime());
                safeStartTrackingForeground(buildNotification(uiStrings.get(R.string.notification_invalid_destination)),false);
                stopSelfResult(startId);
                return START_NOT_STICKY;
            }
            return rejected==PcTrackingLease.StartOrder.RejectedAction.KEEP_PC?START_NOT_STICKY:START_STICKY;
        }
        String pcToken = intent.getStringExtra(EXTRA_PC_SESSION);
        boolean pcStart = ACTION_PC_START.equals(action);
        InetAddress current = pcAddress;
        String displayAddress = current != null ? current.getHostAddress() : ip;
        InetAddress numericIp = parseNumericIp(ip);

        if (pcStart) {
            // The accepted but unresolved destination is already owned. A retry
            // may renew only that target, not replace it before DNS completes.
            boolean pending = startOrder.pending();
            boolean sameDestination = pending ? startOrder.matchesPendingTarget(ip) : !isRunning;
            if (!pending && isRunning) {
                sameDestination = numericIp != null
                        ? numericIp.equals(current)
                        : PcTrackingLease.StartOrder.sameTarget(ip,pcRequestedHost);
            }
            if (!PcTrackingLease.validToken(pcToken)) {
                if (!isRunning && !startOrder.pending()) {
                    safeStartTrackingForeground(buildNotification(uiStrings.get(R.string.notification_tracking_not_started)), false);
                    stopSelfResult(startId);
                }
                return pcTrackingLease.isPcOwned() ? START_NOT_STICKY : START_STICKY;
            }
            PcTrackingLease.Claim claim;
            synchronized(this) {
                claim = pcTrackingLease.claim(pcToken, sameDestination,SystemClock.elapsedRealtime());
            }
            if (claim == PcTrackingLease.Claim.MANUAL) {
                // Borrow only a resolved independent tracker. A pending manual
                // start/retarget must not lend audio before its destination is settled.
                if (startOrder.canBorrowManual(isRunning && current != null)) {
                    Log.i(TAG, "PC launcher using independent manual tracking");
                    startAudioSession(pcToken);
                }
                return START_STICKY;
            }
            if (claim != PcTrackingLease.Claim.OWNED) {
                Log.w(TAG, "Refusing to replace existing tracking owner or destination");
                if (!isRunning && !startOrder.pending()) {
                    safeStartTrackingForeground(buildNotification(uiStrings.get(R.string.notification_tracking_not_started)), false);
                    stopSelfResult(startId);
                }
                return pcTrackingLease.isPcOwned() ? START_NOT_STICKY : START_STICKY;
            }
            if (pending) {
                // Same owner and normalized target: claim renewed the lease.
                // Keep the accepted resolver ticket instead of queuing another lookup.
                schedulePcLeaseWatchdog();
                return START_NOT_STICKY;
            }
            if(isRunning&&sameDestination){
                // Same current owner/target is a retry, not a new video/camera session.
                startAudioSession(pcToken);
                schedulePcLeaseWatchdog();
                return START_NOT_STICKY;
            }
        } else {
            // An untagged delayed start cannot convert an active or pending
            // PC-owned service into an independent manual service.
            if (pcTrackingLease.isPcOwned() && (isRunning || startOrder.pending())) return START_NOT_STICKY;
            synchronized(this) {
                pcTrackingLease.manualStart();
                stopAudioSession();
            }
        }
        // A newly accepted tracking start takes priority over a readback
        // diagnostic before foreground setup or asynchronous name resolution.
        // Only a new, explicit local manual Start with the process-owned
        // ticket and exact private IPv4 can request a socket hint. Exported
        // Service intents, PC starts, pending/duplicate starts and DNS cannot.
        boolean imuPriorityRequested=false;
        if(!pcStart&&!isRunning&&!startOrder.pending()&&numericIp!=null){
            try{imuPriorityRequested=ImuTrafficPriority.LOCAL_CONSENT.take(intent.getStringExtra(EXTRA_IMU_PRIORITY),ip,SystemClock.elapsedRealtime());}
            catch(RuntimeException invalidTicket){/* exported malformed extra cannot enable the hint */}
        }
        ImuTrafficPriority.LOCAL_CONSENT.clear();
        // The newly accepted intent supersedes any previous unresolved one,
        // even if its own foreground/setup attempt subsequently fails.
        startOrder.cancel();
        retireResolution();
        MainActivity.trackingStartAccepted();
        final TrackingStartStatus.Attempt statusAttempt=TRACKING_STATUS.begin(trackingStatusOwner,SystemClock.elapsedRealtime());
        // An accepted Start has an explicit, validated destination.
        if (!safeStartTrackingForeground(buildNotification(uiStrings.get(R.string.notification_starting, displayAddress, imuPort)), false)) {
            TRACKING_STATUS.failBeforeBind(trackingStatusOwner,statusAttempt,SystemClock.elapsedRealtime());
            if (!isRunning) {
                stopTracking();
                stopSelfResult(startId);
            }
            return START_NOT_STICKY;
        }
        String targetHost = ip;
        final long ticket = startOrder.begin(targetHost);
        TRACKING_STATUS.bind(trackingStatusOwner,statusAttempt,ticket,numericIp==null,SystemClock.elapsedRealtime());
        InetAddress immediateDestination = numericIp;
        if (immediateDestination != null) {
            startOrder.finish(ticket);
            return finishStartCommand(action, pcStart, pcToken, targetHost, immediateDestination, startId,imuPriorityRequested,statusAttempt,ticket);
        }
        // DNS runs off the looper, but its result has a bounded receipt even
        // for independent/manual tracking. Native lookups need not be interruptible.
        if (pcStart) schedulePcLeaseWatchdog();
        final String hostToResolve = targetHost;
        final Consumer<InetAddress> complete = destination -> {
            boolean timely=startOrder.resolutionCurrent(ticket,SystemClock.elapsedRealtime());
            if (activeService != this || !startOrder.finish(ticket)) return;
            retireResolution();
            if (pcStart && !pcStartStillOwned(pcToken)) return;
            if (destination == null || !timely) {
                TRACKING_STATUS.failed(trackingStatusOwner,statusAttempt,ticket,true,SystemClock.elapsedRealtime());
                if (!isRunning) {
                    stopTracking();
                    stopSelfResult(startOrder.latestStartId());
                } else {
                    // Failed retarget leaves the existing tracking destination intact.
                    InetAddress activeAddress = pcAddress;
                    if (activeAddress != null) safeStartTrackingForeground(
                            buildNotification(uiStrings.get(R.string.notification_tracking, activeAddress.getHostAddress(), imuPort)), isMicActive());
                }
                return;
            }
            finishStartCommand(action, pcStart, pcToken, hostToResolve, destination, startOrder.latestStartId(),false,statusAttempt,ticket);
        };
        if(!startOrder.armResolution(ticket,SystemClock.elapsedRealtime())) {
            complete.accept(null);
            return START_NOT_STICKY;
        }
        resolveDeadline=()->complete.accept(null);
        if(!pcLeaseHandler.postDelayed(resolveDeadline,PcTrackingLease.StartOrder.RESOLUTION_TIMEOUT_MS)) {
            complete.accept(null);
            return START_NOT_STICKY;
        }
        try {
            resolveWork=resolveExecutor.submit(() -> {
                InetAddress resolved = null;
                try {
                    if (NumericIp.canResolveHost(hostToResolve))
                        resolved=TrackingDestination.firstUsable(InetAddress.getAllByName(hostToResolve));
                } catch (Exception e) {
                    Log.w(TAG, "Cannot resolve requested tracking destination");
                }
                final InetAddress destination = resolved;
                pcLeaseHandler.post(() -> complete.accept(destination));
            });
        } catch (RejectedExecutionException full) {
            complete.accept(null);
            return START_NOT_STICKY;
        }
        return pcStart ? START_NOT_STICKY : START_STICKY;
    }

    private int finishStartCommand(String action, boolean pcStart, String pcToken,
            String requestedHost, InetAddress destination, int startId,boolean imuPriorityRequested,
            TrackingStartStatus.Attempt statusAttempt,long ticket) {
        if (pcStart && !pcStartStillOwned(pcToken)) return START_NOT_STICKY;
        TRACKING_STATUS.installing(trackingStatusOwner,statusAttempt,ticket,SystemClock.elapsedRealtime());
        if (!startTracking(requestedHost, destination,imuPriorityRequested,statusAttempt,ticket)) {
            if (pcStart) synchronized(this) {pcTrackingLease.release(pcToken);}
            stopSelfResult(startId);
            return START_NOT_STICKY;
        }
        // Native sensor/socket setup can itself cross the lease deadline.
        if (pcStart && !pcStartStillOwned(pcToken)) return START_NOT_STICKY;
        TRACKING_STATUS.active(trackingStatusOwner,statusAttempt,ticket,SystemClock.elapsedRealtime());
        if (pcStart) startAudioSession(pcToken);
        if (ACTION_START.equals(action) || pcStart) {
            resetDriverDisplayState();
            // Lens geometry persists, but do not unexpectedly reactivate a
            // room-facing Kinect camera from the previous PC session.
            MainActivity.setRemoteCamMode(0);
            MainActivity.explicitVideoStart();
        }
        InetAddress activeAddress = pcAddress;
        if (activeAddress != null) {
            safeStartTrackingForeground(buildNotification(uiStrings.get(R.string.notification_tracking, activeAddress.getHostAddress(), imuPort)), isMicActive());
        }
        schedulePcLeaseWatchdog();
        if (pcTrackingLease.isPcOwned()) {
            return START_NOT_STICKY; // never resurrect an unowned PC lease
        }
        return START_STICKY;
    }

    private static InetAddress parseNumericIp(String value) {
        InetAddress v4 = NumericIp.parseV4(value);
        if (v4 != null) return v4;
        // On API 24–28 use byte-level validation, never getByName on the main looper.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return NumericIp.parseV6(value);
        // Keep the platform's public numeric-only API on Q and later.
        String v6 = NumericIp.ipv6Literal(value);
        if (v6 == null || !android.net.InetAddresses.isNumericAddress(v6)) return null;
        try { return android.net.InetAddresses.parseNumericAddress(v6); } catch (Exception ignored) { return null; }
    }

    private boolean registerTrackingSensors(int delay) {
        if (sensorManager == null) return false;
        boolean rotationRegistered = rotVectorSensor != null
                && sensorManager.registerListener(this, rotVectorSensor, delay, sensorHandler);
        if (gyroSensor != null) {
            sensorManager.registerListener(this, gyroSensor, delay, sensorHandler);
        }
        return rotationRegistered;
    }

    /** Called with the service lock. Update the epoch before publishing a changed peer. */
    private void updatePcAddress(InetAddress destination) {
        installSharing.select(destination);
        boolean changed=!java.util.Objects.equals(pcAddress,destination);
        tcpPeerEpoch.select(destination==null?null:destination.getHostAddress());
        // The previous selected binding is already retired; don't hold its
        // monitor across curQuat. An A->B->A retarget cannot carry a zero.
        if(changed)synchronized(curQuat){retireCableTurnLocked();}
        pcAddress=destination;
    }

    private static DatagramSocket createImuSocket() throws java.net.SocketException {
        DatagramSocket socket=new DatagramSocket();
        try{socket.setSendBufferSize(64*1024);return socket;}
        catch(java.net.SocketException|RuntimeException failure){socket.close();throw failure;}
    }

    private synchronized boolean startTracking(String requestedHost, InetAddress destination,boolean imuPriorityRequested,TrackingStartStatus.Attempt statusAttempt,long ticket) {
        if(CompanionRole.active())return false;
        if (destination == null) return isRunning;
        if (isRunning) {
            if (!destination.equals(pcAddress)) {
                if(imuPriorityAttempted){
                    // This hint belongs only to the initial selected peer. A
                    // failed set/get may still have marked that socket. Create
                    // a fresh default socket, close the old one BEFORE the new
                    // address is published; no mark can follow a retarget.
                    try{
                        DatagramSocket replacement=ImuTrafficPriority.unmarkedReplacement(imuSocket,new ImuTrafficPriority.SocketRoute<DatagramSocket>(){
                            public DatagramSocket fresh()throws java.net.SocketException{return createImuSocket();}
                            public void close(DatagramSocket socket){socket.close();}
                            public boolean closed(DatagramSocket socket){return socket.isClosed();}
                        });
                        imuSocket=replacement;
                        imuPriorityAttempted=false;
                        imuPriorityReadback=ImuTrafficPriority.Readback.OFF;
                    }catch(Exception unavailable){
                        Log.w(TAG,"IMU priority route retirement failed; stopping tracking");
                        TRACKING_STATUS.failed(trackingStatusOwner,statusAttempt,ticket,false,SystemClock.elapsedRealtime());
                        stopTracking();return false;
                    }
                }
                // A video socket has no authenticated tracking-lease identity
                // (USB forwarding in particular is loopback). A manual
                // retarget can leave that old socket alive, so do not re-arm
                // or let it trigger an automatic view change for the new PC.
                autoRecenter.suppress();
                resetDriverDisplayState();
            }
            updatePcAddress(destination);
            if (requestedHost != null && !requestedHost.isEmpty()) pcRequestedHost = requestedHost;
            return true;
        }

        try {
            updatePcAddress(destination);
            pcRequestedHost = requestedHost != null && !requestedHost.isEmpty()
                    ? requestedHost : destination.getHostAddress();
            imuSocket = createImuSocket();
            imuPriorityAttempted=imuPriorityRequested&&ImuTrafficPriority.privateV4(destination.getHostAddress());
            DatagramSocket selectedImu=imuSocket;
            imuPriorityReadback=ImuTrafficPriority.request(imuPriorityAttempted,new ImuTrafficPriority.SocketOptions(){
                public void set(int value)throws java.net.SocketException{selectedImu.setTrafficClass(value);}
                public int get()throws java.net.SocketException{return selectedImu.getTrafficClass();}
            });

            try {
                cmdSocket = new DatagramSocket(null);
                cmdSocket.setReuseAddress(true);
                cmdSocket.setReceiveBufferSize(32 * 1024);
                cmdSocket.bind(new InetSocketAddress(CMD_PORT));
                cmdThread = new Thread(new CommandWorker(this, cmdSocket), "VRFusion-UDP-Commands");
                cmdThread.setDaemon(true);
            } catch (Exception ce) {
                if (cmdSocket != null) cmdSocket.close();
                cmdSocket = null;
                cmdThread = null;
                Log.w(TAG, "Command UDP port " + CMD_PORT + " bind warning: " + ce.getMessage());
            }

            try {
                tcpCmdServer = new ServerSocket();
                tcpCmdServer.setReuseAddress(true);
                tcpCmdServer.bind(new InetSocketAddress(CMD_PORT));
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

            if (wakeLock != null && !wakeLock.isHeld()) wakeLock.acquire(WAKELOCK_TIMEOUT_MS);
            if (wifiLock != null && wifiLock.start() != BestEffortWifiLock.State.HELD)
                Log.w(TAG, "Optional Wi-Fi lock unavailable; tracking continues");

            int delay = isScreenOff ? SensorManager.SENSOR_DELAY_GAME : SensorManager.SENSOR_DELAY_FASTEST;
            if (!registerTrackingSensors(delay)) {
                throw new IllegalStateException("No rotation-vector sensor could be registered");
            }
            sensorRate.started(delay);

            // Both workers read isRunning. Publish a fresh sensor epoch before starting them.
            synchronized (curQuat) {
                long started=SystemClock.elapsedRealtimeNanos();
                sensorEpoch.start(started);
                rotationSource.start(sensorEpoch.capture(started));
                clearStillnessMotionLocked();
                retireCableTurnLocked();cableSensorEpoch=new Object();
                isRunning = true;
            }
            // Bind the new epoch before remote command workers can request recenter.
            autoRecenter.start(SystemClock.elapsedRealtime());
            if (cmdThread != null) cmdThread.start();
            if (tcpCmdThread != null) tcpCmdThread.start();
            isServiceActive = true;
            Log.i(TAG, "Tracking started wirelessly to " + destination.getHostAddress());
            return true;
        } catch (Exception e) {
            Log.e(TAG, "Error starting tracking", e);
            TRACKING_STATUS.failed(trackingStatusOwner,statusAttempt,ticket,false,SystemClock.elapsedRealtime());
            stopTracking();
            return false;
        }
    }

    private synchronized void stopTracking() {
        TRACKING_STATUS.stopResources(trackingStatusOwner);
        ImuTrafficPriority.LOCAL_CONSENT.clear();
        installSharing.select(null);
        // Cleanup is required even if startup failed before publishing isRunning.
        boolean stoppedPcOwner = pcTrackingLease.isPcOwned();
        startOrder.cancel();
        retireResolution();
        pcTrackingLease.clear();
        pcLeaseHandler.removeCallbacks(pcLeaseWatchdog);
        autoRecenter.stop();
        isServiceActive = false;
        synchronized (curQuat) {
            isRunning = false;
            sensorEpoch.stop();
            rotationSource.stop();
            clearStillnessMotionLocked();
            retireCableTurnLocked();cableSensorEpoch=null;
            hasInitialYaw = false;
            needRecenter.request();
            lastSendNanos = 0;
            recenterFlagPackets.clear();
            lastLocalWx = lastLocalWy = lastLocalWz = 0f;
            gyroFreshness.reset();poseLandscape=null;
            curGyro[0] = curGyro[1] = curGyro[2] = 0f;
            curRotMat[0] = 1f; curRotMat[1] = 0f; curRotMat[2] = 0f;
            curRotMat[3] = 0f; curRotMat[4] = 1f; curRotMat[5] = 0f;
            curRotMat[6] = 0f; curRotMat[7] = 0f; curRotMat[8] = 1f;
            curQuat[0] = 1f; curQuat[1] = 0f; curQuat[2] = 0f; curQuat[3] = 0f;
            rollCorrection = 0f;
            poseInverted = false;
        }
        resetDriverDisplayState();
        MainActivity.setRemoteCamMode(0);
        sensorRate.stopped();
        if (sensorManager != null) {
            try { sensorManager.unregisterListener(this); }
            catch (RuntimeException unavailable) { Log.w(TAG, "Sensor unregister unavailable during stop"); }
        }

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
        for (Socket client : activeTcpClients) {
            try { client.close(); } catch (Exception ignored) {}
        }
        activeTcpClients.clear();
        if (tcpCmdThread != null) {
            tcpCmdThread.interrupt();
            tcpCmdThread = null;
        }

        final PowerManager.WakeLock ownedWakeLock = wakeLock;
        if (ownedWakeLock != null && !BestEffortLockRelease.releaseAndVerify(new BestEffortLockRelease.Handle() {
            public boolean isHeld() { return ownedWakeLock.isHeld(); }
            public void release() { ownedWakeLock.release(); }
        })) {
            Log.w(TAG, "Service wake lock release uncertain");
        }
        if (wifiLock != null && wifiLock.stop() == BestEffortWifiLock.State.UNCERTAIN)
            Log.w(TAG, "Optional Wi-Fi lock release uncertain");

        DatagramSocket sender = imuSocket;
        imuSocket = null;
        imuPriorityAttempted=false;
        imuPriorityReadback=ImuTrafficPriority.Readback.OFF;
        updatePcAddress(null);
        pcRequestedHost = null;
        if (sender != null) sender.close();

        stopAudioSession();
        try { stopForeground(true); } catch (RuntimeException ignored) {}
        Log.i(TAG, "Tracking stopped");
        if (stoppedPcOwner) MainActivity.pcSessionVideoStopped();
    }

    private void recenterOrientation() {
        autoRecenter.manualRequest(needRecenter);
        synchronized(curQuat){
            if(activeService==this&&isRunning)clearStillnessMotionLocked();
        }
        Log.i(TAG, "Recenter requested");
    }

    private static String sanitizeForLog(String value) {
        int limit = Math.min(value.length(), 120);
        StringBuilder out = new StringBuilder(limit);
        for (int i = 0; i < limit; i++) {
            char c = value.charAt(i);
            out.append(c >= 0x20 && c < 0x7f ? c : '?');
        }
        if (value.length() > limit) out.append("...");
        return out.toString();
    }

    public void handleRemoteCommand(String cmd) {
        if (cmd == null) return;
        cmd = cmd.trim();
        if (cmd.isEmpty()) return;
        // Lease commands are accepted only by the selected-peer TCP path.
        // Never log their per-session opaque token.
        if (TcpCommandLine.isLeaseCommand(cmd)) return;
        Log.i(TAG, "Remote Command: " + sanitizeForLog(cmd));
        String[] parts = cmd.split("\\s+");
        String verb = parts[0].toUpperCase(Locale.ROOT);
        if ("RECENTER".equals(verb) && parts.length == 1) {
            requestRecenter();
        } else if ("FLIP_180".equals(verb) && parts.length == 1) {
            flipYaw180 = !flipYaw180;
            requestRecenter();
            saveSettings();
        } else if ("SET_FLIP".equals(verb)) {
            Boolean want = TcpCommandLine.booleanArgument(parts);
            if (want == null) return;
            if (flipYaw180 != want) {
                flipYaw180 = want;
                requestRecenter();
                saveSettings();
            }
        } else if ("TOGGLE_ROLL".equals(verb) && parts.length == 1) {
            invertRoll = !invertRoll;
            retireStillnessMotion();
            saveSettings();
        } else if ("SET_ROLL".equals(verb) || "ROLL_INV".equals(verb)) {
            Boolean want = TcpCommandLine.booleanArgument(parts);
            if (want == null) return;
            boolean changed=invertRoll!=want;
            invertRoll = want;
            if(changed)retireStillnessMotion();
            saveSettings();
        } else if ("SCALE".equals(verb)) {
            try {
                Float s = TcpCommandLine.finiteFloatArgument(parts);
                if (s != null) MainActivity.setRemoteEyeScale(s);
            } catch (Exception ignored) {}
        } else if ("OFFSET_Y".equals(verb)) {
            try {
                Integer off = TcpCommandLine.integerArgument(parts);
                if (off != null) MainActivity.setRemoteOffsetY(off);
            } catch (Exception ignored) {}
        } else if ("UI_SCALE".equals(verb)) {
            try {
                Float u = TcpCommandLine.finiteFloatArgument(parts);
                if (u != null) MainActivity.setRemoteUiScale(u);
            } catch (Exception ignored) {}
        } else if ("DIVIDER".equals(verb)) {
            try {
                Integer d = TcpCommandLine.integerArgument(parts);
                if (d != null) MainActivity.setRemoteDivider(d);
            } catch (Exception ignored) {}
        } else if ("IPD".equals(verb)) {
            try {
                Float valMm = TcpCommandLine.finiteFloatArgument(parts);
                if (valMm != null) {
                    // Approximate 1080p 6.5" panel total separation (~16 px/mm across both eyes -> 8 px/mm per eye).
                    int shift = Math.round((valMm - 63.0f) * 8.0f);
                    applyRemoteIpdShift(shift);
                }
            } catch (Exception ignored) {}
        } else if ("IPD_SHIFT".equals(verb) || "SET_IPD_SHIFT".equals(verb)) {
            try {
                Integer shift = TcpCommandLine.integerArgument(parts);
                if (shift != null) applyRemoteIpdShift(shift);
            } catch (Exception ignored) {}
        } else if ("SET_CAM_MODE".equals(verb)) {
            try {
                Integer parsed = TcpCommandLine.integerArgument(parts);
                if (parsed == null) return;
                int m = parsed;
                if (m >= 0 && m <= 4 && (m == 0 || (MainActivity.remoteDoviP81() == null && !MainActivity.doviP81Active()))) {
                    MainActivity.setRemoteCamMode(m);
                    sendUdpToDriver("SET_CAM_MODE " + m);
                }
            } catch (Exception ignored) {}
        } else if ("TOGGLE_CAM_MODE".equals(verb) && parts.length == 1) {
            // The MainActivity method sends the resulting explicit mode itself.
            // A second toggle packet would advance the driver one mode too far.
            if (MainActivity.remoteDoviP81() == null && !MainActivity.doviP81Active()) MainActivity.toggleRemoteCamMode();
        } else if ("TOGGLE_MIC".equals(verb) || "MIC_ON".equals(verb) || "MIC_OFF".equals(verb)) {
            // Legacy unauthenticated commands cannot start/stop microphone capture.
            // Use the authenticated audio socket CONTROL flags instead.
        } else if ("AUDIO_MUTE".equals(verb) && parts.length == 1) {
            MainActivity.setPhoneAudioMute(true);
        } else if ("AUDIO_UNMUTE".equals(verb) && parts.length == 1) {
            MainActivity.setPhoneAudioMute(false);
        } else if ("AUDIO_TOGGLE".equals(verb) && parts.length == 1) {
            MainActivity.togglePhoneAudioMute();
        } else if ("CODEC".equals(verb) && parts.length >= 2) {
            if (parts.length == 2 && ("H264".equalsIgnoreCase(parts[1]) || "AVC".equalsIgnoreCase(parts[1]))) {
                MainActivity.setRemoteVideoCodec(android.media.MediaFormat.MIMETYPE_VIDEO_AVC);
            } else if ("DOVI_P81".equalsIgnoreCase(parts[1])) {
                DolbyP81Config.applyCommand(cmd,
                        StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT,
                        request -> AndroidHdrCapabilities.findP81Decoder(this, request) != null,
                        config -> {
                            MainActivity.setRemoteDoviP81(config);
                            if (config != null && MainActivity.getRemoteCamMode() != 0) {
                                MainActivity.setRemoteCamMode(0);
                                sendUdpToDriver("SET_CAM_MODE 0");
                            }
                        });
            } else if (parts.length == 2 && "HEVC_HDR10PLUS".equalsIgnoreCase(parts[1])) {
                MainActivity.setRemoteVideoCodec(android.media.MediaFormat.MIMETYPE_VIDEO_HEVC, true);
            } else if (parts.length == 2 && ("HEVC".equalsIgnoreCase(parts[1]) || "H265".equalsIgnoreCase(parts[1]))) {
                MainActivity.setRemoteVideoCodec(android.media.MediaFormat.MIMETYPE_VIDEO_HEVC);
            }
        } else if ("TOGGLE_HUD".equals(verb) && parts.length == 1) {
            MainActivity.toggleRemoteHud();
        } else if ("RESET".equals(verb) && parts.length == 1) {
            MainActivity.resetToDefaults();
        } else if ("LANG".equals(verb) && parts.length == 2) {
            if ("EN".equalsIgnoreCase(parts[1])) {
                langEn = true;
                saveSettings();
            } else if ("RU".equalsIgnoreCase(parts[1])) {
                langEn = false;
                saveSettings();
            }
        }
    }

    /** Remote optical source shift follows the same clamped geometry as a
     * local slider. The Activity updates its local preview/HUD only; the
     * selected driver's source crop is requested exactly once here. */
    private static void applyRemoteIpdShift(int requested) {
        int shift = Math.max(-100, Math.min(100, requested));
        MainActivity.setRemoteIpdShift(shift);
        sendUdpToDriver("SET_IPD_SHIFT " + shift);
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

    private void startTrackingForeground(Notification notification, boolean microphone) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            int type = android.content.pm.ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE;
            if (microphone && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R)
                type |= android.content.pm.ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
            startForeground(NOTIF_ID, notification, type);
        } else startForeground(NOTIF_ID, notification);
    }

    private boolean safeStartTrackingForeground(Notification notification, boolean microphone) {
        try {
            startTrackingForeground(notification, microphone);
            return true;
        } catch (SecurityException unavailable) {
            if(microphone){
                AudioDuplex audio=audioDuplex;
                if(audio!=null)audio.muteLocalMic(); // revoke denied capture before tracking-only fallback
                try {startTrackingForeground(notification,false);return true;}
                catch(RuntimeException ignored){} // no microphone retry after permission denial
            }
            Log.w(TAG,"Foreground service permission unavailable");
            return false;
        } catch (RuntimeException unavailable) {
            Log.w(TAG, "Foreground service start unavailable", unavailable);
            return false;
        }
    }

    /** Add microphone foreground type only on authenticated, explicit capture activation. */
    synchronized boolean prepareAudioMic(AudioDuplex expected,long screenApproval) {
        if (!screenMicAllowed(screenApproval) || !screenMicInteractiveUnlocked() || !isRunning || audioDuplex != expected || pcAddress == null
                || checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) != android.content.pm.PackageManager.PERMISSION_GRANTED) return false;
        try {
            startTrackingForeground(buildNotification(uiStrings.get(R.string.notification_tracking,pcAddress.getHostAddress(),imuPort)), true);
            return true;
        } catch (RuntimeException unavailable) { Log.w(TAG,"Microphone foreground permission unavailable"); return false; }
    }
    synchronized void finishAudioMic(AudioDuplex expected) {
        if (isRunning && audioDuplex == expected && pcAddress != null) {
            try { startTrackingForeground(buildNotification(uiStrings.get(R.string.notification_tracking,pcAddress.getHostAddress(),imuPort)), false); }
            catch (RuntimeException ignored) {}
        }
    }
    private synchronized void startAudioSession(String token) {
        if (!isRunning || pcAddress == null || !PcTrackingLease.validToken(token)) return;
        AudioDuplex old=audioDuplex;
        long now=SystemClock.elapsedRealtime();
        boolean same=old!=null&&old.matches(token,pcAddress);
        PcTrackingLease.AudioOffer offer=PcTrackingLease.audioOffer(same,old!=null&&!same&&!old.expire(now));
        if(offer==PcTrackingLease.AudioOffer.CONFLICT)return; // manual tracking cannot lend another token's live audio
        if(offer==PcTrackingLease.AudioOffer.REUSE){old.renew(token,now);return;}
        stopAudioSession();
        audioDuplex=new AudioDuplex(this,pcAddress,token);
        audioDuplex.start();
        pcLeaseHandler.removeCallbacks(audioLeaseWatchdog);
        pcLeaseHandler.postDelayed(audioLeaseWatchdog,500L);
    }
    private synchronized void stopAudioSession() {
        pcLeaseHandler.removeCallbacks(audioLeaseWatchdog);
        AudioDuplex old=audioDuplex;audioDuplex=null;
        if(old!=null)old.close();
    }
    /** One-shot local power card only. Do not retain or query a retired service. */
    static BestEffortWifiLock.Snapshot localWifiLockSnapshot(){
        VRFusionService service=activeService;
        if(service==null)return BestEffortWifiLock.Snapshot.noService();
        BestEffortWifiLock lock=service.wifiLock;
        if(lock==null)return BestEffortWifiLock.Snapshot.unknown();
        BestEffortWifiLock.Snapshot result=lock.snapshot();
        return activeService==service&&service.wifiLock==lock&&result.currentFor(lock)
                ?result:BestEffortWifiLock.Snapshot.unknown();
    }
    /** UI handoff may only recheck immutable identities, never call Android Wi-Fi APIs. */
    static BestEffortWifiLock.Snapshot currentLocalWifiLockSnapshot(BestEffortWifiLock.Snapshot result){
        VRFusionService service=activeService;
        if(result.service==BestEffortWifiLock.ServicePresence.ABSENT)
            return service==null?result:BestEffortWifiLock.Snapshot.unknown();
        return service!=null&&result.currentFor(service.wifiLock)&&activeService==service
                ?result:BestEffortWifiLock.Snapshot.unknown();
    }
    private void updateScreenMic(boolean allowed){
        screenMicGate.screenChanged(allowed);
        if(!allowed){AudioDuplex audio=audioDuplex;if(audio!=null)audio.revokeScreenMic();}
    }
    private boolean screenMicInteractiveUnlocked(){
        try {
            PowerManager power=(PowerManager)getSystemService(Context.POWER_SERVICE);
            android.app.KeyguardManager keyguard=(android.app.KeyguardManager)getSystemService(Context.KEYGUARD_SERVICE);
            return power!=null&&power.isInteractive()&&keyguard!=null&&!keyguard.isKeyguardLocked();
        } catch(RuntimeException unavailable){return false;}
    }
    boolean screenMicAllowed(long approval){return screenMicReceiverReady&&activeService==this&&isRunning&&screenMicGate.allows(approval);}
    boolean auditScreenMic(AudioDuplex expected){
        if(!screenMicReceiverReady||activeService!=this||!isRunning||audioDuplex!=expected)return false;
        boolean allowed=screenMicInteractiveUnlocked();
        // A late positive audit never changes the gate. A negative observation is
        // global to this service lifetime even if its audio peer changed during the query.
        if(!allowed&&activeService==this)updateScreenMic(false);
        return allowed&&activeService==this&&isRunning&&audioDuplex==expected;
    }
    long screenMicLocalApproval(){
        if(!screenMicReceiverReady||activeService!=this||!isRunning)return AudioWire.ScreenMicGate.DENIED;
        boolean allowed=screenMicInteractiveUnlocked();
        // Only this actual local gesture can recover a conservative false audit
        // when Android is interactive/unlocked but no new screen event arrives.
        // The epoch is not reset; remote/new connections remain unapproved.
        screenMicGate.screenChanged(allowed);
        return screenMicGate.localApproval(allowed,true);
    }
    static boolean toggleMicFromVisibleActivity(MainActivity source){
        if(source==null||!source.isMicGestureCurrent())return false;
        VRFusionService service=activeService;
        if(service==null||!service.isRunning)return false;
        AudioDuplex audio=service.audioDuplex;
        return audio!=null&&audio.toggleLocalMic();
    }

    @Override
    public void onAccuracyChanged(Sensor sensor, int accuracy) {}

    @Override
    public void onSensorChanged(SensorEvent event) {
        final long generation;
        final GyroFreshness.LandscapeStamp landscape;
        synchronized (curQuat) {
            if (!isRunning || activeService != this) return;
            generation = sensorEpoch.capture(event.timestamp);
            if (generation == VideoSession.RecenterRequest.SensorEpoch.INVALID) return;
            landscape=gyroFreshness.captureLandscape(event.timestamp,SystemClock.elapsedRealtimeNanos());
            if(landscape==null)return;
        }

        if (event.sensor.getType() == Sensor.TYPE_GYROSCOPE) {
            float wx = event.values[0];
            float wy = event.values[1];
            float wz = event.values[2];
            float hx=landscape.localX(wy),hy=landscape.localY(wx),hz=wz;
            synchronized (curQuat) {
                if (!isCurrentTracking(generation) ||
                        !gyroFreshness.accept(landscape,event.timestamp,SystemClock.elapsedRealtimeNanos(),hx,hy,hz)) return;
                lastLocalWx = hx; lastLocalWy = hy; lastLocalWz = hz;
                if(gyroFreshness.currentLandscape(poseLandscape))
                    RollInversion.worldGyro(curRotMat, hx, hy, hz, poseInverted, curGyro);
                else curGyro[0]=curGyro[1]=curGyro[2]=0f;
            }
            return;
        }

        if (event.sensor.getType() == Sensor.TYPE_GAME_ROTATION_VECTOR ||
            event.sensor.getType() == Sensor.TYPE_ROTATION_VECTOR) {

            long now = System.nanoTime();
            long elapsedNow=SystemClock.elapsedRealtimeNanos();
            long stampUs=KvriPacket.sensorStampUs(event.timestamp,elapsedNow,now,lastImuStampUs);
            if(stampUs==0)return;
            if (isScreenOff && (now - lastSendNanos) < 16_000_000L) { // ~16ms = ~60Hz
                return;
            }

            float[] inR = sensorRotationMatrix;
            SensorManager.getRotationMatrixFromVector(inR, event.values);
            if (!RollInversion.validRotationMatrix(inR)) return;

            // Both landscape mappings share the same horizontal forward projection.
            // Snapshot pending tokens before reading orientation preferences; any newer
            // request survives this candidate's eventual acknowledgement.
            float headingCos2 = inR[2] * inR[2] + inR[5] * inR[5];
            final VideoSession.RecenterRequest.Attempt recenter;
            float candidateYaw, candidateRoll;
            synchronized (curQuat) {
                if (!isCurrentTracking(generation)||!gyroFreshness.currentLandscape(landscape)) return;
                recenter = VideoSession.RecenterRequest.prepare(needRecenter, staticNeedRecenter,
                        headingCos2, hasInitialYaw);
                candidateYaw = hasInitialYaw ? yawOffset : (flipYaw180 ? (float) Math.PI : 0f);
                candidateRoll = rollCorrection;
            }
            final boolean flip = flipYaw180;

            // Transform Android sensor frame into OpenVR world and headset frame:
            // OpenVR: +X is Right, +Y is Up (opposite gravity), -Z is Forward (line of sight).
            float r00, r01, r02;
            float r10, r11, r12;
            float r20, r21, r22;

            final boolean landscapeFlipped=landscape.flipped;
            if (landscapeFlipped) {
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

            // A new yaw remains a candidate until the entire quaternion is validated.
            if (recenter != null) {
                float rawYaw = (float) Math.atan2(r02, r22);
                candidateYaw = flip ? (rawYaw + (float) Math.PI) : rawYaw;
            }

            // Yaw-only recenter around vertical Y axis (gravity horizon is never altered!):
            float cy = (float) Math.cos(candidateYaw);
            float sy = (float) Math.sin(candidateYaw);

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
            candidateRotMat[0] = c00; candidateRotMat[1] = c01; candidateRotMat[2] = c02;
            candidateRotMat[3] = c10; candidateRotMat[4] = c11; candidateRotMat[5] = c12;
            candidateRotMat[6] = c20; candidateRotMat[7] = c21; candidateRotMat[8] = c22;
            if (invert) {
                candidateRoll = RollInversion.correct(candidateRotMat, correctedRotMat, candidateRoll);
                c00 = correctedRotMat[0]; c01 = correctedRotMat[1]; c02 = correctedRotMat[2];
                c10 = correctedRotMat[3]; c11 = correctedRotMat[4]; c12 = correctedRotMat[5];
                c20 = correctedRotMat[6]; c21 = correctedRotMat[7]; c22 = correctedRotMat[8];
            } else {
                candidateRoll = 0f;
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

            synchronized (curQuat) {
                long rotationReceipt=SystemClock.elapsedRealtimeNanos();
                if (!isCurrentTracking(generation)||!KvriPacket.rotationFresh(event.timestamp,rotationReceipt)) return;
                if(!gyroFreshness.currentLandscape(landscape))return;
                if (!VideoSession.RecenterRequest.commitQuaternion(curQuat, qw, qx, qy, qz,
                        recenter, recenterFlagPackets)) return;
                poseLandscape=landscape;
                // Diagnostic only: a selected/registered sensor alone is not measured evidence.
                boolean acceptedMotion=rotationSource.acceptPose(generation,
                        event.sensor.getType()==Sensor.TYPE_GAME_ROTATION_VECTOR
                                ?RotationSourceStatus.Source.GAME:RotationSourceStatus.Source.FUSED,
                        event.timestamp,rotationReceipt,curQuat);
                if(cableTurnOwner!=null){
                    if(!acceptedMotion||isScreenOff)retireCableTurnLocked();
                    else{
                        cableTurn.observe(cableTurnOwner,cableSensorEpoch,
                                event.sensor.getType()==Sensor.TYPE_GAME_ROTATION_VECTOR
                                        ?CableTurnEstimate.Source.GAME:CableTurnEstimate.Source.FUSED,
                                event.timestamp,rotationReceipt,r02,r22);
                    }
                }
                // Recenter/basis changes cannot carry quiet evidence, even
                // if the resulting quaternion happens to be unchanged.
                if(stillnessBasis==null||stillnessGeneration!=generation||recenter!=null
                        ||stillnessFlip!=flip||stillnessRoll!=invert||stillnessLandscape!=landscapeFlipped){
                    stillnessBasis=new Object();stillnessGeneration=generation;
                    stillnessFlip=flip;stillnessRoll=invert;stillnessLandscape=landscapeFlipped;
                }
                stillnessAccepted=acceptedMotion;
                // Publish the normalized quaternion, yaw, unreflected gyro basis and pulse
                // under one lock. Neither invalid nor retired candidates alter tracking state.
                yawOffset = candidateYaw;
                if (recenter != null) hasInitialYaw = true;
                System.arraycopy(candidateRotMat, 0, curRotMat, 0, curRotMat.length);
                rollCorrection = candidateRoll;
                if (gyroFreshness.usableAt(event.timestamp, SystemClock.elapsedRealtimeNanos())) {
                    RollInversion.worldGyro(curRotMat, lastLocalWx, lastLocalWy, lastLocalWz, invert, curGyro);
                } else {
                    curGyro[0] = curGyro[1] = curGyro[2] = 0f;
                }
                poseInverted = invert;
                lastSendNanos = now;

                // Physical Euler angles for UI (matches PC driver gimbal-lock branch).
                double cosPitch = Math.hypot(c02, c22);
                pitchDeg = (float) Math.toDegrees(Math.atan2(-c12, cosPitch));
                if (cosPitch <= 1e-6) {
                    yawDeg  = (float) Math.toDegrees(Math.atan2(-c20, c00));
                    rollDeg = 0f;
                } else {
                    yawDeg  = (float) Math.toDegrees(Math.atan2(c02, c22));
                    rollDeg = (float) Math.toDegrees(Math.atan2(c10, c11));
                }
            }
            if (recenter != null) Log.i(TAG, "Recenter calibrated: yawOffset=" + Math.toDegrees(candidateYaw) + ", flip180=" + flip);
            sendImuPacket(stampUs, generation, event.timestamp);
        }
    }

    /** Local opaque zero ownership; never sent or persisted. Holding a
     * previous handle cannot cancel or read a newer zero or service. */
    static final class CableTurnHandle {
        private final VRFusionService service;
        private final Object owner,epoch;
        private CableTurnHandle(VRFusionService service,Object owner,Object epoch){
            this.service=service;this.owner=owner;this.epoch=epoch;
        }
    }
    static final class CableTurnReading {
        final CableTurnEstimate.Snapshot snapshot;
        final long validUntilNs; // local monotonic display fence; not exported
        private CableTurnReading(CableTurnEstimate.Snapshot snapshot,long validUntilNs){
            this.snapshot=snapshot;this.validUntilNs=validUntilNs;
        }
    }
    private void retireCableTurnLocked(){
        cableTurn.invalidate();cableTurnOwner=null;
    }
    /** Called only by the exact visible local Settings zero gesture. The
     * caller independently fences the selected video lease before/after. */
    static CableTurnHandle requestCableTurnZero(MainActivity source,Object owner){
        if(source==null||owner==null||!source.isCableZeroGestureCurrent())return null;
        VRFusionService service=activeService;
        if(service==null)return null;
        synchronized(service.curQuat){
            if(activeService!=service||!service.isRunning||service.isScreenOff
                    ||!service.screenMicReceiverReady||service.cableSensorEpoch==null)return null;
            long now=SystemClock.elapsedRealtimeNanos();
            if(!service.cableTurn.requestZero(owner,service.cableSensorEpoch,now)){
                service.retireCableTurnLocked();return null;
            }
            service.cableTurnOwner=owner;
            if(activeService!=service||!service.isRunning||service.isScreenOff||!service.screenMicReceiverReady){
                service.retireCableTurnLocked();return null;
            }
            return new CableTurnHandle(service,owner,service.cableSensorEpoch);
        }
    }
    static void cancelCableTurn(CableTurnHandle handle){
        if(handle==null)return;
        VRFusionService service=handle.service;
        synchronized(service.curQuat){
            if(service.cableTurnOwner==handle.owner&&service.cableSensorEpoch==handle.epoch){
                service.cableTurn.disable();service.cableTurnOwner=null;
            }
        }
    }
    static CableTurnReading readCableTurn(CableTurnHandle handle){
        if(handle==null)return null;
        VRFusionService service=handle.service;
        synchronized(service.curQuat){
            if(activeService!=service||!service.isRunning||service.isScreenOff||!service.screenMicReceiverReady
                    ||service.cableTurnOwner!=handle.owner||service.cableSensorEpoch!=handle.epoch)return null;
            long now=SystemClock.elapsedRealtimeNanos();
            CableTurnEstimate.Snapshot snapshot=service.cableTurn.snapshot(handle.owner,handle.epoch,now);
            boolean measured=snapshot.state==CableTurnEstimate.State.ESTIMATE;
            if(!measured&&snapshot.state!=CableTurnEstimate.State.AWAITING_ZERO){
                service.retireCableTurnLocked();return null;
            }
            if(snapshot.validUntilNs<=now
                    ||activeService!=service||!service.isRunning||service.isScreenOff||!service.screenMicReceiverReady){
                service.retireCableTurnLocked();return null;
            }
            return new CableTurnReading(snapshot,snapshot.validUntilNs);
        }
    }

    /** Local observation only; curQuat lock owns its time, basis and generation. */
    static final class StillnessMotion {
        final Object basis;
        final RotationSourceStatus.MotionSample sample;
        private StillnessMotion(Object basis,RotationSourceStatus.MotionSample sample){this.basis=basis;this.sample=sample;}
    }
    private void clearStillnessMotionLocked(){
        stillnessBasis=null;stillnessGeneration=VideoSession.RecenterRequest.SensorEpoch.INVALID;stillnessAccepted=false;
    }
    private static void retireStillnessMotion(){
        VRFusionService service=activeService;
        if(service==null)return;
        synchronized(service.curQuat){
            if(activeService==service&&service.isRunning)service.clearStillnessMotionLocked();
        }
    }
    static StillnessMotion currentStillnessMotion(){
        VRFusionService service=activeService;
        if(service==null)return null;
        synchronized(service.curQuat){
            if(!service.isCurrentTracking(service.stillnessGeneration)||!service.stillnessAccepted
                    ||service.stillnessBasis==null||service.stillnessFlip!=flipYaw180
                    ||service.stillnessRoll!=invertRoll||service.stillnessLandscape!=isLandscapeFlipped)return null;
            RotationSourceStatus.MotionSample sample=service.rotationSource.motionAt(SystemClock.elapsedRealtimeNanos());
            if(sample==null||!service.isCurrentTracking(service.stillnessGeneration))return null;
            return new StillnessMotion(service.stillnessBasis,sample);
        }
    }

    private String rotationSourceField(){
        synchronized(curQuat){
            RotationSourceStatus.Source source=isRunning&&activeService==this
                    ?rotationSource.currentAt(SystemClock.elapsedRealtimeNanos())
                    :RotationSourceStatus.Source.UNKNOWN;
            return ";ROT_SOURCE="+source.name();
        }
    }

    /** Requires curQuat lock. */
    private boolean isCurrentTracking(long generation) {
        return isRunning && activeService == this && sensorEpoch.current(generation);
    }

    private void sendImuPacket(long stampUs, long generation, long rotationTimestamp) {
        DatagramSocket sender;
        InetAddress destination;
        float qw, qx, qy, qz, gx, gy, gz;
        short flags;
        VideoSession.RecenterRequest.PacketFlags.Ticket pulse;
        long capturedGyro;
        final GyroFreshness.LandscapeStamp landscape;
        synchronized (curQuat) {
            long captureNow=SystemClock.elapsedRealtimeNanos();
            if (!isCurrentTracking(generation)||!KvriPacket.rotationFresh(rotationTimestamp,captureNow)) return;
            landscape=poseLandscape;
            if(!gyroFreshness.currentLandscape(landscape))return;
            sender = imuSocket;
            destination = pcAddress;
            if (sender == null || destination == null) return;
            qw = curQuat[0]; qx = curQuat[1]; qy = curQuat[2]; qz = curQuat[3];
            capturedGyro = gyroFreshness.captureAt(rotationTimestamp, captureNow);
            if (capturedGyro != 0L) {
                gx = curGyro[0]; gy = curGyro[1]; gz = curGyro[2];
            } else {
                gx = gy = gz = 0f;
            }
            pulse = recenterFlagPackets.peek();
            flags = pulse.flags();
        }

        KvriPacket.write(packetBuffer, flags, stampUs, qw, qx, qy, qz, gx, gy, gz);

        try {
            imuDatagram.setAddress(destination);
            imuDatagram.setPort(imuPort);
            // A rate change can retire the captured epoch while formatting this packet.
            // Never hold the pose lock across the native send; an entered syscall cannot be recalled.
            synchronized (curQuat) {
                long sendNow=SystemClock.elapsedRealtimeNanos();
                if (!isCurrentTracking(generation)||sender!=imuSocket||!destination.equals(pcAddress)
                        ||!KvriPacket.rotationFresh(rotationTimestamp,sendNow)) return;
                if(poseLandscape!=landscape||!gyroFreshness.currentLandscape(landscape))return;
                gyroFreshness.clearExpiredPacket(packetBuffer, capturedGyro, rotationTimestamp,
                        sendNow, flags, stampUs, qw, qx, qy, qz, gx, gy, gz);
            }
            sender.send(imuDatagram);
            synchronized(curQuat){
                // The exact ticket cannot debit a newer calibration/cleared burst.
                if(isCurrentTracking(generation)&&sender==imuSocket&&destination.equals(pcAddress)
                        &&poseLandscape==landscape&&gyroFreshness.currentLandscape(landscape))
                    recenterFlagPackets.sent(pulse);
            }
            lastImuStampUs=stampUs;
            packetCounter++;
            activePackets = packetCounter;
        } catch (Exception ignored) {}
    }

    @Override
    public void onDestroy() {
        if (activeService == this) activeService = null;
        TRACKING_STATUS.destroyed(trackingStatusOwner,SystemClock.elapsedRealtime());
        screenMicReceiverReady=false;
        try { unregisterReceiver(screenStateReceiver); } catch (Exception ignored) {}
        try { unregisterReceiver(commandReceiver); } catch (Exception ignored) {}
        displayCacheEnabled=false;displayCapabilityCache.invalidate();
        if(displayManager!=null)try{displayManager.unregisterDisplayListener(displayListener);}catch(RuntimeException ignored){}
        try {
            stopTracking();
        } finally {
            // Handler retirement waits off the main looper. In particular a STOP
            // dispatch can still be waiting for its main-looper completion.
            TcpCommandLine.retireClients(tcpClientExecutor,tcpWriteDeadlines,tcpHandlerSockets);
            resolveExecutor.shutdownNow();
            if (sensorThread != null) sensorThread.quitSafely();
            super.onDestroy();
        }
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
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

    /** Saved optical scale is independent of UI scale, eye offsets and overlays.
     * The selected PC launcher samples it before creating its scoped render ceiling. */
    private static String renderScaleStatus(Context context) {
        if (context == null) return "";
        try {
            SharedPreferences prefs = context.getSharedPreferences("vr_settings", Context.MODE_PRIVATE);
            return DisplayRefreshTelemetry.renderScaleField(
                    prefs.getBoolean("link_render_scale", true), prefs.getFloat("eye_scale", 1.0f));
        } catch (RuntimeException ignored) {
            // Unknown preference type/state; do not lower resolution unexpectedly.
            return "";
        }
    }

    /** Source-shift is persisted independently of Activity lifetime. Camera
     * is a current-session request (not a proof of an active camera image). */
    private static String opticalControlStatus(Context context) {
        if (context == null) return "";
        try {
            SharedPreferences prefs = context.getSharedPreferences("vr_settings", Context.MODE_PRIVATE);
            int shift = Math.max(-100, Math.min(100, prefs.getInt("eye_sep_x", 0)));
            int camera = Math.max(0, Math.min(4, MainActivity.getRemoteCamMode()));
            DisplayRefreshTelemetry.DriverDisplayState driver = freshDriverDisplay();
            String confirmation = driver == null ? "" : ";IPD_APPLIED=" + driver.shift
                    + ";CAM_APPLIED=" + driver.cameraMode + ";CAM_READY=" + (driver.cameraReady ? 1 : 0);
            return ";IPD_SHIFT=" + shift + ";CAM_MODE=" + camera + confirmation;
        } catch (RuntimeException ignored) {
            return "";
        }
    }

    private static String doviRequestStatus(VideoSession.VideoPreference preference) {
        DolbyP81Config request = preference.dovi;
        return ";DOVI_P81_AU=1;DOVI_P81_REQUESTED=" + (request == null ? "0" : "1;DOVI_P81_LEVEL=" + request.levelId)
                + ";DOVI_P81_ACTIVE=" + (MainActivity.doviP81Active() ? 1 : 0);
    }

    private static String audioStatus(VRFusionService service) {
        AudioDuplex audio=service==null?null:service.audioDuplex;
        boolean connected=audio!=null&&audio.connected();
        int channels=connected?audio.micChannels():0;
        PlaybackMute.Snapshot mute=MainActivity.playbackMuteState();
        return ";AUDIO_DUPLEX=1;AUDIO_READY="+(audio!=null&&audio.ready()?1:0)
                +";AUDIO_CONNECTED="+(connected?1:0)+";AUDIO_PLAYBACK="+(connected&&!mute.muted()&&audio.playing()?1:0)
                +";AUDIO_MIC="+(channels>0?1:0)+";AUDIO_MIC_CHANNELS="+channels
                +";AUDIO_MUTED="+(mute.muted()?1:0);
    }

    public static String getStatusString() {
        VRFusionService service = activeService;
        CodecCapabilitySnapshot caps = service == null ? null : service.codecCapabilities;
        float refresh = readActiveDisplayRefreshHz(service);
        DisplayCapabilitySnapshot display=service==null?DisplayCapabilitySnapshot.UNKNOWN:service.displayCapabilities();
        VideoSession.VideoPreference preference=MainActivity.videoPreference();
        return "STAT:YAW=" + Math.round(yawDeg) +
               ";PITCH=" + Math.round(pitchDeg) +
               ";ROLL=" + Math.round(rollDeg) +
               ";ROLL_INV=" + (invertRoll ? 1 : 0) +
               ";FLIP_180=" + (flipYaw180 ? 1 : 0) +
               ";MIC=" + (isMicActive() ? 1 : 0) +
               audioStatus(service) +
               ";SCALE=" + MainActivity.getRemoteEyeScale() +
               ";OFFSET_Y=" + MainActivity.getRemoteOffsetY() +
               ";UI_SCALE=" + MainActivity.getRemoteUiScale() +
               ";DIVIDER=" + MainActivity.getRemoteDivider() +
               opticalControlStatus(service) +
               ";BATT=" + batteryPercent +
               DisplayRefreshTelemetry.statusField(refresh) +
               display.fields +
               renderScaleStatus(service) +
               ";PC_SESSION_V1=1;VIDEO_IDLE_V1=1" +
               ";BUILD_ID=" + BUILD_ID +
               ";HDR10PLUS_AU=1;HDR10PLUS_REQUESTED=" + (preference.hdr10Plus ? 1 : 0) +
               doviRequestStatus(preference) +
               (service == null ? "" : HdrStatusTelemetry.statusFields(
                       display.hdrTypes, caps.hdr)
                       + caps.fields);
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
            // DatagramSocket truncates to receive capacity. One extra sentinel
            // byte makes every oversized datagram fail the existing 1024B limit.
            byte[] buf = new byte[TcpCommandLine.MAX_BYTES+1];
            while (service.isRunning && !socket.isClosed()) {
                try {
                    DatagramPacket packet = new DatagramPacket(buf, buf.length);
                    socket.receive(packet);
                    if (socket.isClosed() || !service.isRunning) break;
                    String cmd=TcpCommandLine.decodeDatagram(packet.getData(),packet.getOffset(),packet.getLength());
                    if(cmd==null)continue; // malformed datagram: no dispatch or reply
                    if(TcpCommandLine.routesRemote(cmd))service.handleRemoteCommand(cmd);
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

    private boolean isAllowedPcLeasePeer(InetAddress source) {
        InetAddress selected = pcAddress;
        return isRunning && selected != null && source != null
                && (selected.equals(source) || source.isLoopbackAddress());
    }

    private final DecoderActivity.GateLog videoBindGateLog = new DecoderActivity.GateLog();
    private final DecoderActivity.GateLog controlActivityGateLog = new DecoderActivity.GateLog();
    private void logVideoBindGate(DecoderActivity.GateReason reason) {
        if (videoBindGateLog.shouldLog(reason)) {
            try { Log.i(TAG, "decoder_activity_gate=" + reason.name()); } catch (RuntimeException ignored) {}
        }
    }
    private void logControlActivityGate(DecoderActivity.GateReason reason) {
        if (controlActivityGateLog.shouldLog(reason)) {
            try { Log.i(TAG, "decoder_activity_gate=" + reason.name()); } catch (RuntimeException ignored) {}
        }
    }

    /** Diagnostic-only ownership; unlike command lease compatibility, do not
     * associate a loopback video route with a selected LAN PC. */
    static BooleanSupplier bindVideoTelemetryPeer(InetAddress source) {
        VRFusionService service=activeService;
        if(service==null)return null;
        if(!service.isRunning){
            service.logVideoBindGate(DecoderActivity.GateReason.SERVICE_STOPPED);
            return null;
        }
        InetAddress selected=service.pcAddress;
        if(selected==null){
            service.logVideoBindGate(DecoderActivity.GateReason.NO_SELECTED_PC);
            return null;
        }
        if(source==null){
            service.logVideoBindGate(DecoderActivity.GateReason.SOURCE_MISSING);
            return null;
        }
        if(!(selected.equals(source)||(selected.isLoopbackAddress()&&source.isLoopbackAddress()))){
            service.logVideoBindGate(DecoderActivity.GateReason.ROUTE_CLASS_MISMATCH);
            return null;
        }
        BooleanSupplier bound=service.selectedPeerBinding(source);
        if(bound==null){
            service.logVideoBindGate(DecoderActivity.GateReason.EPOCH_UNBOUND);
            return null;
        }
        service.logVideoBindGate(DecoderActivity.GateReason.BOUND_OK);
        return ()->activeService==service&&bound.getAsBoolean()&&service.isRunning&&selected.equals(service.pcAddress);
    }

    private BooleanSupplier selectedPeerBinding(InetAddress source) {
        InetAddress selected=pcAddress;
        if(selected==null||!isAllowedPcLeasePeer(source))return null;
        final String address=selected.getHostAddress();
        BooleanSupplier epoch=tcpPeerEpoch.bind(address);
        if(epoch==null)return null;
        return ()->{
            InetAddress current=pcAddress;
            return epoch.getAsBoolean()&&current!=null&&address.equals(current.getHostAddress())&&isAllowedPcLeasePeer(source);
        };
    }

    /** Exact selected-PC TCP lease protocol. Conditional stop is serialized
     * on the main looper with Activity starts/stops, and ACK follows cleanup. */
    private String handlePcLeaseCommand(String command, Socket client,TcpCommandLine.StopCompletion completion,BooleanSupplier peer) {
        if(command.startsWith("PC_VIDEO_IDLE"))return readOwnedVideoIdle(command,peer);
        if (peer==null||!peer.getAsBoolean()) return "PC_SESSION:DENIED";
        String[] parts = command.split(" ", -1);
        if (parts.length != 2 || !PcTrackingLease.validToken(parts[1])) return "PC_SESSION:INVALID";
        String token = parts[1];
        if ("PC_RENEW".equals(parts[0])) {
            return "PC_SESSION:"+renewAudioReply(token,peer);
        }
        if (!"PC_STOP".equals(parts[0])) return "PC_SESSION:INVALID";
        CountDownLatch done = new CountDownLatch(1);
        AtomicReference<String> result = new AtomicReference<>("PC_SESSION:PENDING");
        pcLeaseHandler.post(() -> {
            try {
                synchronized(this) {
                    if (activeService != this || !peer.getAsBoolean()) {
                        result.set("PC_SESSION:STALE");
                        return;
                    }
                    PcTrackingLease.Status status = pcTrackingLease.release(token);
                    AudioDuplex audio=audioDuplex;
                    if(audio!=null&&audio.matchesToken(token))stopAudioSession();
                    if (status == PcTrackingLease.Status.STOPPED) {
                        int stoppedStartId = startOrder.latestStartId();
                        // Preserve only this accepted requester's socket until its terminal ACK attempt.
                        // All other peers/listeners/resources are closed by normal tracking cleanup.
                        activeTcpClients.remove(client);
                        try{
                            TRACKING_STATUS.clear(trackingStatusOwner);
                            stopTracking();
                            MainActivity.pcSessionVideoStopped();
                        }finally{completion.stopped(stoppedStartId);}
                    }
                    result.set("PC_SESSION:" + status.name());
                }
            } finally { done.countDown(); }
        });
        try { done.await(1500L, TimeUnit.MILLISECONDS); }
        catch (InterruptedException interrupted) { Thread.currentThread().interrupt(); }
        return result.get();
    }

    // Non-renewing, non-mutating observation for the selected PC's exact live
    // owned tracker. Manual/legacy trackers and unmatched/expired owners never
    // receive a readiness ACK. No command here closes/creates a decoder or peer.
    private synchronized String readOwnedVideoIdle(String command,BooleanSupplier peer){
        return OwnedVideoIdleQuery.read(command,pcTrackingLease,
                ()->activeService==this&&isRunning&&peer!=null&&peer.getAsBoolean(),
                SystemClock::elapsedRealtime,MainActivity::videoPeerIdleState);
    }

    private synchronized String renewAudioReply(String token,BooleanSupplier peer){
        if(activeService!=this||!peer.getAsBoolean())return "DENIED";
        long now=SystemClock.elapsedRealtime();
        PcTrackingLease.Status tracking=pcTrackingLease.renew(token,now);
        AudioDuplex audio=audioDuplex;
        boolean eligible=tracking==PcTrackingLease.Status.OWNED||tracking==PcTrackingLease.Status.MANUAL;
        boolean renewed=eligible&&audio!=null&&audio.renew(token,now);
        boolean same=audio!=null&&audio.matchesToken(token);
        // OWNED is the independent tracking ack. Failed audio renewal does not re-arm capture;
        // audio readiness/freshness remains separate and watchdog closes expired offers.
        return PcTrackingLease.renewReply(tracking,audio!=null,renewed,same);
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
                    long deadline = SystemClock.elapsedRealtime() + TcpCommandLine.TIMEOUT_MS;
                    service.tcpHandlerSockets.add(client);
                    service.activeTcpClients.add(client);
                    if (server.isClosed() || !service.isRunning) {
                        service.activeTcpClients.remove(client);
                        service.tcpHandlerSockets.remove(client);
                        TcpCommandLine.closeQuietly(client);
                        break;
                    }
                    try {
                        service.tcpClientExecutor.execute(new TcpClientHandler(service, client, server, deadline));
                    } catch (RejectedExecutionException full) {
                        service.activeTcpClients.remove(client);
                        service.tcpHandlerSockets.remove(client);
                        TcpCommandLine.closeQuietly(client);
                    }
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
        private final long deadline;
        private BooleanSupplier persistentPeer;
        TcpClientHandler(VRFusionService service, Socket socket, ServerSocket server, long deadline) {
            this.service = service;
            this.socket = socket;
            this.server = server;
            this.deadline = deadline;
        }

        private BooleanSupplier selectedPeerAtHello(Socket client){
            persistentPeer=service.selectedPeerBinding(client.getInetAddress());
            return persistentPeer;
        }
        private TcpCommandLine.Reply dispatch(String line,Socket client,TcpCommandLine.StopCompletion completion){
            if(persistentPeer!=null&&!persistentPeer.getAsBoolean())return new TcpCommandLine.Reply("",true);
            String cmd=TcpCommandLine.commandBody(line);
            if(TcpCommandLine.routesLease(cmd)){
                BooleanSupplier peer=persistentPeer!=null?persistentPeer:service.selectedPeerBinding(client.getInetAddress());
                String response=service.handlePcLeaseCommand(cmd,client,completion,peer)+"\n";
                return new TcpCommandLine.Reply(response,TcpCommandLine.terminalStop(cmd));
            }
            if(TcpCommandLine.routesRemote(cmd))
                service.handleRemoteCommand(cmd);
            String status=getStatusString();
            if("GET_STAT".equals(cmd)&&persistentPeer!=null&&persistentPeer.getAsBoolean()) {
                String video=MainActivity.decoderActivityStatus(SystemClock.elapsedRealtime());
                // Versioned software extension support, not runtime/hardware readiness.
                // Bits 0/1: decoder activity/local power; bit 2: install identity support.
                // The exact original GET_STAT (not CMD-prefixed/legacy) may include
                // a pseudonymous UUID only with local, current, exact-source permission.
                String install = "GET_STAT".equals(line)
                        ? service.selectedInstallIdentityStatus(client.getInetAddress(), persistentPeer) : "";
                String rotation=service.rotationSourceField();
                if(persistentPeer.getAsBoolean()){
                    service.logControlActivityGate(video.isEmpty()
                            ? DecoderActivity.GateReason.NO_ACTIVITY_FROM_UI
                            : DecoderActivity.GateReason.PUBLISHED_OK);
                    status+=";EXT_CAPS_V1=7"+video+install+rotation;
                }
            }
            return new TcpCommandLine.Reply(status+"\n",false);
        }
        @Override
        public void run() {
            TcpCommandLine.StopCompletion completion=new TcpCommandLine.StopCompletion(
                    id->service.pcLeaseHandler.post(()->service.stopSelfResult(id)));
            try (Socket client = socket) {
                TcpCommandLine.serve(client,service.tcpWriteDeadlines,SystemClock::elapsedRealtime,deadline,
                        service.tcpPersistentSlots,()->!server.isClosed()&&service.isRunning,
                        ()->selectedPeerAtHello(client),line->dispatch(line,client,completion));
            } catch (Exception ignored) {
            } finally {
                service.activeTcpClients.remove(socket);
                service.tcpHandlerSockets.remove(socket);
                completion.finished(); // also handles a late main-looper stop after a PENDING response
            }
        }
    }
}
