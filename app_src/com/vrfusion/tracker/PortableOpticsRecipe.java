package com.vrfusion.tracker;

/** Anonymous PC or Android optics recipe, versioned and canonically bounded. Only the four
 * Android-local display fields can be applied; PC IPD/neck/shift are ignored. */
final class PortableOpticsRecipe {
    static final int MAX_BYTES=96;
    static final String PREFIX="VRFUSION-OPTICS-1:";
    static final String LOCAL_PREFIX="VRFUSION-DISPLAY-1:";
    static final class Local {
        final int scale,vertical,divider,hud;
        Local(int scale,int vertical,int divider,int hud){this.scale=scale;this.vertical=vertical;this.divider=divider;this.hud=hud;}
        boolean valid(){return range(scale,50,150)&&range(vertical,-400,400)&&range(divider,0,200)&&range(hud,50,160);}
        boolean same(Local b){return b!=null&&scale==b.scale&&vertical==b.vertical&&divider==b.divider&&hud==b.hud;}
    }
    private static boolean range(int x,int lo,int hi){return x>=lo&&x<=hi;}
    static boolean allowedChar(char c){return c>='0'&&c<='9'||c>='A'&&c<='Z'||c>='a'&&c<='z'||c=='-'||c==','||c==':';}
    static String encodeLocal(Local local){
        if(local==null||!local.valid())return null;
        return LOCAL_PREFIX+local.scale+","+local.vertical+","+local.divider+","+local.hud;
    }
    static Local parse(String input){
        if(input==null||input.length()>MAX_BYTES)return null;
        boolean phone=input.startsWith(LOCAL_PREFIX);
        String prefix=phone?LOCAL_PREFIX:PREFIX;
        if(!input.startsWith(prefix))return null;
        int count=phone?4:7;
        String[] parts=input.substring(prefix.length()).split(",",-1);if(parts.length!=count)return null;
        int[] values=new int[count];
        try{for(int i=0;i<count;i++){String token=parts[i];int v=Integer.parseInt(token);if(!Integer.toString(v).equals(token))return null;values[i]=v;}}
        catch(NumberFormatException e){return null;}
        if(!phone&&(!range(values[0],500,800)||!range(values[1],0,150)||!range(values[5],-100,100)))return null;
        Local local=phone?new Local(values[0],values[1],values[2],values[3]):new Local(values[2],values[3],values[4],values[6]);
        return local.valid()?local:null;
    }
}
