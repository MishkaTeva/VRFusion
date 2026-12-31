package com.vrfusion.tracker;

/** A short, explicitly opened local full-window reference grid. No optics or sensor write. */
final class FullPanelAlignmentSession {
    static final long LIMIT_MS=30_000L;
    static final class Scope {
        final Object surface,holder;
        final int width,height,left,top,sourceWidth,sourceHeight,offset,divider,shift,camera;
        final float scale;
        Scope(Object surface,Object holder,int width,int height,int left,int top,int sourceWidth,int sourceHeight,
              float scale,int offset,int divider,int shift,int camera){
            this.surface=surface;this.holder=holder;this.width=width;this.height=height;this.left=left;this.top=top;
            this.sourceWidth=sourceWidth;this.sourceHeight=sourceHeight;this.scale=scale;this.offset=offset;
            this.divider=divider;this.shift=shift;this.camera=camera;
        }
        boolean valid(){return surface!=null&&holder!=null&&width>=32&&height>=32&&width<=8192&&height<=8192
                &&sourceWidth>0&&sourceHeight>0&&sourceWidth<=8192&&sourceHeight<=4096&&sourceWidth==2*sourceHeight
                &&Float.isFinite(scale)&&scale>=.5f&&scale<=1.5f&&offset>=-400&&offset<=400
                &&divider>=0&&divider<=200&&shift>=-100&&shift<=100&&camera>=0&&camera<=4;}
        boolean same(Scope b){return b!=null&&surface==b.surface&&holder==b.holder&&width==b.width&&height==b.height
                &&left==b.left&&top==b.top&&sourceWidth==b.sourceWidth&&sourceHeight==b.sourceHeight
                &&Float.floatToIntBits(scale)==Float.floatToIntBits(b.scale)&&offset==b.offset&&divider==b.divider&&shift==b.shift&&camera==b.camera;}
        boolean matchesWindow(int w,int h,int x,int y){return width==w&&height==h&&left==x&&top==y;}
        StereoGeometry.Placement placement(){return StereoGeometry.layout(width,height,sourceWidth,sourceHeight,
                scale,offset,divider,camera>=1&&camera<=3?0:shift);}
    }
    static final class Ticket {final Scope scope;private final long started;private Ticket(Scope s,long t){scope=s;started=t;}}
    private Ticket active;
    private long last=-1;
    Ticket open(Scope scope,boolean eligible,long now){
        if(active!=null||!eligible||scope==null||!scope.valid()||now<0||now<last)return null;
        StereoGeometry.Placement p=scope.placement();
        if(p.leftEye.width()<=0||p.rightEye.width()<=0||p.leftEye.height()<=0||p.rightEye.height()<=0)return null;
        last=now;return active=new Ticket(scope,now);
    }
    boolean current(Ticket ticket,Scope scope,boolean eligible,long now){
        if(ticket==null||ticket!=active)return false;
        if(!eligible||scope==null||!scope.valid()||!ticket.scope.same(scope)||now<last||now<ticket.started||now-ticket.started>=LIMIT_MS){active=null;return false;}
        last=now;return true;
    }
    void close(Ticket ticket){if(ticket!=null&&ticket==active)active=null;}
}
