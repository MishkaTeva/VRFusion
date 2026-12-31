package com.vrfusion.tracker;

public final class DisplayRecipeRollbackTest {
    private static void check(boolean condition){if(!condition)throw new AssertionError("display recipe undo");}
    private static FullPanelAlignmentSession.Scope scope(Object surface,Object holder,int width,float scale){
        return new FullPanelAlignmentSession.Scope(surface,holder,width,1080,0,0,2160,1080,scale,25,4,0,0);
    }
    public static void main(String[] args){
        Object owner=new Object(),surface=new Object(),holder=new Object();
        FullPanelAlignmentSession.Scope a=scope(surface,holder,2160,1.2f);
        DisplayRecipeRollback.State before=new DisplayRecipeRollback.State(1.0123f,-19,8,1.071f);
        DisplayRecipeRollback.State applied=new DisplayRecipeRollback.State(1.2f,25,4,1.25f);
        DisplayRecipeRollback p=new DisplayRecipeRollback();
        check(p.arm(owner,a,before,applied,true,100));
        check(p.current(owner,a,applied,true,101));
        DisplayRecipeRollback.State old=p.consume(owner,a,applied,true,102);
        check(old.same(before)&&Float.floatToIntBits(old.scale)==Float.floatToIntBits(1.0123f));
        check(p.consume(owner,a,applied,true,103)==null);
        check(!p.arm(owner,a,applied,applied,true,104));
        check(!p.arm(owner,scope(surface,holder,2160,1.3f),before,applied,true,104));
        check(!p.arm(owner,a,new DisplayRecipeRollback.State(Float.NaN,0,4,1),applied,true,105));
        check(p.arm(owner,a,before,applied,true,106));
        check(!p.current(owner,a,new DisplayRecipeRollback.State(1.20001f,25,4,1.25f),true,107));
        check(p.consume(owner,a,applied,true,108)==null);
        check(p.arm(owner,a,before,applied,true,109));check(!p.current(new Object(),a,applied,true,110));
        check(p.arm(owner,a,before,applied,true,111));check(!p.current(owner,scope(new Object(),holder,2160,1.2f),applied,true,112));
        check(p.arm(owner,a,before,applied,true,113));check(!p.current(owner,scope(surface,holder,2000,1.2f),applied,true,114));
        check(p.arm(owner,a,before,applied,true,115));check(!p.current(owner,a,applied,false,116));
        check(p.arm(owner,a,before,applied,true,117));check(p.consume(owner,a,applied,true,60117)==null);
        check(p.arm(owner,a,before,applied,true,60118));check(p.current(owner,a,applied,true,60119));
        check(!p.current(owner,a,applied,true,60118));
        check(p.arm(owner,a,before,applied,true,60120));p.clear();check(p.consume(owner,a,applied,true,60121)==null);
        System.out.println("DISPLAY_RECIPE_ROLLBACK_PASS");
    }
}
