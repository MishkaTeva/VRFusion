package com.vrfusion.tracker;

import java.nio.ByteBuffer;

/** Pure local AVC fixture readback. No Android, native resources, cache, or timing/rate claim. */
final class CodecDoctorReadback {
    enum Evidence { MATCH, UNKNOWN, MISMATCH }
    static final class Plane {
        final ByteBuffer buffer;
        final int rowStride,pixelStride;
        Plane(ByteBuffer buffer,int rowStride,int pixelStride){this.buffer=buffer;this.rowStride=rowStride;this.pixelStride=pixelStride;}
    }
    private CodecDoctorReadback() {}

    static Evidence combine(Evidence a,Evidence b){
        if(a==Evidence.MISMATCH||b==Evidence.MISMATCH)return Evidence.MISMATCH;
        return a==Evidence.UNKNOWN||b==Evidence.UNKNOWN?Evidence.UNKNOWN:Evidence.MATCH;
    }
    static Evidence color(Integer actual,int expected){
        return actual==null||actual==0?Evidence.UNKNOWN:actual==expected?Evidence.MATCH:Evidence.MISMATCH;
    }
    /** MediaFormat crop right/bottom are inclusive. An absent crop means full frame. */
    static Evidence outputGeometry(Integer width,Integer height,boolean cropPresent,Integer left,Integer top,Integer right,Integer bottom){
        if(width==null||height==null)return Evidence.UNKNOWN;
        if(width<=0||height<=0||width>4096||height>4096)return Evidence.MISMATCH;
        if(!cropPresent&&left==null&&top==null&&right==null&&bottom==null)
            return width==CodecDoctorAvcFixture.WIDTH&&height==CodecDoctorAvcFixture.HEIGHT?Evidence.MATCH:Evidence.MISMATCH;
        if(left==null||top==null||right==null||bottom==null)return Evidence.UNKNOWN;
        return left>=0&&top>=0&&right<width&&bottom<height&&(left&1)==0&&(top&1)==0
                &&(long)right-left+1==CodecDoctorAvcFixture.WIDTH&&(long)bottom-top+1==CodecDoctorAvcFixture.HEIGHT
                ?Evidence.MATCH:Evidence.MISMATCH;
    }

    /** Crop coordinates are full-image luma units; only fixture's independent 24 center bytes are read. */
    static byte[] centers(int width,int height,int left,int top,int right,int bottom,Plane[] planes){
        if(width<=0||height<=0||width>4096||height>4096||(width&1)!=0||(height&1)!=0
                ||left<0||top<0||right>width||bottom>height||(left&1)!=0||(top&1)!=0
                ||(long)right-left!=CodecDoctorAvcFixture.WIDTH||(long)bottom-top!=CodecDoctorAvcFixture.HEIGHT
                ||planes==null||planes.length!=3||planes[0]==null||planes[1]==null||planes[2]==null
                ||planes[0].pixelStride!=1||planes[1].rowStride!=planes[2].rowStride
                ||planes[1].pixelStride!=planes[2].pixelStride)return null;
        for(int p=0;p<3;p++){
            final Plane plane=planes[p];final int divisor=p==0?1:2;
            if(plane.buffer==null||plane.rowStride<=0||plane.pixelStride<=0)return null;
            // Validate every addressed row's full visible crop, not a trailing padded byte.
            if(index(plane,right/divisor-1,bottom/divisor-1)<0)return null;
            if(index(plane,left/divisor,top/divisor)<0)return null;
        }
        byte[] result=new byte[CodecDoctorAvcFixture.SAMPLES_PER_FRAME];
        for(int i=0;i<result.length;i++){
            final int p=CodecDoctorAvcFixture.samplePlane(i),divisor=p==0?1:2;
            Plane plane=planes[p];
            int at=index(plane,left/divisor+CodecDoctorAvcFixture.sampleX(i),top/divisor+CodecDoctorAvcFixture.sampleY(i));
            if(at<0)return null;
            result[i]=plane.buffer.get(at);
        }
        return result;
    }
    private static int index(Plane p,int x,int y){
        if(x<0||y<0)return -1;
        // Bounded image dimensions and positive int strides make both products
        // fit long. Reject column crossing into the next row even if limit allows it.
        long column=(long)x*p.pixelStride;
        if(column>=p.rowStride)return -1;
        long offset=(long)p.buffer.position()+(long)y*p.rowStride+column;
        return offset>=p.buffer.position()&&offset<p.buffer.limit()?(int)offset:-1;
    }

    /** The worker submits each original AU once and permits one released image at a time.
     * Do not infer frame identity from acquisition order, output count or a guessed timestamp. */
    static final class Ledger {
        private final boolean[] output=new boolean[CodecDoctorAvcFixture.FRAME_COUNT];
        private int queued,images,matched,pending=-1,configOutputs;
        private boolean eosQueued,eosSeen,bad,unknown;
        boolean queue(int id){
            if(bad||eosQueued||id!=queued||id>=output.length){bad=true;return false;}
            queued++;return true;
        }
        boolean queueEos(){
            if(bad||eosQueued||queued!=output.length){bad=true;return false;}
            eosQueued=true;return true;
        }
        boolean output(long ptsUs,boolean data,boolean config,boolean eos){
            if(bad||eosSeen||pending>=0){bad=true;return false;}
            if(config){if(data||eos||++configOutputs>8){bad=true;return false;}return true;}
            if(data){
                int id=CodecDoctorAvcFixture.frameIdForPtsUs(ptsUs);
                if(id<0||id>=queued||output[id]){bad=true;return false;}
                output[id]=true;pending=id;
            }else if(!eos){bad=true;return false;}
            if(eos){
                if(!eosQueued||images+(data?1:0)!=output.length){bad=true;return false;}
                eosSeen=true;
            }
            return true;
        }
        boolean image(long timestampNs,byte[] centers,Evidence metadata){
            if(bad||pending<0||timestampNs!=CodecDoctorAvcFixture.ptsUs(pending)*1000L
                    ||centers==null||centers.length!=CodecDoctorAvcFixture.SAMPLES_PER_FRAME||metadata==null){bad=true;return false;}
            final byte[] expected=CodecDoctorAvcFixture.expectedCenters(pending);
            boolean pixels=true;
            for(int i=0;i<expected.length;i++)if(Math.abs((expected[i]&255)-(centers[i]&255))>CodecDoctorAvcFixture.TOLERANCE)pixels=false;
            images++;pending=-1;
            if(!pixels||metadata==Evidence.MISMATCH){bad=true;return false;}
            if(metadata==Evidence.UNKNOWN)unknown=true;else matched++;
            return true;
        }
        boolean complete(){return !bad&&eosSeen&&pending<0&&images==output.length;}
        boolean passed(){return complete()&&!unknown&&matched==output.length;}
        int matchedFrames(){return matched;}
    }
}
