//! Compiles the real overlay texture contract and F7 presenter on any host.
//! No SteamVR runtime, fake capture, GPU or network endpoint.
#[path = "../src/texture_backend.rs"]
mod texture_backend;
#[path = "../src/silhouette_preview.rs"]
mod silhouette_preview;
use silhouette_preview::*;
use texture_backend::TextureBackend;
use std::{cell::{Cell, RefCell}, time::{Duration, Instant}};

#[derive(Default)]
struct Backend {
    calls: RefCell<Vec<&'static str>>,
    image: RefCell<Vec<u8>>,
    dimensions: Cell<(u32,u32)>,
    visible: Cell<bool>,
    alpha: Cell<f32>,
    generation: Cell<u64>,
    failure: Cell<Option<&'static str>>,
    bump_on: Cell<Option<&'static str>>,
}
impl Backend {
    fn call(&self, name: &'static str) -> i32 {
        self.calls.borrow_mut().push(name);
        if self.bump_on.get() == Some(name) { self.bump_on.set(None); self.generation.set(self.generation.get()+1); }
        if self.failure.get() == Some(name) { 1 } else { 0 }
    }
    fn take(&self) -> Vec<&'static str> { std::mem::take(&mut *self.calls.borrow_mut()) }
    fn pixel(&self, x: usize, y: usize) -> [u8;4] {
        let i=(y*PREVIEW_W+x)*4;
        self.image.borrow()[i..i+4].try_into().unwrap()
    }
}
impl TextureBackend for Backend {
    fn generation(&self) -> u64 { self.generation.get() }
    fn upload(&self, h:u64, rgba:&[u8],w:u32,height:u32)->i32 {
        assert_eq!(h,7); let code=self.call("upload");
        if code==0 { *self.image.borrow_mut()=rgba.to_vec(); self.dimensions.set((w,height)); }
        code
    }
    fn alpha(&self,h:u64,value:f32)->i32 { assert_eq!(h,7); let code=self.call(if value==0.0 {"alpha0"} else {"alpha1"});if code==0{self.alpha.set(value)}code }
    fn show(&self,h:u64)->i32 { assert_eq!(h,7);let code=self.call("show");if code==0{self.visible.set(true)}code }
    fn hide(&self,h:u64)->i32 { assert_eq!(h,7);let code=self.call("hide");if code==0{self.visible.set(false)}code }
    fn clear(&self,h:u64)->i32 { assert_eq!(h,7);let code=self.call("clear");if code==0{self.image.borrow_mut().clear()}code }
}
// Deterministic clock adapter for synchronous fixture calls.
trait TickAt { fn tick(&mut self,current:Current,receipt:Option<&Receipt<'_>>,now:Instant)->Presentation; }
impl<B:TextureBackend> TickAt for Preview<'_,B> {
    fn tick(&mut self,current:Current,receipt:Option<&Receipt<'_>>,now:Instant)->Presentation {
        self.tick_with_clock(||current,receipt,||now)
    }
}
const SCOPE: Scope=Scope{owner:11,epoch:12,lease:13};
fn lease(at:Instant)->Lease{Lease{scope:SCOPE,opened:at,expires:at+Duration::from_secs(2)}}
fn current(sequence:u64)->Current{Current::Exact{scope:SCOPE,sequence}}
fn receipt(at:Instant,sequence:u64,mask:&[u8])->Receipt<'_>{Receipt{scope:SCOPE,sequence,captured:at,mask}}
fn sample()->[u8;150]{let mut b=[0;150];b[0]=0b10000001;b[5]=1;b[149]=0x80;b}
fn open<'a>(b:&'a Backend,at:Instant)->Preview<'a,Backend>{let p=Preview::open(b,7,lease(at),true,at).unwrap();assert_eq!(b.take(),["alpha0","hide","clear"]);p}
#[test]
fn exact_mask_maps_to_rgba_layer_no_invented_cells() {
    let at=Instant::now();let b=Backend::default();let mut p=open(&b,at);let mask=sample();let r=receipt(at,1,&mask);
    assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Visible);
    assert_eq!(b.take(),["upload","alpha1","show"]);
    assert_eq!(b.dimensions.get(),(PREVIEW_W as u32,PREVIEW_H as u32));
    assert!(b.visible.get());assert_eq!(b.alpha.get(),1.0);
    let occupied=[80,200,225,255];let none=[8,10,16,255];
    for y in 0..30 {for x in 0..40 {for dy in 0..4{for dx in 0..4 {
        assert_eq!(b.pixel(2+x*4+dx,18+y*4+dy),if [(0,0),(7,0),(0,1),(39,29)].contains(&(x,y)){occupied}else{none});
    }}}}
    assert!(b.image.borrow()[..PREVIEW_W*18*4].chunks_exact(4).any(|p|p==[255,210,120,255]));
    assert_eq!(p.tick(current(1),Some(&r),at+Duration::from_millis(1)),Presentation::Visible);
    assert!(b.take().is_empty());
}
#[test]
fn explicit_opt_in_and_bounded_lease() {
    let at=Instant::now();let b=Backend::default();
    assert!(matches!(Preview::open(&b,7,lease(at),false,at),Err(OpenError::InvalidInput)));
    assert!(matches!(Preview::open(&b,0,lease(at),true,at),Err(OpenError::InvalidInput)));
    assert!(matches!(Preview::open(&b,7,Lease{expires:at,..lease(at)},true,at),Err(OpenError::InvalidInput)));
    assert!(matches!(Preview::open(&b,7,Lease{expires:at+Duration::from_secs(31),..lease(at)},true,at),Err(OpenError::InvalidInput)));
    assert!(matches!(Preview::open(&b,7,Lease{scope:Scope{owner:0,..SCOPE},..lease(at)},true,at),Err(OpenError::InvalidInput)));
    assert!(b.take().is_empty());
    let mut p=open(&b,at);let mask=sample();let r=receipt(at,1,&mask);
    assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Visible);b.take();
    assert_eq!(p.tick(current(1),Some(&r),at+Duration::from_secs(2)),Presentation::Hidden);
    assert_eq!(b.take(),["alpha0","hide","clear"]);
    assert!(b.image.borrow().is_empty());assert!(!b.visible.get());
    let later=receipt(at+Duration::from_secs(2),2,&mask);
    assert_eq!(p.tick(current(2),Some(&later),at+Duration::from_secs(2)),Presentation::Hidden);assert!(b.take().is_empty());
}
#[test]
fn invalid_or_ambiguous_evidence_never_uploads_or_resurrects() {
    let at=Instant::now();let mask=sample();
    for bad_current in [Current::Missing,Current::Ambiguous,current(0),Current::Exact{scope:Scope{owner:10,..SCOPE},sequence:1},Current::Exact{scope:Scope{epoch:10,..SCOPE},sequence:1},Current::Exact{scope:Scope{lease:10,..SCOPE},sequence:1}] {
        let b=Backend::default();let mut p=open(&b,at);let r=receipt(at,1,&mask);
        assert_eq!(p.tick(bad_current,Some(&r),at),Presentation::Hidden);
        assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Hidden);assert!(b.take().is_empty());
    }
    let short=[1;149];let long=[1;151];let empty=[0;150];
    for bad in [&short[..],&long[..],&empty[..]] {
        let b=Backend::default();let mut p=open(&b,at);
        assert_eq!(p.tick(current(1),Some(&receipt(at,1,bad)),at),Presentation::Hidden);assert!(b.take().is_empty());
    }
    for bad in [Receipt{scope:Scope{owner:10,..SCOPE},..receipt(at,1,&mask)},receipt(at,2,&mask),receipt(at+Duration::from_millis(1),1,&mask),receipt(at-Duration::from_millis(1),1,&mask)] {
        let b=Backend::default();let mut p=open(&b,at);
        assert_eq!(p.tick(current(1),Some(&bad),at),Presentation::Hidden);assert!(b.take().is_empty());
    }
}
#[test]
fn exact_freshness_boundary_and_close_clear_visible_layer() {
    let at=Instant::now();let mask=sample();let b=Backend::default();let mut p=open(&b,at);let r=receipt(at,1,&mask);
    assert_eq!(p.tick(current(1),Some(&r),at+Duration::from_millis(99)),Presentation::Visible);b.take();
    assert_eq!(p.tick(current(1),Some(&r),at+Duration::from_millis(100)),Presentation::Hidden);assert_eq!(b.take(),["alpha0","hide","clear"]);
    let next=receipt(at+Duration::from_millis(101),2,&mask);assert_eq!(p.tick(current(2),Some(&next),next.captured),Presentation::Hidden);
    let b2=Backend::default();let mut p2=open(&b2,at);assert_eq!(p2.tick(current(1),Some(&r),at),Presentation::Visible);b2.take();
    assert_eq!(p2.close(),Presentation::Hidden);assert_eq!(b2.take(),["alpha0","hide","clear"]);assert!(b2.image.borrow().is_empty());
    let b3=Backend::default();let mut p3=open(&b3,at);assert_eq!(p3.tick(current(1),Some(&r),at),Presentation::Visible);b3.take();drop(p3);assert_eq!(b3.take(),["alpha0","hide","clear"]);
}
#[test]
fn sequence_payload_capture_and_clock_rollback_retire_lease() {
    let at=Instant::now();let mask=sample();let r=receipt(at,5,&mask);let mut changed=mask;changed[0]^=1;
    for bad in [receipt(at,4,&mask),receipt(at,5,&changed),receipt(at+Duration::from_millis(1),5,&mask)] {
        let b=Backend::default();let mut p=open(&b,at);assert_eq!(p.tick(current(5),Some(&r),at),Presentation::Visible);b.take();
        assert_eq!(p.tick(current(bad.sequence),Some(&bad),at+Duration::from_millis(2)),Presentation::Hidden);assert_eq!(b.take(),["alpha0","hide","clear"]);
    }
    let b=Backend::default();let mut p=open(&b,at);assert_eq!(p.tick(current(5),Some(&r),at+Duration::from_millis(5)),Presentation::Visible);b.take();
    assert_eq!(p.tick(current(5),Some(&r),at+Duration::from_millis(4)),Presentation::Hidden);assert_eq!(b.take(),["alpha0","hide","clear"]);
    let b=Backend::default();let mut p=open(&b,at);let recent=receipt(at+Duration::from_millis(6),5,&mask);assert_eq!(p.tick(current(5),Some(&recent),recent.captured),Presentation::Visible);b.take();
    assert_eq!(p.tick(current(6),Some(&receipt(at+Duration::from_millis(5),6,&mask)),recent.captured),Presentation::Hidden);assert_eq!(b.take(),["alpha0","hide","clear"]);
}
#[test]
fn new_receipt_replaces_old_and_device_generation_requires_fresh_upload() {
    let at=Instant::now();let b=Backend::default();let mut p=open(&b,at);let mask=sample();let r=receipt(at,1,&mask);
    assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Visible);b.take();
    let mut next_mask=[0;150];next_mask[0]=2;let later=at+Duration::from_millis(10);let next=receipt(later,2,&next_mask);
    assert_eq!(p.tick(current(2),Some(&next),later),Presentation::Visible);assert_eq!(b.take(),["alpha0","hide","clear","upload","alpha1","show"]);
    assert_eq!(b.pixel(2,18),[8,10,16,255]);assert_eq!(b.pixel(6,18),[80,200,225,255]);
    b.generation.set(1);assert_eq!(p.tick(current(2),Some(&next),later),Presentation::Visible);assert_eq!(b.take(),["alpha0","hide","clear","upload","alpha1","show"]);
    assert_eq!(p.tick(current(2),None,later),Presentation::Hidden);assert_eq!(b.take(),["alpha0","hide","clear"]);
}
#[test]
fn backend_failures_retire_and_suppression_error_retries_without_upload() {
    let at=Instant::now();let mask=sample();let r=receipt(at,1,&mask);
    for fail in ["upload","alpha1","show"] {
        let b=Backend::default();let mut p=open(&b,at);b.failure.set(Some(fail));
        assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Hidden);
        assert!(b.take().ends_with(&["alpha0","hide","clear"]));assert!(!b.visible.get());assert!(b.image.borrow().is_empty());
        b.failure.set(None);assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Hidden);assert!(b.take().is_empty());
    }
    for fail in ["alpha0","hide","clear"] {
        let b=Backend::default();let mut p=open(&b,at);assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Visible);b.take();b.failure.set(Some(fail));
        assert_eq!(p.tick(Current::Ambiguous,None,at),Presentation::SuppressionFailed);assert_eq!(b.take(),["alpha0","hide","clear"]);
        b.failure.set(None);assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Hidden);assert_eq!(b.take(),["alpha0","hide","clear"]);assert!(b.image.borrow().is_empty());
    }
    let b=Backend::default();b.failure.set(Some("hide"));assert!(matches!(Preview::open(&b,7,lease(at),true,at),Err(OpenError::SuppressionFailed)));assert!(b.take().iter().all(|c|*c!="upload"&&*c!="show"));
}

