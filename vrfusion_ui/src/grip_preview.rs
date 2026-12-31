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
            ||input.offset_cm.iter().any(|v|!v.is_finite()||v.abs()>15.0){self.clear();return false;}
        self.input=input;true
    }
    pub(super) fn geometry(&self)->Option<Geometry>{
        if !self.enabled{return None;}
        let Input{offset_cm,axis,angle_deg,..}=self.input;
        if offset_cm[0].hypot(offset_cm[1]).hypot(offset_cm[2])>15.0{return None;}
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
