package com.vrfusion.tracker;

import java.math.BigDecimal;

/** Pure helpers for the display mode sample and locale-neutral GET_STAT protocol. */
final class DisplayRefreshTelemetry {
    private DisplayRefreshTelemetry() {}

    static float validHz(float sample) {
        return sample > 0f && !Float.isInfinite(sample) && !Float.isNaN(sample) ? sample : 0f;
    }

    static String statusField(float sample) {
        // Preserve actual finite positive values, not a 60/90/120 whitelist.
        // The wire value is a plain decimal with a dot, independent of OS locale.
        float hz = validHz(sample);
        return ";DISPLAY_HZ=" + new BigDecimal(Float.toString(hz)).toPlainString();
    }
}
