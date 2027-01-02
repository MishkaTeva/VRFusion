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
fn signed_residual_m(p:[i32;3],slope_x:f64,slope_z:f64,offset_m:f64)->f64{
    p[1] as f64/1000.-(slope_x*p[0] as f64/1000.+slope_z*p[2] as f64/1000.+offset_m)
}
pub(crate) const RMS_LIMIT_M:f64=0.025;
pub(crate) const MAX_RESIDUAL_M:f64=0.060;

// Only a candidate with valid geometry, tilt and finite fit terms can
// produce a provisional point report. Residual acceptance is separate.
fn estimate(points:&[[i32;3]])->Result<Fit,Rejection>{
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
    for &p in points {let err=signed_residual_m(p,slope_x,slope_z,offset_m).abs();ss+=err*err;max_m=max_m.max(err);}
    let rms_m=(ss/n).sqrt();
    if !offset_m.is_finite()||!rms_m.is_finite(){return Err(Rejection::Residual);}
    Ok(Fit{slope_x,slope_z,offset_m,spread_m:spread,tilt_deg,rms_m,max_m})
}
fn accept(f:Fit)->Result<Fit,Rejection>{
    if f.rms_m>RMS_LIMIT_M||f.max_m>MAX_RESIDUAL_M{Err(Rejection::Residual)}else{Ok(f)}
}
#[cfg(test)]
pub(crate) fn fit(points:&[[i32;3]])->Result<Fit,Rejection>{estimate(points).and_then(accept)}

// The report is intentionally not a Fit or a source for the floor-gravity
// card. Signed vertical residuals describe disagreement with this manual
// candidate only; the maximum row is not necessarily a bad measurement.
#[derive(Clone,Debug,PartialEq)]
pub(crate) struct ResidualReport {
    pub signed_mm:Vec<f64>,
    pub largest:usize,
    pub rms_mm:f64,
    pub max_mm:f64,
}
impl ResidualReport{
    fn from_estimate(points:&[[i32;3]],f:Fit)->Option<Self>{
        let signed_mm:Vec<f64>=points.iter().map(|&p|1000.*signed_residual_m(p,f.slope_x,f.slope_z,f.offset_m)).collect();
        if signed_mm.is_empty()||signed_mm.iter().any(|x|!x.is_finite()){return None;}
        let mut largest=0;
        for i in 1..signed_mm.len(){if signed_mm[i].abs()>signed_mm[largest].abs(){largest=i;}}
        Some(Self{signed_mm,largest,rms_mm:f.rms_m*1000.,max_mm:f.max_m*1000.})
    }
}

