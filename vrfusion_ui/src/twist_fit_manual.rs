//! L1 user-supplied independent proximal-frame sweep. Same acceptance limits
//! as the native fbt_twist_axis_cli; no live pose or calibration write.
use crate::manual_measurements::{fields,lines,number,positive,Draft};
type V=[f64;3];
#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) struct Fit{pub axis:V,pub sweep_deg:f64,pub rms_deg:f64,pub count:usize}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Rejection{Invalid,Ambiguous,TooFew,Sweep,Wobble}
pub(crate) type Manual=Draft<Fit,Rejection>;
fn dot(a:V,b:V)->f64{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]}
fn cross(a:V,b:V)->V{[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn unit(v:V,min:f64)->Option<V>{
    if v.iter().any(|x|!x.is_finite()){return None;}
    let scale=v[0].abs().max(v[1].abs()).max(v[2].abs());if scale<=0.{return None;}
    let s=v.map(|x|x/scale);let n=dot(s,s).sqrt();if !n.is_finite()||n<1.||scale<min&&scale*n<min{return None;}
    Some(s.map(|x|x/n))
}
fn angle(a:V,b:V)->f64{let c=cross(a,b);dot(c,c).sqrt().atan2(dot(a,b)).to_degrees()}
fn vec(f:&[&str],i:usize)->Option<V>{Some([number(f[i])?,number(f[i+1])?,number(f[i+2])?])}
pub(crate) fn fit(raw:&str)->Result<Fit,Rejection>{
    let bad=Rejection::Invalid;let rows=lines(raw).ok_or(bad)?;
    if !(2..=130).contains(&rows.len())||rows[0]!="VRFUSION_TWIST_AXIS_FIT_V1"{return Err(bad);}
    let sc=fields::<6>(rows[1]).ok_or(bad)?;let epoch=positive(sc[1]).ok_or(bad)?;
    if sc[0]!="SCOPE"||!matches!(sc[2],"left_knee"|"right_knee"|"left_elbow"|"right_elbow"){return Err(bad);}
    let hint=unit(vec(&sc,3).ok_or(bad)?,1e-4).ok_or(bad)?;
    let(mut last,mut low,mut high,mut sum,mut axes,mut ambiguous)=(0,180_f64,0_f64,[0.;3],Vec::new(),false);
    for line in &rows[2..]{
        let f=fields::<10>(line).ok_or(bad)?;let time=positive(f[3]).ok_or(bad)?;
        if f[0]!="SAMPLE"||positive(f[1])!=Some(epoch)||f[2]!=sc[2]||time<=last||time>30_000_000{return Err(bad);}last=time;
        let u=unit(vec(&f,4).ok_or(bad)?,0.05).ok_or(bad)?;let l=unit(vec(&f,7).ok_or(bad)?,0.05).ok_or(bad)?;
        let mut n=unit(cross(u,l),0.25).ok_or(bad)?;let alignment=dot(n,hint);ambiguous|=!alignment.is_finite()||alignment.abs()<=1e-6;
        if alignment<0.{n=n.map(|x|-x);}let bend=angle(u,l);if !bend.is_finite(){return Err(bad);}
        low=low.min(bend);high=high.max(bend);for i in 0..3{sum[i]+=n[i];}axes.push(n);
    }
    if ambiguous{return Err(Rejection::Ambiguous);}
    if axes.len()<8{return Err(Rejection::TooFew);}
    let sweep_deg=high-low;if !sweep_deg.is_finite()||sweep_deg<30.{return Err(Rejection::Sweep);}
    let axis=unit(sum,1e-4).ok_or(Rejection::Wobble)?;
    let rms_deg=(axes.iter().map(|&v|angle(v,axis).powi(2)).sum::<f64>()/axes.len() as f64).sqrt();
    if !rms_deg.is_finite()||rms_deg>12.{return Err(Rejection::Wobble);}
    if dot(axis,hint)<=1e-6{return Err(Rejection::Ambiguous);}
    Ok(Fit{axis,sweep_deg,rms_deg,count:axes.len()})
}
#[cfg(test)]mod tests{
    use super::*;
    fn sweep(hint:V,angles:&[f64],wobble:bool)->String{
        let mut s=format!("VRFUSION_TWIST_AXIS_FIT_V1\nSCOPE 17 left_knee {} {} {}\n",hint[0],hint[1],hint[2]);
        for(i,&a)in angles.iter().enumerate(){let t=a.to_radians();let w=if wobble&&i%2==0{0.6_f64}else{0.};s+=&format!("SAMPLE 17 left_knee {} 1 0 0 {:.15} {:.15} {:.15}\n",i+1,t.cos(),t.sin()*w.cos(),t.sin()*w.sin());}s
    }
    #[test]fn real_sweep_sign_and_refusal(){let a=[20.,30.,40.,50.,60.,70.,80.,90.];let s=sweep([0.,0.,1.],&a,false);let f=fit(&s).unwrap();assert_eq!(f.axis,[0.,0.,1.]);assert!((f.sweep_deg-70.).abs()<1e-9&&f.rms_deg<1e-9&&f.count==8);assert_eq!(fit(&sweep([0.,0.,-1.],&a,false)).unwrap().axis,[0.,0.,-1.]);assert_eq!(fit(&sweep([0.,1.,0.],&a,false)),Err(Rejection::Ambiguous));assert_eq!(fit(&sweep([0.,0.,1.],&a[..7],false)),Err(Rejection::TooFew));assert_eq!(fit(&sweep([0.,0.,1.],&[40.;8],false)),Err(Rejection::Sweep));assert_eq!(fit(&sweep([0.,0.,1.],&a,true)),Err(Rejection::Wobble));
        assert_eq!(fit(&s.replace("SAMPLE 17","SAMPLE 18")),Err(Rejection::Invalid));assert_eq!(fit(&s.replace("left_knee 2","right_knee 2")),Err(Rejection::Invalid));assert_eq!(fit(&s.replace("left_knee 2","left_knee 1")),Err(Rejection::Invalid));assert_eq!(fit(s.trim_end()),Err(Rejection::Invalid));assert_eq!(fit(&sweep([0.,0.,1.],&[0.;8],false)),Err(Rejection::Invalid));}
}
