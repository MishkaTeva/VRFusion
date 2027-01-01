package com.vrfusion.tracker;

/** A touchpad pointer may begin only with a fresh, eligible single-finger
 * DOWN. An old MOVE or queued DOWN never grants pointer authority after any
 * scope loss. Scope and input times use Android's uptime clock. */
final class CompanionTouchGesture {
    enum Action { DOWN, MOVE, END }
    private int pointerId=-1;
    private double x,y;
    private long readySince=-1,lastNow=-1,pointerDown=-1;
    boolean active(){return pointerId>=0;}
    double x(){return x;}
    double y(){return y;}
    void neutral(){pointerId=-1;pointerDown=-1;x=0;y=0;}
    void scope(boolean eligible,long now){
        if(!eligible||now<0||now<lastNow){readySince=-1;neutral();}
        else if(readySince<0)readySince=now;
        lastNow=now;
    }
    void event(Action action,boolean eligible,int count,int id,double nx,double ny,long downAt,long eventAt,long now){
        if(!eligible||now<lastNow){scope(false,now);return;}
        lastNow=now;
        if(readySince<0||downAt<=readySince||eventAt<downAt||eventAt>now||count!=1||id<0||
                action==null||action==Action.END||!Double.isFinite(nx)||!Double.isFinite(ny)||nx<0||nx>1||ny<0||ny>1){neutral();return;}
        if(action==Action.DOWN){if(eventAt!=downAt){neutral();return;}pointerId=id;pointerDown=downAt;}
        else if(pointerId!=id||pointerDown!=downAt){neutral();return;}
        x=nx;y=ny;
    }
}
