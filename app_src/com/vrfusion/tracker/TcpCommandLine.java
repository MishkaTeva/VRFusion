package com.vrfusion.tracker;

import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.util.function.LongSupplier;
import java.util.function.BooleanSupplier;
import java.util.function.Function;
import java.util.function.IntConsumer;
import java.util.function.Supplier;
import java.util.concurrent.Semaphore;
import java.util.Set;
import java.util.Objects;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.SynchronousQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;

/** Legacy one-line commands and opt-in bounded persistent TCP control. */
final class TcpCommandLine {
    static final int MAX_BYTES = 1024;
    static final long TIMEOUT_MS = 2000L;
    static final long WRITE_TIMEOUT_MS = 1000L;
    static final long STOP_ACK_GRACE_MS = 500L;
    static final int MAX_PERSISTENT=2, MAX_SESSION_COMMANDS=128;
    static final long SESSION_MS=30_000L;

    static Semaphore persistentSlots(){return new Semaphore(MAX_PERSISTENT);}

    static final class Reply {
        final String text;
        final boolean terminal;
        Reply(String text,boolean terminal){this.text=text;this.terminal=terminal;}
    }

    /** Owned stop performs cleanup first; the exact service startId is then
     * retired after the handler has attempted its reply (either ordering). */
    static final class StopCompletion {
        private final IntConsumer retire;
        private int stoppedId=-1;
        private boolean finished,delivered;
        StopCompletion(IntConsumer retire){this.retire=retire;}
        void stopped(int id){
            int ready=-1;
            synchronized(this){if(stoppedId<0){stoppedId=id;if(finished&&!delivered){delivered=true;ready=id;}}}
            if(ready>=0)retire.accept(ready);
        }
        void finished(){
            int ready=-1;
            synchronized(this){finished=true;if(stoppedId>=0&&!delivered){delivered=true;ready=stoppedId;}}
            if(ready>=0)retire.accept(ready);
        }
    }

    static boolean isLeaseCommand(String command) {
        int start=0;
        while(command.regionMatches(true,start,"CMD:",0,4)){
            start+=4;
            while(start<command.length()&&command.charAt(start)<=' ')start++;
        }
        return command.regionMatches(true,start,"PC_RENEW",0,8)||command.regionMatches(true,start,"PC_STOP",0,7)
                ||command.regionMatches(true,start,"PC_VIDEO_IDLE",0,13);
    }

    // Keep the accepted wire grammar unchanged. The more conservative classifier
    // above is for suppressing logs, not for granting new spellings/prefixes authority.
    static String commandBody(String line) {
        String msg=line.trim();
        return msg.startsWith("CMD:")?msg.substring(4).trim():msg;
    }

    /** One UDP datagram is one complete command, never a partial TCP line.
     * The receiver supplies MAX_BYTES+1 capacity so a truncated oversized
     * datagram is distinguishable from a valid command at the byte limit. */
    static String decodeDatagram(byte[] bytes,int offset,int length){
        if(bytes==null||offset<0||length<=0||length>MAX_BYTES
                ||offset>bytes.length||length>bytes.length-offset)return null;
        final String text;
        try {
            text=decodeUtf8(bytes,offset,length);
        } catch(CharacterCodingException invalid){return null;}
        int end=singleCommandEnd(text);
        if(!printableCommand(text,end))return null;
        String command=commandBody(text.substring(0,end));
        return command.isEmpty()?null:command;
    }

    /** Legacy ADB broadcast String ingress. Bound UTF-16 work before strict
     * encoding; count actual UTF-8 bytes including any terminal framing.
     * Unlike UDP, this never normalizes CMD: or grants lease semantics. */
    static String validateBroadcastCommand(String text){
        if(text==null||text.isEmpty()||text.length()>MAX_BYTES)return null;
        try {
            if(StandardCharsets.UTF_8.newEncoder()
                    .onMalformedInput(CodingErrorAction.REPORT)
                    .onUnmappableCharacter(CodingErrorAction.REPORT)
                    .encode(CharBuffer.wrap(text)).remaining()>MAX_BYTES)return null;
        } catch(CharacterCodingException invalid){return null;}
        int end=singleCommandEnd(text);
        if(!printableCommand(text,end))return null;
        String command=text.substring(0,end).trim();
        return command.isEmpty()?null:command;
    }

    private static int singleCommandEnd(String text){
        int end=text.length();
        // Preserve the old ordinary single-command CR, LF or CRLF suffix.
        if(end>0&&text.charAt(end-1)=='\n'){
            --end;if(end>0&&text.charAt(end-1)=='\r')--end;
        }else if(end>0&&text.charAt(end-1)=='\r')--end;
        return end;
    }

    private static String decodeUtf8(byte[] bytes,int offset,int length)throws CharacterCodingException{
        return StandardCharsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
                .decode(ByteBuffer.wrap(bytes,offset,length)).toString();
    }

