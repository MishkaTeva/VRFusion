package com.vrfusion.tracker;

public final class RotationSourceStatusTest {
    static void check(boolean value,String what){if(!value)throw new AssertionError(what);}
    private static void coherentMotionSamples(){
        RotationSourceStatus status=new RotationSourceStatus();
        RotationSourceStatus.Source game=RotationSourceStatus.Source.GAME,fused=RotationSourceStatus.Source.FUSED;
        long at=10_000_000_000L;
        status.start(1);check(status.motionAt(at)==null,"no pose on registration");
        float[] q={1,0,0,0};
        check(status.acceptPose(1,game,at,at,q),"accepted current q");
        RotationSourceStatus.MotionSample first=status.motionAt(at);
        check(first!=null&&first.source==game&&first.timestamp==at&&first.w==1.0&&first.x==0.0,"coherent receipt");
        q[0]=0;q[1]=1;
        check(!status.acceptPose(1,fused,at,at+1,q),"duplicate may not replace q or source");
        RotationSourceStatus.MotionSample duplicate=status.motionAt(at+1);
        check(duplicate!=null&&duplicate.epoch==first.epoch&&duplicate.timestamp==first.timestamp&&duplicate.w==1.0&&duplicate.x==0.0,"copy not mutable current pose");
        check(status.acceptPose(1,game,at+2,at+2,q)&&status.motionAt(at+2).x==1.0,"new accepted q");
        check(status.acceptPose(1,game,at+3,at+3,new float[]{Float.NaN,0,0,0}),"source report remains independent");
        check(status.currentAt(at+3)==game&&status.motionAt(at+3)==null,"invalid q never measured");
        check(status.accept(1,game,at+4,at+4)&&status.motionAt(at+4)==null,"source-only callback cannot borrow q");
        check(status.acceptPose(1,game,at+5,at+5,q),"fresh q after invalid");
        check(status.motionAt(at+5+RotationSourceStatus.FRESH_NS)==null,"motion snapshot strict source freshness");
        check(status.motionAt(at+6)==null,"backwards query cannot resurrect");
        long later=at+5+RotationSourceStatus.FRESH_NS+1;
        check(status.acceptPose(1,game,later,later,q)&&status.motionAt(later)!=null,"new valid callback recovers");
        status.stop();check(status.motionAt(later)==null,"stop clears motion");
        status.start(1);check(status.acceptPose(1,game,later+1,later+1,q),"new lifetime despite repeated number");
        check(status.motionAt(later+1).epoch!=first.epoch,"opaque epoch rotated");
        status.start(2);check(!status.acceptPose(1,game,later+2,later+2,q)&&status.motionAt(later+2)==null,"old generation denied");
        check(status.acceptPose(2,game,later+2,later+2,new float[]{2,0,0,0})&&status.motionAt(later+2)==null,"nonunit q rejected");
    }
    public static void main(String[] args){
        coherentMotionSamples();
        RotationSourceStatus status=new RotationSourceStatus();
        RotationSourceStatus.Source game=RotationSourceStatus.Source.GAME;
        RotationSourceStatus.Source fused=RotationSourceStatus.Source.FUSED;
        RotationSourceStatus.Source unknown=RotationSourceStatus.Source.UNKNOWN;
        long base=10_000_000_000L;
        check(status.currentAt(base)==unknown&&!status.accept(1,game,base,base),"before start unknown");
        status.start(1);check(status.currentAt(base)==unknown,"registration is not evidence");
        check(!status.accept(1,unknown,base,base)&&!status.accept(1,null,base,base),"unknown type denied");
        check(!status.accept(1,game,0,base)&&!status.accept(1,game,base+1,base),"zero and future denied");
        check(!status.accept(1,game,base-KvriPacket.ROTATION_MAX_AGE_NS,base),"exact live rotation deadline denied");
        check(status.accept(1,game,base,base)&&status.currentAt(base)==game,"actual game accepted");
        check(!status.accept(1,fused,base,base+1)&&!status.accept(1,fused,base-1,base+2),"duplicate or older never refresh/switch");
        check(!status.accept(2,fused,base+1,base+1)&&status.currentAt(base+2)==game,"unrelated generation denied");
        check(status.currentAt(base+RotationSourceStatus.FRESH_NS-1)==game&&status.currentAt(base+RotationSourceStatus.FRESH_NS)==unknown,"strict freshness boundary");
        check(status.currentAt(base+1)==unknown&&!status.accept(1,fused,base+3,base+3),"regressed clock cannot resurrect or publish");
        long fresh=base+RotationSourceStatus.FRESH_NS+1;
        check(status.currentAt(fresh)==unknown&&status.accept(1,fused,fresh,fresh)&&status.currentAt(fresh)==fused,"new monotonic fused callback accepted after recovery");
        status.stop();check(status.currentAt(fresh)==unknown&&!status.accept(1,game,fresh+1,fresh+1),"retire clears");
        status.start(2);check(status.currentAt(fresh+1)==unknown&&!status.accept(1,game,fresh+2,fresh+2),"late retired epoch denied after re-registration");
        check(status.accept(2,game,fresh+2,fresh+2)&&status.currentAt(fresh+2)==game,"new current callback accepted");
        status.start(-1);check(status.currentAt(fresh+3)==unknown&&!status.accept(-1,fused,fresh+3,fresh+3),"invalid epoch fail closed");
        System.out.println("ROTATION_SOURCE_STATUS_PASS");
    }
}
