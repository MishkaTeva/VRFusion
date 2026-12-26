package com.vrfusion.tracker;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.EOFException;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.util.concurrent.Semaphore;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.BooleanSupplier;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.Socket;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.AbstractExecutorService;
import java.util.Collections;
import java.util.HashSet;
import java.util.concurrent.atomic.AtomicBoolean;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

public final class TcpCommandLineTest {
    private static void equal(Object expected, Object actual) {
        if (!java.util.Objects.equals(expected, actual))
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    private static String read(byte[] bytes) throws IOException {
        return TcpCommandLine.read(new ByteArrayInputStream(bytes), timeout -> {}, () -> 100L, 2100L);
    }

    private static String read(String s) throws IOException {
        return read(s.getBytes(StandardCharsets.UTF_8));
    }

    private interface Checked {
        void run() throws IOException;
    }

    private static void rejects(Class<? extends IOException> type, Checked action) throws IOException {
        try { action.run(); }
        catch (IOException expected) {
            if (!type.isInstance(expected)) throw new AssertionError(expected);
            return;
        }
        throw new AssertionError("Expected " + type.getSimpleName());
    }

    /** One read advances an injected monotonic clock; supports fragmented UTF-8/line endings. */
    private static final class Fragments extends InputStream {
        final long[] now;
        final byte[][] chunks;
        final long advance;
        int reads;
        Fragments(long[] now, long advance, byte[][] chunks) {
            this.now = now; this.advance = advance; this.chunks = chunks;
        }
        @Override public int read() { throw new AssertionError("unexpected one-byte read"); }
        @Override public int read(byte[] bytes, int offset, int length) {
            now[0] += advance;
            if (reads == chunks.length) return -1;
            byte[] chunk = chunks[reads++];
            if (chunk.length > length) throw new AssertionError("test chunk too large");
            System.arraycopy(chunk, 0, bytes, offset, chunk.length);
            return chunk.length;
        }
    }

    private static void writeAndPool() throws Exception {
        ScheduledThreadPoolExecutor deadlines=TcpCommandLine.writeDeadlines();
        ThreadPoolExecutor pool=TcpCommandLine.clientExecutor(8);
        CountDownLatch blocked=new CountDownLatch(1),closed=new CountDownLatch(1);
        AtomicBoolean closeCalled=new AtomicBoolean();
        Socket fake=new Socket(){
            @Override public OutputStream getOutputStream(){return new OutputStream(){
                @Override public void write(int value)throws IOException{
                    blocked.countDown();
                    try{if(!closed.await(2,TimeUnit.SECONDS))throw new AssertionError("write cutoff not delivered");}
                    catch(InterruptedException e){Thread.currentThread().interrupt();throw new IOException(e);}
                    throw new IOException("closed exact socket");
                }
            };}
            @Override public void close(){closeCalled.set(true);closed.countDown();}
        };
        CountDownLatch release=new CountDownLatch(1),started=new CountDownLatch(8);
        try{
            long before=System.nanoTime();
            rejects(IOException.class,()->TcpCommandLine.write(fake,"STAT:fixture\n",deadlines,80));
            equal(true,closeCalled.get());equal(0L,blocked.getCount());
            if(TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-before)>=1500)throw new AssertionError("blocking write too long");
            java.io.ByteArrayOutputStream bytes=new java.io.ByteArrayOutputStream();
            AtomicBoolean closedGood=new AtomicBoolean();
            TcpCommandLine.write(new Socket(){@Override public OutputStream getOutputStream(){return bytes;} @Override public void close(){closedGood.set(true);}},"PC_SESSION:OWNED\n",deadlines,1000);
            equal("PC_SESSION:OWNED\n",bytes.toString("UTF-8"));equal(false,closedGood.get());equal(0,deadlines.getQueue().size());
            for(int i=0;i<8;i++)pool.execute(()->{started.countDown();try{release.await();}catch(InterruptedException e){Thread.currentThread().interrupt();}});
            if(!started.await(2,TimeUnit.SECONDS))throw new AssertionError("head-of-line queue blocked independent command workers");
            equal(0,pool.getQueue().size());
            try{pool.execute(()->{});throw new AssertionError("accepted over-capacity worker");}catch(RejectedExecutionException expected){}
        }finally{release.countDown();pool.shutdownNow();deadlines.shutdownNow();}
        equal(true,TcpCommandLine.isLeaseCommand("pc_renew fixture"));
        equal(true,TcpCommandLine.isLeaseCommand("Pc_StOp fixture"));
        equal(true,TcpCommandLine.isLeaseCommand("PC_RENEWAL malformed"));
        equal(true,TcpCommandLine.isLeaseCommand("cmd: pc_renew fixture"));
        equal(true,TcpCommandLine.isLeaseCommand("CMD:PC_STOP fixture"));
        equal(true,TcpCommandLine.isLeaseCommand("CMD:CMD:CMD:PC_RENEW fixture"));
        equal(true,TcpCommandLine.isLeaseCommand("cmd: \tCMD: cMd: Pc_StOp fixture"));
        equal(false,TcpCommandLine.isLeaseCommand("CMD:CMD:CMD:GET_STAT"));
        equal(false,TcpCommandLine.isLeaseCommand("CMD: GET_STAT"));
        equal(false,TcpCommandLine.isLeaseCommand("GET_STAT"));
    }

