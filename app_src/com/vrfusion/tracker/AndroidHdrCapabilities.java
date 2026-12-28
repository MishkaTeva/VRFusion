package com.vrfusion.tracker;

import android.content.Context;
import android.hardware.display.DisplayManager;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.os.Build;
import android.util.Log;
import android.view.Display;

import static com.vrfusion.tracker.HdrStatusTelemetry.Support.NO;
import static com.vrfusion.tracker.HdrStatusTelemetry.Support.UNKNOWN;
import static com.vrfusion.tracker.HdrStatusTelemetry.Support.YES;

/** Only capability discovery: never opens a decoder, changes display settings or starts playback. */
final class AndroidHdrCapabilities {
    private AndroidHdrCapabilities() {}

    static int[] displayTypes(Context context) {
        if (context == null) return null;
        try {
            DisplayManager manager = context.getSystemService(DisplayManager.class);
            Display display = manager == null ? null : manager.getDisplay(Display.DEFAULT_DISPLAY);
            if (display == null || !display.isValid()) return null;

            // Unlike actual refresh, HDR capabilities are not gated by screen-on status.
            // Re-read the current display rather than retaining stale capabilities after a display change.
            Display.HdrCapabilities capabilities = display.getHdrCapabilities();
            return capabilities == null ? null : capabilities.getSupportedHdrTypes();
        } catch (RuntimeException unavailable) {
            return null;
        }
    }

