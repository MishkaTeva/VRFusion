package com.vrfusion.tracker;

public final class PcTrackingLeaseTest {
    private static final String A = "0123456789abcdef0123456789abcdef";
    private static final String B = "abcdef0123456789abcdef0123456789";

    private static void equal(Object expected, Object actual) {
        if (!expected.equals(actual))
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    private static void rejectedActions() {
        PcTrackingLease.StartOrder order=new PcTrackingLease.StartOrder();
        PcTrackingLease lease=new PcTrackingLease();
        order.observe(19);
        equal(PcTrackingLease.StartOrder.RejectedAction.RETIRE_IDLE,order.rejectedAction(false,lease.isPcOwned()));
        equal(19,order.latestStartId());
        // A second idle control advances only the Android start ID; neither
        // creates a resolver generation or ownership. Retirement uses its ID.
        order.observe(20);
        equal(PcTrackingLease.StartOrder.RejectedAction.RETIRE_IDLE,order.rejectedAction(false,lease.isPcOwned()));
        equal(20,order.latestStartId());equal(false,order.pending());
        equal(PcTrackingLease.Status.STALE,lease.renew(A,1));
        lease.manualStart();
        equal(PcTrackingLease.StartOrder.RejectedAction.KEEP_MANUAL,order.rejectedAction(true,lease.isPcOwned()));
        long manual=order.begin("manual.example");order.observe(21);
        equal(PcTrackingLease.StartOrder.RejectedAction.KEEP_MANUAL,order.rejectedAction(false,lease.isPcOwned()));
        equal(true,order.matchesPendingTarget("manual.example"));
        equal(true,order.finish(manual));equal(21,order.latestStartId());
        equal(PcTrackingLease.Status.MANUAL,lease.renew(A,1));
        lease.clear();
        equal(PcTrackingLease.Claim.OWNED,lease.claim(A,true,100));
        long pending=order.begin("pc.example");order.observe(22);
        equal(PcTrackingLease.StartOrder.RejectedAction.KEEP_PC,order.rejectedAction(false,lease.isPcOwned()));
        equal(true,order.matchesPendingTarget("pc.example"));equal(true,order.finish(pending));
        equal(PcTrackingLease.StartOrder.RejectedAction.KEEP_PC,order.rejectedAction(true,lease.isPcOwned()));
        // Even an inconsistent owned-but-not-running snapshot is not ours to retire.
        equal(PcTrackingLease.StartOrder.RejectedAction.KEEP_PC,order.rejectedAction(false,lease.isPcOwned()));
        equal(true,lease.liveOwner(A,100+PcTrackingLease.TTL_MS-1));
        equal(false,lease.liveOwner(A,100+PcTrackingLease.TTL_MS)); // rejection did not renew
        equal(22,order.latestStartId());
        lease.clear();order.observe(23);
        equal(PcTrackingLease.StartOrder.RejectedAction.RETIRE_IDLE,order.rejectedAction(false,lease.isPcOwned()));
        long next=order.begin("new.example");order.observe(24);
        equal(PcTrackingLease.StartOrder.RejectedAction.KEEP_MANUAL,order.rejectedAction(false,lease.isPcOwned()));
        equal(true,order.finish(next));equal(24,order.latestStartId());
    }

    private static void readOnlyAuthorityAndClockBounds(){
        PcTrackingLease lease=new PcTrackingLease();
        equal(PcTrackingLease.Claim.INVALID,lease.claim(A,true,-1));
        equal(PcTrackingLease.Claim.INVALID,lease.claim(A,true,Long.MAX_VALUE));
        equal(PcTrackingLease.Claim.OWNED,lease.claim(A,true,100));
        equal(false,lease.liveOwner(A,99));
        equal(false,lease.liveOwner(B,100));
        equal(PcTrackingLease.Status.OWNED,lease.renew(A,110));
        equal(false,lease.liveOwner(A,109));
        equal(PcTrackingLease.Status.EXPIRED,lease.renew(A,109));
        equal(PcTrackingLease.Claim.CONFLICT,lease.claim(A,true,109));
        equal(true,lease.liveOwner(A,110+PcTrackingLease.TTL_MS-1));
        equal(false,lease.liveOwner(A,110+PcTrackingLease.TTL_MS)); // read does not renew
        equal(PcTrackingLease.Status.STALE,lease.release(B));
        equal(PcTrackingLease.Status.STOPPED,lease.release(A));
        equal(PcTrackingLease.Claim.OWNED,lease.claim(B,true,20000));
        equal(false,lease.liveOwner(A,20001));
        lease.manualStart();
        equal(false,lease.liveOwner(B,20001)); // manual/borrowed tracker has no PC authority
        equal(PcTrackingLease.Claim.MANUAL,lease.claim(A,true,20001));
        equal(false,lease.liveOwner(A,20002));
    }

    private static void boundedDnsReceipt() {
        PcTrackingLease.StartOrder order=new PcTrackingLease.StartOrder();
        PcTrackingLease owned=new PcTrackingLease();
        final long start=1000L,budget=PcTrackingLease.StartOrder.RESOLUTION_TIMEOUT_MS;
        order.observe(10);
        long first=order.begin("old.example");
        equal(true,order.armResolution(first,start));
        equal(false,order.armResolution(first,start+1)); // same retry must not extend DNS
        equal(false,order.resolutionCurrent(first,start-1));
        equal(true,order.resolutionCurrent(first,start));
        equal(true,order.resolutionCurrent(first,start+budget-1));
        equal(false,order.resolutionCurrent(first,start+budget));
        equal(PcTrackingLease.Claim.OWNED,owned.claim(A,true,start));
        equal(PcTrackingLease.Claim.OWNED,owned.claim(A,order.matchesPendingTarget("OLD.EXAMPLE"),start+budget-1));
        equal(true,owned.liveOwner(A,start+budget)); // renewal ≠ DNS authority
        equal(false,order.resolutionCurrent(first,start+budget));
        // A timeout retires exactly its callback generation. A delayed result
        // that would otherwise succeed cannot affect the replacement start.
        equal(true,order.finish(first));equal(false,order.pending());
        order.observe(11);long replacement=order.begin("new.example");
        equal(true,order.armResolution(replacement,start+budget));
        equal(false,order.finish(first));equal(false,order.resolutionCurrent(first,start+budget+1));
        equal(true,order.resolutionCurrent(replacement,start+budget+1));
        equal(true,order.finish(replacement));equal(false,order.resolutionCurrent(replacement,start+budget+1));
        long stopped=order.begin("stop.example");equal(true,order.armResolution(stopped,start+budget));
        order.cancel();equal(false,order.finish(stopped));equal(false,order.resolutionCurrent(stopped,start+budget+1));
        long extreme=order.begin("extreme.example");equal(true,order.armResolution(extreme,Long.MAX_VALUE-1));
        equal(true,order.resolutionCurrent(extreme,Long.MAX_VALUE)); // no overflow constructing deadline
        order.cancel();
    }

    public static void main(String[] args) {
        rejectedActions();
        boundedDnsReceipt();
        readOnlyAuthorityAndClockBounds();
        PcTrackingLease lease = new PcTrackingLease();
        equal(PcTrackingLease.Claim.INVALID, lease.claim("bad", true, 0));
        equal(PcTrackingLease.Claim.OWNED, lease.claim(A, true, 0));
        equal(PcTrackingLease.Status.STALE, lease.release(B));
        equal(PcTrackingLease.Status.OWNED, lease.renew(A, 14999));
        equal(false, lease.expire(15000));
        equal(PcTrackingLease.Status.EXPIRED, lease.renew(A, 29999));
        equal(PcTrackingLease.Claim.CONFLICT, lease.claim(A, true, 29999));
        equal(true, lease.expire(29999));
        equal(PcTrackingLease.Status.STALE, lease.release(A));
        equal(PcTrackingLease.Claim.OWNED, lease.claim(A, true, 40000));
        equal(PcTrackingLease.Claim.CONFLICT, lease.claim(B, false, 40001));
        equal(PcTrackingLease.Status.OWNED, lease.renew(A, 40002));
        equal(PcTrackingLease.Claim.CONFLICT, lease.claim(B, true, 40003));
        equal(PcTrackingLease.Status.STOPPED, lease.release(A));
        equal(PcTrackingLease.Claim.OWNED, lease.claim(B, true, 40003));
        equal(PcTrackingLease.Status.STALE, lease.release(A));
        equal(PcTrackingLease.Status.STALE, lease.renew(A, 40004));
        equal(PcTrackingLease.Status.STOPPED, lease.release(B));
        equal(false, lease.isPcOwned());
        lease.manualStart();
        equal(PcTrackingLease.Claim.CONFLICT, lease.claim(A, false, 50000));
        equal(PcTrackingLease.Claim.MANUAL, lease.claim(A, true, 50001));
        equal(PcTrackingLease.Status.MANUAL, lease.renew(A, 50002));
        equal(PcTrackingLease.Status.MANUAL, lease.release(A));
        equal(false, lease.expire(Long.MAX_VALUE));
        equal(false, lease.isPcOwned());
        lease.clear();
        equal(PcTrackingLease.Claim.OWNED, lease.claim(B, true, 60000));
        lease.manualStart();
        equal(PcTrackingLease.Status.MANUAL, lease.release(B));
        equal(false, lease.expire(Long.MAX_VALUE));
        PcTrackingLease.AudioLease clockAudio = new PcTrackingLease.AudioLease(A, 100);
        equal(false,clockAudio.live(99));
        equal(false,clockAudio.renew(A,99));
        equal(true,clockAudio.renew(A,200));
        equal(false,clockAudio.renew(A,199));
        equal(false,clockAudio.claimConnection(A,199));
        equal(false,clockAudio.expire(199)); // old watchdog cannot revoke renewal
        equal(true,clockAudio.claimConnection(A,200));
        equal(true,clockAudio.live(15199));
        equal(false,clockAudio.live(15200));
        final long max=Long.MAX_VALUE;
        boolean rejectedClock=false;
        try{new PcTrackingLease.AudioLease(A,max-PcTrackingLease.TTL_MS+1);}catch(IllegalArgumentException expected){rejectedClock=true;}
        equal(true,rejectedClock);
        PcTrackingLease.AudioLease endAudio=new PcTrackingLease.AudioLease(A,max-PcTrackingLease.TTL_MS);
        equal(false,endAudio.renew(A,max-PcTrackingLease.TTL_MS+1));
        equal(true,endAudio.live(max-1));equal(true,endAudio.expire(max));
        PcTrackingLease.AudioLease audio = new PcTrackingLease.AudioLease(A, 100000);
        equal(true,audio.live(114999));
        equal(false,audio.renew(B,114999)); // manual status alone never authorizes other token
        equal(true,audio.renew(A,114999));
        equal(false,audio.expire(115000)); // fresh renewal wins old watchdog
        equal(false,audio.renew(A,129999)); // cannot revive expired offer
        equal(true,audio.expire(129999));
        equal(false,audio.live(130000));
        equal(false,audio.renew(A,130000));
        lease.manualStart();
        equal(PcTrackingLease.Status.MANUAL,lease.renew(A,130000));
        equal(false,lease.expire(Long.MAX_VALUE)); // audio expiry never owns/stops manual tracking
        PcTrackingLease.AudioLease replacement=new PcTrackingLease.AudioLease(B,140000);
        equal(false,replacement.renew(A,140001));
        replacement.close();equal(false,replacement.live(140002));
        // Only a live, exactly authenticated offer may claim once.
        PcTrackingLease.AudioLease single=new PcTrackingLease.AudioLease(A,150000);
        equal(false,single.claimConnection(B,150001)); // wrong token does not consume offer
        equal(true,single.claimConnection(A,150002));
        equal(false,single.claimConnection(A,150003));
        equal(true,single.renew(A,150004)); // keep the current connection alive
        equal(false,single.claimConnection(A,150005)); // PC_RENEW is not reoffer
        single.close();
        equal(false,single.renew(A,150006));
        equal(false,single.claimConnection(A,150006));
        PcTrackingLease.AudioLease explicitReoffer=new PcTrackingLease.AudioLease(A,150007);
        equal(true,explicitReoffer.claimConnection(A,150008));
        PcTrackingLease.AudioLease expired=new PcTrackingLease.AudioLease(A,170000);
        equal(false,expired.claimConnection(A,185000)); // exact TTL boundary

        // Recenter, mic and rejected requests still advance Android's startId,
        // but must not supersede the accepted start awaiting DNS.
        PcTrackingLease.StartOrder order = new PcTrackingLease.StartOrder();
        order.observe(10);
        long first = order.begin("PC.Example");
        order.observe(11);
        order.observe(12);
        order.observe(13);
        equal(13, order.latestStartId());
        equal(true, order.pending());
        equal(true, order.finish(first));
        equal(false, order.pending());
        equal(false, order.finish(first));
        order.observe(14);
        long superseded = order.begin("old.example");
        order.observe(15);
        long latest = order.begin("new.example");
        equal(false, order.finish(superseded));
        equal(true, order.pending());
        equal(true, order.finish(latest));
        order.observe(16);
        long stopped = order.begin("stopped.example");
        order.cancel();
        equal(false, order.finish(stopped));
        equal(false, order.pending());

        PcTrackingLease pendingLease = new PcTrackingLease();
        equal(PcTrackingLease.Claim.OWNED, pendingLease.claim(A, true, 200000));
        long resolving = order.begin("expired.example");
        equal(true, pendingLease.liveOwner(A, 214999));
        equal(false, pendingLease.liveOwner(B, 214999));
        equal(false, pendingLease.liveOwner(A, 215000)); // exact deadline, not a renewal
        equal(true, pendingLease.expire(215000));
        order.cancel();
        equal(false, order.finish(resolving));
        equal(false, pendingLease.liveOwner(A, 215001));
        equal(PcTrackingLease.Claim.OWNED, pendingLease.claim(B, true, 216000));
        equal(false, pendingLease.liveOwner(A, 216001));
        equal(true, pendingLease.liveOwner(B, 216001));

        PcTrackingLease.StartOrder pendingOrder = new PcTrackingLease.StartOrder();
        PcTrackingLease pc = new PcTrackingLease();
        equal(PcTrackingLease.Claim.OWNED, pc.claim(A, true, 300000));
        long accepted = pendingOrder.begin(" PC.Example ");
        equal(true, pendingOrder.matchesPendingTarget("pc.example"));
        equal(false, pendingOrder.matchesPendingTarget("different.example"));
        equal(PcTrackingLease.Claim.CONFLICT, pc.claim(A, pendingOrder.matchesPendingTarget("different.example"), 300010));
        equal(PcTrackingLease.Claim.CONFLICT, pc.claim(B, pendingOrder.matchesPendingTarget("pc.example"), 300020));
        equal(PcTrackingLease.Claim.OWNED, pc.claim(A, pendingOrder.matchesPendingTarget("pc.example"), 314999));
        equal(true, pc.liveOwner(A, 315000)); // same pending target can genuinely renew
        equal(true, pendingOrder.finish(accepted)); // retry leaves the original DNS ticket intact
        equal(false, pendingOrder.matchesPendingTarget("different.example"));

        PcTrackingLease manual = new PcTrackingLease();
        manual.manualStart();
        long manualLookup = pendingOrder.begin("manual.example");
        equal(PcTrackingLease.Claim.MANUAL, manual.claim(A, pendingOrder.matchesPendingTarget("manual.example"), 400000));
        equal(false, pendingOrder.canBorrowManual(false)); // unresolved tracker
        equal(false, pendingOrder.canBorrowManual(true)); // active tracker retargeting
        equal(PcTrackingLease.Claim.CONFLICT, manual.claim(A, pendingOrder.matchesPendingTarget("other.example"), 400001));
        equal(true, pendingOrder.finish(manualLookup));
        equal(false, pendingOrder.canBorrowManual(false));
        equal(true, pendingOrder.canBorrowManual(true));
        equal(PcTrackingLease.Status.MANUAL, manual.renew(A, 400002));

        pendingOrder.begin("[FE80::1%wlan0]");
        equal(true, pendingOrder.matchesPendingTarget("fe80::1%wlan0"));
        equal(false, pendingOrder.matchesPendingTarget("fe80::1%WLAN0"));
        pendingOrder.cancel();
        equal(false, pendingOrder.matchesPendingTarget("fe80::1%wlan0"));
        equal(true,PcTrackingLease.StartOrder.sameTarget("[FE80::1%wlan0]","fe80::1%wlan0"));
        equal(false,PcTrackingLease.StartOrder.sameTarget("fe80::1%WLAN0","fe80::1%wlan0"));
        equal(true,PcTrackingLease.StartOrder.sameTarget("PC.EXAMPLE","pc.example"));
        equal(false,PcTrackingLease.StartOrder.sameTarget(null,"pc.example"));
        PcTrackingLease.AudioLease borrowed=new PcTrackingLease.AudioLease(A,500000);
        equal(PcTrackingLease.AudioOffer.REUSE,PcTrackingLease.audioOffer(borrowed.matches(A,500001),false));
        equal(PcTrackingLease.AudioOffer.CONFLICT,PcTrackingLease.audioOffer(borrowed.matches(B,500001),borrowed.live(500001)));
        equal("STALE",PcTrackingLease.renewReply(PcTrackingLease.Status.MANUAL,true,borrowed.renew(B,500002),false));
        equal(true,borrowed.matches(A,500003));
        equal("MANUAL",PcTrackingLease.renewReply(PcTrackingLease.Status.MANUAL,true,borrowed.renew(A,500004),true));
        equal("EXPIRED",PcTrackingLease.renewReply(PcTrackingLease.Status.MANUAL,true,borrowed.renew(A,515004),true));
        equal(PcTrackingLease.AudioOffer.REPLACE,PcTrackingLease.audioOffer(false,borrowed.live(515004)));
        equal("PENDING",PcTrackingLease.renewReply(PcTrackingLease.Status.MANUAL,false,false,false));
        equal("OWNED",PcTrackingLease.renewReply(PcTrackingLease.Status.OWNED,true,false,false)); // sensor ownership not audio readiness
        equal("STALE",PcTrackingLease.renewReply(PcTrackingLease.Status.STALE,true,false,false));
        equal(false,PcTrackingLease.validToken(A.toUpperCase(java.util.Locale.ROOT)));
        equal(false,PcTrackingLease.validToken(A+"0"));
        equal(false,PcTrackingLease.validToken(A.substring(0,31)+"g"));
        System.out.println("PC tracking ownership: stale stop/renew, replacement, expiry, manual preservation and pending starts passed");
    }
}
