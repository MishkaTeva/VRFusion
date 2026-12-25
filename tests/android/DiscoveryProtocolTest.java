package com.vrfusion.tracker;

import java.net.InetAddress;
import java.nio.charset.StandardCharsets;
import java.util.Base64;

public final class DiscoveryProtocolTest {
    private static final String NONCE = "0123456789abcdef0123456789abcdef";
    private static byte[] ascii(String s) { return s.getBytes(StandardCharsets.US_ASCII); }
    private static String parse(String s) {
        byte[] data = ascii(s);
        return DiscoveryProtocol.parseRequest(data, 0, data.length);
    }
    private static void check(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }
    private static void requestTests() {
        String valid = DiscoveryProtocol.REQUEST_PREFIX + NONCE;
        check(NONCE.equals(parse(valid)), "exact request accepted");
        byte[] wrapped = ascii("XX" + valid + "YY");
        check(NONCE.equals(DiscoveryProtocol.parseRequest(wrapped, 2, valid.length())), "offset honored");
        check(DiscoveryProtocol.parseRequest(wrapped, 0, wrapped.length) == null, "whole noisy packet rejected");
        for (String invalid : new String[] {
                valid + "\n", valid + " ", valid + "A", " " + valid,
                valid.substring(0, valid.length() - 1), valid.replace('a', 'A'),
                valid.replace('a', 'g'), valid.replace(" ", "  "), "GET_STAT",
                "VRFUSION_DISCOVER_V2 " + NONCE, "VRFUSION_DISCOVER_V1\0" + NONCE,
                "VRFUSION_DISCOVER_V1 " + NONCE.substring(0, 31) + "\uffff"
        }) check(parse(invalid) == null, "malformed request accepted");
        check(DiscoveryProtocol.parseRequest(null, 0, valid.length()) == null, "null packet");
        check(DiscoveryProtocol.parseRequest(ascii(valid), -1, valid.length()) == null, "negative offset");
        check(DiscoveryProtocol.parseRequest(ascii(valid), Integer.MAX_VALUE, valid.length()) == null, "huge offset");
    }
    private static void responseTests() {
        byte[] packet = DiscoveryProtocol.response(NONCE, "Samsung SM-G990B", 1080, 2340,
                120000, false, DiscoveryProtocol.H264 | DiscoveryProtocol.HEVC);
        check(packet != null, "valid response");
        String response = new String(packet, StandardCharsets.US_ASCII);
        String[] parts = response.split(" ", -1);
        check(parts.length == 8 && parts[0].equals("VRFUSION_PHONE_V1")
                && parts[1].equals(NONCE) && parts[3].equals("1080") && parts[4].equals("2340")
                && parts[5].equals("120000") && parts[6].equals("0") && parts[7].equals("3"),
                "exact response wire fields");
        check(parts[2].indexOf('=') == -1, "name base64url unpadded");
        check(new String(Base64.getUrlDecoder().decode(parts[2]), StandardCharsets.UTF_8)
                .equals("Samsung SM-G990B"), "name roundtrip");
        String longName = "  Model\t  X\u202e " + repeat("\ud83d\ude03\u0410", 40);
        String safe = DiscoveryProtocol.safeDeviceName(longName);
        check(!safe.contains("\t") && !safe.contains("\u202e") && safe.startsWith("Model X")
                && safe.getBytes(StandardCharsets.UTF_8).length <= DiscoveryProtocol.MAX_NAME_BYTES,
                "bounded safe UTF8 name");
        check(DiscoveryProtocol.safeDeviceName("\u0000").equals("Android"), "empty name fallback");
        check(new String(Base64.getUrlDecoder().decode(DiscoveryProtocol.encodeName(longName)), StandardCharsets.UTF_8)
                .equals(safe), "UTF8 codepoint-safe truncation");
        byte[] maximum = DiscoveryProtocol.response(NONCE, longName, 16384, 16384, 1000000, true, 127);
        check(maximum != null && maximum.length <= DiscoveryProtocol.MAX_RESPONSE_BYTES,
                "response amplification cap");
        check(DiscoveryProtocol.response(NONCE, "x", 0, 1, 0, false, 0) == null, "invalid dimensions");
        check(DiscoveryProtocol.response(NONCE, "x", 1, 16385, 0, false, 0) == null, "overlarge dimensions");
        check(DiscoveryProtocol.response(NONCE, "x", 1, 1, 1000001, false, 0) == null, "invalid Hz");
        check(DiscoveryProtocol.response(NONCE, "x", 1, 1, 0, true, 128) == null, "invalid capability bits");
        check(DiscoveryProtocol.response("bad", "x", 1, 1, 0, true, 1) == null, "invalid nonce");
    }
    private static void selectedCapsTests() throws Exception {
        String valid = DiscoveryProtocol.CAPS_REQUEST_PREFIX + NONCE + " 192.168.31.7";
        byte[] request = ascii(valid);
        DiscoveryProtocol.CapsRequest parsed = DiscoveryProtocol.parseCapsRequest(request, 0, request.length);
        check(parsed != null && parsed.nonce.equals(NONCE)
                && java.util.Arrays.equals(parsed.targetAddress, ip("192.168.31.7")),
                "selected target and nonce exact");
        for (String invalid : new String[] {
                DiscoveryProtocol.CAPS_REQUEST_PREFIX + NONCE, valid + "\n", valid + " ",
                valid.replace("192.168.31.7", "192.168.031.7"),
                valid.replace("192.168.31.7", "192.168.31.256"),
                valid.replace("192.168.31.7", "192.168.31"),
                valid.replace("192.168.31.7", "192.168.31.7.8"),
                valid.replace("192.168.31.7", "8.8.8.8"),
                valid.replace("192.168.31.7", "example.com"),
                valid.replace("192.168.31.7", "fd12::1"),
                valid.replace("192.168.31.7", " 192.168.31.7"),
                valid.replace(NONCE, NONCE.toUpperCase(java.util.Locale.ROOT))
        }) {
            byte[] data = ascii(invalid);
            check(DiscoveryProtocol.parseCapsRequest(data, 0, data.length) == null, "invalid target or nonce accepted");
        }
        check(DiscoveryProtocol.parseRequest(request, 0, request.length) == null, "discovery/caps distinct grammar");
        String payload = "STAT:DISPLAY_HZ=120.0;DISPLAY_MAX_HZ=120.0;DISPLAY_WIDTH=1080;DISPLAY_HEIGHT=2340"
                + ";HDR_TYPES=2,3,4;HEVC_MAIN10=1;HDR10PLUS_DECODE=1;HDR10PLUS_AU=1"
                + ";DOVI_P81_AU=1;AUDIO_DUPLEX=1;DOVI_P81_DECODE=0;H264_DECODE=1;H264_2160X1080_MAX_FPS=120.0"
                + ";HEVC_DECODE=1;HEVC_4K_DECODE=0;DV_HW_DECODE=0";
        byte[] result = DiscoveryProtocol.capsResponse(NONCE, payload);
        check(result != null && result.length <= DiscoveryProtocol.MAX_CAPS_RESPONSE_BYTES, "valid capability reply");
        String[] parts = new String(result, StandardCharsets.US_ASCII).split(" ",-1);
        check(parts.length == 3 && parts[0].equals("VRFUSION_CAPS_PHONE_V1") && parts[1].equals(NONCE)
                && parts[2].indexOf('=') == -1, "caps response strict fields");
        check(new String(Base64.getUrlDecoder().decode(parts[2]), StandardCharsets.US_ASCII)
                .equals(payload), "exact authoritative capability text");
        for (String invalid : new String[] {
                payload + ";MIC=1", payload + ";BATT=89", payload + ";YAW=0", payload + ";IP=192.168.1.1",
                payload + ";BUILD_ID=secret", payload + ";HDR_TYPES=1", payload + ";",
                payload.replace("DISPLAY_HEIGHT=2340", "DISPLAY_HEIGHT=0"),
                payload.replace("DISPLAY_HEIGHT=2340", "DISPLAY_HEIGHT=99999"),
                payload.replace(";DISPLAY_HEIGHT=2340",""),
                payload.replace("HDR_TYPES=2,3,4", "HDR_TYPES=2,,4"),
                payload.replace("HEVC_MAIN10=1", "HEVC_MAIN10=2"),
                payload.replace("DISPLAY_HZ=120.0", "DISPLAY_HZ=nan"),
                payload.replace("DISPLAY_HZ=120.0", "DISPLAY_HZ=120x0"),
                payload.replace("DOVI_P81_DECODE=0", "DOVI_P81_DECODE=0\n"),
                payload + ";DV_HW_PROFILES=1:2" + repeat(",1:2", 600)
        }) check(DiscoveryProtocol.capsResponse(NONCE, invalid) == null, "invalid/secret/oversized caps text accepted");
        check(DiscoveryProtocol.capsResponse(NONCE, "STAT:DISPLAY_WIDTH=1;DISPLAY_HEIGHT=1;HDR_TYPES=") != null,
                "known empty HDR display accepted");
        check(DiscoveryProtocol.capsResponse(NONCE, payload + ";DV_HW_PROFILES=1:2,2:4;DV_2160X1080_PROFILES=1:2") != null,
                "actual Dolby diagnostics supported");
        DiscoveryProtocol.RateLimiter rate = new DiscoveryProtocol.RateLimiter(1000,4);
        InetAddress one = InetAddress.getByName("192.168.10.2");
        check(rate.allow(one, 0), "caps initial");
        check(!rate.allow(one, 999), "caps sender capped");
        for (int i=3;i<6;i++) check(rate.allow(InetAddress.getByName("192.168.10."+i),300), "caps global budget");
        check(!rate.allow(InetAddress.getByName("192.168.10.6"),300), "caps global capped");
        check(rate.allow(one, 1000), "caps retry allowed");
    }

