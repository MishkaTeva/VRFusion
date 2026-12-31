package com.vrfusion.tracker;

import android.app.KeyguardManager;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.PowerManager;

/** Dedicated one-verb provider: exact local gesture and actual shell UID.
 * Nothing in this provider can start HMD, IMU, decoder, audio or OS input. */
public final class CompanionProvider extends ContentProvider {
    @Override public boolean onCreate(){return true;}
    @Override public Bundle call(String method,String arg,Bundle extras){
        int uid=Binder.getCallingUid();
        if(uid!=CompanionGate.SHELL||!"open_f1_pointer_v1".equals(method)||extras!=null&&!extras.isEmpty()||!interactiveUnlocked(getContext()))return null;
        CompanionTransport.Offer offer=CompanionTransport.open(uid,arg);
        if(offer==null)return null;
        if(!interactiveUnlocked(getContext())){CompanionTransport.retire(offer.ticket);return null;}
        Bundle out=new Bundle();out.putInt("companion_port",offer.port);return out;
    }
    static boolean interactiveUnlocked(Context context){
        try{
            if(context==null)return false;
            PowerManager power=(PowerManager)context.getSystemService(Context.POWER_SERVICE);
            KeyguardManager keyguard=(KeyguardManager)context.getSystemService(Context.KEYGUARD_SERVICE);
            return power!=null&&power.isInteractive()&&keyguard!=null&&!keyguard.isKeyguardLocked();
        }catch(RuntimeException unavailable){return false;}
    }
    @Override public String getType(Uri uri){return null;}
    @Override public Cursor query(Uri uri,String[] projection,String selection,String[] args,String sort){return null;}
    @Override public Uri insert(Uri uri,ContentValues values){return null;}
    @Override public int delete(Uri uri,String selection,String[] args){return 0;}
    @Override public int update(Uri uri,ContentValues values,String selection,String[] args){return 0;}
}
