package com.vrfusion.tracker;

import java.math.BigDecimal;

/** Pure helpers for the display mode sample and locale-neutral GET_STAT protocol. */
final class DisplayRefreshTelemetry {
    private DisplayRefreshTelemetry() {}

    static float validHz(float sample) {
        return sample > 0f && !Float.isInfinite(sample) && !Float.isNaN(sample) ? sample : 0f;
    }

    static float includeMode(float maxHz, int activeWidth, int activeHeight,
                             int width, int height, float hz) {
        if (activeWidth <= 0 || activeHeight <= 0
                || width != activeWidth || height != activeHeight) return validHz(maxHz);
        return Math.max(validHz(maxHz), validHz(hz));
    }

    static String capabilityFields(Boolean powerSave, float maxHz) {
        StringBuilder result = new StringBuilder();
        if (powerSave != null) result.append(";POWER_SAVE=").append(powerSave ? 1 : 0);
        float max = validHz(maxHz);
        if (max > 0f) result.append(";DISPLAY_MAX_HZ=").append(decimalHz(max));
        return result.toString();
    }

    /** Report the active physical mode exactly as Android gives it, not logical UI dimensions.
     * Both fields are atomic: invalid or unavailable dimensions are omitted as a pair. */
    static String physicalSizeFields(int width, int height) {
        final int maxPhysicalDimension = 16384;
        if (width <= 0 || height <= 0 || width > maxPhysicalDimension || height > maxPhysicalDimension) return "";
        return ";DISPLAY_WIDTH=" + width + ";DISPLAY_HEIGHT=" + height;
    }

    private static String decimalHz(float hz) {
        return new BigDecimal(Float.toString(hz)).toPlainString();
    }

    static String statusField(float sample) {
        // Preserve actual finite positive values, not a 60/90/120 whitelist.
        // The wire value is a plain decimal with a dot, independent of OS locale.
        float hz = validHz(sample);
        return ";DISPLAY_HZ=" + decimalHz(hz);
    }
}
