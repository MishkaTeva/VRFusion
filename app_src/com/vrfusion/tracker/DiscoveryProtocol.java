package com.vrfusion.tracker;

import java.net.InetAddress;
import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.HashSet;
import java.util.Set;
import java.util.Arrays;
import java.util.regex.Pattern;

/** Bounded, unauthenticated LAN discovery. This protocol never carries commands. */
final class DiscoveryProtocol {
    private static final Pattern HDR_TYPES_PATTERN = Pattern.compile("[1-9][0-9]*(,[1-9][0-9]*)*");
    private static final Pattern PROFILES_PATTERN = Pattern.compile("[1-9][0-9]*:[1-9][0-9]*(,[1-9][0-9]*:[1-9][0-9]*)*");
    private static final Pattern DECIMAL_PATTERN = Pattern.compile("[0-9]+(\\.[0-9]+)?");
    private static final Pattern DIMENSION_PATTERN = Pattern.compile("[1-9][0-9]{0,4}");
    static final int PORT = 9553;
    static final String REQUEST_PREFIX = "VRFUSION_DISCOVER_V1 ";
    static final String RESPONSE_PREFIX = "VRFUSION_PHONE_V1 ";
    static final String CAPS_REQUEST_PREFIX = "VRFUSION_CAPS_V1 ";
    static final String CAPS_RESPONSE_PREFIX = "VRFUSION_CAPS_PHONE_V1 ";
    static final int NONCE_LENGTH = 32;
    static final int REQUEST_BYTES = REQUEST_PREFIX.length() + NONCE_LENGTH;
    static final int MIN_CAPS_REQUEST_BYTES = CAPS_REQUEST_PREFIX.length() + NONCE_LENGTH + 1 + 7;
    static final int MAX_CAPS_REQUEST_BYTES = CAPS_REQUEST_PREFIX.length() + NONCE_LENGTH + 1 + 15;
    static final int MAX_REQUEST_BYTES = Math.max(REQUEST_BYTES, MAX_CAPS_REQUEST_BYTES);
    static final int MAX_CAPS_RESPONSE_BYTES = 2048;
    static final int MAX_CAPS_PAYLOAD_BYTES = (MAX_CAPS_RESPONSE_BYTES
            - CAPS_RESPONSE_PREFIX.length() - NONCE_LENGTH - 1) * 3 / 4;
    static final int MAX_NAME_BYTES = 64;
    static final int MAX_RESPONSE_BYTES = 192;
    static final int MAX_DIMENSION = 16384;
    static final int MAX_HZ_MILLI = 1000000;

    static final int H264 = 1, HEVC = 2, MAIN10 = 4;
    static final int HDR10 = 8, HLG = 16, HDR10_PLUS = 32, DOLBY_VISION = 64;
    static final int ALL_CAPABILITIES = 127;

    private DiscoveryProtocol() {}

    /** Exact ASCII, lowercase hex, no whitespace/newlines/truncation accepted. */
    static String parseRequest(byte[] packet, int offset, int length) {
        if (packet == null || offset < 0 || length != REQUEST_BYTES
                || offset > packet.length - length) return null;
        for (int i = 0; i < REQUEST_PREFIX.length(); i++)
            if (packet[offset + i] != (byte) REQUEST_PREFIX.charAt(i)) return null;
        int start = offset + REQUEST_PREFIX.length();
        for (int i = 0; i < NONCE_LENGTH; i++) {
            int c = packet[start + i] & 255;
            if (!(c >= '0' && c <= '9') && !(c >= 'a' && c <= 'f')) return null;
        }
        return new String(packet, start, NONCE_LENGTH, StandardCharsets.US_ASCII);
    }

    static final class CapsRequest {
        final String nonce;
        final byte[] targetAddress;
        CapsRequest(String nonce, byte[] targetAddress) {
            this.nonce = nonce;
            this.targetAddress = targetAddress;
        }
    }

