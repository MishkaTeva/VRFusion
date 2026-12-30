package com.vrfusion.tracker;

import android.graphics.ImageFormat;
import android.graphics.Rect;
import android.hardware.HardwareBuffer;
import android.media.Image;
import android.media.ImageReader;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.os.Build;
import android.os.SystemClock;
import java.io.IOException;
import java.nio.ByteBuffer;

/** One local fixture, one named hardware decoder, no production surface or other app resources.
 * Gate owns the exact thread/lifetime; result is usable only after RETIRED and caller's scope check. */
final class CodecDoctorAvcReadback implements VideoSession.Gate.DiagnosticWork {
    enum Status { PASS, UNKNOWN_OR_UNSUPPORTED, MISMATCH_OR_ERROR, TIMED_OUT }
    static final class Result {
        final Status status;
        final int matchedFrames;
        final long startedAt,finishedAt;
        // Only actual verified named hardware selection; absent means unknown.
        // This is a local fixture identity, never a production stream CacheKey.
        final String codecName,fixtureSha256=CodecDoctorAvcFixture.SHA256;
        private Result(Status status,int matchedFrames,long startedAt,long finishedAt,String codecName){
            this.status=status;this.matchedFrames=matchedFrames;this.startedAt=startedAt;this.finishedAt=finishedAt;
            this.codecName=codecName;
        }
    }
    private static final long MAX_RUN_MS=5000, QUIET_MS=50;
    private static final long POLL_US=5000;
    private volatile VideoSession.Gate.DiagnosticLease owner;
    private volatile Result result;
    /** Evidence cannot leave the worker via a raw lease before confirmed physical retirement. */
    Result resultFor(CodecDoctorDiagnosticFlight.Completion completion,long now){
        Result value=result;
        return value!=null&&completion!=null&&completion.covers(owner,now)?value:null;
    }
    private synchronized boolean claim(VideoSession.Gate.DiagnosticLease lease){
        if(owner!=null||lease==null)return false;
        owner=lease;return true;
    }
    private static final class Halt extends Exception {
        final Status status;
        Halt(Status status){this.status=status;}
    }
    private static final class Deadline {
        final VideoSession.Gate.DiagnosticLease lease;
        final long start=SystemClock.elapsedRealtime();
        long last=start;
        Deadline(VideoSession.Gate.DiagnosticLease lease){this.lease=lease;}
        long check() throws Halt {
            if(lease.cancelled()||Thread.currentThread().isInterrupted())throw new Halt(null);
            long now=SystemClock.elapsedRealtime();
            if(now<last||start<0)throw new Halt(Status.MISMATCH_OR_ERROR);
            if(now-start>=MAX_RUN_MS)throw new Halt(Status.TIMED_OUT);
            last=now;return now;
        }
    }
    private static boolean hardware(MediaCodecInfo info){
        return info!=null&&!info.isEncoder()&&!info.isSoftwareOnly()&&info.isHardwareAccelerated()&&!info.isAlias();
    }
    private static MediaFormat sourceFormat(){
        MediaFormat format=MediaFormat.createVideoFormat(CodecDoctorAvcFixture.MIME,CodecDoctorAvcFixture.WIDTH,CodecDoctorAvcFixture.HEIGHT);
        format.setInteger(MediaFormat.KEY_PROFILE,MediaCodecInfo.CodecProfileLevel.AVCProfileMain);
        format.setInteger(MediaFormat.KEY_LEVEL,MediaCodecInfo.CodecProfileLevel.AVCLevel1);
        format.setInteger(MediaFormat.KEY_FRAME_RATE,CodecDoctorAvcFixture.SOURCE_FPS);
        // Do not specify expected output color/range/transfer: that could echo input labels.
        return format;
    }
    private static String candidate(Deadline deadline) throws Halt {
        MediaCodecInfo[] infos=new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos();deadline.check();
        if(infos==null)return null;
        for(MediaCodecInfo info:infos){
            deadline.check();
            try {
                if(!hardware(info))continue;
                for(String type:info.getSupportedTypes()){
                    deadline.check();
                    if(!CodecDoctorAvcFixture.MIME.equalsIgnoreCase(type))continue;
                    MediaCodecInfo.CodecCapabilities caps=info.getCapabilitiesForType(type);
                    if(caps==null||caps.getVideoCapabilities()==null||caps.profileLevels==null
                            ||!caps.getVideoCapabilities().areSizeAndRateSupported(CodecDoctorAvcFixture.WIDTH,
                            CodecDoctorAvcFixture.HEIGHT,CodecDoctorAvcFixture.SOURCE_FPS))continue;
                    boolean main=false;
                    for(MediaCodecInfo.CodecProfileLevel p:caps.profileLevels)
                        if(p!=null&&p.profile==MediaCodecInfo.CodecProfileLevel.AVCProfileMain&&p.level>0){main=true;break;}
                    if(main&&caps.isFormatSupported(sourceFormat()))return info.getName();
                }
            }catch(RuntimeException unavailable){/* no affirmative support for this candidate */}
        }
        return null;
    }
    @Override public boolean run(VideoSession.Gate.DiagnosticLease lease){
        if(!claim(lease))return false;
        Deadline deadline=new Deadline(lease);
        CodecDoctorReadback.Ledger ledger=new CodecDoctorReadback.Ledger();
        Native nativeState=new Native();Status status=Status.UNKNOWN_OR_UNSUPPORTED;
        String verifiedCodecName=null;
        try {
            deadline.check();
            if(Build.VERSION.SDK_INT>=29&&CodecDoctorAvcFixture.verified()){
                String name=candidate(deadline);deadline.check();
                if(name!=null&&!name.isEmpty()){
                    nativeState.reader=ImageReader.newInstance(CodecDoctorAvcFixture.WIDTH,CodecDoctorAvcFixture.HEIGHT,
                            ImageFormat.YUV_420_888,2,HardwareBuffer.USAGE_CPU_READ_OFTEN);
                    deadline.check();
                    nativeState.codec=MediaCodec.createByCodecName(name);deadline.check();
                    MediaCodecInfo actual=nativeState.codec.getCodecInfo();
                    if(hardware(actual)&&name.equals(actual.getName())&&name.equals(nativeState.codec.getName())){
                        verifiedCodecName=name;
                        MediaFormat format=sourceFormat();
                        format.setByteBuffer("csd-0",ByteBuffer.wrap(CodecDoctorAvcFixture.csd0()));
                        format.setByteBuffer("csd-1",ByteBuffer.wrap(CodecDoctorAvcFixture.csd1()));
                        format.setInteger(MediaFormat.KEY_ALLOW_FRAME_DROP,0);
                        deadline.check();
                        nativeState.codec.configure(format,nativeState.reader.getSurface(),null,0);deadline.check();
                        nativeState.codec.start();nativeState.started=true;deadline.check();
                        decode(nativeState,ledger,deadline);
                        status=ledger.complete()?(ledger.passed()?Status.PASS:Status.UNKNOWN_OR_UNSUPPORTED):Status.MISMATCH_OR_ERROR;
                    }
                }
            }
        } catch(Halt h){status=h.status;}
        catch(InterruptedException interrupted){Thread.currentThread().interrupt();status=null;}
        catch(IOException|RuntimeException unavailable){status=Status.MISMATCH_OR_ERROR;}
        finally { nativeState.cleanup(); }
        long finished=SystemClock.elapsedRealtime();
        if(status!=null&&finished>=deadline.start&&finished-deadline.start>=MAX_RUN_MS)status=Status.TIMED_OUT;
        if(finished<deadline.start)status=Status.MISMATCH_OR_ERROR;
        if(nativeState.stopFailed&&status==Status.PASS)status=Status.MISMATCH_OR_ERROR;
        if(nativeState.confirmed&&status!=null&&!lease.cancelled()&&!Thread.currentThread().isInterrupted())
            result=new Result(status,ledger.matchedFrames(),deadline.start,finished,verifiedCodecName);
        return nativeState.confirmed;
    }
    private static final class Native {
        MediaCodec codec;ImageReader reader;boolean started,confirmed=true,stopFailed;
        void closeImage(Image image){
            if(image==null)return;
            try {image.close();}catch(RuntimeException|Error uncertain){confirmed=false;throw uncertain;}
        }
        void cleanup(){
            // Stop failure is not proof of leaked codec when release itself succeeds.
            if(codec!=null){
                try {if(started)codec.stop();}catch(RuntimeException|Error failure){stopFailed=true;}
                finally {try {codec.release();}catch(RuntimeException|Error uncertain){confirmed=false;}}
            }
            // Reader owns its borrowed Surface. All acquired Images have been closed first.
            if(reader!=null)try {reader.close();}catch(RuntimeException|Error uncertain){confirmed=false;}
        }
    }
    private static void decode(Native n,CodecDoctorReadback.Ledger ledger,Deadline deadline) throws Halt,InterruptedException {
        int input=0;boolean eosQueued=false,eosSeen=false;
        MediaCodec.BufferInfo info=new MediaCodec.BufferInfo();
        while(!eosSeen){
            deadline.check();
            if(!eosQueued){
                int index=n.codec.dequeueInputBuffer(POLL_US);deadline.check();
                if(index>=0){
                    if(input<CodecDoctorAvcFixture.FRAME_COUNT){
                        byte[] au=CodecDoctorAvcFixture.accessUnit(input);
                        ByteBuffer buffer=n.codec.getInputBuffer(index);deadline.check();
                        if(au==null||buffer==null)throw new Halt(Status.MISMATCH_OR_ERROR);
                        buffer.clear();if(buffer.remaining()<au.length)throw new Halt(Status.MISMATCH_OR_ERROR);
                        buffer.put(au);deadline.check();
                        n.codec.queueInputBuffer(index,0,au.length,CodecDoctorAvcFixture.ptsUs(input),0);deadline.check();
                        if(!ledger.queue(input++))throw new Halt(Status.MISMATCH_OR_ERROR);
                    } else {
                        n.codec.queueInputBuffer(index,0,0,(CodecDoctorAvcFixture.FRAME_COUNT+1L)*CodecDoctorAvcFixture.PTS_STEP_US,
                                MediaCodec.BUFFER_FLAG_END_OF_STREAM);deadline.check();
                        if(!ledger.queueEos())throw new Halt(Status.MISMATCH_OR_ERROR);
                        eosQueued=true;
                    }
                }else if(index!=MediaCodec.INFO_TRY_AGAIN_LATER)throw new Halt(Status.MISMATCH_OR_ERROR);
            }
            int index=n.codec.dequeueOutputBuffer(info,POLL_US);deadline.check();
            if(index==MediaCodec.INFO_TRY_AGAIN_LATER||index==MediaCodec.INFO_OUTPUT_FORMAT_CHANGED
                    ||index==MediaCodec.INFO_OUTPUT_BUFFERS_CHANGED)continue;
            if(index<0||info.size<0||info.offset<0||(info.flags&~(MediaCodec.BUFFER_FLAG_KEY_FRAME
                    |MediaCodec.BUFFER_FLAG_CODEC_CONFIG|MediaCodec.BUFFER_FLAG_END_OF_STREAM))!=0)
                throw new Halt(Status.MISMATCH_OR_ERROR);
            boolean config=(info.flags&MediaCodec.BUFFER_FLAG_CODEC_CONFIG)!=0;
            boolean eos=(info.flags&MediaCodec.BUFFER_FLAG_END_OF_STREAM)!=0;
            boolean data=info.size>0&&!config;
            if(!ledger.output(info.presentationTimeUs,data,config,eos))throw new Halt(Status.MISMATCH_OR_ERROR);
            if(data){
                CodecDoctorReadback.Evidence metadata;
                try {metadata=metadata(n.codec.getOutputFormat(index));}
                catch(RuntimeException unavailable){metadata=CodecDoctorReadback.Evidence.UNKNOWN;}
                deadline.check();
                // API23+ default Surface timestamp is PTS in nanoseconds. Set it
                // explicitly as well; ImageReader is not a timed View surface.
                n.codec.releaseOutputBuffer(index,info.presentationTimeUs*1000L);deadline.check();
                awaitImage(n,ledger,metadata,deadline);
            } else {n.codec.releaseOutputBuffer(index,false);deadline.check();}
            eosSeen=eos;
        }
        // EOS + complete unique frames; also reject any queued extra image, rather
        // than acquireLatestImage which would silently drop duplicates.
        long quietStart=deadline.check();
        while(deadline.check()-quietStart<QUIET_MS){
            Image extra=n.reader.acquireNextImage();
            if(extra!=null){try{deadline.check();throw new Halt(Status.MISMATCH_OR_ERROR);}finally{n.closeImage(extra);}}
            deadline.check();Thread.sleep(2);
        }
    }
    private static void awaitImage(Native n,CodecDoctorReadback.Ledger ledger,CodecDoctorReadback.Evidence metadata,Deadline deadline)
            throws Halt,InterruptedException {
        for(;;){
            deadline.check();Image image=n.reader.acquireNextImage();
            if(image==null){deadline.check();Thread.sleep(2);continue;}
            try {
                deadline.check();
                if(image.getFormat()!=ImageFormat.YUV_420_888)throw new Halt(Status.MISMATCH_OR_ERROR);
                Rect crop=image.getCropRect();Image.Plane[] input=image.getPlanes();
                if(crop==null||input==null||input.length!=3)throw new Halt(Status.MISMATCH_OR_ERROR);
                CodecDoctorReadback.Plane[] planes=new CodecDoctorReadback.Plane[3];
                for(int p=0;p<3;p++){
                    Image.Plane plane=input[p];if(plane==null)throw new Halt(Status.MISMATCH_OR_ERROR);
                    planes[p]=new CodecDoctorReadback.Plane(plane.getBuffer(),plane.getRowStride(),plane.getPixelStride());
                }
                byte[] sample=CodecDoctorReadback.centers(image.getWidth(),image.getHeight(),crop.left,crop.top,crop.right,crop.bottom,planes);
                deadline.check();
                if(!ledger.image(image.getTimestamp(),sample,metadata))throw new Halt(Status.MISMATCH_OR_ERROR);
            } finally {n.closeImage(image);}
            deadline.check();return;
        }
    }
    private static Integer integer(MediaFormat format,String key){
        try{return format.containsKey(key)?format.getInteger(key):null;}
        catch(RuntimeException unavailable){return null;}
    }
    private static CodecDoctorReadback.Evidence metadata(MediaFormat format){
        if(format==null)return CodecDoctorReadback.Evidence.UNKNOWN;
        boolean cropPresent=true;
        try{cropPresent=format.containsKey("crop-left")||format.containsKey("crop-top")
                ||format.containsKey("crop-right")||format.containsKey("crop-bottom");}
        catch(RuntimeException unavailable){/* unknown crop presence must not count as absent */}
        CodecDoctorReadback.Evidence evidence=CodecDoctorReadback.outputGeometry(integer(format,MediaFormat.KEY_WIDTH),
                integer(format,MediaFormat.KEY_HEIGHT),cropPresent,integer(format,"crop-left"),integer(format,"crop-top"),
                integer(format,"crop-right"),integer(format,"crop-bottom"));
        String[] keys={MediaFormat.KEY_COLOR_RANGE,MediaFormat.KEY_COLOR_STANDARD,MediaFormat.KEY_COLOR_TRANSFER};
        int[] expected={MediaFormat.COLOR_RANGE_LIMITED,MediaFormat.COLOR_STANDARD_BT709,MediaFormat.COLOR_TRANSFER_SDR_VIDEO};
        for(int i=0;i<keys.length;i++)evidence=CodecDoctorReadback.combine(evidence,
                CodecDoctorReadback.color(integer(format,keys[i]),expected[i]));
        for(String key:new String[]{MediaFormat.KEY_HDR_STATIC_INFO,MediaFormat.KEY_HDR10_PLUS_INFO}){
            try {
                if(format.containsKey(key)){
                    ByteBuffer value=format.getByteBuffer(key);
                    if(value==null)evidence=CodecDoctorReadback.combine(evidence,CodecDoctorReadback.Evidence.UNKNOWN);
                    else if(value.limit()>0)return CodecDoctorReadback.Evidence.MISMATCH;
                }
            }catch(RuntimeException unavailable){evidence=CodecDoctorReadback.combine(evidence,CodecDoctorReadback.Evidence.UNKNOWN);}
        }
        return evidence;
    }
}
