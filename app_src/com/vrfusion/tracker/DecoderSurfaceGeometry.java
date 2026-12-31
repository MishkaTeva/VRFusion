package com.vrfusion.tracker;

/** Local, strictly read-only visible geometry of a selected decoder buffer.
 * A Surface submission is not a displayed frame or a negotiated H2 ACK. */
final class DecoderSurfaceGeometry {
    interface Keys { boolean contains(String key); int integer(String key); }
    static final class Size {
        final int width,height;
        Size(int width,int height){this.width=width;this.height=height;}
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
            if(mask==0)return new Size(width,height);
            if(mask!=15||values[0]<0||values[1]<0||values[2]<values[0]||values[3]<values[1]
                    ||values[2]>=width||values[3]>=height)return null;
            return new Size(values[2]-values[0]+1,values[3]-values[1]+1);
        }catch(RuntimeException unavailable){return null;}
    }

    static final class Window {
        static final long PROBE_INTERVAL_MS=500L, MAX_AGE_MS=1500L;
        static final class Probe { private final long at;private Probe(long at){this.at=at;} }
        private final Object peerOutput,accepted;
        private long writeClock=-1L,readClock=-1L,lastProbe=-1L,publishedAt=-1L;
        private boolean retired;
        private Probe pending;
        private Size size;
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
        synchronized void complete(Probe probe,long now,Size result){
            if(retired||probe==null||probe!=pending)return;
            pending=null;
            if(now<writeClock||now<probe.at){retire();return;}
            writeClock=now;
            if(result!=null&&now-probe.at<MAX_AGE_MS){size=result;publishedAt=probe.at;}
        }
        synchronized void invalidate(){pending=null;size=null;publishedAt=-1L;}
        synchronized void retire(){retired=true;invalidate();}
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
