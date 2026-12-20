package com.vrfusion.tracker;

import java.util.Arrays;

public final class KvriPacketTest {
    public static void main(String[] args) {
        byte[] packet = new byte[KvriPacket.SIZE];
        KvriPacket.write(packet, (short) 1, 0x0102030405060708L,
                1f, 0.25f, -0.5f, 0.75f, 1.5f, -2.5f, 3.25f);
        String hex = "4b5652490100010008070605040302010000803f0000803e000000bf0000403f"
                + "0000c03f000020c0000050400000000000000000000000000000f041ef7b2d54";
        assertBytes(hex, packet);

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
