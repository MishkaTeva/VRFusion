package com.vrfusion.tracker;
import static com.vrfusion.tracker.DolbyDecoderTelemetry.Support.*;
import java.util.Locale;
public final class DolbyDecoderTelemetryTest {
    static void expect(String a,String b){if(!a.equals(b)) throw new AssertionError(a+" != "+b);}
    public static void main(String[] args) {
        Locale saved=Locale.getDefault();
        try {
            Locale.setDefault(Locale.GERMANY);
            DolbyDecoderTelemetry t=new DolbyDecoderTelemetry();
            expect(";DV_HW_DECODE=0;DV_2160X1080_DECODE=0",t.fields());
            t.observeHardware(UNKNOWN);t.observeStream(UNKNOWN,120);
            expect("",t.fields());
            t.observeHardware(YES); t.observeProfile(32,128,false); t.observeProfile(16,256,false);
            expect(";DV_HW_DECODE=1;DV_HW_PROFILES=16:256,32:128",t.fields());
            t.observeProfile(32,128,true); t.observeStream(YES,59.94); t.observeStream(UNKNOWN,200);
            t.observeProfile(0,128,true); t.observeStream(YES,Double.POSITIVE_INFINITY);
            expect(";DV_HW_DECODE=1;DV_2160X1080_DECODE=1;DV_HW_PROFILES=16:256,32:128;DV_2160X1080_PROFILES=32:128;DV_2160X1080_MAX_FPS=59.94",t.fields());
        } finally { Locale.setDefault(saved); }
        System.out.println("Dolby advertised hardware profile/level, stream compatibility and unknown telemetry passed");
    }
}
