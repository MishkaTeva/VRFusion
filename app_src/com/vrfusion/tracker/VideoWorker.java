package com.vrfusion.tracker;

import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.os.Build;
import android.util.Log;
import android.view.Surface;
import java.io.IOException;
import java.lang.ref.WeakReference;
import java.net.InetSocketAddress;
import java.nio.ByteBuffer;
import java.nio.channels.ServerSocketChannel;
import java.nio.channels.SocketChannel;

/** Transport and MediaCodec adapters for one immutable Surface generation. */
final class VideoWorker extends VideoSession {
    private static final String TAG = "VideoWorker";
    private final WeakReference<MainActivity> activity;
    private final Surface surface;
    private final int port;
    volatile long lastPacketTime;
    volatile long connectedPeer;
    private long rendered;

    VideoWorker(MainActivity activity, Surface surface, int port, String initialMime) {
        super(initialMime);
        this.activity = new WeakReference<>(activity);
        this.surface = surface;
        this.port = port;
    }

    @Override void receive() throws InterruptedException {
        ByteBuffer bytes = ByteBuffer.wrap(chunk);
        long sequence = 0;
        while (!stopped()) {
            // NIO accept and read are interruptible. The TCP reader owns and closes both
            // channels even if Stop happened just before bind or just after accept.
            try (ServerSocketChannel listener = ServerSocketChannel.open()) {
                if (stopped()) return;
                listener.socket().setReuseAddress(true);
                listener.bind(new InetSocketAddress(port));
                Log.i(TAG, "TCP Video Server listening on port " + port + " (USB/Wi-Fi)");
                while (!stopped()) {
                    boolean announced = false;
                    try (SocketChannel client = listener.accept()) {
                        if (stopped()) return;
                        client.socket().setTcpNoDelay(true);
                        client.socket().setReceiveBufferSize(2 * 1024 * 1024);
                        connectedPeer = ++sequence;
                        Log.i(TAG, "Video stream connected");
                        if (!deliver(CONNECT)) return;
                        announced = true;
                        while (!stopped()) {
                            bytes.clear();
                            int count = client.read(bytes);
                            if (stopped()) return;
                            if (count < 0) break;
                            if (count == 0) continue;
                            lastPacketTime = System.currentTimeMillis();
                            if (!deliver(count)) return;
                        }
                    } catch (IOException e) {
                        if (stopped()) return;
                        if (!listener.isOpen()) throw e;
                        error("TCP client", e);
                    } finally {
                        connectedPeer = 0;
                        lastPacketTime = 0;
                        if (announced && !stopped()) deliver(EOF);
                    }
                }
            } catch (IOException e) {
                if (stopped()) return;
                error("TCP listener (retry in 500ms)", e);
                Thread.sleep(500);
            }
        }
    }

    @Override Decoder openDecoder(String mime) throws Exception {
        if (stopped() || !surface.isValid()) return null;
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
        format.setInteger(MediaFormat.KEY_COLOR_RANGE, 1);
        if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);

        MediaCodec candidate = MediaCodec.createDecoderByType(mime);
        boolean transferred = false;
        try {
            if (stopped() || !surface.isValid()) return null;
            candidate.configure(format, surface, null, 0);
            if (stopped() || !surface.isValid()) return null;
            candidate.start();
            Decoder result = new AndroidDecoder(candidate, HEVC.equals(mime));
            transferred = true;
            String codecName = mime;
            try { codecName = candidate.getName(); }
            catch (RuntimeException ignored) { /* Decoder diagnostics must not stop playback. */ }
            Log.i(TAG, "MediaCodec " + codecName + " (" + mime + ") started");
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
        if (target != null) target.videoCodecChanged(this, mime);
    }
    @Override void error(String where, Exception failure) { Log.w(TAG, where, failure); }

    private final class AndroidDecoder implements Decoder, DecodedOutputDrain.CodecOutput {
        private final MediaCodec codec;
        private final boolean hevc;
        private final MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        private final DecodedOutputDrain outputDrain = new DecodedOutputDrain();
        private static final long REPORT_INTERVAL_NS = 2_000_000_000L;
        private long sampleFrom;
        private int queuedPictures, inputTimeouts, inputTooLarge, ready, coalesced, submitted;

        AndroidDecoder(MediaCodec codec, boolean hevc) { this.codec = codec; this.hevc = hevc; }

