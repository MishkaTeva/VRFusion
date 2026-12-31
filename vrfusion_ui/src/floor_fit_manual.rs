//! R7 manual independent floor-contact fit. These are user-entered points,
//! not live Kinect evidence. No calibration or profile is modified.
pub(crate) const MAX_ROWS:usize=32;
const MAX_MM:i32=10_000;
#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) struct Fit {
    pub slope_x:f64,pub slope_z:f64,pub offset_m:f64,
    pub spread_m:f64,pub tilt_deg:f64,pub rms_m:f64,pub max_m:f64,
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) enum Rejection { TooFew, Geometry, Tilt, Residual, Invalid }

fn valid(p:[i32;3])->bool {p.iter().all(|&x|(-MAX_MM..=MAX_MM).contains(&x))}
// Match the existing equal-weight FitWalkAroundFloorPlane thresholds. A
// minimum of four independent positions (like walkaround_floor_cli) avoids
// implying that an exactly determined 3-point plane checks residuals.
pub(crate) fn fit(points:&[[i32;3]])->Result<Fit,Rejection>{
    if points.len()<4{return Err(Rejection::TooFew);}
    if points.len()>MAX_ROWS||points.iter().any(|&p|!valid(p))||points.iter().enumerate().any(|(i,p)|points[..i].iter().any(|q|q[0]==p[0]&&q[2]==p[2])){return Err(Rejection::Invalid);}
    let n=points.len() as f64;
    let mut mean=[0.;3];for p in points {for i in 0..3{mean[i]+=p[i] as f64/1000.;}}
    for x in &mut mean {*x/=n;}
    let (mut xx,mut zz,mut xz,mut xy,mut zy)=(0.,0.,0.,0.,0.);
    for p in points {let x=p[0] as f64/1000.-mean[0];let y=p[1] as f64/1000.-mean[1];let z=p[2] as f64/1000.-mean[2];
        xx+=x*x;zz+=z*z;xz+=x*z;xy+=x*y;zy+=z*y;}
    let spread=((0.5*(xx+zz-(xx-zz).hypot(2.*xz))/n).max(0.)).sqrt();
    let det=xx*zz-xz*xz;
    if !spread.is_finite()||spread<0.15||!det.is_finite()||det<=0.{return Err(Rejection::Geometry);}
    let slope_x=(xy*zz-zy*xz)/det;let slope_z=(zy*xx-xy*xz)/det;
    let offset_m=mean[1]-slope_x*mean[0]-slope_z*mean[2];
    let tilt_deg=slope_x.hypot(slope_z).atan().to_degrees();
    if !tilt_deg.is_finite()||tilt_deg>15.{return Err(Rejection::Tilt);}
    let(mut ss,mut max_m)=(0.,0_f64);
    for p in points {let err=(p[1] as f64/1000.-(slope_x*p[0] as f64/1000.+slope_z*p[2] as f64/1000.+offset_m)).abs(); ss+=err*err;max_m=max_m.max(err);}
    let rms_m=(ss/n).sqrt();
    if !offset_m.is_finite()||!rms_m.is_finite()||rms_m>0.025||max_m>0.060{return Err(Rejection::Residual);}
    Ok(Fit{slope_x,slope_z,offset_m,spread_m:spread,tilt_deg,rms_m,max_m})
}

#[derive(Default)]
pub(crate) struct Draft {
    enabled:bool,
    pub entry:[i32;3],
    pub confirmed:bool,
    points:Vec<[i32;3]>,
    result:Option<Result<Fit,Rejection>>,
}
impl Draft{
    pub fn enabled(&self)->bool{self.enabled}
    pub fn points(&self)->&[[i32;3]]{&self.points}
    pub fn result(&self)->Option<Result<Fit,Rejection>>{self.result}
    pub fn clear(&mut self){*self=Self::default();}
    pub fn reconcile(&mut self,allowed:bool){if !allowed{self.clear();}}
    pub fn open(&mut self,allowed:bool)->bool{self.clear();self.enabled=allowed;allowed}
    pub fn can_add(&self)->bool{self.enabled&&self.confirmed&&valid(self.entry)&&self.points.len()<MAX_ROWS&&!self.points.iter().any(|p|p[0]==self.entry[0]&&p[2]==self.entry[2])}
    pub fn add(&mut self,allowed:bool)->bool{
        self.reconcile(allowed);if !self.can_add(){return false;}
        self.points.push(self.entry);self.entry=[0;3];self.confirmed=false;self.result=None;true
    }
    pub fn remove(&mut self,allowed:bool,i:usize)->bool{
        self.reconcile(allowed);if !self.enabled||i>=self.points.len(){return false;}
        self.points.remove(i);self.result=None;true
    }
    pub fn calculate(&mut self,allowed:bool){self.reconcile(allowed);if self.enabled{self.result=Some(fit(&self.points));}}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn exact_planes_and_quality_gates(){
        for nx in -10..=10{for nz in -10..=10{for y in [-1000,0,500]{
            let p=[[-1000,y-10*nx-10*nz,-1000],[1000,y+10*nx-10*nz,-1000],[-1000,y-10*nx+10*nz,1000],[1000,y+10*nx+10*nz,1000]];
            let f=fit(&p).unwrap();assert!((f.slope_x-nx as f64/100.).abs()<1e-12);assert!((f.slope_z-nz as f64/100.).abs()<1e-12);assert!((f.offset_m-y as f64/1000.).abs()<1e-12);assert!(f.rms_m<1e-12);
        }}}
        assert_eq!(fit(&[[0;3];3]),Err(Rejection::TooFew));
        assert_eq!(fit(&[[0;3];4]),Err(Rejection::Invalid));
        assert_eq!(fit(&[[0,0,0],[1000,0,0],[2000,0,0],[3000,0,0]]),Err(Rejection::Geometry));
        assert_eq!(fit(&[[0,0,0],[1000,0,0],[0,0,10],[1000,0,10]]),Err(Rejection::Geometry));
        assert_eq!(fit(&[[0,0,0],[1000,500,0],[0,0,1000],[1000,500,1000]]),Err(Rejection::Tilt));
        assert_eq!(fit(&[[0,0,0],[1000,0,0],[0,0,1000],[1000,200,1000]]),Err(Rejection::Residual));
        assert_eq!(fit(&[[0,0,0],[1000,0,0],[0,0,1000],[10001,0,1000]]),Err(Rejection::Invalid));
    }
    #[test]fn explicit_add_and_no_stale_result(){
        let mut d=Draft::default();assert!(!d.open(false));assert!(!d.add(true));assert!(d.open(true));
        for p in [[0,0,0],[0,0,1000],[1000,0,0],[1000,0,1000]]{d.entry=p;assert!(!d.add(true));d.confirmed=true;assert!(d.add(true));}
        d.calculate(true);assert!(d.result().unwrap().is_ok());d.entry=[0,5,0];d.confirmed=true;assert!(!d.add(true));
        assert!(d.remove(true,0)&&d.result().is_none());d.calculate(true);assert_eq!(d.result(),Some(Err(Rejection::TooFew)));
        d.reconcile(false);assert!(!d.enabled()&&d.points().is_empty()&&d.result().is_none()&&!d.confirmed);
    }
}
