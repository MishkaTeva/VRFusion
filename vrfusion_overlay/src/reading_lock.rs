//! T5 local flat-panel correction only. The caller owns an explicit live
//! window lease and supplies a validated, read-only HMD orientation sample.
//! No global pose, projection, floor, input or renderer-frame timing claim.
const PI:f64=std::f64::consts::PI;
const MAX:f64=0.35*PI/180.;
const FADE:f64=0.25*PI/180.;
const QUIET:f64=0.06;
const DELIBERATE:f64=0.15;
const AGE:u64=100_000;
const GAP:u64=50_000;
#[derive(Clone,Copy,Debug)]
pub(crate) struct Q([f64;4]); // w,x,y,z; active device-to-standing rotation
impl Q{
    fn norm(a:[f64;4])->Option<Self>{
        let n=a.iter().map(|x|x*x).sum::<f64>().sqrt();
        (n.is_finite()&&n>0.).then(||Self(a.map(|x|x/n)))
    }
    fn dot(self,b:Self)->f64{self.0.iter().zip(b.0).map(|(x,y)|x*y).sum()}
    fn inverse(self)->Self{let [w,x,y,z]=self.0;Self([w,-x,-y,-z])}
    fn compose(self,b:Self)->Option<Self>{let [w,x,y,z]=self.0;let [a,b,c,d]=b.0;
        Self::norm([w*a-x*b-y*c-z*d,w*b+x*a+y*d-z*c,w*c-x*d+y*a+z*b,w*d+x*c-y*b+z*a])}
    fn angle(self)->f64{let [w,x,y,z]=self.0;2.*(x*x+y*y+z*z).sqrt().atan2(w.abs())}
    fn distance(self,b:Self)->f64{self.inverse().compose(b).map_or(f64::INFINITY,Self::angle)}
    fn blend(self,b:Self,t:f64)->Option<Self>{if t<=0.{return Some(self)}if t>=1.{return Some(b)}
        let sign=if self.dot(b)<0.{-1.}else{1.};Self::norm(std::array::from_fn(|i|(1.-t)*self.0[i]+t*sign*b.0[i]))}
    pub(crate) fn from_matrix(m:[[f32;4];3])->Option<Self>{
        if m.iter().flatten().any(|v|!v.is_finite()){return None;}
        let r:[[f64;3];3]=std::array::from_fn(|i|std::array::from_fn(|j|m[i][j] as f64));
        // Reject nonrotation, reflection, shear or scaled matrices. Never use
        // the tracked translation for this local panel transform.
        for (i,a) in r.iter().enumerate(){for (j,b) in r.iter().enumerate(){
            let dot=a.iter().zip(b).map(|(x,y)|x*y).sum::<f64>();
            if (dot-if i==j{1.}else{0.}).abs()>0.002{return None;}
        }}
        let [[a,b,c],[d,e,f],[g,h,i]]=r;let det=a*(e*i-f*h)-b*(d*i-f*g)+c*(d*h-e*g);
        if (det-1.).abs()>0.003{return None;}
        let trace=a+e+i;
        let q=if trace>0.{let s=2.*(trace+1.).sqrt();[s/4.,(h-f)/s,(c-g)/s,(d-b)/s]}
            else if a>e&&a>i{let s=2.*(1.+a-e-i).sqrt();[(h-f)/s,s/4.,(b+d)/s,(c+g)/s]}
            else if e>i{let s=2.*(1.+e-a-i).sqrt();[(c-g)/s,(b+d)/s,s/4.,(f+h)/s]}
            else{let s=2.*(1.+i-a-e).sqrt();[(d-b)/s,(c+g)/s,(f+h)/s,s/4.]};
        Self::norm(q)
    }
    fn rotation(self)->[[f64;3];3]{let [w,x,y,z]=self.0;
        [[1.-2.*(y*y+z*z),2.*(x*y-w*z),2.*(x*z+w*y)],
         [2.*(x*y+w*z),1.-2.*(x*x+z*z),2.*(y*z-w*x)],
         [2.*(x*z-w*y),2.*(y*z+w*x),1.-2.*(x*x+y*y)]]}
}
#[derive(Clone,Copy,Debug)]
pub(crate) struct Sample{pub orientation:Q,pub speed:f64,pub at_us:u64}
// Local display state only: Ready means the existing quiet ramp has
// settled, not that physical stabilization or a compositor is verified.
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) enum Activity{#[default]Acquiring,Following,Ready,Retired}
#[derive(Default)]
pub(crate) struct Filter{raw:Option<Q>,low:Option<Q>,at:u64,quiet:u64,last_now:u64,fault:bool,activity:Activity}
fn smooth(x:f64)->f64{let c=x.clamp(0.,1.);c*c*(3.-2.*c)}
impl Filter{
    pub(crate) fn reset_window(&mut self){if !self.fault{*self=Self::default();}}
    pub(crate) fn retired(&self)->bool{self.fault}
    pub(crate) fn activity(&self)->Activity{self.activity}
    pub(crate) fn retire(&mut self){self.fault=true;self.raw=None;self.low=None;self.activity=Activity::Retired;}
    fn fail(&mut self)->Option<Q>{self.retire();None}
    // Timestamps are local monotonic query-completion observations, not
    // sensor capture or compositor timestamps. Missing/stale/gapped samples
    // retire this explicit launch; closing a healthy window allows a new
    // intentional chord to begin a completely new filter.
    pub(crate) fn update(&mut self,s:Option<Sample>,now:u64)->Option<Q>{
        if self.fault{return None;}
        let Some(s)=s else{return self.fail()};
        if now<self.last_now||now.checked_sub(s.at_us).is_none_or(|a|a>=AGE)||!s.speed.is_finite()||s.speed<0.
            ||(s.orientation.dot(s.orientation)-1.).abs()>1e-9{return self.fail();}
        self.last_now=now;
        let q=s.orientation;
        let (Some(raw),Some(low))=(self.raw,self.low) else{self.raw=Some(q);self.low=Some(q);self.at=s.at_us;self.quiet=s.at_us;return None;};
        let Some(dt)=s.at_us.checked_sub(self.at) else{return self.fail()};
        if dt==0||dt>GAP||now.checked_sub(self.at).is_none_or(|a|a>=AGE){return self.fail();}
        let seconds=dt as f64/1e6;
        let speed=(raw.distance(q)/seconds).max(s.speed);let excursion=low.distance(q);
        self.raw=Some(q);self.at=s.at_us;
        if !speed.is_finite()||!excursion.is_finite()||speed>=DELIBERATE||excursion>=MAX{
            self.low=Some(q);self.quiet=s.at_us;self.activity=Activity::Following;return None;
        }
        let Some(filtered)=low.blend(q,-(-2.*PI*1.5*seconds).exp_m1()) else{return self.fail()};
        self.low=Some(filtered);let error=q.distance(filtered);
        if !error.is_finite()||error>=MAX{self.low=Some(q);self.quiet=s.at_us;self.activity=Activity::Following;return None;}
        let elapsed=s.at_us.saturating_sub(self.quiet);
        let ramp=smooth(elapsed.saturating_sub(100_000) as f64/150_000.);
        // Show only a state supported by the same validated samples used
        // for the original filter. A quiet zero-error sample is healthy.
        self.activity=if speed>=QUIET||excursion>=FADE{
            Activity::Following
        }else if elapsed<250_000{
            Activity::Acquiring
        }else{
            Activity::Ready
        };
        let attenuation=(1.-smooth((speed-QUIET)/(DELIBERATE-QUIET)))*(1.-smooth((excursion-FADE)/(MAX-FADE)))*ramp;
        if attenuation<=0.||error<1e-12{return None;}
        let Some(delta)=q.blend(filtered,attenuation).and_then(|v|q.inverse().compose(v)) else{return self.fail()};
        if delta.angle()>MAX{return self.fail();}Some(delta)
    }
}
// Compose a *bounded local correction* with the exact normal head-relative
// panel transform. Preserve its distance, neither read nor apply HMD world
// translation, and never write tracking pose or projection.
pub(crate) fn panel_matrix(correction:Option<Q>)->[[f32;4];3]{
    let Some(q)=correction else{return [[1.,0.,0.,0.],[0.,1.,0.,0.],[0.,0.,1.,-1.10]];};
    let r=q.rotation();std::array::from_fn(|i|[r[i][0] as f32,r[i][1] as f32,r[i][2] as f32,(-1.10*r[i][2]) as f32])
}
#[cfg(test)] mod tests{
    use super::*;
    fn yaw(a:f64)->Q{Q([(a/2.).cos(),0.,(a/2.).sin(),0.])}
    fn sample(a:f64,speed:f64,at:u64)->Option<Sample>{Some(Sample{orientation:yaw(a),speed,at_us:at})}
    #[test]fn pure_noise_reduced_and_deliberate_identity(){
        let mut f=Filter::default();let mut raw_energy=0.;let mut corrected_energy=0.;let mut active=0;
        for k in 0..1000{let t=k as f64*0.01;let a=0.2*PI/180.*(8.*PI*t).sin();let speed=(0.2*PI/180.*8.*PI*(8.*PI*t).cos()).abs();let at=1+k*10_000;
            let d=f.update(sample(a,speed,at),at);if k>100{raw_energy+=a*a;let corrected=d.map_or(yaw(a),|v|{active+=1;assert!(v.angle()<=MAX);yaw(a).compose(v).unwrap()});corrected_energy+=corrected.angle().powi(2);}
        }
        assert!(active>500&&corrected_energy<raw_energy*0.8&&!f.retired());
        assert!(f.update(sample(0.1,0.26,10_000_001),10_000_001).is_none());assert!(!f.retired());
    }
    #[test]fn actual_nominal_overlay_cadence_and_world_basis(){
        let base=Q::norm([0.72,0.3,-0.5,0.1]).unwrap();let mut f=Filter::default();let mut raw_energy=0.;let mut corrected_energy=0.;
        for k in 0..400{let t=k as f64*0.033;let a=0.2*PI/180.*(8.*PI*t).sin();let q=base.compose(yaw(a)).unwrap();let speed=(0.2*PI/180.*8.*PI*(8.*PI*t).cos()).abs();let at=1+k*33_000;
            let d=f.update(Some(Sample{orientation:q,speed,at_us:at}),at);if k>30{raw_energy+=a*a;let corrected=d.map_or(q,|delta|{assert!(delta.angle()<=MAX);q.compose(delta).unwrap()});corrected_energy+=base.distance(corrected).powi(2);}
        }
        assert!(!f.retired()&&corrected_energy<raw_energy*0.85);
        f.reset_window();assert!(f.update(sample(0.,0.,20_000_000),20_000_000).is_none()&&!f.retired());
    }
    #[test]fn strict_fault_no_resurrection(){let mut f=Filter::default();assert!(f.update(sample(0.,0.,1),1).is_none());assert!(f.update(sample(0.,0.,50_002),50_002).is_none()&&f.retired());f.reset_window();assert!(f.retired());assert!(f.update(sample(0.,0.,50_003),50_003).is_none());
        let mut f=Filter::default();assert!(f.update(sample(0.,0.,1),100_001).is_none()&&f.retired());let mut f=Filter::default();assert!(f.update(None,2).is_none()&&f.retired());}
    #[test]fn display_activity_tracks_warmup_motion_reacquisition_and_fault(){
        let mut f=Filter::default();
        assert_eq!(f.activity(),Activity::Acquiring);
        let mut at=1;
        assert!(f.update(sample(0.,0.,at),at).is_none());
        for _ in 0..7{
            at+=33_000;assert!(f.update(sample(0.,0.,at),at).is_none());
            assert_eq!(f.activity(),Activity::Acquiring);
        }
        at+=33_000;assert!(f.update(sample(0.,0.,at),at).is_none());
        assert_eq!(f.activity(),Activity::Ready); // settled, exact identity needs no delta
        at+=33_000;assert!(f.update(sample(0.1,0.2,at),at).is_none());
        assert_eq!(f.activity(),Activity::Following);assert!(!f.retired());
        for _ in 0..7{
            at+=33_000;assert!(f.update(sample(0.1,0.,at),at).is_none());
            assert_eq!(f.activity(),Activity::Acquiring);
        }
        at+=33_000;assert!(f.update(sample(0.1,0.,at),at).is_none());
        assert_eq!(f.activity(),Activity::Ready);
        f.reset_window();assert_eq!(f.activity(),Activity::Acquiring);
        assert!(f.update(None,at+1).is_none());assert_eq!(f.activity(),Activity::Retired);
        f.reset_window();assert_eq!(f.activity(),Activity::Retired);
    }
    #[test]fn exact_matrix_basis_and_rejections(){let q=yaw(MAX*0.5);let m=panel_matrix(Some(q));let round=Q::from_matrix(m).unwrap();assert!(round.distance(q)<1e-6);assert!((m[0][3] as f64+1.10*(MAX*0.5).sin()).abs()<1e-7);
        let a=panel_matrix(None);assert_eq!(a,[[1.,0.,0.,0.],[0.,1.,0.,0.],[0.,0.,1.,-1.10]]);
        let mut bad=a;bad[0][0]=-1.;assert!(Q::from_matrix(bad).is_none());bad=a;bad[0][1]=0.1;assert!(Q::from_matrix(bad).is_none());bad=a;bad[1][3]=f32::NAN;assert!(Q::from_matrix(bad).is_none());}
}
