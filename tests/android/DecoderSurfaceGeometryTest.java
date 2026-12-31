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
    public static void main(String[] args){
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