        @Override public void feed(byte[] nal, int offset, int length, int header) {
            int first = nal[header] & 0xFF;
            int type = hevc ? (first >> 1) & 0x3F : first & 0x1F;
            boolean picture = hevc ? type <= 31 : type >= 1 && type <= 5;
            if (picture && sampleFrom == 0) sampleFrom = System.nanoTime();
            int index = codec.dequeueInputBuffer(10000);
            if (index < 0 && !stopped()) {
                drain();
                if (!stopped()) index = codec.dequeueInputBuffer(10000);
            }
            if (stopped()) return;
            if (index < 0) {
                if (picture) inputTimeouts++;
                return;
            }
            ByteBuffer input = codec.getInputBuffer(index);
            if (input != null) input.clear();
            if (input == null || input.remaining() < length) {
                if (!stopped()) {
                    codec.queueInputBuffer(index, 0, 0, 0L, 0);
                    if (picture) inputTooLarge++;
                }
                return;
            }
            input.put(nal, offset, length);
            boolean config = hevc ? type >= 32 && type <= 34 : type == 7 || type == 8;
            boolean key = hevc ? type >= 19 && type <= 21 : type == 5;
            int flags = config ? MediaCodec.BUFFER_FLAG_CODEC_CONFIG : key ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0;
            if (!stopped()) {
                codec.queueInputBuffer(index, 0, length, System.nanoTime() / 1000L, flags);
                if (picture) queuedPictures++;
            }
        }

        @Override public void drain() {
            boolean display = outputDrain.drain(this);
            ready += outputDrain.readyFrames();
            coalesced += outputDrain.coalescedFrames();
            if (display) {
                submitted++;
                if (++rendered == 1 || rendered % 120 == 0) {
                    Log.i(TAG, "Submitted frame #" + rendered + " to SurfaceView");
                }
            }
            if (sampleFrom != 0 && !stopped()) reportVideoSample();
        }

        private void reportVideoSample() {
            long now = System.nanoTime();
            long elapsed = now - sampleFrom;
            if (elapsed < REPORT_INTERVAL_NS) return;
            // Do not repeatedly log while connected but idle.
            if (queuedPictures + inputTimeouts + inputTooLarge + ready == 0) {
                sampleFrom = 0;
                return;
            }
            float refresh = VRFusionService.readActiveDisplayRefreshHz(activity.get());
            Log.i(TAG, "Video sample ms=" + elapsed / 1_000_000L
                    + " pictureNalsQueued=" + queuedPictures + " inputTimeout=" + inputTimeouts
                    + " inputTooLarge=" + inputTooLarge + " decodedReady=" + ready
                    + " coalesced=" + coalesced + " submitted=" + submitted + " displayHz=" + refresh);
            sampleFrom = now;
            queuedPictures = inputTimeouts = inputTooLarge = ready = coalesced = submitted = 0;
        }

        @Override public int pollOutput() { return codec.dequeueOutputBuffer(info, 0L); }
        @Override public long presentationTimeUs() { return info.presentationTimeUs; }
        @Override public boolean displayable() {
            return (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0;
        }
        @Override public void formatChanged() {
            MediaFormat format = codec.getOutputFormat();
            Log.i(TAG, "MediaCodec Decoder Output Format: " + format);
            if (!format.containsKey(MediaFormat.KEY_WIDTH) || !format.containsKey(MediaFormat.KEY_HEIGHT)) return;
            int width = format.getInteger(MediaFormat.KEY_WIDTH);
            int height = format.getInteger(MediaFormat.KEY_HEIGHT);
            StereoGeometry.Size visible = StereoGeometry.visibleSize(width, height,
                    format.containsKey("crop-left") ? format.getInteger("crop-left") : 0,
                    format.containsKey("crop-top") ? format.getInteger("crop-top") : 0,
                    format.containsKey("crop-right") ? format.getInteger("crop-right") : width - 1,
                    format.containsKey("crop-bottom") ? format.getInteger("crop-bottom") : height - 1);
            // The SurfaceView is fitted to the visible frame by MainActivity, not to the
            // phone panel. Do not select the cropping/scaling mode for fullscreen video.
            try { codec.setVideoScalingMode(MediaCodec.VIDEO_SCALING_MODE_SCALE_TO_FIT); }
            catch (RuntimeException e) { Log.w(TAG, "Cannot set video scaling; using codec default", e); }
            MainActivity target = activity.get();
            if (target != null) target.videoFormatChanged(VideoWorker.this, visible);
        }
        @Override public boolean stopped() { return VideoWorker.this.stopped(); }
        @Override public boolean canRender() { return surface.isValid(); }
        @Override public void releaseOutput(int id, boolean render) {
            codec.releaseOutputBuffer(id, render);
        }

        @Override public void close() {
            try { codec.stop(); }
            catch (RuntimeException e) { error("codec stop", e); }
            finally { release(codec); }
        }
    }
}