    /** Select a decoder that explicitly advertises in-band HEVC HDR10+ at the stream size. */
    static String findHdr10PlusDecoder(int width, int height) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return null;
        MediaCodecInfo[] infos;
        try { infos = new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos(); }
        catch (RuntimeException unavailable) { return null; }
        if (infos == null) return null;
        for (MediaCodecInfo info : infos) {
            try {
                if (info == null || info.isEncoder() || info.isSoftwareOnly() || !info.isHardwareAccelerated()) continue;
                for (String type : info.getSupportedTypes()) {
                    if (!MediaFormat.MIMETYPE_VIDEO_HEVC.equalsIgnoreCase(type)) continue;
                    MediaCodecInfo.CodecCapabilities caps = info.getCapabilitiesForType(type);
                    if (caps == null || caps.getVideoCapabilities() == null
                            || !caps.getVideoCapabilities().isSizeSupported(width, height)
                            || caps.profileLevels == null) continue;
                    MediaFormat base = MediaFormat.createVideoFormat(type, width, height);
                    if (!caps.isFormatSupported(base)) continue;
                    for (MediaCodecInfo.CodecProfileLevel profile : caps.profileLevels) {
                        if (profile == null || profile.profile != MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10Plus) continue;
                        base.setInteger(MediaFormat.KEY_PROFILE, profile.profile);
                        if (caps.isFormatSupported(base)) return info.getName();
                    }
                }
            } catch (RuntimeException unavailableCodec) { /* continue with other ordinary hardware decoders */ }
        }
        return null;
    }

    static final class P81Candidate {
        final String name;
        final double maximum;
        P81Candidate(String name, double maximum) { this.name = name; this.maximum = maximum; }
    }

    private static final class P81Survey {
        P81Candidate best;
        boolean unknown;
    }

    private static P81Survey surveyP81(DolbyP81Config config, boolean retainDecoderName) {
        P81Survey result = new P81Survey();
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) { result.unknown = true; return result; }
        final int width = StereoGeometry.STREAM_WIDTH, height = StereoGeometry.STREAM_HEIGHT;
        MediaCodecInfo[] infos;
        try { infos = new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos(); }
        catch (RuntimeException unavailable) { result.unknown = true; return result; }
        if (infos == null) { result.unknown = true; return result; }
        for (MediaCodecInfo info : infos) {
            try {
                if (info == null) { result.unknown = true; continue; }
                if (info.isEncoder()) continue;
                String[] types = info.getSupportedTypes();
                if (!retainDecoderName && (types == null || types.length == 0)) {
                    result.unknown = true; continue;
                }
                for (String type : types) {
                    if (!retainDecoderName && (type == null || type.trim().isEmpty())) {
                        result.unknown = true; continue;
                    }
                    if (!MediaFormat.MIMETYPE_VIDEO_DOLBY_VISION.equalsIgnoreCase(type)) continue;
                    if (info.isSoftwareOnly()) continue;
                    if (!info.isHardwareAccelerated()) { result.unknown = true; continue; }
                    MediaCodecInfo.CodecCapabilities caps = info.getCapabilitiesForType(type);
                    MediaCodecInfo.VideoCapabilities video = caps == null ? null : caps.getVideoCapabilities();
                    if (video == null || caps.profileLevels == null || caps.profileLevels.length == 0) {
                        result.unknown = true; continue;
                    }
                    if (!video.isSizeSupported(width, height)) continue;
                    for (MediaCodecInfo.CodecProfileLevel profile : caps.profileLevels) {
                        if (profile == null || (!retainDecoderName && profile.profile <= 0)) {
                            result.unknown = true; continue;
                        }
                        if (profile.profile != MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheSt) continue;
                        int advertisedLevel = DolbyP81Config.levelId(profile.level);
                        if (advertisedLevel == 0) { result.unknown = true; continue; }
                        if (config != null && advertisedLevel < config.levelId) continue;
                        double maximum = Math.min(video.getSupportedFrameRatesFor(width,height).getUpper(),
                                DolbyP81Config.maximumFps(advertisedLevel,width,height));
                        // Round down to a float accepted by MediaFormat without overstating capability.
                        float rate = config == null ? (float)maximum : config.fps;
                        if (rate > maximum && config == null) rate = Math.nextDown(rate);
                        if (!retainDecoderName && (!Double.isFinite(maximum) || !Float.isFinite(rate))) {
                            result.unknown = true; continue;
                        }
                        if (!(rate > 0) || rate > maximum || !video.areSizeAndRateSupported(width,height,rate)) {
                            // A matching advertised profile/size with an inconclusive rate
                            // cannot prove absence in the local card. Preserve the old wire gate.
                            if (!retainDecoderName) result.unknown = true;
                            continue;
                        }
                        MediaFormat format = MediaFormat.createVideoFormat(type,width,height);
                        format.setInteger(MediaFormat.KEY_PROFILE,MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheSt);
                        format.setInteger(MediaFormat.KEY_LEVEL, config == null ? profile.level : DolbyP81Config.androidLevel(config.levelId));
                        format.setFloat(MediaFormat.KEY_FRAME_RATE,rate);
                        if (!caps.isFormatSupported(format)) { result.unknown = true; continue; }
                        if (result.best == null || rate > result.best.maximum)
                            result.best = new P81Candidate(retainDecoderName ? info.getName() : null,rate);
                    }
                }
            } catch (RuntimeException unavailableCodec) { result.unknown = true; }
        }
        return result;
    }

    static String inspectP81() {
        P81Survey result = surveyP81(null, true);
        if (result.best == null) return result.unknown ? "" : ";DOVI_P81_DECODE=0";
        return ";DOVI_P81_DECODE=1;DOVI_P81_MAX_FPS="
                + java.math.BigDecimal.valueOf(result.best.maximum).toPlainString();
    }

    /** Local advertisement only; never obtain/release a decoder or return its name. */
    static LocalCodecAdvertisement.Rate inspectLocalP81() {
        P81Survey result = surveyP81(null, false);
        if (result.best == null) return new LocalCodecAdvertisement.Rate(
                result.unknown ? LocalCodecAdvertisement.Support.UNKNOWN : LocalCodecAdvertisement.Support.NO,
                Double.NaN);
        return new LocalCodecAdvertisement.Rate(LocalCodecAdvertisement.Support.YES, result.best.maximum);
    }

    static P81Candidate findP81Decoder(Context context, DolbyP81Config config) {
        if (config == null) return null;
        int[] types = displayTypes(context);
        boolean display = false;
        if (types != null) for (int type : types) if (type == Display.HdrCapabilities.HDR_TYPE_DOLBY_VISION) display = true;
        if (!display) return null;
        return surveyP81(config, true).best;
    }

    /** Diagnostic only: ordinary hardware video/dolby-vision profiles, never opens a decoder. */
    static String inspectDolbyDecoders(int width, int height) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return "";
        MediaCodecInfo[] infos;
        try { infos = new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos(); }
        catch (RuntimeException unavailable) { return ""; }
        if (infos == null) return "";
        DolbyDecoderTelemetry result = new DolbyDecoderTelemetry();
        for (MediaCodecInfo info : infos) {
            try {
                if (info == null) {
                    result.observeHardware(DolbyDecoderTelemetry.Support.UNKNOWN);
                    result.observeStream(DolbyDecoderTelemetry.Support.UNKNOWN, 0);
                    continue;
                }
                if (info.isEncoder()) continue;
                for (String type : info.getSupportedTypes()) {
                    if (!MediaFormat.MIMETYPE_VIDEO_DOLBY_VISION.equalsIgnoreCase(type)) continue;
                    boolean hardware = info.isHardwareAccelerated(), softwareOnly = info.isSoftwareOnly();
                    Log.i("VRFusionDolbyCaps", info.getName() + " hardware=" + hardware + " softwareOnly=" + softwareOnly);
                    if (softwareOnly) continue;
                    if (!hardware) {
                        result.observeHardware(DolbyDecoderTelemetry.Support.UNKNOWN);
                        result.observeStream(DolbyDecoderTelemetry.Support.UNKNOWN, 0);
                        continue;
                    }
                    result.observeHardware(DolbyDecoderTelemetry.Support.YES);
                    MediaCodecInfo.CodecCapabilities caps = info.getCapabilitiesForType(type);
                    MediaCodecInfo.VideoCapabilities video = caps == null ? null : caps.getVideoCapabilities();
                    Boolean size = video == null ? null : video.isSizeSupported(width, height);
                    double maximum = 0;
                    if (Boolean.TRUE.equals(size)) {
                        try { maximum = video.getSupportedFrameRatesFor(width, height).getUpper(); }
                        catch (RuntimeException ignored) {}
                    }
                    Log.i("VRFusionDolbyCaps", info.getName() + " " + width + "x" + height + " size=" + size + " maxFps=" + maximum);
                    if (size == null) result.observeStream(DolbyDecoderTelemetry.Support.UNKNOWN, 0);
                    if (caps == null || caps.profileLevels == null || caps.profileLevels.length == 0) {
                        if (!Boolean.FALSE.equals(size)) result.observeStream(DolbyDecoderTelemetry.Support.UNKNOWN, 0);
                        continue;
                    }
                    MediaFormat format = null;
                    boolean baseFormat = false;
                    if (Boolean.TRUE.equals(size)) {
                        try {
                            format = MediaFormat.createVideoFormat(type, width, height);
                            baseFormat = caps.isFormatSupported(format);
                        } catch (RuntimeException ignored) {
                            baseFormat = false;
                        }
                    }
                    for (MediaCodecInfo.CodecProfileLevel profile : caps.profileLevels) {
                        if (profile == null || profile.profile <= 0 || profile.level <= 0) {
                            if (!Boolean.FALSE.equals(size)) result.observeStream(DolbyDecoderTelemetry.Support.UNKNOWN, 0);
                            continue;
                        }
                        boolean compatible = false;
                        if (Boolean.TRUE.equals(size)) {
                            if (baseFormat && format != null) {
                                try {
                                    format.setInteger(MediaFormat.KEY_PROFILE, profile.profile);
                                    compatible = caps.isFormatSupported(format);
                                } catch (RuntimeException ignored) {}
                            }
                            result.observeStream(compatible ? DolbyDecoderTelemetry.Support.YES
                                    : DolbyDecoderTelemetry.Support.UNKNOWN, maximum);
                        }
                        result.observeProfile(profile.profile, profile.level, compatible);
                        Log.i("VRFusionDolbyCaps", info.getName() + " profile=" + profile.profile
                                + " level=" + profile.level + " sizeProfileFormat=" + compatible);
                    }
                }
            } catch (RuntimeException unavailableCodec) {
                result.observeHardware(DolbyDecoderTelemetry.Support.UNKNOWN);
                result.observeStream(DolbyDecoderTelemetry.Support.UNKNOWN, 0);
            }
        }
        return result.fields();
    }

    static HdrStatusTelemetry.DecoderCapabilities inspectHardwareHevc(int width, int height) {
        return inspectHardwareHevc(width, height, false);
    }

    static HdrStatusTelemetry.DecoderCapabilities inspectLocalHardwareHevc(int width, int height) {
        return inspectHardwareHevc(width, height, true);
    }

    private static HdrStatusTelemetry.DecoderCapabilities inspectHardwareHevc(int width, int height,
            boolean localStrictMetadata) {
        HdrStatusTelemetry.DecoderSurvey survey = new HdrStatusTelemetry.DecoderSurvey();
        MediaCodecInfo[] infos;
        try {
            // Secure-only or tunneled-only codecs are not the ordinary Surface decoder
            // used by VRFusion's unencrypted stream.
            infos = new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos();
        } catch (RuntimeException unavailable) {
            return HdrStatusTelemetry.DecoderCapabilities.UNKNOWN;
        }
        if (infos == null) return HdrStatusTelemetry.DecoderCapabilities.UNKNOWN;
        for (MediaCodecInfo info : infos) {
            try {
                if (info == null) {
                    survey.observe(UNKNOWN, UNKNOWN);
                    continue;
                }
                if (info.isEncoder()) continue;
                String hevcType = null;
                String[] types = info.getSupportedTypes();
                if (localStrictMetadata && (types == null || types.length == 0)) {
                    survey.observe(UNKNOWN, UNKNOWN); continue;
                }
                for (String type : types) {
                    if (localStrictMetadata && (type == null || type.trim().isEmpty())) {
                        survey.observe(UNKNOWN, UNKNOWN); continue;
                    }
                    if (hevcType == null && MediaFormat.MIMETYPE_VIDEO_HEVC.equalsIgnoreCase(type)) {
                        hevcType = type;
                        if (!localStrictMetadata) break;
                    }
                }
                if (hevcType == null) continue;
                if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
                    // Android only exposes reliable HW/SW classification from API 29.
                    // A vendor name is not proof of hardware support.
                    survey.observe(UNKNOWN, UNKNOWN);
                    continue;
                }
                if (info.isSoftwareOnly()) continue;
                if (!info.isHardwareAccelerated()) {
                    survey.observe(UNKNOWN, UNKNOWN);
                    continue;
                }

                MediaCodecInfo.CodecCapabilities capabilities = info.getCapabilitiesForType(hevcType);
                if (capabilities == null || capabilities.getVideoCapabilities() == null) {
                    survey.observe(UNKNOWN, UNKNOWN);
                    continue;
                }
                if (!capabilities.getVideoCapabilities().isSizeSupported(width, height)) continue;
                // COLOR_FormatSurface is not consistently advertised by vendor OMX decoders.
                // Require a valid size and successful format/profile queries, not a color ID.
                MediaFormat format = MediaFormat.createVideoFormat(hevcType, width, height);
                boolean baseFormat = capabilities.isFormatSupported(format);
                if (capabilities.profileLevels == null || capabilities.profileLevels.length == 0) {
                    survey.observe(UNKNOWN, UNKNOWN);
                    continue;
                }
                for (MediaCodecInfo.CodecProfileLevel profile : capabilities.profileLevels) {
                    if (profile == null || (localStrictMetadata && profile.profile <= 0)) {
                        survey.observe(UNKNOWN, UNKNOWN);
                        continue;
                    }
                    int id = profile.profile;
                    if (id != MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10
                            && id != MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10
                            && id != MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10Plus)
                        continue;
                    boolean plus = id == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10Plus;
                    try {
                        format.setInteger(MediaFormat.KEY_PROFILE, id);
                        if (baseFormat && capabilities.isFormatSupported(format)) {
                            survey.observe(YES, plus ? YES : NO);
                        } else {
                            // Explicit advertised HDR profile with valid size but rejected format is ambiguous.
                            survey.observe(UNKNOWN, plus ? UNKNOWN : NO);
                        }
                    } catch (RuntimeException uncertainProfile) {
                        survey.observe(UNKNOWN, plus ? UNKNOWN : NO);
                    }
                }
            } catch (RuntimeException unavailableCodec) {
                survey.observe(UNKNOWN, UNKNOWN);
            }
        }
        return survey.result();
    }
}
