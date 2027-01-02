//! Read-only native PC stage summary, scoped to the one launcher owned by this UI.
use std::sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}};
use crate::diagnostic::Code;

// Kept with the owned launcher state; the pure module also has an independent
// headless test entry point in CI.
#[path="audio_clock_report.rs"]
mod audio_clock_report;
#[path="audio_age_report.rs"]
mod audio_age_report;
pub(super) fn audio_age_namespace(line:&str)->bool{audio_age_report::has_namespace(line)}
pub(super) use audio_clock_report::Counts as AudioClockCounts;
pub(super) fn audio_clock_namespace(line:&str)->bool{audio_clock_report::has_namespace(line)}

const TTL_MS:u64=2500;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Snapshot {
    pub count:u16,
    pub us:[u64;4],
    emitted:u64,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct RateSnapshot {
    pub duration_ms:u64,pub frames:u64,pub bytes:u64,emitted:u64,
}
impl RateSnapshot {
    pub(super) fn mbps(self)->f64{self.bytes as f64*8.0/(self.duration_ms as f64*1000.0)}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct AgeDropsInterval {
    pub before_encode:u64,
    pub before_send:u64,
    pub duration_ms:u64,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct AgeDropsSnapshot {
    pub before_encode:u64,
    pub before_send:u64,
    pub interval:Option<AgeDropsInterval>,
    emitted:u64,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum VramPressure { Unknown, Normal, Elevated, High, OverBudget }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct VramSnapshot {
    pub pressure:VramPressure,
    pub usage_pm:u32,
    pub shrink_pm:u32,
    pub suggest_lower_scale:bool,
    pub suppress_net_blame:bool,
    emitted:u64,
}
// J6 reads the producer receipt and owner fence under the same mutex. A new
// Arc also distinguishes clear/reacquire with identical generation/epoch.
#[derive(Clone)]
pub(super) struct AdviceReceipt {
    pub scope:Arc<()>,
    pub sequence:u64,
    pub emitted:u64,
    pub pressure:VramPressure,
    pub usage_pm:u32,
    pub shrink_pm:u32,
    pub observed_now:u64,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum AdviceGap { Owner, Ambiguous, Missing, Stale }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum OwnedExit { Clean, Failed, Unobserved }
#[derive(Default)]
enum AudioClockSlot{
    #[default]
    Unarmed,
    Active(audio_clock_report::ReportState),
    Retired,
}
#[derive(Clone,Copy,Default)]
enum ContrastSlot {
    #[default] Unarmed,
    Requested(u8),
    Sent(u8),
    Retired,
}
pub(super) fn contrast_namespace(line:&str)->bool{line.contains("VRFUSION_CONTRAST_")}
#[derive(Default)]
struct Owner{
    scene_owner:Arc<AtomicBool>,
    end:Option<OwnedExit>,
    diagnostic:Option<Code>,
    exclusive_retirement:Option<crate::exclusive_retirement::Evidence>,
    // Terminal loss of the one owned launcher stdout, not an encoder switch.
    video_retired:bool,
    // Last classified owned native startup failure, independent of raw fallback
    // path evidence. Every new native attempt must clear before publishing.
    adapter_revision:u64,
    adapter_attempt_open:bool,
    adapter_failure:Option<Code>,
    generation:u64,
    epoch:u64,
    seq:u64,
    emitted:u64,
    stage:Option<Snapshot>,
    age_drops:Option<AgeDropsSnapshot>,age_seq:u64,age_emitted:u64,
    rate:Option<RateSnapshot>,rate_seq:u64,rate_emitted:u64,
    vram:Option<VramSnapshot>,
    vram_seq:u64,
    vram_emitted:u64,
    advice_scope:Arc<()>,
    advice_conflict:bool,
    advice_incomplete:bool,
    // Host monotonic time belongs to the entire launcher, not one encoder
    // generation. A real regression retires only its time-based video data.
    video_clock:Option<u64>,
    video_clock_faulted:bool,
    audio_clock:AudioClockSlot,
    audio_age:Option<audio_age_report::ReportState>,
    audio_age_retired:bool,
    contrast:ContrastSlot,
}
impl Owner{
    fn clear_video(&mut self){
        self.advice_scope=Arc::new(());
        self.advice_conflict=false;
        self.advice_incomplete=false;
        self.generation=0;self.epoch=0;self.seq=0;self.emitted=0;self.stage=None;self.age_drops=None;self.age_seq=0;self.age_emitted=0;self.rate=None;self.rate_seq=0;self.rate_emitted=0;self.vram=None;self.vram_seq=0;self.vram_emitted=0;
    }
    fn observe_video_clock(&mut self,now:u64)->bool{
        if self.video_clock_faulted{return false;}
        if self.video_clock.is_some_and(|seen|now<seen){
            self.video_clock_faulted=true;
            self.clear_video();
            return false;
        }
        self.video_clock=Some(now);
        true
    }
}
#[derive(Clone,Default)]
pub(super) struct Session(Arc<Mutex<Owner>>);
fn decimal(s:&str)->Option<u64>{
    (!s.is_empty()&&s.bytes().all(|b|b.is_ascii_digit())).then(||s.parse::<u64>().ok()).flatten()
}
fn generation(s:&str)->Option<u64>{
    if s.is_empty()||s.len()>16||!s.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')){return None;}
    u64::from_str_radix(s,16).ok().filter(|v|*v!=0)
}
pub(super) fn ticks()->u64{unsafe{windows_sys::Win32::System::SystemInformation::GetTickCount64()}}
impl Session{
    pub(super) fn scene_owner(&self)->Arc<AtomicBool>{
        self.0.lock().unwrap_or_else(|e|e.into_inner()).scene_owner.clone()
    }
    pub fn clear(&self){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        o.clear_video();
    }
    // Called only for an explicitly requested playback-only owned Start, after
    // acceptance. A caller retirement before this point prevents arming.
    pub fn arm_audio_clock(&self,nonce:&str){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_none()&&matches!(&o.audio_clock,AudioClockSlot::Unarmed){
            o.audio_clock=audio_clock_report::ReportState::new(nonce)
                .map(AudioClockSlot::Active).unwrap_or(AudioClockSlot::Retired);
        }
    }
    // The launcher samples this immediately before spawn. A synchronous
    // observed retirement suppresses the optional flag; this does not hold
    // a lock over process creation or recall an already-entered spawn.
    pub fn audio_clock_request_open(&self)->bool{
        let o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        o.end.is_none()&&matches!(&o.audio_clock,AudioClockSlot::Unarmed)
    }
    pub fn retire_audio_clock(&self){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        o.audio_clock=AudioClockSlot::Retired;
    }
    pub(super) fn arm_audio_age(&self,nonce:&str){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_none()&&!o.video_retired&&!o.audio_age_retired&&o.audio_age.is_none(){
            o.audio_age=audio_age_report::ReportState::new(nonce);
            if o.audio_age.is_none(){o.audio_age_retired=true;}
        }
    }
    pub(super) fn retire_audio_age(&self){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        o.audio_age=None;o.audio_age_retired=true;
    }
    pub(super) fn record_audio_age_with_clock(&self,stdout:bool,line:&str,terminated:bool,oversized:bool,now:impl FnOnce()->u64){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_none()&&!o.video_retired&&!o.audio_age_retired{
            if let Some(state)=o.audio_age.as_mut(){state.record(stdout,line,terminated,oversized,now());}
        }
    }
    pub(super) fn audio_age_snapshot(&self)->Option<(u64,u64)>{self.audio_age_snapshot_with_clock(ticks)}
    pub(super) fn audio_age_snapshot_with_clock(&self,now:impl FnOnce()->u64)->Option<(u64,u64)>{
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some()||o.video_retired||o.audio_age_retired{return None;}
        o.audio_age.as_mut()?.snapshot(now()).map(|c|(c.tx,c.rx))
    }

    // Loss of this launcher's sole authoritative stdout is irreversible.
    // Clear both report families atomically, without declaring process exit.
    pub fn retire_stdout(&self){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        o.video_retired=true;
        o.clear_video();
        o.adapter_attempt_open=false;o.adapter_failure=None;
        o.audio_clock=AudioClockSlot::Retired;
        o.audio_age=None;o.audio_age_retired=true;
        o.contrast=ContrastSlot::Retired;
    }
    pub(super) fn record_audio_clock_with_clock(&self,stdout:bool,line:&str,terminated:bool,oversized:bool,now:impl FnOnce()->u64){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_none(){
            if let AudioClockSlot::Active(state)=&mut o.audio_clock{
                // Sample the receipt clock only after locking. A concurrent UI
                // snapshot can't advance the clock watermark ahead of this record.
                state.record(stdout,line,terminated,oversized,now());
            }
        }
    }
    pub fn audio_clock_snapshot(&self)->Option<AudioClockCounts>{
        self.audio_clock_snapshot_with_clock(ticks)
    }
    pub(super) fn audio_clock_snapshot_with_clock(&self,now:impl FnOnce()->u64)->Option<AudioClockCounts>{
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some(){return None;}
        if let AudioClockSlot::Active(state)=&mut o.audio_clock{state.snapshot(now())}else{None}
    }
    pub(super) fn arm_contrast(&self,percent:u8){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_none()&&!o.video_retired&&matches!(o.contrast,ContrastSlot::Unarmed)&&(1..=40).contains(&percent){
            o.contrast=ContrastSlot::Requested(percent);
        }
    }
    pub(super) fn retire_contrast(&self){
        self.0.lock().unwrap_or_else(|e|e.into_inner()).contrast=ContrastSlot::Retired;
    }
    pub(super) fn record_contrast(&self,stdout:bool,line:&str,terminated:bool,oversized:bool){
        if !contrast_namespace(line){return;}
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some()||o.video_retired{return;}
        match o.contrast {
            ContrastSlot::Requested(percent)|ContrastSlot::Sent(percent)=>{
                if stdout&&terminated&&!oversized&&line==format!("VRFUSION_CONTRAST_V1 {percent}"){
                    o.contrast=ContrastSlot::Sent(percent);
                }else if stdout{
                    o.contrast=ContrastSlot::Retired;
                }
            }
            ContrastSlot::Unarmed if stdout=>o.contrast=ContrastSlot::Retired,
            _=>(),
        }
    }
    // Historical first scene AU sent by the exact owned launcher, not a
    // display receipt and not a live estimate of enhancement quality.
    pub(super) fn contrast_snapshot(&self)->Option<(u8,bool)>{
        let o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some()||o.video_retired{return None;}
        match o.contrast{
            ContrastSlot::Requested(p)=>Some((p,false)),
            ContrastSlot::Sent(p)=>Some((p,true)),
            _=>None,
        }
    }
    pub fn finish(&self,end:OwnedExit){
        self.finish_with_diagnostic(end,None);
    }
    pub fn finish_with_diagnostic(&self,end:OwnedExit,diagnostic:Option<Code>){
        self.finish_with_retirement(end,diagnostic,None);
    }
    pub(super) fn finish_with_retirement(&self,end:OwnedExit,diagnostic:Option<Code>,exclusive:Option<crate::exclusive_retirement::Evidence>){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_none(){
            let diagnostic=if end==OwnedExit::Failed{diagnostic}else{None};
            let scene_owner=o.scene_owner.clone();
            scene_owner.store(true,Ordering::Release);
            let exclusive_retirement=exclusive.map(|proof|if end==OwnedExit::Clean{proof}else{crate::exclusive_retirement::Evidence::Unconfirmed});
            *o=Owner{scene_owner,end:Some(end),diagnostic,exclusive_retirement,audio_clock:AudioClockSlot::Retired,..Owner::default()};
        }
    }
    pub(super) fn exclusive_retirement(&self)->Option<crate::exclusive_retirement::Evidence>{self.0.lock().unwrap_or_else(|e|e.into_inner()).exclusive_retirement}
    pub fn ended(&self)->Option<OwnedExit>{self.0.lock().unwrap_or_else(|e|e.into_inner()).end}
    pub fn finished(&self)->Option<(OwnedExit,Option<Code>)>{
        let o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        o.end.map(|end|(end,o.diagnostic))
    }
    #[cfg(test)]
    pub fn record(&self,line:&str,now:u64){self.record_with_clock(line,||now);}
    pub(super) fn record_with_clock(&self,line:&str,clock:impl FnOnce()->u64){
        if line.len()>256||!line.is_ascii(){return;}
        let mut f=line.split(' ');
        let Some(verb)=f.next()else{return;};
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some()||o.video_retired{return;}
        if verb=="VRFUSION_STAGE_CLEAR_V1"&&f.next().is_none(){
            o.observe_video_clock(clock());o.clear_video();return;
        }
        if verb.starts_with("VRFUSION_ADAPTER_")&&verb!="VRFUSION_ADAPTER_V1" {
            o.adapter_failure=None;o.adapter_attempt_open=false;return;
        }
        if verb=="VRFUSION_ADAPTER_V1" {
            let revision=f.next().and_then(|raw|decimal(raw).filter(|n|*n!=0&&n.to_string()==raw));
            let Some(revision)=revision else {o.adapter_failure=None;o.adapter_attempt_open=false;return;};
            if revision<=o.adapter_revision{return;}
            let contiguous=o.adapter_revision.checked_add(1)==Some(revision);
            o.adapter_revision=revision;
            let code=f.next();let complete=f.next()==Some("END_ADAPTER")&&f.next().is_none();
            if !contiguous||!complete {o.adapter_failure=None;o.adapter_attempt_open=false;return;}
            match code{
                Some("0")=>{o.adapter_failure=None;o.adapter_attempt_open=true;}
                Some("200"|"201") if o.adapter_attempt_open=>{
                    o.adapter_failure=Some(if code==Some("200"){Code::NoNvidiaAdapter}else{Code::AdapterLuidMismatch});
                    o.adapter_attempt_open=false;
                }
                _=>{o.adapter_failure=None;o.adapter_attempt_open=false;}
            }
            return;
        }
        if !matches!(verb,"VRFUSION_STAGE_OWNER_V1"|"VRFUSION_STAGE_EPOCH_V1"|"VRFUSION_STAGE_V1"|"VRFUSION_STAGE_AGE_DROPS_V1"|"VRFUSION_STAGE_RATE_V1"|"VRFUSION_VRAM_V2"){return;}
        // Sample only after acquiring the owner's mutex, just like audio.
        // Another UI read cannot overtake the sampled receipt clock.
        let now=clock();
        if !o.observe_video_clock(now){return;}
        let Some(g)=f.next().and_then(generation)else{return;};
        let Some(epoch)=f.next().and_then(decimal).filter(|v|*v!=0)else{return;};
        if verb=="VRFUSION_STAGE_OWNER_V1"&&f.next().is_none(){
            if o.generation==0{o.generation=g;o.epoch=epoch;}
            else if (o.generation,o.epoch)!=(g,epoch){o.advice_conflict=true;}
            return;
        }
        if o.generation!=g{return;}
        if verb=="VRFUSION_STAGE_EPOCH_V1"&&f.next().is_none(){
            if epoch>o.epoch{
                o.epoch=epoch;o.stage=None;o.age_drops=None;o.rate=None;o.vram=None;
                o.advice_scope=Arc::new(());o.advice_incomplete=false;
            }
            return;
        }
        // The native helper reports one complete scene payload interval.
        // Never derive network delivery, phone FPS or actual link bitrate.
        if verb=="VRFUSION_STAGE_RATE_V1" {
            if epoch!=o.epoch||epoch%2!=0||o.advice_conflict{return;}
            let exact=|raw:&str|decimal(raw).filter(|v|v.to_string()==raw);
            let Some(seq)=f.next().and_then(exact).filter(|v|*v>o.rate_seq)else{return;};
            let Some(emitted)=f.next().and_then(exact).filter(|v|*v>o.rate_emitted&&*v<=now&&now-*v<TTL_MS)else{return;};
            let Some(duration_ms)=f.next().and_then(exact).filter(|v|(900..=2500).contains(v)&&*v<=emitted)else{return;};
            let Some(frames)=f.next().and_then(exact).filter(|v|(1..=1024).contains(v))else{return;};
            let Some(bytes)=f.next().and_then(exact).filter(|v|*v>=5*frames&&*v<=16_777_216*frames)else{return;};
            if f.next()!=Some("END_RATE")||f.next().is_some(){return;}
            o.rate_seq=seq;o.rate_emitted=emitted;o.rate=Some(RateSnapshot{duration_ms,frames,bytes,emitted});return;
        }
        // Optional per-scene-epoch cumulative counters; older launchers leave
        // them unknown, wrong owner/age/replay cannot update the snapshot.
        if verb=="VRFUSION_STAGE_AGE_DROPS_V1" {
            if epoch!=o.epoch||epoch%2!=0||o.advice_conflict{return;}
            let Some(seq)=f.next().and_then(decimal).filter(|v|*v>o.age_seq)else{return;};
            let Some(emitted)=f.next().and_then(decimal).filter(|v|*v>o.age_emitted&&*v<=now&&now-*v<TTL_MS)else{return;};
            let Some(before_encode)=f.next().and_then(decimal)else{return;};
            let Some(before_send)=f.next().and_then(decimal)else{return;};
            if f.next()!=Some("END_DROPS")||f.next().is_some()||o.age_drops.is_some_and(|old|before_encode<old.before_encode||before_send<old.before_send){return;}
            // Only compare adjacent, still-current observations of the exact
            // same scene. A first report, report gap or retired epoch is not
            // evidence of the rate at which frames are being discarded now.
            let interval=o.age_drops.filter(|old|
                o.age_seq.checked_add(1)==Some(seq)&&now-old.emitted<TTL_MS)
                .map(|old|AgeDropsInterval{before_encode:before_encode-old.before_encode,
                    before_send:before_send-old.before_send,duration_ms:emitted-old.emitted});
            o.age_seq=seq;o.age_emitted=emitted;o.age_drops=Some(AgeDropsSnapshot{before_encode,before_send,interval,emitted});
            return;
        }
        // V1 lacked producer identity/time and cannot be current advice. V2
        // supplies a distinct source observation on the same host monotonic clock.
        if verb=="VRFUSION_VRAM_V2"&&epoch==o.epoch{
            // J6 never falls back to the last good sample on a malformed,
            // replayed or conflicting record. The original T3 cache is independent.
            o.advice_incomplete=true;
            let Some(seq)=f.next().and_then(decimal).filter(|v|*v>o.vram_seq)else{return;};
            let Some(emitted)=f.next().and_then(decimal).filter(|v|*v>o.vram_emitted&&*v<=now&&now-*v<TTL_MS)else{return;};
            let Some(pressure)=f.next().and_then(|v|match v{
                "unknown"=>Some(VramPressure::Unknown),
                "normal"=>Some(VramPressure::Normal),
                "elevated"=>Some(VramPressure::Elevated),
                "high"=>Some(VramPressure::High),
                "over_budget"=>Some(VramPressure::OverBudget),
                _=>None,
            })else{return;};
            let Some(usage_pm)=f.next().and_then(decimal).and_then(|v|u32::try_from(v).ok())else{return;};
            let Some(shrink_pm)=f.next().and_then(decimal).and_then(|v|u32::try_from(v).ok())else{return;};
            // Usage can exceed the budget, but shrink is a fraction of the baseline.
            if shrink_pm > 1000 { return; }
            let Some(suggest_lower_scale)=f.next().and_then(|v|match v{"0"=>Some(false),"1"=>Some(true),_=>None})else{return;};
            let Some(suppress_net_blame)=f.next().and_then(|v|match v{"0"=>Some(false),"1"=>Some(true),_=>None})else{return;};
            if f.next()!=Some("END_VRAM")||f.next().is_some()||suggest_lower_scale!=matches!(pressure,VramPressure::High|VramPressure::OverBudget)||
                suppress_net_blame!=matches!(pressure,VramPressure::Elevated|VramPressure::High|VramPressure::OverBudget)||
                (pressure==VramPressure::Unknown&&(usage_pm!=0||shrink_pm!=0)){return;}
            o.vram_seq=seq;o.vram_emitted=emitted;
            o.advice_incomplete=false;
            o.vram=Some(VramSnapshot{pressure,usage_pm,shrink_pm,suggest_lower_scale,suppress_net_blame,emitted});
            return;
        }
        if verb!="VRFUSION_STAGE_V1"||epoch!=o.epoch||epoch%2!=0{return;}
        let Some(seq)=f.next().and_then(decimal).filter(|v|*v>o.seq)else{return;};
        let Some(count)=f.next().and_then(decimal).filter(|v|(1..=128).contains(v))else{return;};
        let Some(emitted)=f.next().and_then(decimal).filter(|v|*v>0&&*v>=o.emitted&&*v<=now&&now-*v<TTL_MS)else{return;};
        let mut us=[0;4];for s in &mut us{let Some(v)=f.next().and_then(decimal).filter(|v|*v<=10_000_000)else{return;};*s=v;}
        if f.next().is_some()||us[..3].iter().any(|v|*v>us[3]){return;}
        o.seq=seq;o.emitted=emitted;o.stage=Some(Snapshot{count:count as u16,us,emitted});
    }
    pub fn adapter_failure(&self)->Option<Code>{
        let o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some()||o.video_retired{return None;}
        o.adapter_failure
    }
    #[cfg(test)]
    pub fn snapshot(&self,now:u64)->Option<Snapshot>{self.snapshot_with_clock(||now)}
    #[cfg(test)]
    pub(super) fn snapshot_with_clock(&self,clock:impl FnOnce()->u64)->Option<Snapshot>{self.video_metrics_with_clock(clock).0}
    #[cfg(test)]
    pub(super) fn stage_and_age_with_clock(&self,clock:impl FnOnce()->u64)->(Option<Snapshot>,Option<AgeDropsSnapshot>){
        let (stage,age,_)=self.video_metrics_with_clock(clock);(stage,age)
    }
    #[cfg(test)]
    pub(super) fn rate_snapshot_with_clock(&self,clock:impl FnOnce()->u64)->Option<RateSnapshot>{self.video_metrics_with_clock(clock).2}
    // One coherent owner/epoch/clock observation for all scene metrics.
    pub(super) fn video_metrics_with_clock(&self,clock:impl FnOnce()->u64)->(Option<Snapshot>,Option<AgeDropsSnapshot>,Option<RateSnapshot>){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some()||o.video_retired{return (None,None,None);}
        let now=clock();
        if !o.observe_video_clock(now){return (None,None,None);}
        (o.stage.filter(|s|now>=s.emitted&&now-s.emitted<TTL_MS),
         o.age_drops.filter(|s|!o.advice_conflict&&now>=s.emitted&&now-s.emitted<TTL_MS),
         o.rate.filter(|r|!o.advice_conflict&&now>=r.emitted&&now-r.emitted<TTL_MS))
    }
    #[cfg(test)]
    pub fn vram_snapshot(&self,now:u64)->Option<VramSnapshot>{self.vram_snapshot_with_clock(||now)}
    pub(super) fn vram_snapshot_with_clock(&self,clock:impl FnOnce()->u64)->Option<VramSnapshot>{
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some()||o.video_retired{return None;}
        let now=clock();
        if !o.observe_video_clock(now){return None;}
        o.vram.filter(|s|now>=s.emitted&&now-s.emitted<TTL_MS)
    }
    pub(super) fn advice_receipt(&self,clock:impl FnOnce()->u64)->Result<AdviceReceipt,AdviceGap>{
        let mut o=self.0.lock().map_err(|_|AdviceGap::Ambiguous)?;
        if o.end.is_some()||o.video_retired{return Err(AdviceGap::Owner);}
        let now=clock();
        if !o.observe_video_clock(now){return Err(AdviceGap::Stale);}
        if o.generation==0||o.epoch==0{return Err(AdviceGap::Owner);}
        if o.advice_conflict||o.advice_incomplete{return Err(AdviceGap::Ambiguous);}
        let sample=o.vram.ok_or(AdviceGap::Missing)?;
        if !now.checked_sub(sample.emitted).is_some_and(|age|age<TTL_MS){return Err(AdviceGap::Stale);}
        Ok(AdviceReceipt{scope:o.advice_scope.clone(),sequence:o.vram_seq,emitted:sample.emitted,pressure:sample.pressure,usage_pm:sample.usage_pm,shrink_pm:sample.shrink_pm,observed_now:now})
    }
}
#[cfg(test)]
mod tests{
    #[test]
    fn native_scene_rate_exact_payload_epoch_and_ttl(){
        let s=Session::default();let line="VRFUSION_STAGE_RATE_V1 ff 2 1 2000 1000 2 250000 END_RATE";
        s.record(line,2000);assert!(s.rate_snapshot_with_clock(||2000).is_none());
        s.record("VRFUSION_STAGE_OWNER_V1 ff 2",2000);s.record(line,2000);
        let sample=s.rate_snapshot_with_clock(||2000).unwrap();assert_eq!((sample.frames,sample.bytes,sample.mbps()),(2,250000,2.0));
        for bad in ["VRFUSION_STAGE_RATE_V1 ff 2 1 2001 1000 2 250000 END_RATE","VRFUSION_STAGE_RATE_V1 aa 2 2 2001 1000 2 250000 END_RATE","VRFUSION_STAGE_RATE_V1 ff 2 2 2001 899 2 250000 END_RATE","VRFUSION_STAGE_RATE_V1 ff 2 2 2001 1000 2 33554433 END_RATE","VRFUSION_STAGE_RATE_V1 ff 2 2 2001 1000 0 0 END_RATE","VRFUSION_STAGE_RATE_V1 ff 2 2 2001 1000 2 250000","VRFUSION_STAGE_RATE_V1 ff 2 2 4001 1000 2 250000 END_RATE"]{
            s.record(bad,2001);assert_eq!(s.rate_snapshot_with_clock(||2001),Some(sample));
        }
        assert_eq!(s.rate_snapshot_with_clock(||4499),Some(sample));assert!(s.rate_snapshot_with_clock(||4500).is_none());
        s.record("VRFUSION_STAGE_EPOCH_V1 ff 3",4501);s.record("VRFUSION_STAGE_RATE_V1 ff 3 2 4501 1000 2 250000 END_RATE",4501);assert!(s.rate_snapshot_with_clock(||4501).is_none());
        s.record("VRFUSION_STAGE_EPOCH_V1 ff 4",4502);s.record("VRFUSION_STAGE_RATE_V1 ff 4 2 4502 1000 2 250000 END_RATE",4502);assert!(s.rate_snapshot_with_clock(||4502).is_some());
        assert!(s.rate_snapshot_with_clock(||4501).is_none());s.record("VRFUSION_STAGE_RATE_V1 ff 4 3 4503 1000 2 250000 END_RATE",4503);assert!(s.rate_snapshot_with_clock(||4503).is_none());
        let t=Session::default();t.record("VRFUSION_STAGE_OWNER_V1 ff 2",2000);t.record(line,2000);t.retire_stdout();assert!(t.rate_snapshot_with_clock(||2000).is_none());
    }
    #[test]
    fn native_age_drops_exact_epoch_source_and_ttl(){
        let s=Session::default();
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 100 0 2 END_DROPS",100);
        assert_eq!(s.stage_and_age_with_clock(||100).1,None);
        s.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 100 0 2 END_DROPS",100);
        let good=s.stage_and_age_with_clock(||100).1.unwrap();assert_eq!((good.before_encode,good.before_send),(0,2));
        for bad in ["VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 101 0 3 END_DROPS","VRFUSION_STAGE_AGE_DROPS_V1 aa 2 2 101 0 3 END_DROPS",
            "VRFUSION_STAGE_AGE_DROPS_V1 ff 2 2 101 0 1 END_DROPS","VRFUSION_STAGE_AGE_DROPS_V1 ff 2 2 101 0 3"]{
            s.record(bad,101);assert_eq!(s.stage_and_age_with_clock(||101).1,Some(good));
        }
        assert_eq!(s.stage_and_age_with_clock(||2600).1,None);
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 2601 0 2 END_DROPS",2601);assert_eq!(s.stage_and_age_with_clock(||2601).1,None);
        s.record("VRFUSION_STAGE_EPOCH_V1 ff 3",2602);s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 3 2 2602 0 0 END_DROPS",2602);
        assert_eq!(s.stage_and_age_with_clock(||2602).1,None);
        s.record("VRFUSION_STAGE_EPOCH_V1 ff 4",2603);s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 4 2 2603 0 0 END_DROPS",2603);
        assert_eq!(s.stage_and_age_with_clock(||2603).1.unwrap().before_send,0);
        s.retire_stdout();assert_eq!(s.stage_and_age_with_clock(||2604).1,None);
    }
    #[test]
    fn age_drop_interval_only_adjacent_live_owned_reports(){
        let s=Session::default();
        s.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 1 100 8 12 END_DROPS",100);
        assert_eq!(s.stage_and_age_with_clock(||100).1.unwrap().interval,None);
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 2 1100 11 17 END_DROPS",1100);
        let sample=s.stage_and_age_with_clock(||1100).1.unwrap();
        assert_eq!(sample.interval,Some(AgeDropsInterval{before_encode:3,before_send:5,duration_ms:1000}));
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 2 1101 12 18 END_DROPS",1101);
        assert_eq!(s.stage_and_age_with_clock(||1101).1,Some(sample));
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 4 1200 15 18 END_DROPS",1200);
        assert_eq!(s.stage_and_age_with_clock(||1200).1.unwrap().interval,None);
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 5 2200 15 18 END_DROPS",2200);
        assert_eq!(s.stage_and_age_with_clock(||2200).1.unwrap().interval,
            Some(AgeDropsInterval{before_encode:0,before_send:0,duration_ms:1000}));
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 2 6 4700 20 24 END_DROPS",4700);
        assert_eq!(s.stage_and_age_with_clock(||4700).1.unwrap().interval,None);
        s.record("VRFUSION_STAGE_EPOCH_V1 ff 4",4701);
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 4 7 4701 0 0 END_DROPS",4701);
        assert_eq!(s.stage_and_age_with_clock(||4701).1.unwrap().interval,None);
        s.record("VRFUSION_STAGE_AGE_DROPS_V1 ff 4 8 5701 0 2 END_DROPS",5701);
        assert_eq!(s.stage_and_age_with_clock(||5701).1.unwrap().interval.unwrap().before_send,2);
        assert_eq!(s.stage_and_age_with_clock(||8201).1,None);
    }
    #[test]
    fn contrast_receipt_exact_owner_and_strength(){
        let a=Session::default();
        assert_eq!(a.contrast_snapshot(),None);
        a.arm_contrast(20);
        assert_eq!(a.contrast_snapshot(),Some((20,false)));
        a.record_contrast(false,"VRFUSION_CONTRAST_V1 20",true,false);
        assert_eq!(a.contrast_snapshot(),Some((20,false)));
        a.record_contrast(true,"VRFUSION_CONTRAST_V1 20",true,false);
        assert_eq!(a.contrast_snapshot(),Some((20,true)));
        a.record_contrast(true,"VRFUSION_CONTRAST_V1 20",true,false);
        assert_eq!(a.contrast_snapshot(),Some((20,true)));
        a.retire_stdout();
        assert_eq!(a.contrast_snapshot(),None);
        a.arm_contrast(20);
        assert_eq!(a.contrast_snapshot(),None);
        for bad in ["VRFUSION_CONTRAST_V1 020","VRFUSION_CONTRAST_V1 19","VRFUSION_CONTRAST_V1 20 extra"]{
            let b=Session::default();b.arm_contrast(20);
            b.record_contrast(true,bad,true,false);
            assert_eq!(b.contrast_snapshot(),None);
        }
        let b=Session::default();b.record_contrast(true,"VRFUSION_CONTRAST_V1 20",true,false);b.arm_contrast(20);
        assert_eq!(b.contrast_snapshot(),None);
        let b=Session::default();b.arm_contrast(20);b.record_contrast(true,"VRFUSION_CONTRAST_V1 20",false,false);
        assert_eq!(b.contrast_snapshot(),None);
        let b=Session::default();b.arm_contrast(20);b.record_contrast(true,"VRFUSION_CONTRAST_V1 20",true,true);
        assert_eq!(b.contrast_snapshot(),None);
        let b=Session::default();b.arm_contrast(20);b.finish(OwnedExit::Clean);
        assert_eq!(b.contrast_snapshot(),None);
    }

    use super::*;
    #[test]fn appkey_scene_token_is_owned_independently_of_video_generation(){
        let owner=Session::default();let token=owner.scene_owner();let other=Session::default();
        assert!(!Arc::ptr_eq(&token,&other.scene_owner()));
        owner.clear();
        assert!(Arc::ptr_eq(&token,&owner.scene_owner()));
        assert!(!token.load(Ordering::Acquire));
        owner.finish(OwnedExit::Clean);
        assert!(token.load(Ordering::Acquire)&&Arc::ptr_eq(&token,&owner.scene_owner()));
        assert!(!other.scene_owner().load(Ordering::Acquire));
    }
    #[test]fn audio_clock_owner_is_independent_of_video_clear_and_irreversibly_retired(){
        const NONCE:&str="0123456789abcdef0123456789abcdef";
        const OTHER:&str="fedcba9876543210fedcba9876543210";
        let report=|nonce,at|format!("VRFUSION_AUDIO_CLOCK_V1 {nonce} {at} 3 1 1 1 1");
        let counts=AudioClockCounts{packets:3,pairs:1,unusable:1,no_delta:1,exact:true};
        let owner=Session::default();let replacement=Session::default();
        assert!(owner.audio_clock_request_open());
        owner.record_audio_clock_with_clock(true,&report(NONCE,100),true,false,||100);
        assert!(owner.audio_clock_snapshot_with_clock(||100).is_none());
        owner.arm_audio_clock(NONCE);
        assert!(!owner.audio_clock_request_open());
        owner.record_audio_clock_with_clock(true,&report(NONCE,100),true,false,||100);
        assert_eq!(owner.audio_clock_snapshot_with_clock(||100),Some(counts));
        owner.record("VRFUSION_STAGE_CLEAR_V1",101);owner.clear();
        assert_eq!(owner.audio_clock_snapshot_with_clock(||8_099),Some(counts));
        assert!(owner.audio_clock_snapshot_with_clock(||8_100).is_none());
        owner.record_audio_clock_with_clock(true,&report(NONCE,8_101),true,false,||8_101);
        assert_eq!(owner.audio_clock_snapshot_with_clock(||8_101),Some(counts));
        owner.retire_audio_clock();
        assert!(!owner.audio_clock_request_open());
        owner.arm_audio_clock(NONCE);owner.clear();
        owner.record_audio_clock_with_clock(true,&report(NONCE,8_102),true,false,||8_102);
        assert!(owner.audio_clock_snapshot_with_clock(||8_102).is_none());
        replacement.arm_audio_clock(OTHER);
        replacement.record_audio_clock_with_clock(true,&report(NONCE,8_102),true,false,||8_102);
        assert!(replacement.audio_clock_snapshot_with_clock(||8_102).is_none());
        replacement.record_audio_clock_with_clock(true,&report(OTHER,8_103),true,false,||8_103);
        assert_eq!(replacement.audio_clock_snapshot_with_clock(||8_103),Some(counts));
        replacement.finish(OwnedExit::Clean);replacement.clear();
        assert!(!replacement.audio_clock_request_open());
        replacement.arm_audio_clock(OTHER);
        assert!(replacement.audio_clock_snapshot_with_clock(||8_104).is_none());
        let cancelled=Session::default();cancelled.retire_audio_clock();cancelled.arm_audio_clock(NONCE);
        cancelled.record_audio_clock_with_clock(true,&report(NONCE,100),true,false,||100);
        assert!(cancelled.audio_clock_snapshot_with_clock(||100).is_none());
    }
    #[test]fn adapter_evidence_requires_own_attempt_clear_and_never_claims_fallback(){
        let a=Session::default();let b=Session::default();
        a.record("VRFUSION_ADAPTER_V1 1 200 END_ADAPTER",1);
        assert_eq!(a.adapter_failure(),None);
        a.record("VRFUSION_ADAPTER_V1 2 0 END_ADAPTER",2);
        a.record("VRFUSION_ADAPTER_V1 3 201 END_ADAPTER",3);
        assert_eq!(a.adapter_failure(),Some(Code::AdapterLuidMismatch));assert_eq!(b.adapter_failure(),None);
        a.record("VRFUSION_STAGE_CLEAR_V1",4);
        assert_eq!(a.adapter_failure(),Some(Code::AdapterLuidMismatch));assert!(a.snapshot(4).is_none());
        a.record("VRFUSION_ADAPTER_V1 2 200 END_ADAPTER",5);
        assert_eq!(a.adapter_failure(),Some(Code::AdapterLuidMismatch));
        a.record("VRFUSION_ADAPTER_V1 4 200 END_ADAPTER",6);
        assert_eq!(a.adapter_failure(),None);
        a.record("VRFUSION_ADAPTER_V1 5 0 END_ADAPTER",7);
        a.record("VRFUSION_ADAPTER_V1 6 200 END_ADAPTER",8);
        assert_eq!(a.adapter_failure(),Some(Code::NoNvidiaAdapter));
        a.record("VRFUSION_ADAPTER_V1 7 0 END_ADAPTER",9);
        a.record("VRFUSION_ADAPTER_V1 8 201 END_ADAPTE",10);
        assert_eq!(a.adapter_failure(),None);
        a.record("VRFUSION_ADAPTER_V1 9 0 END_ADAPTER",11);
        a.record("VRFUSION_ADAPTER_V1 10 201 END_ADAPTER",12);
        assert_eq!(a.adapter_failure(),Some(Code::AdapterLuidMismatch));
        a.retire_stdout();assert_eq!(a.adapter_failure(),None);
        a.record("VRFUSION_ADAPTER_V1 11 0 END_ADAPTER",13);
        a.record("VRFUSION_ADAPTER_V1 12 200 END_ADAPTER",14);
        assert_eq!(a.adapter_failure(),None);
        b.record("VRFUSION_ADAPTER_V1 1 0 END_ADAPTER",1);
        b.record("VRFUSION_ADAPTER_V1 2 200 END_ADAPTER",2);
        b.record("VRFUSION_ADAPTER_V2 3 202 END_ADAPTER",3);
        assert_eq!(b.adapter_failure(),None);
        b.finish(OwnedExit::Clean);assert_eq!(b.adapter_failure(),None);
    }
    #[test]fn terminal_diagnostic_is_atomic_with_exact_owner_exit(){
        let failed=Session::default();let replacement=Session::default();
        failed.finish_with_diagnostic(OwnedExit::Failed,Some(Code::ResourceBusy));
        failed.clear();
        failed.finish_with_diagnostic(OwnedExit::Failed,Some(Code::AdbSelectedUnavailable));
        assert_eq!(failed.finished(),Some((OwnedExit::Failed,Some(Code::ResourceBusy))));
        assert!(replacement.finished().is_none());
        for end in [OwnedExit::Clean,OwnedExit::Unobserved]{
            let session=Session::default();
            session.finish_with_diagnostic(end,Some(Code::ResourceBusy));
            assert_eq!(session.finished(),Some((end,None)));
        }
    }
    #[test]fn stdout_retirement_is_atomic_irreversible_and_owner_local(){
        const NONCE:&str="0123456789abcdef0123456789abcdef";
        let owner=Session::default();let replacement=Session::default();
        let seed=|owner:&Session,g:&str,at:u64|{
            owner.record(&format!("VRFUSION_STAGE_OWNER_V1 {g} 2"),at);
            owner.record(&format!("VRFUSION_STAGE_V1 {g} 2 1 1 {at} 1 2 3 6"),at);
            owner.record(&format!("VRFUSION_VRAM_V2 {g} 2 1 {at} high 950 0 1 1 END_VRAM"),at);
        };
        owner.arm_audio_clock(NONCE);
        let audio=|at|format!("VRFUSION_AUDIO_CLOCK_V1 {NONCE} {at} 3 1 1 1 1");
        owner.record_audio_clock_with_clock(true,&audio(100),true,false,||100);
        seed(&owner,"ff",100);
        // Encoder replacement is reversible; audio remains independent.
        owner.record("VRFUSION_STAGE_CLEAR_V1",101);seed(&owner,"fe",101);
        assert!(owner.snapshot(101).is_some()&&owner.vram_snapshot(101).is_some());
        assert!(owner.audio_clock_snapshot_with_clock(||101).is_some());
        owner.retire_stdout();
        assert!(owner.snapshot(101).is_none()&&owner.vram_snapshot(101).is_none());
        assert!(owner.audio_clock_snapshot_with_clock(||101).is_none());
        assert!(owner.ended().is_none());
        owner.clear();owner.record("VRFUSION_STAGE_CLEAR_V1",102);seed(&owner,"fd",102);
        owner.arm_audio_clock(NONCE);owner.record_audio_clock_with_clock(true,&audio(102),true,false,||102);
        assert!(owner.snapshot(102).is_none()&&owner.vram_snapshot(102).is_none());
        assert!(owner.audio_clock_snapshot_with_clock(||102).is_none());
        owner.retire_stdout();
        seed(&replacement,"fd",102);replacement.arm_audio_clock(NONCE);
        replacement.record_audio_clock_with_clock(true,&audio(102),true,false,||102);
        assert!(replacement.snapshot(102).is_some()&&replacement.vram_snapshot(102).is_some());
        assert!(replacement.audio_clock_snapshot_with_clock(||102).is_some());
        owner.finish(OwnedExit::Clean);assert_eq!(owner.ended(),Some(OwnedExit::Clean));
        assert!(replacement.ended().is_none());
    }
    #[test]fn finished_owner_cannot_be_revived_by_clear_or_late_data(){
        let old=Session::default();let replacement=Session::default();
        old.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        old.record("VRFUSION_STAGE_V1 ff 2 3 2 100 1 2 3 5",100);
        old.finish(OwnedExit::Failed);
        old.clear();
        old.record("VRFUSION_STAGE_CLEAR_V1",101);
        old.record("VRFUSION_STAGE_OWNER_V1 ff 2",101);
        old.record("VRFUSION_STAGE_V1 ff 2 4 2 101 1 2 3 5",101);
        old.finish(OwnedExit::Clean);
        assert_eq!(old.ended(),Some(OwnedExit::Failed));assert!(old.snapshot(101).is_none());
        assert!(replacement.ended().is_none());
    }
    #[test]fn equal_timestamp_requires_new_seq_and_does_not_extend_ttl(){
        let one=Session::default();
        one.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        one.record("VRFUSION_STAGE_V1 ff 2 3 2 100 1 2 3 5",100);
        one.record("VRFUSION_STAGE_V1 ff 2 4 2 100 2 2 3 5",101);
        assert_eq!(one.snapshot(101).unwrap().us,[2,2,3,5]);
        one.record("VRFUSION_STAGE_V1 ff 2 4 2 100 4 2 3 5",102); // duplicate
        one.record("VRFUSION_STAGE_V1 ff 2 5 2 99 4 2 3 5",102); // backwards clock
        assert_eq!(one.snapshot(102).unwrap().us,[2,2,3,5]);
        one.record("VRFUSION_STAGE_EPOCH_V1 ff 4",103);
        assert!(one.snapshot(103).is_none());
        one.record("VRFUSION_STAGE_V1 ff 4 6 2 100 3 2 3 5",103);
        assert_eq!(one.snapshot(103).unwrap().us,[3,2,3,5]);
        assert!(one.snapshot(2600).is_none()); // equal source time never extends age
        one.record("VRFUSION_STAGE_V1 ff 4 7 2 100 4 2 3 5",2600);
        assert!(one.snapshot(2600).is_none());
    }
    #[test]fn owner_epoch_replay_ttl_and_replacement(){
        let one=Session::default();let two=Session::default();
        let data="VRFUSION_STAGE_V1 ff 2 3 2 100 1 2 3 5";
        one.record(data,100);assert!(one.snapshot(100).is_none());
        one.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        one.record(data,100);assert_eq!(one.snapshot(100).unwrap().us,[1,2,3,5]);
        one.record("VRFUSION_STAGE_V1 ff 2 3 2 200 1 2 3 5",200);
        assert!(one.snapshot(2600).is_none());
        one.record("VRFUSION_STAGE_V1 ff 2 4 2 4000 1 2 3 5",3000);assert!(one.snapshot(3000).is_none());
        one.record("VRFUSION_STAGE_EPOCH_V1 ff 3",3000);
        one.record("VRFUSION_STAGE_V1 ff 3 5 2 3000 1 2 3 5",3000);assert!(one.snapshot(3000).is_none());
        one.record("VRFUSION_STAGE_EPOCH_V1 ff 4",3000);
        one.record("VRFUSION_STAGE_V1 ff 4 7 3 3000 2 2 3 5",3000);assert_eq!(one.snapshot(3000).unwrap().count,3);
        assert!(two.snapshot(3000).is_none());
        one.clear();assert!(one.snapshot(3000).is_none());
        one.record("VRFUSION_STAGE_OWNER_V1 1 2",3000);
        one.record("VRFUSION_STAGE_V1 ff 4 8 3 3001 2 2 3 5",3001);assert!(one.snapshot(3001).is_none());
    }
    #[test]fn production_video_clock_sample_is_owned_and_normal_expiry_recovers(){
        let owner=Session::default();
        owner.record_with_clock("VRFUSION_STAGE_OWNER_V1 ff 2",||{assert!(owner.0.try_lock().is_err());100});
        owner.record_with_clock("VRFUSION_STAGE_V1 ff 2 1 1 100 1 2 3 6",||{assert!(owner.0.try_lock().is_err());100});
        owner.record_with_clock("VRFUSION_VRAM_V2 ff 2 1 100 normal 100 0 0 0 END_VRAM",||100);
        assert!(owner.snapshot_with_clock(||{assert!(owner.0.try_lock().is_err());100}).is_some());
        assert!(owner.vram_snapshot_with_clock(||{assert!(owner.0.try_lock().is_err());2600}).is_none());
        assert!(owner.snapshot(2600).is_none());
        owner.record_with_clock("VRFUSION_STAGE_V1 ff 2 2 1 2601 1 2 3 6",||2601);
        owner.record_with_clock("VRFUSION_VRAM_V2 ff 2 2 2601 high 950 0 1 1 END_VRAM",||2601);
        assert!(owner.snapshot(2601).is_some()&&owner.vram_snapshot(2601).is_some());
        assert!(owner.advice_receipt(||{assert!(owner.0.try_lock().is_err());2601}).is_ok());
    }
    #[test]fn expired_video_receipts_never_revive_on_regressed_host_clock(){
        let owner=Session::default();
        owner.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        owner.record("VRFUSION_STAGE_V1 ff 2 1 1 100 1 2 3 6",100);
        owner.record("VRFUSION_VRAM_V2 ff 2 1 100 high 950 0 1 1 END_VRAM",100);
        assert!(owner.snapshot(100).is_some()&&owner.vram_snapshot(100).is_some());
        assert!(owner.advice_receipt(||100).is_ok());
        assert!(owner.snapshot(2600).is_none()&&owner.vram_snapshot(2600).is_none());
        assert!(owner.snapshot(101).is_none()&&owner.vram_snapshot(101).is_none());
        assert!(owner.advice_receipt(||101).is_err());
        owner.clear();owner.record("VRFUSION_STAGE_OWNER_V1 fe 2",2700);
        owner.record("VRFUSION_STAGE_V1 fe 2 1 1 2700 1 2 3 6",2700);
        owner.record("VRFUSION_VRAM_V2 fe 2 1 2700 high 950 0 1 1 END_VRAM",2700);
        assert!(owner.snapshot(2700).is_none()&&owner.vram_snapshot(2700).is_none());
        assert!(owner.advice_receipt(||2700).is_err());
        // Adapter classification and a new launcher owner are independent.
        owner.record("VRFUSION_ADAPTER_V1 1 0 END_ADAPTER",2700);
        owner.record("VRFUSION_ADAPTER_V1 2 201 END_ADAPTER",2700);
        assert_eq!(owner.adapter_failure(),Some(Code::AdapterLuidMismatch));
        let replacement=Session::default();
        replacement.record("VRFUSION_STAGE_OWNER_V1 fe 2",2700);
        replacement.record("VRFUSION_STAGE_V1 fe 2 1 1 2700 1 2 3 6",2700);
        assert!(replacement.snapshot(2700).is_some());
    }
    #[test]fn impossible_vram_shrink_does_not_refresh_or_replace_over_budget(){
        let s=Session::default();
        s.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        s.record("VRFUSION_VRAM_V2 ff 2 1 100 over_budget 1050 1000 1 1 END_VRAM",100);
        let original=s.vram_snapshot(100).unwrap();
        assert_eq!((original.usage_pm,original.shrink_pm),(1050,1000));
        for shrink in [1001,u32::MAX] {
            s.record(&format!("VRFUSION_VRAM_V2 ff 2 2 101 normal 10 {shrink} 0 0 END_VRAM"),101);
            assert_eq!(s.vram_snapshot(101),Some(original));
        }
        assert!(s.vram_snapshot(100+TTL_MS).is_none());
    }
    #[test]fn vram_advisory_is_owner_epoch_ttl_bound_and_rejects_malformed(){
        let s=Session::default();
        let good="VRFUSION_VRAM_V2 ff 2 1 100 high 950 220 1 1 END_VRAM";
        s.record(good,100);assert!(s.vram_snapshot(100).is_none());
        s.record("VRFUSION_STAGE_OWNER_V1 ff 2",100);
        s.record("VRFUSION_VRAM_V1 ff 2 high 950 220 1 1",100);
        assert!(s.vram_snapshot(100).is_none());
        s.record(good,200); // producer clock, NOT pipe receipt
        let original=VramSnapshot{pressure:VramPressure::High,usage_pm:950,shrink_pm:220,suggest_lower_scale:true,suppress_net_blame:true,emitted:100};
        assert_eq!(s.vram_snapshot(200),Some(original));
        // Host clock regression is now a separate terminal video lifetime
        // test, rather than a harmless nonmonotone read within this fixture.
        for bad in [
            good,
            "VRFUSION_VRAM_V2 ff 2 1 250 normal 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 100 normal 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 99 normal 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 251 normal 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 0 normal 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 aa 2 2 250 normal 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 3 2 250 normal 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 250 bogus 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 250 normal 100 0 0 0 END_VRA",
            "VRFUSION_VRAM_V2 ff 2 2 250 normal 100 0 0 0 END_VRAM extra",
            "VRFUSION_VRAM_V2 ff 2 2 250 normal 4294967296 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 18446744073709551616 250 normal 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 250 high 100 0 0 1 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 250 elevated 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V2 ff 2 2 250 unknown 100 0 0 0 END_VRAM",
            "VRFUSION_VRAM_V1 ff 2 normal 100 0 0 0",
        ]{s.record(bad,250);assert_eq!(s.vram_snapshot(250),Some(original),"{bad}");}
        assert_eq!(s.vram_snapshot(100+TTL_MS-1),Some(original));
        s.record("VRFUSION_VRAM_V2 ff 2 2 101 normal 100 0 0 0 END_VRAM",101+TTL_MS);
        assert!(s.vram_snapshot(101+TTL_MS).is_none());
        s.record(good,101+TTL_MS);assert!(s.vram_snapshot(101+TTL_MS).is_none());
        s.record("VRFUSION_STAGE_EPOCH_V1 ff 3",3000);assert!(s.vram_snapshot(3000).is_none());
        s.record("VRFUSION_VRAM_V2 ff 2 2 3000 normal 100 0 0 0 END_VRAM",3000);
        assert!(s.vram_snapshot(3000).is_none());
        // Local allocation pressure is useful even in an odd (black) epoch.
        s.record("VRFUSION_VRAM_V2 ff 3 2 3000 over_budget 1050 0 1 1 END_VRAM",3000);
        assert_eq!(s.vram_snapshot(3000).unwrap().pressure,VramPressure::OverBudget);
        assert!(s.snapshot(3000).is_none());
        s.record("VRFUSION_STAGE_EPOCH_V1 ff 4",3100);assert!(s.vram_snapshot(3100).is_none());
        s.record("VRFUSION_VRAM_V2 ff 4 2 3100 normal 100 0 0 0 END_VRAM",3100);
        assert!(s.vram_snapshot(3100).is_none());
        s.record("VRFUSION_VRAM_V2 ff 4 3 3100 unknown 0 0 0 0 END_VRAM",3100);
        assert_eq!(s.vram_snapshot(3100).unwrap().pressure,VramPressure::Unknown);
        s.clear();assert!(s.vram_snapshot(3100).is_none());
        s.record("VRFUSION_STAGE_OWNER_V1 1 2",3200);
        s.record("VRFUSION_VRAM_V2 ff 4 4 3200 high 950 0 1 1 END_VRAM",3200);
        assert!(s.vram_snapshot(3200).is_none());
        s.record("VRFUSION_VRAM_V2 1 2 1 3200 normal 100 0 0 0 END_VRAM",3200);
        assert!(s.vram_snapshot(3200).is_some());
        s.finish(OwnedExit::Clean);
        s.record("VRFUSION_VRAM_V2 1 2 2 3201 normal 100 0 0 0 END_VRAM",3201);
        assert!(s.vram_snapshot(3201).is_none());
    }
}
