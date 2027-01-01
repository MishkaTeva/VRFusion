package com.vrfusion.tracker;

public final class GyroFreshnessTest {
    private static void check(boolean yes) {
        if (!yes) throw new AssertionError();
    }
    public static void main(String[] args) {
        final long ms = 1_000_000L;
        GyroFreshness g = new GyroFreshness();
        check(!g.usableAt(100 * ms, 100 * ms));
        check(g.accept(100 * ms, 100 * ms,0f,0f,0f));
        check(g.usableAt(100 * ms, 100 * ms));
        check(g.usableAt(149 * ms, 149 * ms));
        check(g.usableAt(150 * ms - 1, 150 * ms - 1));
        check(!g.usableAt(150 * ms, 150 * ms));
        // Fresh pose cannot repackage a frozen nonzero gyro, even indefinitely.
        check(!g.usableAt(10_000 * ms, 10_000 * ms));
        // Snapshot/send delay independently expires an otherwise usable pair.
        check(!g.usableAt(120 * ms, 150 * ms));
        // Future, rollback, duplicate and older callback do not replace the sample.
        check(!g.accept(101 * ms, 100 * ms,0f,0f,0f));
        check(!g.accept(100 * ms, 101 * ms,0f,0f,0f));
        check(!g.accept(99 * ms, 101 * ms,0f,0f,0f));
        check(!g.accept(110 * ms, 160 * ms,0f,0f,0f));
        check(!g.usableAt(99 * ms, 101 * ms));
        check(!g.usableAt(101 * ms, 100 * ms));
        check(g.usableAt(101 * ms, 101 * ms));
        check(g.accept(200 * ms, 249 * ms,0f,0f,0f));
        check(g.usableAt(200 * ms, 249 * ms));
        check(!g.usableAt(199 * ms, 249 * ms));
        // A new fault clears actual rate proof immediately; old faults and
        // delayed good callbacks cannot either revoke or resurrect the new proof.
        check(g.accept(250*ms,250*ms,60f,80f,0f));
        check(!g.accept(249*ms,251*ms,Float.MAX_VALUE,0f,0f)&&g.usableAt(251*ms,251*ms));
        check(!g.accept(252*ms,252*ms,80f,80f,0f)&&!g.usableAt(252*ms,252*ms));
        check(!g.accept(251*ms,253*ms,1f,2f,3f)&&!g.usableAt(253*ms,253*ms));
        check(!g.accept(252*ms,253*ms,1f,2f,3f));
        check(g.accept(253*ms,253*ms,1f,2f,3f)&&g.usableAt(253*ms,253*ms));
        check(!g.accept(254*ms,254*ms,Float.NaN,0f,0f)&&!g.usableAt(254*ms,254*ms));
        // Rate transition / restart invalidates old timestamp and permits new epoch.
        g.reset();
        check(!g.usableAt(201 * ms, 201 * ms));
        check(g.accept(1 * ms, 1 * ms,0f,0f,0f));
        check(g.usableAt(1 * ms, 1 * ms));
        g.reset();
        check(!g.accept(0L, 1L,0f,0f,0f));
        check(!g.accept(-1L, Long.MAX_VALUE,0f,0f,0f));
        check(g.accept(Long.MAX_VALUE - 1, Long.MAX_VALUE,0f,0f,0f));
        check(g.usableAt(Long.MAX_VALUE, Long.MAX_VALUE));
        // The actual final-send helper preserves the already captured KVRI pose
        // and recenter flags even when scheduling expires the captured gyro.
        g.reset();
        check(g.accept(100 * ms, 100 * ms,0f,0f,0f));
        long rotation = 110 * ms;
        long captured = g.captureAt(rotation, 120 * ms);
        check(captured == 100 * ms);
        byte[] packet = new byte[KvriPacket.SIZE], expected = new byte[KvriPacket.SIZE];
        short flags = 1;
        long stampUs = 123456L;
        KvriPacket.write(packet, flags, stampUs, 0.5f, 0.5f, 0.5f, 0.5f, 1f, 2f, -3f);
        byte[] original = packet.clone();
        check(!g.clearExpiredPacket(packet, captured, rotation, 150 * ms - 1,
                flags, stampUs, 0.5f, 0.5f, 0.5f, 0.5f, 1f, 2f, -3f));
        check(java.util.Arrays.equals(packet, original));
        check(g.clearExpiredPacket(packet, captured, rotation, 150 * ms,
                flags, stampUs, 0.5f, 0.5f, 0.5f, 0.5f, 1f, 2f, -3f));
        KvriPacket.write(expected, flags, stampUs, 0.5f, 0.5f, 0.5f, 0.5f, 0f, 0f, 0f);
        check(java.util.Arrays.equals(packet, expected));
        // A newly accepted gyro cannot bless an already captured old vector.
        g.reset();
        check(g.accept(200 * ms, 200 * ms,0f,0f,0f));
        captured = g.captureAt(210 * ms, 210 * ms);
        check(g.accept(205 * ms, 211 * ms,0f,0f,0f));
        System.arraycopy(original, 0, packet, 0, packet.length);
        check(g.clearExpiredPacket(packet, captured, 210 * ms, 211 * ms,
                flags, stampUs, 0.5f, 0.5f, 0.5f, 0.5f, 1f, 2f, -3f));
        check(java.util.Arrays.equals(packet, expected));
        // A fresh invalid event between pose capture and native send cannot
        // leave the already-formatted prior rate in an otherwise valid pose.
        g.reset();check(g.accept(300*ms,300*ms,1f,2f,-3f));
        captured=g.captureAt(310*ms,310*ms);
        check(!g.accept(311*ms,311*ms,Float.MAX_VALUE,0f,0f));
        System.arraycopy(original,0,packet,0,packet.length);
        check(g.clearExpiredPacket(packet,captured,310*ms,311*ms,
                flags,stampUs,0.5f,0.5f,0.5f,0.5f,1f,2f,-3f));
        check(java.util.Arrays.equals(packet,expected));
        System.out.println("GYRO_FRESHNESS_PASS");
    }
}
