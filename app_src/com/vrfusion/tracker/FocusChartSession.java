package com.vrfusion.tracker;

/** R4 stationary synthetic SDR chart only. No stream, sensor, profile or display setting. */
final class FocusChartSession {
    static final int EYE_PIXELS=1080;
    static final float HELD_ZOOM=1.5f;
    static final long MAX_HOLD_MS=10_000L;
    enum State { HIDDEN, BASE, ZOOM }

    private boolean visible,zoom;
    private int pointer=-1;
    private long started=-1L,lastNow=-1L;

    private boolean chronological(long now){
        if(now<0L||now<lastNow){hide();return false;}
        lastNow=now;
        return true;
    }

    boolean show(boolean allowed,long now){
        if(!chronological(now)||!allowed){hide();return false;}
        if(visible)return false; // no implicit renewal/rearming
        visible=true;return true;
    }

    boolean press(int pointerId,boolean allowed,long now){
        if(poll(allowed,now)!=State.BASE||pointer!=-1||pointerId<0)return false;
        pointer=pointerId;started=now;zoom=true;
        return true;
    }

    void move(int pointerId,boolean inside){
        if(pointer!=pointerId||!inside)zoom=false; // leaving the chart latches off until release
    }

    void release(){pointer=-1;started=-1L;zoom=false;}

    void hide(){visible=false;release();}

    State poll(boolean allowed,long now){
        if(!chronological(now)||!allowed){hide();return State.HIDDEN;}
        if(!visible)return State.HIDDEN;
        if(zoom&&(started<0L||now<started||now-started>=MAX_HOLD_MS))zoom=false;
        return zoom?State.ZOOM:State.BASE;
    }

    boolean visible(){return visible;}
    int pointer(){return pointer;}

    /** Equal integer-pixel eye bounds. A fractional-width eye on an odd
     * preview can sample the same raster at a different subpixel phase in
     * each eye, which masquerades as an optical sharpness difference. */
    static int eyeSide(int width,int height,int padding){
        if(width<=0||height<=0||padding<0)return 0;
        long w=(long)width-2L*padding,h=(long)height-2L*padding;
        if(w<2||h<1)return 0;
        return (int)Math.min(w/2,h);
    }
    /** Center exactly like an integer-pixel CENTER-gravity layout; odd
     * leftover pixels belong to margins rather than unequal eye phases. */
    static int centerOffset(int extent,int occupied){
        return (extent-occupied)/2;
    }

    /** Symmetric eye-local crop of the immutable 1080px source. */
    static float cropSide(State state){return state==State.ZOOM?EYE_PIXELS/HELD_ZOOM:EYE_PIXELS;}
}
