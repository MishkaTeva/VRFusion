package com.vrfusion.tracker;

import java.util.HashMap;
import java.util.Map;

public final class DecoderSurfaceGeometryTest {
    private static final class Fake implements DecoderSurfaceGeometry.Keys {
        final Map<String,Integer> values=new HashMap<>();
        Fake(int w,int h){values.put("width",w);values.put("height",h);}
        public boolean contains(String key){return values.containsKey(key);}
        public int integer(String key){return values.get(key);}
    }
    private static void check(boolean value){if(!value)throw new AssertionError("geometry contract");}
    private static void size(DecoderSurfaceGeometry.Size s,int w,int h){check(s!=null&&s.width==w&&s.height==h);}
    private static void layoutEvidence(){
        // Missing crop metadata is legitimate; partial or unreadable present
        // edges must not be repaired into a different aspect ratio or padded frame.
        for(int mask=0;mask<=15;mask++){
            DecoderSurfaceGeometry.Size direct=DecoderSurfaceGeometry.layout(2176,1088,mask,8,4,2167,1083,false);
            if(mask==0)size(direct,2176,1088);
            else if(mask==15)size(direct,2160,1080);
            else check(direct==null);
        }
        check(DecoderSurfaceGeometry.layout(2160,1080,1,Integer.MIN_VALUE,0,2159,1079,false)==null);
        check(DecoderSurfaceGeometry.layout(2160,1080,15,0,0,Integer.MIN_VALUE,1079,false)==null);
        check(DecoderSurfaceGeometry.layout(2160,1080,15,0,0,2160,1079,false)==null);
        check(DecoderSurfaceGeometry.layout(2160,1080,15,0,1,2159,0,false)==null);
        check(DecoderSurfaceGeometry.layout(2160,1080,16,0,0,2159,1079,false)==null);
        check(DecoderSurfaceGeometry.layout(4097,1080,0,0,0,0,0,false)==null);
        check(DecoderSurfaceGeometry.layout(2160,Integer.MIN_VALUE,0,0,0,0,0,false)==null);
        size(DecoderSurfaceGeometry.layout(2160,1080,15,0,0,2159,1079,false),2160,1080);
        Fake malformed=new Fake(2160,1080);malformed.values.put("crop-left",null);
        check(DecoderSurfaceGeometry.read(malformed)==null);
    }
    private static void queuedLayouts(){
        Object peer=new Object(),accepted=new Object();
        DecoderSurfaceGeometry.Size old=DecoderSurfaceGeometry.layout(1440,720,0,0,0,0,0,false);
        DecoderSurfaceGeometry.Size fresh=DecoderSurfaceGeometry.layout(2176,1088,15,8,4,2167,1083,false);
        DecoderSurfaceGeometry.Window decoder1=new DecoderSurfaceGeometry.Window(peer,accepted);
        DecoderSurfaceGeometry.Window.LayoutUpdate delayed=decoder1.offerLayout(old);
        DecoderSurfaceGeometry.Window.LayoutUpdate newest=decoder1.offerLayout(fresh);
        check(!decoder1.claimLayout(delayed)&&!decoder1.layoutCurrent(delayed));
        check(decoder1.claimLayout(newest)&&decoder1.layoutCurrent(newest)&&newest.size==fresh);
        check(!decoder1.claimLayout(newest)); // duplicate UI dispatch cannot replay
        DecoderSurfaceGeometry.Window.LayoutUpdate malformedReplaces=decoder1.offerLayout(old);
        decoder1.invalidate(); // invalid static FORMAT_CHANGED revokes pending valid evidence
        check(!decoder1.claimLayout(malformedReplaces)&&!decoder1.layoutCurrent(malformedReplaces));
        check(decoder1.offerLayout(null)==null);
        DecoderSurfaceGeometry.Window.LayoutUpdate retired=decoder1.offerLayout(old);
        decoder1.retire();
        DecoderSurfaceGeometry.Window decoder2=new DecoderSurfaceGeometry.Window(peer,accepted);
        // Recovery can preserve the same TCP peer and accepted lifetime, but
        // the old codec's queued callback cannot mutate the replacement layout.
        check(decoder1.matches(peer,accepted)&&decoder2.matches(peer,accepted));
        check(!decoder1.claimLayout(retired)&&!decoder1.layoutCurrent(retired)&&decoder1.offerLayout(fresh)==null);
        DecoderSurfaceGeometry.Window.LayoutUpdate replacement=decoder2.offerLayout(fresh);
        check(!decoder2.claimLayout(retired)&&decoder2.claimLayout(replacement));

        DecoderSurfaceGeometry.Window.LayoutUpdate beforeFlush=decoder2.offerLayout(old);
        DecoderSurfaceGeometry.Window.Probe beforeFlushProbe=decoder2.begin(100);
        decoder2.flushed();
        check(!decoder2.claimLayout(beforeFlush)&&!decoder2.layoutCurrent(beforeFlush));
        check(decoder2.complete(beforeFlushProbe,101,old)==null); // revoked pre-flush readback
        DecoderSurfaceGeometry.Window.Probe unavailable=decoder2.begin(600);
        check(decoder2.complete(unavailable,601,null)==null);
        DecoderSurfaceGeometry.Window.Probe expired=decoder2.begin(1100);
        check(decoder2.complete(expired,2600,old)==null);
        // Same codec need not deliver another FORMAT_CHANGED after flush.
        // Only a valid, timely post-flush Surface submission can re-arm layout.
        DecoderSurfaceGeometry.Window.Probe real=decoder2.begin(2601);
        DecoderSurfaceGeometry.Window.LayoutUpdate restored=decoder2.complete(real,2602,fresh);
        check(restored!=null&&restored.size==fresh&&decoder2.claimLayout(restored));
        DecoderSurfaceGeometry.Window.Probe later=decoder2.begin(3101);
        check(decoder2.complete(later,3102,fresh)==null); // no recurring UI updates from diagnostics
        decoder2.flushed();
        DecoderSurfaceGeometry.Window.Probe pending=decoder2.begin(3601);
        decoder2.invalidate(); // new format event supersedes pending flush fallback
        DecoderSurfaceGeometry.Window.LayoutUpdate format=decoder2.offerLayout(old);
        check(decoder2.complete(pending,3602,fresh)==null&&decoder2.claimLayout(format));
        decoder2.flushed(); // already-applied layout doesn't create extra UI work
        DecoderSurfaceGeometry.Window.Probe applied=decoder2.begin(4101);
        check(decoder2.complete(applied,4102,old)==null);
        decoder2.retire();decoder2.flushed();
        check(decoder2.begin(4601)==null&&!decoder2.layoutCurrent(format));
    }
    public static void main(String[] args){
        layoutEvidence();
        queuedLayouts();
        Fake f=new Fake(2176,1088);
        size(DecoderSurfaceGeometry.read(f),2176,1088);
        f.values.put("crop-left",0);check(DecoderSurfaceGeometry.read(f)==null);
        f.values.put("crop-top",0);f.values.put("crop-right",2159);check(DecoderSurfaceGeometry.read(f)==null);
        f.values.put("crop-bottom",1079);size(DecoderSurfaceGeometry.read(f),2160,1080);
        f.values.put("crop-right",2176);check(DecoderSurfaceGeometry.read(f)==null);
        f.values.put("crop-right",Integer.MAX_VALUE);check(DecoderSurfaceGeometry.read(f)==null);
        f.values.put("crop-right",1439);f.values.put("crop-bottom",719);size(DecoderSurfaceGeometry.read(f),1440,720);
        f.values.put("width",0);check(DecoderSurfaceGeometry.read(f)==null);
        f.values.put("width",4097);check(DecoderSurfaceGeometry.read(f)==null);
        f.values.put("width",null);check(DecoderSurfaceGeometry.read(f)==null);
        final DecoderSurfaceGeometry.Size valid=DecoderSurfaceGeometry.read(new Fake(1440,720));
        Object peer=new Object(),accepted=new Object();
        DecoderSurfaceGeometry.Window w=new DecoderSurfaceGeometry.Window(peer,accepted);
        check(w.matches(peer,accepted)&&!w.matches(peer,new Object())&&!w.matches(new Object(),accepted));
        DecoderSurfaceGeometry.Window.Probe first=w.begin(100);check(first!=null&&w.begin(101)==null);
        check(w.current(101)==null);w.complete(first,102,valid);
        size(w.current(102),1440,720);size(w.current(599),1440,720);
        check(w.begin(599)==null);
        DecoderSurfaceGeometry.Window.Probe second=w.begin(600);check(second!=null&&w.current(600)==null);
        w.invalidate();w.complete(second,601,valid);check(w.current(601)==null); // format/owner changed
        DecoderSurfaceGeometry.Window.Probe third=w.begin(1100);check(third!=null);
        w.complete(third,2600,valid);check(w.current(2600)==null); // actual readback took too long
        DecoderSurfaceGeometry.Window.Probe fourth=w.begin(2601);check(fourth!=null);
        w.complete(fourth,2602,valid);size(w.current(4100),1440,720);
        check(w.current(4101)==null);check(w.current(4100)==null); // clock rollback does not resurrect
        check(w.begin(4102)==null); // terminal retirement in this decoder lifetime
        DecoderSurfaceGeometry.Window replacement=new DecoderSurfaceGeometry.Window(peer,new Object());
        DecoderSurfaceGeometry.Window.Probe p=replacement.begin(1);replacement.retire();
        replacement.complete(p,2,valid);check(replacement.current(2)==null);
        Fake sdr=new Fake(2160,1080);
        check(!DecoderSurfaceGeometry.read(sdr).sdr);
        sdr.values.put("color-transfer",3);check(DecoderSurfaceGeometry.read(sdr).sdr);
        DecoderSurfaceGeometry.Size color=DecoderSurfaceGeometry.read(sdr);
        sdr.values.put("hdr-static-info",1);check(!DecoderSurfaceGeometry.read(sdr).sdr);
        sdr.values.remove("hdr-static-info");sdr.values.put("color-transfer",6);check(!DecoderSurfaceGeometry.read(sdr).sdr);
        DecoderSurfaceGeometry.Window visual=new DecoderSurfaceGeometry.Window(peer,accepted);
        DecoderSurfaceGeometry.Window.Probe v=visual.begin(100);visual.complete(v,101,color);
        check(visual.currentVisual(101)==color&&visual.currentVisual(599)==color);
        v=visual.begin(600);check(visual.current(600)==null&&visual.currentVisual(600)==color);
        visual.complete(v,601,null);check(visual.currentVisual(601)==null);
        v=visual.begin(1100);visual.complete(v,1101,color);check(visual.currentVisual(1849)==color);
        check(visual.currentVisual(1850)==null);visual.invalidate();check(visual.currentVisual(1851)==null);
        System.out.println("DECODER_SURFACE_GEOMETRY_PASS");
    }
}