    private static void routingAndPeerEpoch() {
        equal("PC_STOP fixture",TcpCommandLine.commandBody(" CMD:PC_STOP fixture "));
        equal(true,TcpCommandLine.routesLease("PC_STOP fixture"));
        equal(true,TcpCommandLine.terminalStop("PC_STOP fixture"));
        equal(true,TcpCommandLine.routesLease("PC_RENEW fixture"));
        equal(false,TcpCommandLine.terminalStop("PC_RENEW fixture"));
        for(String invalid:Arrays.asList("CMD:CMD:PC_STOP fixture","cmd:PC_STOP fixture","pc_stop fixture")) {
            String cmd=TcpCommandLine.commandBody(invalid);
            equal(true,TcpCommandLine.isLeaseCommand(cmd)); // redact the entire reserved family
            equal(false,TcpCommandLine.routesLease(cmd)); // never normalize it into a valid command
            equal(false,TcpCommandLine.terminalStop(cmd));
            equal(false,TcpCommandLine.routesRemote(cmd));
        }
        equal(false,TcpCommandLine.routesRemote(TcpCommandLine.commandBody("CMD:CMD:GET_STAT")));
        equal(false,TcpCommandLine.routesRemote(TcpCommandLine.commandBody("CMD:GET_STAT")));
        equal(true,TcpCommandLine.routesRemote(TcpCommandLine.commandBody("CMD:SCALE 1.25")));
        TcpCommandLine.PeerEpoch epoch=new TcpCommandLine.PeerEpoch();
        equal(null,epoch.bind("addressA"));
        epoch.select("addressA");
        BooleanSupplier first=epoch.bind("addressA");
        equal(true,first.getAsBoolean());
        epoch.select("addressA");
        equal(true,first.getAsBoolean()); // an equal retry retains the same connection
        epoch.select("addressB");
        equal(false,first.getAsBoolean());
        equal(null,epoch.bind("addressA"));
        epoch.select("addressA");
        equal(false,first.getAsBoolean()); // A -> B -> A cannot resurrect the old binding
        BooleanSupplier second=epoch.bind("addressA");
        equal(true,second.getAsBoolean());
        epoch.select(null);
        epoch.select("addressA");
        equal(false,second.getAsBoolean()); // a stop/restart is also a new generation
    }