    /** Larger capability replies require the exact selected local IPv4 as
     * an additional token, preventing a broadcast from soliciting every phone.
     * Parsing is entirely numeric: never resolves a hostname or DNS name. */
    static CapsRequest parseCapsRequest(byte[] packet, int offset, int length) {
        if (packet == null || offset < 0 || length < MIN_CAPS_REQUEST_BYTES
                || length > MAX_CAPS_REQUEST_BYTES || offset > packet.length - length) return null;
        for (int i = 0; i < CAPS_REQUEST_PREFIX.length(); i++)
            if (packet[offset + i] != (byte) CAPS_REQUEST_PREFIX.charAt(i)) return null;
        int nonceOffset = offset + CAPS_REQUEST_PREFIX.length();
        for (int i = 0; i < NONCE_LENGTH; i++) {
            int c = packet[nonceOffset + i] & 255;
            if (!(c >= '0' && c <= '9') && !(c >= 'a' && c <= 'f')) return null;
        }
        int start = nonceOffset + NONCE_LENGTH;
        if (packet[start++] != ' ') return null;
        byte[] address = new byte[4];
        int octet = 0, number = 0, digits = 0;
        for (int i = start; i < offset + length; i++) {
            int c = packet[i] & 255;
            if (c == '.') {
                if (digits == 0 || octet >= 3) return null;
                address[octet++] = (byte) number;
                digits = number = 0;
            } else {
                if (c < '0' || c > '9' || digits >= 3 || (digits > 0 && number == 0)) return null;
                number = number * 10 + c - '0';
                if (number > 255) return null;
                digits++;
            }
        }
        if (octet != 3 || digits == 0) return null;
        address[3] = (byte)number;
        if (!privateAddress(address)) return null;
        return new CapsRequest(new String(packet, nonceOffset, NONCE_LENGTH, StandardCharsets.US_ASCII),
                address);
    }

    private static boolean validNonce(String nonce) {
        if (nonce == null || nonce.length() != NONCE_LENGTH) return false;
        for (int i = 0; i < nonce.length(); i++) {
            char c = nonce.charAt(i);
            if (!(c >= '0' && c <= '9') && !(c >= 'a' && c <= 'f')) return false;
        }
        return true;
    }

    /** Names come from Build.MANUFACTURER/MODEL, never Bluetooth or owner labels.
     * UTF-8 is truncated only at complete codepoint boundaries. No controls/bidi
     * overrides can reach a discovered-name label.
     */
    static String safeDeviceName(String source) {
        StringBuilder out = new StringBuilder();
        int bytes = 0;
        if (source != null) {
            for (int i = 0; i < source.length();) {
                int cp = source.codePointAt(i);
                i += Character.charCount(cp);
                int type = Character.getType(cp);
                if (Character.isISOControl(cp) || type == Character.FORMAT
                        || type == Character.SURROGATE || type == Character.PRIVATE_USE
                        || type == Character.UNASSIGNED || type == Character.LINE_SEPARATOR
                        || type == Character.PARAGRAPH_SEPARATOR) continue;
                if (Character.isWhitespace(cp) || Character.isSpaceChar(cp)) cp = ' ';
                if (cp == ' ' && (out.length() == 0 || out.charAt(out.length() - 1) == ' ')) continue;
                int count = cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
                if (bytes + count > MAX_NAME_BYTES) break;
                out.appendCodePoint(cp);
                bytes += count;
            }
        }
        String result = out.toString().trim();
        return result.isEmpty() ? "Android" : result;
    }

    // RFC 4648 URL alphabet without padding. Pure Java 8 and Android API 24
    // both support this implementation (java.util.Base64 arrived API 26).
    static String encodeName(String name) {
        return encodeBytes(safeDeviceName(name).getBytes(StandardCharsets.UTF_8));
    }

    private static String encodeBytes(byte[] bytes) {
        final char[] alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_".toCharArray();
        StringBuilder encoded = new StringBuilder((bytes.length * 4 + 2) / 3);
        int accumulator = 0, bits = 0;
        for (byte value : bytes) {
            accumulator = (accumulator << 8) | (value & 255);
            bits += 8;
            while (bits >= 6) {
                bits -= 6;
                encoded.append(alphabet[(accumulator >>> bits) & 63]);
            }
        }
        if (bits != 0) encoded.append(alphabet[(accumulator << (6 - bits)) & 63]);
        return encoded.toString();
    }

