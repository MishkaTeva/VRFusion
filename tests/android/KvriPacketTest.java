package com.vrfusion.tracker;

import java.util.Arrays;

public final class KvriPacketTest {
    public static void main(String[] args) {
        // Sample 10ms before the callback; elapsed clock includes 9s of sleep.
        long stamp=KvriPacket.sensorStampUs(10_990_000_000L,11_000_000_000L,2_000_000_000L,0);
        if(stamp!=1_990_000L)throw new AssertionError("wrong sender time base or lost sample age");
        long wake=KvriPacket.sensorStampUs(21_000_000_000L,21_000_000_000L,2_010_000_000L,stamp);
        if(wake!=2_010_000L)throw new AssertionError("deep sleep caused clock jump");
        if(KvriPacket.sensorStampUs(21_000_000_000L,21_000_000_000L,2_010_000_000L,wake)!=0
                ||KvriPacket.sensorStampUs(20_999_999_999L,21_000_000_000L,2_010_000_000L,wake)!=0
                ||KvriPacket.sensorStampUs(10,9,10,0)!=0
                ||KvriPacket.sensorStampUs(0,10,10,0)!=0
                ||KvriPacket.sensorStampUs(1,100_000_001L,3_000_000_000L,0)!=0
                ||KvriPacket.sensorStampUs(1,10,2,0)!=0)
            throw new AssertionError("invalid, duplicate, stale or regressing sample accepted");
        // Nanosecond-to-microsecond boundary and clock-read skew must never
        // manufacture a timestamp later than the sampled uptime.
        if(KvriPacket.sensorStampUs(1,100_000_000L,3_000_000_000L,0)!=2_900_000L
                ||KvriPacket.sensorStampUs(2_000_001L,2_000_001L,2_000_000L,2000)!=0
                ||KvriPacket.sensorStampUs(2_001_000L,2_001_000L,2_001_000L,2000)!=2001
                ||KvriPacket.sensorStampUs(1,Long.MAX_VALUE,Long.MAX_VALUE,0)!=0
                ||KvriPacket.sensorStampUs(1,2,Long.MIN_VALUE,0)!=0)
            throw new AssertionError("timestamp boundary or clock skew changed");
        // The same freshness gate is used at callback, commit and final send.
        long event=1_000_000_000L;
        if(!KvriPacket.rotationFresh(event,event)||!KvriPacket.rotationFresh(event,event+99_999_999L)
                ||KvriPacket.rotationFresh(event,event+100_000_000L)||KvriPacket.rotationFresh(event,event-1)
                ||KvriPacket.rotationFresh(Long.MIN_VALUE,Long.MAX_VALUE))throw new AssertionError("local rotation age boundary");
        byte[] packet = new byte[KvriPacket.SIZE];
        KvriPacket.write(packet, (short) 1, 0x0102030405060708L,
                1f, 0.25f, -0.5f, 0.75f, 1.5f, -2.5f, 3.25f);
        String hex = "4b5652490100010008070605040302010000803f0000803e000000bf0000403f"
                + "0000c03f000020c0000050400000000000000000000000000000f041ef7b2d54";
        assertBytes(hex, packet);

        // The serialized quaternion/timestamp/flag and checksum remain valid
        // when pathological finite or nonfinite angular-rate fields are replaced.
        byte[] zero=new byte[KvriPacket.SIZE],bad=new byte[KvriPacket.SIZE];
        KvriPacket.write(zero,(short)1,456L,1f,0f,0f,0f,0f,0f,0f);
        for(float[] rate:new float[][]{{Float.MAX_VALUE,0,0},{80,80,0},{Float.NaN,0,0},{0,Float.POSITIVE_INFINITY,0}}){
            KvriPacket.write(bad,(short)1,456L,1f,0f,0f,0f,rate[0],rate[1],rate[2]);
            if(!Arrays.equals(zero,bad))throw new AssertionError("unsafe gyro leaked or altered orientation/time/flags");
        }
        if(!KvriPacket.gyroRateUsable(60,80,0)||KvriPacket.gyroRateUsable(100.01f,0,0))throw new AssertionError("gyro magnitude guard boundary");
        // A subsequent sensor update rewrites the same backing array, including flags and checksum.
        KvriPacket.write(packet, (short) 0, 9L, 0.5f, -0.5f, 0.5f, -0.5f, -1f, 2f, -3f);
        assertBytes("4b5652490100000009000000000000000000003f000000bf0000003f000000bf"
                + "000080bf00000040000040c00000000000000000000000000000f041cf6a104d", packet);
        System.out.println("KVRI production serializer golden fixtures passed");
    }

    private static void assertBytes(String hex, byte[] packet) {
        byte[] golden = new byte[hex.length() / 2];
        for (int i = 0; i < golden.length; i++) {
            golden[i] = (byte) Integer.parseInt(hex.substring(i * 2, i * 2 + 2), 16);
        }
        if (!Arrays.equals(golden, packet)) throw new AssertionError("KVRI wire format changed");
    }
}