#[test]
fn expired_during_upload_is_never_shown_and_owner_revoke_clears() {
    let at=Instant::now();let b=Backend::default();let mut p=open(&b,at);let mask=sample();let r=receipt(at,1,&mask);
    // Initial check and pre-upload are fresh, then simulated blocking upload
    // crosses the 100 ms boundary before alpha/show.
    let mut times=[at,at+Duration::from_millis(99),at+Duration::from_millis(100)].into_iter();
    assert_eq!(p.tick_with_clock(||current(1),Some(&r),||times.next().unwrap()),Presentation::Hidden);
    assert_eq!(b.take(),["upload","alpha0","hide","clear"]);assert!(!b.visible.get());
    let b2=Backend::default();let mut p2=open(&b2,at);assert_eq!(p2.tick(current(1),Some(&r),at),Presentation::Visible);b2.take();
    assert_eq!(p2.tick(Current::Exact{scope:Scope{owner:99,..SCOPE},sequence:1},Some(&r),at),Presentation::Hidden);
    assert_eq!(b2.take(),["alpha0","hide","clear"]);assert!(b2.image.borrow().is_empty());
}

#[test]
fn cached_receipt_rechecks_expiry_before_confirming_visibility() {
    let at=Instant::now();let b=Backend::default();let mut p=open(&b,at);let mask=sample();let r=receipt(at,1,&mask);
    assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Visible);b.take();
    let calls=Cell::new(0);
    let observed=p.tick_with_clock(||current(1),Some(&r),||{
        let n=calls.get();calls.set(n+1);at+Duration::from_millis(if n==0{99}else{100})
    });
    assert_eq!(observed,Presentation::Hidden);
    assert_eq!(b.take(),["alpha0","hide","clear"]);assert!(!b.visible.get());
}

