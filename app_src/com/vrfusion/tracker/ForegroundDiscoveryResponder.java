package com.vrfusion.tracker;

import android.content.Context;
import android.hardware.display.DisplayManager;
import android.os.Build;
import android.os.SystemClock;
import android.util.Log;
import android.view.Display;

import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.InterfaceAddress;
import java.net.NetworkInterface;
import java.net.SocketException;
import java.net.SocketTimeoutException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Enumeration;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicBoolean;

/** Activity-owned foreground LAN discovery. No sensor, service, audio,
 * wake-lock, account or remote-control dependency. */
final class ForegroundDiscoveryResponder implements AutoCloseable, Runnable {
    private static final String TAG = "VRFusionDiscovery";
    private static final long SUBNET_CACHE_TTL_MS = 2000L;
    private static final AtomicBoolean SURVEY_STARTED = new AtomicBoolean();
    private static volatile CapabilitySurvey survey;
    private static volatile SubnetCache subnetCache;
    private static final class SubnetEntry {
        final byte[] address;
        final int prefixLength;
        SubnetEntry(byte[] address, int prefixLength) {
            this.address = address;
            this.prefixLength = prefixLength;
        }
    }
    private static final class SubnetCache {
        final long loadedAtMs;
        final List<SubnetEntry> entries;
        SubnetCache(long loadedAtMs, List<SubnetEntry> entries) {
            this.loadedAtMs = loadedAtMs;
            this.entries = entries;
        }
    }
    private static final class CapabilitySurvey {
        final int flags;
        final HdrStatusTelemetry.DecoderCapabilities hevc;
        final String codecFields;
        CapabilitySurvey(int flags, HdrStatusTelemetry.DecoderCapabilities hevc, String codecFields) {
            this.flags = flags;
            this.hevc = hevc;
            this.codecFields = codecFields;
        }
    }
    private final Context appContext;
    private final String deviceName;
    private final Object socketLock = new Object();
    private final DiscoveryProtocol.RateLimiter rateLimit = new DiscoveryProtocol.RateLimiter();
    private final DiscoveryProtocol.RateLimiter capsRateLimit = new DiscoveryProtocol.RateLimiter(1000, 4);
    private volatile boolean closed;
    private DatagramSocket socket;

    ForegroundDiscoveryResponder(Context context) {
        this.appContext = context.getApplicationContext();
        String maker = Build.MANUFACTURER == null ? "" : Build.MANUFACTURER.trim();
        String model = Build.MODEL == null ? "" : Build.MODEL.trim();
        if (!maker.isEmpty() && !model.toLowerCase(Locale.ROOT).startsWith(maker.toLowerCase(Locale.ROOT)))
            model = maker + " " + model;
        this.deviceName = DiscoveryProtocol.safeDeviceName(model);
    }

