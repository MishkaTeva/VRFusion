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
        final CountDownLatch done = new CountDownLatch(1), copied = new CountDownLatch(1);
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
        volatile boolean emitIdle, failFirstOpen, failRelease, rejectAvc, surfaceLost, pipeline, profileChanged;
        volatile boolean transientNextFeed, transientNextDrain, transientErrors, directDecoder;
        volatile boolean discontinuityNextFeed;
        volatile int retiredPeers;
        volatile String requestedMime, launchFailure;
        volatile boolean fastReceiverExit, delayReceiverEntry;
        final CountDownLatch receiverThreadHeld=new CountDownLatch(1), allowReceiverEntry=new CountDownLatch(1);
        final Error fatalLaunch = new OutOfMemoryError("synthetic worker allocation failure");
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

        @Override Thread newWorkerThread(Runnable task, String threadName) {
            boolean read=threadName.equals("VRFusion-VideoReceiver");
            String failure=launchFailure;
            if (read && delayReceiverEntry) return new Thread(() -> {
                // Started Java thread, but the worker has not entered receive()
                // yet (e.g. scheduled out before the initial cancellation check).
                receiverThreadHeld.countDown();
                for (;;) {
                    try { allowReceiverEntry.await(); break; }
                    catch (InterruptedException ignored) {}
                }
                task.run();
            },threadName);
            if (read && "receiverFactory".equals(failure))
                throw new SecurityException("synthetic receiver creation failure");
            if (read && "receiverFactoryNull".equals(failure)) return null;
            if (read && "codecStartInterruptRejected".equals(failure)) return new Thread(task,threadName) {
                @Override public void interrupt() { throw new SecurityException("synthetic interrupt rejection"); }
            };
            if (!read && "codecFactoryFatal".equals(failure)) throw fatalLaunch;
            if (!read && "codecFactoryNull".equals(failure)) return null;
            boolean failBefore = read ? "receiverStart".equals(failure)
                    : "codecStart".equals(failure) || "codecStartInterruptRejected".equals(failure);
            boolean failAfter = read ? "receiverStartedThenThrows".equals(failure) : "codecStartedThenThrows".equals(failure);
            if (!failBefore && !failAfter) return super.newWorkerThread(task,threadName);
            return new Thread(task,threadName) {
                @Override public synchronized void start() {
                    try {
                        if (failAfter) {
                            if (!read) {
                                // The normal partial-launch fixture asserts a
                                // socket cleanup, so prove actual receive()
                                // entry instead of assuming Thread.start()
                                // means resources were acquired. A separate
                                // fixture deliberately delays worker entry.
                                if (delayReceiverEntry) await(receiverThreadHeld,"receiver thread started, entry blocked");
                                else await(receiving,"receiver actually entered before codec start");
                            }
                            super.start();
                            if (read) {
                                // This worker can already be TERMINATED by the time start throws.
                                join(3000);
                                check(getState()==State.TERMINATED,"fast receiver finished");
                            } else await(created,"codec actually created before start throws");
                        } else if (!read) {
                            // Make the first worker's real ownership deterministic.
                            await(receiving,"receiver started before codec rejection");
                        }
                    } catch (InterruptedException interrupted) {
                        Thread.currentThread().interrupt();
                        throw new AssertionError(interrupted);
                    }
                    throw new IllegalStateException("synthetic thread start rejection");
                }
            };
        }

        @Override void receive() throws InterruptedException {
            receiving.countDown();
            try {
                if (fastReceiverExit) return;
                while (!stopped()) {
                    Chunk next = chunks.take();
                    if (next.bytes != null) System.arraycopy(next.bytes, 0, receiveBuffer().array(), 0, next.bytes.length);
                    next.copied.countDown();
                    if (!deliver(next.command)) return;
                    if (!pipeline && !awaitDrained()) return;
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

        @Override void retirePeerAfterInputLoss(PeerDiscontinuity failure) {
            retiredPeers++;events.add(name+":retirePeer");
        }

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
                @Override public void onPeerConnected() { ownerOnly(); events.add(name + ":peerConnected:" + mime + ":" + opens); }
                @Override public void feed(byte[] b, int offset, int len, int header) {
                    ownerOnly();
                    check(!outputPending, "many NALs arrived before any output drain");
                    if (discontinuityNextFeed) {
                        discontinuityNextFeed=false;
                        throw new PeerDiscontinuity("synthetic lost direct NAL");
                    }
                    if (transientNextFeed) {
                        transientNextFeed = false;
                        throw new IllegalStateException("transient codec error");
                    }
                    hold("input");
                    fed++;
                    outputPending = true;
                    events.add(name + ":nal:" + mime + ":" + (b[header] & 255));
                    if (len > header - offset + 1) events.add(name + ":payload:" + (b[header + 1] & 255));
                }
                @Override public boolean requiresFreshPeerAfterDecoderError() { return directDecoder; }
                @Override public void drain() {
                    ownerOnly();
                    hold("output");
                    if (outputPending && transientNextDrain) {
                        transientNextDrain = false;
                        throw new IllegalStateException("transient output error");
                    }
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
        @Override String preferredMime() { return requestedMime != null ? requestedMime : super.preferredMime(); }
        @Override boolean isTransientDecoderError(Exception failure) { return transientErrors; }
        @Override boolean newPeerPreferenceChanged() { boolean changed = profileChanged; profileChanged = false; return changed; }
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
            await(a.send(VideoSession.CONNECT).done, "input peer");
            a.send(9, (byte)0,(byte)0,(byte)1,(byte)0x65,(byte)1,(byte)0,(byte)0,(byte)1,(byte)0x61);
        }
        if ("output".equals(phase)) a.send(VideoSession.CONNECT);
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
        check(b.stopped() && b.opens == 0 && a.closes == 1 && gate.isQuarantined(),
                "failed release must quarantine the gate");
    }

    private static void connectRefreshesPreferredMime() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("mimeRefresh", VideoSession.AVC, "", log());
        gate.start(f);
        try {
            await(f.created, "initial speculative AVC");
            f.requestedMime = VideoSession.HEVC;
            f.profileChanged = true;
            await(f.send(VideoSession.CONNECT).done, "connect after DOVI/HDR10+ preference");
            check(f.opens == 2 && f.closes == 1 && VideoSession.HEVC.equals(f.mime()),
                    "CONNECT must refresh preferredMime instead of reopening stale AVC");
        } finally {
            gate.stop(f);
            await(f.rxExit, "mimeRefresh receiver exits");
        }
    }

    private static void acceptedSocketRetirement() throws Exception {
        try(java.nio.channels.ServerSocketChannel listener=java.nio.channels.ServerSocketChannel.open()){
            listener.bind(new java.net.InetSocketAddress(java.net.InetAddress.getLoopbackAddress(),0));
            try(java.nio.channels.SocketChannel first=java.nio.channels.SocketChannel.open(listener.getLocalAddress());
                java.nio.channels.SocketChannel accepted=listener.accept();
                java.nio.channels.Selector selector=java.nio.channels.Selector.open();
                java.nio.channels.SocketChannel next=java.nio.channels.SocketChannel.open(listener.getLocalAddress());
                java.nio.channels.SocketChannel acceptedNext=listener.accept()){
                accepted.configureBlocking(false);accepted.register(selector,java.nio.channels.SelectionKey.OP_READ);
                CountDownLatch entered=new CountDownLatch(1),woken=new CountDownLatch(1);
                AtomicReference<Throwable> failure=new AtomicReference<>();
                Thread waiter=new Thread(()->{
                    entered.countDown();
                    try{selector.select(3000);}
                    catch(Throwable t){failure.set(t);}
                    finally{woken.countDown();}
                });
                waiter.setDaemon(true);waiter.start();await(entered,"read selector entered");
                VideoSession.closeAcceptedPeer(accepted,selector);
                check(woken.await(1,TimeUnit.SECONDS),"accepted selector was not promptly woken");
                check(failure.get()==null&&!accepted.isOpen()&&acceptedNext.isOpen()&&listener.isOpen(),
                        "lost peer retirement closed unrelated transport");
                next.write(java.nio.ByteBuffer.wrap(new byte[]{73}));
                java.nio.ByteBuffer bytes=java.nio.ByteBuffer.allocate(1);
                check(acceptedNext.read(bytes)==1&&bytes.array()[0]==73,"next peer cannot read");
                waiter.join(1000);
            }
        }
    }

    private static void directLossRetiresPeer() throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();
        Fake f=new Fake("lost",VideoSession.AVC,"",log());
        gate.start(f);
        try {
            await(f.send(VideoSession.CONNECT).done,"first peer");
            f.data((byte)0,(byte)0,(byte)1,(byte)0x65,(byte)1,
                   (byte)0,(byte)0,(byte)1,(byte)0x61,(byte)2);
            check(f.fed==1&&f.opens==1,"first complete NAL");
            f.discontinuityNextFeed=true;
            // Delimit the previous pending NAL, then include another codec
            // marker and picture in the same old-peer chunk; none may be fed.
            f.data((byte)0,(byte)0,(byte)1,(byte)0x67,(byte)3,
                   (byte)0,(byte)0,(byte)1,(byte)0x65,(byte)4,
                   (byte)0,(byte)0,(byte)1,(byte)0x61,(byte)5);
            check(!f.stopped()&&f.retiredPeers==1&&f.fed==1&&f.closes==1&&f.opens==1,
                    "input loss must retire old transport and decoder");
            // Receiver could already have published a further old chunk
            // before the socket close reached it.
            f.data((byte)0,(byte)0,(byte)1,(byte)0x40,(byte)1,(byte)9,
                   (byte)0,(byte)0,(byte)1,(byte)0x65,(byte)8);
            check(f.fed==1&&f.opens==1&&f.retiredPeers==1,"queued retired bytes reopened the decoder");
            await(f.send(VideoSession.EOF).done,"old EOF");
            await(f.send(VideoSession.CONNECT).done,"fresh peer");
            f.data((byte)0,(byte)0,(byte)1,(byte)0x67,(byte)10,
                   (byte)0,(byte)0,(byte)1,(byte)0x65,(byte)11,
                   (byte)0,(byte)0,(byte)1,(byte)0x09,(byte)12);
            check(f.opens==2&&f.closes==1&&f.fed==3&&f.retiredPeers==1,
                    "fresh peer did not cleanly restart");
            check(!f.events.contains("lost:payload:3")&&!f.events.contains("lost:payload:9")
                    &&f.events.contains("lost:payload:10")&&f.events.contains("lost:payload:11"),
                    "old-peer tail leaked into new decoder");
            check(f.events.indexOf("lost:retirePeer")<f.events.indexOf("lost:released"),
                    "transport must revoke before decoder release");
        } finally { gate.stop(f);await(f.rxExit,"retired session stop"); }
    }

    private static void directTransientRecovery(boolean drain) throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("direct", VideoSession.AVC, "", log());
        f.directDecoder = f.transientErrors = true;
        gate.start(f);
        try {
            await(f.send(VideoSession.CONNECT).done, "direct first peer");
            f.transientNextFeed = !drain;
            f.transientNextDrain = drain;
            f.data((byte)0,(byte)0,(byte)1,(byte)0x65,(byte)1,
                   (byte)0,(byte)0,(byte)1,(byte)0x61,(byte)2);
            // Even the already published next chunk must not feed a replacement
            // decoder; its dependent NAL belongs to the retired socket.
            f.data((byte)0,(byte)0,(byte)1,(byte)0x67,(byte)3,
                   (byte)0,(byte)0,(byte)1,(byte)0x61,(byte)4);
            check(!f.stopped() && f.retiredPeers==1 && f.opens==1 && f.closes==1
                    && f.fed==(drain?1:0), "direct codec error reused old transport");
            await(f.send(VideoSession.EOF).done, "direct EOF");
            await(f.send(VideoSession.CONNECT).done, "direct fresh peer");
            f.data((byte)0,(byte)0,(byte)1,(byte)0x67,(byte)10,
                   (byte)0,(byte)0,(byte)1,(byte)0x65,(byte)11,
                   (byte)0,(byte)0,(byte)1,(byte)0x09,(byte)12);
            check(f.opens==2 && f.retiredPeers==1 && f.fed==(drain?3:2)
                    && !f.events.contains("direct:payload:2") && !f.events.contains("direct:payload:3")
                    && f.events.contains("direct:payload:10") && f.events.contains("direct:payload:11"),
                    "direct recovery leaked old data or failed fresh peer");
            check(f.events.indexOf("direct:retirePeer") < f.events.indexOf("direct:released"),
                    "direct transport must revoke before release");
        } finally { gate.stop(f); await(f.rxExit,"direct session stop"); }
    }
    private static void fatalDirectDecoderError() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("fatal", VideoSession.AVC, "", log());
        f.directDecoder = true;
        gate.start(f);
        try {
            await(f.send(VideoSession.CONNECT).done, "fatal first peer");
            f.transientNextFeed = true; // classifier deliberately rejects it
            f.send(10,(byte)0,(byte)0,(byte)1,(byte)0x65,(byte)1,
                    (byte)0,(byte)0,(byte)1,(byte)0x61,(byte)2);
            await(f.rxExit,"fatal receiver exits");
            await(f.closed,"fatal codec closed");
            check(f.stopped() && f.retiredPeers==0 && f.opens==1 && f.closes==1,
                    "nonrecoverable error must stop instead of reconnecting");
        } finally { gate.stop(f); }
    }
    private static void boundedStartupInput() {
        check(VideoSession.directInputBudget(0,0,false)==250_000_000L,"first startup window");
        check(VideoSession.directInputBudget(0,200_000_000L,false)==50_000_000L,"no renewed startup budget");
        check(VideoSession.directInputBudget(0,231_000_000L,false)==20_000_000L,"normal floor");
        check(VideoSession.directInputBudget(0,1,true)==20_000_000L,"actual output ends startup allowance");
        check(VideoSession.directInputBudget(0,-1,false)==20_000_000L,"regressing clock fail closed");
        long[] now={0}; int[] calls={0}, drains={0};
        int ready=VideoSession.awaitStartupInput(250_000_000L,us->{check(us==10000,"poll bound");now[0]+=us*1000;return ++calls[0]==4?7:-1;},
                ()->drains[0]++,()->false,()->now[0]);
        check(ready==7 && calls[0]==4 && drains[0]==3,"same NAL survives three misses");
        now[0]=0;calls[0]=drains[0]=0;
        int lost=VideoSession.awaitStartupInput(50_000_000L,us->{now[0]+=us*1000;calls[0]++;return -1;},
                ()->{now[0]+=5_000_000L;drains[0]++;},()->false,()->now[0]);
        check(lost==-1 && now[0]==50_000_000L && calls[0]==4 && drains[0]==3,"drain consumes remaining startup budget");
        now[0]=0;calls[0]=drains[0]=0;
        check(VideoSession.awaitStartupInput(250_000_000L,us->{calls[0]++;return -1;},()->drains[0]++,()->calls[0]>0,()->now[0])==-1
                && calls[0]==1 && drains[0]==0,"Stop prevents retry/drain");
        calls[0]=drains[0]=0;
        check(VideoSession.awaitStartupInput(250_000_000L,us->{calls[0]++;return -1;},()->drains[0]++,()->false,()->now[0])==-1
                && calls[0]==32,"broken clock cannot busy loop");
        // A native call can return a held slot after its requested timeout.
        // Late success must not bypass the absolute admission fence.
        for (long budget : new long[]{20_000_000L, 50_000_000L, 250_000_000L}) {
            for (long delta : new long[]{-1L, 0L, 1L}) {
                now[0]=0;calls[0]=drains[0]=0;
                int result=VideoSession.awaitStartupInput(budget,us->{
                    check(us<=10000,"native dequeue slice bounded");calls[0]++;
                    now[0]=budget+delta;return 7;
                },()->drains[0]++,()->false,()->now[0]);
                check(result==(delta<0?7:-1)&&calls[0]==1&&drains[0]==0,
                        "successful dequeue may not cross budget="+budget+" delta="+delta);
            }
        }
        now[0]=0;calls[0]=drains[0]=0;
        int regressed=VideoSession.awaitStartupInput(20_000_000L,us->{now[0]=-1;return 9;},
                ()->drains[0]++,()->false,()->now[0]);
        check(regressed==-1&&drains[0]==0,"clock regression during successful dequeue");
        // Steady-state recovery must spend one total 20ms allowance, not two
        // fresh 10ms native waits plus a potentially slow output drain.
        for (long delta : new long[]{-1L, 0L, 1L}) {
            now[0]=0;calls[0]=drains[0]=0;
            int result=VideoSession.awaitStartupInput(20_000_000L,us->{
                if (++calls[0]==1) {
                    check(us==10000,"first steady-state poll");now[0]+=10_000_000L;return -1;
                }
                check(us==3000,"second steady-state poll shares remaining budget");
                now[0]+=us*1000L+delta;return 8;
            },()->{now[0]+=7_000_000L;drains[0]++;},()->false,()->now[0]);
            check(result==(delta<0?8:-1)&&calls[0]==2&&drains[0]==1,
                    "steady-state end-of-budget result delta="+delta);
        }
        now[0]=0;calls[0]=drains[0]=0;
        check(VideoSession.awaitStartupInput(20_000_000L,us->{calls[0]++;return -1;},
                ()->drains[0]++,()->false,()->now[0])==-1&&calls[0]==2&&drains[0]==1,
                "steady-state two-poll cap even with a stalled clock");
        now[0]=0;calls[0]=drains[0]=0;
        check(VideoSession.awaitStartupInput(20_000_000L,us->{calls[0]++;return 9;},
                ()->drains[0]++,()->calls[0]>0,()->now[0])==-1&&calls[0]==1&&drains[0]==0,
                "stop revokes even a successfully held buffer");
    }
    private static final class DirectInputFake {
        final byte[] nal={99,0,0,1,0x65,42,99};
        java.nio.ByteBuffer buffer=java.nio.ByteBuffer.allocate(16);
        long now, nativeAt=2_000_000L, getAt=4_000_000L, ptsAt=6_000_000L;
        int polls, gets, ptsCalls, queues, drains;
        long lastPollUs;
        boolean stopped, stopOnPoll, stopOnGet, stopOnPts;
        final VideoSession.DirectInputAdmission admission = new VideoSession.DirectInputAdmission(
                (us,retry)->{polls++;lastPollUs=us;now=nativeAt;stopped|=stopOnPoll;return 7;},
                ()->drains++,()->stopped,()->now,
                slot->{check(slot==7,"exact acquired direct slot");gets++;now=getAt;stopped|=stopOnGet;return buffer;},
                ()->{ptsCalls++;now=ptsAt;stopped|=stopOnPts;return 1234;},
                (slot,length,pts,flags)->{
                    queues++;
                    check(slot==7&&length==5&&pts==1234&&flags==2,"exact direct queue arguments");
                    check(buffer.position()==5,"exact direct byte count");
                    for(int i=0;i<5;i++)check(buffer.get(i)==nal[i+1],"exact NAL bytes");
                });
        VideoSession.DirectInputAdmission.Result submit(long budget) {
            return admission.submit(0,budget,nal,1,5,2);
        }
    }

    /** The production direct-NAL adapter (including retrieval, actual byte
     * copy, PTS and queue), driven by a deterministic vendor/clock fixture. */
    private static void boundedDirectNalQueue() {
        for (long budget : new long[]{20_000_000L,50_000_000L,250_000_000L}) {
            for(long delta : new long[]{-1L,0L,1L}) {
                DirectInputFake afterCopy=new DirectInputFake();
                afterCopy.buffer.position(5);afterCopy.buffer.limit(8);
                afterCopy.ptsAt=budget+delta;
                check(afterCopy.submit(budget)==(delta<0?VideoSession.DirectInputAdmission.Result.QUEUED:
                        VideoSession.DirectInputAdmission.Result.TIMEOUT),"direct final deadline delta="+delta);
                check(afterCopy.polls==1&&afterCopy.gets==1&&afterCopy.ptsCalls==1&&afterCopy.drains==0
                        &&afterCopy.buffer.position()==5&&afterCopy.queues==(delta<0?1:0),
                        "copy or PTS may exhaust the original budget; never queue late");
                DirectInputFake afterGet=new DirectInputFake();
                afterGet.getAt=budget+delta; afterGet.ptsAt=afterGet.getAt;
                check(afterGet.submit(budget)==(delta<0?VideoSession.DirectInputAdmission.Result.QUEUED:
                        VideoSession.DirectInputAdmission.Result.TIMEOUT),"direct get deadline delta="+delta);
                check(afterGet.gets==1&&afterGet.ptsCalls==(delta<0?1:0)&&afterGet.queues==(delta<0?1:0)
                        &&afterGet.buffer.position()==(delta<0?5:0),"expired getInputBuffer cannot copy or queue");
                DirectInputFake afterNative=new DirectInputFake();
                afterNative.nativeAt=budget+delta;afterNative.getAt=afterNative.ptsAt=afterNative.nativeAt;
                check(afterNative.submit(budget)==(delta<0?VideoSession.DirectInputAdmission.Result.QUEUED:
                        VideoSession.DirectInputAdmission.Result.TIMEOUT),"direct native deadline delta="+delta);
                check(afterNative.gets==(delta<0?1:0)&&afterNative.queues==(delta<0?1:0),"late slot cannot enter copy");
            }
        }
        DirectInputFake oldStart=new DirectInputFake();oldStart.now=19_000_000L;oldStart.nativeAt=20_000_000L;
        check(oldStart.submit(20_000_000L)==VideoSession.DirectInputAdmission.Result.TIMEOUT&&oldStart.lastPollUs==1000
                &&oldStart.queues==0&&oldStart.gets==0,"do not reset admission start just before dequeue");
        DirectInputFake getRegression=new DirectInputFake();getRegression.getAt=getRegression.nativeAt-1;
        check(getRegression.submit(20_000_000L)==VideoSession.DirectInputAdmission.Result.TIMEOUT
                &&getRegression.ptsCalls==0&&getRegression.queues==0,"get clock regression fails closed");
        DirectInputFake ptsRegression=new DirectInputFake();ptsRegression.ptsAt=ptsRegression.getAt-1;
        check(ptsRegression.submit(20_000_000L)==VideoSession.DirectInputAdmission.Result.TIMEOUT
                &&ptsRegression.queues==0,"post-copy high-water clock regression fails closed");
        for(boolean noBuffer:new boolean[]{false,true}) {
            DirectInputFake capacity=new DirectInputFake();capacity.buffer=noBuffer?null:java.nio.ByteBuffer.allocate(4);
            check(capacity.submit(20_000_000L)==VideoSession.DirectInputAdmission.Result.CAPACITY
                    &&capacity.gets==1&&capacity.ptsCalls==0&&capacity.queues==0,"held slot requires actual NAL capacity");
        }
        for(int phase=0;phase<3;phase++) {
            DirectInputFake stop=new DirectInputFake();stop.stopOnPoll=phase==0;stop.stopOnGet=phase==1;stop.stopOnPts=phase==2;
            check(stop.submit(20_000_000L)==VideoSession.DirectInputAdmission.Result.STOPPED
                    &&stop.queues==0&&stop.gets==(phase==0?0:1)&&stop.ptsCalls==(phase==2?1:0),
                    "Stop at native/get/PTS suppresses direct queue phase="+phase);
        }
    }

    private static void boundedCompleteAuInput() {
        final long budget=VideoSession.DIRECT_NORMAL_INPUT_NS;
        long[] now={0};int[] calls={0},drains={0};
        VideoSession.InputReceipt receipt=new VideoSession.InputReceipt();
        for(long extra:new long[]{-1,0,1}){
            now[0]=0;calls[0]=drains[0]=0;
            int result=VideoSession.awaitInputAdmission(0,budget,(us,retry)->{
                if(++calls[0]==1){check(!retry&&us==10_000,"first AU input poll");now[0]+=10_000_000;return -1;}
                check(retry&&us==3_000,"retry receives only post-drain time");now[0]+=us*1_000+extra;return 7;
            },()->{now[0]+=7_000_000;drains[0]++;},()->false,()->now[0],receipt);
            check(result==(extra<0?7:VideoSession.INPUT_HELD_REJECTED)&&calls[0]==2&&drains[0]==1,
                    "AU exact deadline and held input recovery, delta="+extra);
            HevcAccessUnit.Recovery recover=new HevcAccessUnit.Recovery();
            // Awaiting-IDR state still requires flush if the codec owns an
            // acquired late buffer. The same loss without a held slot needn't flush.
            if(result==VideoSession.INPUT_HELD_REJECTED)check(recover.lost(true)&&recover.awaiting(),"late held slot must flush");
            if(extra<0){
                check(receipt.observedAt()==budget-1,"exact accepted native receipt");
                check(VideoSession.inputBudgetCurrent(0,receipt.observedAt(),budget-1,budget),"can queue before deadline");
                check(!VideoSession.inputBudgetCurrent(0,receipt.observedAt(),budget,budget),"copy reaching deadline must not queue");
                check(!VideoSession.inputBudgetCurrent(0,receipt.observedAt(),budget-2,budget),"clock regression after acquisition must not queue");
            }
        }
        now[0]=0;calls[0]=drains[0]=0;
        check(VideoSession.awaitInputAdmission(0,budget,(us,retry)->{calls[0]++;now[0]+=10_000_000;return -1;},
                ()->{now[0]+=10_000_000;drains[0]++;},()->false,()->now[0],receipt)==-1
                &&calls[0]==1&&drains[0]==1,"slow drain exhausts deadline without retry");
        now[0]=0;calls[0]=drains[0]=0;
        check(VideoSession.awaitInputAdmission(0,budget,(us,retry)->{calls[0]++;return 8;},
                ()->drains[0]++,()->calls[0]>0,()->now[0],receipt)==VideoSession.INPUT_HELD_REJECTED
                &&calls[0]==1&&drains[0]==0,"Stop revokes held input; owner retires without queueing");
        now[0]=0;calls[0]=drains[0]=0;
        check(VideoSession.awaitInputAdmission(0,budget,(us,retry)->{
                    if(++calls[0]==1){now[0]=10_000_000;return -1;}
                    now[0]=11_000_000;return 9;
                },()->{now[0]=12_000_000;drains[0]++;},()->false,()->now[0],receipt)==VideoSession.INPUT_HELD_REJECTED
                &&calls[0]==2&&drains[0]==1,"regressing positive clock rejects real held input");
        now[0]=0;calls[0]=drains[0]=0;
        check(VideoSession.awaitInputAdmission(0,budget,(us,retry)->{calls[0]++;return -1;},
                ()->drains[0]++,()->false,()->now[0],receipt)==-1&&calls[0]==2&&drains[0]==1,
                "bounded two-poll cap even with a stalled clock");
    }
    private static void transientRecovery() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("recover", VideoSession.AVC, "", log());
        f.transientErrors = true;
        gate.start(f);
        try {
            await(f.send(VideoSession.CONNECT).done, "recover peer");
            f.transientNextFeed = true;
            f.data((byte)0, (byte)0, (byte)1, (byte)0x65, (byte)1,
                   (byte)0, (byte)0, (byte)1, (byte)0x09, (byte)0xf0);
            check(!f.stopped() && f.opens == 2 && f.closes == 1,
                    "transient decoder error must reopen decoder without killing session");
            f.data((byte)0, (byte)0, (byte)1, (byte)0x65, (byte)2,
                   (byte)0, (byte)0, (byte)1, (byte)0x09, (byte)0xf0);
            check(f.fed == 1 && !gate.isQuarantined(), "recovered decoder accepts subsequent frames");
        } finally {
            gate.stop(f);
            await(f.rxExit, "recover receiver exits");
        }
    }

    private static void doubleBuffer(boolean cancelWhileFull) throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("pipeline", VideoSession.AVC, "input", log());
        f.pipeline = true;
        gate.start(f);
        try {
            await(f.send(VideoSession.CONNECT).done, "pipeline peer");
            Chunk first = f.send(10, (byte)0,(byte)0,(byte)1,(byte)0x65,(byte)11,
                    (byte)0,(byte)0,(byte)1,(byte)0x61,(byte)22);
            await(first.done, "first slot published before consume");
            await(f.held, "codec stalled on first chunk");
            Chunk second = f.send(5,(byte)0,(byte)0,(byte)1,(byte)0x61,(byte)33);
            await(second.copied, "receiver overlaps decoder");
            Chunk third = f.send(5,(byte)0,(byte)0,(byte)1,(byte)0x61,(byte)44);
            check(!third.copied.await(50, TimeUnit.MILLISECONDS), "third chunk must wait for released slot");
            if (cancelWhileFull) {
                gate.stop(f);
                await(f.rxExit, "full queue cancellation wakes receiver");
                check(f.closes == 0, "codec cannot retire during blocked feed");
                f.resume.countDown();
                await(f.closed, "full queue decoder retired");
                check(!f.events.contains("pipeline:payload:22") && !f.events.contains("pipeline:payload:33"),
                        "cancel must not feed queued chunks");
            } else {
                f.resume.countDown();
                await(second.done, "alternate slot released");
                await(third.done, "third slot ready");
                await(f.send(VideoSession.EOF).done, "ordered EOF");
                check(f.fed == 3 && f.events.contains("pipeline:payload:11") &&
                        f.events.indexOf("pipeline:payload:11") < f.events.indexOf("pipeline:payload:22") &&
                        f.events.indexOf("pipeline:payload:22") < f.events.indexOf("pipeline:payload:33") &&
                        !f.events.contains("pipeline:payload:44"), "byte order and undelimited EOF tail");
                await(f.send(VideoSession.CONNECT).done, "replacement peer");
                await(f.send(10,(byte)0,(byte)0,(byte)1,(byte)0x65,(byte)55,
                        (byte)0,(byte)0,(byte)1,(byte)0x61,(byte)66).done, "replacement bytes");
                await(f.send(VideoSession.EOF).done, "replacement EOF");
                check(f.events.contains("pipeline:payload:55") && !f.events.contains("pipeline:payload:44"),
                        "no old-peer data after reconnect");
            }
        } finally {
            f.resume.countDown();
            gate.stop(f);
            await(f.rxExit, "pipeline receiver exits");
        }
    }

    private static void firstPeerProfileChange() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("profile", VideoSession.HEVC, "", log());
        gate.start(f);
        try {
            await(f.created, "initial speculative HEVC");
            f.profileChanged = true;
            await(f.send(VideoSession.CONNECT).done, "explicit profile first TCP peer");
            check(f.opens == 2 && f.closes == 1, "profile change must retire speculative decoder at new peer");
        } finally {
            gate.stop(f);
            await(f.rxExit, "profile receiver exits");
        }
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

    private static void peerConnectedHook() throws Exception {
        VideoSession.Gate gate = new VideoSession.Gate();
        Fake f = new Fake("hook", VideoSession.HEVC, "", log());
        gate.start(f);
        try {
            await(f.created, "speculative pre-open");
            check(f.opens == 1, "expected single pre-open");
            check(!f.events.contains("hook:peerConnected:video/hevc:1"),
                    "speculative pre-open must not invoke onPeerConnected");
            // Same-MIME/profile first peer reuses pre-opened decoder and fires hook once before input.
            await(f.send(VideoSession.CONNECT).done, "first same-MIME peer connect");
            f.data((byte)0, (byte)0, (byte)1, (byte)0x40, (byte)1, (byte)7, (byte)0, (byte)0, (byte)1, (byte)0x26, (byte)1);
            check(f.opens == 1, "same-MIME first peer must not reopen decoder");
            int hookIdx = f.events.indexOf("hook:peerConnected:video/hevc:1");
            int nalIdx = f.events.indexOf("hook:nal:video/hevc:64");
            check(hookIdx >= 0 && nalIdx > hookIdx, "onPeerConnected must precede first input");
            int count1 = Collections.frequency(f.events, "hook:peerConnected:video/hevc:1");
            check(count1 == 1, "first peer hook must fire exactly once");
            // Reconnect after EOF opens a new decoder and fires hook on the new instance only.
            await(f.send(VideoSession.EOF).done, "disconnect first peer");
            await(f.send(VideoSession.CONNECT).done, "reconnect second peer");
            check(f.opens == 2, "reconnect must open fresh decoder");
            check(Collections.frequency(f.events, "hook:peerConnected:video/hevc:1") == 1,
                    "old decoder must not receive second peer hook");
            check(Collections.frequency(f.events, "hook:peerConnected:video/hevc:2") == 1,
                    "new decoder must receive second peer hook exactly once");
        } finally {
            gate.stop(f);
            await(f.rxExit, "close receiver after peerConnectedHook");
        }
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

    private static void awaitIdleGate(VideoSession.Gate gate) throws Exception {
        long deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(3);
        while (!gate.diagnosticAvailable() && !gate.isQuarantined() && System.nanoTime()<deadline)
            Thread.sleep(1);
    }

    private static void unstartedWorkerLaunchFailure(String mode) throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();
        List<String> events=log();
        Fake failed=new Fake("unstarted",VideoSession.AVC,"",events);
        failed.launchFailure=mode;
        failed.fastReceiverExit="receiverStartedThenThrows".equals(mode);
        boolean fatal="codecFactoryFatal".equals(mode);
        try {
            gate.start(failed);
            check(!fatal,"fatal launch error must propagate");
        } catch (OutOfMemoryError expected) {
            check(fatal && expected==failed.fatalLaunch,"preserve exact fatal error");
        }
        check(failed.stopped() && failed.opens==0,"worker launch failure cancels session");
        check(gate.diagnosticAvailable()&&!gate.isQuarantined(),"unstarted/terminated workers cannot strand slot");
        check(!events.contains("unstarted:worker launch:error"),"no abstract callback under Gate");
        Fake replacement=new Fake("valid",VideoSession.AVC,"",events);
        gate.start(replacement);
        try {
            await(replacement.created,"start after failed launch");
            check(replacement.opens==1,"one replacement codec");
        } finally {
            gate.stop(replacement);
            await(replacement.closed,"replacement cleanup");
            awaitIdleGate(gate);
            check(gate.diagnosticAvailable(),"gate reusable after replacement retirement");
        }
    }

    private static void partiallyStartedLaunchFailure(boolean codecStarted, boolean failRelease) throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();
        List<String> events=log();
        Fake old=new Fake("oldLaunch",VideoSession.AVC,codecStarted?"release":"socketClose",events);
        old.launchFailure=codecStarted?"codecStartedThenThrows":"codecStart";
        old.failRelease=failRelease;
        Fake b=new Fake("launchB",VideoSession.AVC,"",events);
        Fake c=new Fake("launchC",VideoSession.HEVC,"",events);
        gate.start(old);
        try {
            await(old.held,"started worker holds its cleanup");
            check(old.stopped()&&!gate.diagnosticAvailable(),"partial failure keeps started owner reserved");
            check(!events.contains("oldLaunch:worker launch:error"),"no abstract callback under Gate");
            gate.start(b);gate.start(c);gate.stop(b);
            check(b.stopped()&&b.opens==0&&c.opens==0&&c.receiving.getCount()==1,"only newest pending, no overlap");
            VideoSession.Requests requests=new VideoSession.Requests();
            check(gate.tryReserveDiagnostic(requests,confirmedLocalStop(requests,100))==null,
                    "cannot reserve diagnostic while started worker cleanup blocked");
            old.resume.countDown();
            if (failRelease) {
                await(old.closed,"uncertain codec cleanup");
                await(old.rxExit,"old receiver cleanup");
                awaitIdleGate(gate);
                check(gate.isQuarantined()&&c.stopped()&&c.opens==0,"uncertain release still quarantines");
            } else {
                await(c.created,"newest session after old physical cleanup");
                check(c.opens==1&&b.opens==0,"exactly one pending launch");
                check(events.indexOf("oldLaunch:rxExit")>=0&&events.indexOf("launchC:open:video/hevc")>events.indexOf("oldLaunch:rxExit"),
                        "receiver retirement precedes newest codec");
                if(codecStarted)check(events.indexOf("oldLaunch:released")>=0&&events.indexOf("launchC:open:video/hevc")>events.indexOf("oldLaunch:released"),
                        "started codec retirement precedes newest codec");
            }
        } finally {
            old.resume.countDown();
            gate.stop(old);gate.stop(b);gate.stop(c);
            if(c.opens!=0){await(c.closed,"newest cleanup");awaitIdleGate(gate);check(gate.diagnosticAvailable(),"no duplicate account");}
        }
    }

    private static void cancelledBeforeReceiverEntry(boolean failRelease) throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();List<String> events=log();
        Fake old=new Fake("beforeReceive",VideoSession.AVC,"release",events);
        old.delayReceiverEntry=true;old.launchFailure="codecStartedThenThrows";old.failRelease=failRelease;
        Fake next=new Fake("afterReceive",VideoSession.HEVC,"",events);
        try {
            gate.start(old);
            await(old.receiverThreadHeld,"receiver Java thread started");
            await(old.held,"old codec owns its release");
            check(old.stopped()&&old.receiving.getCount()==1&&old.rxExit.getCount()==1,
                    "cancelled worker has not entered receive or acquired a socket");
            gate.start(next);
            old.resume.countDown();await(old.closed,"old codec cleanup");
            check(!gate.diagnosticAvailable()&&!gate.isQuarantined()&&next.opens==0,
                    "delayed started thread must still retire before replacement/quarantine");
            old.allowReceiverEntry.countDown();
            if(failRelease){
                awaitIdleGate(gate);
                check(gate.isQuarantined()&&next.stopped()&&next.opens==0,"unknown codec cleanup still quarantines");
            }else{
                await(next.created,"replacement after cancelled-before-receive worker retires");
                check(next.opens==1&&events.indexOf("afterReceive:open:video/hevc")>events.indexOf("beforeReceive:released"),
                        "one replacement and actual codec release first");
            }
            check(old.receiving.getCount()==1&&old.rxExit.getCount()==1&&!events.contains("beforeReceive:rxExit"),
                    "receiver that never entered cannot fabricate a physical cleanup receipt");
        }finally{
            old.resume.countDown();old.allowReceiverEntry.countDown();gate.stop(old);gate.stop(next);
            if(next.opens!=0){await(next.closed,"replacement cleanup");awaitIdleGate(gate);check(gate.diagnosticAvailable(),"gate reusable");}
        }
    }

    private static void launchFailureInterruptRejected() throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();
        List<String> events=log();
        Fake old=new Fake("interruptRejected",VideoSession.AVC,"socketClose",events);
        old.launchFailure="codecStartInterruptRejected";
        Fake next=new Fake("afterInterruptRejected",VideoSession.AVC,"",events);
        gate.start(old);
        try {
            check(old.stopped()&&!gate.diagnosticAvailable(),"cancel flag published despite rejected interrupt");
            gate.start(next);
            check(next.opens==0&&next.receiving.getCount()==1,"started receiver still owns physical slot");
            old.send(VideoSession.EOF); // let the test receiver observe cancellation without an interrupt
            await(old.held,"receiver still holds cleanup");
            check(next.opens==0,"no premature replacement");
            old.resume.countDown();
            await(next.created,"replacement after actual receiver retirement");
            check(events.indexOf("afterInterruptRejected:open:video/avc")>events.indexOf("interruptRejected:rxExit"),
                    "no overlap after rejected interrupt");
        } finally {
            old.resume.countDown();
            old.send(VideoSession.EOF);
            gate.stop(old);gate.stop(next);
            if(next.opens!=0){await(next.closed,"replacement cleanup");awaitIdleGate(gate);check(gate.diagnosticAvailable(),"accounting remains reusable");}
        }
    }

    private static void polling() {
        // A zero/spurious wake at t+1 is not an idle timeout; only the full
        // monotonic deadline closes the peer. Any fresh bytes reset the budget.
        check(VideoSession.readIdleRemaining(1000L,1000L)==10000L
                && VideoSession.readIdleRemaining(1001L,1000L)==9999L
                && VideoSession.readIdleRemaining(10999L,1000L)==1L
                && VideoSession.readIdleRemaining(11000L,1000L)==0L
                && VideoSession.readIdleRemaining(11001L,1000L)==0L
                && VideoSession.readIdleRemaining(11001L,11000L)==9999L, "monotonic idle budget");
        for (long elapsed : new long[]{9999, 10000, 10001}) {
            VideoSession.ReadIdle idle = new VideoSession.ReadIdle(1000);
            check(idle.waitRemaining(10999) == 1, "one millisecond left to select");
            boolean accepted = idle.onRead(12, 1000 + elapsed);
            check(accepted == (elapsed < 10000), "positive read after wait at " + elapsed);
            check(idle.waitRemaining(1000 + elapsed) == (accepted ? 10000 : 0),
                    "only timely bytes renew the idle deadline");
        }
        VideoSession.ReadIdle pending = new VideoSession.ReadIdle(1000);
        check(pending.waitRemaining(2000) == 9000 && pending.onRead(0, 9000)
                && pending.waitRemaining(10999) == 1, "empty reread preserves the deadline");
        check(!pending.onRead(0, 11000), "empty reread at deadline");
        VideoSession.ReadIdle spurious = new VideoSession.ReadIdle(1000);
        check(spurious.waitRemaining(2000) == 9000 && spurious.onRead(0, 10999)
                && !spurious.onRead(1, 11000),
                "first read after spurious wake still belongs to original wait");
        VideoSession.ReadIdle next = new VideoSession.ReadIdle(11000);
        check(next.waitRemaining(11000) == 10000 && next.onRead(1, 11001),
                "new peer has its own budget");
        check(next.onRead(1, 22000) && next.waitRemaining(22001) == 9999,
                "immediately available bytes after decoder backpressure need no network wait");
        check(VideoSession.outputPollMillis(120f) == 2, "120 Hz poll budget");
        check(VideoSession.outputPollMillis(60f) == 4, "60 Hz poll budget");
        check(VideoSession.outputPollMillis(90f) == 2, "90 Hz poll budget");
        check(VideoSession.outputPollMillis(144f) == 1, "arbitrary high refresh");
        check(VideoSession.outputPollMillis(119.88f) == 2, "fractional refresh");
        check(VideoSession.outputPollMillis(1f) == 8, "low-rate bounded latency");
        check(VideoSession.outputPollMillis(Float.MAX_VALUE) == 1, "bounded non-spinning high value");
        check(VideoSession.outputPollMillis(Float.NaN) == 2 &&
              VideoSession.outputPollMillis(Float.POSITIVE_INFINITY) == 2 &&
              VideoSession.outputPollMillis(0f) == 2, "unknown rate fallback");
    }

    private static void preferenceAndOutput() throws Exception {
        VideoSession.Preferences prefs = new VideoSession.Preferences();
        DolbyP81Config dovi = DolbyP81Config.parse("30", "0100102d1000000000000000000000000000000000000000", 1280,720);
        check(dovi != null, "valid DV fixture");
        prefs.dolby(dovi);
        prefs.restore(VideoSession.AVC);
        VideoSession.VideoPreference held = prefs.get();
        check(held.dovi == dovi && VideoSession.HEVC.equals(held.mime), "late restore must not replace peer preference");
        Thread writer = new Thread(() -> {
            for (int i = 0; i < 20000; i++) {
                prefs.codec(VideoSession.AVC, false); prefs.codec(VideoSession.HEVC, true); prefs.dolby(dovi);
            }
        });
        writer.start();
        for (int i = 0; i < 20000; i++) {
            VideoSession.VideoPreference p = prefs.get();
            check(VideoSession.AVC.equals(p.mime) ? !p.hdr10Plus && p.dovi == null :
                    VideoSession.HEVC.equals(p.mime) && (p.hdr10Plus != (p.dovi != null)), "atomic profile");
        }
        writer.join();
        check(held.dovi == dovi && !held.hdr10Plus, "old peer unchanged");
        VideoSession.PeerOutput output = new VideoSession.PeerOutput(1);
        check(output.current(1) && !output.current(0) && !output.current(2)
                && !new VideoSession.PeerOutput(0).current(0), "output ownership independent of submission");
        check(!output.recent(1,100), "no submission");
        output.submitted(100);
        check(output.recent(1,1599) && !output.recent(1,1600) && !output.recent(2,101) && !output.recent(0,101), "peer-bound freshness");
        VideoSession.PeerOutput next = new VideoSession.PeerOutput(2);
        check(!next.recent(2,101) && next.current(2) && !next.current(1),
                "new peer cannot reuse prior frames or callbacks");
    }

    private static void outputNoticeLease() {
        Object accepted = new Object(), binding = new Object();
        VideoSession.PeerOutput output = new VideoSession.PeerOutput(7);
        AtomicReference<VideoSession.OutputLease.Snapshot> source = new AtomicReference<>(
                new VideoSession.OutputLease.Snapshot(accepted,binding,output,7,false));
        boolean[] valid = {true};
        VideoSession.OutputLease lease = new VideoSession.OutputLease(source::get,accepted,binding,output,7,()->valid[0]);
        VideoSession.OutputLease.Observation sample = lease.observe();
        check(sample!=null&&sample.connected&&sample.submittedAtMs==-1,"connected selected peer without submission");
        output.submitted(100);
        check(lease.observe().submittedAtMs==100&&output.submittedAt(7)==100&&output.submittedAt(8)==-1,
                "raw actual receipt, exact peer only");
        check(output.recent(7,1599)&&!output.recent(7,1600),"legacy freshness unchanged");
        source.set(new VideoSession.OutputLease.Snapshot(accepted,binding,output,0,false));
        sample=lease.observe();
        check(sample!=null&&!sample.connected&&sample.submittedAtMs==-1,"observed EOF before binding clear");
        source.set(new VideoSession.OutputLease.Snapshot(accepted,null,output,0,false));
        check(lease.observe()!=null&&!lease.observe().connected,"same selected route EOF remains observable");
        valid[0]=false;
        check(lease.observe()==null,"route revoked on disconnect is unknown, not loss");
        valid[0]=true;
        // New accept may already have reached EOF before UI observes a nonzero
        // peer; even with the old output reference, its token cannot be reused.
        source.set(new VideoSession.OutputLease.Snapshot(new Object(),null,output,0,false));
        check(lease.observe()==null,"unobserved accept/EOF ABA rejected");
        source.set(new VideoSession.OutputLease.Snapshot(accepted,new Object(),output,7,false));
        check(lease.observe()==null,"foreign binding rejected");
        source.set(new VideoSession.OutputLease.Snapshot(accepted,binding,new VideoSession.PeerOutput(7),7,false));
        check(lease.observe()==null,"same numeric peer with different output rejected");
        source.set(new VideoSession.OutputLease.Snapshot(accepted,binding,output,8,false));
        check(lease.observe()==null,"new numeric peer rejected");
        source.set(new VideoSession.OutputLease.Snapshot(accepted,binding,output,7,true));
        check(lease.observe()==null,"worker stopped");
        source.set(new VideoSession.OutputLease.Snapshot(accepted,binding,output,7,false));
        VideoSession.OutputLease broken = new VideoSession.OutputLease(source::get,accepted,binding,output,7,
                ()->{throw new IllegalStateException("synthetic");});
        check(broken.observe()==null,"unavailable route proof is unknown");
        int[] checks={0};
        VideoSession.OutputLease changed = new VideoSession.OutputLease(source::get,accepted,binding,output,7,()->{
            if(++checks[0]==2)source.set(new VideoSession.OutputLease.Snapshot(new Object(),null,output,0,false));
            return true;
        });
        check(changed.observe()==null,"new accepted token during final route check rejected");
        source.set(new VideoSession.OutputLease.Snapshot(accepted,binding,output,7,false));
        VideoSession.OutputLease disconnect = new VideoSession.OutputLease(source::get,accepted,binding,output,7,()->{
            source.set(new VideoSession.OutputLease.Snapshot(accepted,null,output,0,false));return true;
        });
        check(disconnect.observe()==null,"mixed connected/EOF observation is unknown");
        check(disconnect.observe()!=null&&!disconnect.observe().connected,"later stable same-route EOF observable");
    }

    private static void armNotice(VideoSession.OutputNotice notice,Object lease,long first,long step) {
        for(int i=0;i<3;i++) {
            long at=first+i*step;
            check(!notice.update(lease,at,at,true,false),"fresh output must not alert");
        }
    }

    private static void outputNoticePolicy() {
        Object lease=new Object();
        VideoSession.OutputNotice n=new VideoSession.OutputNotice();
        check(!n.update(lease,0,-1,true,false),"initial wait is not loss");
        for(int i=1;i<=5;i++)check(!n.update(lease,100L*i,100,true,false),"duplicate receipt must not arm");
        check(!n.update(lease,501,-1,true,false),"duplicate UI polls cannot manufacture live evidence");

        n=new VideoSession.OutputNotice();
        check(!n.update(lease,1000,999,true,false),"pre-scope output is only a watermark");
        check(!n.update(lease,1001,1000,true,false)&&!n.update(lease,1100,1100,true,false),"two post-scope receipts");
        check(!n.update(lease,1150,-1,true,false),"historical receipt cannot supply third");
        for(long at:new long[]{1200,1300,1400})
            check(!n.update(lease,at,at,true,false),"three actual post-scope receipts");
        check(n.update(lease,1450,-1,true,false),"only post-scope evidence arms");
        n.clear();
        check(!n.update(lease,1500,1400,true,false),"new opt-in floor excludes earlier receipt");
        check(!n.update(lease,1600,1600,true,false)&&!n.update(lease,1700,1700,true,false),"two post-reset receipts");
        check(!n.update(lease,1750,-1,true,false),"reset cannot inherit historical evidence");

        n=new VideoSession.OutputNotice();
        armNotice(n,lease,1000,100);
        for(long now:new long[]{1700,2200,2699})check(!n.update(lease,now,1200,true,false),"strict fresh boundary");
        check(n.update(lease,2700,1200,true,false),"1500ms exact age is interrupted after observed live output");
        for(long now:new long[]{3200,3700,4200,4700,5200,5699})
            check(n.update(lease,now,-1,true,false),"3s single notice window");
        check(!n.update(lease,5700,-1,true,false)&&!n.update(lease,5800,-1,true,false),"strict 3s expiry/no extension");

        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(n.update(lease,300,-1,true,false),"same selected peer observed loss");
        check(!n.update(lease,350,350,true,false),"actual recovery hides immediately");
        check(!n.update(lease,400,-1,true,false),"one new receipt cannot rearm");
        check(!n.update(lease,450,450,true,false)&&!n.update(lease,500,500,true,false),"two fresh after new loss");
        check(!n.update(lease,550,-1,true,false),"partial rearm cannot cross loss");
        n.clear(); // same Activity cooldown survives a new scope/opt-out
        Object replacement=new Object();armNotice(n,replacement,60000,100);
        check(!n.update(replacement,60299,-1,true,false),"global cooldown one ms short");
        check(!n.update(replacement,60300,-1,true,false),"no replay when cooldown expires during loss");
        armNotice(n,replacement,60300,10);
        check(n.update(replacement,60330,-1,true,false),"new measured recovery and loss after cooldown");

        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(n.update(lease,300,-1,true,false),"alert before scope reset");
        n.clear();armNotice(n,replacement,60000,100);
        check(n.update(replacement,60300,-1,true,false),"inclusive 60s cooldown boundary");
        check(!n.update(replacement,60310,-1,true,true),"higher-priority notice suppresses immediately");
        check(!n.update(replacement,60320,-1,true,false),"suppressed alert cannot replay");

        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(!n.update(lease,300,-1,true,true),"loss under higher priority consumed");
        check(!n.update(lease,400,-1,true,false),"no delayed warning");
        armNotice(n,lease,450,100);
        check(n.update(lease,700,-1,true,false),"fresh recovery can arm again");

        n=new VideoSession.OutputNotice();armNotice(n,lease,0,500);
        check(n.update(lease,1500,-1,true,false),"inclusive 500ms observed cadence/continuity");
        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(!n.update(lease,701,-1,true,false),"501ms observation discontinuity clears arm");
        n=new VideoSession.OutputNotice();
        for(long at:new long[]{0,500,1000,1500})check(!n.update(lease,at,at==1500?1500:0,true,false),"old receipt polls");
        check(!n.update(lease,1600,-1,true,false),"new receipt after long stamp gap cannot inherit arming");
        n=new VideoSession.OutputNotice();
        check(!n.update(lease,0,0,true,false)&&!n.update(lease,100,100,true,false),"partial arm");
        check(!n.update(lease,150,-1,true,false)&&!n.update(lease,200,200,true,false),"unavailable breaks partial arm");
        check(!n.update(lease,300,-1,true,false),"no arming across unavailable interval");

        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(!n.update(replacement,300,-1,true,false),"new scope cannot inherit measured output");
        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(!n.update(lease,300,-1,false,false),"explicit STOP/owner loss/opt-out is not video interruption");
        check(!n.update(lease,400,-1,true,false),"eligibility return still initial wait");
        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(!n.update(null,300,-1,true,false),"unknown owner is not loss");
        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(!n.update(lease,250,251,true,false),"future receipt clears, not loss");
        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(!n.update(lease,250,199,true,false),"regressing receipt clears, not loss");
        n=new VideoSession.OutputNotice();armNotice(n,lease,0,100);
        check(!n.update(lease,250,-2,true,false),"malformed missing receipt clears");
        n=new VideoSession.OutputNotice();armNotice(n,lease,1000,100);
        check(n.update(lease,1300,-1,true,false),"before clock regression");
        check(!n.update(lease,100,-1,true,false),"clock backwards clears visibility");
        armNotice(n,lease,200,100);
        check(!n.update(lease,500,-1,true,false),"unknown prior cooldown conservatively reanchored");
    }

    private static final long NS_MS=1_000_000L;
    private static boolean quiet(VideoSession.StillnessDimmer d,Object route,Object epoch,Object source,long nowMs,long stampMs,double degrees,boolean eligible){
        double half=Math.toRadians(degrees)*0.5;
        return d.update(route,epoch,source,nowMs*NS_MS,stampMs*NS_MS,Math.cos(half),0.0,Math.sin(half),0.0,eligible);
    }
    private static void quietUntil(VideoSession.StillnessDimmer d,Object route,Object epoch,Object source,long firstMs){
        for(long at=firstMs;at<firstMs+45000;at+=100)
            check(!quiet(d,route,epoch,source,at,at,0.0,true),"quiet evidence cannot dim early");
    }
    private static void stillnessDimmer(){
        Object route=new Object(),epoch=new Object(),source=new Object(),replacement=new Object();
        VideoSession.StillnessDimmer d=new VideoSession.StillnessDimmer();
        long first=1000;
        quietUntil(d,route,epoch,source,first);
        check(!quiet(d,route,epoch,source,first+44999,first+44999,0.0,true),"44999ms not quiet enough");
        check(!quiet(d,route,epoch,source,first+45000,first+44999,0.0,true),"duplicate at deadline cannot arm");
        check(quiet(d,route,epoch,source,first+45000,first+45000,0.0,true),"actual 45s inclusive");
        check(d.update(route,epoch,source,(first+45001)*NS_MS,(first+45000)*NS_MS,-1,0,0,0,true),"equivalent quaternion sign duplicate");
        check(quiet(d,route,epoch,source,first+45499,first+45000,0.0,true),"fresh duplicate may retain but never extend");
        check(!quiet(d,route,epoch,source,first+45500,first+45000,0.0,true),"strict 500ms stale immediately undims");

        d=new VideoSession.StillnessDimmer();
        check(!quiet(d,route,epoch,source,1000,999,0.0,true),"pre-scope sample watermark");
        for(long at=1100;at<46000;at+=100)check(!quiet(d,route,epoch,source,at,at,0.0,true),"historical sample cannot start duration");
        check(!quiet(d,route,epoch,source,46000,46000,0.0,true),"scope floor actual first sample");
        check(quiet(d,route,epoch,source,46100,46100,0.0,true),"45s actual post-scope");
        d.clear();check(!quiet(d,route,epoch,source,46200,46100,0.0,true),"touch/explicit reset excludes old evidence");

        d=new VideoSession.StillnessDimmer();
        quietUntil(d,route,epoch,source,first);
        check(quiet(d,route,epoch,source,first+45000,first+45000,0.0,true),"ready before motion");
        check(quiet(d,route,epoch,source,first+45100,first+45100,0.4,true),"small change retains");
        check(quiet(d,route,epoch,source,first+45200,first+45200,0.8,true),"small step retains");
        check(!quiet(d,route,epoch,source,first+45300,first+45300,1.0,true),"cumulative one degree wakes");
        check(!quiet(d,route,epoch,source,first+45400,first+45400,1.0,false),"unknown eligibility clears");
        check(!quiet(d,route,epoch,source,first+45500,first+45500,1.0,true),"eligibility return restarts");

        d=new VideoSession.StillnessDimmer();
        for(long at=first;at<first+45000;at+=500)
            check(!quiet(d,route,epoch,source,at,at,0.0,true),"500ms distinct/poll cadence inclusive");
        check(quiet(d,route,epoch,source,first+45000,first+45000,0.0,true),"exact 500ms cadence can arm");
        check(!quiet(d,route,epoch,source,first+45501,first+45501,0.0,true),"501ms UI gap undims");
        d=new VideoSession.StillnessDimmer();quietUntil(d,route,epoch,source,first);
        check(quiet(d,route,epoch,source,first+45000,first+45000,0.0,true),"ready before receipt gap");
        check(quiet(d,route,epoch,source,first+45499,first+45000,0.0,true),"fresh duplicate before receipt gap");
        check(!quiet(d,route,epoch,source,first+45501,first+45501,0.0,true),"501ms distinct receipt gap despite regular poll");

        for(int change=0;change<3;++change){
            d=new VideoSession.StillnessDimmer();quietUntil(d,route,epoch,source,first);
            check(quiet(d,route,epoch,source,first+45000,first+45000,0.0,true),"ready before scope replacement");
            check(!quiet(d,change==0?replacement:route,change==1?replacement:epoch,change==2?replacement:source,
                    first+45100,first+45100,0.0,true),"route/epoch/source replacement undims");
        }
        for(int invalid=0;invalid<6;++invalid){
            d=new VideoSession.StillnessDimmer();quietUntil(d,route,epoch,source,first);
            check(quiet(d,route,epoch,source,first+45000,first+45000,0.0,true),"ready before invalid evidence");
            long now=(first+45100)*NS_MS,stamp=now;
            double w=1.0,x=0.0;
            if(invalid==0)stamp=now+1;
            if(invalid==1)stamp=(first+44999)*NS_MS;
            if(invalid==2){now=(first+44999)*NS_MS;stamp=now;}
            if(invalid==3)w=Double.NaN;
            if(invalid==4)w=2.0;
            if(invalid==5){stamp=(first+45000)*NS_MS;w=0.0;x=1.0;}
            check(!d.update(route,epoch,source,now,stamp,w,x,0.0,0.0,true),"invalid or contradictory observation undims");
        }
    }

    private static short sentFlag(VideoSession.RecenterRequest.PacketFlags burst){
        VideoSession.RecenterRequest.PacketFlags.Ticket ticket=burst.peek();
        short flag=ticket.flags();burst.sent(ticket);return flag;
    }
    private static void recenterRequests() throws Exception {
        VideoSession.RecenterRequest.PacketFlags proof=new VideoSession.RecenterRequest.PacketFlags();
        proof.calibrated();VideoSession.RecenterRequest.PacketFlags.Ticket dropped=proof.peek();
        check(dropped.flags()==1&&proof.peek()==dropped,"expired or failed send leaves pulse intact");
        proof.sent(dropped);VideoSession.RecenterRequest.PacketFlags.Ticket afterOne=proof.peek();proof.sent(dropped);
        check(proof.peek()==afterOne,"duplicate send receipt consumes no second pulse");
        for(int i=0;i<9;i++)check(sentFlag(proof)==1,"remaining nine after one successful send");
        check(sentFlag(proof)==0,"duplicate receipt cannot shorten the burst");
        proof.calibrated();VideoSession.RecenterRequest.PacketFlags.Ticket oldBurst=proof.peek();
        proof.clear();proof.calibrated();proof.sent(oldBurst);
        for(int i=0;i<10;i++)check(sentFlag(proof)==1,"old lifetime cannot debit new burst");
        check(sentFlag(proof)==0,"fresh burst exactly ten successful packets");
        VideoSession.RecenterRequest flag = new VideoSession.RecenterRequest();
        VideoSession.RecenterRequest remote = new VideoSession.RecenterRequest();
        VideoSession.RecenterRequest.PacketFlags burst = new VideoSession.RecenterRequest.PacketFlags();
        float[] current = {1, 0, 0, 0};
        check(VideoSession.RecenterRequest.prepare(flag, remote, 0f, true) == null, "vertical local/remote request deferred");
        for (int i=0; i<20; i++) check(sentFlag(burst) == 0, "deferred old poses do not carry recenter flags");
        check(VideoSession.RecenterRequest.prepare(flag, remote, 0.0000999f, true) == null, "near pole request deferred");
        check(VideoSession.RecenterRequest.prepare(flag, remote, Float.NaN, false) == null, "invalid projection cannot calibrate");
        VideoSession.RecenterRequest.Attempt attempt = VideoSession.RecenterRequest.prepare(flag, remote, 0.0001f, true);
        check(attempt != null, "both requests captured at threshold");
        for (float[] bad : new float[][]{{0,0,0,0}, {0.00001f,0,0,0}, {Float.NaN,0,0,0},
                {0,Float.POSITIVE_INFINITY,0,0}, {Float.MAX_VALUE,0,0,0}}) {
            check(!VideoSession.RecenterRequest.commitQuaternion(current, bad[0], bad[1], bad[2], bad[3], attempt, burst),
                    "invalid quaternion must not commit or acknowledge recenter");
            check(Arrays.equals(current, new float[]{1,0,0,0}), "invalid candidate leaves current pose unchanged");
            check(sentFlag(burst) == 0, "invalid candidate does not arm pulse");
            VideoSession.RecenterRequest.Attempt pending = VideoSession.RecenterRequest.prepare(flag, remote, 1f, true);
            check(pending != null && pending.localToken == attempt.localToken && pending.remoteToken == attempt.remoteToken,
                    "both exact request tokens survive invalid candidate");
        }
        check(VideoSession.RecenterRequest.commitQuaternion(current, 0, 2, 0, 0, attempt, burst), "valid retry commits");
        check(Arrays.equals(current, new float[]{0,1,0,0}), "normalized pose committed");
        for (int i=0; i<10; i++) check(sentFlag(burst) == 1, "calibrated pose has ten packet flags");
        check(sentFlag(burst) == 0 && sentFlag(burst) == 0, "recenter pulse ends exactly after ten packets");
        check(VideoSession.RecenterRequest.prepare(flag, remote, 1f, true) == null, "both acknowledged only on valid pose");
        check(VideoSession.RecenterRequest.prepare(flag, remote, 1f, false) != null, "initial yaw still calibrated without request");

        flag.request(); remote.request();
        VideoSession.RecenterRequest.Attempt old = VideoSession.RecenterRequest.prepare(flag, remote, 1f, true);
        Thread request = new Thread(() -> {flag.request(); remote.request();});
        request.start(); request.join();
        check(VideoSession.RecenterRequest.commitQuaternion(current, 1, 0, 0, 0, old, burst), "captured old request can commit");
        VideoSession.RecenterRequest.Attempt next = VideoSession.RecenterRequest.prepare(flag, remote, 1f, true);
        check(next != null && next.localToken != null && next.remoteToken != null
                && next.localToken != old.localToken && next.remoteToken != old.remoteToken, "concurrent newer requests survive");
        check(VideoSession.RecenterRequest.commitQuaternion(current, 1, 0, 0, 0, next, burst), "new requests commit later");
        check(VideoSession.RecenterRequest.prepare(flag, remote, 1f, true) == null, "new requests acknowledged exactly once");
        check(sentFlag(burst) == 1 && sentFlag(burst) == 1, "some bits sent before stop");
        burst.clear();
        for (int i=0; i<12; i++) check(sentFlag(burst) == 0, "stopped session has no residual pulse");
        check(sentFlag(new VideoSession.RecenterRequest.PacketFlags()) == 0, "new service has no residual pulse");
        VideoSession.RecenterRequest.Attempt restarted = VideoSession.RecenterRequest.prepare(flag, remote, 1f, false);
        check(VideoSession.RecenterRequest.commitQuaternion(current, 1, 0, 0, 0, restarted, burst), "fresh session calibration accepted");
        for (int i=0; i<10; i++) check(sentFlag(burst) == 1, "fresh session gets its own ten flags");
        check(sentFlag(burst) == 0, "fresh session pulse ends");
        VideoSession.RecenterRequest.SensorEpoch epoch = new VideoSession.RecenterRequest.SensorEpoch();
        check(epoch.capture(100) == VideoSession.RecenterRequest.SensorEpoch.INVALID, "stopped session rejects callbacks");
        epoch.start(100);
        long retired = epoch.capture(100);
        check(epoch.current(retired) && epoch.capture(99) == VideoSession.RecenterRequest.SensorEpoch.INVALID,
                "session timestamp watermark rejects old queued callbacks");
        epoch.stop(); burst.clear();
        check(!epoch.current(retired), "in-flight candidate cannot commit after stop");
        epoch.start(200);
        check(!epoch.current(retired) && epoch.capture(199) == VideoSession.RecenterRequest.SensorEpoch.INVALID,
                "old computation and queued samples cannot affect restarted session");
        check(epoch.current(epoch.capture(200)) && sentFlag(burst) == 0, "fresh epoch has no stale pulse");
        check(VideoSession.RecenterRequest.firstKeyPress(0)
                && !VideoSession.RecenterRequest.firstKeyPress(1)
                && !VideoSession.RecenterRequest.firstKeyPress(100), "held volume key does not keep recentering");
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
        long first = requests.manualStop(100);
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
        long second = requests.manualStop(100);
        requests.stopHandled(first);
        check(!requests.acceptedStart(), "old Stop acknowledged a newer request");
        requests.stopHandled(second);
        check(requests.clickAction(ButtonAction.START, false) == ButtonAction.START &&
                requests.acceptedStart(), "ordinary Start works after the matching Stop");
        requests.stopHandled(second);
        check(requests.wanted(), "late Stop must not undo newer manual Start");
        long expired = requests.manualStop(1000);
        check(requests.pending(expired) && !requests.expireStop(5999), "Stop remains pending until timeout");
        check(requests.expireStop(6000) && !requests.pending(expired) && !requests.wanted(), "timeout preserves stopped intent");
        check(requests.buttonAction(true) == ButtonAction.STOP && requests.buttonAction(false) == ButtonAction.START, "retry according to real state");
        long retry = requests.manualStop(6100);
        requests.stopHandled(expired);
        check(requests.pending(retry) && !requests.pending(expired), "stale service token rejected");
        requests.stopHandled(retry);
        VideoSession.Requests restored = new VideoSession.Requests();
        restored.restore(false);
        check(!restored.wanted() && restored.acceptedStart(), "restored manual stop and later explicit start");
    }

    private static VideoSession.Requests.LocalStopReceipt confirmedLocalStop(VideoSession.Requests requests,long now) {
        long token=requests.localManualStop(now);
        check(requests.pending(token) && requests.localStopReceipt()==null,"pending local Stop not a receipt");
        check(requests.confirmLocalStop(token,now),"distinct actual local Stop ACK");
        VideoSession.Requests.LocalStopReceipt receipt=requests.localStopReceipt();
        check(receipt!=null && !requests.wanted(),"acknowledged explicit local Stop receipt");
        return receipt;
    }

    private static void diagnosticStopReceipts() {
        VideoSession.Requests r=new VideoSession.Requests();
        r.restore(false);
        check(!r.wanted() && r.localStopReceipt()==null,"restored stop is not local approval");
        long generic=r.manualStop(100);
        check(!r.confirmLocalStop(generic,100),"generic/PC Stop cannot grant");
        r.stopHandled(generic);
        check(r.localStopReceipt()==null,"generic ACK no receipt");
        long fallback=r.localManualStop(200);
        check(!r.acceptedStart() && r.localStopReceipt()==null,"pending local Stop");
        r.stopHandled(fallback);
        check(!r.confirmLocalStop(fallback,201) && r.localStopReceipt()==null,"existing dispatch fallback cannot mint receipt");
        long failed=r.localManualStop(300);
        r.stopDispatchFailed(failed);
        check(!r.pending(failed) && !r.confirmLocalStop(failed,301) && r.localStopReceipt()==null,"explicit failed dispatch");
        long timed=r.localManualStop(400);
        check(!r.expireStop(5399) && r.expireStop(5400),"matching timeout boundary");
        check(!r.confirmLocalStop(timed,5400) && r.localStopReceipt()==null,"late ACK after timeout");
        long boundary=r.localManualStop(1000);
        check(!r.confirmLocalStop(boundary,6000) && !r.pending(boundary) &&
                r.localStopReceipt()==null,"exact expiry ACK without poll retires local Stop");
        long late=r.localManualStop(1000);
        check(!r.confirmLocalStop(late,6001) && !r.pending(late) && r.localStopReceipt()==null,
                "late ACK without poll retires local Stop");
        check(!r.confirmLocalStop(late,5999),"later rollback cannot grant expired token");
        long rollback=r.localManualStop(1000);
        check(!r.confirmLocalStop(rollback,999) && !r.pending(rollback) && r.localStopReceipt()==null,
                "clock rollback retires matching local Stop");
        long negative=r.localManualStop(-1);
        check(!r.confirmLocalStop(negative,0) && !r.pending(negative) && r.localStopReceipt()==null,
                "negative Stop timestamp cannot grant");
        long negativeAck=r.localManualStop(0);
        check(!r.confirmLocalStop(negativeAck,-1) && !r.pending(negativeAck),"negative ACK cannot grant");
        long saturated=r.localManualStop(Long.MAX_VALUE-4999);
        check(r.confirmLocalStop(saturated,Long.MAX_VALUE) && r.localStopReceipt()!=null,
                "deadline-minus-one timely ACK near clock limit");
        long saturatedExpired=r.localManualStop(Long.MAX_VALUE-5000);
        check(!r.confirmLocalStop(saturatedExpired,Long.MAX_VALUE) && !r.pending(saturatedExpired) &&
                r.localStopReceipt()==null,"exact expiry near clock limit cannot overflow");
        long old=r.localManualStop(6000),latest=r.localManualStop(6001);
        check(!r.confirmLocalStop(old,6002),"stale ACK rejected");
        r.stopHandled(old);
        r.stopDispatchFailed(old);
        check(r.pending(latest) && r.confirmLocalStop(latest,6002),"exact newest local ACK");
        VideoSession.Requests.LocalStopReceipt first=r.localStopReceipt();
        check(first!=null && !r.confirmLocalStop(latest,6002),"duplicate ACK cannot mint new token");
        r.stopHandled(latest);
        check(r.localStopReceipt()==first,"late generic ACK cannot clear newer receipt");
        check(r.acceptedStart() && r.localStopReceipt()==null,"accepted Start retires receipt");
        VideoSession.Requests.LocalStopReceipt second=confirmedLocalStop(r,7000);
        check(second!=first,"new local receipt identity");
        r.revokeDiagnosticAuthority();
        check(r.localStopReceipt()==null && !r.wanted(),"accepted service start revokes diagnostic authority without reviving video");
        long pending=r.localManualStop(7000);
        r.revokeDiagnosticAuthority();
        check(r.pending(pending) && !r.confirmLocalStop(pending,7001) && !r.wanted(),
                "accepted service start retires pending local authority without changing Stop order");
        r.stopHandled(pending);
        confirmedLocalStop(r,7001);
        long pc=r.manualStop(7001);
        r.stopHandled(pc);
        check(r.localStopReceipt()==null && !r.confirmLocalStop(pc,7001),"PC Stop retires local receipt");
    }

    private static void diagnosticReservation() throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();
        VideoSession.Requests requests=new VideoSession.Requests(),other=new VideoSession.Requests();
        VideoSession.Requests.LocalStopReceipt receipt=confirmedLocalStop(requests,100);
        VideoSession.Requests.LocalStopReceipt otherReceipt=confirmedLocalStop(other,100);
        check(gate.tryReserveDiagnostic(requests,null)==null &&
                gate.tryReserveDiagnostic(requests,otherReceipt)==null,"no receipt/foreign receipt");
        VideoSession.Gate.DiagnosticLease unstarted=gate.tryReserveDiagnostic(requests,receipt);
        check(unstarted!=null && unstarted.workerState()==null && !unstarted.cancelled(),"exclusive unstarted reservation");
        check(gate.tryReserveDiagnostic(requests,receipt)==null &&
                gate.reapDiagnostic(unstarted)==VideoSession.Gate.DiagnosticRelease.PENDING,"pending reservation");
        check(gate.cancelDiagnostic(unstarted) && unstarted.cancelled(),"cancel before worker launch");
        check(gate.reapDiagnostic(unstarted)==VideoSession.Gate.DiagnosticRelease.STALE &&
                !gate.startDiagnostic(unstarted,l -> {throw new AssertionError("retired worker started");}),"no worker retirement");
        VideoSession.Gate.DiagnosticLease noWork=gate.tryReserveDiagnostic(requests,receipt);
        check(noWork!=null && !gate.startDiagnostic(noWork,null) && noWork.cancelled(),"null work retires unstarted lease");
        check(gate.reapDiagnostic(noWork)==VideoSession.Gate.DiagnosticRelease.STALE,"null work does not strand slot");
        VideoSession.Gate.DiagnosticLease preempted=gate.tryReserveDiagnostic(requests,receipt);
        List<String> events=log();
        Fake first=new Fake("unstartedPreemption",VideoSession.AVC,"configure",events);
        check(preempted!=null && requests.acceptedStart(),"new production request");
        gate.start(first); // no diagnostic worker launched; ordinary decoder may start immediately
        await(first.held,"production configure");
        check(preempted.cancelled() && preempted.workerState()==null &&
                gate.reapDiagnostic(preempted)==VideoSession.Gate.DiagnosticRelease.STALE,"new Start retires reservation without worker");
        check(!gate.startDiagnostic(preempted,l -> {throw new AssertionError("preempted worker");}),"old lease blocked");
        // Production opens a codec before any peer. A cancelled-but-blocked
        // production worker still owns the slot, irrespective of local Stop receipt.
        VideoSession.Requests.LocalStopReceipt nextReceipt=confirmedLocalStop(requests,200);
        check(gate.tryReserveDiagnostic(requests,nextReceipt)==null,"production configure owns decoder");
        gate.stop(first);
        check(gate.tryReserveDiagnostic(requests,nextReceipt)==null,"retiring production configure owns decoder");
        first.resume.countDown();
        await(first.closed,"production teardown");
        await(first.rxExit,"producer receiver retirement");
        VideoSession.Gate.DiagnosticLease lease=null;
        long deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(3);
        while(lease==null && System.nanoTime()<deadline) {
            lease=gate.tryReserveDiagnostic(requests,nextReceipt);
            if(lease==null) Thread.sleep(1);
        }
        check(lease!=null,"diagnostic only after actual production retirement");
        check(gate.cancelDiagnostic(lease),"unstarted cleanup");
    }

    private static void diagnosticPreemption() throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();
        VideoSession.Requests requests=new VideoSession.Requests();
        VideoSession.Requests.LocalStopReceipt receipt=confirmedLocalStop(requests,100);
        VideoSession.Gate.DiagnosticLease lease=gate.tryReserveDiagnostic(requests,receipt);
        check(lease!=null,"reserve");
        CountDownLatch entered=new CountDownLatch(1),retire=new CountDownLatch(1);
        List<String> events=log();
        check(gate.startDiagnostic(lease,own -> {
            check(own==lease && !Thread.holdsLock(gate) && !own.cancelled(),"exact diagnostic worker outside Gate");
            events.add("diagnostic:open");
            entered.countDown();
            try { await(retire,"diagnostic release"); }
            catch (InterruptedException interrupted) { return false; }
            check(own.cancelled(),"normal demand revokes cooperative scope");
            events.add("diagnostic:released");
            return true;
        }),"diagnostic worker launched");
        await(entered,"diagnostic entered");
        check(lease.workerState()!=null && lease.workerState()!=Thread.State.NEW &&
                lease.workerState()!=Thread.State.TERMINATED,"running diagnostic");
        check(!gate.startDiagnostic(lease,l -> {throw new AssertionError("duplicate work");}),"single launch");
        check(gate.reapDiagnostic(lease)==VideoSession.Gate.DiagnosticRelease.PENDING,"cannot reap running worker");
        check(requests.acceptedStart() && lease.cancelled(),"receipt revocation precedes any Surface");
        Fake b=new Fake("diagB",VideoSession.HEVC,"",events);
        Fake c=new Fake("diagC",VideoSession.AVC,"",events);
        Fake d=new Fake("diagD",VideoSession.AVC,"",events);
        gate.start(b);gate.start(c);gate.stop(b);
        check(b.stopped() && b.opens==0 && c.opens==0 && c.receiving.getCount()==1,"only newest queued, no overlap");
        gate.stop(c); // pending production Stop must remove the unlaunched generation
        gate.start(d);
        check(c.stopped() && c.opens==0 && d.opens==0 && d.receiving.getCount()==1,"stopped pending generation stays retired");
        check(gate.cancelDiagnostic(lease) && gate.reapDiagnostic(lease)==VideoSession.Gate.DiagnosticRelease.PENDING,
                "cancel cannot physically release a running worker");
        check(!lease.awaitWorkerTermination(1),"bounded off-main wait cannot certify a live worker");
        retire.countDown();
        check(lease.awaitWorkerTermination(3000) && lease.workerState()==Thread.State.TERMINATED,"actual worker termination");
        check(d.opens==0 && d.receiving.getCount()==1,"terminal worker does not self-release reservation");
        check(gate.reapDiagnostic(lease)==VideoSession.Gate.DiagnosticRelease.RETIRED,"confirmed reap releases reservation");
        await(d.created,"latest production launches");
        check(d.opens==1 && events.indexOf("diagD:open:video/avc")>events.indexOf("diagnostic:released"),
                "native retirement precedes newest production");
        check(gate.reapDiagnostic(lease)==VideoSession.Gate.DiagnosticRelease.STALE &&
                !gate.cancelDiagnostic(lease),"stale lease cannot change active production");
        gate.stop(d);
        await(d.closed,"production closed");

        // Explicit Cancel, not a Start, also keeps the slot reserved until
        // actual worker completion. A stale token cannot affect the next run.
        VideoSession.Gate cancelGate=new VideoSession.Gate();
        VideoSession.Requests.LocalStopReceipt newReceipt=confirmedLocalStop(requests,200);
        VideoSession.Gate.DiagnosticLease cancelled=cancelGate.tryReserveDiagnostic(requests,newReceipt);
        CountDownLatch running=new CountDownLatch(1),done=new CountDownLatch(1);
        check(cancelled!=null && cancelGate.startDiagnostic(cancelled,own -> {
            running.countDown();
            try { await(done,"cancelled worker"); } catch (InterruptedException failure) { return false; }
            return own.cancelled();
        }),"manual cancel fixture");
        await(running,"cancel worker entered");
        check(cancelGate.cancelDiagnostic(cancelled) && cancelGate.tryReserveDiagnostic(requests,newReceipt)==null,
                "manual Cancel retains slot");
        done.countDown();
        check(cancelled.awaitWorkerTermination(3000) &&
                cancelGate.reapDiagnostic(cancelled)==VideoSession.Gate.DiagnosticRelease.RETIRED,"cancelled worker retired");
        VideoSession.Gate.DiagnosticLease replacement=cancelGate.tryReserveDiagnostic(requests,newReceipt);
        check(replacement!=null && !cancelGate.cancelDiagnostic(cancelled) &&
                cancelGate.reapDiagnostic(cancelled)==VideoSession.Gate.DiagnosticRelease.STALE &&
                !replacement.cancelled(),"old token cannot cancel new run");
        check(cancelGate.cancelDiagnostic(replacement),"replacement cleanup");
    }

    private static void diagnosticUncertainRetirement(boolean throwsFailure) throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();
        VideoSession.Requests requests=new VideoSession.Requests();
        VideoSession.Requests.LocalStopReceipt receipt=confirmedLocalStop(requests,100);
        VideoSession.Gate.DiagnosticLease lease=gate.tryReserveDiagnostic(requests,receipt);
        CountDownLatch entered=new CountDownLatch(1),finish=new CountDownLatch(1);
        check(lease!=null && gate.startDiagnostic(lease,own -> {
            entered.countDown();
            try { await(finish,"uncertain retirement"); } catch (InterruptedException failure) { return false; }
            if (throwsFailure) throw new IllegalStateException("synthetic cleanup failure");
            return false; // no affirmative native cleanup receipt
        }),"uncertain diagnostic");
        await(entered,"worker entered");
        Fake pending=new Fake("diagUncertain",VideoSession.AVC,"",log());
        gate.start(pending);
        check(lease.cancelled() && gate.reapDiagnostic(lease)==VideoSession.Gate.DiagnosticRelease.PENDING &&
                pending.opens==0,"uncertain still running");
        finish.countDown();
        check(lease.awaitWorkerTermination(3000),"failed worker actually ended");
        check(gate.reapDiagnostic(lease)==VideoSession.Gate.DiagnosticRelease.QUARANTINED &&
                gate.isQuarantined() && pending.stopped() && pending.opens==0,"uncertain cleanup quarantines");
        Fake after=new Fake("afterDiagUncertain",VideoSession.AVC,"",log());
        gate.start(after);
        check(after.stopped() && after.opens==0 && gate.tryReserveDiagnostic(requests,receipt)==null,"quarantine permanent");
    }

    private static void brightness() {
        VideoSession.Brightness state = new VideoSession.Brightness();
        VideoSession.Brightness.Mode system = VideoSession.Brightness.Mode.SYSTEM;
        VideoSession.Brightness.Mode video = VideoSession.Brightness.Mode.VIDEO;
        VideoSession.Brightness.Mode dim = VideoSession.Brightness.Mode.DIM;
        check(state.desired(true, false) == system && state.needsApply(system), "idle window override");
        state.applied(system);

        // A touch sees incoming video before the first HUD tick. The peer can
        // disappear immediately after that write, and the next tick must restore.
        state.setDimmed(false);
        check(state.desired(true, true) == video && state.needsApply(video), "touch before video tick");
        state.applied(video);
        check(state.desired(true, false) == system && state.needsApply(system), "stop after early touch");
        // Failed Window operation is not recorded as applied.
        check(state.needsApply(system), "failed restore must retry");
        state.applied(system);
        check(!state.needsApply(system), "no repeated window writes");

        state.setDimmed(true);
        check(state.desired(true, false) == dim && state.needsApply(dim), "idle stillness dim");
        state.applied(dim);
        check(state.desired(true, true) == dim && !state.needsApply(dim), "new peer cannot cancel stillness dim");
        state.setDimmed(false);
        check(state.desired(true, true) == video && state.needsApply(video), "touch or motion undims video");
        state.applied(video);
        check(state.desired(false, true) == system && state.needsApply(system), "paused activity releases override");
        state.applied(system);
        check(state.desired(true, true) == video && state.needsApply(video), "resumed active peer reapplies override");
        state.applied(video);
        state.setDimmed(true);
        state.applied(dim);
        check(state.desired(true, false) == dim, "stop while intentionally dimmed");
        state.setDimmed(false);
        check(state.desired(true, false) == system && state.needsApply(system), "undim idle restores system");
    }

    private static void keepScreenAwake() {
        for (int mask = 0; mask < 16; ++mask) {
            boolean visible = (mask & 1) != 0, wanted = (mask & 2) != 0;
            boolean tracking = (mask & 4) != 0, decoded = (mask & 8) != 0;
            check(VideoSession.keepScreenAwake(visible, wanted, tracking, decoded)
                    == (mask == 7 || mask == 11 || mask == 15), "keep-awake state " + mask);
        }
        VideoSession.Requests requests = new VideoSession.Requests();
        requests.restore(true);
        check(!VideoSession.keepScreenAwake(true, requests.wanted(), false, false), "idle listener may sleep");
        check(VideoSession.keepScreenAwake(true, requests.wanted(), true, false), "tracking without output");
        long stop = requests.manualStop(1000);
        check(!VideoSession.keepScreenAwake(true, requests.wanted(), true, true), "pending Stop vetoes stale activity");
        check(requests.expireStop(1000 + VideoSession.Requests.STOP_TIMEOUT_MS), "expired Stop");
        check(!VideoSession.keepScreenAwake(true, requests.wanted(), true, true), "failed Stop remains vetoed");
        requests.stopHandled(stop);
        check(requests.acceptedStart(), "user can explicitly restart");
        check(VideoSession.keepScreenAwake(true, requests.wanted(), false, true), "video-only restart");
        check(!VideoSession.keepScreenAwake(false, requests.wanted(), true, true), "paused/retired owner may sleep");
        check(!VideoSession.keepScreenAwake(true, requests.wanted(), false, false), "EOF/stale output may sleep");
    }

    private static void peerIdleBarrierAfterActualEof() throws Exception {
        VideoSession.PeerIdleBarrier idle=new VideoSession.PeerIdleBarrier();
        check(idle.observed(false)==VideoSession.PeerIdleState.UNKNOWN,"unbound listener not ready");
        idle.listenerReady();
        check(idle.observed(false)==VideoSession.PeerIdleState.IDLE,"bound idle listener");
        VideoSession.Gate gate=new VideoSession.Gate();
        Fake worker=new Fake("idle",VideoSession.AVC,"release",log());
        gate.start(worker);
        await(worker.receiving,"owned receiver");
        idle.accepted();
        await(worker.send(VideoSession.CONNECT).done,"peer connected");
        Chunk eof=worker.send(VideoSession.EOF);
        await(worker.held,"old decoder close stalled");
        check(idle.observed(false)==VideoSession.PeerIdleState.BUSY,"socket EOF not decoder retirement");
        worker.resume.countDown();
        await(eof.done,"old codec retired and EOF drained");
        idle.retired(true,true);
        check(idle.observed(false)==VideoSession.PeerIdleState.IDLE,"confirmed EOF barrier");
        idle.accepted();
        idle.retired(false,true);
        check(idle.observed(false)==VideoSession.PeerIdleState.UNKNOWN,"uncertain EOF cannot publish idle");
        idle.retired(true,false);
        check(idle.observed(false)==VideoSession.PeerIdleState.UNKNOWN,"closed listener cannot publish idle");
        idle.listenerReady();
        check(idle.observed(true)==VideoSession.PeerIdleState.UNKNOWN,"stopped owner revokes idle");
        idle.unavailable();
        check(idle.observed(false)==VideoSession.PeerIdleState.UNKNOWN,"listener retired");
        gate.stop(worker);
        await(worker.rxExit,"retired receiver");
    }

    private static void lifecycleVideoStartScope() {
        for(int bits=0;bits<64;bits++){
            boolean current=(bits&1)!=0,resumed=(bits&2)!=0,interactive=(bits&4)!=0;
            boolean wanted=(bits&8)!=0,surface=(bits&16)!=0,running=(bits&32)!=0;
            check(VideoSession.mayStartVideo(current,resumed,interactive,wanted,surface,running)==(bits==31),
                    "exact lifecycle conjunction "+bits);
        }
        VideoSession.Requests requests=new VideoSession.Requests();
        requests.restore(true);
        check(!VideoSession.mayStartVideo(true,false,true,requests.wanted(),true,false),"paused owner cannot restart");
        check(!VideoSession.mayStartVideo(true,true,false,requests.wanted(),true,false),"retained surface while screen off cannot restart");
        check(VideoSession.mayStartVideo(true,true,true,requests.wanted(),true,false),"fresh resumed owner can listen");
        requests.manualStop(1000);
        check(!VideoSession.mayStartVideo(true,true,true,requests.wanted(),true,false),"screen-on cannot revive explicit Stop");
        check(!VideoSession.mayStartVideo(false,true,true,true,true,false),"foreign activity cannot start");
    }

    private static void autoRecenterTrackingEpoch() {
        VideoSession.AutoRecenter gate = new VideoSession.AutoRecenter();
        VideoSession.RecenterRequest request = new VideoSession.RecenterRequest();
        check(gate.eligible() == null && !gate.tryRequest(null, request), "inactive cannot auto-recenter");
        gate.start(100);
        VideoSession.AutoRecenter.Epoch first = gate.eligible();
        check(first != null, "active session is eligible");
        // Three connected peers with packets but zero decoded output must remain ineligible.
        for (long peer = 1; peer <= 3; peer++) {
            VideoSession.PeerOutput output = new VideoSession.PeerOutput(peer);
            for (long now = 100; now < 2300; now += 100)
                check(!output.recentAfter(peer, now, first.startedAt), "no decoded output");
        }
        VideoSession.PeerOutput decoded = new VideoSession.PeerOutput(4);
        decoded.submitted(100);
        check(!decoded.recentAfter(4, 101, first.startedAt), "pre-epoch/equal timestamp is not fresh");
        decoded.submitted(2310);
        check(decoded.recentAfter(4, 2311, first.startedAt), "first decoded output after tracking start");
        check(!decoded.recentAfter(5, 2311, first.startedAt), "stale peer cannot auto-recenter");
        // TCP peer and Surface recreation never start a tracking epoch.
        check(gate.eligible() == first, "peer/surface churn preserves epoch");
        check(gate.tryRequest(first, request), "first valid decoded output callback");
        check(gate.eligible() == null && !gate.tryRequest(first, request), "only one auto-recenter in lifetime");
        gate.stop();
        gate.start(3000);
        VideoSession.AutoRecenter.Epoch second = gate.eligible();
        check(second != null && second != first && !gate.tryRequest(first, request), "old queued callback rejected");
        gate.manualRequest(request);
        check(gate.eligible() == null && !gate.tryRequest(second, request), "manual wins over queued callback");
        gate.stop();
        gate.manualRequest(request);
        gate.start(6000);
        VideoSession.AutoRecenter.Epoch third = gate.eligible();
        check(third != null && gate.tryRequest(third, request), "manual while idle does not consume new session");
        gate.stop();
        check(!gate.tryRequest(third, request), "stopped session rejected");

        gate.start(9000);
        VideoSession.AutoRecenter.Epoch beforeRetarget = gate.eligible();
        gate.suppress();
        check(gate.eligible() == null && !gate.tryRequest(beforeRetarget, request),
                "real retarget forbids old or new socket from auto-recentering this tracking lifetime");
        gate.stop();
        gate.start(10000);
        VideoSession.AutoRecenter.Epoch timed = gate.eligible();
        VideoSession.AutoRecenter.Delay delay = new VideoSession.AutoRecenter.Delay();
        Object workerA = new Object(), workerB = new Object();
        // 120 -> 60 -> 120: each reconnect resets immediately, not after
        // expiration of a queued callback for the previous peer.
        check(!delay.ready(timed, workerA, 10, true, 10100), "first peer starts wait");
        for (long now = 10200; now <= 11000; now += 100)
            check(!delay.ready(timed, workerA, 10, true, now), "first wait");
        check(!delay.ready(timed, workerA, 11, true, 11100), "peer changed before old deadline");
        for (long now = 11200; now <= 11700; now += 100)
            check(!delay.ready(timed, workerA, 11, true, now), "second wait");
        check(!delay.ready(timed, workerA, 12, true, 11800), "second reconnect starts its own wait");
        for (long now = 11900; now < 13300; now += 100)
            check(!delay.ready(timed, workerA, 12, true, now), "full new wait");
        check(delay.ready(timed, workerA, 12, true, 13300), "new peer ready at its own deadline");

        delay.clear();
        check(!delay.ready(timed, workerA, 12, true, 14000), "new observation");
        check(!delay.ready(timed, workerA, 12, false, 14100), "stale frame resets");
        check(!delay.ready(timed, workerA, 12, true, 14200), "fresh after gap restarts");
        check(!delay.ready(timed, workerB, 12, true, 14300), "surface worker changed even with equal peer number");
        check(!delay.ready(timed, workerB, 12, true, 16000), "main looper gap does not count as stable wait");
        for (long now = 16100; now < 17500; now += 100)
            check(!delay.ready(timed, workerB, 12, true, now), "fresh stable window after gap");
        check(delay.ready(timed, workerB, 12, true, 17500), "surface worker ready after full wait");
        gate.manualRequest(request); // includes intentional portrait/landscape orientation reset.
        check(!delay.ready(gate.eligible(), workerB, 12, true, 17600) &&
                !gate.tryRequest(timed, request), "manual/orientation reset wins while waiting");
    }

    private static void companionRoleIsolation() throws Exception {
        VideoSession.Gate gate=new VideoSession.Gate();Object role=new Object();List<String> events=Collections.synchronizedList(new ArrayList<String>());
        check(gate.isIdleForCompanion()&&CompanionRole.reserve(role,true),"companion reserves only an idle role");
        try{
            Fake denied=new Fake("companion-denied",VideoSession.AVC,null,events);
            gate.start(denied);check(denied.stopped()&&gate.isIdleForCompanion()&&denied.receiving.getCount()==1,"companion cannot open decoder");
        }finally{CompanionRole.release(role);}
        Fake live=new Fake("primary-after-companion",VideoSession.AVC,null,events);gate.start(live);await(live.receiving,"ordinary primary still starts after companion release");
        check(!gate.isIdleForCompanion()&&!CompanionRole.reserve(role,gate.isIdleForCompanion()),"active decoder cannot be claimed as companion");
        gate.stop(live);await(live.rxExit,"ordinary receiver exit");
    }
    public static void main(String[] args) throws Exception {
        AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread.UncaughtExceptionHandler previous = Thread.getDefaultUncaughtExceptionHandler();
        Thread.setDefaultUncaughtExceptionHandler((thread, thrown) -> failure.compareAndSet(null, thrown));
        Thread suite = new Thread(() -> {
            try {
                polling();
                requests();
                companionRoleIsolation();
                diagnosticStopReceipts();
                diagnosticReservation();
                diagnosticPreemption();
                diagnosticUncertainRetirement(false);
                diagnosticUncertainRetirement(true);
                preferenceAndOutput();
                outputNoticeLease();
                outputNoticePolicy();
                stillnessDimmer();
                recenterRequests();
                autoRecenterTrackingEpoch();
                brightness();
                keepScreenAwake();
                lifecycleVideoStartScope();
                peerIdleBarrierAfterActualEof();
                playback();
                doubleBuffer(false);
                doubleBuffer(true);
                firstPeerProfileChange();
                connectRefreshesPreferredMime();
                boundedStartupInput();
                boundedDirectNalQueue();
                boundedCompleteAuInput();
                transientRecovery();
                directTransientRecovery(false);
                directTransientRecovery(true);
                fatalDirectDecoderError();
                directLossRetiresPeer();
                acceptedSocketRetirement();
                peerConnectedHook();
                reconnect();
                configureBackoff();
                surfaceLostAtConfigure();
                for(String mode:Arrays.asList("receiverFactory","receiverFactoryNull","codecFactoryFatal","codecFactoryNull",
                        "receiverStart","receiverStartedThenThrows")) unstartedWorkerLaunchFailure(mode);
                partiallyStartedLaunchFailure(false,false);
                partiallyStartedLaunchFailure(true,false);
                partiallyStartedLaunchFailure(true,true);
                cancelledBeforeReceiverEntry(false);
                cancelledBeforeReceiverEntry(true);
                launchFailureInterruptRejected();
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
        System.out.println("Video session: tracking button, brightness, playback, configure backoff, startup failure retirement, six blocked lifecycle phases and quarantine passed");
    }
}
