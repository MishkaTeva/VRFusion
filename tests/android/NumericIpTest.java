package com.vrfusion.tracker;

import java.net.InetAddress;
import java.util.Arrays;

public final class NumericIpTest {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static void bytes(InetAddress actual, int... expected) {
        check(actual != null, "expected numeric address");
        byte[] data = new byte[expected.length];
        for (int i = 0; i < data.length; i++) data[i] = (byte) expected[i];
        check(Arrays.equals(data, actual.getAddress()), "incorrect address bytes");
    }

    public static void main(String[] args) {
        bytes(NumericIp.parseV4("0.0.0.0"), 0, 0, 0, 0);
        bytes(NumericIp.parseV4("192.0.2.255"), 192, 0, 2, 255);
        for (String invalid : new String[]{null, "", "localhost", "1.2.3", "1..2.3", "1.2.3.4.",
                "0.01.2.3", "256.0.0.1", "1.2.3.-1", "[1.2.3.4]", "1.2.3.4:80"})
            check(NumericIp.parseV4(invalid) == null, "accepted invalid IPv4: " + invalid);

        bytes(NumericIp.parseV6("::"), 0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0);
        bytes(NumericIp.parseV6("[::1]"), 0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1);
        bytes(NumericIp.parseV6("2001:DB8::ff"), 32,1,13,184,0,0,0,0,0,0,0,0,0,0,0,255);
        bytes(NumericIp.parseV6("1:2:3:4:5:6:7:8"), 0,1,0,2,0,3,0,4,0,5,0,6,0,7,0,8);
        bytes(NumericIp.parseV6("1:2:3:4:5:6:7::"), 0,1,0,2,0,3,0,4,0,5,0,6,0,7,0,0);
        bytes(NumericIp.parseV6("2001:db8::192.0.2.1"), 32,1,13,184,0,0,0,0,0,0,0,0,192,0,2,1);
        bytes(NumericIp.parseV6("1:2:3:4:5:6:192.0.2.1"), 0,1,0,2,0,3,0,4,0,5,0,6,192,0,2,1);
        // InetAddress.getByAddress normalizes an IPv4-mapped IPv6 address to Inet4Address.
        bytes(NumericIp.parseV6("::ffff:192.0.2.1"), 192,0,2,1);
        bytes(NumericIp.parseV6("::ffff:c000:0201"), 192,0,2,1);
        for (String invalid : new String[]{null, "", ":", "1:2:3", "1::2::3", "1:::2", ":::",
                "::::", "1:2:3:4:5:6:7:8:9", "1:2:3:4:5:6:7:8::", "12345::1",
                ":1:2:3:4:5:6:7:8", "1:2:3:4:5:6:7:8:", "::1:", "::ffff:192.0.2.256",
                "::ffff:192.00.2.1", "192.0.2.1::", "1:2:3:4:5:6:7:192.0.2.1", "[::1",
                "::1]", "[::1]:80", "fe80::1%wlan0", "\uff41::1", "example.invalid"})
            check(NumericIp.parseV6(invalid) == null, "accepted invalid IPv6: " + invalid);

        check(NumericIp.canResolveHost("pc.example.invalid"), "real hostname remains asynchronous");
        check(!NumericIp.canResolveHost("1:2:3"), "malformed IPv6 is not a hostname");
        check(!NumericIp.canResolveHost("[::1"), "malformed brackets are not a hostname");
        check(!NumericIp.canResolveHost("1:2:3%wlan0"), "malformed scoped literal");
        check(NumericIp.canResolveHost("fe80::1%wlan0"), "keep scoped address on legacy asynchronous path");
        check(NumericIp.canResolveHost("[fe80::1%1]"), "keep scoped bracketed address on asynchronous path");
        for(String invalid:new String[]{"192.168.010.1","127.1","2130706433","0x7f000001","0x7f.0.0.1","0177.0.0.1","1.2.3.256","1.2.3.4.","1..2.3","fe80::1%","fe80::1%eth 0","fe80::1%foo/bar","fe80::1%foo%bar","fe80::1%foo[bar]","[fe80::1%wlan0"})
            check(!NumericIp.canResolveHost(invalid),"ambiguous/malformed literal escaped to platform resolution: "+invalid);
        for(String invalid:new String[]{"127.0.0.1%foo","host.example%zone","%zone","fe80::1%.-zone","fe80::1%-wlan0","[fe80::1%.wlan0]",
                "fe80::1%wlan0.","fe80::1%wlan0-","fe80::1%wlan..0","fe80::1%_","fe80::1%_wlan0","[fe80::1%wlan0.]"})
            check(!NumericIp.canResolveHost(invalid),"invalid zone allowed: "+invalid);
        check(NumericIp.canResolveHost("0x7f.example.invalid"),"non-numeric DNS remains allowed");
        check(NumericIp.canResolveHost("fe80::1%wlan-0.1"),"portable scoped interface name");
        check(NumericIp.canResolveHost("fe80::1%wlan_0"),"internal underscore remains valid");
        System.out.println("Numeric IP: strict bytes, malformed literals and async hostname routing passed");
    }
}
