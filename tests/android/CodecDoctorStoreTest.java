package com.vrfusion.tracker;

/** Pure cache and ticket fixtures with synthetic identifiers and timestamps only. */
public final class CodecDoctorStoreTest {
    private static void check(boolean ok){if(!ok)throw new AssertionError("codec doctor store");}
    private static final long TTL=CodecDoctorCache.DEFAULT_TTL_MS;
    private static CodecDoctorCache.CacheKey key(String profile){
        return key(profile,"build-a","driver-a");
    }
    private static CodecDoctorCache.CacheKey key(String profile,String build,String driver){
        CodecDoctorCache.CacheKey k=CodecDoctorCache.CacheKey.create(
                CodecDoctorCache.PROBE_SCHEMA_VERSION,"app-a",build,"codec-a","version-a",
                driver,"usb",profile,"nv12",1920,1080,120);
        check(k!=null);return k;
    }
    private static CodecDoctorCache.Evidence pass(long at){
        return new CodecDoctorCache.Evidence(CodecDoctorCache.Verdict.PASS,CodecDoctorCache.SkipReason.NONE,at);
    }
    private static CodecDoctorCache.Record good(CodecDoctorCache.CacheKey k,long at){
        CodecDoctorCache.Evidence pass=pass(at);
        return new CodecDoctorCache.Record(k,pass,pass,pass,pass);
    }
    private static void insert(CodecDoctorStore s,CodecDoctorCache.CacheKey k,long now){
        CodecDoctorStore.Ticket ticket=s.begin(k,now);check(ticket!=null&&s.complete(ticket,good(k,now),now));
    }

    public static void main(String[] args){
        CodecDoctorStore s=new CodecDoctorStore();
        CodecDoctorCache.CacheKey a=key("A"),b=key("B");
        check(!s.isProfileVerified(a,0)&&!s.isSurfaceSpeedVerified(a,0));
        CodecDoctorStore.Ticket first=s.begin(a,100);
        CodecDoctorStore.Ticket second=s.begin(b,101);
        CodecDoctorStore.Ticket third=s.begin(a,102);
        check(first!=null&&second!=null&&third!=null);
        check(!s.complete(first,good(a,102),102));
        check(!s.complete(second,good(b,102),102));
        check(s.complete(third,good(key("A"),102),102)); // value-equal key, exact ticket
        check(!s.complete(third,good(a,102),102)); // single-use
        check(s.isProfileVerified(a,102)&&s.isSurfaceSpeedVerified(a,102));
        check(!s.isProfileVerified(b,102));
        check(!s.isProfileVerified(key("A","build-b","driver-a"),102));
        check(!s.isProfileVerified(key("A","build-a","driver-b"),102));

        // A re-probe removes the prior PASS immediately. ImageReader or static
        // capability success cannot replace skipped SurfaceView or recovery.
        CodecDoctorStore.Ticket pending=s.begin(a,103);
        check(!s.isProfileVerified(a,103));
        CodecDoctorCache.Evidence pass=pass(103);
        CodecDoctorCache.Evidence skip=new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.SKIPPED,CodecDoctorCache.SkipReason.BUSY_SESSION,103);
        check(s.complete(pending,new CodecDoctorCache.Record(a,pass,pass,skip,pass),103));
        check(!s.isSurfaceSpeedVerified(a,103)&&!s.isProfileVerified(a,103));
        pending=s.begin(a,104);pass=pass(104);
        CodecDoctorCache.Evidence noRecovery=new CodecDoctorCache.Evidence(
                CodecDoctorCache.Verdict.UNKNOWN,CodecDoctorCache.SkipReason.NO_HARDWARE,104);
        check(s.complete(pending,new CodecDoctorCache.Record(a,pass,pass,pass,noRecovery),104));
        check(s.isSurfaceSpeedVerified(a,104)&&!s.isProfileVerified(a,104));

        // Per-tier timestamps must all be from the same probe interval.
        pending=s.begin(a,105);pass=pass(105);
        check(!s.complete(pending,new CodecDoctorCache.Record(a,pass,pass(104),pass,pass),105));
        check(!s.complete(pending,good(a,105),105)); // malformed result consumes its own ticket
        pending=s.begin(a,106);
        check(!s.complete(pending,good(a,107),106));
        pending=s.begin(a,107);
        check(!s.complete(pending,good(b,107),107));
        check(!s.isProfileVerified(a,107)&&!s.isProfileVerified(b,107));
        pending=s.begin(a,108);
        check(!s.complete(pending,null,108));
        CodecDoctorStore foreign=new CodecDoctorStore();
        CodecDoctorStore.Ticket foreignTicket=foreign.begin(a,109);
        pending=s.begin(a,109);
        check(!s.complete(foreignTicket,good(a,109),109));
        check(s.complete(pending,good(a,109),109));
        check(s.isProfileVerified(a,109+TTL-1));
        check(!s.isProfileVerified(a,109+TTL));
        check(!s.isSurfaceSpeedVerified(a,109+TTL));

        // Rollback invalidates the entire cache and active ticket; expiry may
        // never turn into PASS again merely because time moved backwards.
        pending=s.begin(b,109+TTL);
        check(!s.isProfileVerified(a,110));
        check(!s.complete(pending,good(b,109+TTL),109+TTL));
        check(!s.isProfileVerified(a,111));
        insert(s,a,112);pending=s.begin(b,113);s.invalidateAll();
        check(!s.isProfileVerified(a,113)&&!s.complete(pending,good(b,113),113));
        insert(s,a,114);
        check(!s.isProfileVerified(a,-1));
        check(!s.isProfileVerified(a,114));

        // Key size and retained record bound, deterministic oldest eviction.
        StringBuilder text=new StringBuilder();
        for(int i=0;i<CodecDoctorStore.MAX_KEY_FIELD_CHARS;i++)text.append('x');
        String max=text.toString();String tooLong=max+"x";
        check(s.begin(key(tooLong),115)==null);
        check(s.begin(key("profile",tooLong,"driver"),115)==null);
        check(s.begin(null,115)==null);
        insert(s,key(max),116);
        check(s.isProfileVerified(key(max),116));
        s.invalidateAll();
        for(int i=0;i<CodecDoctorStore.MAX_RECORDS+1;i++)insert(s,key("profile"+i),117+i);
        check(!s.isProfileVerified(key("profile0"),130));
        for(int i=1;i<=CodecDoctorStore.MAX_RECORDS;i++)check(s.isProfileVerified(key("profile"+i),130));
        // Replacing an existing entry does not evict an unrelated ninth key.
        insert(s,key("profile1"),131);
        for(int i=1;i<=CodecDoctorStore.MAX_RECORDS;i++)check(s.isProfileVerified(key("profile"+i),131));
        pending=s.begin(a,132);check(s.begin(null,132)==null);
        check(!s.complete(pending,good(a,132),132));
        System.out.println("CODEC_DOCTOR_STORE_PASS");
    }
}
