package com.vrfusion.tracker;

import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/** Local gesture to ADB shell public-certificate rendezvous. A distinct
 * subsequent local gesture can transfer the prepared key to one bounded
 * H2 test transport; no persistent setting or automatic activation. */
final class H2AndroidPairing {
    private static final H2PairingGate<H2AndroidIdentity> GATE=new H2PairingGate<>();
    private static final ExecutorService KEYS=Executors.newSingleThreadExecutor(r->{Thread t=new Thread(r,"h2-pairing-key");t.setDaemon(true);return t;});
    private static final Handler MAIN=new Handler(Looper.getMainLooper());
    private static final AtomicReference<H2AndroidTransport> STREAM=new AtomicReference<>();
    private H2AndroidPairing(){}
    static boolean arm(Object owner,String pcPin){
        if(Looper.myLooper()!=Looper.getMainLooper())return false;
        if(STREAM.get()!=null)return false;
        cancel(owner);
        H2PairingGate.Ticket ticket=GATE.arm(owner,pcPin,SystemClock.elapsedRealtime());
        if(ticket==null)return false;
        MAIN.postDelayed(()->dispose(GATE.retire(ticket)),H2PairingGate.TTL_MS);
        return true;
    }
    static void cancel(Object owner){dispose(GATE.cancel(owner));H2AndroidTransport stream=STREAM.get();if(stream!=null&&stream.owner==owner)stream.close();}
    static H2PairingGate.Status status(Object owner){return GATE.status(owner,SystemClock.elapsedRealtime());}
    static H2AndroidTransport armVideo(Object owner,BooleanSupplier current,H2AndroidTransport.Start start,Consumer<H2AndroidTransport> retired){
        if(Looper.myLooper()!=Looper.getMainLooper()||current==null||start==null||retired==null||STREAM.get()!=null)return null;
        H2PairingGate.Transfer<H2AndroidIdentity> transfer=GATE.transfer(owner,SystemClock.elapsedRealtime());if(transfer==null)return null;
        H2AndroidTransport stream=new H2AndroidTransport(transfer,current,start,retired);
        if(!STREAM.compareAndSet(null,stream)){dispose(transfer.identity);return null;}
        stream.expire();return stream;
    }
    static int prepareVideo(int uid,String arg){H2AndroidTransport stream=STREAM.get();return stream==null?0:stream.prepare(uid,arg);}
    static void retireTransport(H2AndroidTransport exact,H2AndroidIdentity identity,H2LoopbackEndpoint socket){
        // Main-thread cancellation revokes immediately, then closes the raw
        // socket and retires its key on the single owned background worker.
        KEYS.execute(()->{if(socket!=null)socket.close();close(identity);});STREAM.compareAndSet(exact,null);
    }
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
