package com.vrfusion.tracker;

import java.io.DataInputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.ServerSocketChannel;

public final class CompanionWireSessionTest {
    private static final String CODE="07070707070707070707070707070707";
    private static final byte[] TOKEN=CompanionProtocol.token(CODE);
    private static final long ORIGIN=System.nanoTime();
    private static long now(){return (System.nanoTime()-ORIGIN)/1_000_000L;}
    private static void check(boolean ok){if(!ok)throw new AssertionError("F1 actual wire");}
    private static byte[] request(byte[] token,long seq){return ByteBuffer.allocate(32).order(ByteOrder.LITTLE_ENDIAN).putInt(0x31513146).putInt(1).put(token).putLong(seq).array();}
    private static final class Fixture implements AutoCloseable {
        final Object owner=new Object();final CompanionGate gate=new CompanionGate();
        final CompanionWireSession session;final Thread worker;final int port;
        final java.util.concurrent.atomic.AtomicInteger clockCalls=new java.util.concurrent.atomic.AtomicInteger();
        final java.util.concurrent.atomic.AtomicInteger unorderedClock=new java.util.concurrent.atomic.AtomicInteger();
        Fixture()throws Exception{
            check(CompanionRole.reserve(owner,true));long stamp=now();
            CompanionGate.Ticket t=gate.arm(owner,CODE,stamp);check(t!=null&&gate.claim(2000,CODE,now())==t);
            ServerSocketChannel server=ServerSocketChannel.open();server.socket().bind(new InetSocketAddress(InetAddress.getByName("127.0.0.1"),0),1);
            port=server.socket().getLocalPort();session=new CompanionWireSession(gate,t,server,()->{
                clockCalls.incrementAndGet();if(!Thread.holdsLock(gate))unorderedClock.incrementAndGet();return now();
            },exact->check(exact.ticket==t));
            worker=new Thread(session);worker.start();
        }
        Socket connect()throws Exception{Socket s=new Socket("127.0.0.1",port);s.setSoTimeout(2000);s.setTcpNoDelay(true);return s;}
        CompanionGate.State status(){synchronized(gate){return gate.status(owner,now());}}
        void touch(double x,double y,boolean active){synchronized(gate){gate.localTouch(owner,x,y,active,now());}}
        void retired()throws Exception{
            worker.join(2000);check(!worker.isAlive());check(status()==CompanionGate.State.RETIRED);
            check(clockCalls.get()>0&&unorderedClock.get()==0);
        }
        @Override public void close()throws Exception{session.close();worker.join(2000);CompanionRole.release(owner);check(!worker.isAlive());}
    }
    private static void reply(Socket s,long seq,int active)throws Exception{
        s.getOutputStream().write(request(TOKEN,seq));byte[] b=new byte[48];new DataInputStream(s.getInputStream()).readFully(b);
        ByteBuffer v=ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN);check(v.getInt()==0x31503146&&v.getInt()==1);byte[] t=new byte[16];v.get(t);
        check(CompanionProtocol.same(t,TOKEN)&&v.getLong()==seq);int x=v.getInt(),y=v.getInt();check(v.getInt()==active&&v.getInt()==0);
        check(active==0?x==0&&y==0:x==16384&&y==65535);
    }
    private static void closed(Socket s)throws Exception{try{check(s.getInputStream().read()==-1);}catch(java.net.SocketException disconnected){}}
    /** The production final request-to-gate handoff, isolated from socket
     * scheduling. Even a fully received frame cannot open/renew the lease
     * after the original exchange deadline. */
    private static void pollBoundary()throws Exception{
        for(long extra:new long[]{-1,0,1}){
            for(boolean established:new boolean[]{false,true}){
                Object owner=new Object();CompanionGate gate=new CompanionGate();
                check(CompanionRole.reserve(owner,true));
                try(ServerSocketChannel server=ServerSocketChannel.open()){
                    long[] stamp={100};CompanionGate.Ticket t=gate.arm(owner,CODE,stamp[0]);
                    check(t!=null&&gate.claim(2000,CODE,stamp[0])==t);
                    CompanionWireSession session=new CompanionWireSession(gate,t,server,()->{
                        check(Thread.holdsLock(gate));return stamp[0];
                    },exact->{});
                    if(established)check(session.pollWithin(stamp[0],0)==CompanionProtocol.NEUTRAL);
                    stamp[0]=180+extra;
                    CompanionProtocol.Pointer pointer=session.pollWithin(100,established?1:0);
                    check((pointer!=null)==(extra<0));
                    if(established){
                        // The original last poll was at 100. Late requests do
                        // not keep the connection live at its 100ms TTL.
                        check(gate.status(owner,200)==(extra<0?CompanionGate.State.CONNECTED:CompanionGate.State.RETIRED));
                    }else{
                        check(gate.status(owner,stamp[0])==(extra<0?CompanionGate.State.CONNECTED:CompanionGate.State.CLAIMED));
                    }
                }finally{CompanionRole.release(owner);}
            }
        }
        Object owner=new Object();CompanionGate gate=new CompanionGate();check(CompanionRole.reserve(owner,true));
        try(ServerSocketChannel server=ServerSocketChannel.open()){
            long[] stamp={100};CompanionGate.Ticket t=gate.arm(owner,CODE,stamp[0]);
            check(t!=null&&gate.claim(2000,CODE,stamp[0])==t);
            CompanionWireSession session=new CompanionWireSession(gate,t,server,()->stamp[0],exact->{});
            check(session.pollWithin(-1,0)==null); // no negative start authority
            stamp[0]=99;check(session.pollWithin(100,0)==null); // no regressing exchange
            stamp[0]=100;check(gate.status(owner,stamp[0])==CompanionGate.State.CLAIMED);
            check(session.pollWithin(100,0)==CompanionProtocol.NEUTRAL);
            session.close();check(session.pollWithin(100,1)==null);
        }finally{CompanionRole.release(owner);}
    }
    public static void main(String[] args)throws Exception{
        if(args.length==1&&args[0].equals("fixture")){
            try(Fixture f=new Fixture()){
                System.out.println("PORT "+f.port);System.out.flush();
                long end=now()+2000,connected=-1;
                while(now()<end&&f.worker.isAlive()){
                    if(f.status()==CompanionGate.State.CONNECTED){
                        if(connected<0)connected=now();
                        long elapsed=now()-connected;
                        if(elapsed<260)f.touch(.25,1,true);
                        else if(elapsed<520)f.touch(0,0,false);
                        else{CompanionRole.release(f.owner);break;}
                    }
                    Thread.sleep(5);
                }
                f.retired();
            }
            return;
        }
        pollBoundary();
        try(Fixture f=new Fixture();Socket s=f.connect()){
            reply(s,1,0);f.touch(.25,1,true);reply(s,2,1);
            s.getOutputStream().write(request(TOKEN,2));closed(s);f.retired();
        }
        try(Fixture f=new Fixture();Socket s=f.connect()){
            byte[] wrong=TOKEN.clone();wrong[0]^=1;s.getOutputStream().write(request(wrong,1));closed(s);f.retired();
        }
        try(Fixture f=new Fixture();Socket s=f.connect()){
            byte[] q=request(TOKEN,1);
            for(byte b:q){try{s.getOutputStream().write(b);}catch(java.net.SocketException retired){break;}Thread.sleep(12);}
            closed(s);f.retired();
        }
        try(Fixture f=new Fixture();Socket s=f.connect()){
            reply(s,1,0);CompanionRole.release(f.owner);closed(s);f.retired();
        }
        System.out.println("F1_ACTUAL_WIRE_PASS");
    }
}
