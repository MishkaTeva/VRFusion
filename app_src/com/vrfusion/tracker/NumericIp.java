package com.vrfusion.tracker;

import java.net.InetAddress;
import java.net.UnknownHostException;

/** Numeric IPv4/IPv6 parsing without a hostname resolver, also on Android API 24–28. */
final class NumericIp {
    static InetAddress parseV4(String value) {
        return address(ipv4Bytes(value));
    }

    static String ipv6Literal(String value) {
        if (value == null || value.length() < 2 || value.length() > 47) return null;
        String s = unbracket(value);
        int colons = 0;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == ':') colons++;
            else if (hex(c) < 0 && c != '.') return null;
        }
        return colons >= 2 ? s : null;
    }

    static InetAddress parseV6(String value) {
        String s = ipv6Literal(value);
        if (s == null) return null;
        int compression = s.indexOf("::");
        int[] left = new int[8];
        byte[] bytes = new byte[16];
        if (compression < 0) {
            if (groups(s, left, true) != 8) return null;
            writeGroups(bytes, left, 8, 0);
        } else {
            if (s.indexOf("::", compression + 2) >= 0) return null;
            int[] right = new int[8];
            int a = groups(s.substring(0, compression), left, false);
            int b = groups(s.substring(compression + 2), right, true);
            // :: must stand for at least one group; an IPv4 tail counts as two.
            if (a < 0 || b < 0 || a + b >= 8) return null;
            writeGroups(bytes, left, a, 0);
            writeGroups(bytes, right, b, 8 - b);
        }
        return address(bytes);
    }

    /** Invalid colon/bracket literals are not hostname requests. Preserve the
     * preexisting asynchronous platform path for a syntactically valid scoped IPv6. */
    static boolean canResolveHost(String value) {
        if (value == null || value.isEmpty()) return false;
        if (value.indexOf(':') < 0 && value.indexOf('[') < 0 && value.indexOf(']') < 0)
            return value.indexOf('%')<0&&(!looksNumericV4(value)||parseV4(value)!=null);
        String s = unbracket(value);
        int zone = s.indexOf('%');
        return zone > 0 && zone < s.length() - 1 && s.indexOf('%', zone + 1) < 0
                && s.indexOf('[') < 0 && s.indexOf(']') < 0 && validZone(s.substring(zone+1))
                && parseV6(s.substring(0, zone)) != null;
    }

    private static boolean validZone(String zone) {
        if(zone.isEmpty()||zone.length()>64||zone.charAt(0)=='.'||zone.charAt(0)=='-'||zone.charAt(0)=='_'
                ||zone.endsWith(".")||zone.endsWith("-")||zone.contains(".."))return false;
        for(int i=0;i<zone.length();i++){
            char c=zone.charAt(i);
            if(!((c>='0'&&c<='9')||(c>='a'&&c<='z')||(c>='A'&&c<='Z')||c=='_'||c=='-'||c=='.'))return false;
        }
        return true;
    }

    /** Reject ambiguous historic inet_aton decimal/octal/hex forms before platform DNS. */
    private static boolean looksNumericV4(String value) {
        for(String part:value.split("\\.",-1)){
            int start=0;
            boolean hexPart=part.length()>=2&&part.charAt(0)=='0'&&(part.charAt(1)=='x'||part.charAt(1)=='X');
            if(hexPart)start=2;
            for(int i=start;i<part.length();i++){
                char c=part.charAt(i);
                if(hexPart?hex(c)<0:(c<'0'||c>'9'))return false;
            }
        }
        return true;
    }

    private static String unbracket(String value) {
        return value.length() >= 2 && value.charAt(0) == '[' && value.charAt(value.length() - 1) == ']'
                ? value.substring(1, value.length() - 1) : value;
    }

    private static byte[] ipv4Bytes(String s) {
        if (s == null || s.length() < 7 || s.length() > 15) return null;
        byte[] bytes = new byte[4];
        int octet = 0, number = 0, digits = 0;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '.') {
                if (digits == 0 || octet >= 3) return null;
                bytes[octet++] = (byte) number;
                number = digits = 0;
            } else {
                if (c < '0' || c > '9' || digits >= 3 || (digits > 0 && number == 0)) return null;
                number = number * 10 + c - '0';
                if (number > 255) return null;
                digits++;
            }
        }
        if (octet != 3 || digits == 0) return null;
        bytes[3] = (byte) number;
        return bytes;
    }

    private static int hex(char c) {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'a' && c <= 'f') return c - 'a' + 10;
        if (c >= 'A' && c <= 'F') return c - 'A' + 10;
        return -1;
    }

    private static int groups(String s, int[] output, boolean allowV4Tail) {
        if (s.isEmpty()) return 0;
        int start = 0, count = 0;
        for (int end = 0; end <= s.length(); end++) {
            if (end < s.length() && s.charAt(end) != ':') continue;
            if (end == start || count == 8) return -1;
            String group = s.substring(start, end);
            if (group.indexOf('.') >= 0) {
                if (!allowV4Tail || end != s.length() || count > 6) return -1;
                byte[] quad = ipv4Bytes(group);
                if (quad == null) return -1;
                output[count++] = ((quad[0] & 255) << 8) | (quad[1] & 255);
                output[count++] = ((quad[2] & 255) << 8) | (quad[3] & 255);
            } else {
                if (group.length() > 4) return -1;
                int word = 0;
                for (int i = 0; i < group.length(); i++) {
                    int digit = hex(group.charAt(i));
                    if (digit < 0) return -1;
                    word = (word << 4) | digit;
                }
                output[count++] = word;
            }
            start = end + 1;
        }
        return count;
    }

    private static void writeGroups(byte[] bytes, int[] groups, int count, int offset) {
        for (int i = 0; i < count; i++) {
            bytes[(offset + i) * 2] = (byte) (groups[i] >>> 8);
            bytes[(offset + i) * 2 + 1] = (byte) groups[i];
        }
    }

    private static InetAddress address(byte[] bytes) {
        if (bytes == null) return null;
        try { return InetAddress.getByAddress(bytes); }
        catch (UnknownHostException invalid) { return null; }
    }

    private NumericIp() {}
}
