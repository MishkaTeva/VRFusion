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
        Fixture()throws Exception{
            check(CompanionRole.reserve(owner,true));long stamp=now();
            CompanionGate.Ticket t=gate.arm(owner,CODE,stamp);check(t!=null&&gate.claim(2000,CODE,now())==t);
            ServerSocketChannel server=ServerSocketChannel.open();server.socket().bind(new InetSocketAddress(InetAddress.getByName("127.0.0.1"),0),1);
            port=server.socket().getLocalPort();session=new CompanionWireSession(gate,t,server,CompanionWireSessionTest::now,exact->check(exact.ticket==t));
            worker=new Thread(session);worker.start();
        }
        Socket connect()throws Exception{Socket s=new Socket("127.0.0.1",port);s.setSoTimeout(2000);s.setTcpNoDelay(true);return s;}
        void retired()throws Exception{worker.join(2000);check(!worker.isAlive());check(gate.status(owner,now())==CompanionGate.State.RETIRED);}
        @Override public void close()throws Exception{session.close();worker.join(2000);CompanionRole.release(owner);check(!worker.isAlive());}
    }
    private static void reply(Socket s,long seq,int active)throws Exception{
        s.getOutputStream().write(request(TOKEN,seq));byte[] b=new byte[48];new DataInputStream(s.getInputStream()).readFully(b);
        ByteBuffer v=ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN);check(v.getInt()==0x31503146&&v.getInt()==1);byte[] t=new byte[16];v.get(t);
        check(CompanionProtocol.same(t,TOKEN)&&v.getLong()==seq);int x=v.getInt(),y=v.getInt();check(v.getInt()==active&&v.getInt()==0);
        check(active==0?x==0&&y==0:x==16384&&y==65535);
    }
    private static void closed(Socket s)throws Exception{try{check(s.getInputStream().read()==-1);}catch(java.net.SocketException disconnected){}}
    public static void main(String[] args)throws Exception{
        if(args.length==1&&args[0].equals("fixture")){
            try(Fixture f=new Fixture()){
                System.out.println("PORT "+f.port);System.out.flush();
                long end=now()+2000,connected=-1;
                while(now()<end&&f.worker.isAlive()){
                    if(f.gate.status(f.owner,now())==CompanionGate.State.CONNECTED){
                        if(connected<0)connected=now();
                        long elapsed=now()-connected;
                        if(elapsed<260)f.gate.localTouch(f.owner,.25,1,true,now());
                        else if(elapsed<520)f.gate.localTouch(f.owner,0,0,false,now());
                        else{CompanionRole.release(f.owner);break;}
                    }
                    Thread.sleep(5);
                }
                f.retired();
            }
            return;
        }
        try(Fixture f=new Fixture();Socket s=f.connect()){
            reply(s,1,0);f.gate.localTouch(f.owner,.25,1,true,now());reply(s,2,1);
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