    private static void finalAckGrace() throws IOException {
        List<Long> timeouts=new ArrayList<>();
        ScheduledThreadPoolExecutor deadlines=new ScheduledThreadPoolExecutor(1) {
            @Override public ScheduledFuture<?> schedule(Runnable command,long delay,TimeUnit unit) {
                timeouts.add(unit.toMillis(delay));
                return super.schedule(command,delay,unit);
            }
        };
        Semaphore slots=TcpCommandLine.persistentSlots();
        try {
            for(TcpCommandLine.Reply finalReply:Arrays.asList(
                    new TcpCommandLine.Reply("PC_SESSION:STOPPED\n",true),
                    new TcpCommandLine.Reply("PC_SESSION:PENDING\n",true),
                    new TcpCommandLine.Reply("PC_SESSION:STOPPED\n",false))) {
                AtomicLong clock=new AtomicLong(100);
                AtomicInteger calls=new AtomicInteger();
                timeouts.clear();
                MemorySocket stream=new MemorySocket("HELLO_V2\nPC_STOP fixture\nGET_STAT\n");
                TcpCommandLine.serve(stream,deadlines,clock::get,2100L,slots,()->true,()->()->true,
                        line->{
                            equal("PC_STOP fixture",line);
                            calls.incrementAndGet();
                            clock.set(101+TcpCommandLine.SESSION_MS); // deadline crossed during dispatch
                            return finalReply;
                        });
                equal(1,calls.get());
                if(finalReply.terminal&&finalReply.text.equals("PC_SESSION:STOPPED\n")) {
                    equal("KEEPALIVE\nPC_SESSION:STOPPED\n",stream.response());
                    equal(Arrays.asList(TcpCommandLine.WRITE_TIMEOUT_MS,TcpCommandLine.STOP_ACK_GRACE_MS),timeouts);
                } else {
                    equal("KEEPALIVE\n",stream.response());
                    equal(Arrays.asList(TcpCommandLine.WRITE_TIMEOUT_MS),timeouts);
                }
                equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
            }
        } finally {deadlines.shutdownNow();}
    }

    private static void retirementAndRejectedWrite() throws Exception {
        CountDownLatch waiting=new CountDownLatch(1),allowExit=new CountDownLatch(1);
        AtomicBoolean stopping=new AtomicBoolean(),forced=new AtomicBoolean(),closed=new AtomicBoolean();
        AtomicReference<Throwable> failure=new AtomicReference<>();
        Thread caller=Thread.currentThread();
        AbstractExecutorService pool=new AbstractExecutorService() {
            @Override public void shutdown(){stopping.set(true);}
            @Override public List<Runnable> shutdownNow(){forced.set(true);return Collections.emptyList();}
            @Override public boolean isShutdown(){return stopping.get();}
            @Override public boolean isTerminated(){return forced.get();}
            @Override public void execute(Runnable ignored){throw new AssertionError();}
            @Override public boolean awaitTermination(long delay,TimeUnit unit)throws InterruptedException{
                try {
                    equal(false,Thread.currentThread()==caller);
                    equal(TcpCommandLine.STOP_ACK_GRACE_MS,unit.toMillis(delay));
                }catch(Throwable bad){failure.set(bad);}
                waiting.countDown();
                if(!allowExit.await(3,TimeUnit.SECONDS))failure.set(new AssertionError("test wait not released"));
                return false; // model a handler that did not exit within its grace
            }
        };
        Socket finalSocket=new Socket(){
            @Override public void close(){closed.set(true);}
        };
        ScheduledThreadPoolExecutor deadlines=TcpCommandLine.writeDeadlines();
        Thread retire=TcpCommandLine.retireClients(pool,deadlines,new HashSet<>(Arrays.asList(finalSocket)));
        try {
            if(!waiting.await(3,TimeUnit.SECONDS))throw new AssertionError("no off-thread retirement");
            equal(true,stopping.get());
            equal(false,closed.get()); // permit the final ACK before forced close
            equal(false,deadlines.isShutdown());
        }finally{allowExit.countDown();}
        retire.join(3000);
        equal(false,retire.isAlive());
        equal(true,closed.get());
        equal(true,forced.get());
        equal(true,deadlines.isShutdown());
        if(failure.get()!=null)throw new AssertionError(failure.get());
        AtomicBoolean closedOnRejection=new AtomicBoolean();
        Socket noCutoff=new Socket(){
            @Override public OutputStream getOutputStream(){throw new AssertionError("unbounded write begun");}
            @Override public void close(){closedOnRejection.set(true);}
        };
        rejects(IOException.class,()->TcpCommandLine.write(noCutoff,"STAT:fixture\n",deadlines,500));
        equal(true,closedOnRejection.get());
    }

