package com.vrfusion.tracker;

import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.os.Build;
import android.os.SystemClock;
import android.util.Log;
import android.view.Surface;
import java.io.IOException;
import java.lang.ref.WeakReference;
import java.net.InetSocketAddress;
import java.nio.ByteBuffer;
import java.nio.channels.SelectionKey;
import java.nio.channels.Selector;
import java.nio.channels.ServerSocketChannel;
import java.nio.channels.SocketChannel;

/** Transport and MediaCodec adapters for one immutable Surface generation. */
final class VideoWorker extends VideoSession {
    private static final String TAG = "VideoWorker";
    private static final int SOCKET_RECEIVE_BUFFER = 2 * 1024 * 1024;
    private final WeakReference<MainActivity> activity;
    private final Surface surface;
    private final int port;
    volatile long lastPacketTime;
    volatile long connectedPeer;
    // Rotates on every successful socket accept, even before setup/route
    // validation. An unobserved accept -> EOF cannot resurrect a notice lease.
    private volatile Object acceptedPeerLifetime;
    private static final class PeerTransport {
        final long id;
        final SocketChannel client;
        final Selector selector;
        volatile boolean retired;
        PeerTransport(long id,SocketChannel client,Selector selector) {
            this.id=id;this.client=client;this.selector=selector;
        }
    }
    private volatile PeerTransport activeTransport;
    private final PeerIdleBarrier peerIdleBarrier=new PeerIdleBarrier();
    PeerIdleState peerIdleState(){return peerIdleBarrier.observed(stopped());}
    private long rendered;
    private DolbyP81Config peerDoviP81;
    volatile boolean doviDecoderStarted;
    private boolean peerHdr10Plus; // decoder-thread snapshot per TCP peer
    private VideoPreference peerPreference;
    private volatile PeerOutput peerOutput;
    private volatile DecoderSurfaceGeometry.Window surfaceGeometry;
    private static final java.util.concurrent.atomic.AtomicLong STATS_GENERATION=new java.util.concurrent.atomic.AtomicLong();
    private static final class StatsPeer {
        final long id;
        final java.util.function.BooleanSupplier valid;
        final boolean localOnly;
        final Object acceptedLifetime;
        StatsPeer(long id,java.util.function.BooleanSupplier valid,boolean localOnly,Object acceptedLifetime){
            this.id=id;this.valid=valid;this.localOnly=localOnly;this.acceptedLifetime=acceptedLifetime;
        }
    }
    private volatile StatsPeer statsPeer;
    private volatile DecoderActivity.Window currentStats;
    private static final DecoderActivity.GateLog ACTIVITY_GATE_LOG = new DecoderActivity.GateLog();
    private static void logActivityGate(DecoderActivity.GateReason reason) {
        if (ACTIVITY_GATE_LOG.shouldLog(reason)) {
            try { Log.i(TAG, "decoder_activity_gate=" + reason.name()); } catch (RuntimeException ignored) {}
        }
    }
    String decoderActivityStatus(long now){
        StatsPeer peer=statsPeer;
        DecoderActivity.Window window=currentStats;
        if(stopped()){logActivityGate(DecoderActivity.GateReason.WORKER_STOPPED);return "";}
        if(peer==null){logActivityGate(DecoderActivity.GateReason.NO_STATS_PEER);return "";}
        if(peer.id!=connectedPeer){logActivityGate(DecoderActivity.GateReason.PEER_CHANGED);return "";}
        if(!peer.valid.getAsBoolean()){logActivityGate(DecoderActivity.GateReason.PEER_INVALID);return "";}
        if(window==null||window.peer!=peer.id){logActivityGate(DecoderActivity.GateReason.NO_WINDOW);return "";}
        DecoderActivity.Sample sample=window.currentForPeer(peer.id);
        if(sample==null){logActivityGate(DecoderActivity.GateReason.NO_SAMPLE_YET);return "";}
        String field=sample.field(now,peer.localOnly);
        if(field.isEmpty()){logActivityGate(DecoderActivity.GateReason.SAMPLE_EXPIRED);return "";}
        if(statsPeer==peer&&currentStats==window&&window.current()==sample&&connectedPeer==peer.id&&
                !stopped()&&peer.valid.getAsBoolean()){
            logActivityGate(DecoderActivity.GateReason.PUBLISHED_OK);
            return field;
        }
        return "";
    }

    DecoderActivity.LocalObservation captureLocalDecoderObservation(long started){
        final StatsPeer peer=statsPeer;
        final DecoderActivity.Window window=currentStats;
        if(peer==null||window==null||window.peer!=peer.id)return null;
        DecoderActivity.LocalObservation scope=new DecoderActivity.LocalObservation(window,
                ()->!stopped()&&statsPeer==peer&&currentStats==window&&connectedPeer==peer.id
                        &&acceptedPeerLifetime==peer.acceptedLifetime&&peer.valid.getAsBoolean()
                        &&!stopped()&&statsPeer==peer&&currentStats==window&&connectedPeer==peer.id
                        &&acceptedPeerLifetime==peer.acceptedLifetime,started);
        return scope.current(started)?scope:null;
    }

    VideoWorker(MainActivity activity, Surface surface, int port, String initialMime) {
        super(initialMime);
        this.activity = new WeakReference<>(activity);
        this.surface = surface;
        this.port = port;
        peerPreference = new VideoPreference(initialMime, false, null);
    }

    private SocketChannel acceptNoticePeer(ServerSocketChannel listener) throws IOException {
        SocketChannel client=listener.accept();
        if (client!=null) {peerIdleBarrier.accepted();acceptedPeerLifetime=new Object();}
        return client;
    }

