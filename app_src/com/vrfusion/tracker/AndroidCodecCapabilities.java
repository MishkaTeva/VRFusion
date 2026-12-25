package com.vrfusion.tracker;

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
        return survey(infos, false, false) + survey(infos, false, true)
                + survey(infos, true, false) + survey(infos, true, true);
    }

    private static String survey(MediaCodecInfo[] infos, boolean hevc, boolean uhd) {
        CodecStatusTelemetry.Survey result = new CodecStatusTelemetry.Survey();
        String mime = hevc ? MediaFormat.MIMETYPE_VIDEO_HEVC : MediaFormat.MIMETYPE_VIDEO_AVC;
        int width = uhd ? 3840 : StereoGeometry.STREAM_WIDTH;
        int height = uhd ? 2160 : StereoGeometry.STREAM_HEIGHT;
        for (MediaCodecInfo info : infos) {
            try {
                if (info == null) { result.observe(UNKNOWN, 0); continue; }
                if (info.isEncoder()) continue;
                String type = null;
                for (String candidate : info.getSupportedTypes()) {
                    if (mime.equalsIgnoreCase(candidate)) { type = candidate; break; }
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
                Log.i("VRFusionCodecCaps", info.getName() + " " + mime + " " + width + "x" + height
                        + " hardware=" + hardware + " softwareOnly=" + softwareOnly + " size=" + size
                        + " maxFps=" + maximum + " colors=" + colors + " surfaceColor=" + surface
                        + " profiles=" + profiles + " commonProfiles=" + common
                        + " baseFormat=" + baseFormatSupported + " profileFormat=" + profileSupported
                        + " result=" + status);
            } catch (RuntimeException unavailableCodec) {
                result.observe(UNKNOWN, 0);
            }
        }
        return result.fields(hevc ? "HEVC" : "H264", uhd);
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
