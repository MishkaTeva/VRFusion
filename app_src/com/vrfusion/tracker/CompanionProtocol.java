package com.vrfusion.tracker;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.security.MessageDigest;

/** F1 pointer-only wire. No IMU, audio, configuration or input actions. */
final class CompanionProtocol {
    static final int REQUEST_MAGIC=0x31513146,REPLY_MAGIC=0x31503146,VERSION=1;
    static final int REQUEST_BYTES=32,REPLY_BYTES=48,MAX=65535;
    static byte[] token(String text){
        if(text==null||text.length()!=32)return null;
        byte[] out=new byte[16];boolean nonzero=false;
        for(int i=0;i<16;i++){
            int a=hex(text.charAt(i*2)),b=hex(text.charAt(i*2+1));if(a<0||b<0)return null;
            out[i]=(byte)(a*16+b);nonzero|=out[i]!=0;
        }
        return nonzero?out:null;
    }
    private static int hex(char c){return c>='0'&&c<='9'?c-'0':c>='a'&&c<='f'?c-'a'+10:-1;}
    static boolean same(byte[] a,byte[] b){return a!=null&&b!=null&&a.length==16&&b.length==16&&MessageDigest.isEqual(a,b);}
    static final class Pointer {
        final int x,y;final boolean active;
        private Pointer(int x,int y,boolean active){this.x=x;this.y=y;this.active=active;}
    }
    static final Pointer NEUTRAL=new Pointer(0,0,false);
    static Pointer pointer(double x,double y,boolean active){
        if(!active||!Double.isFinite(x)||!Double.isFinite(y)||x<0||x>1||y<0||y>1)return NEUTRAL;
        return new Pointer((int)Math.round(x*MAX),(int)Math.round(y*MAX),true);
    }
    static long request(byte[] bytes,byte[] expected,long previous){
        if(bytes==null||bytes.length!=REQUEST_BYTES||previous<0||previous==Long.MAX_VALUE)return 0;
        ByteBuffer b=ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN);
        if(b.getInt()!=REQUEST_MAGIC||b.getInt()!=VERSION)return 0;
        byte[] challenge=new byte[16];b.get(challenge);long seq=b.getLong();
        return same(challenge,expected)&&seq==previous+1?seq:0;
    }
    static byte[] response(byte[] expected,long sequence,Pointer p){
        if(expected==null||expected.length!=16||sequence<=0||p==null)throw new IllegalArgumentException("invalid companion receipt");
        return ByteBuffer.allocate(REPLY_BYTES).order(ByteOrder.LITTLE_ENDIAN).putInt(REPLY_MAGIC).putInt(VERSION).put(expected).putLong(sequence)
                .putInt(p.x).putInt(p.y).putInt(p.active?1:0).putInt(0).array();
    }
}