    @Override void receive() throws InterruptedException {
        long sequence = 0;
        while (!stopped()) {
            // NIO accept and read are interruptible. The TCP reader owns and closes both
            // channels even if Stop happened just before bind or just after accept.
            try (ServerSocketChannel listener = ServerSocketChannel.open()) {
                if (stopped()) return;
                listener.socket().setReuseAddress(true);
                listener.bind(new InetSocketAddress(port));
                peerIdleBarrier.listenerReady();
                Log.i(TAG, "TCP Video Server listening on port " + port + " (USB/Wi-Fi)");
                while (!stopped()) {
                    boolean announced = false;
                    try (SocketChannel client = acceptNoticePeer(listener);
                         Selector selector = Selector.open()) {
                        if (stopped()) return;
                        client.socket().setKeepAlive(true);
                        client.socket().setTcpNoDelay(true);
                        client.socket().setReceiveBufferSize(SOCKET_RECEIVE_BUFFER);
                        client.configureBlocking(false);
                        client.register(selector, SelectionKey.OP_READ);
                        PeerTransport transport = new PeerTransport(++sequence, client, selector);
                        activeTransport = transport;
                        connectedPeer = transport.id;
                        java.net.InetAddress source=client.socket().getInetAddress();
                        java.util.function.BooleanSupplier binding=VRFusionService.bindVideoTelemetryPeer(source);
                        statsPeer=binding==null?null:new StatsPeer(connectedPeer,binding,source.isLoopbackAddress(),acceptedPeerLifetime);
                        Log.i(TAG, "Video stream connected, receiveBuffer=" + client.socket().getReceiveBufferSize());
                        if (!deliver(CONNECT)) return;
                        announced = true;
                        ReadIdle idle = new ReadIdle(SystemClock.elapsedRealtime());
                        long sampleFrom = System.nanoTime(), readNs = 0, handoffNs = 0;
                        long maxReadNs = 0, maxHandoffNs = 0, receivedBytes = 0;
                        int chunks = 0;
                        while (!stopped() && !transport.retired) {
                            ByteBuffer bytes = receiveBuffer();
                            bytes.clear();
                            long readStarted = System.nanoTime();
                            int count = client.read(bytes);
                            if (count == 0) {
                                long nowMs = SystemClock.elapsedRealtime();
                                long remainingMs = idle.waitRemaining(nowMs);
                                if (remainingMs <= 0L) {
                                    Log.w(TAG, "Video TCP read timeout; closing stalled peer");
                                    break;
                                }
                                int selected = selector.select(remainingMs);
                                if (stopped() || Thread.currentThread().isInterrupted()) return;
                                if (transport.retired) break;
                                // A spurious wake leaves count at zero and the wait in progress.
                                if (selected > 0) {
                                    selector.selectedKeys().clear();
                                    count = client.read(bytes);
                                }
                            }
                            long readFinished = System.nanoTime();
                            if (stopped()) return;
                            if (transport.retired || count < 0) break;
                            long receivedMs = SystemClock.elapsedRealtime();
                            if (!idle.onRead(count, receivedMs)) {
                                Log.w(TAG, "Video TCP read timeout; closing stalled peer");
                                break;
                            }
                            if (count == 0) continue;
                            lastPacketTime = receivedMs;
                            if (!deliver(count)) return;
                            long handoffFinished = System.nanoTime();
                            long read = readFinished - readStarted, handoff = handoffFinished - readFinished;
                            readNs += read;
                            handoffNs += handoff;
                            maxReadNs = Math.max(maxReadNs, read);
                            maxHandoffNs = Math.max(maxHandoffNs, handoff);
                            receivedBytes += count;
                            chunks++;
                            long elapsed = handoffFinished - sampleFrom;
                            if (elapsed >= 2_000_000_000L) {
                                Log.i(TAG, "RX sample ms=" + elapsed / 1_000_000L
                                        + " chunks=" + chunks + " bytes=" + receivedBytes
                                        + " readTotalMs=" + readNs / 1_000_000L
                                        + " handoffTotalMs=" + handoffNs / 1_000_000L
                                        + " readMaxUs=" + maxReadNs / 1000L
                                        + " handoffMaxUs=" + maxHandoffNs / 1000L);
                                sampleFrom = handoffFinished;
                                readNs = handoffNs = maxReadNs = maxHandoffNs = receivedBytes = 0;
                                chunks = 0;
                            }
                        }
                    } catch (IOException e) {
                        if (stopped()) return;
                        if (!listener.isOpen()) throw e;
                        error("TCP client", e);
                    } finally {
                        connectedPeer = 0;
                        activeTransport = null;
                        statsPeer=null;
                        currentStats=null;
                        lastPacketTime = 0;
                        // This finally runs after try-with-resources closed the
                        // accepted socket. Do not advertise IDLE before the
                        // synchronous decoder EOF handoff confirms retirement.
                        boolean drained=!announced&&!stopped();
                        if(announced&&!stopped())drained=deliver(EOF);
                        peerIdleBarrier.retired(drained&&!stopped(),listener.isOpen());
                    }
                }
            } catch (IOException e) {
                peerIdleBarrier.unavailable();
                if (stopped()) return;
                error("TCP listener (retry in 500ms)", e);
                Thread.sleep(500);
            } finally {peerIdleBarrier.unavailable();}
        }
    }

    @Override void retirePeerAfterInputLoss(PeerDiscontinuity failure) {
        final PeerTransport transport=activeTransport;
        if(transport==null||transport.id!=connectedPeer||transport.retired)return;
        // The EOF/CONNECT drain barrier prevents a newer accept while this
        // decoder callback runs. Revoke output before closing the exact socket.
        transport.retired=true;
        connectedPeer=0;
        lastPacketTime=0;
        Log.w(TAG,"Video peer retired after decoder discontinuity: "+failure.getMessage());
        try { closeAcceptedPeer(transport.client,transport.selector); }
        catch(IOException e) { error("retire video peer",e); }
    }

    @Override String preferredMime() {
        return peerPreference.mime;
    }

    @Override boolean isTransientDecoderError(Exception failure) {
        if (failure instanceof MediaCodec.CodecException) {
            MediaCodec.CodecException ce = (MediaCodec.CodecException) failure;
            return ce.isTransient() || ce.isRecoverable();
        }
        return false;
    }

    @Override boolean newPeerPreferenceChanged() {
        peerPreference = MainActivity.videoPreference();
        DecoderSurfaceGeometry.Window previous=surfaceGeometry;
        if(previous!=null)previous.retire();
        surfaceGeometry=null;
        peerOutput = new PeerOutput(connectedPeer);
        boolean next = peerPreference.hdr10Plus;
        DolbyP81Config dovi = peerPreference.dovi;
        boolean changed = next != peerHdr10Plus || (dovi == null ? peerDoviP81 != null : !dovi.same(peerDoviP81));
        peerDoviP81 = dovi;
        peerHdr10Plus = next && dovi == null;
        return changed;
    }

    private OutputLease.Snapshot outputNoticeSnapshot() {
        return new OutputLease.Snapshot(acceptedPeerLifetime, statsPeer, peerOutput, connectedPeer, stopped());
    }

    /** Read-only local notice ownership. Capture only a currently connected
     * selected peer, never synthesize authority from a packet or decoder's
     * old output. The lease may later observe that exact peer's EOF if its
     * selected-route binding and accepted token remain positively current. */
    OutputLease captureOutputNoticeLease() {
        Object accepted=acceptedPeerLifetime;
        StatsPeer bound=statsPeer;
        PeerOutput output=peerOutput;
        long peer=connectedPeer;
        if (accepted==null || bound==null || bound.acceptedLifetime!=accepted || bound.id!=peer
                || output==null || !output.current(peer) || stopped()) return null;
        OutputLease lease=new OutputLease(this::outputNoticeSnapshot, accepted, bound, output, peer, bound.valid);
        OutputLease.Observation observed=lease.observe();
        return observed!=null && observed.connected ? lease : null;
    }