    /** Deterministic production transport limits with an in-memory socket. */
    private static final class MemorySocket extends Socket {
        final ByteArrayOutputStream output=new ByteArrayOutputStream();
        final InputStream input;
        MemorySocket(String commands){input=new ByteArrayInputStream(commands.getBytes(StandardCharsets.UTF_8));}
        @Override public InputStream getInputStream(){return input;}
        @Override public OutputStream getOutputStream(){return output;}
        @Override public void setSoTimeout(int timeout){}
        String response(){return new String(output.toByteArray(),StandardCharsets.UTF_8);}
    }
    private static long nowMs(){return TimeUnit.NANOSECONDS.toMillis(System.nanoTime());}
    private static void send(Socket socket,String line)throws IOException{
        socket.getOutputStream().write(line.getBytes(StandardCharsets.UTF_8));socket.getOutputStream().flush();
    }
    private static BufferedReader replies(Socket socket)throws IOException{
        return new BufferedReader(new InputStreamReader(socket.getInputStream(),StandardCharsets.UTF_8));
    }
    private static void await(BooleanSupplier predicate,String failure)throws InterruptedException{
        long end=nowMs()+3000;
        while(!predicate.getAsBoolean()&&nowMs()<end)Thread.sleep(5);
        if(!predicate.getAsBoolean())throw new AssertionError(failure);
    }
    private static void persistentLimits()throws Exception{
        ScheduledThreadPoolExecutor deadlines=TcpCommandLine.writeDeadlines();
        Semaphore slots=TcpCommandLine.persistentSlots();
        try{
            AtomicInteger calls=new AtomicInteger();
            StringBuilder commands=new StringBuilder("HELLO_V2\n");
            for(int i=0;i<TcpCommandLine.MAX_SESSION_COMMANDS+2;i++)commands.append("GET_STAT\n");
            MemorySocket capped=new MemorySocket(commands.toString());
            TcpCommandLine.serve(capped,deadlines,()->100L,2100L,slots,()->true,()->()->true,
                    line->{calls.incrementAndGet();return new TcpCommandLine.Reply("STAT:test\n",false);});
            equal(TcpCommandLine.MAX_SESSION_COMMANDS,calls.get());
            equal(TcpCommandLine.MAX_SESSION_COMMANDS+1,capped.response().split("\n").length);
            equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
            AtomicLong clock=new AtomicLong(100);calls.set(0);
            MemorySocket aging=new MemorySocket(commands.toString());
            TcpCommandLine.serve(aging,deadlines,clock::get,2100L,slots,()->true,()->()->true,
                    line->{calls.incrementAndGet();clock.addAndGet(7000L);return new TcpCommandLine.Reply("STAT:test\n",false);});
            equal(5,calls.get());equal(5,aging.response().split("\n").length); // fifth begins in time but its reply misses the cap
            equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
            calls.set(0);
            MemorySocket incomplete=new MemorySocket("HELLO_V2\nPC_STOP fixture");
            rejects(EOFException.class,()->TcpCommandLine.serve(incomplete,deadlines,()->100L,2100L,slots,()->true,()->()->true,
                    line->{calls.incrementAndGet();return new TcpCommandLine.Reply("STOPPED\n",true);}));
            equal(0,calls.get());equal("KEEPALIVE\n",incomplete.response());equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
            MemorySocket denied=new MemorySocket("HELLO_V2\nGET_STAT\n");
            TcpCommandLine.serve(denied,deadlines,()->100L,2100L,slots,()->true,()->()->false,
                    line->{calls.incrementAndGet();return new TcpCommandLine.Reply("STAT:test\n",false);});
            equal(0,calls.get());equal("HELLO_V2:UNAVAILABLE\n",denied.response());
            MemorySocket legacy=new MemorySocket("GET_STAT\nPC_STOP fixture\n");
            TcpCommandLine.serve(legacy,deadlines,()->100L,2100L,slots,()->true,()->()->true,
                    line->{calls.incrementAndGet();equal("GET_STAT",line);return new TcpCommandLine.Reply("STAT:test\n",false);});
            equal(1,calls.get());equal("STAT:test\n",legacy.response());
            for(String nearMiss:Arrays.asList(" HELLO_V2","HELLO_V2 ","\tHELLO_V2","HELLO_V2\t","CMD:HELLO_V2")){
                calls.set(0);
                MemorySocket single=new MemorySocket(nearMiss+"\nGET_STAT\n");
                TcpCommandLine.serve(single,deadlines,()->100L,2100L,slots,()->true,()->()->true,
                        line->{calls.incrementAndGet();equal(nearMiss,line);return new TcpCommandLine.Reply("LEGACY\n",false);});
                equal(1,calls.get());equal("LEGACY\n",single.response());
            }
            calls.set(0);
            MemorySocket exact=new MemorySocket("HELLO_V2\r\nKEEPALIVE\r\n KEEPALIVE\nKEEPALIVE \n");
            TcpCommandLine.serve(exact,deadlines,()->100L,2100L,slots,()->true,()->()->true,
                    line->{calls.incrementAndGet();return new TcpCommandLine.Reply("LEGACY\n",false);});
            equal(2,calls.get());equal("KEEPALIVE\nKEEPALIVE\nLEGACY\nLEGACY\n",exact.response());
            equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
            List<Integer> retired=new ArrayList<>();
            TcpCommandLine.StopCompletion early=new TcpCommandLine.StopCompletion(retired::add);
            early.stopped(12);equal(0,retired.size());early.finished();early.finished();early.stopped(13);
            equal(Arrays.asList(12),retired);
            TcpCommandLine.StopCompletion late=new TcpCommandLine.StopCompletion(retired::add);
            late.finished();late.stopped(14);late.finished();late.stopped(15);
            equal(Arrays.asList(12,14),retired);
            new TcpCommandLine.StopCompletion(retired::add).finished();equal(Arrays.asList(12,14),retired);
        }finally{deadlines.shutdownNow();}
    }