#[derive(Default)]
pub(crate) struct Draft {
    enabled:bool,
    pub entry:[i32;3],
    pub confirmed:bool,
    points:Vec<[i32;3]>,
    result:Option<Result<Fit,Rejection>>,
    residuals:Option<ResidualReport>,
    editing:Option<usize>,
}
impl Draft{
    pub fn enabled(&self)->bool{self.enabled}
    pub fn points(&self)->&[[i32;3]]{&self.points}
    pub fn result(&self)->Option<Result<Fit,Rejection>>{self.result}
    pub fn residuals(&self)->Option<&ResidualReport>{
        if self.enabled&&self.editing.is_none(){self.residuals.as_ref()}else{None}
    }
    fn invalidate_result(&mut self){self.result=None;self.residuals=None;}
    pub fn clear(&mut self){*self=Self::default();}
    pub fn reconcile(&mut self,allowed:bool){if !allowed{self.clear();}}
    pub fn open(&mut self,allowed:bool)->bool{self.clear();self.enabled=allowed;allowed}
    pub fn editing(&self)->Option<usize>{self.editing}
    fn valid_entry(&self,except:Option<usize>)->bool{self.enabled&&self.confirmed&&valid(self.entry)&&!self.points.iter().enumerate().any(|(i,p)|Some(i)!=except&&p[0]==self.entry[0]&&p[2]==self.entry[2])}
    pub fn can_add(&self)->bool{self.editing.is_none()&&self.points.len()<MAX_ROWS&&self.valid_entry(None)}
    pub fn add(&mut self,allowed:bool)->bool{
        self.reconcile(allowed);if !self.can_add(){return false;}
        self.points.push(self.entry);self.entry=[0;3];self.confirmed=false;self.invalidate_result();true
    }
    // Draft a correction without deleting or modifying the measured row.
    // All row removals and calculations are blocked until save/cancel.
    pub fn begin_edit(&mut self,allowed:bool,i:usize)->bool{
        self.reconcile(allowed);if !self.enabled||self.editing.is_some(){return false;}
        let Some(&entry)=self.points.get(i)else{return false;};self.entry=entry;self.confirmed=false;self.editing=Some(i);true
    }
    pub fn can_replace(&self)->bool{self.editing.is_some_and(|i|self.points.get(i).is_some()&&self.valid_entry(Some(i)))}
    pub fn replace(&mut self,allowed:bool)->bool{
        self.reconcile(allowed);if !self.can_replace(){return false;}
        let Some(i)=self.editing else{return false;};if self.points[i]!=self.entry{self.points[i]=self.entry;self.invalidate_result();}
        self.editing=None;self.entry=[0;3];self.confirmed=false;true
    }
    pub fn cancel_edit(&mut self,allowed:bool)->bool{
        self.reconcile(allowed);if self.editing.take().is_none(){return false;}
        self.entry=[0;3];self.confirmed=false;true
    }
    pub fn remove(&mut self,allowed:bool,i:usize)->bool{
        self.reconcile(allowed);if !self.enabled||self.editing.is_some()||i>=self.points.len(){return false;}
        self.points.remove(i);self.invalidate_result();true
    }
    pub fn calculate(&mut self,allowed:bool){
        self.reconcile(allowed);
        if self.enabled&&self.editing.is_none(){
            // Compute once so displayed rows and the acceptance gate use
            // exactly the same least-squares candidate.
            let candidate=estimate(&self.points);
            self.residuals=candidate.ok().and_then(|f|ResidualReport::from_estimate(&self.points,f));
            self.result=Some(candidate.and_then(accept));
        }
    }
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
    #[test]fn rejected_residual_keeps_provisional_rows_not_an_accepted_fit(){
        let mut d=Draft::default();d.open(true);
        for p in [[-1000,0,-1000],[1000,0,-1000],[-1000,0,1000],[1000,0,1000],[0,200,0]]{
            d.entry=p;d.confirmed=true;assert!(d.add(true));
        }
        d.calculate(true);
        assert_eq!(d.result(),Some(Err(Rejection::Residual)));
        let report=d.residuals().unwrap();
        assert_eq!(report.largest,4);assert_eq!(report.signed_mm.len(),5);
        for &r in &report.signed_mm[..4]{assert!((r+40.0).abs()<1e-8);}
        assert!((report.signed_mm[4]-160.0).abs()<1e-8);
        assert!((report.rms_mm-80.0).abs()<1e-8);
        assert!((report.max_mm-160.0).abs()<1e-8);
        assert!(d.begin_edit(true,4));assert!(d.residuals().is_none());
        assert!(d.cancel_edit(true));assert_eq!(d.residuals().unwrap().largest,4);
        assert!(d.begin_edit(true,4));d.entry=[0,0,0];d.confirmed=true;assert!(d.replace(true));
        assert!(d.result().is_none()&&d.residuals().is_none());
        d.calculate(true);assert!(d.result().unwrap().is_ok());
        assert!(d.residuals().unwrap().signed_mm.iter().all(|v|v.abs()<1e-8));
        assert!(d.remove(true,0)&&d.residuals().is_none());
        d.reconcile(false);assert!(d.residuals().is_none()&&d.points().is_empty());
    }
    #[test]fn invalid_geometry_or_tilt_never_exposes_residual_report(){
        for (points,rejection) in [
            ([[0,0,0],[1000,0,0],[2000,0,0],[3000,0,0]],Rejection::Geometry),
            ([[0,0,0],[1000,500,0],[0,0,1000],[1000,500,1000]],Rejection::Tilt),
        ]{
            let mut d=Draft::default();d.open(true);
            for p in points{d.entry=p;d.confirmed=true;assert!(d.add(true));}
            d.calculate(true);assert_eq!(d.result(),Some(Err(rejection)));
            assert!(d.residuals().is_none());
        }
    }
    #[test]fn correction_is_explicit_atomic_and_cancellable(){
        let mut d=Draft::default();d.open(true);let original=[[0,0,0],[0,0,1000],[1000,0,0],[1000,0,1000]];
        for p in original{d.entry=p;d.confirmed=true;assert!(d.add(true));}d.calculate(true);let before=d.result();assert!(before.unwrap().is_ok());
        assert!(!d.begin_edit(true,4));assert!(d.begin_edit(true,1));assert_eq!(d.entry,original[1]);assert_eq!(d.editing(),Some(1));assert!(!d.confirmed&&!d.can_replace());
        d.entry=[1000,55,1000];d.confirmed=true;assert!(!d.can_replace()&&!d.replace(true));assert!(!d.add(true)&&!d.remove(true,0)&&!d.begin_edit(true,2));d.calculate(true);
        assert_eq!(d.points(),&original);assert_eq!(d.result(),before);assert!(d.cancel_edit(true));assert_eq!(d.points(),&original);assert_eq!(d.result(),before);
        assert!(d.begin_edit(true,1));d.entry=[0,5,1000];d.confirmed=true;assert!(d.can_replace()&&d.replace(true));assert_eq!(d.points()[1],[0,5,1000]);assert_eq!(d.points().len(),4);assert!(d.result().is_none()&&!d.confirmed&&d.editing().is_none());
        d.calculate(true);assert!(d.result().unwrap().is_ok());assert!(d.begin_edit(true,1));d.confirmed=true;assert!(d.replace(true));assert!(d.result().unwrap().is_ok()); // no changed data
        assert!(d.begin_edit(true,2));d.entry=[1,2,3];d.confirmed=true;assert!(!d.replace(false));assert!(!d.enabled()&&d.points().is_empty()&&d.editing().is_none()&&d.result().is_none());
        let mut full=Draft::default();full.open(true);for n in 0..MAX_ROWS{full.entry=[n as i32*100,0,0];full.confirmed=true;assert!(full.add(true));}
        full.entry=[0,0,1000];full.confirmed=true;assert!(!full.can_add());assert!(full.begin_edit(true,MAX_ROWS-1));full.entry=[0,0,1000];full.confirmed=true;assert!(full.replace(true));assert_eq!(full.points().len(),MAX_ROWS);
    }
    #[test]fn explicit_add_and_no_stale_result(){
        let mut d=Draft::default();assert!(!d.open(false));assert!(!d.add(true));assert!(d.open(true));
        for p in [[0,0,0],[0,0,1000],[1000,0,0],[1000,0,1000]]{d.entry=p;assert!(!d.add(true));d.confirmed=true;assert!(d.add(true));}
        d.calculate(true);assert!(d.result().unwrap().is_ok());d.entry=[0,5,0];d.confirmed=true;assert!(!d.add(true));
        assert!(d.remove(true,0)&&d.result().is_none());d.calculate(true);assert_eq!(d.result(),Some(Err(Rejection::TooFew)));
        d.reconcile(false);assert!(!d.enabled()&&d.points().is_empty()&&d.result().is_none()&&!d.confirmed);
    }
}
