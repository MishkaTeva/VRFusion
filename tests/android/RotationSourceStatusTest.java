package com.vrfusion.tracker;

public final class RotationSourceStatusTest {
    static void check(boolean value,String what){if(!value)throw new AssertionError(what);}
    public static void main(String[] args){
        RotationSourceStatus status=new RotationSourceStatus();
        RotationSourceStatus.Source game=RotationSourceStatus.Source.GAME;
        RotationSourceStatus.Source fused=RotationSourceStatus.Source.FUSED;
        RotationSourceStatus.Source unknown=RotationSourceStatus.Source.UNKNOWN;
        long base=10_000_000_000L;
        check(status.currentAt(base)==unknown&&!status.accept(1,game,base,base),"before start unknown");
        status.start(1);check(status.currentAt(base)==unknown,"registration is not evidence");
        check(!status.accept(1,unknown,base,base)&&!status.accept(1,null,base,base),"unknown type denied");
        check(!status.accept(1,game,0,base)&&!status.accept(1,game,base+1,base),"zero and future denied");
        check(!status.accept(1,game,base-RotationSourceStatus.FRESH_NS,base),"exact stale sample denied");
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