    /** Real isolated localhost sockets exercising exactly the production serve loop.
     * Dispatch is a harmless test reply, not Android or actual device control. */
    private static void persistentLoopback()throws Exception{
        InetAddress loopback=InetAddress.getByAddress(new byte[]{127,0,0,1});
        ScheduledThreadPoolExecutor deadlines=TcpCommandLine.writeDeadlines();
        ThreadPoolExecutor workers=TcpCommandLine.clientExecutor(8);
        Semaphore slots=TcpCommandLine.persistentSlots();
        AtomicBoolean running=new AtomicBoolean(true),peer=new AtomicBoolean(true);
        AtomicInteger stops=new AtomicInteger(),stats=new AtomicInteger();
        AtomicReference<Throwable> failure=new AtomicReference<>();
        java.util.Set<Socket> clients=java.util.Collections.newSetFromMap(new java.util.concurrent.ConcurrentHashMap<Socket,Boolean>());
        try(ServerSocket server=new ServerSocket(0,8,loopback)){
            Thread accept=new Thread(()->{
                while(running.get())try{
                    Socket client=server.accept();clients.add(client);
                    try{workers.execute(()->{
                        try(Socket active=client){TcpCommandLine.serve(active,deadlines,TcpCommandLineTest::nowMs,nowMs()+2000,slots,running::get,()->peer::get,
                                line->{if(line.trim().startsWith("PC_STOP")){stops.incrementAndGet();return new TcpCommandLine.Reply("PC_SESSION:STOPPED\n",true);}stats.incrementAndGet();return new TcpCommandLine.Reply("STAT:fixture\n",false);});}
                        catch(IOException expected){}catch(Throwable unexpected){failure.compareAndSet(null,unexpected);}
                        finally{clients.remove(client);}
                    });}catch(RejectedExecutionException full){clients.remove(client);client.close();}
                }catch(IOException ended){if(running.get())failure.compareAndSet(null,ended);break;}
            },"fixture-local-accept");
            accept.setDaemon(true);accept.start();
            try{
                try(Socket legacy=new Socket(loopback,server.getLocalPort())){
                    legacy.setSoTimeout(5000);send(legacy,"GET_STAT");legacy.shutdownOutput();
                    BufferedReader r=replies(legacy);equal("STAT:fixture",r.readLine());equal(null,r.readLine());
                }
                try(Socket first=new Socket(loopback,server.getLocalPort());Socket second=new Socket(loopback,server.getLocalPort())){
                    first.setSoTimeout(5000);second.setSoTimeout(5000);
                    BufferedReader a=replies(first),b=replies(second);
                    send(first,"HELLO_V2\r");send(first,"\nGET_STAT\nKEEPALIVE\n");
                    equal("KEEPALIVE",a.readLine());equal("STAT:fixture",a.readLine());equal("KEEPALIVE",a.readLine());
                    send(second,"HELLO_V2\n");equal("KEEPALIVE",b.readLine());equal(0,slots.availablePermits());
                    try(Socket busy=new Socket(loopback,server.getLocalPort())){
                        busy.setSoTimeout(5000);send(busy,"HELLO_V2\n");BufferedReader r=replies(busy);
                        equal("HELLO_V2:UNAVAILABLE",r.readLine());equal(null,r.readLine());
                    }
                    try(Socket release=new Socket(loopback,server.getLocalPort())){
                        release.setSoTimeout(5000);send(release,"PC_STOP fixture\n");BufferedReader r=replies(release);
                        equal("PC_SESSION:STOPPED",r.readLine());equal(null,r.readLine());
                    }
                    equal(1,stops.get()); // persistent idle holders did not starve ordinary STOP
                    send(first,"PC_STOP fixture\nGET_STAT\n");equal("PC_SESSION:STOPPED",a.readLine());equal(null,a.readLine());
                    equal(2,stops.get());equal(2,stats.get()); // terminal STOP did not dispatch trailing command
                    peer.set(false);send(second,"GET_STAT\n");equal(null,b.readLine());equal(2,stats.get());
                }
                await(()->slots.availablePermits()==TcpCommandLine.MAX_PERSISTENT,"persistent slots not released after EOF/retarget");
                peer.set(true);
                try(Socket idle=new Socket(loopback,server.getLocalPort())){
                    idle.setSoTimeout(5000);send(idle,"HELLO_V2\n");BufferedReader r=replies(idle);
                    equal("KEEPALIVE",r.readLine());equal(null,r.readLine()); // actual 2s idle close
                }
                await(()->slots.availablePermits()==TcpCommandLine.MAX_PERSISTENT,"idle session permit leaked");
                if(failure.get()!=null)throw new AssertionError(failure.get());
            }finally{running.set(false);server.close();for(Socket client:clients)try{client.close();}catch(IOException ignored){}accept.join(3000);}
        }finally{workers.shutdownNow();deadlines.shutdownNow();workers.awaitTermination(3,TimeUnit.SECONDS);}
    }

