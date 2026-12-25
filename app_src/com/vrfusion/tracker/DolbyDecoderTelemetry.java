package com.vrfusion.tracker;

import java.math.BigDecimal;
import java.util.TreeSet;

/** Read-only advertised Dolby Vision decoder capabilities, never a playback assertion. */
final class DolbyDecoderTelemetry {
    enum Support { NO, UNKNOWN, YES }
    private Support hardware = Support.NO, stream = Support.NO;
    private final TreeSet<String> profiles = new TreeSet<>(), streamProfiles = new TreeSet<>();
    private double maxRate;

    private static Support merge(Support old, Support next) {
        if (old == Support.YES || next == Support.YES) return Support.YES;
        if (old == Support.UNKNOWN || next == Support.UNKNOWN) return Support.UNKNOWN;
        return Support.NO;
    }

    void observeHardware(Support value) { hardware = merge(hardware, value); }
    void observeStream(Support value, double maximum) {
        stream = merge(stream, value);
        if (value == Support.YES && maximum > 0 && !Double.isInfinite(maximum)) maxRate = Math.max(maxRate, maximum);
    }
    void observeProfile(int profile, int level, boolean compatible) {
        if (profile <= 0 || level <= 0) return;
        String pair = profile + ":" + level;
        profiles.add(pair);
        if (compatible) streamProfiles.add(pair);
    }
    private static void flag(StringBuilder out, String key, Support status) {
        if (status != Support.UNKNOWN) out.append(';').append(key).append('=').append(status == Support.YES ? 1 : 0);
    }
    private static void list(StringBuilder out, String key, TreeSet<String> values) {
        if (values.isEmpty()) return;
        out.append(';').append(key).append('=');
        boolean first = true;
        for (String value : values) {
            if (!first) out.append(',');
            first = false;
            out.append(value);
        }
    }
    String fields() {
        StringBuilder out = new StringBuilder();
        flag(out, "DV_HW_DECODE", hardware);
        flag(out, "DV_2160X1080_DECODE", stream);
        list(out, "DV_HW_PROFILES", profiles);
        list(out, "DV_2160X1080_PROFILES", streamProfiles);
        if (maxRate > 0) out.append(";DV_2160X1080_MAX_FPS=").append(BigDecimal.valueOf(maxRate).toPlainString());
        return out.toString();
    }
}
