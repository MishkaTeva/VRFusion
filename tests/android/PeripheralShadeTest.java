package com.vrfusion.tracker;
public final class PeripheralShadeTest {
    private static void check(boolean value){if(!value)throw new AssertionError("shade contract");}
    public static void main(String[] args){
        StereoGeometry.Placement p=StereoGeometry.layout(2400,1080,2160,1080,1f,0,20,0);
        check(PeripheralShade.create(p,0)==null&&PeripheralShade.create(p,36)==null);
        PeripheralShade d=PeripheralShade.create(p,35);
        check(d!=null&&d.alpha==89&&d.left.radius==540f&&d.right.radius==540f);
        check(d.left.clip.right<=d.right.clip.left);
        check(d.left.x==p.leftCenterX&&d.right.x==p.rightCenterX);
        check(d.sameGeometry(PeripheralShade.create(p,10)));
        int count=0;
        for(int w:new int[]{1080,1919,2160,2401,3200})for(int h:new int[]{720,900,1080})
        for(float scale:new float[]{.5f,.8f,1f,1.3f,1.5f})for(int offset:new int[]{-400,-100,0,100,400})
        for(int divider:new int[]{0,2,20,200})for(int shift:new int[]{-100,0,100}){
            StereoGeometry.Placement q=StereoGeometry.layout(w,h,2160,1080,scale,offset,divider,shift);
            PeripheralShade f=PeripheralShade.create(q,20);
            if(f!=null){check(f.left.clip.right<=f.right.clip.left&&f.left.radius==f.right.radius);
                check(f.left.x>=f.left.clip.left&&f.left.x<f.left.clip.right);
                check(f.right.x>=f.right.clip.left&&f.right.x<f.right.clip.right);
                check(f.left.y>=f.left.clip.top&&f.left.y<f.left.clip.bottom);
                check(f.right.y>=f.right.clip.top&&f.right.y<f.right.clip.bottom);count++;
            }
        }
        check(count>1000);
        check(PeripheralShade.create(StereoGeometry.layout(0,0,2160,1080,1f,0,0,0),20)==null);
        check(!d.sameGeometry(PeripheralShade.create(StereoGeometry.layout(2400,1080,2160,1080,1f,10,20,0),35)));
        StereoGeometry.Placement malformed=new StereoGeometry.Placement(p.fitted,p.frame,p.visibleFrame,p.divider,
                new StereoGeometry.Rect(Float.NaN,0,1000,1000),p.rightEye,p.leftCenterX,p.rightCenterX,p.centerY,p.dividerWidth,p.pictureScale);
        check(PeripheralShade.create(malformed,20)==null);
        System.out.println("PERIPHERAL_SHADE_PASS "+count);
    }
}
