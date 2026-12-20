package com.vrfusion.tracker;

import com.vrfusion.tracker.VideoSession.Requests.ButtonAction;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

/** The production gate, chunk handoff, Annex B parser and codec-owner loop; no Android or sockets. */
public final class VideoSessionTest {
    private static void check(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }

    private static void await(CountDownLatch latch, String phase) throws InterruptedException {
        check(latch.await(3, TimeUnit.SECONDS), "timeout: " + phase);
    }

    private static final class Chunk {
        final byte[] bytes;
        final int command;
        final CountDownLatch done = new CountDownLatch(1);
        Chunk(int command, byte[] bytes) { this.command = command; this.bytes = bytes; }
    }

    private static final class Fake extends VideoSession {
        final String pauseAt;
        final CountDownLatch held = new CountDownLatch(1), resume = new CountDownLatch(1);
        final CountDownLatch receiving = new CountDownLatch(1), rxExit = new CountDownLatch(1);
        final CountDownLatch created = new CountDownLatch(1), closed = new CountDownLatch(1);
        final CountDownLatch idleOutput = new CountDownLatch(1);
        final BlockingQueue<Chunk> chunks = new LinkedBlockingQueue<>();
        final List<String> events;
        final String name;
        volatile int opens, closes, fed;
        volatile boolean emitIdle, failFirstOpen, failRelease, rejectAvc, surfaceLost;
        volatile long testTime;

        Fake(String name, String mime, String pauseAt, List<String> events) {
            super(mime);
            this.name = name;
            this.pauseAt = pauseAt;
            this.events = events;
        }

        void hold(String phase) {
            if (!phase.equals(pauseAt)) return;
            held.countDown();
            // A vendor call (or a transport close) need not obey interruption or timeout.
            for (;;) {
                try { resume.await(); return; }
                catch (InterruptedException ignored) {}
            }
        }

        @Override void receive() throws InterruptedException {
            receiving.countDown();
            try {
                while (!stopped()) {
                    Chunk next = chunks.take();
                    if (next.bytes != null) System.arraycopy(next.bytes, 0, chunk, 0, next.bytes.length);
                    if (!deliver(next.command)) return;
                    next.done.countDown();
                }
            } finally {
                hold("socketClose");
                events.add(name + ":rxExit");
                rxExit.countDown();
            }
        }

        Chunk send(int command, byte... bytes) {
            Chunk next = new Chunk(command, bytes);
            chunks.add(next);
            return next;
        }

        void data(byte... bytes) throws InterruptedException { await(send(bytes.length, bytes).done, "data"); }

        @Override Decoder openDecoder(String mime) throws Exception {
            opens++;
            events.add(name + ":open:" + mime);
            hold("configure");
            if (failFirstOpen && opens == 1) throw new Exception("unsupported preferred codec");
            if (rejectAvc && AVC.equals(mime)) throw new IllegalStateException("AVC configure failed");
            if (surfaceLost) return null;
            created.countDown();
            return new Decoder() {
                final Thread owner = Thread.currentThread();
                boolean outputPending, released;
                void ownerOnly() {
                    check(Thread.currentThread() == owner && !released, "invalid codec owner or use after release");
                }
                @Override public void feed(byte[] b, int offset, int len, int header) {
                    ownerOnly();
                    check(!outputPending, "many NALs arrived before any output drain");
                    hold("input");
                    fed++;
                    outputPending = true;
                    events.add(name + ":nal:" + mime + ":" + (b[header] & 255));
                }
                @Override public void drain() {
                    ownerOnly();
                    hold("output");
                    outputPending = false;
                    if (emitIdle) idleOutput.countDown();
                }
                @Override public void close() {
                    ownerOnly();
                    hold("stop");
                    hold("release");
                    released = true;
                    closes++;
                    events.add(name + ":released");
                    closed.countDown();
                    if (failRelease) throw new IllegalStateException("unknown vendor state");
                }
            };
        }
        @Override void error(String where, Exception failure) { events.add(name + ":" + where + ":error"); }
        @Override long nowNanos() { return testTime; }
    }

