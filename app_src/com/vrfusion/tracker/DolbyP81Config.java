package com.vrfusion.tracker;

import java.io.ByteArrayOutputStream;
import java.util.Arrays;

/** Dolby Vision P8.1 contract: actual sender DV configuration record, never synthesized. */
final class DolbyP81Config {
    // Dolby public level table, IDs 1..13: maximum decoded width and pixels/s.
    private static final int[] WIDTH = {0,1280,1280,1920,2560,3840,3840,3840,3840,3840,3840,7680,7680,7680};
    private static final long[] PPS = {0,22118400L,27648000L,49766400L,62208000L,124416000L,199065600L,248832000L,
            398131200L,497664000L,995328000L,995328000L,1990656000L,3981312000L};
    final float fps;
    final int levelId;
    private final byte[] config;

    private DolbyP81Config(float fps, int levelId, byte[] config) {
        this.fps = fps;
        this.levelId = levelId;
        this.config = config;
    }

    static double maximumFps(int levelId, int width, int height) {
        if (levelId <= 0 || levelId >= WIDTH.length || width <= 0 || height <= 0 || width > WIDTH[levelId]) return 0;
        return PPS[levelId] / ((double)width * height);
    }

    static int androidLevel(int levelId) { return levelId >= 1 && levelId <= 13 ? 1 << (levelId - 1) : 0; }
    static int levelId(int androidLevel) {
        if (androidLevel <= 0 || (androidLevel & (androidLevel - 1)) != 0) return 0;
        int id = Integer.numberOfTrailingZeros(androidLevel) + 1;
        return id <= 13 ? id : 0;
    }

    static DolbyP81Config acceptCommand(String command,int width,int height,
                                        java.util.function.Predicate<DolbyP81Config> gate) {
        if (gate == null) return null;
        DolbyP81Config config = parseCommand(command,width,height);
        return config != null && gate.test(config) ? config : null;
    }

    private static DolbyP81Config parseCommand(String command,int width,int height) {
        if (command == null) return null;
        String[] parts = command.trim().split(" +");
        if (parts.length != 4 || !"CODEC".equalsIgnoreCase(parts[0]) || !"DOVI_P81".equalsIgnoreCase(parts[1])) return null;
        return parse(parts[2],parts[3],width,height);
    }

    /** A malformed request is not an intent change. A well-formed request
     * denied by the current capability gate still clears prior intent. */
    static void applyCommand(String command,int width,int height,
                             java.util.function.Predicate<DolbyP81Config> gate,
                             java.util.function.Consumer<DolbyP81Config> apply) {
        if (gate == null || apply == null) return;
        DolbyP81Config config = parseCommand(command,width,height);
        if (config != null) apply.accept(gate.test(config) ? config : null);
    }

    static DolbyP81Config parse(String fpsText, String hex, int width, int height) {
        if (fpsText == null || !fpsText.matches("[0-9]+(?:\\.[0-9]+)?") || hex == null || !hex.matches("[0-9a-fA-F]{48}")) return null;
        float fps;
        try { fps = Float.parseFloat(fpsText); } catch (NumberFormatException e) { return null; }
        if (!(fps > 0) || Float.isInfinite(fps)) return null;
        byte[] record = new byte[24];
        for (int i=0;i<record.length;i++) record[i]=(byte)Integer.parseInt(hex.substring(i*2,i*2+2),16);
        if (record[0]!=1 || record[1]!=0 || ((record[2]&255)>>1)!=8 || (record[3]&7)!=5 || ((record[4]&255)>>4)!=1) return null;
        int level = ((record[2]&1)<<5) | ((record[3]&255)>>3);
        if (fps > maximumFps(level,width,height)) return null;
        return new DolbyP81Config(fps,level,record);
    }

    byte[] configBytes() { return config.clone(); }
    boolean same(DolbyP81Config other) { return other != null && fps==other.fps && Arrays.equals(config,other.config); }

    /** Extract only original VPS/SPS/PPS bytes from a complete IDR, normalizing Annex-B prefixes. */
    static byte[] parameterSets(byte[] data, int length) {
        if (data == null || length <= 0 || length > data.length) return null;
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        int mask = 0, start = nextStart(data, 0, length);
        while (start >= 0) {
            int header = start + 3;
            if (data[start+2] == 0) header++;
            int next = nextStart(data, header, length);
            int end = next < 0 ? length : next;
            if (end - header >= 3) {
                int type = (data[header] >>> 1)&63;
                if (type>=32 && type<=34) {
                    if (out.size()+4+end-header>65536) return null;
                    out.write(0);out.write(0);out.write(0);out.write(1);
                    out.write(data,header,end-header);
                    mask |= 1 << (type-32);
                }
            }
            start=next;
        }
        return mask==7 ? out.toByteArray() : null;
    }
    private static int nextStart(byte[] data,int from,int end) {
        for (int i=from;i+2<end;i++) if (data[i]==0 && data[i+1]==0 && (data[i+2]==1 || i+3<end && data[i+2]==0 && data[i+3]==1)) return i;
        return -1;
    }
}
