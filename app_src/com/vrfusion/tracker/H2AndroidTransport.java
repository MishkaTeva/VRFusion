package com.vrfusion.tracker;

import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import java.io.IOException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import javax.net.ssl.KeyManager;

/** Real one-shot, local-confirmed H2 test transport. The separately authorized
 * Binder shell call provisions scope/challenge, then the Activity starts its
 * sole Gate owner. No LAN listener, persistent opt-in or unauthenticated offer. */
final class H2AndroidTransport implements H2SurfaceVideoSession.Connection {
    interface Start {boolean start(H2AndroidTransport transport,H2ProvisionedOffer offer);}
    final Object owner;
    private final String pcPin;
    private final H2AndroidIdentity identity;
    private final BooleanSupplier ownerLive;
    private final Start start;
    private final Consumer<H2AndroidTransport> retired;
    private final Handler main=new Handler(Looper.getMainLooper());
    private final long deadline=SystemClock.elapsedRealtime()+H2PairingGate.TTL_MS;
    private boolean closed,claimed;
    private H2ProvisionedOffer offer;
    private H2LoopbackEndpoint endpoint;
    H2AndroidTransport(H2PairingGate.Transfer<H2AndroidIdentity> transfer,BooleanSupplier ownerLive,Start start,Consumer<H2AndroidTransport> retired){
        this.owner=transfer.ticket.owner;this.pcPin=transfer.ticket.pcPin;this.identity=transfer.identity;
        this.ownerLive=ownerLive;this.start=start;this.retired=retired;
    }
    void expire(){main.postDelayed(this::close,H2PairingGate.TTL_MS);}
    boolean current(){
        synchronized(this){if(closed)return false;}
        boolean valid;try{valid=SystemClock.elapsedRealtime()<deadline&&ownerLive.getAsBoolean();}catch(RuntimeException unavailable){valid=false;}
        if(!valid){close();return false;}synchronized(this){return !closed;}
    }
    int prepare(int uid,String arg){
        if(uid!=H2PairingGate.SHELL_UID||!current())return 0;
        H2ProvisionedOffer next=H2ProvisionedOffer.parse(arg,pcPin);if(next==null)return 0;
        synchronized(this){if(closed||claimed)return 0;claimed=true;offer=next;}
        H2LoopbackEndpoint created=null;boolean success=false;
        try{
            long remaining=deadline-SystemClock.elapsedRealtime();
            created=H2LoopbackEndpoint.bind(this::current,remaining);
            synchronized(this){if(closed)return 0;endpoint=created;}
            FutureTask<Boolean> request=new FutureTask<>(()->current()&&start.start(this,next));
            if(!main.post(request)||!request.get(2,TimeUnit.SECONDS)||!current())return 0;
            int port=created.port();if(port<=0)return 0;success=true;return port;
        }catch(InterruptedException interrupted){Thread.currentThread().interrupt();return 0;}
        catch(Exception unavailable){return 0;}
        finally{if(!success){if(created!=null)created.close();close();}}
    }
    @Override public H2TlsChannel open()throws Exception{
        H2ProvisionedOffer selected;H2LoopbackEndpoint socket;
        synchronized(this){selected=offer;socket=endpoint;}
        if(selected==null||socket==null||!current())throw new IOException("H2 transport not ready");
        H2TlsChannel.Attempt attempt=new H2TlsChannel.Attempt(H2TlsChannel.Role.PHONE,selected.scope,selected.challenge,
                s->current()&&socket.current()&&selected.scope.matches(s),new KeyManager[]{identity.manager()},H2TlsChannel.pin(identity.leaf),selected.pcPinBytes());
        return socket.open(attempt);
    }
    @Override public void close(){
        H2LoopbackEndpoint socket;
        synchronized(this){if(closed)return;closed=true;socket=endpoint;endpoint=null;}
        H2AndroidPairing.retireTransport(this,identity,socket);
        main.post(()->retired.accept(this));
    }
}
