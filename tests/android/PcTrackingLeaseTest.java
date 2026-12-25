package com.vrfusion.tracker;

public final class PcTrackingLeaseTest {
    private static final String A = "0123456789abcdef0123456789abcdef";
    private static final String B = "abcdef0123456789abcdef0123456789";

    private static void equal(Object expected, Object actual) {
        if (!expected.equals(actual))
            throw new AssertionError("Expected " + expected + ", got " + actual);
    }

    public static void main(String[] args) {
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
        System.out.println("PC tracking ownership: stale stop/renew, replacement, expiry, manual preservation passed");
    }
}
