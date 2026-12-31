package com.vrfusion.tracker;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.app.KeyguardManager;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.PowerManager;

/** Two strictly limited operations with separate local consent. ContentProvider.call does not enforce per-method
 * permissions: actual Binder calling UID is checked here, before any work.
 * No URI access, app/root calling identity, extras or caller-supplied key. */
public final class H2PairingProvider extends ContentProvider {
    @Override public boolean onCreate(){return true;}
    @Override public Bundle call(String method,String arg,Bundle extras){
        int uid=Binder.getCallingUid();
        if(CompanionRole.active()||uid!=H2PairingGate.SHELL_UID||extras!=null&&!extras.isEmpty())return null;
        if(!interactiveUnlocked())return null;
        if("open_h2_v1".equals(method)){
            // Separate explicit local video gesture is compulsory; this
            // supplies public scope and challenge on the selected shell route.
            int port=H2AndroidPairing.prepareVideo(uid,arg);if(port<=0||!interactiveUnlocked())return null;
            Bundle response=new Bundle();response.putInt("loopback_port",port);return response;
        }
        if(!"prepare_h2_v1".equals(method)||H2PairingGate.pin(arg)==null)return null;
        H2AndroidPairing.PublicIdentity result=H2AndroidPairing.prepare(uid,arg);
        if(result==null||!interactiveUnlocked())return null;
        Bundle response=new Bundle();response.putString("cert_der_hex",result.derHex);response.putString("cert_sha256",result.pin);return response;
    }
    private boolean interactiveUnlocked(){
        try{
            Context context=getContext();if(context==null)return false;
            PowerManager power=(PowerManager)context.getSystemService(Context.POWER_SERVICE);
            KeyguardManager keyguard=(KeyguardManager)context.getSystemService(Context.KEYGUARD_SERVICE);
            return power!=null&&power.isInteractive()&&keyguard!=null&&!keyguard.isKeyguardLocked();
        }catch(RuntimeException unavailable){return false;}
    }
    @Override public String getType(Uri uri){return null;}
    @Override public Cursor query(Uri uri,String[] columns,String selection,String[] args,String order){return null;}
    @Override public Uri insert(Uri uri,ContentValues values){return null;}
    @Override public int delete(Uri uri,String selection,String[] args){return 0;}
    @Override public int update(Uri uri,ContentValues values,String selection,String[] args){return 0;}
}
