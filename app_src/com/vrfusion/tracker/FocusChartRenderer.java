package com.vrfusion.tracker;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Typeface;

/** One fixed SDR raster, reused in both isolated eyes. No video or captured pixels. */
final class FocusChartRenderer {
    private Bitmap chart;
    private final Paint imagePaint=new Paint(Paint.FILTER_BITMAP_FLAG);
    // drawBitmap(left,top,paint) may additionally scale by bitmap/canvas
    // density. An explicit destination keeps the fixed-pixel source centered
    // regardless of density overrides, compatibility mode or display changes.
    private static final float HALF_SOURCE=FocusChartSession.EYE_PIXELS*.5f;
    private final RectF chartBounds=new RectF(-HALF_SOURCE,-HALF_SOURCE,HALF_SOURCE,HALF_SOURCE);

    void clear(){chart=null;} // let Android own any in-flight renderer references

    private Bitmap makeChart(){
        final int size=FocusChartSession.EYE_PIXELS;
        Bitmap raster=Bitmap.createBitmap(size,size,Bitmap.Config.ARGB_8888);
        Canvas c=new Canvas(raster);
        Paint p=new Paint(Paint.ANTI_ALIAS_FLAG);
        c.drawColor(0xff171c24);
        p.setColor(0xffeef3f8);p.setTypeface(Typeface.MONOSPACE);p.setTextAlign(Paint.Align.CENTER);
        p.setTextSize(34);c.drawText("VRFUSION / 1080",540,92,p);
        int[] fonts={14,18,24,32,44};
        for(int i=0;i<fonts.length;i++){
            p.setTextSize(fonts[i]);
            c.drawText(fonts[i]+"px  ABC 0123456789",540,292+i*63,p);
        }
        // Integer-width alternating bands are rasterized once, not redrawn
        // at a larger source resolution on the held zoom path.
        p.setAntiAlias(false);
        for(int group=0;group<4;group++){
            int band=group+1,start=290+group*132;
            p.setColor(0xffeef3f8);
            for(int x=start;x<start+96;x+=band*2)
                c.drawRect(x,680,Math.min(x+band,start+96),750,p);
        }
        p.setColor(0xff7492aa);p.setStrokeWidth(2f);p.setStyle(Paint.Style.STROKE);
        c.drawRect(20,20,size-20,size-20,p);
        c.drawLine(540-24,540,540+24,540,p);c.drawLine(540,540-24,540,540+24,p);
        return raster;
    }

    boolean draw(Canvas canvas,int width,int height,int padding,FocusChartSession.State state){
        if(state==null||state==FocusChartSession.State.HIDDEN)return false;
        final int side=FocusChartSession.eyeSide(width,height,padding);
        if(side<=0)return false;
        if(chart==null){
            try{chart=makeChart();}catch(RuntimeException|OutOfMemoryError unavailable){clear();return false;}
        }
        final int left=FocusChartSession.centerOffset(width,2*side),top=FocusChartSession.centerOffset(height,side);
        final float scale=side/FocusChartSession.cropSide(state);
        canvas.drawColor(Color.BLACK);
        for(int eye=0;eye<2;eye++){
            float x=left+eye*side;
            int saved=canvas.save();
            canvas.clipRect(x,top,x+side,top+side);
            canvas.translate(x+side*.5f,top+side*.5f);
            canvas.scale(scale,scale);
            canvas.drawBitmap(chart,null,chartBounds,imagePaint);
            canvas.restoreToCount(saved);
        }
        return true;
    }
}