    static byte[] response(String nonce, String name, int width, int height,
                           int maxHzMilli, boolean tracking, int capabilities) {
        if (!validNonce(nonce) || width <= 0 || width > MAX_DIMENSION
                || height <= 0 || height > MAX_DIMENSION || maxHzMilli < 0
                || maxHzMilli > MAX_HZ_MILLI || capabilities < 0 || (capabilities & ~ALL_CAPABILITIES) != 0)
            return null;
        String reply = RESPONSE_PREFIX + nonce + ' ' + encodeName(name) + ' '
                + width + ' ' + height + ' ' + maxHzMilli + ' ' + (tracking ? '1' : '0') + ' ' + capabilities;
        byte[] data = reply.getBytes(StandardCharsets.US_ASCII);
        return data.length <= MAX_RESPONSE_BYTES ? data : null;
    }

    // Accept only the capability subset shared with GET_STAT. Even an
    // accidental caller cannot use this endpoint to expose pose, mic, IP,
    // settings, account data or arbitrary application status payloads.
    private static final Set<String> CAPS_KEYS = new HashSet<String>(Arrays.asList(
            "DISPLAY_HZ", "DISPLAY_MAX_HZ", "DISPLAY_WIDTH", "DISPLAY_HEIGHT", "POWER_SAVE",
            "HDR_TYPES", "HEVC_MAIN10", "HDR10PLUS_DECODE", "HDR10PLUS_AU", "DOVI_P81_AU", "AUDIO_DUPLEX",
            "DOVI_P81_DECODE", "DOVI_P81_MAX_FPS",
            "H264_DECODE", "H264_2160X1080_MAX_FPS", "H264_4K_DECODE", "H264_4K_MAX_FPS",
            "HEVC_DECODE", "HEVC_2160X1080_MAX_FPS", "HEVC_4K_DECODE", "HEVC_4K_MAX_FPS",
            "DV_HW_DECODE", "DV_2160X1080_DECODE", "DV_HW_PROFILES",
            "DV_2160X1080_PROFILES", "DV_2160X1080_MAX_FPS"));

    static byte[] capsResponse(String nonce, String fields) {
        if (!validNonce(nonce) || fields == null || !fields.startsWith("STAT:")
                || fields.length() > MAX_CAPS_PAYLOAD_BYTES) return null;
        Set<String> seen = new HashSet<>();
        for (String token : fields.substring(5).split(";", -1)) {
            int eq = token.indexOf('=');
            if (eq <= 0) return null;
            String key = token.substring(0, eq), value = token.substring(eq + 1);
            if (!CAPS_KEYS.contains(key) || !seen.add(key) || !validField(key, value)) return null;
        }
        // Physical display dimensions must be present as a coherent pair.
        if (!seen.contains("DISPLAY_WIDTH") || !seen.contains("DISPLAY_HEIGHT")) return null;
        String reply = CAPS_RESPONSE_PREFIX + nonce + ' ' + encodeBytes(fields.getBytes(StandardCharsets.US_ASCII));
        byte[] data = reply.getBytes(StandardCharsets.US_ASCII);
        return data.length <= MAX_CAPS_RESPONSE_BYTES ? data : null;
    }

    private static boolean validField(String key, String value) {
        if ("HDR_TYPES".equals(key))
            return value.isEmpty() || HDR_TYPES_PATTERN.matcher(value).matches();
        if (key.endsWith("_PROFILES"))
            return PROFILES_PATTERN.matcher(value).matches();
        if (key.endsWith("_FPS") || key.endsWith("_HZ"))
            return DECIMAL_PATTERN.matcher(value).matches();
        if ("DISPLAY_WIDTH".equals(key) || "DISPLAY_HEIGHT".equals(key))
            return DIMENSION_PATTERN.matcher(value).matches() && Integer.parseInt(value) <= MAX_DIMENSION;
        return "0".equals(value) || "1".equals(value);
    }

    static boolean hasField(String fields, String name, String expected) {
        if (fields == null) return false;
        String target = name + '=' + expected;
        for (String part : fields.split(";", -1)) if (part.equals(target)) return true;
        return false;
    }

