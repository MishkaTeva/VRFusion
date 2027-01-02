package com.vrfusion.tracker;

import java.net.Socket;
import java.nio.ByteBuffer;
import java.nio.channels.ServerSocketChannel;
import java.nio.channels.SocketChannel;

/** Actual single-connection F1 wire loop, shared by Android and isolated JVM
 * tests. Nonblocking I/O gives the entire exchange one deadline, including
 * partial requests and a peer that stops reading. */
final class CompanionWireSession implements Runnable {
    interface Clock {long now();}
    interface Finished {void accept(CompanionWireSession exact);}
    private static final long IO_MS=80;
    final CompanionGate.Ticket ticket;
    private final CompanionGate gate;
    private final ServerSocketChannel server;
    private final Clock clock;
    private final Finished finished;
    private SocketChannel peer;
    private volatile boolean closed;
    CompanionWireSession(CompanionGate gate,CompanionGate.Ticket ticket,ServerSocketChannel server,Clock clock,Finished finished){
        this.gate=gate;this.ticket=ticket;this.server=server;this.clock=clock;this.finished=finished;
    }
    private synchronized boolean own(SocketChannel exact){
        if(closed){try{exact.close();}catch(Exception ignored){}return false;}peer=exact;return true;
    }
    synchronized void close(){
        closed=true;try{server.close();}catch(Exception ignored){}if(peer!=null)try{peer.close();}catch(Exception ignored){}
    }
    // Clock observations that change/validate the lease must be ordered by
    // the same monitor as UI touches and status. Sampling before acquiring
    // it can falsely look like a clock regression after a scheduled-out wire
    // thread resumes behind a newer UI observation.
    private long liveNow(){
        synchronized(gate){
            if(closed)return -1;
            long now=clock.now();return gate.live(ticket,now)?now:-1;
        }
    }
    private boolean withinLocked(long start,long now){
        return !closed&&start>=0&&now>=start&&now-start<IO_MS&&gate.live(ticket,now);
    }
    private boolean within(long start){
        synchronized(gate){return !closed&&withinLocked(start,clock.now());}
    }
    // The thread may be delayed after the last request byte is read/checked.
    // A late request cannot mark the first connection ready or renew the
    // established peer lease; the same sample fences both state transitions.
    CompanionProtocol.Pointer pollWithin(long start,long previous){
        synchronized(gate){
            if(closed)return null;
            long received=clock.now();
            if(!withinLocked(start,received))return null;
            if(previous==0&&!gate.connected(ticket,received))return null;
            return gate.poll(ticket,received);
        }
    }
    private boolean transfer(SocketChannel socket,ByteBuffer bytes,boolean write,long start)throws Exception{
        while(bytes.hasRemaining()){
            if(!within(start))return false;
            int n=write?socket.write(bytes):socket.read(bytes);
            if(n<0)return false;
            if(n==0)Thread.sleep(2L);
        }
        return within(start);
    }
    @Override public void run(){
        try{
            server.configureBlocking(false);
            SocketChannel channel=null;
            while(liveNow()>=0){
                channel=server.accept();if(channel!=null)break;Thread.sleep(8L);
            }
            if(channel==null||!own(channel))return;
            Socket socket=channel.socket();
            if(!socket.getInetAddress().isLoopbackAddress())return;
            server.close(); // one connection only, even after malformed input
            channel.configureBlocking(false);socket.setTcpNoDelay(true);socket.setSendBufferSize(1024);
            ByteBuffer request=ByteBuffer.allocate(CompanionProtocol.REQUEST_BYTES);long last=0;
            for(;;){
                long start=liveNow();if(start<0)return;request.clear();
                if(!transfer(channel,request,false,start))return;
                long sequence=CompanionProtocol.request(request.array(),ticket.challenge,last);if(sequence==0)return;
                CompanionProtocol.Pointer pointer=pollWithin(start,last);
                if(pointer==null||!transfer(channel,ByteBuffer.wrap(CompanionProtocol.response(ticket.challenge,sequence,pointer)),true,start))return;
                last=sequence;Thread.sleep(8L);
            }
        }catch(Exception disconnected){/* No challenge or pointer trace leaves this process. */}
        finally{close();gate.retire(ticket);finished.accept(this);}
    }
}