#[test]
fn live_owner_change_at_each_presentation_boundary_retires_lease() {
    let at=Instant::now();let mask=sample();let r=receipt(at,1,&mask);
    // First live query establishes expected ownership; subsequent queries
    // before upload and after upload/alpha/show may observe revocation.
    for boundary in 1..=4 {
        let b=Backend::default();let mut p=open(&b,at);let checks=Cell::new(0);
        assert_eq!(p.tick_with_clock(||{
            let n=checks.get();checks.set(n+1);if n>=boundary{Current::Missing}else{current(1)}
        },Some(&r),||at),Presentation::Hidden);
        let calls=b.take();assert!(calls.ends_with(&["alpha0","hide","clear"]));
        if boundary<4{assert!(!calls.contains(&"show"));}
        if boundary==1{assert!(!calls.contains(&"upload"));}
        assert!(!b.visible.get());assert!(b.image.borrow().is_empty());
        assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Hidden);
        assert!(b.take().is_empty());
    }
    let b=Backend::default();let mut p=open(&b,at);
    assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Visible);b.take();
    let checks=Cell::new(0);
    assert_eq!(p.tick_with_clock(||{
        let n=checks.get();checks.set(n+1);if n==0{current(1)}else{current(2)}
    },Some(&r),||at),Presentation::Hidden);
    assert_eq!(b.take(),["alpha0","hide","clear"]);
}