    // All command ingresses reject malformed contents before trim or dispatch.
    // Framing is still transport-specific: TCP removes its delimiter in Reader.
    private static boolean printableCommand(String text,int end){
        for(int i=0;i<end;){
            int c=text.codePointAt(i);i+=Character.charCount(c);
            int type=Character.getType(c);
            if((Character.isISOControl(c)&&c!='\t')||type==Character.LINE_SEPARATOR
                    ||type==Character.PARAGRAPH_SEPARATOR||type==Character.FORMAT)return false;
        }
        return true;
    }

    /** Exactly one explicit boolean argument; malformed does not mean false. */
    static Boolean booleanArgument(String[] parts) {
        if(parts==null||parts.length!=2||parts[1]==null)return null;
        String value=parts[1];
        if("1".equals(value)||"true".equalsIgnoreCase(value))return Boolean.TRUE;
        if("0".equals(value)||"false".equalsIgnoreCase(value))return Boolean.FALSE;
        return null;
    }

    /** Single numeric argument, with the original Java parsing and range
     * semantics. The command-specific clamping/gates remain at the caller. */
    static Float finiteFloatArgument(String[] parts) {
        if(parts==null||parts.length!=2||parts[1]==null)return null;
        try {
            float value=Float.parseFloat(parts[1]);
            return Float.isNaN(value)||Float.isInfinite(value)?null:value;
        } catch(NumberFormatException invalid){return null;}
    }

    static Integer integerArgument(String[] parts) {
        if(parts==null||parts.length!=2||parts[1]==null)return null;
        try {return Integer.parseInt(parts[1]);}
        catch(NumberFormatException invalid){return null;}
    }

    static boolean routesLease(String command) {
        return command.startsWith("PC_RENEW")||command.startsWith("PC_STOP")||command.startsWith("PC_VIDEO_IDLE");
    }

    static boolean terminalStop(String command) {
        return command.equals("PC_STOP")||command.startsWith("PC_STOP ");
    }

    static boolean routesRemote(String command) {
        return !command.isEmpty()&&!command.equalsIgnoreCase("PING")&&!command.equalsIgnoreCase("GET_STAT")
                &&!command.regionMatches(true,0,"CMD:",0,4)&&!isLeaseCommand(command);
    }

    /** A persistent connection is bound to the selected destination's generation,
     * not just its textual address. An equal retry is not a retarget. */
    static final class PeerEpoch {
        private String address;
        private long generation;
        synchronized void select(String next) {
            if (!Objects.equals(address,next)) { address=next;generation++; }
        }
        synchronized BooleanSupplier bind(String expected) {
            if (expected==null||!expected.equals(address)) return null;
            final long selected=generation;
            return ()->isCurrent(selected);
        }
        private synchronized boolean isCurrent(long expected) {return generation==expected;}
    }

    static ThreadPoolExecutor clientExecutor(int maxClients) {
        ThreadPoolExecutor result=new ThreadPoolExecutor(maxClients,maxClients,30L,TimeUnit.SECONDS,
                new SynchronousQueue<>(),r->{Thread t=new Thread(r,"VRFusion-TCP-Client");t.setDaemon(true);return t;},
                new ThreadPoolExecutor.AbortPolicy());
        result.allowCoreThreadTimeOut(true);
        return result;
    }

    static ScheduledThreadPoolExecutor writeDeadlines() {
        ScheduledThreadPoolExecutor result=new ScheduledThreadPoolExecutor(1,r->{
            Thread t=new Thread(r,"VRFusion-TCP-Write-Deadline");t.setDaemon(true);return t;});
        result.setRemoveOnCancelPolicy(true);
        result.setExecuteExistingDelayedTasksAfterShutdownPolicy(false);
        return result;
    }

    static void closeQuietly(Socket socket) {
        try { socket.close(); } catch(IOException|RuntimeException ignored) {}
    }

    /** Stop accepting work now, but keep the write guard alive for handlers already
     * finishing an accepted Stop. Never wait on Android's main looper. */
    static Thread retireClients(ExecutorService clients,ScheduledThreadPoolExecutor deadlines,Set<Socket> sockets) {
        clients.shutdown();
        Thread drain=new Thread(()->{
            try {
                clients.awaitTermination(STOP_ACK_GRACE_MS,TimeUnit.MILLISECONDS);
            } catch(InterruptedException interrupted) {
                Thread.currentThread().interrupt();
            } finally {
                for(Socket socket:sockets)closeQuietly(socket);
                clients.shutdownNow();
                deadlines.shutdownNow();
            }
        },"VRFusion-TCP-Retirement");
        drain.setDaemon(true);
        drain.start();
        return drain;
    }

    /** Socket.close unblocks a pending socket write; SO_TIMEOUT alone only bounds reads.
     * A handler serializes all replies on its owned socket, with no inherited linger. */
    static void write(Socket socket,String response,ScheduledThreadPoolExecutor deadlines,long timeoutMs)throws IOException {
        ScheduledFuture<?> cutoff;
        try {
            cutoff=deadlines.schedule(()->closeQuietly(socket),timeoutMs,TimeUnit.MILLISECONDS);
        } catch(RejectedExecutionException stopped) {
            // A write with no cutoff would violate the bounded transport contract.
            closeQuietly(socket);
            throw new IOException("TCP write deadline unavailable",stopped);
        }
        try {
            OutputStream out=socket.getOutputStream();out.write(response.getBytes(StandardCharsets.UTF_8));out.flush();
        }finally{cutoff.cancel(false);}
    }