    private static String repeat(String value, int count) {
        StringBuilder builder = new StringBuilder();
        for (int i=0; i<count; i++) builder.append(value);
        return builder.toString();
    }
    private static void capabilityTests() {
        int base = DiscoveryProtocol.H264 | DiscoveryProtocol.HEVC | DiscoveryProtocol.MAIN10;
        int allDecoders = base | DiscoveryProtocol.HDR10_PLUS | DiscoveryProtocol.DOLBY_VISION;
        check(DiscoveryProtocol.capabilityMask(allDecoders, new int[] {1,2,3,4}) == 127, "strict all types");
        check(DiscoveryProtocol.capabilityMask(allDecoders, null) == base, "decoder alone not HDR");
        check(DiscoveryProtocol.capabilityMask(DiscoveryProtocol.HEVC, new int[] {1,2,3,4}) == 2, "display alone not HDR");
        check(DiscoveryProtocol.capabilityMask(base, new int[] {1,2,3,4}) == (base | DiscoveryProtocol.HDR10 | DiscoveryProtocol.HLG),
                "no HDR10+ or DV without explicit profile");
        check(DiscoveryProtocol.capabilityMask(DiscoveryProtocol.HDR10_PLUS, new int[] {4}) == 0,
                "HDR10+ requires Main10");
        check(DiscoveryProtocol.hasField(";H264_DECODE=1;HEVC_DECODE=0", "H264_DECODE", "1"), "exact local field");
        check(!DiscoveryProtocol.hasField(";XH264_DECODE=1;H264_DECODE=0", "H264_DECODE", "1"), "field cannot substring match");
    }
    private static byte[] ip(String s) throws Exception { return InetAddress.getByName(s).getAddress(); }
    private static void subnetTests() throws Exception {
        check(DiscoveryProtocol.prefixMatches(ip("192.168.10.2"), ip("192.168.10.9"), 24), "private same subnet");
        check(!DiscoveryProtocol.prefixMatches(ip("192.168.11.2"), ip("192.168.10.9"), 24), "private routed subnet rejected");
        check(!DiscoveryProtocol.prefixMatches(ip("192.168.10.255"), ip("192.168.10.9"), 24), "broadcast source rejected");
        check(!DiscoveryProtocol.prefixMatches(ip("192.168.10.0"), ip("192.168.10.9"), 24), "network source rejected");
        check(DiscoveryProtocol.prefixMatches(ip("192.168.10.255"), ip("192.168.11.9"), 16), "host .255 valid /16");
        check(DiscoveryProtocol.prefixMatches(ip("10.13.4.10"), ip("10.13.4.13"), 29), "partial prefix positive");
        check(!DiscoveryProtocol.prefixMatches(ip("10.13.4.2"), ip("10.13.4.13"), 29), "partial prefix negative");
        check(!DiscoveryProtocol.prefixMatches(ip("8.8.8.8"), ip("8.8.8.9"), 24), "public source closed");
        check(!DiscoveryProtocol.prefixMatches(ip("10.1.1.1"), ip("10.1.1.2"), 0), "default route rejected");
        check(DiscoveryProtocol.privateAddress(ip("172.31.0.1")), "RFC1918 172");
        check(!DiscoveryProtocol.privateAddress(ip("172.32.0.1")), "public 172 boundary");
        check(!DiscoveryProtocol.privateAddress(ip("100.64.0.1")), "CGNAT not assumed private LAN");
        check(!DiscoveryProtocol.privateAddress(ip("224.0.0.1")), "multicast source rejected");
        check(DiscoveryProtocol.privateAddress(ip("169.254.1.8")), "link-local");
        check(DiscoveryProtocol.privateAddress(ip("127.0.0.1")), "loopback");
        check(DiscoveryProtocol.prefixMatches(ip("fd12:3456::1"), ip("fd12:3456::2"), 64), "ULA");
        check(!DiscoveryProtocol.prefixMatches(ip("fd12:3457::1"), ip("fd12:3456::2"), 64), "ULA routed closed");
        check(!DiscoveryProtocol.privateAddress(ip("2001:4860:4860::8888")), "public IPv6 closed");
    }
    private static void rateTests() throws Exception {
        DiscoveryProtocol.RateLimiter rate = new DiscoveryProtocol.RateLimiter();
        InetAddress one = InetAddress.getByName("192.168.10.2");
        check(rate.allow(one, 0), "first sender");
        check(!rate.allow(one, 249), "per-sender rate limited");
        check(rate.allow(one, 250), "per-sender cooldown");
        for (int i=3; i<13; i++)
            check(rate.allow(InetAddress.getByName("192.168.10." + i), 300), "global budget");
        check(!rate.allow(InetAddress.getByName("192.168.10.50"), 500), "global capped");
        check(rate.allow(one, 1000), "window resets");
        check(rate.allow(one, 0), "monotonic reset fail-safe");
        for (int i=1; i<=100; i++)
            check(rate.allow(InetAddress.getByName("192.168.11." + i), i * 1000L), "bounded sender aging");
    }
    public static void main(String[] args) throws Exception {
        requestTests(); responseTests(); selectedCapsTests(); capabilityTests(); subnetTests(); rateTests();
        System.out.println("DiscoveryProtocolTest PASS");
    }
}
