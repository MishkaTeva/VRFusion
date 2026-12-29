package com.vrfusion.tracker;

import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;

/**
 * F6 preparation only: pinned, original five-frame synthetic AVC Main SDR
 * readback fixture generated from tools/diagnostics/codec_fixture.py::fixture().
 * CPU x264 all-IDR, one slice/AUD per AU, repeated SPS/PPS, optional encoder
 * user-data SEI removed. Host software decode verifies the independent YUV
 * patch oracle; no actual Android decoder or throughput evidence exists.
 * No external media, Android API, cache identity, I/O or runtime caller.
 */
final class CodecDoctorAvcFixture {
    static final int WIDTH=128, HEIGHT=64, FRAME_COUNT=5, SOURCE_FPS=10;
    static final int SAMPLES_PER_FRAME=24, TOLERANCE=5;
    static final String MIME="video/avc", PROFILE="Main", PIXEL_FORMAT="yuv420-8bit";
    static final String COLOR_RANGE="limited", COLOR_STANDARD="BT709", COLOR_TRANSFER="BT709 SDR";
    static final int STREAM_BYTES=838;
    static final String SHA256="7c2cfe6cdeb5b36595e2de8f9f54dba17b81581fadf2b9a7335811f3d745ec46";
    private static final int[] AU_BYTES={175,166,166,165,166};
    private static final int SPS_OFFSET=6, SPS_BYTES=28, PPS_OFFSET=34, PPS_BYTES=9;
    // The Annex-B stream has no container timestamps. The manifest assigns
    // these unique positive presentation timestamps to the exact AU identities.
    static final long PTS_STEP_US=100_000L;
    private static final int[][] LEVELS={
            {16,45,80,120,155,190,220,235},
            {16,180,90,240,40,128,200,70},
            {230,32,170,105,240,16,65,145}
    };

    // Hex instead of java.util.Base64 (Android API 26); no APK build-time
    // FFmpeg or binary resource is required. All returned byte arrays are copies.
    private static final String STREAM_HEX=
            "00000001091000000001674d400adc209a6a02020280000003008000000a078913c00000000168ee" +
            "03b2c80000016588840cfffeee82be053779dc0fc33d010b2ddae673e2ea260732f0e9cb287d1c00" +
            "14a94c140c509b68452da3eb9cd438b7b6aa061588267f2c2e1decf25177e09758d36d6fbc7d4748" +
            "94755c65a972d108e38733d19d5fd92db646885d16f1c715ad48720ab1b78e188bcb67cf32b1f3d8" +
            "1635ffe94a195368f8e431ad277a6b00000001091000000001674d400adc209a6a02020280000003" +
            "008000000a078913c00000000168ee03b2c800000165888202bffeeccf7e0537135a4bf0fc515139" +
            "b9d78ad232953aaa3b405a91b26ffa8ef2e313aa4a5a59d3e35b70f0e27305849f5451809b2ed1cd" +
            "6d927a3c7405a52119be0942685d7f760841279f8e191950631eded04990daf3a5486e734d7339df" +
            "5abace3729642628ebe62737bf542586f981be22b000000001091000000001674d400adc209a6a02" +
            "020280000003008000000a078913c00000000168ee03b2c80000016588840afffeeccf7e053675f2" +
            "2fd4859456989b9d78ad232958b703abe79d1870fea3bcb8c485209406c009bf8b4e27305849f555" +
            "3b57ed2d8bcd6d927a3c7405a52119be094267a9f55284f365878e19194eb9936f0eb53bfbce0fe3" +
            "c4b6cd64c67483e0a3dd685297d87846352f4fb03af3bf1c61c1b100000001091000000001674d40" +
            "0adc209a6a02020280000003008000000a078913c00000000168ee03b2c8000001658882027ffeec" +
            "da7e052dc38e7d20763ed1ffa2dcabaf6565994b47393187c5f8f4fb180ba3b3e08c45c35f76d132" +
            "8e051c872e2b1bce51ab5c6b53253bbeae2785ab73a1251b87ad62814b32851d3b332de1ebff6ccf" +
            "dcb620d60dda182ff34fd2e613104a4e8dd21239b6af074ffbf79ca9857f6b600000000109100000" +
            "0001674d400adc209a6a02020280000003008000000a078913c00000000168ee03b2c80000016588" +
            "840afffeeccf7e0535678cafd650e15738e7c75e2b48ca54eaa8ed672231d1207ca3bcb8c41fae94" +
            "f5b3e11a48ce2730262f55738e074f85735b649e8f1d016948466f825099e18ef49e3328b7864654" +
            "16a076f1124bb89baa6d142ff7945203286dfcf3fa6dbeb54e0429e2ca71c691823c022b02c1";

