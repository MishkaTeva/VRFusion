package com.vrfusion.tracker;

import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;

/** Local gesture to ADB shell public-certificate rendezvous only. No listener,
 * decoder, network route, persistent settings, or enabled downscale. */
final class H2AndroidPairing {
    private static final H2PairingGate<H2AndroidIdentity> GATE=new H2PairingGate<>();
    private static final ExecutorService KEYS=Executors.newSingleThreadExecutor(r->{Thread t=new Thread(r,"h2-pairing-key");t.setDaemon(true);return t;});
    private static final Handler MAIN=new Handler(Looper.getMainLooper());
    private H2AndroidPairing(){}
    static boolean arm(Object owner,String pcPin){
        if(Looper.myLooper()!=Looper.getMainLooper())return false;
        cancel(owner);
        H2PairingGate.Ticket ticket=GATE.arm(owner,pcPin,SystemClock.elapsedRealtime());
        if(ticket==null)return false;
        MAIN.postDelayed(()->dispose(GATE.retire(ticket)),H2PairingGate.TTL_MS);
        return true;
    }
    static void cancel(Object owner){dispose(GATE.cancel(owner));}
    static H2PairingGate.Status status(Object owner){return GATE.status(owner,SystemClock.elapsedRealtime());}
    private static void dispose(H2AndroidIdentity identity){if(identity!=null)KEYS.execute(()->close(identity));}
    private static void close(H2AndroidIdentity identity){try{identity.close();}catch(Exception ignored){/* isolated alias swept on next explicit attempt */}}
    static final class PublicIdentity {
        final String derHex,pin;
        PublicIdentity(String derHex,String pin){this.derHex=derHex;this.pin=pin;}
    }
    static String hex(byte[] bytes){
        char[] result=new char[bytes.length*2];String digits="0123456789abcdef";
        for(int i=0;i<bytes.length;i++){int b=bytes[i]&255;result[2*i]=digits.charAt(b>>>4);result[2*i+1]=digits.charAt(b&15);}
        return new String(result);
    }
    static PublicIdentity prepare(int uid,String pcPin){
        H2PairingGate.Ticket ticket=GATE.claim(uid,pcPin,SystemClock.elapsedRealtime());
        if(ticket==null)return null;
        try{
            PublicIdentity response=KEYS.submit(()->{
                if(!GATE.active(ticket,SystemClock.elapsedRealtime()))return null;
                H2AndroidIdentity identity=H2AndroidIdentity.create();boolean retained=false;
                try{
                    byte[] der=identity.leaf.getEncoded();if(der.length==0||der.length>4096)return null;
                    PublicIdentity result=new PublicIdentity(hex(der),hex(H2TlsChannel.pin(identity.leaf)));
                    retained=GATE.publish(ticket,identity,SystemClock.elapsedRealtime());
                    return retained?result:null;
                }finally{if(!retained)close(identity);}
            }).get(8,TimeUnit.SECONDS);
            if(response!=null&&GATE.active(ticket,SystemClock.elapsedRealtime()))return response;
        }catch(InterruptedException interrupted){Thread.currentThread().interrupt();}
        catch(Exception unavailable){/* no certificate or exception details to caller */}
        dispose(GATE.retire(ticket));return null;
    }
}
