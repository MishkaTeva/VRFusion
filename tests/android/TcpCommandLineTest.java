package com.vrfusion.tracker;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.EOFException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.util.concurrent.Semaphore;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.BooleanSupplier;
import java.util.function.Function;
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
        equal(true,TcpCommandLine.isLeaseCommand("pc_video_idle fixture"));
        equal(true,TcpCommandLine.isLeaseCommand("CMD:PC_VIDEO_IDLE malformed"));
        equal(true,TcpCommandLine.routesLease("PC_VIDEO_IDLE fixture"));
        equal(false,TcpCommandLine.routesLease("pc_video_idle fixture"));
        equal(false,TcpCommandLine.routesRemote("PC_VIDEO_IDLE fixture"));
        equal(false,TcpCommandLine.routesRemote("pc_video_idle fixture"));
        equal(false,TcpCommandLine.terminalStop("PC_VIDEO_IDLE fixture"));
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

    private static String datagram(String text){byte[] b=text.getBytes(StandardCharsets.UTF_8);return TcpCommandLine.decodeDatagram(b,0,b.length);}
    private static void datagramFraming(){
        equal("GET_STAT",datagram("  CMD:GET_STAT\r\n"));
        equal("PING",datagram("PING\r"));equal("PING",datagram("PING\n"));
        equal("SCALE\t1.25",datagram("\tCMD:SCALE\t1.25 "));
        equal(true,TcpCommandLine.routesRemote(datagram("CMD:SCALE 1.25")));
        equal(false,TcpCommandLine.routesRemote(datagram("CMD:GET_STAT")));
        equal(false,TcpCommandLine.routesRemote(datagram("CMD:PC_STOP fixture")));
        equal(false,TcpCommandLine.routesRemote(datagram("CMD:CMD:PC_RENEW fixture")));
        equal("\u0410",datagram("\u0410")); // printable, valid UTF-8 is not normalized into a command
        for(String invalid:Arrays.asList(""," ","CMD:","\r\n","\0RECENTER","RECENTER\0",
                "RECENTER\u007f","RECENTER\u0085","RECENTER\u2028RESET","RECENTER\u2029RESET","RECENTER\u202e","SCALE 1.25\nRESET","PING\r\r","PING\n\n","PING\n "))
            equal(null,datagram(invalid));
        equal(null,datagram("RECENTER"+new String(Character.toChars(0xe0001))));
        byte[] prefix="CMD:SCALE 1.25 ".getBytes(StandardCharsets.UTF_8);
        byte[] limit=new byte[TcpCommandLine.MAX_BYTES];Arrays.fill(limit,(byte)' ');
        System.arraycopy(prefix,0,limit,0,prefix.length);
        equal("SCALE 1.25",TcpCommandLine.decodeDatagram(limit,0,limit.length));
        // Receive sentinel: an oversized datagram whose truncated prefix is a
        // valid mutation must never be treated as the exact-size command.
        byte[] sentinel=Arrays.copyOf(limit,limit.length+1);sentinel[limit.length]='x';
        equal(null,TcpCommandLine.decodeDatagram(sentinel,0,sentinel.length));
        byte[] offset="xxPINGyy".getBytes(StandardCharsets.UTF_8);
        equal("PING",TcpCommandLine.decodeDatagram(offset,2,4));
        equal(null,TcpCommandLine.decodeDatagram(offset,-1,4));
        equal(null,TcpCommandLine.decodeDatagram(offset,2,Integer.MAX_VALUE));
        equal(null,TcpCommandLine.decodeDatagram(offset,Integer.MAX_VALUE,4));
        equal(null,TcpCommandLine.decodeDatagram(offset,offset.length,1));
        equal(null,TcpCommandLine.decodeDatagram(null,0,1));
        // Malformed UTF-8 after a valid-looking mutation cannot be replaced or ignored.
        for(byte[] malformed:new byte[][]{{(byte)0xc0,(byte)0x80},{(byte)0xe2,(byte)0x82},
                {(byte)0xed,(byte)0xa0,(byte)0x80},{(byte)0xff}}){
            byte[] injected=Arrays.copyOf(prefix,prefix.length+malformed.length);
            System.arraycopy(malformed,0,injected,prefix.length,malformed.length);
            equal(null,TcpCommandLine.decodeDatagram(injected,0,injected.length));
        }
    }

    private static void strictBooleanArguments(){
        // Match the exact trim/split performed by VRFusionService before the
        // SET_FLIP and SET_ROLL/ROLL_INV production branches.
        for(String verb:Arrays.asList("SET_FLIP","SET_ROLL","ROLL_INV","set_flip","roll_inv")){
            for(String yes:Arrays.asList("1","true","TRUE","TrUe"))
                equal(Boolean.TRUE,TcpCommandLine.booleanArgument(("  "+verb+"\t"+yes+" ").trim().split("\\s+")));
            for(String no:Arrays.asList("0","false","FALSE","FaLsE"))
                equal(Boolean.FALSE,TcpCommandLine.booleanArgument((verb+"  "+no).trim().split("\\s+")));
            for(String bad:Arrays.asList(""," "," 2"," -1"," +1"," 01"," 00"," yes"," no"," typo",
                    " 1 0"," true false"," 0 extra"," false extra"," NaN"," 1.0"))
                equal(null,TcpCommandLine.booleanArgument((verb+bad).trim().split("\\s+")));
        }
        equal(null,TcpCommandLine.booleanArgument(null));
        equal(null,TcpCommandLine.booleanArgument(new String[]{"SET_FLIP",null}));
    }

    private static void strictNumericArguments(){
        // These helpers are the exact value gates used by the seven numeric
        // dispatch branches (including all old phone aliases). Valid Java
        // numeric syntax and later command-specific clamps are unchanged.
        for(String verb:Arrays.asList("SCALE","UI_SCALE","IPD","scale")){
            for(String value:Arrays.asList("0","-0.0","+1.25","63.0","1e-2","0x1.0p0","1f","3.4028235e38"))
                equal(Float.valueOf(value),TcpCommandLine.finiteFloatArgument(("  "+verb+"\t"+value+" ").trim().split("\\s+")));
            for(String bad:Arrays.asList(""," "," 1 extra"," 1 2"," +"," typo"," NaN"," Infinity"," -Infinity"," 1e99"))
                equal(null,TcpCommandLine.finiteFloatArgument((verb+bad).trim().split("\\s+")));
        }
        for(String verb:Arrays.asList("OFFSET_Y","DIVIDER","IPD_SHIFT","SET_IPD_SHIFT","SET_CAM_MODE","ipd_shift")){
            for(String value:Arrays.asList("0","-100","+4","01","2147483647","-2147483648"))
                equal(Integer.valueOf(value),TcpCommandLine.integerArgument(("  "+verb+"\t"+value+" ").trim().split("\\s+")));
            for(String bad:Arrays.asList(""," "," 4 extra"," 0 extra"," 1 2"," +"," typo"," 1.0"," 2147483648"," -2147483649"))
                equal(null,TcpCommandLine.integerArgument((verb+bad).trim().split("\\s+")));
        }
        equal(null,TcpCommandLine.finiteFloatArgument(null));
        equal(null,TcpCommandLine.integerArgument(null));
        equal(null,TcpCommandLine.finiteFloatArgument(new String[]{"SCALE",null}));
        equal(null,TcpCommandLine.integerArgument(new String[]{"SET_CAM_MODE",null}));
    }

    private static void strictBroadcastContents(){
        // Preserve the legacy ADB sender's ordinary one-command String; do
        // not unwrap a CMD: prefix or convert a lease into a remote mutation.
        equal("SET_ROLL 1",TcpCommandLine.validateBroadcastCommand("  SET_ROLL 1\r\n"));
        equal("SCALE\t1.25",TcpCommandLine.validateBroadcastCommand("\tSCALE\t1.25 "));
        equal("RECENTER",TcpCommandLine.validateBroadcastCommand("RECENTER\r"));
        equal("RECENTER",TcpCommandLine.validateBroadcastCommand("RECENTER\n"));
        equal("CMD:RECENTER",TcpCommandLine.validateBroadcastCommand("CMD:RECENTER"));
        String lease=TcpCommandLine.validateBroadcastCommand("PC_STOP fixture");
        equal("PC_STOP fixture",lease);equal(true,TcpCommandLine.isLeaseCommand(lease));
        equal("\u0410\ud83d\ude00",TcpCommandLine.validateBroadcastCommand("\u0410\ud83d\ude00"));
        for(String bad:Arrays.asList(null,""," ","\r\n","\0RECENTER","RECENTER\0","SET_FLIP\u000b1",
                "RECENTER\u007f","RECENTER\u0085","RECENTER\u2028RESET","RECENTER\u2029RESET","RECENTER\u202e",
                "RECENTER"+new String(Character.toChars(0xe0001)),"SCALE 1.25\nRESET","PING\r\r","PING\n\n","PING\n ",
                "RECENTER"+new String(new char[]{(char)0xd800}),new String(new char[]{(char)0xdc00})))
            equal(null,TcpCommandLine.validateBroadcastCommand(bad));
        char[] ascii=new char[TcpCommandLine.MAX_BYTES];Arrays.fill(ascii,' ');
        "RECENTER".getChars(0,8,ascii,0);
        String exact=new String(ascii);
        equal("RECENTER",TcpCommandLine.validateBroadcastCommand(exact));
        equal(null,TcpCommandLine.validateBroadcastCommand(exact+" "));
        equal("RECENTER",TcpCommandLine.validateBroadcastCommand(exact.substring(0,exact.length()-2)+"\r\n"));
        equal(null,TcpCommandLine.validateBroadcastCommand(exact+"\n"));
        char[] multi=new char[TcpCommandLine.MAX_BYTES/2];Arrays.fill(multi,'\u00e9');
        String exactBytes=new String(multi);
        equal(TcpCommandLine.MAX_BYTES,exactBytes.getBytes(StandardCharsets.UTF_8).length);
        equal(exactBytes,TcpCommandLine.validateBroadcastCommand(exactBytes));
        equal(null,TcpCommandLine.validateBroadcastCommand(exactBytes+"a"));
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
        MemorySocket(String commands){this(commands.getBytes(StandardCharsets.UTF_8));}
        MemorySocket(byte[] commands){input=new ByteArrayInputStream(commands);}
        @Override public InputStream getInputStream(){return input;}
        @Override public OutputStream getOutputStream(){return output;}
        @Override public void setSoTimeout(int timeout){}
        String response(){return new String(output.toByteArray(),StandardCharsets.UTF_8);}
    }

    /** A forwarded connection can close while startup is pending, or after a
     * command was handled but before its complete ACK reached the client.
     * Exercise the production framing/writer with the pure lease model; this
     * does not simulate Android's service/sensor readiness or client retries. */
    private static void startupLeaseRetry() throws IOException {
        String a="0123456789abcdef0123456789abcdef",b="abcdef0123456789abcdef0123456789";
        PcTrackingLease lease=new PcTrackingLease();
        AtomicReference<PcTrackingLease.AudioLease> audio=new AtomicReference<>();
        AtomicLong clock=new AtomicLong(100);
        AtomicInteger calls=new AtomicInteger();
        ScheduledThreadPoolExecutor deadlines=TcpCommandLine.writeDeadlines();
        Semaphore slots=TcpCommandLine.persistentSlots();
        Function<String,TcpCommandLine.Reply> dispatch=line->{
            calls.incrementAndGet();
            String cmd=TcpCommandLine.commandBody(line);
            String[] parts=cmd.split(" ",-1);
            equal(2,parts.length);equal(true,PcTrackingLease.validToken(parts[1]));
            if(TcpCommandLine.terminalStop(cmd))
                return new TcpCommandLine.Reply("PC_SESSION:"+lease.release(parts[1]).name()+"\n",true);
            equal("PC_RENEW",parts[0]);
            long now=clock.get();
            PcTrackingLease.Status status=lease.renew(parts[1],now);
            PcTrackingLease.AudioLease offer=audio.get();
            boolean renewed=status==PcTrackingLease.Status.OWNED&&offer!=null&&offer.renew(parts[1],now);
            return new TcpCommandLine.Reply("PC_SESSION:"+PcTrackingLease.renewReply(status,offer!=null,renewed,false)+"\n",false);
        };
        class Fixture {
            void serve(Socket s)throws IOException{
                TcpCommandLine.serve(s,deadlines,clock::get,clock.get()+TcpCommandLine.TIMEOUT_MS,
                        slots,()->true,()->()->true,dispatch);
            }
            String command(String line)throws IOException{
                MemorySocket s=new MemorySocket(line+"\n");serve(s);return s.response();
            }
        }
        Fixture fixture=new Fixture();
        try {
            MemorySocket empty=new MemorySocket("");
            fixture.serve(empty);
            equal("",empty.response());equal(0,calls.get());equal(false,lease.isPcOwned());
            equal("PC_SESSION:STALE\n",fixture.command("PC_RENEW "+a));
            equal(false,lease.isPcOwned()); // a renewal never grants ownership
            equal(PcTrackingLease.Claim.OWNED,lease.claim(a,true,clock.get()));
            PcTrackingLease.AudioLease firstAudio=new PcTrackingLease.AudioLease(a,clock.get());
            audio.set(firstAudio);equal(true,firstAudio.claimConnection(a,clock.get()));

            clock.set(200L);
            ByteArrayOutputStream partial=new ByteArrayOutputStream();
            Socket lostAck=new Socket(){
                final InputStream input=new ByteArrayInputStream(utf8("PC_RENEW "+a+"\n"));
                @Override public InputStream getInputStream(){return input;}
                @Override public void setSoTimeout(int timeout){}
                @Override public OutputStream getOutputStream(){return new OutputStream(){
                    @Override public void write(int value)throws IOException{
                        if(partial.size()==12)throw new IOException("fixture ACK interrupted");
                        partial.write(value);
                    }
                };}
            };
            rejects(IOException.class,()->fixture.serve(lostAck));
            equal("PC_SESSION:O",new String(partial.toByteArray(),StandardCharsets.UTF_8));
            equal(2,calls.get()); // dispatch happened despite the incomplete reply
            equal(true,lease.liveOwner(a,200+PcTrackingLease.TTL_MS-1));
            equal(false,firstAudio.claimConnection(a,201)); // retry cannot reopen an offer
            equal("PC_SESSION:STALE\n",fixture.command("PC_RENEW "+b));
            clock.set(300L);
            equal("PC_SESSION:OWNED\n",fixture.command("PC_RENEW "+a));
            equal(false,firstAudio.claimConnection(a,301));

            // A persistent PC_RENEW with no delimiter must not extend the
            // deadline, even when the exact currently-owned token was received.
            clock.set(400L);
            MemorySocket truncated=new MemorySocket("HELLO_V2\nPC_RENEW "+a);
            int before=calls.get();
            rejects(EOFException.class,()->fixture.serve(truncated));
            equal("KEEPALIVE\n",truncated.response());equal(before,calls.get());
            equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());

            // A persistent channel cannot renew on its old binding after
            // A -> B -> A, even with a complete and valid owner command queued.
            TcpCommandLine.PeerEpoch epoch=new TcpCommandLine.PeerEpoch();
            epoch.select("A");BooleanSupplier bound=epoch.bind("A");
            ByteArrayOutputStream retired=new ByteArrayOutputStream();
            Socket oldPeer=new Socket(){
                final InputStream input=new ByteArrayInputStream(utf8("HELLO_V2\nPC_RENEW "+a+"\n"));
                @Override public InputStream getInputStream(){return input;}
                @Override public void setSoTimeout(int timeout){}
                @Override public OutputStream getOutputStream(){return new OutputStream(){
                    @Override public void write(int value){
                        retired.write(value);
                        if(value=='\n'){epoch.select("B");epoch.select("A");}
                    }
                };}
            };
            TcpCommandLine.serve(oldPeer,deadlines,clock::get,clock.get()+TcpCommandLine.TIMEOUT_MS,
                    slots,()->true,()->bound,dispatch);
            equal("KEEPALIVE\n",new String(retired.toByteArray(),StandardCharsets.UTF_8));
            equal(false,bound.getAsBoolean());equal(before,calls.get());
            equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
            equal(true,firstAudio.live(300+PcTrackingLease.TTL_MS-1));
            equal(false,firstAudio.live(300+PcTrackingLease.TTL_MS));
            clock.set(300+PcTrackingLease.TTL_MS);
            equal("PC_SESSION:EXPIRED\n",fixture.command("PC_RENEW "+a));
            equal(true,lease.expire(clock.get()));
            firstAudio.close();

            equal(PcTrackingLease.Claim.OWNED,lease.claim(b,true,clock.get()));
            audio.set(new PcTrackingLease.AudioLease(b,clock.get()));
            equal("PC_SESSION:STALE\n",fixture.command("PC_RENEW "+a));
            equal("PC_SESSION:STALE\n",fixture.command("PC_STOP "+a));
            equal("PC_SESSION:OWNED\n",fixture.command("PC_RENEW "+b));
            equal("PC_SESSION:STOPPED\n",fixture.command("PC_STOP "+b));
            equal(false,lease.isPcOwned());
            equal("PC_SESSION:STALE\n",fixture.command("PC_RENEW "+b));
        } finally {deadlines.shutdownNow();}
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
    private static byte[] concat(byte[]... parts){
        ByteArrayOutputStream out=new ByteArrayOutputStream();
        for(byte[] part:parts)out.write(part,0,part.length);
        return out.toByteArray();
    }
    private static byte[] utf8(String text){return text.getBytes(StandardCharsets.UTF_8);}
    private static void strictTcpContents()throws Exception{
        List<byte[]> invalid=new ArrayList<>();
        for(String text:Arrays.asList("\0RECENTER","RECENTER\0","SET_FLIP\u000b1",
                "RECENTER\u007f","RECENTER\u0085","RECENTER\u2028RESET","RECENTER\u2029RESET",
                "RECENTER\u202e","RECENTER"+new String(Character.toChars(0xe0001)),"PC_RENEW fixture\0","PC_STOP fixture\0"))
            invalid.add(utf8(text));
        for(byte[] malformed:new byte[][]{{(byte)0xc0,(byte)0x80},{(byte)0xe2,(byte)0x82},
                {(byte)0xed,(byte)0xa0,(byte)0x80},{(byte)0xff}})
            invalid.add(concat(utf8("SET_FLIP 1 "),malformed));
        ScheduledThreadPoolExecutor deadlines=TcpCommandLine.writeDeadlines();
        Semaphore slots=TcpCommandLine.persistentSlots();
        try{
            for(byte[] bad:invalid){
                // Legacy one-line EOF/CR/LF/CRLF and modern complete frames all
                // reject the bytes before normalizing or dispatching a command.
                for(String ending:Arrays.asList("","\r","\n","\r\n")){
                    byte[] framed=concat(bad,utf8(ending));
                    rejects(IOException.class,()->read(framed));
                    MemorySocket legacy=new MemorySocket(framed);
                    AtomicInteger calls=new AtomicInteger();
                    rejects(IOException.class,()->TcpCommandLine.serve(legacy,deadlines,()->100L,2100L,slots,()->true,()->()->true,
                            value->{calls.incrementAndGet();return new TcpCommandLine.Reply("UNEXPECTED\n",false);}));
                    equal(0,calls.get());equal("",legacy.response());
                    equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
                }
                // A previous valid frame can finish; the malformed frame and
                // a later valid-looking lease command must never be dispatched.
                MemorySocket modern=new MemorySocket(concat(utf8("HELLO_V2\r\nGET_STAT\n"),bad,utf8("\nPC_RENEW fixture\n")));
                List<String> accepted=new ArrayList<>();
                rejects(IOException.class,()->TcpCommandLine.serve(modern,deadlines,()->100L,2100L,slots,()->true,()->()->true,
                        value->{accepted.add(value);return new TcpCommandLine.Reply("STAT:test\n",false);}));
                equal(Arrays.asList("GET_STAT"),accepted);equal("KEEPALIVE\nSTAT:test\n",modern.response());
                equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
            }
            for(String ending:Arrays.asList("\r","\n","\r\n","")){
                equal(" \tCMD:SCALE\t1.25 ",read(" \tCMD:SCALE\t1.25 "+ending));
                equal("\t ",read("\t "+ending));
            }
            equal("",read("\n")); // empty first line remains legacy dispatch
            MemorySocket blank=new MemorySocket("\r\nGET_STAT\n");
            List<String> accepted=new ArrayList<>();
            TcpCommandLine.serve(blank,deadlines,()->100L,2100L,slots,()->true,()->()->true,
                    value->{accepted.add(value);return new TcpCommandLine.Reply("LEGACY\n",false);});
            equal(Arrays.asList(""),accepted);equal("LEGACY\n",blank.response());
            byte[] max=new byte[TcpCommandLine.MAX_BYTES];Arrays.fill(max,(byte)' ');
            byte[] prefix=utf8("CMD:GET_STAT");System.arraycopy(prefix,0,max,0,prefix.length);
            equal(TcpCommandLine.MAX_BYTES,read(concat(max,utf8("\r\n"))).length());
            equal(TcpCommandLine.MAX_BYTES,read(max).length());
            // Valid UTF-8 is decoded once the entire fragmented line arrives.
            long[] clock={100L};byte[] multi=utf8("\u0410\ud83d\ude00");
            byte[][] fragments=new byte[multi.length+1][];
            for(int i=0;i<multi.length;i++)fragments[i]=new byte[]{multi[i]};
            fragments[multi.length]=new byte[]{'\n'};
            equal("\u0410\ud83d\ude00",TcpCommandLine.read(new Fragments(clock,10L,fragments),v->{},()->clock[0],2100L));
        }finally{deadlines.shutdownNow();}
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
            // Deterministic zero-sleep idle close before next line, then fresh HELLO_V2 + command.
            AtomicLong idleClock=new AtomicLong(100);
            calls.set(0);
            ByteArrayOutputStream idleOut=new ByteArrayOutputStream();
            InputStream idleStream=new InputStream(){
                private final byte[] hello="HELLO_V2\n".getBytes(StandardCharsets.UTF_8);
                private boolean sent;
                @Override public int read(){throw new AssertionError("unexpected one-byte read");}
                @Override public int read(byte[] bytes,int offset,int length){
                    if(!sent){sent=true;System.arraycopy(hello,0,bytes,offset,hello.length);return hello.length;}
                    idleClock.addAndGet(TcpCommandLine.TIMEOUT_MS);
                    return -1;
                }
            };
            Socket idleFake=new Socket(){
                @Override public InputStream getInputStream(){return idleStream;}
                @Override public OutputStream getOutputStream(){return idleOut;}
                @Override public void setSoTimeout(int timeout){}
            };
            rejects(SocketTimeoutException.class,()->TcpCommandLine.serve(idleFake,deadlines,idleClock::get,2100L,slots,()->true,()->()->true,
                    line->{calls.incrementAndGet();return new TcpCommandLine.Reply("STAT:stale\n",false);}));
            equal(0,calls.get());equal("KEEPALIVE\n",idleOut.toString("UTF-8"));
            equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
            MemorySocket fresh=new MemorySocket("HELLO_V2\nGET_STAT\n");
            TcpCommandLine.serve(fresh,deadlines,idleClock::get,idleClock.get()+2000L,slots,()->true,()->()->true,
                    line->{calls.incrementAndGet();equal("GET_STAT",line);return new TcpCommandLine.Reply("STAT:fresh\n",false);});
            equal(1,calls.get());equal("KEEPALIVE\nSTAT:fresh\n",fresh.response());
            equal(TcpCommandLine.MAX_PERSISTENT,slots.availablePermits());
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
                // Clean reconnect after idle 2s close: new HELLO_V2 + new command must succeed.
                try(Socket reconnect=new Socket(loopback,server.getLocalPort())){
                    reconnect.setSoTimeout(5000);BufferedReader r=replies(reconnect);
                    send(reconnect,"HELLO_V2\nGET_STAT\n");
                    equal("KEEPALIVE",r.readLine());equal("STAT:fixture",r.readLine());
                }
                await(()->slots.availablePermits()==TcpCommandLine.MAX_PERSISTENT,"reconnect session permit leaked");
                equal(3,stats.get());
                if(failure.get()!=null)throw new AssertionError(failure.get());
            }finally{running.set(false);server.close();for(Socket client:clients)try{client.close();}catch(IOException ignored){}accept.join(3000);}
        }finally{workers.shutdownNow();deadlines.shutdownNow();workers.awaitTermination(3,TimeUnit.SECONDS);}
    }

    private static void datagramLoopback() throws IOException {
        InetAddress loopback=InetAddress.getByAddress(new byte[]{127,0,0,1});
        try(DatagramSocket receiver=new DatagramSocket(0,loopback);
            DatagramSocket sender=new DatagramSocket(0,loopback)){
            receiver.setSoTimeout(2000);
            receiver.connect(loopback,sender.getLocalPort());
            equal(1024,TcpCommandLine.MAX_BYTES);
            byte[] buf=new byte[TcpCommandLine.MAX_BYTES+1];
            // Even the sentinel byte is valid padding. Only the length distinguishes
            // a truncated datagram from the same command sent at the exact limit.
            byte[] padded=new byte[buf.length+32];
            Arrays.fill(padded,(byte)' ');
            byte[] prefix="CMD:GET_STAT".getBytes(StandardCharsets.UTF_8);
            System.arraycopy(prefix,0,padded,0,prefix.length);
            byte[] ping="PING".getBytes(StandardCharsets.UTF_8);
            for(byte[] payload:new byte[][]{padded,Arrays.copyOf(padded,1024),ping}){
                sender.send(new DatagramPacket(payload,payload.length,loopback,receiver.getLocalPort()));
                DatagramPacket packet=new DatagramPacket(buf,buf.length);
                receiver.receive(packet);
                equal(Math.min(payload.length,buf.length),packet.getLength());
                String expected=payload.length>1024?null:payload.length==1024?"GET_STAT":"PING";
                equal(expected,TcpCommandLine.decodeDatagram(packet.getData(),packet.getOffset(),packet.getLength()));
            }
        }
    }

    public static void main(String[] args) throws Exception {
        datagramFraming();
        datagramLoopback();
        if(args.length==1&&args[0].equals("--datagram-only")){
            System.out.println("UDP_DATAGRAM_FRAMING_PASS");return;
        }
        strictTcpContents();
        strictBooleanArguments();
        strictNumericArguments();
        strictBroadcastContents();
        if(args.length==1&&args[0].equals("--strict-tcp-only")){
            System.out.println("TCP_STRICT_CONTENTS_PASS");return;
        }
        writeAndPool();
        persistentLimits();
        routingAndPeerEpoch();
        startupLeaseRetry();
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
