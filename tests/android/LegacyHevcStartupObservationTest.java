package com.vrfusion.tracker;

import java.util.HashMap;
import java.util.Map;

public final class LegacyHevcStartupObservationTest {
    private static void check(boolean yes, String message) { if (!yes) throw new AssertionError(message); }
    private static Map<String,Integer> fields(String result) {
        check(!result.isEmpty(), "expected one bounded report");
        Map<String,Integer> out = new HashMap<>();
        for (String part : result.trim().split(" ")) {
            String[] kv = part.split("=");
            check(kv.length == 2 && out.put(kv[0], Integer.parseInt(kv[1])) == null, "exact numeric fields");
        }
        check(out.size() == 23, "bounded schema");
        return out;
    }
    private static void expect(Map<String,Integer> data, String key, int value) {
        check(data.containsKey(key) && data.get(key) == value, key + " expected " + value + " got " + data.get(key));
    }
    private static void timeout(LegacyHevcStartupObservation o, Object owner, long now) {
        o.dequeue(owner, false, false, now, now+10_000_000L);
        o.dequeue(owner, true, false, now+11_000_000L, now+21_000_000L);
        o.timeout(owner, now+21_000_000L);
    }
    public static void main(String[] args) {
        Object owner = new Object(), other = new Object();
        LegacyHevcStartupObservation startup = new LegacyHevcStartupObservation(1000);
        startup.format(owner, 2000); // before any complete AU: no observation
        check(!startup.begin(owner, false, 3000), "skip counted but not attempted");
        startup.dequeue(owner, false, false, 3000, 4000); // forbidden skipped callback ignored
        startup.format(owner,4000); // before the first accepted complete AU: unobserved
        check(startup.begin(owner, true, 5000), "accepted AU");
        startup.dequeue(owner, false, false, 6000, 8000);
        startup.format(owner, 9000); // metadata is not output
        startup.dequeue(owner, true, false, 10000, 12000);
        startup.timeout(owner, 12000);
        startup.timeout(owner, 12001); // duplicate terminal ignored
        startup.format(owner, 13000);
        check(startup.begin(owner, true, 14000), "recovery IDR accepted");
        startup.dequeue(owner, false, true, 15000, 18000);
        startup.dequeue(owner, true, true, 18000, 19000); // no retry following an available buffer
        startup.queued(owner, 19000);
        startup.queued(owner, 19001); // duplicate terminal ignored
        startup.output(owner, true, false, 21000);
        startup.output(owner, true, true, 23000);
        startup.output(owner, true, true, 25000);
        Map<String,Integer> data=fields(startup.finish(owner));
        expect(data,"legacyStartupAus",3); expect(data,"startupAccepted",2); expect(data,"startupSkipped",1);
        expect(data,"startupQueued",1); expect(data,"startupTimeouts",1); expect(data,"startupFirstTimeoutAu",2);
        expect(data,"startupIncompleteAu",0); expect(data,"startupTooLarge",0);
        expect(data,"startupTimeoutBeforeReady",1); expect(data,"startupFirstCalls",2); expect(data,"startupFirstUnavailable",1);
        expect(data,"startupFirstWaitTotalUs",5); expect(data,"startupFirstWaitMaxUs",3);
        expect(data,"startupSecondCalls",1); expect(data,"startupSecondUnavailable",1);
        expect(data,"startupSecondWaitTotalUs",2); expect(data,"startupStartToAuUs",2);
        expect(data,"startupFirstQueueUs",16); expect(data,"startupFirstFormatUs",6); expect(data,"startupFirstReadyUs",18);
        expect(data,"startupFirstSubmittedUs",20);
        check(startup.finish(owner).isEmpty() && !startup.canBegin(), "report one-shot");

        LegacyHevcStartupObservation afterReady = new LegacyHevcStartupObservation(0);
        afterReady.begin(owner,true,1);
        afterReady.dequeue(owner,false,true,2,3);
        afterReady.queued(owner,4);
        afterReady.output(owner,true,false,5);
        afterReady.begin(owner,true,6);
        timeout(afterReady,owner,7);
        data=fields(afterReady.finish(owner));
        expect(data,"startupTimeoutBeforeReady",0); expect(data,"startupFirstTimeoutAu",2);
        expect(data,"startupFirstFormatUs",-1); expect(data,"startupFirstSubmittedUs",-1);

        LegacyHevcStartupObservation cap = new LegacyHevcStartupObservation(0);
        for (int i=0;i<8;i++) {
            check(cap.begin(owner,true,i*10L), "first eight complete AUs");
            cap.dequeue(owner,false,true,i*10L,i*10L+1L);
            cap.queued(owner,i*10L+2L);
        }
        check(!cap.begin(owner,true,80) && !cap.collecting(), "ninth AU retires collection");
        cap.format(owner,81); cap.output(owner,true,true,82); cap.queued(owner,83);
        data=fields(cap.finish(owner));
        expect(data,"legacyStartupAus",8); expect(data,"startupCap",1); expect(data,"startupQueued",8);
        expect(data,"startupIncompleteAu",0);
        expect(data,"startupFirstReadyUs",-1); expect(data,"startupFirstFormatUs",-1);

        // A sample may be emitted inside drainNow between the unavailable first dequeue
        // and its existing second attempt. It must identify the unfinished AU, not success.
        LegacyHevcStartupObservation mid = new LegacyHevcStartupObservation(0);
        mid.begin(owner,true,1);
        mid.dequeue(owner,false,false,2,10002);
        data=fields(mid.finish(owner));
        expect(data,"startupIncompleteAu",1); expect(data,"startupFirstUnavailable",1);
        expect(data,"startupSecondCalls",0); expect(data,"startupTimeouts",0); expect(data,"startupQueued",0);
        mid.dequeue(owner,true,false,10003,20003); mid.timeout(owner,20004);
        check(mid.finish(owner).isEmpty(), "late retry cannot mutate/report retired sample");
        LegacyHevcStartupObservation oversized = new LegacyHevcStartupObservation(0);
        oversized.begin(owner,true,1);
        oversized.dequeue(owner,false,true,2,3);
        oversized.tooLarge(owner,4);
        oversized.tooLarge(owner,5); // once only
        data=fields(oversized.finish(owner));
        expect(data,"startupTooLarge",1); expect(data,"startupIncompleteAu",0); expect(data,"startupQueued",0);
        LegacyHevcStartupObservation skippedOnly = new LegacyHevcStartupObservation(0);
        skippedOnly.begin(owner,false,1); skippedOnly.format(owner,2);
        data=fields(skippedOnly.finish(owner));
        expect(data,"startupSkipped",1); expect(data,"startupIncompleteAu",0); expect(data,"startupFirstFormatUs",-1);
        LegacyHevcStartupObservation shortSample = new LegacyHevcStartupObservation(0);
        shortSample.begin(owner,true,1);
        data=fields(shortSample.finish(owner)); expect(data,"startupIncompleteAu",1); expect(data,"startupFirstCalls",0);

        LegacyHevcStartupObservation saturate = new LegacyHevcStartupObservation(-100);
        saturate.begin(owner,true,3_000_000_000L);
        saturate.dequeue(owner,false,true,3_100_000_000L,6_100_000_000L);
        saturate.queued(owner,6_100_000_000L);
        saturate.begin(owner,true,6_100_000_001L);
        saturate.dequeue(owner,false,true,6_100_000_001L,9_100_000_001L);
        data=fields(saturate.finish(owner));
        expect(data,"startupStartToAuUs",2_000_000); expect(data,"startupFirstWaitTotalUs",2_000_000);
        expect(data,"startupFirstWaitMaxUs",2_000_000); expect(data,"startupFirstQueueUs",2_000_000);

        LegacyHevcStartupObservation rollback = new LegacyHevcStartupObservation(0);
        rollback.begin(owner,true,5000);
        rollback.dequeue(owner,false,true,6000,8000); rollback.queued(owner,9000);
        rollback.output(owner,true,true,8999);
        data=fields(rollback.finish(owner));
        expect(data,"startupQueued",1); expect(data,"startupFirstQueueUs",-1); expect(data,"startupStartToAuUs",-1);
        expect(data,"startupFirstWaitTotalUs",-1);
        LegacyHevcStartupObservation overflow = new LegacyHevcStartupObservation(Long.MIN_VALUE);
        overflow.begin(owner,true,Long.MAX_VALUE);
        data=fields(overflow.finish(owner)); expect(data,"startupStartToAuUs",-1);
        expect(data,"startupFirstCalls",0); expect(data,"startupFirstWaitTotalUs",-1);

        LegacyHevcStartupObservation stale = new LegacyHevcStartupObservation(0);
        stale.begin(owner,true,1); stale.dequeue(other,false,true,2,3);
        check(stale.finish(owner).isEmpty(), "peer replacement retires sample");
        LegacyHevcStartupObservation stopped = new LegacyHevcStartupObservation(0);
        stopped.begin(owner,true,1); stopped.cancel(); stopped.output(owner,true,true,2);
        check(stopped.finish(owner).isEmpty(), "stop suppresses report");
        LegacyHevcStartupObservation empty = new LegacyHevcStartupObservation(0);
        check(empty.finish(owner).isEmpty(), "no complete AU, no evidence");
        LegacyHevcStartupObservation unknown = new LegacyHevcStartupObservation(0);
        unknown.begin(owner,true,1); unknown.format(owner,2); unknown.output(null,true,true,3);
        check(unknown.finish(owner).isEmpty(), "unbound/retired peer cannot publish");
        LegacyHevcStartupObservation fresh = new LegacyHevcStartupObservation(0);
        fresh.begin(other,true,1);
        data=fields(fresh.finish(other)); expect(data,"legacyStartupAus",1); expect(data,"startupQueued",0);
        expect(data,"startupFirstReadyUs",-1);
        System.out.println("LEGACY_HEVC_STARTUP_OBSERVATION_PASS");
    }
}
