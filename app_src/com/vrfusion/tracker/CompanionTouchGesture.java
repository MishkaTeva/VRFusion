package com.vrfusion.tracker;

/** Only a fresh, eligible single-finger DOWN grants pointer authority. A
 * stalled main thread, scope/size loss, replayed DOWN or invalid gesture
 * revokes authority until a later DOWN. All times use Android uptime. */
final class CompanionTouchGesture {
    enum Action { DOWN, MOVE, END }
    /** View-local pixels. Android keeps delivering MOVE after a finger
     * leaves its original View: do not clamp an outside gesture to the edge. */
    static double normalized(double pixels,int extent){
        if(extent<=0||!Double.isFinite(pixels)||pixels<0||pixels>extent)return Double.NaN;
        return pixels/extent;
    }
    private int pointerId=-1;
    private double x,y;
    private long readySince=-1,lastNow=-1,pointerDown=-1,lastEvent=-1;
    boolean active(){return pointerId>=0;}
    double x(){return x;}
    double y(){return y;}
    private void neutral(){pointerId=-1;pointerDown=-1;lastEvent=-1;x=0;y=0;}
    private void revoke(long now){
        neutral();
        if(readySince>=0)readySince=now;
    }
    private boolean stalled(long now){return lastNow>=0&&now>=lastNow&&now-lastNow>=CompanionGate.FRESH_MS;}
    void scope(boolean eligible,long now){
        if(!eligible||now<0||now<lastNow){readySince=-1;neutral();}
        else if(readySince<0||stalled(now)){readySince=now;neutral();}
        lastNow=now;
    }
    void event(Action action,boolean eligible,int count,int id,double nx,double ny,long downAt,long eventAt,long now){
        if(!eligible||now<0||now<lastNow){scope(false,now);return;}
        if(stalled(now))revoke(now);
        lastNow=now;
        if(readySince<0||downAt<=readySince||eventAt<downAt||eventAt>now||now-eventAt>=CompanionGate.FRESH_MS||
                eventAt<lastEvent||count!=1||id<0||action==null||action==Action.END||
                !Double.isFinite(nx)||!Double.isFinite(ny)||nx<0||nx>1||ny<0||ny>1){revoke(now);return;}
        if(action==Action.DOWN){
            if(active()||eventAt!=downAt){revoke(now);return;}
            pointerId=id;pointerDown=downAt;
        }
        else if(pointerId!=id||pointerDown!=downAt){revoke(now);return;}
        x=nx;y=ny;lastEvent=eventAt;
    }
}
