package com.vrfusion.tracker;

import android.content.Context;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.os.Build;
import android.util.Log;

import static com.vrfusion.tracker.CodecStatusTelemetry.Support.NO;
import static com.vrfusion.tracker.CodecStatusTelemetry.Support.UNKNOWN;
import static com.vrfusion.tracker.CodecStatusTelemetry.Support.YES;

/** Read advertised common SDR Surface decoding support, without opening a codec. */
final class AndroidCodecCapabilities {
    private AndroidCodecCapabilities() {}

    static String inspect() {
        // No reliable HW/SW classification on older Android. Never guess from decoder names.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return "";
        MediaCodecInfo[] infos;
        try { infos = new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos(); }
        catch (RuntimeException unavailable) { return ""; }
        if (infos == null) return "";
        return survey(infos, false, false, true).fields("H264", false)
                + survey(infos, false, true, true).fields("H264", true)
                + survey(infos, true, false, true).fields("HEVC", false)
                + survey(infos, true, true, true).fields("HEVC", true);
    }

    /** Explicit local worker only. Read vendor metadata without opening a codec,
     * looking up a decoder name or logging its identity. The default display
     * is reported separately from codec support; neither is measured playback. */
    static LocalCodecAdvertisement.Report inspectLocal(Context context) {
        LocalCodecAdvertisement.Rate h264Stream = LocalCodecAdvertisement.Rate.UNKNOWN;
        LocalCodecAdvertisement.Rate h264Uhd = LocalCodecAdvertisement.Rate.UNKNOWN;
        LocalCodecAdvertisement.Rate h264Preview = LocalCodecAdvertisement.Rate.UNKNOWN;
        LocalCodecAdvertisement.Rate hevcStream = LocalCodecAdvertisement.Rate.UNKNOWN;
        LocalCodecAdvertisement.Rate hevcUhd = LocalCodecAdvertisement.Rate.UNKNOWN;
        LocalCodecAdvertisement.Rate hevcPreview = LocalCodecAdvertisement.Rate.UNKNOWN;
        LocalCodecAdvertisement.Rate p81 = LocalCodecAdvertisement.Rate.UNKNOWN;
        HdrStatusTelemetry.DecoderCapabilities hdr = HdrStatusTelemetry.DecoderCapabilities.UNKNOWN;
        // API 29 is required for reliable advertised HW/SW classification.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            MediaCodecInfo[] infos = null;
            try { infos = new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos(); }
            catch (RuntimeException unavailable) { /* SDR rows remain unknown */ }
            if (infos != null) {
                h264Stream = LocalCodecAdvertisement.Rate.fromSurvey(survey(infos, false, false, false));
                h264Uhd = LocalCodecAdvertisement.Rate.fromSurvey(survey(infos, false, true, false));
                hevcStream = LocalCodecAdvertisement.Rate.fromSurvey(survey(infos, true, false, false));
                hevcUhd = LocalCodecAdvertisement.Rate.fromSurvey(survey(infos, true, true, false));
                // H2 fixed candidate geometry, explicit local metadata only: no wire/decoder change.
                h264Preview = LocalCodecAdvertisement.Rate.fromSurvey(surveySize(infos, false, 1440, 720, false));
                hevcPreview = LocalCodecAdvertisement.Rate.fromSurvey(surveySize(infos, true, 1440, 720, false));
            }
            hdr = AndroidHdrCapabilities.inspectLocalHardwareHevc(StereoGeometry.STREAM_WIDTH, StereoGeometry.STREAM_HEIGHT);
            p81 = AndroidHdrCapabilities.inspectLocalP81();
        }
        return new LocalCodecAdvertisement.Report(h264Stream, h264Uhd, hevcStream, hevcUhd,
                LocalCodecAdvertisement.hdrSupport(hdr.main10),
                LocalCodecAdvertisement.hdrSupport(hdr.hdr10Plus), p81,
                LocalCodecAdvertisement.DisplayTypes.fromReported(AndroidHdrCapabilities.displayTypes(context)),
                h264Preview, hevcPreview);
    }

    private static CodecStatusTelemetry.Survey survey(MediaCodecInfo[] infos, boolean hevc, boolean uhd,
            boolean logExistingServiceDetails) {
        return surveySize(infos, hevc, uhd ? 3840 : StereoGeometry.STREAM_WIDTH,
                uhd ? 2160 : StereoGeometry.STREAM_HEIGHT, logExistingServiceDetails);
    }

    private static CodecStatusTelemetry.Survey surveySize(MediaCodecInfo[] infos, boolean hevc, int width, int height,
            boolean logExistingServiceDetails) {
        CodecStatusTelemetry.Survey result = new CodecStatusTelemetry.Survey();
        String mime = hevc ? MediaFormat.MIMETYPE_VIDEO_HEVC : MediaFormat.MIMETYPE_VIDEO_AVC;
        for (MediaCodecInfo info : infos) {
            try {
                if (info == null) { result.observe(UNKNOWN, 0); continue; }
                if (info.isEncoder()) continue;
                String type = null;
                String[] types = info.getSupportedTypes();
                if (!logExistingServiceDetails && (types == null || types.length == 0)) {
                    result.observe(UNKNOWN, 0); continue;
                }
                for (String candidate : types) {
                    if (!logExistingServiceDetails && (candidate == null || candidate.trim().isEmpty())) {
                        result.observe(UNKNOWN, 0); continue;
                    }
                    if (type == null && mime.equalsIgnoreCase(candidate)) {
                        type = candidate;
                        if (logExistingServiceDetails) break;
                    }
                }
                if (type == null) continue;
                boolean hardware = info.isHardwareAccelerated(), softwareOnly = info.isSoftwareOnly();
                Boolean size = null;
                boolean surface = false, profileSupported = false, baseFormatSupported = false;
                int colors = 0, profiles = 0, common = 0;
                double maximum = 0;
                if (!softwareOnly) {
                    MediaCodecInfo.CodecCapabilities caps = info.getCapabilitiesForType(type);
                    MediaCodecInfo.VideoCapabilities video = caps == null ? null : caps.getVideoCapabilities();
                    if (video != null) {
                        size = video.isSizeSupported(width, height);
                        if (size) {
                            try { maximum = video.getSupportedFrameRatesFor(width, height).getUpper(); }
                            catch (RuntimeException ignored) { /* advertised size, rate unavailable */ }
                        }
                    }
                    if (caps != null && size == Boolean.TRUE) {
                        if (caps.colorFormats != null) {
                            colors = caps.colorFormats.length;
                            for (int color : caps.colorFormats) {
                                if (color == MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface) surface = true;
                            }
                        }
                        // Decoder level is determined from the actual bitstream. Some OMX implementations
                        // reject explicit color or level keys even though their profile/size is supported.
                        try { baseFormatSupported = caps.isFormatSupported(MediaFormat.createVideoFormat(type, width, height)); }
                        catch (RuntimeException ignored) {}
                        if (caps.profileLevels != null) {
                            profiles = caps.profileLevels.length;
                            for (MediaCodecInfo.CodecProfileLevel profile : caps.profileLevels) {
                                if (profile == null || !commonSdrProfile(hevc, profile.profile)) continue;
                                common++;
                                try {
                                    MediaFormat format = MediaFormat.createVideoFormat(type, width, height);
                                    format.setInteger(MediaFormat.KEY_PROFILE, profile.profile);
                                    if (caps.isFormatSupported(format)) profileSupported = true;
                                } catch (RuntimeException ignored) {}
                            }
                        }
                    }
                }
                CodecStatusTelemetry.Support status = CodecStatusTelemetry.classify(hardware, softwareOnly,
                        size, surface, baseFormatSupported, common, profileSupported);
                result.observe(status, maximum);
                if (logExistingServiceDetails) Log.i("VRFusionCodecCaps", info.getName() + " " + mime + " " + width + "x" + height
                        + " hardware=" + hardware + " softwareOnly=" + softwareOnly + " size=" + size
                        + " maxFps=" + maximum + " colors=" + colors + " surfaceColor=" + surface
                        + " profiles=" + profiles + " commonProfiles=" + common
                        + " baseFormat=" + baseFormatSupported + " profileFormat=" + profileSupported
                        + " result=" + status);
            } catch (RuntimeException unavailableCodec) {
                result.observe(UNKNOWN, 0);
            }
        }
        return result;
    }

    private static boolean commonSdrProfile(boolean hevc, int profile) {
        if (hevc) return profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain;
        return profile == MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline
                || profile == MediaCodecInfo.CodecProfileLevel.AVCProfileConstrainedBaseline
                || profile == MediaCodecInfo.CodecProfileLevel.AVCProfileMain
                || profile == MediaCodecInfo.CodecProfileLevel.AVCProfileHigh
                || profile == MediaCodecInfo.CodecProfileLevel.AVCProfileConstrainedHigh;
    }
}
