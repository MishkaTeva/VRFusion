package com.vrfusion.tracker;

/** Pure clipped per-eye geometry, not measured optics or a safety boundary. */
final class PeripheralShade {
    static final int MAX_PERCENT=35;
    static final float CLEAR_RADIUS=0.55f;
    static final class Eye {
        final StereoGeometry.Rect clip;
        final float x,y,radius;
        Eye(StereoGeometry.Rect clip,float x,float y,float radius){
            this.clip=clip;this.x=x;this.y=y;this.radius=radius;
        }
    }
    final Eye left,right;
    final int alpha;
    private PeripheralShade(Eye left,Eye right,int alpha){this.left=left;this.right=right;this.alpha=alpha;}
    static PeripheralShade create(StereoGeometry.Placement p,int percent){
        if(p==null||percent<=0||percent>MAX_PERCENT)return null;
        float radius=Math.min(p.frame.width()*.5f,p.frame.height())*.5f;
        if(!Float.isFinite(radius)||radius<=0)return null;
        Eye left=eye(p.leftEye,p.leftCenterX,p.centerY,radius);
        Eye right=eye(p.rightEye,p.rightCenterX,p.centerY,radius);
        if(left==null||right==null||left.clip.right>right.clip.left)return null;
        return new PeripheralShade(left,right,Math.round(255f*percent/100f));
    }
    private static Eye eye(StereoGeometry.Rect clip,float x,float y,float radius){
        if(clip==null||!Float.isFinite(clip.left)||!Float.isFinite(clip.top)||!Float.isFinite(clip.right)||!Float.isFinite(clip.bottom)||
                !Float.isFinite(x)||!Float.isFinite(y)||clip.width()<=0||clip.height()<=0||
                x<clip.left||x>=clip.right||y<clip.top||y>=clip.bottom)return null;
        return new Eye(clip,x,y,radius);
    }
    boolean sameGeometry(PeripheralShade other){
        return other!=null&&same(left,other.left)&&same(right,other.right);
    }
    private static boolean same(Eye a,Eye b){
        return a.x==b.x&&a.y==b.y&&a.radius==b.radius&&a.clip.left==b.clip.left&&
                a.clip.right==b.clip.right&&a.clip.top==b.clip.top&&a.clip.bottom==b.clip.bottom;
    }
}
