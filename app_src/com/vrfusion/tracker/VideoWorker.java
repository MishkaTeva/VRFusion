package com.vrfusion.tracker;

import android.media.MediaCodec;
import android.os.Build;
import android.util.Log;
import java.io.InputStream;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.nio.ByteBuffer;

public class VideoWorker implements Runnable {
    private static final String TAG = "VideoWorker";
    private final MainActivity activity;
    private final int port;
    private ServerSocket serverSocket;
    private Thread outputThread;
    private volatile boolean isRunning = true;
    private volatile Socket currentClient;
    private long totalRenderedFrames = 0;

    public VideoWorker(MainActivity activity, int port) {
        this.activity = activity;
        this.port = port;
    }

    public void close() {
        isRunning = false;
        try {
            if (currentClient != null && !currentClient.isClosed()) {
                currentClient.close();
            }
        } catch (Exception ignored) {}
        try {
            if (serverSocket != null && !serverSocket.isClosed()) {
                serverSocket.close();
            }
        } catch (Exception ignored) {}
    }

    @Override
    public void run() {
        byte[] readBuf = new byte[65536];
        AnnexBReader reader = new AnnexBReader(2 * 1024 * 1024, this::feedToCodec);

        // Dedicated background thread to continuously pull and render decoded video frames
        startOutputDrainThread();

        while (activity.isDecodingActive() && isRunning) {
            try {
                if (serverSocket == null || serverSocket.isClosed()) {
                    serverSocket = new ServerSocket();
                    serverSocket.setReuseAddress(true);
                    serverSocket.bind(new java.net.InetSocketAddress(port));
                    serverSocket.setSoTimeout(1000);
                    Log.i(TAG, "TCP Video Server listening on port " + port + " (ready for USB/Wi-Fi stream)");
                }

                Socket client = null;
                try {
                    client = serverSocket.accept();
                    currentClient = client;
                    client.setTcpNoDelay(true);
                    client.setReceiveBufferSize(2 * 1024 * 1024);
                    InputStream in = client.getInputStream();
                    Log.i(TAG, "Video Stream Connected from " + client.getRemoteSocketAddress());
                    reader.reset();

                    while (activity.isDecodingActive() && isRunning) {
                        int read = in.read(readBuf);
                        if (!activity.isDecodingActive() || !isRunning) break;
                        if (read < 0) {
                            reader.finish();
                            break;
                        }
                        if (read == 0) continue;

                        activity.markVideoPacketReceived();
                        reader.append(readBuf, read);
                    }
                } catch (SocketTimeoutException ignored) {
                } catch (Exception e) {
                    if (activity.isDecodingActive() && isRunning) {
                        Log.e(TAG, "Client connection error: " + e.getMessage());
                    }
                } finally {
                    if (client != null) {
                        try { client.close(); } catch (Exception ignored) {}
                    }
                    currentClient = null;
                }
            } catch (Exception e) {
                if (activity.isDecodingActive() && isRunning) {
                    Log.w(TAG, "Server socket error on port " + port + ": " + e.getMessage() + ", retrying in 500ms...");
                }
                if (serverSocket != null) {
                    try { serverSocket.close(); } catch (Exception ignored) {}
                    serverSocket = null;
                }
                try { Thread.sleep(500); } catch (Exception ignored) {}
            }
        }
        close();
    }

    private void startOutputDrainThread() {
        outputThread = new Thread(() -> {
            MediaCodec.BufferInfo bufferInfo = new MediaCodec.BufferInfo();
            while (activity.isDecodingActive() && isRunning) {
                MainActivity.ActiveDecoder decoder = activity.getActiveDecoder();
                if (decoder == null) {
                    try { Thread.sleep(10); } catch (Exception ignored) {}
                    continue;
                }

                MediaCodec codec = decoder.codec;
                try {
                    int outIndex = codec.dequeueOutputBuffer(bufferInfo, 10000); // 10ms wait
                    if (outIndex >= 0) {
                        // Render directly to surface!
                        codec.releaseOutputBuffer(outIndex, true);
                        totalRenderedFrames++;
                        if (totalRenderedFrames == 1 || totalRenderedFrames % 120 == 0) {
                            Log.i(TAG, "RENDERED frame #" + totalRenderedFrames + " directly to SurfaceView!");
                        }
                    } else if (outIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                        Log.i(TAG, "MediaCodec Decoder Output Format: " + codec.getOutputFormat());
                    }
                } catch (IllegalStateException ignored) {
                    try { Thread.sleep(20); } catch (Exception e2) {}
                } catch (Exception e) {
                    if (isRunning) {
                        Log.e(TAG, "Output drain error: " + e.getMessage());
                    }
                }
            }
        });
        outputThread.setName("VRFusion-OutputDrainer");
        outputThread.setPriority(Thread.MAX_PRIORITY);
        outputThread.start();
    }

    private void feedToCodec(byte[] data, int offset, int length) {
        if (!isRunning || !activity.isDecodingActive()) return;
        int headerOffset = AnnexBReader.headerOffset(data, offset, length);
        if (headerOffset < 0) return;
        int nalByte = data[headerOffset] & 0xFF;
        switch (AnnexBReader.codecMarker(data, headerOffset, offset + length)) {
            case HEVC:
                activity.ensureVideoCodecSync(android.media.MediaFormat.MIMETYPE_VIDEO_HEVC);
                break;
            case AVC:
                activity.ensureVideoCodecSync(android.media.MediaFormat.MIMETYPE_VIDEO_AVC);
                break;
            default:
                break;
        }

        MainActivity.ActiveDecoder decoder = activity.getActiveDecoder();
        if (decoder == null) return;
        MediaCodec codec = decoder.codec;

        try {
            int inIndex = codec.dequeueInputBuffer(10000);
            if (inIndex >= 0) {
                ByteBuffer inputBuffer = (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP)
                        ? codec.getInputBuffer(inIndex)
                        : codec.getInputBuffers()[inIndex];
                if (inputBuffer != null) {
                    inputBuffer.clear();
                    inputBuffer.put(data, offset, length);

                    int flags = 0;
                    if (nalByte >= 0) {
                        boolean isHevc = android.media.MediaFormat.MIMETYPE_VIDEO_HEVC.equals(decoder.mime);
                        if (isHevc) {
                            int ht = (nalByte >> 1) & 0x3F;
                            if (ht == 32 || ht == 33 || ht == 34) {
                                flags = MediaCodec.BUFFER_FLAG_CODEC_CONFIG;
                            } else if (ht >= 19 && ht <= 21) {
                                flags = MediaCodec.BUFFER_FLAG_KEY_FRAME;
                            }
                        } else {
                            int at = nalByte & 0x1F;
                            if (at == 7 || at == 8) {
                                flags = MediaCodec.BUFFER_FLAG_CODEC_CONFIG;
                            } else if (at == 5) {
                                flags = MediaCodec.BUFFER_FLAG_KEY_FRAME;
                            }
                        }
                    }

                    codec.queueInputBuffer(inIndex, 0, length, System.nanoTime() / 1000L, flags);
                }
            }
        } catch (IllegalStateException ignored) {
        } catch (Exception e) {
            Log.e(TAG, "Codec feed error: " + e.getMessage());
        }
    }
}
