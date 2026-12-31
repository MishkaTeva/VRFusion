//! Explicit manual input and an optional one-shot sampled scene comparison.
//! Optional manual-only local rule persistence; no profile Apply, telemetry, or raw key Debug/Display.
use crate::appkey_advice::{self, Field, Outcome, Rule};
use crate::appkey_scene::{self,Job,Pending,Poll,Receipt,Scope};
use crate::appkey_rule_store::{self,StoredRule};
use std::path::Path;

use std::time::{Duration, Instant};

pub(crate) const MAX_KEY_CHARS: usize = 127;
const MAX_RULES: usize = 16;
// A hypothetical preview need not track a live scene, but it is still transient.
const PREVIEW_TTL: Duration = Duration::from_secs(10);

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum StorageNotice{Saved(usize),Loaded(usize),Missing,Busy,Refused}

// Only a manual lookup can authorize this review. A failed Add or a sampled
// live scene is never a source of draft changes.
// The concrete production authority implements these exact scope checks in
// a separate adapter. The manual review state itself stays headless/testable.
pub(crate) trait ReviewAuthority: Clone {
    type Base: Copy+Eq;
    fn review_valid(&self)->bool;
    fn same_review_scope(&self,other:&Self)->bool;
}
struct LoadReview<A:ReviewAuthority> {
    permit:A,
    base:A::Base,
    revision:u64,
    proposed:appkey_advice::Draft,
}
pub(crate) struct ManualAdvice<A:ReviewAuthority> {
    pub(crate) enabled: bool,
    pub(crate) rule_key: String,
    pub(crate) candidate: String,
    pub(crate) view_enabled: bool,
    pub(crate) view_scale: i16,
    pub(crate) offset_enabled: bool,
    pub(crate) offset: i16,
    pub(crate) hud_enabled: bool,
    pub(crate) hud_scale: i16,
    rules: Vec<StoredRule>,
    pub(crate) storage_notice:Option<StorageNotice>,
    preview: Option<(Instant, Outcome)>,
    manual_lookup:bool,
    load_review:Option<LoadReview<A>>,
    scene_pending:Option<Pending>,
    scene_receipt:Option<Receipt>,
    pub(crate) purge_rule: bool,
    pub(crate) purge_candidate: bool,
}
impl<A:ReviewAuthority> Default for ManualAdvice<A> {
    fn default() -> Self {
        Self { enabled: false, rule_key: String::new(), candidate: String::new(),
            view_enabled: false, view_scale: 100, offset_enabled: false, offset: 0,
            hud_enabled: false, hud_scale: 100, rules: Vec::new(), storage_notice:None, preview: None,manual_lookup:false,load_review:None,scene_pending:None,scene_receipt:None,
            purge_rule: false, purge_candidate: false }
    }
}
impl<A:ReviewAuthority> ManualAdvice<A> {
    pub(crate) fn clear(&mut self) {
        *self = Self { purge_rule: true, purge_candidate: true, ..Self::default() };
    }
    pub(crate) fn reconcile(&mut self, allowed: bool, now: Instant) {
        if !allowed { self.clear(); return; }
        if self.preview.is_some() && self.result(now).is_none() { self.preview = None;self.manual_lookup=false;self.load_review=None; }
    }
    pub(crate) fn invalidate(&mut self) { self.preview = None;self.manual_lookup=false;self.load_review=None;self.scene_pending=None;self.scene_receipt=None; }
    pub(crate) fn reject_editor(&mut self, rule: bool, now: Instant) {
        self.invalidate();
        if rule { self.rule_key = String::new(); self.purge_rule = true; }
        else { self.candidate = String::new(); self.purge_candidate = true; }
        self.preview = Some((now, if rule { Outcome::InvalidRuleSet } else { Outcome::InvalidSceneKey }));
    }
    fn borrowed_rules(&self) -> Vec<Rule<'_>> {
        self.rules.iter().map(|r| Rule { app_key: &r.key, fields: &r.fields }).collect()
    }
    pub(crate) fn add_rule(&mut self, now: Instant) {
        if !self.enabled { return; }
        let key = std::mem::take(&mut self.rule_key);
        self.purge_rule = true;
        self.invalidate();
        let mut fields = Vec::new();
        if self.view_enabled { fields.push(Field::ViewScaleX100(self.view_scale)); }
        if self.offset_enabled { fields.push(Field::VerticalOffset(self.offset)); }
        if self.hud_enabled { fields.push(Field::HudScaleX100(self.hud_scale)); }
        let result = {
            let mut rules = self.borrowed_rules();
            rules.push(Rule { app_key: &key, fields: &fields });
            appkey_advice::preview_manual(&rules, &key)
        };
        if self.rules.len() < MAX_RULES && matches!(result, Outcome::Proposed(_)) {
            self.rules.push(StoredRule { key, fields });
            self.view_enabled = false; self.offset_enabled = false; self.hud_enabled = false;
        } else { self.preview = Some((now, result)); }
    }
    /// Fill only the three advisory numeric fields from the caller's visible
    /// Control Center draft. Never read or manufacture an AppKey, add a rule,
    /// apply optics, or save anything here.
    pub(crate) fn fill_visible_draft(&mut self,view:f32,offset:i32,hud:f32)->bool{
        if !self.enabled||!view.is_finite()||!hud.is_finite()||!(0.5..=1.5).contains(&view)
            ||!(0.5..=1.6).contains(&hud)||!(-400..=400).contains(&offset){return false;}
        self.invalidate();
        self.view_enabled=true;self.view_scale=(view*100.).round() as i16;
        self.offset_enabled=true;self.offset=offset as i16;
        self.hud_enabled=true;self.hud_scale=(hud*100.).round() as i16;
        true
    }
    fn storage_error(e:appkey_rule_store::Error)->StorageNotice{
        match e{appkey_rule_store::Error::Missing=>StorageNotice::Missing,appkey_rule_store::Error::Busy=>StorageNotice::Busy,_=>StorageNotice::Refused}
    }
    pub(crate) fn save_rules(&mut self,base:Option<&Path>){
        if !self.enabled{return;}
        self.storage_notice=Some(match base{
            Some(base)=>match appkey_rule_store::save(base,&self.rules){Ok(())=>StorageNotice::Saved(self.rules.len()),Err(e)=>Self::storage_error(e)},
            None=>StorageNotice::Refused,
        });
    }
    pub(crate) fn load_rules(&mut self,base:Option<&Path>){
        if !self.enabled{return;}
        // No old hypothetical or sampled scene receipt can outlive a Load.
        self.invalidate();
        self.storage_notice=Some(match base{
            Some(base)=>match appkey_rule_store::load(base){
                Ok(rules)=>{
                    self.rules=rules;
                    self.rule_key.clear();self.candidate.clear();
                    self.purge_rule=true;self.purge_candidate=true;
                    self.view_enabled=false;self.offset_enabled=false;self.hud_enabled=false;
                    StorageNotice::Loaded(self.rules.len())
                }
                Err(e)=>Self::storage_error(e),
            },
            None=>StorageNotice::Refused,
        });
    }
    pub(crate) fn rule_count(&self) -> usize { self.rules.len() }
    pub(crate) fn rule_fields(&self,index:usize)->Option<&[Field]>{self.rules.get(index).map(|rule|rule.fields.as_slice())}
    pub(crate) fn can_add(&self) -> bool { self.enabled && self.rules.len() < MAX_RULES }
    pub(crate) fn remove_rule(&mut self, index: usize) {
        if self.enabled && index < self.rules.len() { self.rules.remove(index); self.invalidate(); }
    }
    pub(crate) fn preview(&mut self, now: Instant) {
        if !self.enabled { return; }
        self.invalidate();
        let candidate = std::mem::take(&mut self.candidate);
        self.purge_candidate = true;
        let result = appkey_advice::preview_manual(&self.borrowed_rules(), &candidate);
        self.preview = Some((now, result));
        self.manual_lookup=true;
    }
    pub(super) fn manual_proposal(&self,now:Instant)->Option<appkey_advice::Draft>{
        if !self.manual_lookup{return None;}
        match self.result(now)?{Outcome::Proposed(d)=>Some(d),_=>None}
    }
    pub(super) fn begin_load_review(&mut self,active:&A,base:A::Base,revision:u64,now:Instant)->bool{
        self.load_review=None;
        let Some(proposed)=self.manual_proposal(now)else{return false;};
        if !active.review_valid(){return false;}
        self.load_review=Some(LoadReview{permit:active.clone(),base,revision,proposed});true
    }
    pub(super) fn load_review(&mut self,active:Option<&A>,base:A::Base,revision:u64,now:Instant)->Option<appkey_advice::Draft>{
        let proposal=self.manual_proposal(now);
        let valid=self.load_review.as_ref().is_some_and(|r|active.is_some_and(|p|
            p.review_valid()&&r.permit.review_valid()&&p.same_review_scope(&r.permit)
            &&r.base==base&&r.revision==revision&&proposal==Some(r.proposed)));
        if !valid{self.load_review=None;}
        self.load_review.as_ref().map(|r|r.proposed)
    }
    pub(super) fn take_load_review(&mut self,active:&A,base:A::Base,revision:u64,now:Instant)->Option<appkey_advice::Draft>{
        let value=self.load_review(Some(active),base,revision,now);
        self.invalidate();value
    }
    pub(super) fn cancel_load_review(&mut self){self.load_review=None;}
    pub(crate) fn result(&self, now: Instant) -> Option<Outcome> {
        if !self.enabled { return None; }
        let (at, result) = self.preview?;
        now.checked_duration_since(at).filter(|age| *age < PREVIEW_TTL).map(|_| result)
    }
    pub(super) fn begin_scene(&mut self,scope:Scope,now:Instant)->Option<Job>{
        if !self.enabled||self.rules.is_empty()||self.scene_pending.is_some()||!scope.active(){return None;}
        self.invalidate();
        let rules=self.rules.iter().map(|r|appkey_scene::OwnedRule{key:r.key.clone(),fields:r.fields.clone()}).collect();
        let (pending,job)=appkey_scene::begin(scope,now,rules);self.scene_pending=Some(pending);Some(job)
    }
    pub(super) fn reconcile_scene(&mut self,scope:Option<&Scope>,now:Instant){
        if !self.enabled{self.scene_pending=None;self.scene_receipt=None;return;}
        if let Some(pending)=self.scene_pending.as_mut(){
            match pending.poll(scope,now){
                Poll::Waiting=>{},
                Poll::Retired=>self.scene_pending=None,
                Poll::Ready(receipt)=>{self.scene_pending=None;self.scene_receipt=Some(receipt);}
            }
        }
        if self.scene_receipt.as_mut().is_some_and(|r|!r.reconcile(scope,now)){self.scene_receipt=None;}
    }
    pub(super) fn scene_waiting(&self)->bool{self.scene_pending.is_some()}
    pub(super) fn scene_result(&self,now:Instant)->Option<Outcome>{
        self.enabled.then(||self.scene_receipt.as_ref()?.outcome(now)).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
    #[derive(Clone)]struct TestPermit{gate:Arc<AtomicBool>,epoch:u64}
    impl ReviewAuthority for TestPermit{
        type Base=[i16;3];
        fn review_valid(&self)->bool{self.gate.load(Ordering::Acquire)}
        fn same_review_scope(&self,other:&Self)->bool{self.epoch==other.epoch&&Arc::ptr_eq(&self.gate,&other.gate)}
    }
    type ManualAdvice=super::ManualAdvice<TestPermit>;
    fn add(a: &mut ManualAdvice, key: &str, now: Instant) {
        a.rule_key = key.into(); a.hud_enabled = true; a.hud_scale = 125; a.add_rule(now);
    }
    #[test]
    fn opt_in_exact_preview_is_key_free_no_default_and_transient() {
        let now = Instant::now(); let mut a = ManualAdvice::default();
        add(&mut a,"fixture.App",now); assert_eq!(a.rule_count(),0);
        a.enabled=true; add(&mut a,"fixture.App",now); assert_eq!(a.rule_count(),1);
        assert!(a.rule_key.is_empty()); assert!(a.purge_rule);
        a.candidate="fixture.App".into(); a.preview(now);
        let result=a.result(now).unwrap();
        assert_eq!(result,Outcome::Proposed(appkey_advice::Draft{hud_scale_x100:Some(125),..Default::default()}));
        assert!(!format!("{result:?}").contains("fixture.App")); assert!(a.candidate.is_empty()); assert!(a.purge_candidate);
        assert_eq!(a.result(now+PREVIEW_TTL),None); assert_eq!(a.result(now-Duration::from_millis(1)),None);
        a.candidate="fixture.app".into();a.preview(now);assert_eq!(a.result(now),Some(Outcome::NoRule));
        a.candidate="fixture.App-extra".into();a.preview(now);assert_eq!(a.result(now),Some(Outcome::NoRule));
        a.remove_rule(0);assert_eq!(a.result(now),None); assert_eq!(a.rule_count(),0);
    }
    #[test]
    fn headless_review_exact_scope_revision_base_expiry_and_single_use(){
        let now=Instant::now();let mut a=ManualAdvice::default();a.enabled=true;
        add(&mut a,"fixture.review",now);
        let permit=TestPermit{gate:Arc::new(AtomicBool::new(true)),epoch:7};
        let same=permit.clone();let other=TestPermit{gate:permit.gate.clone(),epoch:8};
        let foreign=TestPermit{gate:Arc::new(AtomicBool::new(true)),epoch:7};
        let base=[100,0,100];let revision=19;
        let begin=|a:&mut ManualAdvice|{
            a.candidate="fixture.review".into();a.preview(now);
            assert!(a.begin_load_review(&permit,base,revision,now));
        };
        for bad in [&other,&foreign]{
            begin(&mut a);assert!(a.load_review(Some(bad),base,revision,now).is_none());
        }
        begin(&mut a);assert!(a.load_review(Some(&same),[101,0,100],revision,now).is_none());
        begin(&mut a);assert!(a.load_review(Some(&same),base,revision+1,now).is_none());
        begin(&mut a);assert!(a.load_review(Some(&same),base,revision,now+PREVIEW_TTL).is_none());
        begin(&mut a);assert!(a.load_review(Some(&same),base,revision,now).is_some());
        a.cancel_load_review();assert!(a.load_review(Some(&same),base,revision,now).is_none());
        begin(&mut a);assert!(a.take_load_review(&same,base,revision,now).is_some());
        assert!(a.take_load_review(&same,base,revision,now).is_none());
        begin(&mut a);permit.gate.store(false,Ordering::Release);
        assert!(a.load_review(Some(&same),base,revision,now).is_none());
        assert!(!a.begin_load_review(&permit,base,revision,now));
    }    #[test]
    fn duplicate_invalid_overflow_and_clear_never_retain_old_preview() {
        let now=Instant::now();let mut a=ManualAdvice::default();a.enabled=true;
        add(&mut a,"fixture.A",now); a.candidate="fixture.A".into(); a.preview(now);
        add(&mut a,"fixture.A",now);assert_eq!(a.rule_count(),1);assert_eq!(a.result(now),Some(Outcome::AmbiguousRuleSet));
        add(&mut a,"fixture.*",now);assert_eq!(a.rule_count(),1);assert_eq!(a.result(now),Some(Outcome::InvalidRuleSet));
        for i in 1..16 { add(&mut a,&format!("fixture.{i}"),now); }
        assert_eq!(a.rule_count(),16); assert!(!a.can_add());
        add(&mut a,"fixture.extra",now); assert_eq!(a.rule_count(),16); assert_eq!(a.result(now),Some(Outcome::InvalidRuleSet));
        a.reject_editor(false,now);assert_eq!(a.result(now),Some(Outcome::InvalidSceneKey));
        a.reconcile(false,now);assert!(!a.enabled);assert_eq!(a.rule_count(),0);assert!(a.rule_key.is_empty()&&a.candidate.is_empty());assert_eq!(a.result(now),None);
        assert!(a.purge_rule&&a.purge_candidate);
    }
    #[test]
    fn fill_visible_draft_only_numeric_fields_without_add_or_save(){
        let mut a=ManualAdvice::default();
        assert!(!a.fill_visible_draft(1.2,33,1.4));
        a.enabled=true;a.rule_key="fixture.manual".into();
        assert!(!a.fill_visible_draft(f32::NAN,33,1.4));
        assert!(!a.fill_visible_draft(1.2,401,1.4));
        assert!(a.fill_visible_draft(1.2,-33,1.4));
        assert_eq!((a.view_scale,a.offset,a.hud_scale),(120,-33,140));
        assert!(a.view_enabled&&a.offset_enabled&&a.hud_enabled);
        assert_eq!(a.rule_count(),0);assert_eq!(a.rule_key,"fixture.manual");
        a.add_rule(Instant::now());assert_eq!(a.rule_count(),1);
    }
    #[test]
    fn explicit_storage_keeps_memory_clear_and_never_uses_scene_key(){
        let base=std::env::temp_dir().join(format!("vrfusion-appkey-manual-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&base).unwrap();let at=Instant::now();
        let mut a=ManualAdvice::default();
        a.save_rules(Some(&base));a.load_rules(Some(&base));assert!(!base.join("VRFusion").exists());
        a.enabled=true;add(&mut a,"fixture.saved",at);
        a.candidate="fixture.hypothetical".into();a.preview(at);
        let scope=Scope{owner:std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),revision:1};
        let job=a.begin_scene(scope.clone(),at).unwrap();
        job.run(||1,|_|{let mut out=[0u8;appkey_scene::KEY_CAPACITY];out[..13].copy_from_slice(b"fixture.scene");Some(out)});
        a.reconcile_scene(Some(&scope),Instant::now());
        a.save_rules(Some(&base));assert_eq!(a.storage_notice,Some(StorageNotice::Saved(1)));
        let file=base.join("VRFusion").join("AppKeyRulesV1").join("manual_appkey_rules.v1");
        let bytes=std::fs::read(&file).unwrap();
        assert!(!bytes.windows(13).any(|w|w==b"fixture.scene"));
        assert!(!bytes.windows(20).any(|w|w==b"fixture.hypothetical"));
        a.clear();assert_eq!(a.rule_count(),0);assert!(!a.enabled);
        a.enabled=true;assert_eq!(a.rule_count(),0); // no automatic load
        add(&mut a,"fixture.temporary",at);a.load_rules(Some(&base));
        assert_eq!(a.storage_notice,Some(StorageNotice::Loaded(1)));
        assert_eq!(a.rule_count(),1);assert!(a.result(at).is_none());
        a.candidate="fixture.saved".into();a.preview(at);
        assert!(matches!(a.result(at),Some(Outcome::Proposed(_))));
        std::fs::write(&file,b"broken").unwrap();a.load_rules(Some(&base));
        assert_eq!(a.storage_notice,Some(StorageNotice::Refused));assert_eq!(a.rule_count(),1);assert!(a.result(at).is_none());
        a.reconcile(false,at);assert_eq!(a.rule_count(),0);assert_eq!(a.storage_notice,None);
        std::fs::remove_file(&file).unwrap();std::fs::remove_dir(file.parent().unwrap()).unwrap();std::fs::remove_dir(base.join("VRFusion")).unwrap();std::fs::remove_dir(base).unwrap();
    }
    #[test]
    fn sample_uses_current_rule_copy_and_retires_on_edit_or_owner_loss(){
        let mut a=ManualAdvice::default();let now=Instant::now();
        let scope=Scope{owner:std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),revision:1};
        assert!(a.begin_scene(scope.clone(),now).is_none());
        a.enabled=true;add(&mut a,"fixture.A",now);
        let job=a.begin_scene(scope.clone(),now).unwrap();
        a.invalidate();assert!(!job.current(now));
        let job=a.begin_scene(scope.clone(),now).unwrap();
        job.run(||8,|_|{
            let mut out=[0u8;appkey_scene::KEY_CAPACITY];
            out[..9].copy_from_slice(b"fixture.A");Some(out)
        });
        let received=Instant::now();
        a.reconcile_scene(Some(&scope),received);
        assert!(matches!(a.scene_result(received),Some(Outcome::Proposed(_))));
        assert!(a.candidate.is_empty()&&a.result(received).is_none());
        let replacement=Scope{owner:std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),revision:1};
        a.reconcile_scene(Some(&replacement),received);
        assert!(a.scene_result(received).is_none());
    }
}
