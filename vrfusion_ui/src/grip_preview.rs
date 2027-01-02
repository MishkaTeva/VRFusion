//! R2 manual synthetic grip geometry. Same explicit 15 cm / 30 degree
//! bounds as the native reference; no controller input, pose submission,
//! profile persistence, driver command or physical calibration authority.
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub(super) enum Hand { #[default] Left, Right }
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub(super) enum Axis { #[default] X, Y, Z }
#[derive(Clone,Copy,Debug,Default,PartialEq)]
pub(super) struct Input {
    pub hand:Hand,
    pub offset_cm:[f64;3],
    pub axis:Axis,
    pub angle_deg:f64,
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub(super) struct Geometry {
    pub offset_cm:[f64;3],
    pub forward:[f64;3],
    pub up:[f64;3],
}
const OFFSET_LIMIT_CM:f64=15.0;
#[derive(Clone,Copy,Debug,PartialEq)]
pub(super) struct OffsetBudget {
    pub length_cm:f64,
    pub remaining_cm:f64,
}
impl OffsetBudget {
    pub fn from_offset(offset:[f64;3])->Option<Self>{
        if offset.iter().any(|v|!v.is_finite()||v.abs()>OFFSET_LIMIT_CM){return None;}
        let length_cm=offset[0].hypot(offset[1]).hypot(offset[2]);
        Some(Self{length_cm,remaining_cm:OFFSET_LIMIT_CM-length_cm})
    }
    pub fn exceeds(self)->bool{self.remaining_cm<0.0}
}

#[derive(Default)]
pub(super) struct Draft {enabled:bool,input:Input}
impl Draft {
    pub(super) fn enabled(&self)->bool {self.enabled}
    pub(super) fn input(&self)->Input {self.input}
    pub(super) fn clear(&mut self){*self=Self::default();}
    pub(super) fn reconcile(&mut self,allowed:bool){if !allowed{self.clear();}}
    pub(super) fn open(&mut self,allowed:bool)->bool{self.clear();self.enabled=allowed;allowed}
    pub(super) fn edit(&mut self,allowed:bool,input:Input)->bool{
        if !allowed||!self.enabled||!input.angle_deg.is_finite()||input.angle_deg.abs()>30.0
            ||OffsetBudget::from_offset(input.offset_cm).is_none(){self.clear();return false;}
        self.input=input;true
    }
    pub(super) fn offset_budget(&self)->Option<OffsetBudget>{
        self.enabled.then(||OffsetBudget::from_offset(self.input.offset_cm)).flatten()
    }
    // Explicit editor action only. Keep direction and all non-offset fields,
    // leaving a tiny numerical margin so the recalculated norm never fails
    // the original 15 cm gate because of floating-point boundary rounding.
    pub(super) fn fit_offset(&mut self,allowed:bool)->bool{
        self.reconcile(allowed);
        let Some(budget)=self.offset_budget().filter(|b|b.exceeds())else{return false;};
        let factor=(OFFSET_LIMIT_CM-1e-12)/budget.length_cm;
        let mut next=self.input;
        next.offset_cm=next.offset_cm.map(|v|v*factor);
        if !OffsetBudget::from_offset(next.offset_cm).is_some_and(|b|!b.exceeds()){return false;}
        self.input=next;true
    }
    pub(super) fn zero_offset(&mut self,allowed:bool)->bool{
        self.reconcile(allowed);
        if !self.enabled{return false;}
        self.input.offset_cm=[0.0;3];true
    }
    pub(super) fn geometry(&self)->Option<Geometry>{
        if self.offset_budget()?.exceeds(){return None;}
        let Input{offset_cm,axis,angle_deg,..}=self.input;
        // Right-handed hand-local frame: forward -Z, up +Y. Rotation is
        // explicitly a single axis, not an ambiguous Euler order.
        let (s,c)=angle_deg.to_radians().sin_cos();
        let (forward,up)=match axis{
            Axis::X=>([0.0,s,-c],[0.0,c,s]),
            Axis::Y=>([-s,0.0,-c],[0.0,1.0,0.0]),
            Axis::Z=>([0.0,0.0,-1.0],[-s,c,0.0]),
        };
        Some(Geometry{offset_cm,forward,up})
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn dot(a:[f64;3],b:[f64;3])->f64{a.into_iter().zip(b).map(|(x,y)|x*y).sum()}
    #[test]
    fn all_single_axis_angles_preserve_orthogonal_unit_axes_and_exact_offset(){
        let mut d=Draft::default();assert!(d.geometry().is_none());assert!(!d.open(false));assert!(d.open(true));
        for hand in [Hand::Left,Hand::Right]{for axis in [Axis::X,Axis::Y,Axis::Z]{for angle in -60..=60{
            let input=Input{hand,axis,angle_deg:angle as f64/2.,offset_cm:[9.,12.,0.]};
            assert!(d.edit(true,input));let g=d.geometry().unwrap();
            assert_eq!(g.offset_cm,input.offset_cm);assert!((dot(g.forward,g.forward)-1.).abs()<1e-14);
            assert!((dot(g.up,g.up)-1.).abs()<1e-14);assert!(dot(g.forward,g.up).abs()<1e-14);
            match axis{Axis::X=>assert!((g.forward[1].atan2(-g.forward[2]).to_degrees()-input.angle_deg).abs()<1e-12),
                Axis::Y=>assert!(((-g.forward[0]).atan2(-g.forward[2]).to_degrees()-input.angle_deg).abs()<1e-12),
                Axis::Z=>assert!(((-g.up[0]).atan2(g.up[1]).to_degrees()-input.angle_deg).abs()<1e-12)}
        }}}
    }
    #[test]
    fn explicit_fit_preserves_direction_and_angle_without_automatic_clamping(){
        let mut d=Draft::default();assert!(!d.fit_offset(true));assert!(d.offset_budget().is_none());d.open(true);
        for x in [-15.,0.,15.]{for y in [-15.,0.,15.]{for z in [-15.,0.,15.]{
            let original=Input{hand:Hand::Right,axis:Axis::Z,angle_deg:17.5,offset_cm:[x,y,z]};
            assert!(d.edit(true,original));let b=d.offset_budget().unwrap();
            assert_eq!(d.input(),original); // editing alone never changes direction/length
            if !b.exceeds(){
                assert!(!d.fit_offset(true));assert_eq!(d.input(),original);
                assert!(d.geometry().is_some());continue;
            }
            assert!(d.geometry().is_none());assert!(d.fit_offset(true));
            let corrected=d.input();let norm=d.offset_budget().unwrap();
            assert!(norm.length_cm<=15.0&&norm.length_cm>14.999999);
            assert!(!norm.exceeds());
            assert_eq!((corrected.hand,corrected.axis,corrected.angle_deg),(original.hand,original.axis,original.angle_deg));
            let factor=norm.length_cm/b.length_cm;
            for k in 0..3{assert!((corrected.offset_cm[k]-original.offset_cm[k]*factor).abs()<1e-12);}
            assert!(d.geometry().is_some());assert!(!d.fit_offset(true));
        }}}
        let exact=Input{offset_cm:[9.,12.,0.],..Default::default()};
        assert!(d.edit(true,exact));assert_eq!(d.offset_budget().unwrap().remaining_cm,0.0);
        assert!(!d.fit_offset(true));assert_eq!(d.input(),exact);
    }
    #[test]
    fn zero_offset_preserves_orientation_and_lost_scope_cannot_reopen(){
        let mut d=Draft::default();assert!(!d.zero_offset(true));d.open(true);
        let i=Input{hand:Hand::Right,axis:Axis::Y,angle_deg:-22.,offset_cm:[12.,12.,-8.]};
        assert!(d.edit(true,i));assert!(d.offset_budget().unwrap().exceeds());
        assert!(d.zero_offset(true));assert_eq!(d.input(),Input{offset_cm:[0.;3],..i});
        assert_eq!(d.offset_budget().unwrap().remaining_cm,15.0);assert!(d.geometry().is_some());
        assert!(d.edit(true,i));assert!(!d.fit_offset(false));assert!(!d.enabled()&&d.offset_budget().is_none());
        assert!(d.open(true));assert!(d.edit(true,i));assert!(!d.zero_offset(false));assert!(!d.enabled());
    }
    #[test]
    fn no_mirroring_clamp_or_stale_preview(){
        let mut d=Draft::default();assert!(d.open(true));
        let mut i=Input{offset_cm:[15.,15.,0.],..Default::default()};assert!(d.edit(true,i));assert!(d.geometry().is_none());
        i.offset_cm=[0.,0.,-15.];assert!(d.edit(true,i));let left=d.geometry().unwrap();i.hand=Hand::Right;
        assert!(d.edit(true,i));assert_eq!(left,d.geometry().unwrap());
        i.angle_deg=30.01;assert!(!d.edit(true,i));assert!(d.geometry().is_none());
        assert!(d.open(true));i.angle_deg=0.;i.offset_cm=[0.,f64::NAN,0.];assert!(!d.edit(true,i));
        assert!(d.open(true));d.reconcile(false);d.reconcile(true);assert!(!d.enabled());assert_eq!(d.input(),Input::default());
    }
}
