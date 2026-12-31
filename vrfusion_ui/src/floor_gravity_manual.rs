//! F2 signed comparison of explicitly supplied, independently measured directions.
//! No live sensor, saved calibration, coordinate conversion, or authority to apply.
use crate::{floor_fit_manual::Fit as FloorFit,manual_measurements::{fields,lines,number,Draft as TextDraft}};
type V=[f64;3];
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate) enum Status{Consistent,Warning,Critical}
#[derive(Clone,Copy,Debug,PartialEq)]pub(crate) struct Report{pub angle_deg:f64,pub status:Status}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate) enum Rejection{Invalid,LinkedFloorChanged}
fn unit(v:V)->Option<V>{
    if v.iter().any(|x|!x.is_finite()){return None;}
    let max=v.iter().fold(0_f64,|m,x|m.max(x.abs()));if max==0.{return None;}
    let a=v.map(|x|x/max);let n=(a.iter().map(|x|x*x).sum::<f64>()).sqrt();
    (n.is_finite()&&n>=1.&&(max>=1e-4||max*n>=1e-4)).then(||a.map(|x|x/n))
}
fn compare(a:V,b:V)->Result<Report,Rejection>{
    let a=unit(a).ok_or(Rejection::Invalid)?;let b=unit(b).ok_or(Rejection::Invalid)?;
    let dot=(0..3).map(|i|a[i]*b[i]).sum::<f64>();
    let cross=[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
    let angle_deg=cross[0].hypot(cross[1]).hypot(cross[2]).atan2(dot).to_degrees();
    if !angle_deg.is_finite(){return Err(Rejection::Invalid);}
    let status=if angle_deg>=8.{Status::Critical}else if angle_deg>=3.{Status::Warning}else{Status::Consistent};
    Ok(Report{angle_deg,status})
}
fn vector(row:&str,label:&str)->Option<V>{let f=fields::<4>(row)?;if f[0]!=label{return None;}Some([number(f[1])?,number(f[2])?,number(f[3])?])}
fn linked_line(f:FloorFit)->String{format!("floor_normal {:.17e} 1 {:.17e}",-f.slope_x,-f.slope_z)}
pub(crate) fn fit(raw:&str,linked:Option<FloorFit>)->Result<Report,Rejection>{
    let bad=Rejection::Invalid;let rows=lines(raw).ok_or(bad)?;
    if rows.len()!=3||rows[0]!="VRFUSION_FLOOR_GRAVITY_V1"||rows.iter().any(|r|r.len()>192){return Err(bad);}
    if linked.is_some_and(|f|rows[1]!=linked_line(f)){return Err(Rejection::LinkedFloorChanged);}
    compare(vector(rows[1],"floor_normal").ok_or(bad)?,vector(rows[2],"imu_up").ok_or(bad)?)
}
#[derive(Default)]pub(crate) struct Draft{pub editor:TextDraft<Report,Rejection>,linked:Option<FloorFit>}
impl Draft{
    pub fn clear(&mut self){self.editor.clear();self.linked=None;}
    pub fn reconcile(&mut self,allowed:bool,floor:Option<FloorFit>){
        if !allowed||(self.linked.is_some()&&self.linked!=floor){if self.editor.enabled||self.linked.is_some()||!self.editor.text.is_empty()||self.editor.result.is_some(){self.clear();}}
        else if !self.editor.enabled{self.linked=None;}
    }
    pub fn linked(&self)->Option<FloorFit>{self.linked}
    pub fn use_floor(&mut self,allowed:bool,floor:Option<FloorFit>)->bool{
        self.reconcile(allowed,floor);if !allowed{return false;}
        let Some(f)=floor else{return false;};self.editor.open(true);self.linked=Some(f);
        self.editor.text=format!("VRFUSION_FLOOR_GRAVITY_V1\n{}\nimu_up \n",linked_line(f));true
    }
}
#[cfg(test)]mod tests{
    use super::*;
    fn input(a:V,b:V)->String{format!("VRFUSION_FLOOR_GRAVITY_V1\nfloor_normal {} {} {}\nimu_up {} {} {}\n",a[0],a[1],a[2],b[0],b[1],b[2])}
    #[test]fn signed_stable_and_three_bands(){
        for deg in [0_f64,0.01,2.999,3.001,7.999,8.001,90.,179.999,180.]{let x=deg.to_radians();let r=compare([0.,1.,0.],[x.sin(),x.cos(),0.]).unwrap();assert!((r.angle_deg-deg).abs()<1e-10);assert_eq!(r.status,if deg>=8.{Status::Critical}else if deg>=3.{Status::Warning}else{Status::Consistent});}
        assert_eq!(compare([0.,1e308,0.],[0.,1e-4,0.]).unwrap().angle_deg,0.);assert_eq!(compare([0.,1.,0.],[0.,-1.,0.]).unwrap().angle_deg,180.);
        for a in [[0.;3],[1e-5;3],[f64::NAN,0.,0.],[f64::INFINITY,0.,0.]]{assert_eq!(compare(a,[0.,1.,0.]),Err(Rejection::Invalid));}
    }
    #[test]fn strict_input_and_no_implicit_reference(){let s=input([0.,1.,0.],[0.,-1.,0.]);assert_eq!(fit(&s,None).unwrap().status,Status::Critical);for bad in [s.trim_end().into(),s.clone()+"\n",s.replace("imu_up","gravity_down"),s.replace("floor_normal 0","floor_normal  0"),s.replace("imu_up 0","imu_up NaN")]{assert_eq!(fit(&bad,None),Err(Rejection::Invalid));}}
    #[test]fn linked_floor_exact_revision_and_revocation(){let points=[[0,0,0],[1000,100,0],[0,0,1000],[1000,100,1000]];let f=crate::floor_fit_manual::fit(&points).unwrap();let mut d=Draft::default();assert!(!d.use_floor(false,Some(f)));assert!(d.use_floor(true,Some(f)));assert!(!d.editor.confirmed);assert!(d.editor.text.contains("imu_up \n"));
        d.editor.text=d.editor.text.replace("imu_up \n","imu_up 0 1 0\n");let linked=d.linked();assert!(fit(&d.editor.text,linked).is_ok());let changed=d.editor.text.replace(&linked_line(f),"floor_normal 0 1 0");assert_eq!(fit(&changed,linked),Err(Rejection::LinkedFloorChanged));d.editor.confirmed=true;assert!(d.editor.calculate(true,|raw|fit(raw,linked)));assert!(d.editor.result.is_some());d.reconcile(true,None);assert!(!d.editor.enabled&&d.editor.result.is_none());
        assert!(d.use_floor(true,Some(f)));d.reconcile(false,Some(f));assert!(d.linked().is_none()&&d.editor.text.is_empty());}
}
