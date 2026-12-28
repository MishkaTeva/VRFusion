//! Read-only native PC stage summary, scoped to the one launcher owned by this UI.
use std::sync::{Arc,Mutex};
use crate::diagnostic::Code;

const TTL_MS:u64=2500;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Snapshot {
    pub count:u16,
    pub us:[u64;4],
    emitted:u64,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum OwnedExit { Clean, Failed, Unobserved }
#[derive(Default)]
struct Owner{
    end:Option<OwnedExit>,
    diagnostic:Option<Code>,
    generation:u64,
    epoch:u64,
    seq:u64,
    emitted:u64,
    stage:Option<Snapshot>,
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
    pub fn clear(&self){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        *o=Owner{end:o.end,diagnostic:o.diagnostic,..Owner::default()};
    }
    pub fn finish(&self,end:OwnedExit){
        self.finish_with_diagnostic(end,None);
    }
    pub fn finish_with_diagnostic(&self,end:OwnedExit,diagnostic:Option<Code>){
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_none(){
            let diagnostic=if end==OwnedExit::Failed{diagnostic}else{None};
            *o=Owner{end:Some(end),diagnostic,..Owner::default()};
        }
    }
    pub fn ended(&self)->Option<OwnedExit>{self.0.lock().unwrap_or_else(|e|e.into_inner()).end}
    pub fn finished(&self)->Option<(OwnedExit,Option<Code>)>{
        let o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        o.end.map(|end|(end,o.diagnostic))
    }
    pub fn record(&self,line:&str,now:u64){
        if line.len()>256||!line.is_ascii(){return;}
        let mut f=line.split(' ');
        let Some(verb)=f.next()else{return;};
        let mut o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if o.end.is_some(){return;}
        if verb=="VRFUSION_STAGE_CLEAR_V1"&&f.next().is_none(){*o=Owner::default();return;}
        let Some(g)=f.next().and_then(generation)else{return;};
        let Some(epoch)=f.next().and_then(decimal).filter(|v|*v!=0)else{return;};
        if verb=="VRFUSION_STAGE_OWNER_V1"&&f.next().is_none(){
            if o.generation==0{o.generation=g;o.epoch=epoch;}
            return;
        }
        if o.generation!=g{return;}
        if verb=="VRFUSION_STAGE_EPOCH_V1"&&f.next().is_none(){
            if epoch>o.epoch{o.epoch=epoch;o.stage=None;}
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
    pub fn snapshot(&self,now:u64)->Option<Snapshot>{
        let o=self.0.lock().unwrap_or_else(|e|e.into_inner());
        o.stage.filter(|s|now>=s.emitted&&now-s.emitted<TTL_MS)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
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
}
