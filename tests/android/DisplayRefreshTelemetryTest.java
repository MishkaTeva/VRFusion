package com.vrfusion.tracker;

import java.util.Locale;

public final class DisplayRefreshTelemetryTest {
    private static void equal(String expected, String actual) {
        if (!expected.equals(actual))
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    private static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    private static void localSnapshot(){
        DisplayRefreshTelemetry.LocalMode active=new DisplayRefreshTelemetry.LocalMode(1,1080,2400,59.94f);
        DisplayRefreshTelemetry.LocalMode same=new DisplayRefreshTelemetry.LocalMode(1,1080,2400,59.94f);
        DisplayRefreshTelemetry.LocalMode fast=new DisplayRefreshTelemetry.LocalMode(2,1080,2400,119.88f);
        DisplayRefreshTelemetry.LocalMode higherOther=new DisplayRefreshTelemetry.LocalMode(3,1440,3200,165f);
        DisplayRefreshTelemetry.LocalMode[] modes={same,fast,higherOther};
        DisplayRefreshTelemetry.LocalSample sample=DisplayRefreshTelemetry.LocalSample.observed(active,same,modes,true,true,100,150);
        check(sample.mode==active&&sample.mode.width==1080&&sample.mode.height==2400,"exact physical portrait mode");
        equal("59.94",sample.actualHzText());equal("119.88",sample.maximumHzText());
        check(sample.saverAndBelowMax(),"co-observed saver and below maximum");
        check(sample.currentAt(149).mode==null&&sample.currentAt(150)==sample&&sample.currentAt(5099)==sample,"callback age from start and finish");
        check(sample.currentAt(5100).mode==null&&sample.currentAt(5100).powerSave==null,"snapshot expiry");
        sample=DisplayRefreshTelemetry.LocalSample.observed(active,same,modes,true,false,100,150);
        check(sample.mode==active&&sample.maximumHz==119.88f&&sample.powerSave==null&&!sample.saverAndBelowMax(),"unstable saver unknown");
        sample=DisplayRefreshTelemetry.LocalSample.observed(active,same,modes,false,false,100,150);
        check(Boolean.FALSE.equals(sample.powerSave)&&!sample.saverAndBelowMax(),"saver off separate known");
        sample=DisplayRefreshTelemetry.LocalSample.observed(fast,fast,modes,true,true,100,150);
        check(!sample.saverAndBelowMax(),"saver on alone not below maximum");
        for(DisplayRefreshTelemetry.LocalMode changed:new DisplayRefreshTelemetry.LocalMode[]{null,fast,
                new DisplayRefreshTelemetry.LocalMode(1,1080,2400,60f),new DisplayRefreshTelemetry.LocalMode(1,2400,1080,59.94f),
                new DisplayRefreshTelemetry.LocalMode(9,1080,2400,59.94f)}){
            sample=DisplayRefreshTelemetry.LocalSample.observed(active,changed,modes,true,true,100,150);
            check(sample.mode==null&&sample.maximumHz==null&&Boolean.TRUE.equals(sample.powerSave)&&!sample.saverAndBelowMax(),"changed mode unknown, saver independent");
        }
        for(DisplayRefreshTelemetry.LocalMode bad:new DisplayRefreshTelemetry.LocalMode[]{null,new DisplayRefreshTelemetry.LocalMode(0,1080,2400,59.94f),
                new DisplayRefreshTelemetry.LocalMode(1,0,2400,59.94f),new DisplayRefreshTelemetry.LocalMode(1,1080,16385,59.94f),
                new DisplayRefreshTelemetry.LocalMode(1,1080,2400,Float.NaN),new DisplayRefreshTelemetry.LocalMode(1,1080,2400,Float.POSITIVE_INFINITY)}){
            sample=DisplayRefreshTelemetry.LocalSample.observed(bad,bad,modes,null,null,100,150);
            check(sample.mode==null&&sample.maximumHz==null&&sample.powerSave==null,"invalid active mode");
        }
        for(DisplayRefreshTelemetry.LocalMode[] badList:new DisplayRefreshTelemetry.LocalMode[][]{null,{}, {fast,higherOther},
                {same,fast,new DisplayRefreshTelemetry.LocalMode(1,1080,2400,120f)}, {same,fast,null},
                {same,fast,new DisplayRefreshTelemetry.LocalMode(3,1080,2400,Float.POSITIVE_INFINITY)}}){
            sample=DisplayRefreshTelemetry.LocalSample.observed(active,same,badList,true,true,100,150);
            check(sample.mode==active&&sample.maximumHz==null&&!sample.saverAndBelowMax(),"incomplete/conflicting capabilities cannot prove a max");
        }
        sample=DisplayRefreshTelemetry.LocalSample.observed(active,same,modes,true,true,100,5100);
        check(sample.mode==null&&sample.powerSave==null,"slow read invalid");
        sample=DisplayRefreshTelemetry.LocalSample.observed(active,same,modes,true,true,100,99);
        check(sample.mode==null&&sample.powerSave==null,"clock rollback invalid");
        for(float rate:new float[]{60f,90f,48.25f,120f,144f}){
            DisplayRefreshTelemetry.LocalMode mode=new DisplayRefreshTelemetry.LocalMode(5,1080,2400,rate);
            sample=DisplayRefreshTelemetry.LocalSample.observed(mode,mode,new DisplayRefreshTelemetry.LocalMode[]{mode},null,null,0,0);
            check(sample.mode.hz==rate&&sample.maximumHz==rate&&!sample.saverAndBelowMax(),"no fixed whitelist");
        }
    }

    private static void driverReceiptScope() {
        final java.net.InetAddress a,b;
        try {
            a=java.net.InetAddress.getByAddress(new byte[]{(byte)192,0,2,1});
            b=java.net.InetAddress.getByAddress(new byte[]{(byte)192,0,2,2});
        } catch(java.net.UnknownHostException ex){throw new AssertionError(ex);}
        DisplayRefreshTelemetry.DriverDisplayState state=DisplayRefreshTelemetry.parseDriverDisplayState(
                "DISPLAY_CONTROLS:SHIFT=7;CAM_MODE=3;CAM_READY=1");
        DisplayRefreshTelemetry.DriverDisplayReceipt r=new DisplayRefreshTelemetry.DriverDisplayReceipt(state,a,17,100,150);
        check(r.currentAt(a,17,149)==null,"future receipt unknown");
        check(r.currentAt(a,17,150)==state&&r.currentAt(a,17,1600)==state,"exact same scope and original deadline");
        check(r.currentAt(a,17,1601)==null,"request-time expiry");
        check(r.currentAt(b,17,150)==null&&r.currentAt(a,18,150)==null&&r.currentAt(a,19,150)==null,
                "wrong peer, generation and A/B/A must not replay old state");
        check(r.currentAt(null,17,150)==null,"unbound unknown");
        check(new DisplayRefreshTelemetry.DriverDisplayReceipt(state,a,17,150,149).currentAt(a,17,150)==null,"backward clock");
        check(new DisplayRefreshTelemetry.DriverDisplayReceipt(state,a,17,100,1700).currentAt(a,17,1700)==null,"late reply");
    }

    private static void actualDriverQuery() {
        final long started=System.nanoTime();
        java.util.function.LongSupplier clock=()->1+(System.nanoTime()-started)/1_000_000L;
        try {
            java.net.InetAddress loop=java.net.InetAddress.getByAddress(new byte[]{127,0,0,1});
            // Live loopback with an exact port. Short junk must not truncate the
            // following valid response; a different source port cannot supply it.
            try(java.net.DatagramSocket server=new java.net.DatagramSocket(0,loop);
                java.net.DatagramSocket unrelated=new java.net.DatagramSocket(0,loop)) {
                server.setSoTimeout(2000);
                java.util.concurrent.atomic.AtomicReference<Throwable> failure=new java.util.concurrent.atomic.AtomicReference<>();
                Thread peer=new Thread(()->{
                    try {
                        byte[] query=new byte[128];java.net.DatagramPacket request=new java.net.DatagramPacket(query,query.length);
                        server.receive(request);
                        equal("GET_DISPLAY_CONTROLS",new String(query,0,request.getLength(),java.nio.charset.StandardCharsets.US_ASCII));
                        byte[] junk={79,75};
                        server.send(new java.net.DatagramPacket(junk,junk.length,request.getSocketAddress()));
                        byte[] spoof="DISPLAY_CONTROLS:SHIFT=99;CAM_MODE=4;CAM_READY=1".getBytes(java.nio.charset.StandardCharsets.US_ASCII);
                        unrelated.send(new java.net.DatagramPacket(spoof,spoof.length,request.getSocketAddress()));
                        byte[] full=new byte[128];System.arraycopy(spoof,0,full,0,spoof.length);
                        server.send(new java.net.DatagramPacket(full,full.length,request.getSocketAddress()));
                        byte[] valid="DISPLAY_CONTROLS:SHIFT=9;CAM_MODE=2;CAM_READY=1".getBytes(java.nio.charset.StandardCharsets.US_ASCII);
                        server.send(new java.net.DatagramPacket(valid,valid.length,request.getSocketAddress()));
                    }catch(Throwable ex){failure.set(ex);}
                });peer.setDaemon(true);peer.start();
                DisplayRefreshTelemetry.DriverDisplayReceipt r=DriverDisplayQuery.query(loop,server.getLocalPort(),123,clock);
                peer.join(2500);check(!peer.isAlive()&&failure.get()==null,"loopback responder failed");
                check(r!=null&&r.state.shift==9&&r.state.cameraMode==2&&r.state.cameraReady,"wrong port, junk or truncation supplied state");
                check(r.currentAt(loop,123,r.receivedAt)==r.state&&r.currentAt(loop,124,r.receivedAt)==null,"query scope");
            }
            // The hard deadline and backwards clock fail closed before receive.
            try(java.net.DatagramSocket silent=new java.net.DatagramSocket(0,loop)) {
                long[] ticks={100,280};int[] index={0};
                check(DriverDisplayQuery.query(loop,silent.getLocalPort(),5,()->ticks[Math.min(index[0]++,1)])==null,"exact deadline");
                index[0]=0;ticks[1]=99;
                check(DriverDisplayQuery.query(loop,silent.getLocalPort(),5,()->ticks[Math.min(index[0]++,1)])==null,"regressed clock");
                check(DriverDisplayQuery.query(loop,silent.getLocalPort(),5,()->Long.MAX_VALUE)==null,"overflow clock");
            }
        }catch(Exception ex){throw new AssertionError(ex);}
    }

    private static void interReplyClock() {
        final long[][] cases={{100,110,150,140,151},{100,110,150,150,279},{100,110,150,150,280}};
        try {
            java.net.InetAddress loop=java.net.InetAddress.getByAddress(new byte[]{127,0,0,1});
            for(int i=0;i<cases.length;i++)try(java.net.DatagramSocket server=new java.net.DatagramSocket(0,loop)){
                server.setSoTimeout(2000);
                java.util.concurrent.atomic.AtomicReference<Throwable> failure=new java.util.concurrent.atomic.AtomicReference<>();
                Thread peer=new Thread(()->{
                    try{
                        java.net.DatagramPacket request=new java.net.DatagramPacket(new byte[128],128);
                        server.receive(request);
                        byte[] ignored={79,75};
                        server.send(new java.net.DatagramPacket(ignored,ignored.length,request.getSocketAddress()));
                        byte[] valid="DISPLAY_CONTROLS:SHIFT=7;CAM_MODE=2;CAM_READY=1".getBytes(java.nio.charset.StandardCharsets.US_ASCII);
                        server.send(new java.net.DatagramPacket(valid,valid.length,request.getSocketAddress()));
                    }catch(Throwable ex){failure.set(ex);}
                });peer.setDaemon(true);peer.start();
                long[] ticks=cases[i];int[] at={0};
                DisplayRefreshTelemetry.DriverDisplayReceipt r=DriverDisplayQuery.query(loop,server.getLocalPort(),5,()->ticks[Math.min(at[0]++,ticks.length-1)]);
                peer.join(2500);check(!peer.isAlive()&&failure.get()==null,"inter-reply responder failed");
                if(i==1)check(r!=null&&r.state.shift==7&&r.receivedAt==279,"monotonic inter-reply boundary accepted");
                else check(r==null,i==0?"regression between ignored and valid reply must retire":"exact deadline must retire");
                if(i==0)check(at[0]==4,"regression must prevent a second receive");
            }
        }catch(Exception ex){throw new AssertionError(ex);}
    }

    public static void main(String[] args) {
        interReplyClock();
        actualDriverQuery();
        driverReceiptScope();
        localSnapshot();
        DisplayRefreshTelemetry.TimedCache<String> cache=new DisplayRefreshTelemetry.TimedCache<>(1000);
        equal("60",cache.get(()->100L,()->"60"));
        equal("60",cache.get(()->1099L,()->"120"));
        equal("120",cache.get(()->1100L,()->"120"));
        cache.invalidate();equal("90",cache.get(()->1101L,()->"90"));
        cache.invalidate();
        if(cache.get(()->1102L,()->{cache.invalidate();return "stale";})!=null)throw new AssertionError("invalidated in-flight display read published");
        int[] reads={0};
        equal("48",cache.get(()->1103L,()->{if(++reads[0]==1){cache.invalidate();return "stale";}return "48";}));
        if(reads[0]!=2)throw new AssertionError("single invalidation did not retry exactly once");
        cache.invalidate();reads[0]=0;
        if(cache.get(()->1104L,()->{reads[0]++;cache.invalidate();return "stale";})!=null||reads[0]!=2)
            throw new AssertionError("repeated invalidation did not terminate after exactly two reads");
        equal("120",cache.get(()->1105L,()->{equal("120",cache.get(()->1105L,()->"120"));return "old";}));
        equal("120",cache.get(()->1106L,()->"unexpected"));
        if(cache.get(()->50L,()->"30")!=null)throw new AssertionError("clock regression published a future sample");
        // A different reader can publish after invalidation and after the original
        // call's initial timestamp. The retry must sample the real clock again.
        cache.invalidate();
        long[] now={2000L};
        equal("fresh",cache.get(()->now[0],()->{
            cache.invalidate();
            now[0]=3100L;
            equal("fresh",cache.get(()->now[0],()->"fresh"));
            return "stale";
        }));
        cache.invalidate();reads[0]=0;
        equal("retry",cache.get(()->now[0],()->{
            if(++reads[0]==1){cache.invalidate();now[0]=4200L;return "stale";}
            return "retry";
        }));
        if(reads[0]!=2)throw new AssertionError("expected one retry");
        equal("retry",cache.get(()->5199L,()->"premature-expiry"));
        equal("updated",cache.get(()->5200L,()->"updated"));
        // The entire vendor observation is bounded from request-start, not
        // from the time a delayed callback finally hands its result back.
        DisplayRefreshTelemetry.TimedCache<String> bounded=new DisplayRefreshTelemetry.TimedCache<>(1000);
        long[] ticks={0L};
        equal("zero",bounded.get(()->ticks[0],()->"zero"));
        ticks[0]=1000L;
        equal("999",bounded.get(()->ticks[0],()->{ticks[0]=1999L;return "999";}));
        ticks[0]=2000L;reads[0]=0;
        if(bounded.get(()->ticks[0],()->{reads[0]++;ticks[0]=3000L;return "expired";})!=null||reads[0]!=1)
            throw new AssertionError("expired vendor result returned or retried");
        equal("new",bounded.get(()->ticks[0],()->"new"));
        bounded.invalidate();ticks[0]=4000L;
        if(bounded.get(()->ticks[0],()->{ticks[0]=3999L;return "backward";})!=null)
            throw new AssertionError("backward completion published");
        equal("recovered",bounded.get(()->ticks[0],()->"recovered"));
        ticks[0]=-1L;reads[0]=0;
        if(bounded.get(()->ticks[0],()->{reads[0]++;return "invalid";})!=null||reads[0]!=0)
            throw new AssertionError("negative clock read vendor/cache");
        ticks[0]=0L;equal("reset",bounded.get(()->ticks[0],()->"reset"));

        bounded.invalidate();ticks[0]=5000L;
        if(bounded.get(()->ticks[0],()->{
            ticks[0]=5001L;equal("newer",bounded.get(()->ticks[0],()->"newer"));
            ticks[0]=6001L;return "older";
        })!=null)throw new AssertionError("older read returned expired newer value");
        equal("fresh",bounded.get(()->ticks[0],()->"fresh"));
        bounded.invalidate();ticks[0]=7000L;
        if(bounded.get(()->ticks[0],()->{
            ticks[0]=7001L;
            if(bounded.get(()->ticks[0],()->{ticks[0]=8001L;return "expired newer";})!=null)
                throw new AssertionError("expired newer result accepted");
            return "older";
        })!=null)throw new AssertionError("older result resurrected after expired newer completion");
        equal("fresh again",bounded.get(()->ticks[0],()->"fresh again"));

        bounded.invalidate();ticks[0]=9000L;
        reads[0]=0;
        equal("uncached",bounded.getUncached(()->ticks[0],()->{reads[0]++;ticks[0]=9999L;return "uncached";}));
        equal("uncached again",bounded.getUncached(()->ticks[0],()->{reads[0]++;return "uncached again";}));
        if(reads[0]!=2)throw new AssertionError("uncached read reused a capability");
        ticks[0]=10000L;reads[0]=0;
        if(bounded.getUncached(()->ticks[0],()->{reads[0]++;ticks[0]=11000L;return "expired";})!=null||reads[0]!=1)
            throw new AssertionError("uncached expired read returned or retried");
        if(bounded.getUncached(()->ticks[0],()->{bounded.invalidate();return "retired";})!=null)
            throw new AssertionError("uncached invalidated read returned");
        if(bounded.getUncached(()->ticks[0],()->{
            equal("newest",bounded.getUncached(()->ticks[0],()->"newest"));return "old";
        })!=null)throw new AssertionError("uncached stale ticket returned");
        if(bounded.getUncached(()->ticks[0],()->{ticks[0]--;return "backward";})!=null)
            throw new AssertionError("uncached backward clock accepted");
        equal("recovered uncached",bounded.getUncached(()->ticks[0],()->"recovered uncached"));
        Locale prior = Locale.getDefault();
        try {
            Locale.setDefault(Locale.GERMANY);
            // Simulate each on-demand observation of the device as policies change.
            equal(";DISPLAY_HZ=120.0", DisplayRefreshTelemetry.statusField(120f));
            equal(";DISPLAY_HZ=60.0", DisplayRefreshTelemetry.statusField(60f));
            equal(";DISPLAY_HZ=90.0", DisplayRefreshTelemetry.statusField(90f));
            equal(";DISPLAY_HZ=119.88", DisplayRefreshTelemetry.statusField(119.88f));
            equal(";DISPLAY_HZ=48.25", DisplayRefreshTelemetry.statusField(48.25f));
            equal(";DISPLAY_HZ=144.0", DisplayRefreshTelemetry.statusField(144f));
            equal(";DISPLAY_HZ=0.0", DisplayRefreshTelemetry.statusField(0f));
            equal(";DISPLAY_HZ=0.0", DisplayRefreshTelemetry.statusField(Float.NaN));
            equal(";DISPLAY_HZ=0.0", DisplayRefreshTelemetry.statusField(Float.POSITIVE_INFINITY));
            equal(";DISPLAY_HZ=0.0", DisplayRefreshTelemetry.statusField(-1f));
            // Battery saver and display capability are independent, with unknown omitted.
            equal(";POWER_SAVE=1;DISPLAY_MAX_HZ=120.0", DisplayRefreshTelemetry.capabilityFields(true, 120f));
            equal(";POWER_SAVE=0;DISPLAY_MAX_HZ=119.88", DisplayRefreshTelemetry.capabilityFields(false, 119.88f));
            equal(";DISPLAY_MAX_HZ=144.0", DisplayRefreshTelemetry.capabilityFields(null, 144f));
            equal(";POWER_SAVE=0", DisplayRefreshTelemetry.capabilityFields(false, Float.NaN));
            equal(";POWER_SAVE=1", DisplayRefreshTelemetry.capabilityFields(true, Float.POSITIVE_INFINITY));
            equal("", DisplayRefreshTelemetry.capabilityFields(null, -1f));
            // The PC normalizes landscape; never swap or infer logical dimensions on Android.
            equal(";DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=2400", DisplayRefreshTelemetry.physicalSizeFields(1080, 2400));
            equal(";DISPLAY_WIDTH=2400;DISPLAY_HEIGHT=1080", DisplayRefreshTelemetry.physicalSizeFields(2400, 1080));
            equal(";DISPLAY_WIDTH=1440;DISPLAY_HEIGHT=3200", DisplayRefreshTelemetry.physicalSizeFields(1440, 3200));
            equal("", DisplayRefreshTelemetry.physicalSizeFields(0, 1080));
            equal("", DisplayRefreshTelemetry.physicalSizeFields(1080, -1));
            equal("", DisplayRefreshTelemetry.physicalSizeFields(16385, 1080));
            equal("", DisplayRefreshTelemetry.physicalSizeFields(1080, Integer.MAX_VALUE));
            equal(";DISPLAY_WIDTH=16384;DISPLAY_HEIGHT=16384", DisplayRefreshTelemetry.physicalSizeFields(16384, 16384));
            // A linked 70% image lowers only the next render recommendation;
            // disabling the link or enlarging the image never raises the physical cap.
            equal(";RENDER_SCALE_PERCENT=70", DisplayRefreshTelemetry.renderScaleField(true, .7f));
            equal(";RENDER_SCALE_PERCENT=50", DisplayRefreshTelemetry.renderScaleField(true, .5f));
            equal(";RENDER_SCALE_PERCENT=100", DisplayRefreshTelemetry.renderScaleField(true, 1.5f));
            equal(";RENDER_SCALE_PERCENT=100", DisplayRefreshTelemetry.renderScaleField(false, .7f));
            equal(";RENDER_SCALE_PERCENT=100", DisplayRefreshTelemetry.renderScaleField(true, Float.NaN));
            equal(";RENDER_SCALE_PERCENT=100", DisplayRefreshTelemetry.renderScaleField(true, Float.POSITIVE_INFINITY));
            equal(";RENDER_SCALE_PERCENT=100", DisplayRefreshTelemetry.renderScaleField(true, -.5f));
            equal(";RENDER_SCALE_PERCENT=100", DisplayRefreshTelemetry.renderScaleField(true, .499f));
            equal(";RENDER_SCALE_PERCENT=100", DisplayRefreshTelemetry.renderScaleField(true, 1.501f));
            DisplayRefreshTelemetry.DriverDisplayState driver = DisplayRefreshTelemetry.parseDriverDisplayState(
                    "DISPLAY_CONTROLS:SHIFT=-25;CAM_MODE=3;CAM_READY=1");
            if (driver == null || driver.shift != -25 || driver.cameraMode != 3 || !driver.cameraReady)
                throw new AssertionError("Valid fresh driver camera report rejected");
            driver = DisplayRefreshTelemetry.parseDriverDisplayState("DISPLAY_CONTROLS:SHIFT=0;CAM_MODE=4;CAM_READY=0");
            if (driver == null || driver.cameraReady) throw new AssertionError("Requested camera claimed ready");
            for (String invalid : new String[]{null, "ERROR:camera-unavailable", "OK:CAM_MODE=3",
                    "DISPLAY_CONTROLS:SHIFT=101;CAM_MODE=1;CAM_READY=1",
                    "DISPLAY_CONTROLS:SHIFT=0;CAM_MODE=0;CAM_READY=1",
                    "DISPLAY_CONTROLS:SHIFT=0;CAM_MODE=5;CAM_READY=0",
                    "DISPLAY_CONTROLS:SHIFT=-0;CAM_MODE=1;CAM_READY=0",
                    "DISPLAY_CONTROLS:SHIFT=0;CAM_MODE=1;CAM_READY=1;CAM_READY=0"}) {
                if (DisplayRefreshTelemetry.parseDriverDisplayState(invalid) != null)
                    throw new AssertionError("Invalid driver camera report accepted: " + invalid);
            }
            // Higher refresh at another physical resolution cannot raise the same-res maximum.
            float max = 0f;
            max = DisplayRefreshTelemetry.includeMode(max, 2160, 1080, 2160, 1080, 60f);
            max = DisplayRefreshTelemetry.includeMode(max, 2160, 1080, 1920, 1080, 165f);
            max = DisplayRefreshTelemetry.includeMode(max, 2160, 1080, 2160, 1080, 119.88f);
            max = DisplayRefreshTelemetry.includeMode(max, 2160, 1080, 2160, 1080, Float.NaN);
            equal(";DISPLAY_MAX_HZ=119.88", DisplayRefreshTelemetry.capabilityFields(null, max));
            equal(";DISPLAY_HZ=120.0", DisplayRefreshTelemetry.statusField(120f));
        } finally {
            Locale.setDefault(prior);
        }
        System.out.println("Display telemetry: dynamic values, fractional Hz, invalid/unknown and locale passed");
    }
}
