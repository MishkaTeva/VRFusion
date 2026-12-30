package com.vrfusion.tracker;

public final class PowerDiagnosticsTest {
    private static String resource(String directory, String name) throws Exception {
        java.nio.file.Path file = java.nio.file.Paths.get("app_src", "res", directory, "strings.xml");
        String xml = new String(java.nio.file.Files.readAllBytes(file), java.nio.charset.StandardCharsets.UTF_8);
        String tag = "<string name=\"" + name + "\">";
        int start = xml.indexOf(tag);
        check(start >= 0);
        int end = xml.indexOf("</string>", start);
        check(end > start);
        return xml.substring(start + tag.length(), end);
    }
    private static void testCurrentFormatting() throws Exception {
        for (String directory : new String[]{"values", "values-ru"}) {
            boolean en = directory.equals("values");
            java.util.Locale locale = en ? java.util.Locale.ENGLISH : new java.util.Locale("ru");
            String format = resource(directory, "power_current_value");
            String positive = String.format(locale, format, 815123);
            String negative = String.format(locale, format, -1);
            check(positive.startsWith("+815123 ") && negative.startsWith("-1 "));
            check(positive.contains(en ? "scale unverified" : "масштаб не проверен"));
            check(positive.contains(en ? "µA" : "мкА"));
            String unknown = resource(directory, "power_unknown");
            check(!unknown.isEmpty() && !unknown.contains("%"));
            check(!resource(directory, "power_diagnostics_busy").equals(
                    resource(directory, "power_diagnostics_other_busy")));
            // Actual bilingual positional template (Android resolves escaped newlines).
            String result = resource(directory, "power_diagnostics_result").replace("\\n", "\n");
            String[] fields = {"TEMP", "VOLT", "CURRENT", "PLUG", "CHARGE", "THERMAL"};
            String[] lines = String.format(locale, result, (Object[]) fields).split("\n", -1);
            check(lines.length == fields.length);
            for (int i = 0; i < fields.length; i++) {
                check(lines[i].endsWith(": " + fields[i]));
                for (int j = 0; j < fields.length; j++)
                    if (i != j) check(!lines[i].contains(fields[j]));
            }
            String[] unknownLines = String.format(locale, result, unknown, unknown, unknown,
                    unknown, unknown, unknown).split("\n", -1);
            check(unknownLines.length == 6);
            for (String line : unknownLines) check(line.endsWith(": " + unknown));
            String headroom = String.format(locale, resource(directory, "power_headroom_value"), 0.8f);
            check(headroom.startsWith(en ? "0.80" : "0,80"));
            String advice = String.format(locale, resource(directory, "power_advice_result").replace("\\n", "\n"),
                    headroom, unknown);
            check(advice.split("\n", -1).length == 2 && advice.endsWith(unknown));
            String l5=resource(directory,"power_l5_result").replace("\\n","\n");
            String[] l5Fields={"LIFECYCLE","FRAMEWORK","STANDBY","EXEMPTION"};
            String[] l5Lines=String.format(locale,l5,(Object[])l5Fields).split("\n",-1);
            check(l5Lines.length==4);
            for(int i=0;i<4;i++)check(l5Lines[i].endsWith(": "+l5Fields[i]));
            String hint=resource(directory,"power_l5_hint");
            check(hint.contains(en?"not proof":"не доказательство")&&hint.contains(en?"No settings changed":"Настройки не изменены"));
            String display=resource(directory,"power_display_result").replace("\\n","\n");
            String[] displayLines=String.format(locale,display,"PIXELS","ACTUAL","MAX","SAVER").split("\n",-1);
            check(displayLines.length==5);
            for(int i=1;i<5;i++)check(displayLines[i].endsWith(": "+new String[]{"PIXELS","ACTUAL","MAX","SAVER"}[i-1]));
            check(String.format(locale,resource(directory,"power_display_rate"),"59.94").startsWith("59.94 "));
            check(String.format(locale,resource(directory,"power_display_size"),1080,2400).contains("1080 × 2400"));
            check(resource(directory,"power_display_saver_correlation").contains(en?"Cause is not established":"Причина не установлена"));
            for(String key:new String[]{"wifi_no_service","wifi_idle","wifi_acquired","wifi_unavailable","wifi_uncertain","wifi_held","wifi_not_held","standby_active","standby_working","standby_frequent","standby_rare","standby_restricted","exemption_yes","exemption_no"})
                check(!resource(directory,"power_"+key).isEmpty());
            for (String state : new String[]{"wait", "pending", "normal", "warm", "hot", "critical", "os_critical"})
                check(!resource(directory, "power_advice_" + state).isEmpty());
        }
    }
    // Optional offline integration against the actual Android SDK stub jar
    // and original adapter source. No Android framework method is invoked.
    private static void testAndroidMappers() throws Exception {
        Class<?> adapter = Class.forName("com.vrfusion.tracker.AndroidPowerDiagnostics");
        java.lang.reflect.Method plug = adapter.getDeclaredMethod("plug", int.class);
        java.lang.reflect.Method charge = adapter.getDeclaredMethod("charge", int.class);
        java.lang.reflect.Method thermal = adapter.getDeclaredMethod("thermal", int.class);
        for (java.lang.reflect.Method mapper : new java.lang.reflect.Method[]{plug,charge,thermal})
            mapper.setAccessible(true);
        // Literal Android SDK34 constants independently checked with javap.
        int[] plugs = {0, 1, 2, 4, 8};
        PowerDiagnostics.Plug[] plugValues = {PowerDiagnostics.Plug.UNPLUGGED, PowerDiagnostics.Plug.AC,
                PowerDiagnostics.Plug.USB, PowerDiagnostics.Plug.WIRELESS, PowerDiagnostics.Plug.DOCK};
        for (int i = 0; i < plugs.length; i++) check(plug.invoke(null, plugs[i]) == plugValues[i]);
        for (int unsupported : new int[]{3,5,6,7,9,10,12,15,16,-1,Integer.MIN_VALUE})
            check(plug.invoke(null, unsupported) == PowerDiagnostics.Plug.UNKNOWN);
        int[] charges = {1,2,3,4,5};
        PowerDiagnostics.Charge[] chargeValues = {PowerDiagnostics.Charge.UNKNOWN,
                PowerDiagnostics.Charge.CHARGING, PowerDiagnostics.Charge.DISCHARGING,
                PowerDiagnostics.Charge.NOT_CHARGING, PowerDiagnostics.Charge.FULL};
        for (int i = 0; i < charges.length; i++) check(charge.invoke(null, charges[i]) == chargeValues[i]);
        for (int unsupported : new int[]{0,6,-1,Integer.MIN_VALUE})
            check(charge.invoke(null, unsupported) == PowerDiagnostics.Charge.UNKNOWN);
        PowerDiagnostics.Thermal[] thermals = {PowerDiagnostics.Thermal.NONE, PowerDiagnostics.Thermal.LIGHT,
                PowerDiagnostics.Thermal.MODERATE, PowerDiagnostics.Thermal.SEVERE, PowerDiagnostics.Thermal.CRITICAL,
                PowerDiagnostics.Thermal.EMERGENCY, PowerDiagnostics.Thermal.SHUTDOWN};
        for (int i = 0; i < thermals.length; i++) check(thermal.invoke(null, i) == thermals[i]);
        for (int unsupported : new int[]{-1,7,Integer.MIN_VALUE,Integer.MAX_VALUE})
            check(thermal.invoke(null, unsupported) == PowerDiagnostics.Thermal.UNKNOWN);
        System.out.println("PowerDiagnosticsTest: actual Android mapper PASS");
    }
    private static PowerDiagnostics.Sample charged(int temp,long time,PowerDiagnostics.Plug plug,PowerDiagnostics.Charge charge){
        return new PowerDiagnostics.Sample(temp,4000,123,plug,charge,PowerDiagnostics.Thermal.MODERATE,null,time,false);
    }
    private static void testChargingTrend() throws Exception {
        PowerDiagnostics.ChargingTrend trend=new PowerDiagnostics.ChargingTrend();
        PowerDiagnostics.Plug usb=PowerDiagnostics.Plug.USB;
        PowerDiagnostics.Charge charging=PowerDiagnostics.Charge.CHARGING;
        check(trend.observe(charged(400,100,usb,charging),100)==null);
        check(trend.observe(charged(401,15_099,usb,charging),15_099)==null);
        PowerDiagnostics.ChargingTrend.Observation result=trend.observe(charged(405,15_100,usb,charging),15_100);
        check(result!=null&&result.deltaTenthsC==5&&result.intervalMs==15_000);
        result=trend.observe(charged(399,135_100,usb,charging),135_100);
        check(result!=null&&result.deltaTenthsC==-6&&result.intervalMs==120_000);
        check(trend.observe(charged(410,255_101,usb,charging),255_101)==null);
        check(trend.observe(charged(412,270_101,PowerDiagnostics.Plug.AC,charging),270_101)==null);
        check(trend.observe(charged(413,285_101,PowerDiagnostics.Plug.AC,PowerDiagnostics.Charge.FULL),285_101)==null);
        check(trend.observe(charged(420,300_101,usb,charging),300_101)==null);
        check(trend.observe(charged(430,315_101,usb,charging),320_101)==null); // expired
        check(trend.observe(charged(440,335_101,usb,charging),335_101)==null);
        check(trend.observe(charged(450,335_101,usb,charging),335_102)==null); // duplicate
        check(trend.observe(charged(460,350_101,usb,charging),350_101)==null);
        check(trend.observe(charged(470,350_000,usb,charging),350_000)==null); // clock rollback
        check(trend.observe(charged(480,365_101,usb,charging),365_101)==null);
        check(trend.observe(charged(0,380_101,usb,charging),380_101)==null); // unknown sensor
        check(trend.observe(charged(490,395_101,usb,charging),395_101)==null);
        trend.clear();
        check(trend.observe(charged(495,410_101,usb,charging),410_101)==null);
        // A regression must not lower the observation clock high-water mark.
        PowerDiagnostics.ChargingTrend fence=new PowerDiagnostics.ChargingTrend();
        check(fence.observe(charged(400,96_000,usb,charging),100_000)==null);
        check(fence.observe(charged(410,99_000,usb,charging),99_000)==null);
        check(fence.observe(charged(420,99_500,usb,charging),99_500)==null);
        check(fence.observe(charged(430,115_000,usb,charging),115_000)==null);
        result=fence.observe(charged(435,130_000,usb,charging),130_000);
        check(result!=null&&result.deltaTenthsC==5);
        // An invalid observation cannot be corrected into a new baseline by
        // replaying the same timestamp with different payload.
        check(fence.observe(charged(0,145_000,usb,charging),145_000)==null);
        check(fence.observe(charged(440,145_000,usb,charging),145_001)==null);
        check(fence.observe(charged(450,160_000,usb,charging),160_000)==null);
        for(String directory:new String[]{"values","values-ru"}){
            String format=resource(directory,"power_charging_trend");
            check(String.format(java.util.Locale.US,format,0.5,15L).contains("+0.5"));
        }
    }
    private static void check(boolean ok) {
        if (!ok) throw new AssertionError("power snapshot evidence");
    }
    public static void main(String[] args) throws Exception {
        PowerDiagnostics.Sample charging = new PowerDiagnostics.Sample(425, 4120, 815123,
                PowerDiagnostics.Plug.USB, PowerDiagnostics.Charge.CHARGING, PowerDiagnostics.Thermal.SEVERE);
        check(charging.temperatureTenthsC == 425 && charging.voltageMv == 4120 && charging.currentRaw == 815123);
        check(charging.plug == PowerDiagnostics.Plug.USB && charging.charge == PowerDiagnostics.Charge.CHARGING
                && charging.thermal == PowerDiagnostics.Thermal.SEVERE);
        PowerDiagnostics.Sample discharging = new PowerDiagnostics.Sample(-15, 3900, -250001,
                PowerDiagnostics.Plug.AC, PowerDiagnostics.Charge.CHARGING, PowerDiagnostics.Thermal.NONE);
        // Keep OS sign even if independent status disagrees; no inference.
        check(discharging.temperatureTenthsC == -15 && discharging.currentRaw == -250001);
        check(discharging.charge == PowerDiagnostics.Charge.CHARGING);
        PowerDiagnostics.Sample zero = new PowerDiagnostics.Sample(0, 0, 0, null, null, null);
        check(zero.temperatureTenthsC == null && zero.voltageMv == null && zero.currentRaw == null);
        check(zero.plug == PowerDiagnostics.Plug.UNKNOWN && zero.charge == PowerDiagnostics.Charge.UNKNOWN
                && zero.thermal == PowerDiagnostics.Thermal.UNKNOWN);
        for (int sentinel : new int[]{Integer.MIN_VALUE,Integer.MAX_VALUE}) {
            PowerDiagnostics.Sample absent = new PowerDiagnostics.Sample(sentinel,sentinel,sentinel,null,null,null);
            check(absent.temperatureTenthsC == null && absent.voltageMv == null && absent.currentRaw == null);
        }
        PowerDiagnostics.Sample edge = new PowerDiagnostics.Sample(-400,2000,-30000000,null,null,null);
        check(edge.temperatureTenthsC == -400 && edge.voltageMv == 2000 && edge.currentRaw == -30000000);
        edge = new PowerDiagnostics.Sample(1000,6000,30000000,null,null,null);
        check(edge.temperatureTenthsC == 1000 && edge.voltageMv == 6000 && edge.currentRaw == 30000000);
        edge = new PowerDiagnostics.Sample(-401,1999,-30000001,null,null,null);
        check(edge.temperatureTenthsC == null && edge.voltageMv == null && edge.currentRaw == null);
        edge = new PowerDiagnostics.Sample(1001,6001,30000001,null,null,null);
        check(edge.temperatureTenthsC == null && edge.voltageMv == null && edge.currentRaw == null);
        PowerDiagnostics.Sample tiny = new PowerDiagnostics.Sample(1,3700,-1,null,null,null);
        check(tiny.currentRaw == -1);
        testCurrentFormatting();
        testChargingTrend();
        int[] bucketCodes={10,20,30,40,45};
        PowerDiagnostics.Standby[] buckets={PowerDiagnostics.Standby.ACTIVE,PowerDiagnostics.Standby.WORKING_SET,PowerDiagnostics.Standby.FREQUENT,PowerDiagnostics.Standby.RARE,PowerDiagnostics.Standby.RESTRICTED};
        for(int i=0;i<bucketCodes.length;i++)check(PowerDiagnostics.standbyBucket(bucketCodes[i])==buckets[i]);
        for(int unknown:new int[]{-1,0,5,11,44,46,50,Integer.MAX_VALUE})check(PowerDiagnostics.standbyBucket(unknown)==PowerDiagnostics.Standby.UNKNOWN);
        PowerDiagnostics.LocalEnvironment environment=new PowerDiagnostics.LocalEnvironment(BestEffortWifiLock.Snapshot.noService(),PowerDiagnostics.Standby.RARE,PowerDiagnostics.BatteryExemption.NOT_EXEMPT,100);
        check(environment.currentAt(100)==environment&&environment.currentAt(5099)==environment);
        check(environment.currentAt(99).standby==PowerDiagnostics.Standby.UNKNOWN&&environment.currentAt(5100).exemption==PowerDiagnostics.BatteryExemption.UNKNOWN);
        check(environment.currentAt(5100).wifi.service==BestEffortWifiLock.ServicePresence.UNKNOWN);
        check(zero.environment.wifi.service==BestEffortWifiLock.ServicePresence.UNKNOWN&&zero.environment.exemption==PowerDiagnostics.BatteryExemption.UNKNOWN);
        check(zero.display.mode==null&&zero.display.powerSave==null);
        DisplayRefreshTelemetry.LocalMode mode=new DisplayRefreshTelemetry.LocalMode(1,1080,2400,90f);
        DisplayRefreshTelemetry.LocalSample display=DisplayRefreshTelemetry.LocalSample.observed(mode,mode,new DisplayRefreshTelemetry.LocalMode[]{mode},false,false,10,20);
        PowerDiagnostics.Sample withDisplay=new PowerDiagnostics.Sample(420,4000,1,null,null,null,null,1,true,environment,display);
        check(withDisplay.display==display&&withDisplay.display.currentAt(20)==display&&withDisplay.display.currentAt(5010).mode==null);
        PowerDiagnostics.ReadGate gate = new PowerDiagnostics.ReadGate();
        check(!gate.reserve(-1L));
        check(gate.reserve(1000L));
        check(!gate.reserve(20_000L)); // outstanding call cannot overlap another
        gate.complete(20_000L);
        check(!gate.reserve(29_999L));
        check(gate.reserve(30_000L));
        gate.complete(30_000L);
        check(!gate.reserve(29_000L)); // backwards clock fails closed
        check(gate.reserve(Long.MAX_VALUE));
        gate.complete(Long.MAX_VALUE);
        check(!gate.reserve(Long.MAX_VALUE));
        check(PowerDiagnostics.coherentRead(0,0,0,0));
        check(PowerDiagnostics.coherentRead(10,20,30,40));
        check(PowerDiagnostics.coherentRead(Long.MAX_VALUE-2,Long.MAX_VALUE-1,Long.MAX_VALUE,Long.MAX_VALUE));
        check(!PowerDiagnostics.coherentRead(-1,0,0,0));
        check(!PowerDiagnostics.coherentRead(10,9,30,40));
        check(!PowerDiagnostics.coherentRead(10,20,19,40));
        check(!PowerDiagnostics.coherentRead(10,20,30,29));
        PowerDiagnostics.Sample fresh = new PowerDiagnostics.Sample(420, 4000, 1, null, null,
                PowerDiagnostics.Thermal.MODERATE, 0.8f, 20L, true);
        check(fresh.headroom == 0.8f && fresh.advisoryFresh && fresh.sampledAtMs == 20L);
        for (Float invalid : new Float[]{null, Float.NaN, Float.POSITIVE_INFINITY, -0.01f, 5.01f}) {
            fresh = new PowerDiagnostics.Sample(420, 4000, 1, null, null, null, invalid, 20L, true);
            check(fresh.headroom == null);
        }
        fresh = new PowerDiagnostics.Sample(420, 4000, 1, null, null, null, 0.8f, 20L, false);
        check(fresh.headroom == null && !fresh.advisoryFresh);
        check(new PowerDiagnostics.Sample(420, 4000, 1, null, null, null, 0.8f, -1L, true).headroom == null);
        if (args.length != 0) {
            check(args.length == 1 && args[0].equals("--android-mapper"));
            testAndroidMappers();
        }
        System.out.println("PowerDiagnosticsTest: PASS");
    }
}
