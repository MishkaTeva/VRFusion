package com.vrfusion.tracker;

import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import java.util.List;

/** Synthetic line geometry at exact viewport pixels; no camera/stream or bitmap allocation. */
final class FullPanelAlignmentRenderer {
    private final StereoGeometry.Placement placement;
    private final List<StereoGeometry.Line> left,right;
    private final Paint paint=new Paint(Paint.ANTI_ALIAS_FLAG);
    FullPanelAlignmentRenderer(FullPanelAlignmentSession.Scope scope){
        placement=scope.placement();left=StereoGeometry.alignmentLines(placement,true);right=StereoGeometry.alignmentLines(placement,false);
    }
    private void eye(Canvas c,StereoGeometry.Rect rect,List<StereoGeometry.Line> lines){
        int save=c.save();c.clipRect(rect.left,rect.top,rect.right,rect.bottom);
        paint.setStyle(Paint.Style.FILL);paint.setColor(0xff171c24);c.drawRect(rect.left,rect.top,rect.right,rect.bottom,paint);
        paint.setStyle(Paint.Style.STROKE);
        for(StereoGeometry.Line line:lines){
            paint.setColor(line.mark==StereoGeometry.Mark.GRID?0xff7492aa:0xfff0f3f5);
            paint.setStrokeWidth(line.mark==StereoGeometry.Mark.GRID?1f:2f);
            c.drawLine(line.x1,line.y1,line.x2,line.y2,paint);
        }
        c.restoreToCount(save);
    }
    void draw(Canvas canvas){canvas.drawColor(Color.BLACK);eye(canvas,placement.leftEye,left);eye(canvas,placement.rightEye,right);}
}
