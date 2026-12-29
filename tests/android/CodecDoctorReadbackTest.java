package com.vrfusion.tracker;

import java.nio.ByteBuffer;
import java.util.Arrays;

public final class CodecDoctorReadbackTest {
    private static void require(boolean value,String what){if(!value)throw new AssertionError(what);}
    private static CodecDoctorReadback.Plane plane(int row,int pixel,int offset,int width,int height){
        int capacity=offset+(height-1)*row+(width-1)*pixel+1;
        ByteBuffer b=ByteBuffer.allocate(capacity+7);b.position(offset);b.limit(capacity);
        return new CodecDoctorReadback.Plane(b,row,pixel);
    }
    private static CodecDoctorReadback.Plane[] samplePlanes(int left,int top,int width,int height,int frame,boolean interleaved){
        int chroma=interleaved?2:1;
        CodecDoctorReadback.Plane[] p={plane(width+7,1,3,width,height),plane(width/2*chroma+5,chroma,5,width/2,height/2),
                plane(width/2*chroma+5,chroma,7,width/2,height/2)};
        for(int i=0;i<CodecDoctorAvcFixture.SAMPLES_PER_FRAME;i++){
            int k=CodecDoctorAvcFixture.samplePlane(i),d=k==0?1:2;
            CodecDoctorReadback.Plane x=p[k];
            int pos=x.buffer.position()+(top/d+CodecDoctorAvcFixture.sampleY(i))*x.rowStride
                    +(left/d+CodecDoctorAvcFixture.sampleX(i))*x.pixelStride;
            x.buffer.put(pos,(byte)CodecDoctorAvcFixture.expectedSample(frame,i));
        }
        return p;
    }
    private static CodecDoctorReadback.Ledger queued(){
        CodecDoctorReadback.Ledger l=new CodecDoctorReadback.Ledger();
        for(int i=0;i<5;i++)require(l.queue(i),"ordered AU");require(l.queueEos(),"EOS input");return l;
    }
    private static void frame(CodecDoctorReadback.Ledger l,int id,boolean eos,CodecDoctorReadback.Evidence e){
        long pts=CodecDoctorAvcFixture.ptsUs(id);
        require(l.output(pts,true,false,eos),"exact output");
        require(l.image(pts*1000,CodecDoctorAvcFixture.expectedCenters(id),e),"independent centers");
    }
    public static void main(String[] args){
        require(CodecDoctorAvcFixture.verified(),"pinned fixture");
        for(boolean interleaved:new boolean[]{false,true})for(int frame=0;frame<5;frame++){
            CodecDoctorReadback.Plane[] p=samplePlanes(8,4,144,72,frame,interleaved);
            require(Arrays.equals(CodecDoctorReadback.centers(144,72,8,4,136,68,p),CodecDoctorAvcFixture.expectedCenters(frame)),"offset crop/stride/position");
            require(p[0].buffer.position()==3&&p[1].buffer.position()==5&&p[2].buffer.position()==7,"position unchanged");
            require(CodecDoctorReadback.centers(144,72,7,4,135,68,p)==null,"odd crop");
            require(CodecDoctorReadback.centers(144,72,8,4,137,68,p)==null,"incorrect crop dimensions");
            CodecDoctorReadback.Plane save=p[0];p[0]=new CodecDoctorReadback.Plane(save.buffer,40,1);
            require(CodecDoctorReadback.centers(144,72,8,4,136,68,p)==null,"would cross row");p[0]=save;
            save=p[1];p[1]=new CodecDoctorReadback.Plane(save.buffer,save.rowStride+1,save.pixelStride);
            require(CodecDoctorReadback.centers(144,72,8,4,136,68,p)==null,"unequal chroma row");p[1]=save;
            save=p[2];p[2]=new CodecDoctorReadback.Plane(save.buffer,save.rowStride,0);
            require(CodecDoctorReadback.centers(144,72,8,4,136,68,p)==null,"zero stride");p[2]=save;
            save.buffer.limit(save.buffer.position()+1);
            require(CodecDoctorReadback.centers(144,72,8,4,136,68,p)==null,"truncated plane");
        }
        CodecDoctorReadback.Plane[] full=samplePlanes(0,0,128,64,0,true);
        require(Arrays.equals(CodecDoctorReadback.centers(128,64,0,0,128,64,full),CodecDoctorAvcFixture.expectedCenters(0)),"full crop no trailing padding");
        full[0]=new CodecDoctorReadback.Plane(full[0].buffer,Integer.MAX_VALUE,1);
        require(CodecDoctorReadback.centers(128,64,0,0,128,64,full)==null,"long overflow/bounds");
        require(CodecDoctorReadback.outputGeometry(128,64,false,null,null,null,null)==CodecDoctorReadback.Evidence.MATCH,"uncropped format geometry");
        require(CodecDoctorReadback.outputGeometry(144,72,true,8,4,135,67)==CodecDoctorReadback.Evidence.MATCH,"inclusive format crop");
        require(CodecDoctorReadback.outputGeometry(144,72,true,8,4,136,68)==CodecDoctorReadback.Evidence.MISMATCH,"right/bottom inclusive");
        require(CodecDoctorReadback.outputGeometry(144,72,true,8,null,135,67)==CodecDoctorReadback.Evidence.UNKNOWN,"partial crop unknown");
        require(CodecDoctorReadback.outputGeometry(128,64,true,null,null,null,null)==CodecDoctorReadback.Evidence.UNKNOWN,"unreadable crop not absent");
        require(CodecDoctorReadback.color(null,2)==CodecDoctorReadback.Evidence.UNKNOWN&&CodecDoctorReadback.color(0,2)==CodecDoctorReadback.Evidence.UNKNOWN,"missing/unspecified color");
        require(CodecDoctorReadback.color(1,2)==CodecDoctorReadback.Evidence.MISMATCH&&CodecDoctorReadback.color(2,2)==CodecDoctorReadback.Evidence.MATCH,"exact actual color");
        require(CodecDoctorReadback.combine(CodecDoctorReadback.Evidence.UNKNOWN,CodecDoctorReadback.Evidence.MISMATCH)==CodecDoctorReadback.Evidence.MISMATCH,"known contradiction priority");
        CodecDoctorReadback.Evidence ok=CodecDoctorReadback.Evidence.MATCH;
        CodecDoctorReadback.Ledger l=queued();require(l.output(0,false,true,false),"config ignored");
        for(int i:new int[]{2,0,1,4,3})frame(l,i,false,ok);
        require(l.output(0,false,false,true)&&l.passed()&&l.matchedFrames()==5,"unique exact reordered PTS + empty EOS");
        require(!l.output(0,false,false,true)&&!l.passed(),"duplicate EOS invalidates");
        l=queued();for(int i=0;i<5;i++)frame(l,i,i==4,ok);require(l.passed(),"attached EOS");
        l=queued();for(int i=0;i<5;i++)frame(l,i,i==4,i==2?CodecDoctorReadback.Evidence.UNKNOWN:ok);
        require(l.complete()&&!l.passed()&&l.matchedFrames()==4,"missing output metadata never PASS");
        l=queued();require(l.output(100000,true,false,false),"output");require(!l.image(100000000,CodecDoctorAvcFixture.expectedCenters(0),CodecDoctorReadback.Evidence.MISMATCH),"contradictory metadata");
        l=queued();frame(l,0,false,ok);require(!l.output(100000,true,false,false),"duplicate data output");
        l=queued();require(!l.output(12345,true,false,false),"unknown PTS");
        l=queued();require(!l.output(0,false,false,true),"early EOS");
        l=queued();require(!l.image(100000000,CodecDoctorAvcFixture.expectedCenters(0),ok),"unexpected image");
        l=queued();require(l.output(100000,true,false,false),"pending image");require(!l.image(100000001,CodecDoctorAvcFixture.expectedCenters(0),ok),"timestamp mismatch no tolerance");
        l=queued();require(l.output(100000,true,false,false),"pending image");byte[] wrong=CodecDoctorAvcFixture.expectedCenters(0);wrong[0]+=6;
        require(!l.image(100000000,wrong,ok),"pixel mismatch");
        l=queued();require(l.output(100000,true,false,false),"pending image");byte[] tolerated=CodecDoctorAvcFixture.expectedCenters(0);tolerated[0]+=5;
        require(l.image(100000000,tolerated,ok),"exact tolerance boundary");
        l=new CodecDoctorReadback.Ledger();require(l.queue(0)&&!l.queue(0),"duplicate AU");
        l=new CodecDoctorReadback.Ledger();require(l.queue(0)&&!l.output(200000,true,false,false),"unqueued PTS");
        l=queued();for(int i=0;i<8;i++)require(l.output(0,false,true,false),"bounded config");require(!l.output(0,false,true,false),"config flood rejected");
        System.out.println("CODEC_DOCTOR_READBACK_PASS");
    }
}