    /** Fast initial discovery may report unknown capabilities (mask 0).
     * A single read-only codec survey runs in parallel, never for a packet. */
    private static void prepareDecoderFlags() {
        if (!SURVEY_STARTED.compareAndSet(false, true)) return;
        Thread worker = new Thread(() -> {
            int flags = 0;
            HdrStatusTelemetry.DecoderCapabilities hevc = HdrStatusTelemetry.DecoderCapabilities.UNKNOWN;
            String sdr = "", dolby = "", p81 = "";
            try {
                sdr = AndroidCodecCapabilities.inspect();
                if (DiscoveryProtocol.hasField(sdr, "H264_DECODE", "1")) flags |= DiscoveryProtocol.H264;
                if (DiscoveryProtocol.hasField(sdr, "HEVC_DECODE", "1")) flags |= DiscoveryProtocol.HEVC;
            } catch (RuntimeException unavailable) { /* unknown */ }
            try {
                hevc = AndroidHdrCapabilities.inspectHardwareHevc(
                        StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
                if (hevc.main10 == HdrStatusTelemetry.Support.YES) flags |= DiscoveryProtocol.MAIN10;
                if (hevc.hdr10Plus == HdrStatusTelemetry.Support.YES
                        && AndroidHdrCapabilities.findHdr10PlusDecoder(
                                StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT) != null)
                    flags |= DiscoveryProtocol.HDR10_PLUS;
            } catch (RuntimeException unavailable) { /* unknown */ }
            try {
                dolby = AndroidHdrCapabilities.inspectDolbyDecoders(
                        StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
            } catch (RuntimeException unavailable) { /* unknown */ }
            try {
                p81 = AndroidHdrCapabilities.inspectP81();
                if (DiscoveryProtocol.hasField(p81, "DOVI_P81_DECODE", "1"))
                    flags |= DiscoveryProtocol.DOLBY_VISION;
            } catch (RuntimeException unavailable) { /* unknown */ }
            // Publish one completed read-only snapshot, using the same codec
            // queries as the tracking service's GET_STAT. Partial startup data
            // is never presented as a completed selected-phone capability check.
            survey = new CapabilitySurvey(flags, hevc, sdr + dolby + p81);
        }, "VRFusion-DiscoveryCapabilities");
        worker.setDaemon(true);
        worker.start();
    }

    void start() {
        prepareDecoderFlags();
        Thread thread = new Thread(this, "VRFusion-LAN-Discovery");
        thread.setDaemon(true);
        thread.start();
    }

    @Override public void run() {
        try (DatagramSocket candidate = new DatagramSocket(null)) {
            candidate.setSoTimeout(1000);
            synchronized (socketLock) {
                if (closed) return;
                // Exclusive bind, never share discovery with a previous Activity or command socket.
                socket = candidate;
                candidate.bind(new InetSocketAddress(DiscoveryProtocol.PORT));
            }
            byte[] bytes = new byte[DiscoveryProtocol.MAX_REQUEST_BYTES + 1];
            DatagramPacket request = new DatagramPacket(bytes, bytes.length);
            while (!closed) {
                request.setLength(bytes.length);
                try {
                    candidate.receive(request);
                } catch (SocketTimeoutException idle) {
                    continue;
                }
                InetAddress source = request.getAddress();
                if (source == null || request.getPort() <= 0
                        || !DiscoveryProtocol.privateAddress(source.getAddress())) continue;
                String nonce = DiscoveryProtocol.parseRequest(request.getData(), request.getOffset(), request.getLength());
                byte[] reply;
                long now = SystemClock.elapsedRealtime();
                if (nonce != null) {
                    if (!rateLimit.allow(source, now) || !sourceOnLocalSubnet(source, null, now)) continue;
                    reply = buildResponse(nonce);
                } else {
                    DiscoveryProtocol.CapsRequest caps = DiscoveryProtocol.parseCapsRequest(
                            request.getData(), request.getOffset(), request.getLength());
                    if (caps == null || !capsRateLimit.allow(source, now)
                            || !sourceOnLocalSubnet(source, caps.targetAddress, now)) continue;
                    reply = buildCapsResponse(caps.nonce);
                }
                if (reply == null) continue;
                synchronized (socketLock) {
                    // close() and send cannot race: no datagrams are emitted after Activity.onStop.
                    if (closed) break;
                    try {
                        candidate.send(new DatagramPacket(reply, reply.length, source, request.getPort()));
                    } catch (IOException peerUnavailable) {
                        // Wi-Fi may change between receive and reply; keep the foreground listener alive.
                        if (closed) break;
                    }
                }
            }
        } catch (Exception unavailable) {
            if (!closed) Log.w(TAG, "Foreground discovery socket unavailable");
        } finally {
            synchronized (socketLock) { socket = null; }
        }
    }

    @Override public void close() {
        synchronized (socketLock) {
            closed = true;
            if (socket != null) socket.close();
            socket = null;
        }
    }

    /** Require a directly attached private local interface prefix, not merely
     * an RFC1918 sender that could have arrived through a routed/VPN network.
     * Loopback is harmless and remains useful for local diagnostics.
     */
    private static List<SubnetEntry> localSubnets(long nowMs) {
        SubnetCache cached = subnetCache;
        if (cached != null && nowMs >= cached.loadedAtMs && nowMs - cached.loadedAtMs < SUBNET_CACHE_TTL_MS) {
            return cached.entries;
        }
        List<SubnetEntry> entries = new ArrayList<>();
        try {
            Enumeration<NetworkInterface> interfaces = NetworkInterface.getNetworkInterfaces();
            if (interfaces != null) {
                while (interfaces.hasMoreElements()) {
                    NetworkInterface network = interfaces.nextElement();
                    try {
                        if (!network.isUp() || network.isLoopback() || network.isPointToPoint()) continue;
                        for (InterfaceAddress entry : network.getInterfaceAddresses()) {
                            InetAddress local = entry == null ? null : entry.getAddress();
                            if (local == null) continue;
                            entries.add(new SubnetEntry(local.getAddress(), entry.getNetworkPrefixLength()));
                        }
                    } catch (SocketException | SecurityException inaccessibleInterface) { /* continue */ }
                }
            }
        } catch (SocketException | SecurityException unavailable) { /* fail closed */ }
        subnetCache = new SubnetCache(nowMs, entries);
        return entries;
    }

    private static boolean sourceOnLocalSubnet(InetAddress source, byte[] selectedTarget, long nowMs) {
        if (source.isLoopbackAddress())
            return selectedTarget == null || Arrays.equals(selectedTarget, source.getAddress());
        byte[] sourceBytes = source.getAddress();
        for (SubnetEntry entry : localSubnets(nowMs)) {
            if ((selectedTarget != null && !Arrays.equals(selectedTarget, entry.address))
                    || !DiscoveryProtocol.prefixMatches(sourceBytes, entry.address, entry.prefixLength)) continue;
            return true;
        }
        return false;
    }

    private byte[] buildResponse(String nonce) {
        try {
            DisplayManager manager = appContext.getSystemService(DisplayManager.class);
            Display display = manager == null ? null : manager.getDisplay(Display.DEFAULT_DISPLAY);
            if (display == null || !display.isValid()) return null;
            Display.Mode current = display.getMode();
            if (current == null) return null;
            int width = current.getPhysicalWidth(), height = current.getPhysicalHeight();
            float maxHz = DisplayRefreshTelemetry.validHz(current.getRefreshRate());
            Display.Mode[] modes = display.getSupportedModes();
            if (modes != null) for (Display.Mode mode : modes) {
                if (mode == null) continue;
                maxHz = DisplayRefreshTelemetry.includeMode(maxHz, width, height,
                        mode.getPhysicalWidth(), mode.getPhysicalHeight(), mode.getRefreshRate());
            }
            int milli = maxHz <= 1000f ? Math.round(maxHz * 1000f) : 0;
            CapabilitySurvey completed = survey;
            int capabilities = DiscoveryProtocol.capabilityMask(completed == null ? 0 : completed.flags,
                    AndroidHdrCapabilities.displayTypes(appContext));
            return DiscoveryProtocol.response(nonce, deviceName, width, height, milli,
                    VRFusionService.isServiceActive, capabilities);
        } catch (RuntimeException unavailable) {
            // Do not guess panel resolution or send an invalid record.
            return null;
        }
    }

    private byte[] buildCapsResponse(String nonce) {
        CapabilitySurvey completed = survey;
        if (completed == null) return null; // PC retries; do not cache partial capabilities.
        try {
            // Same display/HDR/decoder fields as GET_STAT, without exposing
            // tracking pose, mic/battery state, addresses, prefs, IDs or serials.
            String fields = DisplayRefreshTelemetry.statusField(VRFusionService.readActiveDisplayRefreshHz(appContext))
                    + VRFusionService.displayCapabilityStatus(appContext)
                    + ";HDR10PLUS_AU=1;DOVI_P81_AU=1;AUDIO_DUPLEX=1"
                    + HdrStatusTelemetry.statusFields(AndroidHdrCapabilities.displayTypes(appContext), completed.hevc)
                    + completed.codecFields;
            return DiscoveryProtocol.capsResponse(nonce, "STAT:" + fields.substring(1));
        } catch (RuntimeException unavailable) {
            return null;
        }
    }

}
