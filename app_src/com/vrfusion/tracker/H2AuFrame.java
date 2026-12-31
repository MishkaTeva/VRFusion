package com.vrfusion.tracker;

import java.io.IOException;
import java.io.InputStream;
import java.util.HashMap;
import java.util.Map;

/** Dedicated H2 AU framing, never sniffed on legacy Annex-B. Authentication
 * and decoder ownership remain external requirements. No header IDR flag. */
final class H2AuFrame {
    static final int MAX_PAYLOAD=2*1024*1024, HEADER_BYTES=16;
    // Return the positive PTS actually passed to a successful complete-AU
    // queueInputBuffer, or zero on failure. Never fabricate it from output count.
    interface Submit { long complete(long ordinal, byte[] au, int length, boolean startup); }
    private H2AuFrame(){}

    private static int code(byte[] a,int i,int n){
        if(n-i<3||a[i]!=0||a[i+1]!=0)return 0;
        return a[i+2]==1?3:n-i>=4&&a[i+2]==0&&a[i+3]==1?4:0;
    }
    /** Structural one-picture validation matching the native SDR subset;
     * not full RBSP decoding, geometry proof, authentication or HDR detection. */
    static boolean validPayload(int codec,byte[] a,int n,boolean startup){
        if(a==null||n<5||n>a.length||n>MAX_PAYLOAD||(codec!=1&&codec!=2)||code(a,0,n)==0)return false;
        int headers=0,pictureType=-1,terminal=0;
        boolean aud=false;
        for(int i=0;i<n;){
            int sc=code(a,i,n);if(sc==0)return false;
            int h=i+sc,next=h;while(next<n&&code(a,next,n)==0)next++;
            int end=next;while(end>h&&a[end-1]==0)end--;
            int len=end-h;if(len<(codec==1?1:2)||(a[h]&0x80)!=0)return false;
            int type=codec==1?a[h]&31:(a[h]>>>1)&63;
            if(codec==2&&((a[h]&1)!=0||(a[h+1]&0xf8)!=0||(a[h+1]&7)==0))return false;
            int eos=codec==1?10:36,eob=eos+1;
            if(terminal==eob||(terminal==eos&&type!=eob&&!(codec==1&&type==12)))return false;
            if(type==eos||type==eob){
                if(pictureType<0||len!=(codec==1?1:2)||(codec==1?(a[h]&0x60)!=0:(a[h+1]&7)!=1))return false;
                terminal=type;i=next;continue;
            }
            if(len<(codec==1?2:3))return false;
            if(codec==1?(type==0||type>12||type>=2&&type<=4):type>=22&&type<=31||type>40)return false;
            boolean delimiter=type==(codec==1?9:35);
            boolean prefix=codec==1?type>=6&&type<=9:type>=32&&type<=35||type==39;
            if(pictureType>=0&&prefix||delimiter&&aud)return false;
            aud|=delimiter;
            if(codec==1){if(type==7)headers|=1;else if(type==8)headers|=2;}
            else if(type>=32&&type<=34)headers|=1<<(type-32);
            boolean vcl=codec==1?type==1||type==5:type<=21;
            if(vcl){
                boolean first=(a[h+(codec==1?1:2)]&0x80)!=0;
                boolean idr=codec==1?type==5:type==19||type==20;
                if(codec==1&&idr&&(a[h]&0x60)==0)return false;
                if(pictureType<0){if(!first||startup&&(!idr||headers!=(codec==1?3:7)))return false;}
                else if(first||pictureType!=type)return false;
                pictureType=type;
            }
            i=next;
        }
        return pictureType>=0;
    }

    /** One reader per externally verified lifetime. Any truncation, invalid
     * frame, or unsuccessful codec submission retires the whole reader.
     * Submit returns the actual PTS only after queueInputBuffer succeeds.
     * A selected output consumes its exact PTS once, after buffer release.
     * All operations must serialize on the same decoder owner. */
    static final class Reader {
        private static final int MAX_PENDING=32;
        private final int codec;
        private final InputStream in;
        private final byte[] header=new byte[HEADER_BYTES];
        private final Map<Long,Long> pending=new HashMap<>();
        private long ordinal,lastPts;
        private boolean retired,busy;
        Reader(int codec,InputStream in){if(codec!=1&&codec!=2||in==null)throw new IllegalArgumentException();this.codec=codec;this.in=in;}
        boolean retired(){return retired;}
        void retire(){retired=true;pending.clear();}
        /** Call for picture outputs only, not format/config notifications.
         * Dropped pictures consume their PTS without generating visible ACKs.
         * Unknown/duplicate output fails closed; no ordinal guessing. */
        long released(long pts,boolean rendered){
            if(retired)return 0;
            if(busy){retire();return 0;}
            Long admitted=pending.remove(pts);
            if(admitted==null){retire();return 0;}
            return rendered?admitted:0;
        }
        private boolean all(byte[] target)throws IOException{
            int at=0;while(at<target.length){int n=in.read(target,at,target.length-at);if(n<=0||n>target.length-at)return false;at+=n;}return true;
        }
        boolean next(Submit submit)throws IOException{
            if(retired)return false;
            if(busy){retire();return false;}
            busy=true;
            boolean accepted=false;
            try{
                if(submit==null||ordinal==Long.MAX_VALUE||pending.size()>=MAX_PENDING||!all(header)||header[0]!='H'||header[1]!='2'||header[2]!='A'||header[3]!='1')return false;
                long length=0,next=0;
                for(int i=4;i<8;i++)length=length<<8|(header[i]&255);
                for(int i=8;i<16;i++)next=next<<8|(header[i]&255);
                if(length<1||length>MAX_PAYLOAD||next!=ordinal+1)return false;
                byte[] data=new byte[(int)length];
                if(!all(data)||retired||!validPayload(codec,data,data.length,ordinal==0))return false;
                long pts=submit.complete(next,data,data.length,ordinal==0);
                if(retired||pts<=lastPts)return false;
                pending.put(pts,next);lastPts=pts;ordinal=next;accepted=true;return true;
            }finally{busy=false;if(!accepted)retire();}
        }
    }
}
