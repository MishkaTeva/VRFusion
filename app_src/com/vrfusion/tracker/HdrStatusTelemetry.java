package com.vrfusion.tracker;

import java.util.TreeSet;

/** Tri-state codec survey and backward-compatible GET_STAT fields. No Android dependency. */
final class HdrStatusTelemetry {
    private HdrStatusTelemetry() {}

    enum Support { UNKNOWN, NO, YES }

    static final class DecoderCapabilities {
        static final DecoderCapabilities UNKNOWN =
                new DecoderCapabilities(Support.UNKNOWN, Support.UNKNOWN);
        final Support main10, hdr10Plus;

        DecoderCapabilities(Support main10, Support hdr10Plus) {
            // An explicitly supported Main10 HDR10+ profile is itself a Main10 profile.
            this.main10 = hdr10Plus == Support.YES ? Support.YES : main10;
            this.hdr10Plus = hdr10Plus;
        }
    }

    static final class DecoderSurvey {
        private Support main10 = Support.NO;
        private Support hdr10Plus = Support.NO;

        void observe(Support main10, Support hdr10Plus) {
            this.main10 = merge(this.main10, hdr10Plus == Support.YES ? Support.YES : main10);
            this.hdr10Plus = merge(this.hdr10Plus, hdr10Plus);
        }

        private Support merge(Support oldValue, Support newValue) {
            if (oldValue == Support.YES || newValue == Support.YES) return Support.YES;
            if (oldValue == Support.UNKNOWN || newValue == Support.UNKNOWN) return Support.UNKNOWN;
            return Support.NO;
        }

        DecoderCapabilities result() {
            return new DecoderCapabilities(main10, hdr10Plus);
        }
    }

    static String statusFields(int[] hdrTypes, DecoderCapabilities decoder) {
        StringBuilder fields = new StringBuilder();
        if (hdrTypes != null) {
            TreeSet<Integer> types = new TreeSet<>();
            for (int type : hdrTypes) {
                if (type > 0) types.add(type);
            }
            // Only a genuinely empty capability array confirms no support. An invalid
            // placeholder-only array is unknown, not a known lack of HDR modes.
            if (hdrTypes.length == 0 || !types.isEmpty()) {
                fields.append(";HDR_TYPES=");
                boolean first = true;
                for (int type : types) {
                    if (!first) fields.append(',');
                    fields.append(type);
                    first = false;
                }
            }
        }
        if (decoder != null) {
            append(fields, "HEVC_MAIN10", decoder.main10);
            append(fields, "HDR10PLUS_DECODE", decoder.hdr10Plus);
        }
        return fields.toString();
    }

    private static void append(StringBuilder fields, String name, Support support) {
        if (support != Support.UNKNOWN) {
            fields.append(';').append(name).append('=').append(support == Support.YES ? '1' : '0');
        }
    }
}
