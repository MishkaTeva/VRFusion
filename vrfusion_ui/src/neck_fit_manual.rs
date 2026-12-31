//! F2: independently measured eye/torso markers, explicit numerical preview.
//! No live pose, device, persistence, profile mutation, or absolute coordinates in output.
use crate::manual_measurements::{fields,lines,number,positive,Draft};
type V=[f64;3]; type Q=[f64;4];
#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) struct Fit {pub offset_m:f64,pub rms_m:f64,pub max_m:f64,pub excitation:f64,pub torso_span_m:f64}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Rejection{Invalid,Excitation,MovingTorso,Range,Residual,Ambiguous}
pub(crate) type Manual=Draft<Fit,Rejection>;
#[derive(Clone,Copy)]struct Sample{eye:V,torso:V,q:Q}
fn add(a:V,b:V)->V{std::array::from_fn(|i|a[i]+b[i])}
fn sub(a:V,b:V)->V{std::array::from_fn(|i|a[i]-b[i])}
fn scale(v:V,k:f64)->V{v.map(|x|x*k)}
fn dot(a:V,b:V)->f64{(0..3).map(|i|a[i]*b[i]).sum()}
fn norm(v:V)->f64{dot(v,v).sqrt()}
fn cross(a:V,b:V)->V{[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn rotate(q:Q,v:V)->V{let u=[q[1],q[2],q[3]];let t=scale(cross(u,v),2.);add(v,add(scale(t,q[0]),cross(u,t)))}
fn terms(q:Q,low:bool)->(V,V){if low{(rotate(q,[0.,1.5,-1.]),[0.;3])}else{(rotate(q,[0.,0.,-1.]),rotate(q,[0.,0.03,0.]))}}
#[derive(Default)]struct Branch{excited:bool,fit:Option<Fit>}
fn branch(samples:&[Sample],low:bool,span:f64)->Branch{
    let n=samples.len() as f64;let origin=samples[0].eye;
    let(mut mean_u,mut mean_y)=([0.;3],[0.;3]);
    for s in samples{let(u,v)=terms(s.q,low);mean_u=add(mean_u,u);mean_y=add(mean_y,sub(sub(s.eye,origin),v));}
    mean_u=scale(mean_u,1./n);mean_y=scale(mean_y,1./n);
    let(mut num,mut den)=(0.,0.);
    for s in samples{let(u,v)=terms(s.q,low);let u=sub(u,mean_u);let y=sub(sub(sub(s.eye,origin),v),mean_y);num+=dot(u,y);den+=dot(u,u);}
    let excitation=(den/n).sqrt();if !excitation.is_finite()||excitation<0.20{return Branch::default();}
    let mut b=Branch{excited:true,fit:None};let d=num/den;
    let(lo,hi)=if low{(0.,0.02)}else{(0.02,0.25)};
    if !d.is_finite()||d<lo-1e-12||d>hi+1e-12{return b;}
    let d=d.clamp(lo,hi);let pivot=sub(mean_y,scale(mean_u,d));
    let(mut ss,mut mx)=(0.,0_f64);
    for s in samples{let(u,v)=terms(s.q,low);let r=norm(sub(sub(sub(sub(s.eye,origin),pivot),v),scale(u,d)));ss+=r*r;mx=mx.max(r);}
    b.fit=Some(Fit{offset_m:d,rms_m:(ss/n).sqrt(),max_m:mx,excitation,torso_span_m:span});b
}
fn passed(f:Fit)->bool{f.rms_m.is_finite()&&f.max_m.is_finite()&&f.rms_m<=0.004&&f.max_m<=0.010}
pub(crate) fn fit(raw:&str)->Result<Fit,Rejection>{
    use Rejection::*;let rows=lines(raw).ok_or(Invalid)?;
    if !(9..=257).contains(&rows.len())||rows[0]!="VRFUSION_NECK_FIT_V1"{return Err(Invalid);}
    let(mut epoch,mut last)=(0,0);let mut samples=Vec::with_capacity(rows.len()-1);
    for row in &rows[1..]{let f=fields::<12>(row).ok_or(Invalid)?;let e=positive(f[0]).ok_or(Invalid)?;let t=positive(f[1]).ok_or(Invalid)?;
        if (epoch!=0&&e!=epoch)||t<=last{return Err(Invalid);}epoch=e;last=t;
        let mut v=[0.;10];for(i,x)in v.iter_mut().enumerate(){*x=number(f[i+2]).ok_or(Invalid)?;}
        if v[..6].iter().any(|x|x.abs()>1000.){return Err(Invalid);}
        let q=[v[6],v[7],v[8],v[9]];let n:f64=q.iter().map(|x|x*x).sum();
        if !n.is_finite()||(n-1.).abs()>0.001{return Err(Invalid);}
        samples.push(Sample{eye:[v[0],v[1],v[2]],torso:[v[3],v[4],v[5]],q:q.map(|x|x/n.sqrt())});
    }
    let q=samples[0].q;let inv=[q[0],-q[1],-q[2],-q[3]];
    let(mut span,mut min_x,mut max_x,mut min_y,mut max_y)=(0_f64,1_f64,-1_f64,1_f64,-1_f64);
    for(i,s)in samples.iter().enumerate(){let f=rotate(inv,rotate(s.q,[0.,0.,-1.]));min_x=min_x.min(f[0]);max_x=max_x.max(f[0]);min_y=min_y.min(f[1]);max_y=max_y.max(f[1]);
        for p in &samples[..i]{span=span.max(norm(sub(s.torso,p.torso)));}}
    if span>0.03{return Err(MovingTorso);}if max_x-min_x<0.60||max_y-min_y<0.60{return Err(Excitation);}
    let l=branch(&samples,true,span);let h=branch(&samples,false,span);
    if !l.excited||!h.excited{return Err(Excitation);}if l.fit.is_none()&&h.fit.is_none(){return Err(Range);}
    match(l.fit.filter(|f|passed(*f)),h.fit.filter(|f|passed(*f))){
        (None,None)=>Err(Residual),(Some(f),None)|(None,Some(f))=>Ok(f),
        (Some(a),Some(b))=>{if(a.offset_m-b.offset_m).abs()>=0.005&&(a.rms_m-b.rms_m).abs()<0.001{return Err(Ambiguous);}Ok(if a.rms_m<=b.rms_m{a}else{b})}
    }
}
#[cfg(test)]mod tests{
    use super::*;
    fn synthetic(d:f64,moving:bool,noise:bool,one_axis:bool)->String{
        let mut out=String::from("VRFUSION_NECK_FIT_V1\n");let pivot=[0.6,1.4,-0.5];
        for(i,(axis,angle))in [(0,0.),(0,0.7),(0,-0.7),(1,0.7),(1,-0.7),(0,0.9),(1,0.9),(1,-0.9),(0,-0.9)].into_iter().enumerate(){
            let a:f64=angle/2.;let axis=if one_axis{0}else{axis};let q=[a.cos(),if axis==0{a.sin()}else{0.},if axis==1{a.sin()}else{0.},0.];
            let(u,v)=terms(q,d<0.02);let mut eye=add(pivot,add(scale(u,d),v));if noise&&i==4{eye[0]+=0.09;}
            let torso=if moving&&i==4{0.05}else{0.};
            out.push_str(&format!("1 {} {:.12} {:.12} {:.12} {} 1 0 {:.15} {:.15} {:.15} 0\n",i+1,eye[0],eye[1],eye[2],torso,q[0],q[1],q[2]));
        }out
    }
    #[test]fn exact_both_model_branches(){for d in [0.0,0.003,0.01,0.02,0.021,0.09,0.15,0.25]{let f=fit(&synthetic(d,false,false,false)).unwrap();assert!((f.offset_m-d).abs()<1e-9);assert!(f.rms_m<1e-9);}}
    #[test]fn rejects_bad_provenance_shape_and_motion(){let raw=synthetic(0.09,false,false,false);assert_eq!(fit(raw.trim_end()),Err(Rejection::Invalid));assert_eq!(fit(&raw.replace("1 2 ","2 2 ")),Err(Rejection::Invalid));assert_eq!(fit(&raw.replace("1 2 ","1 1 ")),Err(Rejection::Invalid));assert_eq!(fit(&synthetic(0.09,true,false,false)),Err(Rejection::MovingTorso));assert_eq!(fit(&synthetic(0.09,false,false,true)),Err(Rejection::Excitation));assert!(fit(&synthetic(0.09,false,true,false)).is_err());assert!(fit(&synthetic(0.4,false,false,false)).is_err());}
}