    interface Timeout {
        void setMillis(int timeout) throws IOException;
    }

    /** Retain bytes beyond the first delimiter without relaxing the old one-line
     * CR/LF/EOF behavior. Persistent frames, unlike legacy, require a delimiter. */
    static final class Reader {
        private final InputStream input;
        private final byte[] line=new byte[MAX_BYTES],block=new byte[256];
        private int start,end;
        private boolean skipLf,terminated;
        Reader(InputStream input){this.input=input;}
        boolean terminated(){return terminated;}
        private String decodeLine(int length)throws IOException{
            String text=decodeUtf8(line,0,length);
            if(!printableCommand(text,text.length()))throw new IOException("Invalid command contents");
            return text;
        }
        String read(Timeout timeout,LongSupplier now,long deadline,boolean requireDelimiter)throws IOException {
            int length=0;
            terminated=false;
            for(;;){
                long remaining=deadline-now.getAsLong();
                if(remaining<=0)throw new SocketTimeoutException("Command deadline expired");
                if(start==end){
                    timeout.setMillis((int)Math.min(remaining,Integer.MAX_VALUE));
                    int count=input.read(block);
                    if(now.getAsLong()>=deadline)throw new SocketTimeoutException("Command deadline expired");
                    if(count<0){
                        if(length==0)return null;
                        if(requireDelimiter)throw new EOFException("Incomplete command");
                        return decodeLine(length);
                    }
                    start=0;end=count;
                }
                while(start<end){
                    byte c=block[start++];
                    if(skipLf){skipLf=false;if(c=='\n')continue;}
                    if(c=='\r'||c=='\n'){
                        if(now.getAsLong()>=deadline)throw new SocketTimeoutException("Command deadline expired");
                        skipLf=c=='\r';terminated=true;
                        return decodeLine(length);
                    }
                    if(length==line.length)throw new IOException("Command exceeds byte limit");
                    line[length++]=c;
                }
            }
        }
    }
    static String read(InputStream input,Timeout timeout,LongSupplier now,long deadline)throws IOException {
        return new Reader(input).read(timeout,now,deadline,false);
    }

    /** Exact opt-in. Persistent holders remain in the existing worker pool and
     * can occupy at most two workers, so they cannot starve legacy PC_STOP.
     * No dispatch or lease authorization is implemented in this transport. */
    static void serve(Socket socket,ScheduledThreadPoolExecutor deadlines,LongSupplier now,long firstDeadline,
            Semaphore slots,BooleanSupplier alive,Supplier<BooleanSupplier> peerAtHello,Function<String,Reply> dispatch)throws IOException {
        Reader reader=new Reader(socket.getInputStream());
        String first=reader.read(socket::setSoTimeout,now,firstDeadline,false);
        if(first==null||!alive.getAsBoolean())return;
        if(!reader.terminated()||!"HELLO_V2".equals(first)){
            write(socket,dispatch.apply(first).text,deadlines,WRITE_TIMEOUT_MS);
            return;
        }
        BooleanSupplier currentPeer=peerAtHello.get();
        if(currentPeer==null||!currentPeer.getAsBoolean()||!slots.tryAcquire()){
            write(socket,"HELLO_V2:UNAVAILABLE\n",deadlines,WRITE_TIMEOUT_MS);
            return;
        }
        try{
            long absolute=now.getAsLong()+SESSION_MS;
            write(socket,"KEEPALIVE\n",deadlines,WRITE_TIMEOUT_MS);
            for(int count=0;count<MAX_SESSION_COMMANDS;count++){
                if(!alive.getAsBoolean()||!currentPeer.getAsBoolean()||now.getAsLong()>=absolute)return;
                long deadline=Math.min(absolute,now.getAsLong()+TIMEOUT_MS);
                String line=reader.read(socket::setSoTimeout,now,deadline,true);
                if(line==null||!alive.getAsBoolean()||!currentPeer.getAsBoolean()||now.getAsLong()>=absolute)return;
                Reply reply="KEEPALIVE".equals(line)?new Reply("KEEPALIVE\n",false):dispatch.apply(line);
                long remaining=absolute-now.getAsLong();
                // Only an already-completed terminal Stop can get this single final
                // bounded write. No renewed session deadline or further dispatch.
                if(reply.terminal&&"PC_SESSION:STOPPED\n".equals(reply.text))
                    remaining=Math.max(remaining,STOP_ACK_GRACE_MS);
                if(remaining<=0)return;
                write(socket,reply.text,deadlines,Math.min(remaining,WRITE_TIMEOUT_MS));
                if(reply.terminal)return;
            }
        }finally{slots.release();}
    }

    private TcpCommandLine() {}
}
