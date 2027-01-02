package com.vrfusion.tracker;

public final class OpticsRecipeSessionTest {
    private static void check(boolean value){if(!value)throw new AssertionError("portable optics Android review");}
    private static FullPanelAlignmentSession.Scope scope(Object s,Object h,int w,float scale){return new FullPanelAlignmentSession.Scope(s,h,w,1080,0,0,2160,1080,scale,0,20,12,0);}
    public static void main(String[] args){
        String raw="VRFUSION-OPTICS-1:640,88,105,-20,8,12,110";
        PortableOpticsRecipe.Local parsed=PortableOpticsRecipe.parse(raw);check(parsed!=null&&parsed.same(new PortableOpticsRecipe.Local(105,-20,8,110)));
        check(PortableOpticsRecipe.parse("VRFUSION-OPTICS-1:800,150,50,-400,200,-100,160")!=null);
        for(String bad:new String[]{"VRFUSION-OPTICS-1:0640,88,105,-20,8,12,110","VRFUSION-OPTICS-1:640,88,105,-0,8,12,110","VRFUSION-OPTICS-1:801,88,105,-20,8,12,110","VRFUSION-OPTICS-1:640,151,105,-20,8,12,110","VRFUSION-OPTICS-1:640,88,105,-20,8,101,110","VRFUSION-OPTICS-1:640,88,105,-20,8,12,161","VRFUSION-OPTICS-1:640,88,105,-20,8,12,110,1",raw+"\n"," "+raw,raw.replace("110","１１０"),"VRFUSION-OPTICS-2:640,88,105,-20,8,12,110"})check(PortableOpticsRecipe.parse(bad)==null);
        Object owner=new Object(),s=new Object(),h=new Object();FullPanelAlignmentSession.Scope a=scope(s,h,2160,1f);
        String local=PortableOpticsRecipe.encodeLocal(new PortableOpticsRecipe.Local(120,25,4,125));
        check("VRFUSION-DISPLAY-1:120,25,4,125".equals(local));
        check(PortableOpticsRecipe.parse(local).same(new PortableOpticsRecipe.Local(120,25,4,125)));
        check(PortableOpticsRecipe.encodeLocal(new PortableOpticsRecipe.Local(151,0,20,100))==null);
        for(String bad:new String[]{"VRFUSION-DISPLAY-1:120,25,4,125,1","VRFUSION-DISPLAY-1:120,25,4","VRFUSION-DISPLAY-1:120,025,4,125","VRFUSION-DISPLAY-1:120,-0,4,125","VRFUSION-DISPLAY-1:151,25,4,125","VRFUSION-DISPLAY-1:120,401,4,125","VRFUSION-DISPLAY-1:120,25,201,125","VRFUSION-DISPLAY-1:120,25,4,161",local+"\n"})check(PortableOpticsRecipe.parse(bad)==null);
        PortableOpticsRecipe.Local base=new PortableOpticsRecipe.Local(100,0,20,100);
        OpticsRecipeSession p=new OpticsRecipeSession();check(p.open(owner,a,base,false,0)==null);
        OpticsRecipeSession.Ticket t=p.open(owner,a,base,true,10);check(t!=null&&p.open(owner,a,base,true,11)==null);
        OpticsRecipeSession.Review r=p.prepare(t,owner,a,base,true,11,raw);check(r!=null);p.edited(t);check(p.consume(r,owner,a,base,true,12)==null);
        r=p.prepare(t,owner,a,base,true,13,raw);check(r!=null&&p.consume(r,owner,a,base,true,14).same(parsed));check(p.consume(r,owner,a,base,true,15)==null);
        t=p.open(owner,a,base,true,16);r=p.prepare(t,owner,a,base,true,17,raw);check(p.consume(r,owner,a,new PortableOpticsRecipe.Local(100,1,20,100),true,18)==null);
        t=p.open(owner,a,base,true,19);r=p.prepare(t,owner,a,base,true,20,raw);check(p.consume(r,owner,scope(new Object(),h,2160,1f),base,true,21)==null);
        t=p.open(owner,a,base,true,22);r=p.prepare(t,owner,a,base,true,23,raw);check(p.consume(r,new Object(),a,base,true,24)==null);
        t=p.open(owner,a,base,true,25);r=p.prepare(t,owner,a,base,true,26,raw);check(p.consume(r,owner,a,base,true,30025)==null);
        t=p.open(owner,a,base,true,30026);r=p.prepare(t,owner,a,base,true,30027,raw);check(p.consume(r,owner,a,base,false,30028)==null);
        t=p.open(owner,a,base,true,30029);r=p.prepare(t,owner,a,base,true,30030,raw);check(p.consume(r,owner,a,base,true,30028)==null);
        t=p.open(owner,a,base,true,30031);p.close(t);OpticsRecipeSession.Ticket newer=p.open(owner,a,base,true,30032);p.close(t);
        check(newer!=null&&p.current(newer,owner,a,base,true,30033));
        r=p.prepare(newer,owner,a,base,true,30034,raw);check(r!=null);
        check(p.prepare(newer,owner,a,base,true,30035,"bad")==null&&p.current(newer,owner,a,base,true,30036));
        check(p.consume(r,owner,a,base,true,30037)==null); // malformed retry revokes old Apply
        r=p.prepare(newer,owner,a,base,true,30038,local);check(r!=null);
        check(p.consume(r,owner,a,base,true,60032)==null); // correction never extends original 30s
        t=p.open(owner,a,base,true,60033);check(t!=null);
        check(p.prepare(t,owner,a,base,true,60034,"bad")==null);
        r=p.prepare(t,owner,a,base,true,60035,local);check(r!=null);
        check(p.consume(r,owner,a,base,true,60036).same(PortableOpticsRecipe.parse(local)));
        check(!OpticsRecipeSession.allowedEdit("bad!",0,4,local,0,local.length()));
        check(local.equals(OpticsRecipeSession.rejectedReplacement(local,0,local.length()).toString()));
        check(local.substring(2,7).contentEquals(OpticsRecipeSession.rejectedReplacement(local,2,7)));
        check(OpticsRecipeSession.allowedEdit(raw,0,raw.length(),local,0,local.length()));
        check(OpticsRecipeSession.allowedEdit("",0,0,local,0,local.length()));
        check(!OpticsRecipeSession.allowedEdit(new String(new char[97]).replace('\0','A'),0,97,local,0,local.length()));
        t=p.open(owner,a,base,true,60037);r=p.prepare(t,owner,a,base,true,60038,local);
        check(r!=null&&p.consume(r,owner,a,base,true,60039).same(PortableOpticsRecipe.parse(local)));
        System.out.println("OPTICS_RECIPE_ANDROID_PASS");
    }
}
