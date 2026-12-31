package com.vrfusion.tracker;

import java.io.Closeable;
import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.function.BooleanSupplier;

/** One IPv4 loopback-only connection, for an explicitly authorized attempt.
 * Owns both listener and exact raw socket; timed/cancelled close wakes accept
 * and even a blocked TLS handshake. Never retries or listens on the LAN. */
final class H2LoopbackEndpoint implements Closeable {
    private static final ScheduledThreadPoolExecutor DEADLINES=new ScheduledThreadPoolExecutor(1,r->{Thread t=new Thread(r,"h2-loopback-expiry");t.setDaemon(true);return t;});
    static{DEADLINES.setRemoveOnCancelPolicy(true);}
    private final ServerSocket listener;
    private final BooleanSupplier owner;
    private final long deadline;
    private ScheduledFuture<?> expiry;
    private Socket raw;
    private boolean closed,claimed;
    private H2LoopbackEndpoint(ServerSocket listener,BooleanSupplier owner,long deadline){this.listener=listener;this.owner=owner;this.deadline=deadline;}
    static H2LoopbackEndpoint bind(BooleanSupplier owner,long ttlMs)throws IOException{
        if(owner==null||ttlMs<=0||ttlMs>30_000L||!owner.getAsBoolean())throw new IOException("H2 endpoint not authorized");
        ServerSocket server=new ServerSocket();boolean transferred=false;
        try{
            server.setReuseAddress(false);server.bind(new InetSocketAddress(InetAddress.getByAddress(new byte[]{127,0,0,1}),0),1);
            H2LoopbackEndpoint endpoint=new H2LoopbackEndpoint(server,owner,System.nanoTime()+ttlMs*1_000_000L);
            synchronized(endpoint){endpoint.expiry=DEADLINES.schedule(endpoint::close,ttlMs,TimeUnit.MILLISECONDS);}
            if(!endpoint.current()){endpoint.close();throw new IOException("H2 endpoint retired");}
            transferred=true;return endpoint;
        }finally{if(!transferred)server.close();}
    }
    int port(){return listener.getLocalPort();}
    boolean current(){
        synchronized(this){if(closed)return false;}
        boolean valid;try{valid=deadline-System.nanoTime()>0&&owner.getAsBoolean();}catch(RuntimeException unavailable){valid=false;}
        if(!valid){close();return false;}synchronized(this){return !closed;}
    }
    Socket accept()throws IOException{
        synchronized(this){if(closed||claimed)throw new IOException("H2 endpoint consumed");claimed=true;}
        boolean transferred=false;Socket candidate=null;
        try{
            if(!current())throw new IOException("H2 endpoint retired");
            long remaining=deadline-System.nanoTime();if(remaining<=0)throw new IOException("H2 endpoint expired");
            listener.setSoTimeout((int)Math.max(1,(remaining+999_999L)/1_000_000L));
            candidate=listener.accept();listener.close();
            if(!candidate.getInetAddress().isLoopbackAddress()||!candidate.getLocalAddress().isLoopbackAddress()||!current())throw new IOException("H2 endpoint peer refused");
            candidate.setTcpNoDelay(true);synchronized(this){if(closed)throw new IOException("H2 endpoint retired");raw=candidate;}
            if(!current())throw new IOException("H2 endpoint retired");transferred=true;return candidate;
        }finally{if(!transferred){if(candidate!=null)try{candidate.close();}catch(IOException ignored){}close();}}
    }
    H2TlsChannel open(H2TlsChannel.Attempt attempt)throws IOException{
        if(attempt==null){close();throw new IOException("H2 attempt missing");}
        boolean ok=false;try{H2TlsChannel channel=attempt.open(accept());if(!current()){channel.close();throw new IOException("H2 endpoint retired");}ok=true;return channel;}finally{if(!ok)close();}
    }
    @Override public void close(){
        Socket socket;ScheduledFuture<?> timer;
        synchronized(this){if(closed)return;closed=true;socket=raw;raw=null;timer=expiry;expiry=null;}
        if(timer!=null)timer.cancel(false);
        try{listener.close();}catch(IOException ignored){}
        if(socket!=null)try{socket.close();}catch(IOException ignored){}
    }
}
