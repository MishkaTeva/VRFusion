package com.vrfusion.tracker;

import java.math.BigDecimal;

/** Advertised hardware limits; neither a benchmark nor a guarantee of playback throughput. */
final class CodecStatusTelemetry {
    enum Support { NO, UNKNOWN, YES }
    /** False is definitive only for an explicitly software-only decoder or rejected size
     * on a declared hardware decoder. Inconsistent vendor metadata is not evidence of no support. */
    static Support classify(boolean hardware, boolean softwareOnly, Boolean size,
                            boolean surfaceColor, boolean baseFormatSupported, int commonProfiles, boolean profileFormatSupported) {
        if (softwareOnly) return Support.NO;
        if (!hardware || size == null) return Support.UNKNOWN;
        if (!size) return Support.NO;
        // Some real hardware OMX decoders do not enumerate COLOR_FormatSurface even
        // though they configure and render to a Surface. Keep that bit diagnostic only.
        return baseFormatSupported && commonProfiles > 0 && profileFormatSupported
                ? Support.YES : Support.UNKNOWN;
    }

    static final class Survey {
        private Support support = Support.NO;
        private double max = 0;
        void observe(Support value, double advertisedMax) {
            if (value == Support.YES) {
                support = Support.YES;
                if (advertisedMax > 0 && !Double.isInfinite(advertisedMax))
                    max = Math.max(max, advertisedMax);
            } else if (value == Support.UNKNOWN && support != Support.YES) {
                support = Support.UNKNOWN;
            }
        }
        Support support() { return support; }
        double maximum() { return max; }
        String fields(String codec, boolean uhd) {
            if (support == Support.UNKNOWN) return "";
            String result = ";" + codec + (uhd ? "_4K" : "") + "_DECODE=" + (support == Support.YES ? 1 : 0);
            if (support == Support.YES && max > 0) {
                result += ";" + codec + (uhd ? "_4K" : "_2160X1080") + "_MAX_FPS="
                        + BigDecimal.valueOf(max).toPlainString();
            }
            return result;
        }
    }
}