    /** Decoder flags must be confirmed by hardware surveys, and HDR requires
     * a matching display type. Android type numbers are stable (1 DV,2 HDR10,
     * 3 HLG,4 HDR10+). A zero mask is unknown/conservative, not a proof of lack.
     */
    static int capabilityMask(int decoderFlags, int[] types) {
        int result = decoderFlags & (H264 | HEVC | MAIN10);
        if (types == null) return result;
        for (int type : types) {
            if (type == 1 && (decoderFlags & DOLBY_VISION) != 0) result |= DOLBY_VISION;
            else if (type == 2 && (decoderFlags & MAIN10) != 0) result |= HDR10;
            else if (type == 3 && (decoderFlags & MAIN10) != 0) result |= HLG;
            else if (type == 4 && (decoderFlags & (MAIN10 | HDR10_PLUS)) == (MAIN10 | HDR10_PLUS))
                result |= HDR10_PLUS;
        }
        return result;
    }

    /** RFC1918, IPv4 link-local, IPv6 ULA/link-local, loopback only. Public
     * addresses, multicast, unspecified and mapped/other special ranges fail closed.
     */
    static boolean privateAddress(byte[] address) {
        if (address == null) return false;
        if (address.length == 4) {
            int first = address[0] & 255, second = address[1] & 255;
            return first == 10 || first == 127 || (first == 172 && second >= 16 && second <= 31)
                    || (first == 192 && second == 168) || (first == 169 && second == 254);
        }
        if (address.length == 16) {
            int first = address[0] & 255, second = address[1] & 255;
            if ((first & 0xfe) == 0xfc || (first == 0xfe && (second & 0xc0) == 0x80)) return true;
            if ((address[15] & 255) != 1) return false;
            for (int i = 0; i < 15; i++) if (address[i] != 0) return false;
            return true;
        }
        return false;
    }

    static boolean prefixMatches(byte[] source, byte[] local, int prefix) {
        if (source == null || local == null || source.length != local.length
                || !privateAddress(source) || !privateAddress(local)
                || prefix <= 0 || prefix > source.length * 8) return false;
        int fullBytes = prefix / 8;
        for (int i = 0; i < fullBytes; i++) if (source[i] != local[i]) return false;
        int remainder = prefix % 8;
        if (remainder != 0) {
            int mask = (0xff << (8 - remainder)) & 0xff;
            if (((source[fullBytes] ^ local[fullBytes]) & mask) != 0) return false;
        }
        // Never answer a forged subnet-network or subnet-broadcast source.
        if (source.length == 4 && prefix < 31) {
            boolean allZero = true, allOne = true;
            for (int bit = prefix; bit < 32; bit++) {
                int value = (source[bit / 8] >> (7 - bit % 8)) & 1;
                allZero &= value == 0;
                allOne &= value == 1;
            }
            if (allZero || allOne) return false;
        }
        return true;
    }

    /** Per-sender and global monotonic rate limits with bounded sender table. */
    static final class RateLimiter {
        private static final long GLOBAL_WINDOW_MS = 1000;
        private static final int MAX_SENDERS = 64;
        private final long senderIntervalMs;
        private final int globalLimit;
        RateLimiter() { this(250, 12); }
        RateLimiter(long senderIntervalMs, int globalLimit) {
            this.senderIntervalMs = senderIntervalMs;
            this.globalLimit = globalLimit;
        }
        private long windowStart = -1;
        private int windowCount;
        private final LinkedHashMap<InetAddress, Long> senders = new LinkedHashMap<>();
        boolean allow(InetAddress source, long nowMs) {
            if (source == null || nowMs < 0) return false;
            if (windowStart < 0 || nowMs < windowStart || nowMs - windowStart >= GLOBAL_WINDOW_MS) {
                if (nowMs < windowStart) senders.clear();
                windowStart = nowMs;
                windowCount = 0;
            }
            Long last = senders.get(source);
            if (windowCount >= globalLimit || (last != null && nowMs - last < senderIntervalMs)) return false;
            if (last == null && senders.size() >= MAX_SENDERS)
                senders.remove(senders.keySet().iterator().next());
            else senders.remove(source);
            senders.put(source, nowMs);
            windowCount++;
            return true;
        }
    }
}