    boolean hasRecentOutput(long now) {
        return hasRecentOutputAfter(connectedPeer, now, -1L);
    }

    boolean hasRecentOutputAfter(long peer, long now, long after) {
        PeerOutput output = peerOutput;
        return output != null && connectedPeer == peer && output.recentAfter(peer, now, after) && connectedPeer == peer;
    }

    private long currentPeerId() {
        PeerOutput output = peerOutput;
        long peer = connectedPeer;
        return output != null && output.current(peer) && connectedPeer == peer ? peer : 0L;
    }

    boolean isCurrentPeer(long peer) { return peer != 0L && currentPeerId() == peer; }

    /** A local diagnostic for an exact currently accepted peer, never a
     * capability or decoder ACK sent to a different transport. */
    DecoderSurfaceGeometry.Size submittedGeometry(long now){
        DecoderSurfaceGeometry.Window window=surfaceGeometry;
        PeerOutput output=peerOutput;Object accepted=acceptedPeerLifetime;
        long peer=currentPeerId();
        if(stopped()||peer==0||window==null||!window.matches(output,accepted))return null;
        DecoderSurfaceGeometry.Size size=window.current(now);
        return surfaceGeometry==window&&peerOutput==output&&acceptedPeerLifetime==accepted
                &&isCurrentPeer(peer)&&!stopped()?size:null;
    }

    DecoderSurfaceGeometry.Size submittedSdrGeometry(long now){
        DecoderSurfaceGeometry.Window window=surfaceGeometry;
        PeerOutput output=peerOutput;Object accepted=acceptedPeerLifetime;
        long peer=currentPeerId();
        if(stopped()||peer==0||window==null||!window.matches(output,accepted))return null;
        DecoderSurfaceGeometry.Size size=window.currentVisual(now);
        return surfaceGeometry==window&&peerOutput==output&&acceptedPeerLifetime==accepted
                &&isCurrentPeer(peer)&&!stopped()?size:null;
    }

    @Override Decoder openDecoder(String mime) throws Exception {
        if (stopped() || !surface.isValid()) return null;
        if (peerDoviP81 != null) {
            if (!HEVC.equals(mime)) throw new IllegalStateException("DOVI P8.1 requires HEVC Annex-B, no AVC fallback");
            // Defer hardware initialization until original parameter sets + IDR + one RPU arrive.
            return new DolbyDecoder(peerDoviP81);
        }
        MediaFormat format = MediaFormat.createVideoFormat(mime,
                StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        // Incoming SPS/VPS still controls the actual encoded frame timing. These optional
        // decoder scheduling hints reflect the real display at the start of this peer,
        // not an assumed fixed refresh rate. Reconnection creates fresh hints.
        float refresh = VRFusionService.readActiveDisplayRefreshHz(activity.get());
        if (refresh > 0f) {
            format.setFloat(MediaFormat.KEY_FRAME_RATE, refresh);
            format.setFloat(MediaFormat.KEY_OPERATING_RATE, refresh);
        }
        format.setInteger(MediaFormat.KEY_MAX_WIDTH, 2560);
        format.setInteger(MediaFormat.KEY_MAX_HEIGHT, 1440);
        format.setInteger(MediaFormat.KEY_PRIORITY, 0);
        // Let SPS/VUI choose limited/full range; forcing full range breaks HDR and limited SDR.
        if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);

        boolean explicitHdrPlus = HEVC.equals(mime) && peerHdr10Plus;
        String hdrDecoder = null;
        if (explicitHdrPlus) {
            hdrDecoder = AndroidHdrCapabilities.findHdr10PlusDecoder(
                    StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
            if (hdrDecoder == null) throw new IllegalStateException("No explicit hardware HEVC HDR10+ decoder");
            // HEVC ST 2094-40 comes in-band with each complete access unit. Android's
            // PARAMETER_KEY_HDR10_PLUS_INFO is for OUT-OF-BAND profiles (not HEVC).
            format.setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10Plus);
        }
        MediaCodec candidate = explicitHdrPlus ? MediaCodec.createByCodecName(hdrDecoder) : MediaCodec.createDecoderByType(mime);
        boolean transferred = false;
        try {
            if (stopped() || !surface.isValid()) return null;
            candidate.configure(format, surface, null, 0);
            if (stopped() || !surface.isValid()) return null;
            candidate.start();
            String codecName = mime;
            try { codecName = candidate.getName(); }
            catch (RuntimeException ignored) { /* Decoder diagnostics must not stop playback. */ }
            boolean legacyHevcAu = HEVC.equals(mime) && "OMX.qcom.video.decoder.hevc".equalsIgnoreCase(codecName);
            Decoder result = new AndroidDecoder(candidate, HEVC.equals(mime), refresh, legacyHevcAu || explicitHdrPlus, explicitHdrPlus, false,
                    legacyHevcAu && !explicitHdrPlus ? new LegacyHevcStartupObservation(System.nanoTime()) : null);
            transferred = true;
            Log.i(TAG, "MediaCodec " + codecName + " (" + mime + ") started legacyHevcAu=" + legacyHevcAu + " hdr10PlusExplicitAu=" + explicitHdrPlus);
            return result;
        } finally {
            // An ordinarily unsupported codec can be retried on the next SPS/VPS. Never
            // advertise that another decoder is safe if releasing a partial candidate fails.
            if (!transferred) release(candidate);
        }
    }

    private void release(MediaCodec codec) {
        boolean released = false;
        try {
            codec.release();
            released = true;
        } finally {
            if (!released) {
                Log.e(TAG, "Decoder release did not complete; video remains disabled until process restart");
                releaseUncertain();
            }
        }
    }

    @Override void switched(String mime) {
        MainActivity target = activity.get();
        long peer = currentPeerId();
        if (target != null && peer != 0L) target.videoCodecChanged(this, peer, mime);
    }
    @Override void error(String where, Exception failure) { Log.w(TAG, where, failure); }

    /** Experimental Dolby path: no ordinary HEVC fallback, requires real DV configuration and IDR. */
    private final class DolbyDecoder implements Decoder, HevcAccessUnit.Sink {
        final DolbyP81Config config;
        final HevcAccessUnit assembler;
        AndroidDecoder decoder;
        boolean notifiedInvalid, hardwareFailed;

        DolbyDecoder(DolbyP81Config config) {
            this.config = config;
            assembler = new HevcAccessUnit(2 * 1024 * 1024, this);
        }

