package com.vrfusion.tracker;

import java.io.IOException;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

public final class H2DecodePumpTest {
    private static final H2DecoderAck.Scope S=new H2DecoderAck.Scope(1,2,-3,4,1,1600,800,60000);
    private static final H2DecoderAck.Output GOOD=new H2DecoderAck.Output(1600,800,0,0,0,0,0);
    private static void check(boolean b){if(!b)throw new AssertionError("H2 pump");}
    private static final class Wire implements H2DecodePump.Channel {
        int frames=2,submitted,configured;boolean live=true,wrongOffer;
        final Map<Long,Long> pending=new HashMap<>();final List<Long> visible=new ArrayList<>();
        public boolean current(){return live;}
        public H2Wire.Record readControl(){return new H2Wire.Record(H2Wire.Kind.OFFER,wrongOffer?new H2DecoderAck.Scope(2,2,-3,4,1,1600,800,60000):S,0,0,null);}
        public void writeControl(H2Wire.Record r){check(r.decoder==7&&r.scope.matches(S));if(r.kind==H2Wire.Kind.CONFIGURED)configured++;else{check(configured==1&&r.kind==H2Wire.Kind.VISIBLE&&r.output.matches(S));visible.add(r.ordinal);}}
        public boolean readAu(H2AuFrame.Submit submit)throws IOException{
            if(submitted==frames)throw new IOException("fixture EOF");
            check(configured==1);long ordinal=++submitted;long pts=submit.complete(ordinal,new byte[]{1,2},2,ordinal==1);
            if(pts<=0)return false;check(pending.put(pts,ordinal)==null);return true;
        }
        public long released(long pts,boolean rendered){Long n=pending.remove(pts);check(n!=null);return rendered?n:0;}
    }
    private static final class Codec implements H2DecodePump.Port {
        final Wire wire;final ArrayDeque<H2DecodePump.Output> outputs=new ArrayDeque<>();final List<Boolean> releases=new ArrayList<>();
        int input,closed,opened;String mode="ok"; long previous,elapsed;
        Codec(Wire wire){this.wire=wire;}
        public boolean submit(byte[] data,int length,long pts,boolean startup){
            input++;check(length==2&&pts>0&&startup==(input==1));
            if("inputfail".equals(mode))return false;
            if("silent".equals(mode))return true;
            if(("reorder".equals(mode)&&input==1)||(("burst".equals(mode)||"burst-reverse".equals(mode))&&input==2)){previous=pts;return true;}
            H2DecoderAck.Output g="crop".equals(mode)?new H2DecoderAck.Output(1600,800,7,0,0,1599,799):GOOD;
            long outPts="unknown".equals(mode)?pts+99:pts;
            if("burst".equals(mode)&&input==3)outputs.add(new H2DecodePump.Output(99,previous,true,false,g));
            outputs.add(new H2DecodePump.Output(input,outPts,true,false,g));
            if("burst-reverse".equals(mode)&&input==3)outputs.add(new H2DecodePump.Output(99,previous,true,false,g));
            if("expired".equals(mode)&&input==2)elapsed+=100_000L;
            if("duplicate".equals(mode))outputs.add(new H2DecodePump.Output(input+100,outPts,true,false,g));
            if("reorder".equals(mode)&&input==2)outputs.add(new H2DecodePump.Output(99,previous,true,false,g));
            if("config".equals(mode))outputs.add(new H2DecodePump.Output(100+input,0,false,false,null));
            return true;
        }
        public H2DecodePump.Output poll(long wait){if("revoked".equals(mode)&&!outputs.isEmpty())wire.live=false;return outputs.poll();}
        public void release(int id,boolean render){releases.add(render);if("releasefail".equals(mode))throw new IllegalStateException("fixture release failure");}
        public void close(){closed++;}
    }
    private static void run(Wire w,Codec c){
        final long[] time={1_000_000L};
        try{new H2DecodePump(w,S,7,()->w.live,()->++time[0]+c.elapsed).run(s->{check(s.matches(S));c.opened++;return c;});throw new AssertionError("expected terminal outcome");}
        catch(IOException|IllegalStateException expected){}catch(Exception failure){throw new AssertionError(failure);}
    }
    public static void main(String[] args){
        Wire w=new Wire();Codec c=new Codec(w);run(w,c);check(w.visible.equals(java.util.Arrays.asList(1L,2L))&&c.closed==1&&c.releases.equals(java.util.Arrays.asList(true,true)));
        w=new Wire();c=new Codec(w);c.mode="unknown";run(w,c);check(w.visible.isEmpty()&&c.releases.equals(java.util.Arrays.asList(false))&&c.closed==1);
        w=new Wire();c=new Codec(w);c.mode="crop";run(w,c);check(w.visible.isEmpty()&&c.releases.equals(java.util.Arrays.asList(false)));
        w=new Wire();c=new Codec(w);c.mode="duplicate";run(w,c);check(w.visible.equals(java.util.Arrays.asList(1L))&&c.releases.equals(java.util.Arrays.asList(true,false)));
        w=new Wire();c=new Codec(w);c.mode="reorder";run(w,c);check(w.visible.equals(java.util.Arrays.asList(2L))&&c.releases.equals(java.util.Arrays.asList(true,false)));
        w=new Wire();c=new Codec(w);c.mode="config";run(w,c);check(w.visible.size()==2&&c.releases.equals(java.util.Arrays.asList(true,false,false,true)));
        w=new Wire();c=new Codec(w);c.mode="revoked";run(w,c);check(w.visible.isEmpty()&&c.releases.equals(java.util.Arrays.asList(false))&&c.closed==1);
        w=new Wire();c=new Codec(w);c.mode="releasefail";run(w,c);check(w.visible.isEmpty()&&c.closed==1);
        w=new Wire();c=new Codec(w);c.mode="inputfail";run(w,c);check(w.visible.isEmpty()&&c.releases.isEmpty()&&c.closed==1);
        w=new Wire();w.frames=9;c=new Codec(w);c.mode="silent";run(w,c);check(w.submitted==8&&w.visible.isEmpty()&&c.closed==1);
        w=new Wire();w.wrongOffer=true;c=new Codec(w);run(w,c);check(c.opened==0&&w.configured==0);
        w=new Wire();w.frames=3;c=new Codec(w);c.mode="burst";run(w,c);
        check(w.visible.equals(java.util.Arrays.asList(1L,3L))&&c.releases.equals(java.util.Arrays.asList(true,false,true))&&w.pending.isEmpty());
        w=new Wire();w.frames=3;c=new Codec(w);c.mode="burst-reverse";run(w,c);
        check(w.visible.equals(java.util.Arrays.asList(1L,3L))&&c.releases.equals(java.util.Arrays.asList(true,false,true))&&w.pending.isEmpty());
        w=new Wire();w.frames=3;c=new Codec(w);c.mode="expired";run(w,c);
        check(w.visible.equals(java.util.Arrays.asList(1L,3L))&&c.releases.equals(java.util.Arrays.asList(true,false,true))&&w.pending.isEmpty());
        System.out.println("H2 decode pump: 14 output/owner/startup/coalescing/age cases PASS");
    }
}
