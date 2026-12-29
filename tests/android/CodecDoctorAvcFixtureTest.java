package com.vrfusion.tracker;

import java.security.MessageDigest;
import java.util.Arrays;

/** Pure host test of the pinned five-frame manifest and independent patch oracle. */
public final class CodecDoctorAvcFixtureTest {
    private static void check(boolean value,String detail) {
        if (!value) throw new AssertionError(detail);
    }
    private static String hex(byte[] bytes) {
        StringBuilder text=new StringBuilder(bytes.length*2);
        final char[] chars="0123456789abcdef".toCharArray();
        for(byte b:bytes){int v=b&255;text.append(chars[v>>>4]).append(chars[v&15]);}
        return text.toString();
    }

    public static void main(String[] args) throws Exception {
        check(CodecDoctorAvcFixture.verified(),"pinned stream verified");
        byte[] stream=CodecDoctorAvcFixture.stream();
        check(stream!=null && stream.length==838,"stream bounded");
        check(hex(MessageDigest.getInstance("SHA-256").digest(stream)).equals(
                "7c2cfe6cdeb5b36595e2de8f9f54dba17b81581fadf2b9a7335811f3d745ec46"),"exact known digest");
        check(CodecDoctorAvcFixture.WIDTH==128 && CodecDoctorAvcFixture.HEIGHT==64 &&
                CodecDoctorAvcFixture.FRAME_COUNT==5 && CodecDoctorAvcFixture.SOURCE_FPS==10,"local fixture geometry");
        check(CodecDoctorAvcFixture.SAMPLES_PER_FRAME==24 && CodecDoctorAvcFixture.TOLERANCE==5,"bounded oracle");
        int[] lengths={175,166,166,165,166};
        int offset=0;
        byte[] sps=CodecDoctorAvcFixture.csd0(),pps=CodecDoctorAvcFixture.csd1();
        check(sps.length==28 && pps.length==9,"exact CSD");
        check(Arrays.equals(sps,Arrays.copyOfRange(stream,6,34)) &&
                Arrays.equals(pps,Arrays.copyOfRange(stream,34,43)),"CSD first AU");
        for (int i=0;i<5;i++) {
            byte[] au=CodecDoctorAvcFixture.accessUnit(i);
            check(au.length==lengths[i] && Arrays.equals(au,Arrays.copyOfRange(stream,offset,offset+lengths[i])),"AU "+i);
            check(Arrays.equals(sps,Arrays.copyOfRange(au,6,34)) &&
                    Arrays.equals(pps,Arrays.copyOfRange(au,34,43)),"repeated configuration "+i);
            offset+=lengths[i];
            long pts=100_000L*(i+1);
            check(CodecDoctorAvcFixture.ptsUs(i)==pts &&
                    CodecDoctorAvcFixture.frameIdForPtsUs(pts)==i,"assigned unique PTS "+i);
            check(CodecDoctorAvcFixture.frameIdForPtsUs(pts-1)==-1 &&
                    CodecDoctorAvcFixture.frameIdForPtsUs(pts+1)==-1,"unrecognized PTS");
            au[0]^=1;
            check(!Arrays.equals(au,CodecDoctorAvcFixture.accessUnit(i)),"AU mutation isolated");
        }
        check(offset==stream.length,"exact access unit partition");
        check(CodecDoctorAvcFixture.ptsUs(-1)==-1L && CodecDoctorAvcFixture.ptsUs(5)==-1L &&
                CodecDoctorAvcFixture.frameIdForPtsUs(0L)==-1 &&
                CodecDoctorAvcFixture.frameIdForPtsUs(600_000L)==-1 &&
                CodecDoctorAvcFixture.frameIdForPtsUs(Long.MIN_VALUE)==-1 &&
                CodecDoctorAvcFixture.frameIdForPtsUs(Long.MAX_VALUE)==-1,"PTS bounds");
        check(CodecDoctorAvcFixture.accessUnit(-1)==null && CodecDoctorAvcFixture.accessUnit(5)==null,"AU bounds");
        stream[0]^=1; sps[0]^=1; pps[0]^=1;
        check(!Arrays.equals(stream,CodecDoctorAvcFixture.stream()) &&
                !Arrays.equals(sps,CodecDoctorAvcFixture.csd0()) &&
                !Arrays.equals(pps,CodecDoctorAvcFixture.csd1()),"fixture immutable to callers");

        final int[][] sourceLevels={{16,45,80,120,155,190,220,235},
                {16,180,90,240,40,128,200,70},{230,32,170,105,240,16,65,145}};
        for (int frame=0;frame<5;frame++) {
            byte[] expected=CodecDoctorAvcFixture.expectedCenters(frame);
            check(expected.length==24,"24 independent YUV center codes");
            for (int sample=0;sample<24;sample++) {
                int plane=sample/8,patch=sample%8,block=plane==0?32:16;
                check(CodecDoctorAvcFixture.samplePlane(sample)==plane &&
                        CodecDoctorAvcFixture.sampleX(sample)==(patch%4)*block+block/2 &&
                        CodecDoctorAvcFixture.sampleY(sample)==(patch/4)*block+block/2,"sample coordinate");
                int code=sourceLevels[plane][(patch+frame*(plane+1))%8];
                check(CodecDoctorAvcFixture.expectedSample(frame,sample)==code &&
                        (expected[sample]&255)==code,"independent oracle");
            }
            expected[0]^=1;
            check(!Arrays.equals(expected,CodecDoctorAvcFixture.expectedCenters(frame)),"oracle copy");
        }
        for (int index:new int[]{-1,24,Integer.MAX_VALUE}) {
            check(CodecDoctorAvcFixture.samplePlane(index)==-1 && CodecDoctorAvcFixture.sampleX(index)==-1 &&
                    CodecDoctorAvcFixture.sampleY(index)==-1 && CodecDoctorAvcFixture.expectedSample(0,index)==-1,"sample bounds");
        }
        check(CodecDoctorAvcFixture.expectedCenters(-1)==null && CodecDoctorAvcFixture.expectedCenters(5)==null &&
                CodecDoctorAvcFixture.expectedSample(5,0)==-1,"oracle frame bounds");
        System.out.println("CODEC_DOCTOR_AVC_FIXTURE_PASS");
    }
}