    private static final byte[] STREAM=decodePinnedStream();
    private CodecDoctorAvcFixture() {}

    private static int hexDigit(char c) {
        if (c>='0' && c<='9') return c-'0';
        if (c>='a' && c<='f') return c-'a'+10;
        return -1;
    }

    private static byte[] hex(String text,int expectedBytes) {
        if (text==null || expectedBytes<=0 || text.length()!=2*expectedBytes) return null;
        byte[] bytes=new byte[expectedBytes];
        for (int i=0;i<bytes.length;i++) {
            int a=hexDigit(text.charAt(2*i)),b=hexDigit(text.charAt(2*i+1));
            if (a<0 || b<0) return null;
            bytes[i]=(byte)((a<<4)|b);
        }
        return bytes;
    }

    private static byte[] decodePinnedStream() {
        byte[] bytes=hex(STREAM_HEX,STREAM_BYTES),expected=hex(SHA256,32);
        if (bytes==null || expected==null || AU_BYTES.length!=FRAME_COUNT) return null;
        int total=0;
        for (int size:AU_BYTES) {
            if (size<=0 || size>bytes.length-total) return null;
            total+=size;
        }
        if (total!=bytes.length || SPS_OFFSET+SPS_BYTES!=PPS_OFFSET
                || PPS_OFFSET+PPS_BYTES>=AU_BYTES[0]) return null;
        try {
            return MessageDigest.isEqual(MessageDigest.getInstance("SHA-256").digest(bytes),expected)
                    ? bytes:null;
        } catch (NoSuchAlgorithmException unavailable) { return null; }
    }

    static boolean verified() { return STREAM!=null; }
    static byte[] stream() { return STREAM==null?null:STREAM.clone(); }

    private static boolean frameValid(int frameId) { return frameId>=0 && frameId<FRAME_COUNT; }
    private static boolean sampleValid(int sample) { return sample>=0 && sample<SAMPLES_PER_FRAME; }

    /** Complete AUD/SPS/PPS/IDR Annex-B AU, including start codes. */
    static byte[] accessUnit(int frameId) {
        if (STREAM==null || !frameValid(frameId)) return null;
        int offset=0;
        for (int i=0;i<frameId;i++) offset+=AU_BYTES[i];
        return Arrays.copyOfRange(STREAM,offset,offset+AU_BYTES[frameId]);
    }

    /** First AU's exact SPS/PPS with start codes. All five AUs repeat them. */
    static byte[] csd0() {
        return STREAM==null?null:Arrays.copyOfRange(STREAM,SPS_OFFSET,SPS_OFFSET+SPS_BYTES);
    }
    static byte[] csd1() {
        return STREAM==null?null:Arrays.copyOfRange(STREAM,PPS_OFFSET,PPS_OFFSET+PPS_BYTES);
    }

    static long ptsUs(int frameId) {
        return frameValid(frameId)?PTS_STEP_US*(frameId+1):-1L;
    }
    static int frameIdForPtsUs(long ptsUs) {
        if (ptsUs<=0 || ptsUs%PTS_STEP_US!=0) return -1;
        long oneBased=ptsUs/PTS_STEP_US;
        return oneBased<=FRAME_COUNT?(int)(oneBased-1):-1;
    }

    /** Sample indices 0..7 Y, 8..15 U, 16..23 V. Coordinates are in each
     * plane's own sample units, not luma coordinates; centers avoid edges. */
    static int samplePlane(int sample) { return sampleValid(sample)?sample/8:-1; }
    static int sampleX(int sample) {
        int plane=samplePlane(sample);
        if (plane<0) return -1;
        int block=plane==0?32:16;
        return (sample%4)*block+block/2;
    }
    static int sampleY(int sample) {
        int plane=samplePlane(sample);
        if (plane<0) return -1;
        int block=plane==0?32:16;
        return ((sample%8)/4)*block+block/2;
    }

    /** Independent source patch code, never derived from decoder output. */
    static int expectedSample(int frameId,int sample) {
        int plane=samplePlane(sample);
        if (!frameValid(frameId) || plane<0) return -1;
        return LEVELS[plane][(sample%8+frameId*(plane+1))%8];
    }
    static byte[] expectedCenters(int frameId) {
        if (!frameValid(frameId)) return null;
        byte[] expected=new byte[SAMPLES_PER_FRAME];
        for (int i=0;i<expected.length;i++) expected[i]=(byte)expectedSample(frameId,i);
        return expected;
    }
}