#[test]
fn generation_changes_during_alpha_or_show_never_report_visible() {
    let at=Instant::now();let mask=sample();let r=receipt(at,1,&mask);
    for stage in ["upload","alpha1","show"] {
        let b=Backend::default();let mut p=open(&b,at);b.bump_on.set(Some(stage));
        assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Hidden);
        let calls=b.take();assert!(calls.ends_with(&["alpha0","hide","clear"]));
        if stage != "show" {assert!(!calls.contains(&"show"));}
        assert!(!b.visible.get());assert!(b.image.borrow().is_empty());
        assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Hidden);assert!(b.take().is_empty());
    }
}
#[test]
fn generation_change_during_suppression_is_not_acknowledged_and_open_error_distinct() {
    let at=Instant::now();let mask=sample();let r=receipt(at,1,&mask);
    for stage in ["alpha0","hide","clear"] {
        let b=Backend::default();b.bump_on.set(Some(stage));
        assert!(matches!(Preview::open(&b,7,lease(at),true,at),Err(OpenError::SuppressionFailed)));
        assert!(!b.take().contains(&"upload"));
        let b=Backend::default();let mut p=open(&b,at);assert_eq!(p.tick(current(1),Some(&r),at),Presentation::Visible);b.take();b.bump_on.set(Some(stage));
        assert_eq!(p.close(),Presentation::SuppressionFailed);assert_eq!(b.take(),["alpha0","hide","clear"]);
        assert_eq!(p.close(),Presentation::Hidden);assert_eq!(b.take(),["alpha0","hide","clear"]);
    }
}
