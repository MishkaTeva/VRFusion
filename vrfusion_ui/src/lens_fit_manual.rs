//! A5/D5 manual per-eye/per-channel radial correspondence fitter. Normalized
//! radii are explicitly supplied; no center, physical lens, or runtime claim.
use crate::manual_measurements::{fields,lines,number,Draft};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate) enum Eye{Left,Right}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate) enum Channel{Red,Green,Blue}
#[derive(Clone,Copy,Debug,PartialEq)]pub(crate) struct Fit{pub eye:Eye,pub channel:Channel,pub k1:f64,pub k2:f64,pub max_r:f64,pub measured_min_r:f64,pub measured_max_r:f64,pub derivative:f64,pub condition:f64,pub rms:f64,pub max_residual:f64,pub count:usize}
impl Fit{
    // Derived model-versus-identity curve; not the original measurements.
    // The independently measured radius span is retained as a coverage hint,
    // so the UI can distinguish model extrapolation from measured support.
    pub(crate) fn radial_delta_curve(&self)->[(f64,f64);33]{
        std::array::from_fn(|i|{let r=self.max_r*i as f64/32.;let r2=r*r;(r,r*(self.k1*r2+self.k2*r2*r2))})
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate) enum Rejection{Invalid,TooFew,Domain,Degenerate,Condition,Coeff,NonMonotonic,Residual}
pub(crate) type Manual=Draft<Fit,Rejection>;
fn derivative(k1:f64,k2:f64,r:f64)->f64{
    let s=r*r;let g=|s:f64|1.+3.*k1*s+5.*k2*s*s;let mut result=g(0.).min(g(s));
    if k2>0.{let star=-3.*k1/(10.*k2);if star>0.&&star<s{result=result.min(g(star));}}result
}
pub(crate) fn fit(raw:&str)->Result<Fit,Rejection>{
    let bad=Rejection::Invalid;let rows=lines(raw).ok_or(bad)?;
    if !(2..=258).contains(&rows.len())||rows[0]!="VRFUSION_LENS_RADIAL_V1"{return Err(bad);}
    let s=fields::<4>(rows[1]).ok_or(bad)?;if s[0]!="SCOPE"{return Err(bad);}
    let eye=match s[1]{"left"=>Eye::Left,"right"=>Eye::Right,_=>return Err(bad)};
    let channel=match s[2]{"red"=>Channel::Red,"green"=>Channel::Green,"blue"=>Channel::Blue,_=>return Err(bad)};
    let max_r=number(s[3]).ok_or(bad)?;if max_r<=0.||max_r>2.{return Err(Rejection::Domain);}
    let mut points=Vec::new();for row in &rows[2..]{let f=fields::<3>(row).ok_or(bad)?;if f[0]!="POINT"{return Err(bad);}points.push((number(f[1]).ok_or(bad)?,number(f[2]).ok_or(bad)?));}
    if points.len()<6{return Err(Rejection::TooFew);}
    let(mut distinct,mut low,mut high,mut aa,mut ab,mut bb,mut ay,mut by)=(Vec::<f64>::new(),max_r,0_f64,0.,0.,0.,0.,0.);
    for &(r,rd)in &points{
        if r<=0.||r>max_r||rd<0.{return Err(Rejection::Domain);}
        let r2=r*r;let a=r*r2;let b=a*r2;let y=rd-r;
        aa+=a*a;ab+=a*b;bb+=b*b;ay+=a*y;by+=b*y;low=low.min(r);high=high.max(r);
        if distinct.iter().all(|v|(v-r).abs()>1e-6){distinct.push(r);}
    }
    if distinct.len()<4||high-low<0.25*max_r{return Err(Rejection::Degenerate);}
    let det=aa*bb-ab*ab;let disc=((aa-bb).powi(2)+4.*ab*ab).max(0.).sqrt();let min=0.5*(aa+bb-disc);let max=0.5*(aa+bb+disc);let condition=max/min;
    if !det.is_finite()||det<=0.||min<=1e-12||!condition.is_finite()||condition>1e6{return Err(Rejection::Condition);}
    let k1=(bb*ay-ab*by)/det;let k2=(-ab*ay+aa*by)/det;
    if !k1.is_finite()||!k2.is_finite()||k1.abs()>1.5||k2.abs()>1.5{return Err(Rejection::Coeff);}
    let derivative=derivative(k1,k2,max_r);if !derivative.is_finite()||derivative<0.05{return Err(Rejection::NonMonotonic);}
    let(mut ss,mut max_residual)=(0.,0_f64);
    for &(r,rd)in &points{let r2=r*r;let err=(r*(1.+k1*r2+k2*r2*r2)-rd).abs();if !err.is_finite(){return Err(Rejection::Residual);}ss+=err*err;max_residual=max_residual.max(err);}
    let rms=(ss/points.len() as f64).sqrt();if !rms.is_finite()||max_residual>0.005{return Err(Rejection::Residual);}
    Ok(Fit{eye,channel,k1,k2,max_r,measured_min_r:low,measured_max_r:high,derivative,condition,rms,max_residual,count:points.len()})
}
#[cfg(test)]mod tests{
    use super::*;
    fn make(k1:f64,k2:f64,bad:bool)->String{let mut s="VRFUSION_LENS_RADIAL_V1\nSCOPE right blue 1\n".to_owned();for i in 1..=10{let r=i as f64/10.;let rd=r*(1.+k1*r*r+k2*r*r*r*r)+if bad&&i==4{0.03}else{0.};s+=&format!("POINT {r:.12} {rd:.12}\n");}s}
    #[test]fn known_channels_and_rejections(){for i in -10..=10{for j in 0..=10{let a=i as f64/100.;let b=j as f64/100.;let f=fit(&make(a,b,false)).unwrap();assert_eq!((f.eye,f.channel),(Eye::Right,Channel::Blue));assert!((f.k1-a).abs()<1e-9&&(f.k2-b).abs()<1e-9&&f.rms<1e-9);}}
        assert_eq!(fit(&make(-0.15,0.07,true)),Err(Rejection::Residual));assert_eq!(fit(&make(-0.6,0.0,false)),Err(Rejection::NonMonotonic));assert_eq!(fit(&make(2.,0.,false)),Err(Rejection::Coeff));assert_eq!(fit(&make(0.,0.,false).replace("SCOPE right","SCOPE other")),Err(Rejection::Invalid));assert_eq!(fit(&make(0.,0.,false).replace("blue 1","blue 0")),Err(Rejection::Domain));assert_eq!(fit(&format!("VRFUSION_LENS_RADIAL_V1\nSCOPE left green 1\n{}","POINT 0.1 0.1\n".repeat(6))),Err(Rejection::Degenerate));}
    #[test]fn radial_model_preview_marks_measured_support_separately(){
        let mut raw="VRFUSION_LENS_RADIAL_V1\nSCOPE left green 1\n".to_owned();
        for i in 2..=8{let r=i as f64/10.;let d=r*(1.+0.1*r*r-0.025*r.powi(4));raw+=&format!("POINT {r:.12} {d:.12}\n");}
        let f=fit(&raw).unwrap();assert_eq!((f.measured_min_r,f.measured_max_r,f.max_r),(0.2,0.8,1.0));
        let curve=f.radial_delta_curve();assert_eq!(curve[0],(0.,0.));assert_eq!(curve[32].0,1.);
        for (i,&(r,d)) in curve.iter().enumerate(){assert_eq!(r,i as f64/32.);assert!(d.is_finite()&&(d-r*(0.1*r*r-0.025*r.powi(4))).abs()<1e-10);}
        let identity=fit(&make(0.,0.,false)).unwrap().radial_delta_curve();assert!(identity.iter().all(|(_,d)|d.abs()<1e-12));
    }
    #[test]fn derivative_interior_minimum(){let r=derivative(-0.8,0.6,1.);assert!((r-0.52).abs()<1e-12);assert!(r<derivative(-0.8,0.6,0.)&&r<1.-2.4+3.);}
}
