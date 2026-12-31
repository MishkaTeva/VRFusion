//! Read-only OpenVR pose query for a local panel. Exact ABI from Valve OpenVR
//! v2.15.6 headers/openvr_capi.h (IVRSystem_026 slot 12). No compositor focus,
//! tracking-space changes, rendering pose, or physical capture timestamps.
use super::{VrOverlayApi,FnVRGetGenericInterface,HmdMatrix34,vtable_slot,reading_lock::{Q,Sample}};
use std::{time::Instant,cell::Cell};
const SYSTEM_VERSION:&[u8]=b"FnTable:IVRSystem_026\0";
const GET_POSE_SLOT:usize=12;
const GET_ORIGIN_SLOT:usize=14;
const STANDING:i32=1;
const RUNNING_OK:i32=200;
#[repr(C)]
struct Pose{matrix:HmdMatrix34,velocity:[f32;3],angular:[f32;3],result:i32,valid:u8,connected:u8,padding:[u8;2]}
type FnGetPose=unsafe extern "system" fn(i32,f32,*mut Pose,u32);
type FnGetOrigin=unsafe extern "system" fn()->HmdMatrix34;
const _:()=assert!(std::mem::size_of::<Pose>()==80&&std::mem::align_of::<Pose>()==4);
impl Pose{
    fn decode(&self,at_us:u64)->Option<Sample>{
        if self.valid!=1||self.connected!=1||self.result!=RUNNING_OK||self.velocity.iter().chain(self.angular.iter()).any(|x|!x.is_finite()){return None;}
        let speed=self.angular.iter().map(|&x|(x as f64).powi(2)).sum::<f64>().sqrt();
        Some(Sample{orientation:Q::from_matrix(self.matrix.m)?,speed,at_us})
    }
}
pub(crate) struct Source{get:FnGetPose,origin:FnGetOrigin,reference:Cell<Option<[[f32;4];3]>>,start:Instant}
impl Source{
    pub(crate) fn load(vr:&VrOverlayApi)->Option<Self>{unsafe{
        let get:FnVRGetGenericInterface=vr._dll.symbol(b"VR_GetGenericInterface\0")?;
        let mut err=0;let table=get(SYSTEM_VERSION.as_ptr(),&mut err);
        if table.is_null()||err!=0{return None;}
        Some(Self{get:vtable_slot(table,GET_POSE_SLOT)?,origin:vtable_slot(table,GET_ORIGIN_SLOT)?,reference:Cell::new(None),start:Instant::now()})
    }}
    fn clock(&self)->u64{(self.start.elapsed().as_micros().min(u64::MAX as u128-1) as u64)+1}
    pub(crate) fn sample(&self)->(Option<Sample>,u64){
        // HMD tracked device index 0, count=1, prediction=0. Standing space
        // is only used to derive an orientation delta in the HMD basis; the
        // absolute translation is validated but never applied to the panel.
        let mut p:Pose=unsafe{std::mem::zeroed()};let before=self.clock();
        let origin_before=unsafe{(self.origin)()}.m;
        unsafe{(self.get)(STANDING,0.,&mut p,1)};
        let origin_after=unsafe{(self.origin)()}.m;
        let at=self.clock();
        // Detect even a calibration-origin change around the query or while
        // the menu was hidden. The matrix is never used to set tracking space.
        let origin_ok=Q::from_matrix(origin_before).is_some()&&origin_before==origin_after
            &&self.reference.get().is_none_or(|old|old==origin_before);
        if origin_ok&&self.reference.get().is_none(){self.reference.set(Some(origin_before));}
        let s=if origin_ok&&at.checked_sub(before).is_some_and(|d|d<=10_000){p.decode(at)}else{None};
        (s,self.clock())
    }
}
#[cfg(test)] mod tests{
    use super::*;
    fn valid()->Pose{Pose{matrix:HmdMatrix34{m:[[1.,0.,0.,5.],[0.,1.,0.,2.],[0.,0.,1.,8.]]},velocity:[0.;3],angular:[0.03,0.04,0.],result:200,valid:1,connected:1,padding:[0;2]}}
    #[test]fn official_layout_and_flags(){assert_eq!(std::mem::offset_of!(Pose,matrix),0);assert_eq!(std::mem::offset_of!(Pose,velocity),48);assert_eq!(std::mem::offset_of!(Pose,angular),60);assert_eq!(std::mem::offset_of!(Pose,result),72);assert_eq!(std::mem::offset_of!(Pose,valid),76);assert_eq!(std::mem::offset_of!(Pose,connected),77);
        let mut p=valid();assert!((p.decode(11).unwrap().speed-0.05).abs()<1e-8);p.valid=2;assert!(p.decode(11).is_none());p=valid();p.connected=0;assert!(p.decode(11).is_none());p=valid();p.result=201;assert!(p.decode(11).is_none());p=valid();p.angular[0]=f32::INFINITY;assert!(p.decode(11).is_none());p=valid();p.matrix.m[0][0]=-1.;assert!(p.decode(11).is_none());}
    unsafe extern "system" fn fake(origin:i32,predicted:f32,p:*mut Pose,count:u32){assert_eq!((origin,predicted,count),(1,0.,1));unsafe{p.write(valid())};}
    unsafe extern "system" fn origin()->HmdMatrix34{HmdMatrix34{m:[[1.,0.,0.,0.],[0.,1.,0.,0.],[0.,0.,1.,0.]]}}
    #[test]fn actual_ffi_signature_and_query_bracket(){let s=Source{get:fake,origin,reference:Cell::new(None),start:Instant::now()};let (sample,now)=s.sample();assert!(sample.is_some_and(|v|now>=v.at_us));
        let mut shifted=unsafe{origin()}.m;shifted[0][3]=0.001;s.reference.set(Some(shifted));assert!(s.sample().0.is_none());}
}