        @Override public void feed(byte[] nal, int offset, int length, int header) {

            assembler.accept(nal, offset, length, header, 0);
        }
        @Override public void lostNal() { assembler.lostNal(); }
        @Override public long outputPollMillis() { return VideoSession.outputPollMillis(config.fps); }
        @Override public void drain() { if (decoder != null) decoder.drain(); }
        @Override public void onPeerConnected() { if (decoder != null) decoder.onPeerConnected(); }
        @Override public void complete(byte[] data,int length,boolean idr,boolean headers,int hdr) {
            // The assembler always invokes the extended method below.
        }
        @Override public void completeDolby(byte[] data,int length,boolean idr,boolean headers,int hdr,int rpuCount) {
            if (stopped() || hardwareFailed) return;
            if (rpuCount != 1) {
                reject("missing, duplicate or structurally invalid single-layer RPU");
                return;
            }
            if (decoder == null) {
                if (!idr || !headers) return;
                byte[] csd = DolbyP81Config.parameterSets(data,length);
                if (csd == null) { reject("missing original bounded VPS/SPS/PPS"); return; }
                AndroidHdrCapabilities.P81Candidate selected = AndroidHdrCapabilities.findP81Decoder(activity.get(),config);
                if (selected == null) { reject("display/hardware/profile/rate no longer confirmed"); return; }
                MediaFormat format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_DOLBY_VISION,
                        StereoGeometry.STREAM_WIDTH,StereoGeometry.STREAM_HEIGHT);
                format.setInteger(MediaFormat.KEY_PROFILE,MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheSt);
                format.setInteger(MediaFormat.KEY_LEVEL,DolbyP81Config.androidLevel(config.levelId));
                format.setFloat(MediaFormat.KEY_FRAME_RATE,config.fps);
                format.setFloat(MediaFormat.KEY_OPERATING_RATE,config.fps);
                format.setInteger(MediaFormat.KEY_COLOR_FORMAT,MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
                format.setInteger(MediaFormat.KEY_PRIORITY,0);
                if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY,1);
                format.setByteBuffer("csd-0",ByteBuffer.wrap(csd));
                format.setByteBuffer("csd-2",ByteBuffer.wrap(config.configBytes()));
                MediaCodec candidate = null;
                boolean transferred = false;
                try {
                    candidate = MediaCodec.createByCodecName(selected.name);
                    if (stopped() || !surface.isValid()) return;
                    candidate.configure(format,surface,null,0);
                    if (stopped() || !surface.isValid()) return;
                    candidate.start();
                    decoder = new AndroidDecoder(candidate,true,config.fps,true,false,true,null);
                    transferred = true;
                    doviDecoderStarted = true;
                    notifiedInvalid = false;
                    Log.i(TAG,"DOVI_P81 decoder started mime=video/dolby-vision codec=" + selected.name
                            + " profile=256 levelId=" + config.levelId + " fps=" + config.fps + " csd0Bytes=" + csd.length + " csd2Bytes=24");
                } catch (Exception failure) {
                    hardwareFailed = true;
                    reject("hardware Dolby configure/start failed: " + failure.getClass().getSimpleName());
                    return;
                } finally { if (!transferred && candidate != null) release(candidate); }
            }
            if (decoder != null) {
                if (decoder.submitLegacyAu(data,length,idr,headers,0)) decoder.doviRpuQueued++;
                else reject("Dolby AU input lost; restart only at real IDR with configuration");
            }
        }
        @Override public void lost() { reject("oversized or malformed Dolby AU"); }
        private void reject(String reason) {
            if (!notifiedInvalid) { Log.w(TAG,"DOVI_P81 not decoding: " + reason); notifiedInvalid = true; }
            close();
        }
        @Override public void close() {
            doviDecoderStarted = false;
            AndroidDecoder old = decoder; decoder = null;
            if (old != null) old.close();
        }
    }

    private final class AndroidDecoder implements Decoder, DecodedOutputDrain.CodecOutput {
        private final MediaCodec codec;
        private final boolean completeHevcAu;
        private StatsPeer diagnosticPeer;
        private DecoderActivity.Window diagnostic;
        private boolean diagnosticAttached;
        private DecoderSurfaceGeometry.Window geometryWindow;
        private final boolean hevc;
        private final HevcAccessUnit legacyAu;
        private final Hdr10PlusFrameTracker hdrFrameTracker;
        private long lastAuPts;
        private final HevcAccessUnit.Recovery auRecovery;
        private LegacyHevcStartupObservation startup;
        private int auLosses, auSkipped, doviRpuQueued;
        private final boolean dolby;
        private final MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        private final DecodedOutputDrain outputDrain = new DecodedOutputDrain();
        private final String[] staticFormatKeys = {MediaFormat.KEY_WIDTH, MediaFormat.KEY_HEIGHT,
                "crop-left", "crop-top", "crop-right", "crop-bottom", MediaFormat.KEY_COLOR_FORMAT,
                MediaFormat.KEY_COLOR_STANDARD, MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.KEY_COLOR_RANGE,
                MediaFormat.KEY_PROFILE, MediaFormat.KEY_LEVEL, "stride", "slice-height", "sar-width", "sar-height"};
        // Include crop-key presence: missing and malformed present edges must
        // not collapse to the same static format signature.
        private final int[] staticFormatValues = new int[staticFormatKeys.length + 1];
        private final DecodedOutputDrain.FormatSignature formatSignature =
                new DecodedOutputDrain.FormatSignature(staticFormatValues.length);
        private int formatEvents, formatStaticChanges, formatHdr10PlusEvents, formatHdr10PlusMaxBytes;
        private static final long REPORT_INTERVAL_NS = 2_000_000_000L;
        private static final long MIN_AU_IDLE_DRAIN_NS = 1_000_000L;
        private long sampleFrom, outputPollMillis, lastDrainNanos;
        private boolean inputSubmittedSinceDrain;
        private final InputReceipt legacyAdmissionReceipt=new InputReceipt();
        private final DirectInputAdmission directAdmission;
        private boolean directInputStarted, directOutputSeen;
        private long firstDirectInputNanos;
        private int queuedPictures, inputTimeouts, inputTooLarge, ready, coalesced, submitted, stalePtsDropped;
        private final Hdr10PlusSeiProbe hdr10PlusProbe = new Hdr10PlusSeiProbe();
        private int hdr10PlusSeiReceived, hdr10PlusSeiQueued;
        private boolean hdr10PlusSeen, pqOutput, hdrOutputProbeUnavailable;
        private int hdrOutputFramesUntilProbe;
        private int hdrOutputSamples, hdrOutputNonempty, hdrOutputMaxBytes, hdrOutputUnknown;
        private int hdrOutputMatchedInputs, hdrOutputUnmatchedInputs, hdrOutputWithoutInputMetadata, hdrOutputChanges;

        AndroidDecoder(MediaCodec codec, boolean hevc, float refresh, boolean completeHevcAu, boolean explicitHdrPlus, boolean dolby, LegacyHevcStartupObservation startup) {
            this.startup = startup;
            this.codec = codec;
            this.hevc = hevc;
            this.dolby = dolby;
            this.completeHevcAu = completeHevcAu;
            directAdmission = completeHevcAu ? null : new DirectInputAdmission(
                    (timeout,retry)->codec.dequeueInputBuffer(timeout), this::drainNow,
                    VideoWorker.this::stopped, System::nanoTime, codec::getInputBuffer,
                    this::nextPts, (index,length,pts,flags)->codec.queueInputBuffer(index,0,length,pts,flags));
            attachDiagnosticWindow();
            attachGeometryWindow();
            this.outputPollMillis = VideoSession.outputPollMillis(refresh);
            hdrFrameTracker = explicitHdrPlus ? new Hdr10PlusFrameTracker() : null;
            auRecovery = completeHevcAu ? new HevcAccessUnit.Recovery() : null;
            legacyAu = completeHevcAu && !dolby ? new HevcAccessUnit(2 * 1024 * 1024, new HevcAccessUnit.Sink() {
                @Override public void complete(byte[] data, int length, boolean idr, boolean parameterSets, int hdr) {
                    submitLegacyAu(data, length, idr, parameterSets, hdr);
                }
                @Override public void lost() { recoverLegacyAu(false); }
            }) : null;
        }

        @Override public long outputPollMillis() { return outputPollMillis; }
        @Override public boolean requiresFreshPeerAfterDecoderError() { return !completeHevcAu; }

        @Override public void feed(byte[] nal, int offset, int length, int header) {
            // Direct per-NAL playback already consumed this optional H.264
            // access-unit boundary; do not spend a vendor codec input slot on it.
            // Complete-AU/Dolby paths retain their original bytes and delimiters.
            if (!completeHevcAu && AnnexBReader.isAvcAccessUnitDelimiter(nal, header, offset + length)) return;
            int first = nal[header] & 0xFF;
            int type = hevc ? (first >> 1) & 0x3F : first & 0x1F;
            boolean picture = hevc ? type <= 31 : type >= 1 && type <= 5;
            if (picture && sampleFrom == 0) sampleFrom = System.nanoTime();
            // Count only complete HEVC SEI with the HDR10+ T.35 application header.
            // No raw metadata or video data is retained or logged by the diagnostic.
            int hdrMessages = hevc && (type == 39 || type == 40)
                    ? hdr10PlusProbe.count(nal, header, offset + length) : 0;
            if (hdrMessages > 0) {
                hdr10PlusSeiReceived += hdrMessages;
                hdr10PlusSeen = true;
            }
            if (legacyAu != null) {
                legacyAu.accept(nal, offset, length, header, hdrMessages);
                return;
            }
            long now = System.nanoTime();
            if (!directInputStarted) { directInputStarted = true; firstDirectInputNanos = now; }
            long budget = directInputBudget(firstDirectInputNanos, now, directOutputSeen);
            boolean config = hevc ? type >= 32 && type <= 34 : type == 7 || type == 8;
            boolean key = hevc ? type >= 19 && type <= 21 : type == 5;
            int flags = config ? MediaCodec.BUFFER_FLAG_CODEC_CONFIG : key ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0;
            DirectInputAdmission.Result admitted = directAdmission.submit(now,budget,nal,offset,length,flags);
            if (admitted == DirectInputAdmission.Result.QUEUED) {
                inputSubmittedSinceDrain = true;
                if (picture) {queuedPictures++; DecoderActivity.Window w=attachedDiagnostic(); if(w!=null)w.input(SystemClock.elapsedRealtime(),length);}
                hdr10PlusSeiQueued += hdrMessages;
            } else if (!stopped() && admitted != DirectInputAdmission.Result.STOPPED) {
                // Retiring the exact peer/codec releases any held input. An
                // empty fabricated buffer cannot repair a lost reference NAL.
                if (admitted == DirectInputAdmission.Result.TIMEOUT) {
                    if (picture) {inputTimeouts++; DecoderActivity.Window w=attachedDiagnostic(); if(w!=null)w.timeout(SystemClock.elapsedRealtime());}
                    throw new PeerDiscontinuity("direct NAL input timeout type=" + type
                            + " hevc=" + hevc + " pictures=" + queuedPictures + " submitted=" + submitted);
                }
                if (picture) {inputTooLarge++; DecoderActivity.Window w=attachedDiagnostic(); if(w!=null)w.tooLarge(SystemClock.elapsedRealtime());}
                throw new PeerDiscontinuity("direct NAL input capacity");
            }
        }

        @Override public void onPeerConnected() {
            attachDiagnosticWindow();
            attachGeometryWindow();
        }

        private void attachGeometryWindow(){
            PeerOutput output=peerOutput;Object accepted=acceptedPeerLifetime;
            long peer=currentPeerId();
            if(stopped()||peer==0||output==null||accepted==null)return;
            if(geometryWindow!=null&&geometryWindow.matches(output,accepted))return;
            if(geometryWindow!=null)geometryWindow.retire();
            DecoderSurfaceGeometry.Window fresh=new DecoderSurfaceGeometry.Window(output,accepted);
            if(!stopped()&&peerOutput==output&&acceptedPeerLifetime==accepted&&isCurrentPeer(peer)){
                geometryWindow=fresh;surfaceGeometry=fresh;
            }
        }

        private boolean currentGeometry(DecoderSurfaceGeometry.Window window){
            return window!=null&&window==surfaceGeometry&&window==geometryWindow
                    &&window.matches(peerOutput,acceptedPeerLifetime)&&currentPeerId()!=0&&!stopped();
        }

        private void attachDiagnosticWindow() {
            if (diagnosticAttached || stopped()) return;
            StatsPeer peer = statsPeer;
            if (peer == null || peer.id == 0L || peer.id != connectedPeer
                    || currentPeerId() != peer.id || !peer.valid.getAsBoolean()) return;
            final long stamp = SystemClock.elapsedRealtimeNanos();
            DecoderActivity.Window fresh = new DecoderActivity.Window(
                    STATS_GENERATION.updateAndGet(v -> Math.max(v + 1, stamp)),
                    peer.id, completeHevcAu);
            if (!stopped() && statsPeer == peer && peer.id == connectedPeer
                    && currentPeerId() == peer.id && peer.valid.getAsBoolean()) {
                diagnosticPeer = peer;
                diagnostic = fresh;
                diagnosticAttached = true;
                currentStats = fresh;
            }
        }

        private DecoderActivity.Window attachedDiagnostic() {
            StatsPeer peer = diagnosticPeer;
            DecoderActivity.Window window = diagnostic;
            if (window == null || peer == null) return null;
            if (stopped() || statsPeer != peer || currentStats != window
                    || peer.id != connectedPeer || currentPeerId() != peer.id) {
                window.invalidate();
                if (currentStats == window) currentStats = null;
                return null;
            }
            return window;
        }

        @Override public void lostNal() {
            if (legacyAu != null) legacyAu.lostNal();
            else if (!completeHevcAu) throw new PeerDiscontinuity("direct NAL parser loss");
        }

        private void recoverLegacyAu(boolean heldInput) {
            auLosses++;
            boolean flush = auRecovery.lost(heldInput);
            // On a dropped reference AU, revoke pending output and await a real IDR
            // plus its original repeated parameter sets (no invented configuration).
            if (flush && !stopped()) {
                DecoderActivity.Window w = attachedDiagnostic();
                if (w != null) w.invalidate();
                if(geometryWindow!=null)geometryWindow.flushed();
                codec.flush();
                if (hdrFrameTracker != null) hdrFrameTracker.clear();
            }
        }

        private long nextPts() {
            long pts = Math.max(lastAuPts + 1, System.nanoTime() / 1000L);
            lastAuPts = pts;
            return pts;
        }

        // A pre-opened decoder may be idle until its first AU. Bind the observation
        // only to the actual accepted peer; never log a retired/replaced lifetime.
        private Object startupOwner() {
            Object accepted = acceptedPeerLifetime;
            PeerOutput output = peerOutput;
            long peer = currentPeerId();
            return !stopped() && accepted != null && peer != 0 && output != null
                    && output.current(peer) && acceptedPeerLifetime == accepted
                    && peerOutput == output && connectedPeer == peer ? accepted : null;
        }

        private boolean submitLegacyAu(byte[] data, int length, boolean idr, boolean parameterSets, int hdr) {
            if (stopped()) return false;
            boolean allowed = auRecovery.accept(idr, parameterSets);
            boolean observe = startup != null && startup.canBegin()
                    && startup.begin(startupOwner(), allowed, System.nanoTime());
            if (!allowed) { auSkipped++; return false; }
            if (sampleFrom == 0) sampleFrom = System.nanoTime();
            final boolean observeAu=observe;
            final long admissionStarted=System.nanoTime();
            int index=awaitInputAdmission(admissionStarted,DIRECT_NORMAL_INPUT_NS,(timeout,retry)->{
                // reportVideoSample may retire the startup observation during
                // the shared drain. Record only native calls that really ran.
                boolean sampling=observeAu&&startup!=null&&(!retry||startup.collecting());
                long before=sampling?System.nanoTime():0;
                int acquired=codec.dequeueInputBuffer(timeout);
                if(sampling)startup.dequeue(startupOwner(),retry,acquired>=0,before,System.nanoTime());
                return acquired;
            },this::drainNow,VideoWorker.this::stopped,System::nanoTime,legacyAdmissionReceipt);
            observe=observe&&startup!=null&&startup.collecting();
            if(stopped())return false;
            long admittedAt=System.nanoTime();
            if(index<0||!inputBudgetCurrent(admissionStarted,legacyAdmissionReceipt.observedAt(),admittedAt,DIRECT_NORMAL_INPUT_NS))
                return legacyInputTimeout(index>=0||index==INPUT_HELD_REJECTED,observe);
            ByteBuffer input = codec.getInputBuffer(index);
            if (input != null) input.clear();
            if (input == null || input.remaining() < length) {
                inputTooLarge++;
                if (observe && startup != null) startup.tooLarge(startupOwner(), System.nanoTime());
                recoverLegacyAu(true); // flush returns the held buffer, do not queue an empty frame
                DecoderActivity.Window w = attachedDiagnostic();
                if (w != null) w.tooLarge(SystemClock.elapsedRealtime());
                return false;
            }
            input.put(data, 0, length);
            if (!stopped()) {
                long pts = nextPts();
                // A slow getInputBuffer or copy can also consume the last
                // admission budget. Never queue that expired held slot.
                if(!inputBudgetCurrent(admissionStarted,admittedAt,System.nanoTime(),DIRECT_NORMAL_INPUT_NS))
                    return legacyInputTimeout(true,observe);
                if(stopped())return false;
                codec.queueInputBuffer(index, 0, length, pts, idr ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0);
                inputSubmittedSinceDrain = true;
                if (hdrFrameTracker != null) hdrFrameTracker.record(pts, hdr);
                auRecovery.submitted();
                queuedPictures++;
                if (observe && startup != null) startup.queued(startupOwner(), System.nanoTime());
                DecoderActivity.Window w = attachedDiagnostic();
                if (w != null) w.input(SystemClock.elapsedRealtime(),length);
                hdr10PlusSeiQueued += hdr;
                return true;
            }
            return false;
        }

        private boolean legacyInputTimeout(boolean heldInput,boolean observe) {
            if(stopped())return false;
            inputTimeouts++;
            if(observe&&startup!=null)startup.timeout(startupOwner(),System.nanoTime());
            recoverLegacyAu(heldInput); // never queue a fabricated empty reference AU
            DecoderActivity.Window w=attachedDiagnostic();
            if(w!=null)w.timeout(SystemClock.elapsedRealtime());
            return false;
        }

        @Override public void drain() {
            long now = System.nanoTime();
            if ((legacyAu != null || dolby) && !inputSubmittedSinceDrain
                    && lastDrainNanos != 0 && now - lastDrainNanos < MIN_AU_IDLE_DRAIN_NS) {
                return;
            }
            drainNow(now);
        }

        private void drainNow() {
            drainNow(System.nanoTime());
        }

        private void drainNow(long now) {
            lastDrainNanos = now;
            inputSubmittedSinceDrain = false;
            boolean renderedOutputThisDrain = outputDrain.drain(this);
            ready += outputDrain.readyFrames();
            stalePtsDropped += outputDrain.staleFrames();
            if (renderedOutputThisDrain) {
                directOutputSeen = true;
                coalesced += outputDrain.coalescedFrames();
                submitted++;
                PeerOutput output = peerOutput;
                if (output != null) output.submitted(SystemClock.elapsedRealtime());
                if (++rendered == 1 || rendered % 120 == 0) {
                    Log.i(TAG, "Submitted frame #" + rendered + " to SurfaceView");
                }
            }
            DecoderActivity.Window window = attachedDiagnostic();
            if (window != null && diagnosticPeer.valid.getAsBoolean()) {
                long observed = SystemClock.elapsedRealtime();
                window.outputs(observed, outputDrain.readyFrames(), renderedOutputThisDrain ? outputDrain.coalescedFrames() : 0, renderedOutputThisDrain, outputDrain.staleFrames());
                window.publish(observed);
            } else if (window != null) {
                window.invalidate();
                if (currentStats == window) currentStats = null;
            }
            if (startup != null && startup.collecting()
                    && (outputDrain.readyFrames() > 0 || renderedOutputThisDrain)) {
                startup.output(startupOwner(), outputDrain.readyFrames() > 0, renderedOutputThisDrain, System.nanoTime());
            }
            if (sampleFrom != 0 && !stopped()) reportVideoSample();
        }

        private void reportVideoSample() {
            long now = System.nanoTime();
            long elapsed = now - sampleFrom;
            if (elapsed < REPORT_INTERVAL_NS) return;
            // Do not repeatedly log while connected but idle.
            if (queuedPictures + inputTimeouts + inputTooLarge + ready + hdr10PlusSeiReceived + auLosses + auSkipped == 0) {
                sampleFrom = 0;
                return;
            }
            float refresh = VRFusionService.readActiveDisplayRefreshHz(activity.get());
            outputPollMillis = VideoSession.outputPollMillis(refresh);
            String startupFields = "";
            if (startup != null) {
                Object owner = startupOwner();
                startupFields = startup.finish(owner);
                startup = null;
                if (startupOwner() != owner) startupFields = "";
            }
            Log.i(TAG, "Video sample ms=" + elapsed / 1_000_000L
                    + " pictureNalsQueued=" + queuedPictures + " inputTimeout=" + inputTimeouts
                    + " inputTooLarge=" + inputTooLarge + " decodedReady=" + ready
                    + " coalesced=" + coalesced + " submitted=" + submitted + " stalePtsDropped=" + stalePtsDropped + " displayHz=" + refresh
                    + " outputPollMillis=" + outputPollMillis
                    + " formatEvents=" + formatEvents + " formatStaticChanges=" + formatStaticChanges
                    + " formatHdr10PlusEvents=" + formatHdr10PlusEvents
                    + " formatHdr10PlusMaxBytes=" + formatHdr10PlusMaxBytes
                    + (auRecovery != null ? " auLosses=" + auLosses + " auSkipped=" + auSkipped
                        + " waitingIdr=" + auRecovery.awaiting() : "")
                    + (dolby ? " doviRpuQueued=" + doviRpuQueued : "")
                    + (hevc && !dolby ? " hdr10PlusSeiReceived=" + hdr10PlusSeiReceived
                        + " hdr10PlusSeiQueued=" + hdr10PlusSeiQueued
                        + " hdr10PlusOutputSamples=" + hdrOutputSamples
                        + " hdr10PlusOutputNonempty=" + hdrOutputNonempty
                        + " hdr10PlusOutputMaxBytes=" + hdrOutputMaxBytes
                        + " hdr10PlusOutputUnknown=" + hdrOutputUnknown
                        + (hdrFrameTracker != null ? " hdr10PlusOutputMatchedInputs=" + hdrOutputMatchedInputs
                            + " hdr10PlusOutputUnmatchedInputs=" + hdrOutputUnmatchedInputs
                            + " hdr10PlusOutputWithoutInputMetadata=" + hdrOutputWithoutInputMetadata
                            + " hdr10PlusOutputChanges=" + hdrOutputChanges : "") : "") + startupFields);
            sampleFrom = now;
            queuedPictures = inputTimeouts = inputTooLarge = ready = coalesced = submitted = stalePtsDropped = auLosses = auSkipped = 0;
            hdr10PlusSeiReceived = hdr10PlusSeiQueued = doviRpuQueued = 0;
            hdrOutputSamples = hdrOutputNonempty = hdrOutputMaxBytes = hdrOutputUnknown = 0;
            hdrOutputMatchedInputs = hdrOutputUnmatchedInputs = hdrOutputWithoutInputMetadata = hdrOutputChanges = 0;
            formatEvents = formatStaticChanges = formatHdr10PlusEvents = formatHdr10PlusMaxBytes = 0;
        }

        @Override public int pollOutput() {
            int id = codec.dequeueOutputBuffer(info, 0L);
            if (id >= 0 && hdrFrameTracker != null && displayable() && !stopped()) {
                // BufferInfo belongs to this exact output, before coalescing/release.
                int expected = hdrFrameTracker.take(info.presentationTimeUs);
                if (expected < 0) hdrOutputUnmatchedInputs++;
                else if (expected == 0) hdrOutputWithoutInputMetadata++;
                else {
                    hdrOutputMatchedInputs++;
                    if (!hdrOutputProbeUnavailable && hdrOutputFramesUntilProbe-- <= 0) {
                        // Sample one out of 30 correlated frames, not every frame.
                        hdrOutputFramesUntilProbe = 29;
                        probeHdrOutput(id);
                    }
                }
            }
            return id;
        }
        @Override public long presentationTimeUs() { return info.presentationTimeUs; }
        @Override public boolean presentationFresh(long pts) {
            return LocalVideoAge.fresh(pts,System.nanoTime()/1000L);
        }
        @Override public boolean displayable() {
            return (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0;
        }
        private int formatInteger(MediaFormat format, String key) {
            try { return format.containsKey(key) ? format.getInteger(key) : Integer.MIN_VALUE; }
            catch (RuntimeException unavailable) { return Integer.MIN_VALUE; }
        }

        private ByteBuffer formatBuffer(MediaFormat format, String key) {
            try { return format.containsKey(key) ? format.getByteBuffer(key) : null; }
            catch (RuntimeException unavailable) { return null; }
        }

        @Override public void formatChanged() {
            long peer = currentPeerId();
            if (peer == 0L || stopped()) return;
            MediaFormat format = codec.getOutputFormat();
            formatEvents++;
            if (startup != null && startup.collecting()) startup.format(startupOwner(), System.nanoTime());
            // Dynamic HDR metadata may generate one format event per output. Process every
            // event but only print first/static changes, and sample dynamic sizes separately.
            int cropMask=0;
            for (int i = 0; i < staticFormatKeys.length; i++) {
                int value=staticFormatValues[i]=formatInteger(format,staticFormatKeys[i]);
                if(i>=2&&i<=5){
                    boolean present=true; // an unreadable present key is invalid, not missing
                    try{present=value!=Integer.MIN_VALUE||format.containsKey(staticFormatKeys[i]);}
                    catch(RuntimeException unavailable){}
                    if(present)cropMask|=1<<(i-2);
                }
            }
            staticFormatValues[staticFormatKeys.length]=cropMask;
            pqOutput = staticFormatValues[8] == MediaFormat.COLOR_TRANSFER_ST2084;
            ByteBuffer dynamic = formatBuffer(format, MediaFormat.KEY_HDR10_PLUS_INFO);
            int dynamicBytes = dynamic == null ? 0 : dynamic.remaining();
            if (dynamicBytes > 0) formatHdr10PlusEvents++;
            formatHdr10PlusMaxBytes = Math.max(formatHdr10PlusMaxBytes, dynamicBytes);
            boolean staticChanged = formatSignature.changed(staticFormatValues,
                    formatBuffer(format, MediaFormat.KEY_HDR_STATIC_INFO));
            if (!staticChanged) return;
            DecoderSurfaceGeometry.Window geometry=geometryWindow;
            if(geometry!=null)geometry.invalidate();
            formatStaticChanges++;
            Log.i(TAG, "MediaCodec Decoder Output Format: " + format);
            DecoderSurfaceGeometry.Size visible=DecoderSurfaceGeometry.layout(staticFormatValues[0],staticFormatValues[1],
                    cropMask,staticFormatValues[2],staticFormatValues[3],staticFormatValues[4],staticFormatValues[5],false);
            if(dolby&&!negotiatedDolbyLayout(visible))
                throw new IllegalStateException("DOVI P8.1 output size differs from negotiated stream");
            // Never fabricate missing crop edges or re-layout on malformed evidence.
            if(visible==null)return;
            // Dynamic-only format changes do not change crop/scaling; keep the exact existing
            // visible geometry policy and apply it on first/static changes only.
            try { codec.setVideoScalingMode(MediaCodec.VIDEO_SCALING_MODE_SCALE_TO_FIT); }
            catch (RuntimeException e) { Log.w(TAG, "Cannot set video scaling; using codec default", e); }
            if(currentGeometry(geometry))postLayout(geometry,geometry.offerLayout(visible),peer);
        }
        private boolean negotiatedDolbyLayout(DecoderSurfaceGeometry.Size size){
            return size!=null&&size.width==StereoGeometry.STREAM_WIDTH&&size.height==StereoGeometry.STREAM_HEIGHT;
        }
        // Layout dispatch crosses threads: inspect only immutable window tokens
        // and the outer worker's volatile peer/window publication.
        private boolean currentLayoutOwner(DecoderSurfaceGeometry.Window geometry,long peer){
            return geometry!=null&&geometry==surfaceGeometry&&geometry.matches(peerOutput,acceptedPeerLifetime)
                    &&isCurrentPeer(peer)&&!stopped()&&surface.isValid();
        }
        private void postLayout(DecoderSurfaceGeometry.Window geometry,DecoderSurfaceGeometry.Window.LayoutUpdate update,long peer){
            MainActivity target=activity.get();
            if(target==null||update==null||!currentLayoutOwner(geometry,peer)
                    ||(dolby&&!negotiatedDolbyLayout(update.size)))return;
            // The MainActivity method dispatches inline when already on its UI
            // thread. Recheck the decoder window and consume the exact newest
            // format here, not just at the earlier enqueue on the codec thread.
            target.runOnUiThread(()->{
                if(!currentLayoutOwner(geometry,peer)||!geometry.claimLayout(update))return;
                target.videoFormatChanged(VideoWorker.this,peer,new StereoGeometry.Size(update.size.width,update.size.height));
            });
        }
        @Override public boolean stopped() { return VideoWorker.this.stopped(); }
        @Override public boolean canRender() {
            return currentPeerId() != 0L && surface.isValid() && (auRecovery == null || !auRecovery.awaiting());
        }
        @Override public boolean releaseOutput(int id, boolean render) {
            return releaseSelected(id,render,0,false)==DecodedOutputDrain.ReleaseResult.RENDERED;
        }
        @Override public DecodedOutputDrain.ReleaseResult releaseSelected(int id,boolean render,long pts,boolean enforceAge) {
            // Only inspect the selected output before its buffer is released. One
            // inexpensive metadata query per 120 rendered outputs; never touch pixels.
            render = render && !stopped() && canRender();
            if (render && !dolby && hdrFrameTracker == null && hevc && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
                    && (pqOutput || hdr10PlusSeen) && !hdrOutputProbeUnavailable
                    && hdrOutputFramesUntilProbe-- <= 0) {
                hdrOutputFramesUntilProbe = 119;
                probeHdrOutput(id);
            }
            // Read the exact chosen buffer, never the global format of the
            // last dequeued output. Throttle metadata to at most 2 Hz.
            DecoderSurfaceGeometry.Window geometry=geometryWindow;
            DecoderSurfaceGeometry.Window.Probe geometryProbe=null;
            DecoderSurfaceGeometry.Size size=null;
            if(render&&currentGeometry(geometry)){
                geometryProbe=geometry.begin(SystemClock.elapsedRealtime());
                if(geometryProbe!=null)try{
                    final MediaFormat actual=codec.getOutputFormat(id);
                    size=DecoderSurfaceGeometry.read(new DecoderSurfaceGeometry.Keys(){
                        public boolean contains(String key){return actual.containsKey(key);}
                        public int integer(String key){return actual.getInteger(key);}
                    });
                }catch(RuntimeException unavailable){/* Unknown, no fallback geometry. */}
            }
            // Native metadata may have blocked whilst Stop or peer retirement won.
            // Release every acquired buffer, but never start another stale render.
            render = render && !stopped() && canRender() && !stopped();
            // The chosen PTS is immutable; metadata work can consume the age
            // budget. The first valid Surface submission keeps its startup fence.
            boolean expired=render&&enforceAge&&!presentationFresh(pts);
            render=render&&!expired;
            boolean submittedGeometry=false;
            try{
                codec.releaseOutputBuffer(id, render);
                submittedGeometry=render;
            }finally{
                if(geometryProbe!=null){
                    DecoderSurfaceGeometry.Window.LayoutUpdate update=geometry.complete(geometryProbe,SystemClock.elapsedRealtime(),
                            submittedGeometry&&currentGeometry(geometry)?size:null);
                    if(update!=null)postLayout(geometry,update,currentPeerId());
                }
            }
            return expired?DecodedOutputDrain.ReleaseResult.EXPIRED:render?
                    DecodedOutputDrain.ReleaseResult.RENDERED:DecodedOutputDrain.ReleaseResult.DROPPED;
        }

        private void probeHdrOutput(int id) {
            try {
                MediaFormat output = codec.getOutputFormat(id);
                ByteBuffer metadata = output.containsKey(MediaFormat.KEY_HDR10_PLUS_INFO)
                        ? output.getByteBuffer(MediaFormat.KEY_HDR10_PLUS_INFO) : null;
                int bytes = metadata == null ? 0 : metadata.remaining();
                hdrOutputSamples++;
                if (bytes > 0) {
                    hdrOutputNonempty++;
                    if (hdrFrameTracker != null && hdrFrameTracker.changed(metadata)) hdrOutputChanges++;
                }
                hdrOutputMaxBytes = Math.max(hdrOutputMaxBytes, bytes);
            } catch (RuntimeException unavailable) {
                hdrOutputUnknown++;
                hdrOutputProbeUnavailable = true;
            }
        }

        @Override public void close() {
            if(geometryWindow!=null){
                geometryWindow.retire();
                if(surfaceGeometry==geometryWindow)surfaceGeometry=null;
                geometryWindow=null;
            }
            if (startup != null) { startup.cancel(); startup = null; }
            DecoderActivity.Window window = diagnostic;
            if (window != null) {
                window.invalidate();
                if (currentStats == window) currentStats = null;
            }
            try { codec.stop(); }
            catch (RuntimeException e) { error("codec stop", e); }
            finally { release(codec); }
        }
    }
}
