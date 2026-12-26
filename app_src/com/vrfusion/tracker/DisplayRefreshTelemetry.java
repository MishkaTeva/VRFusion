package com.vrfusion.tracker;

import java.math.BigDecimal;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Pure helpers for the display mode sample and locale-neutral GET_STAT protocol. */
final class DisplayRefreshTelemetry {
    private static final Pattern DRIVER_DISPLAY_STATE_PATTERN = Pattern.compile(
            "DISPLAY_CONTROLS:SHIFT=(0|-?(?:[1-9][0-9]?|100));CAM_MODE=([0-4]);CAM_READY=([01])");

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

    /** Optical image scale may request a smaller recommendation on the next PC session.
     * This does not resize the encoded stereo transport; enlarging the displayed image
     * cannot increase the physical per-eye ceiling. Invalid saved values default to 100%. */
    static String renderScaleField(boolean linked, float imageScale) {
        int percent = 100;
        if (linked && !Float.isNaN(imageScale) && !Float.isInfinite(imageScale)
                && imageScale >= 0.5f && imageScale <= 1.5f) {
            percent = Math.min(100, Math.round(imageScale * 100f));
        }
        return ";RENDER_SCALE_PERCENT=" + percent;
    }

    static final class DriverDisplayState {
        final int shift, cameraMode;
        final boolean cameraReady;
        DriverDisplayState(int shift, int cameraMode, boolean cameraReady) {
            this.shift = shift;
            this.cameraMode = cameraMode;
            this.cameraReady = cameraReady;
        }
    }

    /** Selected driver response: strict grammar, unknown on any malformed
     * field; a camera command acceptance is not evidence of fresh imagery. */
    static DriverDisplayState parseDriverDisplayState(String reply) {
        if (reply == null) return null;
        Matcher m = DRIVER_DISPLAY_STATE_PATTERN.matcher(reply);
        if (!m.matches()) return null;
        int shift = Integer.parseInt(m.group(1)), mode = Integer.parseInt(m.group(2));
        boolean ready = "1".equals(m.group(3));
        if (mode == 0 && ready) return null;
        return new DriverDisplayState(shift, mode, ready);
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
