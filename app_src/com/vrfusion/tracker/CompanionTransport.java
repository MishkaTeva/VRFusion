package com.vrfusion.tracker;

import android.os.SystemClock;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.nio.channels.ServerSocketChannel;

/** A single local phone-loopback companion connection. The ADB-selected PC
 * must present the exact locally entered challenge. No network listener on
 * Wi-Fi, service/decoder/IMU/audio calls, actions or auto-reconnect. */
final class CompanionTransport {
    private static final Object LOCK=new Object();
    private static final CompanionGate GATE=new CompanionGate();
    private static CompanionWireSession current;
    static final class Offer {
        final int port;final CompanionGate.Ticket ticket;
        Offer(int port,CompanionGate.Ticket ticket){this.port=port;this.ticket=ticket;}
    }
    private static long now(){return SystemClock.elapsedRealtime();}
    static boolean arm(Object owner,String challenge){synchronized(LOCK){synchronized(GATE){return GATE.arm(owner,challenge,now())!=null;}}}
    static CompanionGate.State status(Object owner){synchronized(GATE){return GATE.status(owner,now());}}
    static void touch(Object owner,double x,double y,boolean active){synchronized(GATE){GATE.localTouch(owner,x,y,active,now());}}
    static void cancel(Object owner){
        synchronized(LOCK){synchronized(GATE){GATE.cancel(owner);}if(current!=null&&current.ticket.owner==owner){current.close();current=null;}}
    }
    static void retire(CompanionGate.Ticket exact){
        synchronized(LOCK){synchronized(GATE){GATE.retire(exact);}if(current!=null&&current.ticket==exact){current.close();current=null;}}
    }
    static Offer open(int uid,String code){
        synchronized(LOCK){
            if(current!=null)return null;
            CompanionGate.Ticket t;synchronized(GATE){t=GATE.claim(uid,code,now());}if(t==null)return null;
            CompanionWireSession attempt=null;
            try{
                ServerSocketChannel server=ServerSocketChannel.open();
                attempt=new CompanionWireSession(GATE,t,server,CompanionTransport::now,CompanionTransport::finished);
                server.socket().bind(new InetSocketAddress(InetAddress.getByName("127.0.0.1"),0),1);
                synchronized(GATE){if(!GATE.live(t,now()))throw new IllegalStateException("retired companion");}
                current=attempt;int port=server.socket().getLocalPort();
                new Thread(attempt,"VRFusion companion pointer").start();return new Offer(port,t);
            }catch(Exception unavailable){if(attempt!=null)attempt.close();if(current==attempt)current=null;synchronized(GATE){GATE.retire(t);}return null;}
        }
    }
    private static void finished(CompanionWireSession exact){
        synchronized(LOCK){if(current==exact)current=null;}
    }
}