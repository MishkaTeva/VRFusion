package com.vrfusion.tracker;

/** Local, strictly read-only visible geometry of a selected decoder buffer.
 * A Surface submission is not a displayed frame or a negotiated H2 ACK. */
final class DecoderSurfaceGeometry {
    interface Keys { boolean contains(String key); int integer(String key); }
    static final class Size {
        final int width,height;
        final boolean sdr;
        Size(int width,int height){this(width,height,false);}
        Size(int width,int height,boolean sdr){this.width=width;this.height=height;this.sdr=sdr;}
    }
    private static final String[] CROP={"crop-left","crop-top","crop-right","crop-bottom"};
    private DecoderSurfaceGeometry(){}

    // All four crop coordinates or none. Never repair malformed evidence with
    // the configured resolution, guessed crop edges or previous format data.
    static Size read(Keys keys){
        try {
            if(keys==null||!keys.contains("width")||!keys.contains("height"))return null;
            int width=keys.integer("width"),height=keys.integer("height");
            if(width<=0||height<=0||width>4096||height>4096)return null;
            int mask=0;int[] values=new int[4];
            for(int i=0;i<4;i++)if(keys.contains(CROP[i])){mask|=1<<i;values[i]=keys.integer(CROP[i]);}
            // Android COLOR_TRANSFER_SDR_VIDEO = 3. Unknown or HDR is not
            // authority for an optional local SDR-only display overlay.
            boolean sdr=false;
            try{sdr=keys.contains("color-transfer")&&keys.integer("color-transfer")==3
                    &&!keys.contains("hdr-static-info")&&!keys.contains("hdr10-plus-info");}
            catch(RuntimeException unknown){/* preserve geometry, not color proof */}
            return layout(width,height,mask,values[0],values[1],values[2],values[3],sdr);
        }catch(RuntimeException unavailable){return null;}
    }

    /** The same crop contract serves stream layout and sampled submitted output.
     * Presence is separate from value: a malformed present edge is not absent. */
    static Size layout(int width,int height,int cropMask,int left,int top,int right,int bottom,boolean sdr){
        if(width<=0||height<=0||width>4096||height>4096)return null;
        if(cropMask==0)return new Size(width,height,sdr);
        if(cropMask!=15||left<0||top<0||right<left||bottom<top||right>=width||bottom>=height)return null;
        return new Size(right-left+1,bottom-top+1,sdr);
    }

    static final class Window {
        static final long PROBE_INTERVAL_MS=500L, MAX_AGE_MS=1500L;
        static final class Probe { private final long at;private Probe(long at){this.at=at;} }
        static final class LayoutUpdate {
            final Size size;
            private LayoutUpdate(Size size){this.size=size;}
        }
        private final Object peerOutput,accepted;
        private long writeClock=-1L,readClock=-1L,lastProbe=-1L,publishedAt=-1L;
        private boolean retired;
        private Probe pending;
        private LayoutUpdate latestLayout;
        private boolean layoutClaimed,layoutAwaitingSubmission;
        private Size size,visualSize;
        private long visualAt=-1L;
        Window(Object peerOutput,Object accepted){this.peerOutput=peerOutput;this.accepted=accepted;}
        boolean matches(Object peerOutput,Object accepted){return this.peerOutput!=null&&this.accepted!=null
                &&this.peerOutput==peerOutput&&this.accepted==accepted;}
        // A probe is issued only on a buffer chosen for Surface submission.
        // Readback need not happen every frame; a slow call cannot renew its age.
        synchronized Probe begin(long now){
            if(retired)return null;
            if(now<0||now<writeClock){retire();return null;}
            writeClock=now;
            if(pending!=null||(lastProbe>=0&&now-lastProbe<PROBE_INTERVAL_MS))return null;
            size=null;publishedAt=-1L;lastProbe=now;
            pending=new Probe(now);return pending;
        }
        synchronized LayoutUpdate complete(Probe probe,long now,Size result){
            if(retired||probe==null||probe!=pending)return null;
            pending=null;
            if(now<writeClock||now<probe.at){retire();return null;}
            writeClock=now;
            visualSize=null;visualAt=-1L;
            if(result!=null&&now-probe.at<MAX_AGE_MS){size=result;publishedAt=probe.at;
                if(result.sdr){visualSize=result;visualAt=probe.at;}
                // A codec flush need not emit a new format event. Re-arm only
                // from the next actual submitted buffer's exact timely readback.
                if(layoutAwaitingSubmission)return offerLayout(result);
            }
            return null;
        }
        // Layout callbacks may wait on the UI looper. Only the newest exact
        // format for this decoder/peer may be consumed, and at most once.
        synchronized LayoutUpdate offerLayout(Size value){
            layoutAwaitingSubmission=false;layoutClaimed=false;
            return latestLayout=retired||value==null?null:new LayoutUpdate(value);
        }
        synchronized boolean layoutCurrent(LayoutUpdate update){return !retired&&update!=null&&latestLayout==update;}
        synchronized boolean claimLayout(LayoutUpdate update){
            if(!layoutCurrent(update)||layoutClaimed)return false;
            layoutClaimed=true;
            return true;
        }
        synchronized void invalidate(){pending=null;size=null;publishedAt=-1L;visualSize=null;visualAt=-1L;
            latestLayout=null;layoutClaimed=false;layoutAwaitingSubmission=false;}
        synchronized void flushed(){
            // Preserve a previously applied layout. Only a queued update that
            // never won UI dispatch needs re-observation after this flush.
            boolean retry=layoutAwaitingSubmission||(latestLayout!=null&&!layoutClaimed);
            invalidate();layoutAwaitingSubmission=!retired&&retry;
        }
        synchronized void retire(){retired=true;invalidate();}
        // During the next metadata query, use only the last exact SDR
        // receipt for a short fixed interval. A failed query/format change,
        // peer replacement or clock regression removes it immediately.
        synchronized Size currentVisual(long now){
            if(retired)return null;
            if(now<0||now<readClock){retire();return null;}
            readClock=now;
            return visualSize!=null&&now>=visualAt&&now-visualAt<750L?visualSize:null;
        }
        synchronized Size current(long now){
            if(retired)return null;
            if(now<0||now<readClock){retire();return null;}
            readClock=now;
            // UI may have sampled its clock just before the decoder publishes.
            // A future receipt is unavailable, not a basis to clear a new one.
            if(size==null||now<publishedAt)return null;
            if(now-publishedAt>=MAX_AGE_MS){size=null;publishedAt=-1L;return null;}
            return size;
        }
    }
}