    private static List<String> log() { return Collections.synchronizedList(new ArrayList<>()); }

    private static void playback() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("play", VideoSession.HEVC, "", log());
        f.failFirstOpen = true;
        gate.start(f);
        gate.start(f); // duplicate must not bind or allocate again
        await(f.send(VideoSession.CONNECT).done, "connect");
        // A single chunk with more pictures than the fake decoder has slots. The first
        // SPS also recovers from an unsupported startup preference, on this connection.
        f.data((byte)0, (byte)0, (byte)1, (byte)0x67, (byte)1,
               (byte)0, (byte)0, (byte)1, (byte)0x65, (byte)2,
               (byte)0, (byte)0, (byte)1, (byte)0x61, (byte)3,
               (byte)0, (byte)0, (byte)1, (byte)0x67, (byte)4,
               (byte)0, (byte)0, (byte)1, (byte)0x40, (byte)1, (byte)5,
               (byte)0, (byte)0, (byte)1, (byte)0x26, (byte)1);
        check(f.fed == 5 && f.opens == 3 && f.closes == 1, "AVC fallback, same-MIME reuse, HEVC transition");
        check(f.events.indexOf("play:released") < f.events.indexOf("play:nal:video/hevc:64"), "late codec release");
        f.emitIdle = true;
        await(f.idleOutput, "output drained with no further input");
        // An incomplete unit from an interrupted peer must not be joined to the next peer.
        f.data((byte)0, (byte)0);
        await(f.send(VideoSession.CONNECT).done, "new client");
        f.data((byte)1, (byte)0x67, (byte)5);
        await(f.send(VideoSession.EOF).done, "end second client");
        check(f.fed == 5 && f.opens == 4 && f.closes == 3, "new same-MIME peer did not isolate decoder/tail");
        gate.stop(f);
        await(f.rxExit, "close receiver");
        Fake next = new Fake("next", VideoSession.AVC, "", f.events);
        gate.start(next);
        await(next.created, "restart");
        check(f.closes == 3, "one release per successfully opened decoder");
        gate.stop(next);
    }

    private static void stall(String phase) throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        List<String> events = log();
        Fake a = new Fake("a", VideoSession.AVC, phase, events);
        Fake b = new Fake("b", VideoSession.HEVC, "", events);
        Fake c = new Fake("c", VideoSession.AVC, "", events);
        gate.start(a);
        await(a.receiving, phase + " initial port");
        if ("input".equals(phase)) {
            a.send(9, (byte)0,(byte)0,(byte)1,(byte)0x65,(byte)1,(byte)0,(byte)0,(byte)1,(byte)0x61);
        }
        if (Arrays.asList("stop","release","socketClose").contains(phase)) {
            await(a.created, phase + " open");
            gate.stop(a);
        }
        await(a.held, phase + " held");
        gate.stop(a);
        gate.start(b);
        gate.start(c);
        gate.stop(b); // late destroy for replaced pending generation
        gate.stop(a); // late destroy from previous Activity
        gate.start(a); // stale start token is irrevocably cancelled
        check(b.stopped() && b.opens == 0 && c.opens == 0 && c.receiving.getCount() == 1, "overlap: " + phase);
        if (!"socketClose".equals(phase)) await(a.rxExit, "stop wakes input/accept independently: " + phase);
        if ("input".equals(phase) || "output".equals(phase)) check(a.closes == 0, "release during active " + phase);
        a.resume.countDown();
        await(c.created, "latest starts after actual completion: " + phase);
        check(a.closes == 1 && c.opens == 1, "resource lifetime: " + phase);
        check(events.indexOf("c:open:video/avc") > events.indexOf("a:rxExit") &&
              events.indexOf("c:open:video/avc") > events.indexOf("a:released"), "replacement order");
        gate.stop(c);
        await(c.closed, "replacement closed");
    }

    private static void uncertainRelease() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake a = new Fake("a", VideoSession.AVC, "release", log());
        Fake b = new Fake("b", VideoSession.AVC, "", a.events);
        a.failRelease = true;
        gate.start(a);
        await(a.created, "open failure fixture");
        gate.start(b);
        await(a.held, "stuck release");
        check(b.opens == 0, "replacement while release in progress");
        a.resume.countDown();
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(3);
        while (!b.stopped() && System.nanoTime() < deadline) Thread.sleep(1);
        check(b.stopped() && b.opens == 0 && a.closes == 1, "failed release must quarantine the gate");
    }

    private static void reconnect() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("reconnect", VideoSession.AVC, "", log());
        gate.start(f);
        await(f.send(VideoSession.CONNECT).done, "first peer");
        f.data((byte)0, (byte)0, (byte)1, (byte)0x65, (byte)1,
               (byte)0, (byte)0, (byte)1, (byte)0x61, (byte)2);
        await(f.send(VideoSession.EOF).done, "retire first peer");
        check(f.opens == 1 && f.closes == 1 && f.fed == 1 && f.mime() == null,
                "disconnected peer still owns codec or submitted its undelimited tail");
        await(f.send(VideoSession.CONNECT).done, "same-MIME second peer");
        check(f.opens == 2 && f.closes == 1 && VideoSession.AVC.equals(f.mime()),
                "same MIME must open a new codec generation");
        f.data((byte)0, (byte)0, (byte)1, (byte)0x67, (byte)3,
               (byte)0, (byte)0, (byte)1, (byte)0x65, (byte)4,
               (byte)0, (byte)0, (byte)1, (byte)0x61, (byte)5);
        check(f.fed == 3, "replacement peer lost complete units");
        await(f.send(VideoSession.EOF).done, "retire second peer");
        check(f.closes == 2 && f.fed == 3, "retired peer emitted a late tail");
        gate.stop(f);
        await(f.rxExit, "close receiver after reconnect");
    }

    private static void configureBackoff() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("retry", VideoSession.AVC, "", log());
        f.rejectAvc = true;
        gate.start(f);
        try {
            await(f.send(VideoSession.CONNECT).done, "connect to failing decoder");
            byte[] avc = {0, 0, 1, 0x67, 1, 0, 0, 1, 0x65, 2};
            f.data(avc);
            check(f.opens == 2, "first real SPS must retry a failed startup preference");
            for (int i = 0; i < 10; i++) f.data(avc);
            check(f.opens == 2 && f.fed == 0, "cannot hammer configure on repeated SPS");
            f.testTime = TimeUnit.SECONDS.toNanos(2);
            f.rejectAvc = false;
            f.data(avc);
            check(f.opens == 3 && f.fed > 0, "recover at next header after cooldown");

            await(f.send(VideoSession.EOF).done, "disconnect recovered peer");
            f.rejectAvc = true;
            await(f.send(VideoSession.CONNECT).done, "reconnect");
            f.data(avc);
            int failed = f.opens;
            f.data((byte)0, (byte)0, (byte)1, (byte)0x40, (byte)1, (byte)5,
                   (byte)0, (byte)0, (byte)1, (byte)0x26, (byte)1);
            check(f.opens == failed + 1 && VideoSession.HEVC.equals(f.mime()),
                    "failed AVC must not delay HEVC fallback");
            int before = f.fed;
            f.data(avc);
            check(f.opens == failed + 1 && f.mime() == null && f.fed == before + 1,
                    "only the pending HEVC unit, not the new AVC headers, may reach HEVC");
        } finally {
            gate.stop(f);
            await(f.rxExit, "close receiver after configure backoff");
        }
    }

    private static void surfaceLostAtConfigure() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake a = new Fake("gone", VideoSession.AVC, "", log());
        a.surfaceLost = true;
        gate.start(a);
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(3);
        while (!a.stopped() && System.nanoTime() < deadline) Thread.sleep(1);
        check(a.stopped() && a.opens == 1, "invalid Surface must retire without waiting for input");
        Fake b = new Fake("valid", VideoSession.AVC, "", a.events);
        gate.start(b);
        try {
            await(b.created, "replacement Surface");
            check(a.closes == 0, "no codec ownership on invalid Surface");
        } finally {
            gate.stop(b);
        }
    }

    private static void requests() {
        VideoSession.Requests requests = new VideoSession.Requests();
        requests.restore(true);
        check(requests.clickAction(requests.buttonAction(false), false) == ButtonAction.START,
                "idle button issues Start");
        check(requests.clickAction(requests.buttonAction(true), true) == ButtonAction.STOP,
                "active button issues Stop");
        check(requests.clickAction(ButtonAction.START, true) == null &&
              requests.clickAction(ButtonAction.STOP, false) == null, "stale tap cannot invert the displayed action");
        long first = requests.manualStop();
        requests.restore(true); // another Activity or a recreated Surface
        check(!requests.wanted() && !requests.acceptedStart(), "stale start before Stop acknowledgement");
        check(requests.buttonAction(true) == ButtonAction.STOPPING &&
              requests.buttonAction(false) == ButtonAction.STOPPING, "pending Stop holds through service flag changes");
        check(requests.clickAction(ButtonAction.STOPPING, true) == null &&
              requests.clickAction(ButtonAction.STOP, true) == null, "second tap cannot dispatch during Stop");
        requests.stopHandled(0); // not our Stop
        check(!requests.acceptedStart() && requests.buttonAction(true) == ButtonAction.STOPPING,
                "unrelated acknowledgement");
        requests.stopHandled(first);
        check(!requests.wanted() && requests.buttonAction(false) == ButtonAction.START,
                "acknowledgement enables Start without restoring video");
        check(requests.clickAction(requests.buttonAction(true), true) == ButtonAction.STOP,
                "if dispatch was rejected, active IMU still offers retry Stop with video disabled");
        check(requests.acceptedStart() && requests.wanted(), "real later service/PC Start");
        long second = requests.manualStop();
        requests.stopHandled(first);
        check(!requests.acceptedStart(), "old Stop acknowledged a newer request");
        requests.stopHandled(second);
        check(requests.clickAction(ButtonAction.START, false) == ButtonAction.START &&
                requests.acceptedStart(), "ordinary Start works after the matching Stop");
        requests.stopHandled(second);
        check(requests.wanted(), "late Stop must not undo newer manual Start");
        VideoSession.Requests restored = new VideoSession.Requests();
        restored.restore(false);
        check(!restored.wanted() && restored.acceptedStart(), "restored manual stop and later explicit start");
    }

    public static void main(String[] args) throws Exception {
        AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread.UncaughtExceptionHandler previous = Thread.getDefaultUncaughtExceptionHandler();
        Thread.setDefaultUncaughtExceptionHandler((thread, thrown) -> failure.compareAndSet(null, thrown));
        Thread suite = new Thread(() -> {
            try {
                requests();
                playback();
                reconnect();
                configureBackoff();
                surfaceLostAtConfigure();
                for (String phase : Arrays.asList("configure","input","output","stop","release","socketClose")) stall(phase);
                uncertainRelease();
            } catch (Throwable t) { failure.compareAndSet(null, t); }
        });
        suite.setDaemon(true); // even a broken lifecycle cannot hang the host test process
        suite.start();
        suite.join(20000);
        Thread.setDefaultUncaughtExceptionHandler(previous);
        check(!suite.isAlive(), "lifecycle test blocked");
        if (failure.get() != null) throw new AssertionError(failure.get());
        System.out.println("Video session: tracking button, playback, configure backoff, six blocked lifecycle phases and quarantine passed");
    }
}