    public static void main(String[] args) throws Exception {
        writeAndPool();
        persistentLimits();
        routingAndPeerEpoch();
        finalAckGrace();
        retirementAndRejectedWrite();
        persistentLoopback();
        equal(null, read(""));
        equal("", read("\n"));
        equal("CMD:GET_STAT", read("CMD:GET_STAT\r\nignored"));
        equal("PING", read("PING\n"));
        equal("PC_RENEW 0123456789abcdef0123456789abcdef", read("PC_RENEW 0123456789abcdef0123456789abcdef"));
        equal("CODEC HEVC", read("CODEC HEVC\r"));
        equal("SCALE 1.25", read("SCALE 1.25\nsecond command"));

        byte[] limit = new byte[TcpCommandLine.MAX_BYTES];
        Arrays.fill(limit, (byte) 'x');
        equal(TcpCommandLine.MAX_BYTES, read(limit).length());
        byte[] line = Arrays.copyOf(limit, limit.length + 1);
        line[limit.length] = '\n';
        equal(TcpCommandLine.MAX_BYTES, read(line).length());
        line[limit.length] = 'x';
        rejects(IOException.class, () -> read(line));

        long[] now = {100L};
        List<Integer> timeouts = new ArrayList<>();
        byte[] multibyte = "\u0410".getBytes(StandardCharsets.UTF_8);
        Fragments fragments = new Fragments(now, 100L,
                new byte[][]{{multibyte[0]}, {multibyte[1]}, {'\r'}, {'\n'}});
        equal("\u0410", TcpCommandLine.read(fragments, timeouts::add, () -> now[0], 500L));
        equal(Arrays.asList(400, 300, 200), timeouts);

        now[0] = 100L;
        Fragments queued = new Fragments(now, 0L, new byte[][]{{'P', '\n'}});
        rejects(SocketTimeoutException.class, () -> TcpCommandLine.read(queued, timeout -> {}, () -> now[0], 100L));
        equal(0, queued.reads); // deadline already exhausted in the queue

        now[0] = 100L;
        timeouts.clear();
        Fragments slow = new Fragments(now, 700L, new byte[][]{{'P'}, {'I'}, {'N', 'G', '\n'}});
        rejects(SocketTimeoutException.class, () -> TcpCommandLine.read(slow, timeouts::add, () -> now[0], 2100L));
        equal(Arrays.asList(2000, 1300, 600), timeouts);
        equal(3, slow.reads); // input arriving at or after the total deadline is not a request
        System.out.println("TCP command line: limits, final ACK grace, peer generation and bounded retirement passed");
    }
}
