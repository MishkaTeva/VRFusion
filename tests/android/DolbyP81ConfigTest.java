package com.vrfusion.tracker;
import java.util.Arrays;
public final class DolbyP81ConfigTest {
    static void check(boolean b,String m){if(!b)throw new AssertionError(m);}
    static String record(int level) { return String.format(java.util.Locale.ROOT,"010010%02x1000000000000000000000000000000000000000",(level<<3)|5); }
    private static void dispatchPreference() {
        VideoSession.Preferences prefs=new VideoSession.Preferences();
        int[] gates={0},applies={0};
        java.util.function.Consumer<DolbyP81Config> apply=config->{applies[0]++;prefs.dolby(config);};
        java.util.function.Predicate<DolbyP81Config> denied=config->{gates[0]++;return false;};
        java.util.function.Predicate<DolbyP81Config> accepted=config->{gates[0]++;return true;};
        String valid="CODEC DOVI_P81 60 "+record(6);
        String[] malformed={"CODEC DOVI_P81",valid+" extra","CODEC DOVI_P81 60 broken",
                "CODEC DOVI_P81 NaN "+record(6),"CODEC DOVI_P81 120 "+record(6),
                "CODEC DOVI_P81 60 "+record(6).substring(2),"CODEC HEVC"};
        prefs.codec(VideoSession.HEVC,true);
        VideoSession.VideoPreference before=prefs.get();
        for(String bad:malformed)DolbyP81Config.applyCommand(bad,2160,1080,denied,apply);
        check(prefs.get()==before&&prefs.get().hdr10Plus&&gates[0]==0&&applies[0]==0,
                "malformed must not clear current HDR10+ or call capability/apply");
        DolbyP81Config.applyCommand(valid,2160,1080,accepted,apply);
        before=prefs.get();
        check(before.dovi!=null&&before.dovi.levelId==6&&before.dovi.fps==60&&gates[0]==1&&applies[0]==1,
                "accepted exact command publishes current DOVI intent");
        for(String bad:malformed)DolbyP81Config.applyCommand(bad,2160,1080,accepted,apply);
        check(prefs.get()==before&&gates[0]==1&&applies[0]==1,"malformed must not clear current DOVI");
        DolbyP81Config.applyCommand(valid,2160,1080,denied,apply);
        check(prefs.get().dovi==null&&!prefs.get().hdr10Plus&&gates[0]==2&&applies[0]==2,
                "well-formed capability denial still clears old DOVI fail closed");
        prefs.codec(VideoSession.HEVC,true);
        DolbyP81Config.applyCommand(valid,2160,1080,denied,apply);
        check(prefs.get().dovi==null&&!prefs.get().hdr10Plus&&gates[0]==3&&applies[0]==3,
                "well-formed capability denial retains prior clear-HDR behavior");
    }
    public static void main(String[] args) {
        check(DolbyP81Config.maximumFps(3,2160,1080)==0,"width constraint");
        check(DolbyP81Config.maximumFps(5,2160,1080)>53 && DolbyP81Config.maximumFps(5,2160,1080)<54,"PPS constraint");
        check(DolbyP81Config.parse("60",record(5),2160,1080)==null,"FHD60 level not enough for 2160 SBS");
        DolbyP81Config c=DolbyP81Config.parse("60",record(6),2160,1080);
        check(c!=null && c.levelId==6 && c.fps==60 && c.configBytes().length==24,"P8.1 level6");
        check(DolbyP81Config.parse("120",record(7),2160,1080)==null && DolbyP81Config.parse("120",record(8),2160,1080)!=null,"120 needs level8");
        check(DolbyP81Config.levelId(32)==6 && DolbyP81Config.androidLevel(6)==32 && DolbyP81Config.levelId(3)==0,"Android level bit mapping");
        String invalidCompat=record(6).substring(0,8)+"40"+record(6).substring(10);
        check(DolbyP81Config.parse("60",invalidCompat,2160,1080)==null,"P8.4 rejected");
        check(DolbyP81Config.parse("NaN",record(6),2160,1080)==null && DolbyP81Config.parse("-1",record(6),2160,1080)==null,"invalid rate");
        check(DolbyP81Config.parse("60","010010",2160,1080)==null,"missing record");
        String cmd="CODEC DOVI_P81 60 "+record(6);
        check(DolbyP81Config.acceptCommand(cmd,2160,1080,x->false)==null,"no hardware/display denied even with valid record");
        check(DolbyP81Config.acceptCommand(cmd,2160,1080,x->true)!=null,"explicit dual-gate acceptance");
        check(DolbyP81Config.acceptCommand("CODEC DOVI_P81",2160,1080,x->true)==null,"no malformed intent");
        dispatchPreference();
        byte[] au={0,0,1,0x40,1,9,0,0,0,1,0x42,1,8,0,0,1,0x44,1,7,0,0,1,0x26,1,(byte)128,0,0,1,0x7c,1,0x19,5};
        byte[] expected={0,0,0,1,0x40,1,9,0,0,0,1,0x42,1,8,0,0,0,1,0x44,1,7};
        check(Arrays.equals(DolbyP81Config.parameterSets(au,au.length),expected),"original CSD0 payloads only");
        check(DolbyP81Config.parameterSets(au,7)==null,"no fabricated missing parameter sets");
        System.out.println("Dolby P8.1 config: exact record, level width/PPS, gate rejection and original CSD passed");
    }
}
