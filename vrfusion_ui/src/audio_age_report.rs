//! Count-only receipt from the owned PC audio bridge. No identity or capture data.
const NS:&str="VRFUSION_AUDIO_AGE_";
const TTL:u64=2500;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(super) struct Counts {pub tx:u64,pub rx:u64}
#[derive(Clone,Copy)]
struct Sample{tick:u64,counts:Counts}
pub(super) struct ReportState{nonce:String,retired:bool,latest:Option<Sample>,last_now:Option<u64>}
pub(super) fn has_namespace(line:&str)->bool{line.contains(NS)}
fn decimal(s:&str)->Option<u64>{
    if s.is_empty()||s.len()>20||!s.bytes().all(|b|b.is_ascii_digit())||(s.len()>1&&s.starts_with('0')){return None;}
    s.parse().ok()
}
impl ReportState{
    pub(super) fn new(nonce:&str)->Option<Self>{
        (nonce.len()==32&&nonce.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))&&nonce.bytes().any(|b|b!=b'0'))
            .then(||Self{nonce:nonce.into(),retired:false,latest:None,last_now:None})
    }
    pub(super) fn retire(&mut self){self.retired=true;self.latest=None;}
    fn clock(&mut self,now:u64)->bool{
        if self.retired{return false;}
        if self.last_now.is_some_and(|last|now<last){self.retire();return false;}
        self.last_now=Some(now);true
    }
    pub(super) fn record(&mut self,stdout:bool,line:&str,terminated:bool,oversized:bool,now:u64){
        // Untrusted stderr never changes the owner or its receipt clock.
        if !has_namespace(line)||!stdout||!self.clock(now){return;}
        if !terminated||oversized||line.len()>160||!line.is_ascii(){self.retire();return;}
        let mut f=line.split(' ');
        let verb=f.next();
        if f.next()!=Some(self.nonce.as_str()){self.retire();return;}
        if verb==Some("VRFUSION_AUDIO_AGE_CLEAR_V1")&&f.next().is_none(){self.retire();return;}
        let parsed=(||{
            if verb!=Some("VRFUSION_AUDIO_AGE_V1"){return None;}
            let tick=decimal(f.next()?)?;
            let counts=Counts{tx:decimal(f.next()?)?,rx:decimal(f.next()?)?};
            // Delayed, well-formed current-owner records still fence
            // cumulative order. Their source age is checked by snapshot,
            // not used as a permanent retirement condition.
            (tick!=0&&tick<=now&&f.next()==Some("END_AGE")&&f.next().is_none())
                .then_some(Sample{tick,counts})
        })();
        let Some(sample)=parsed else{self.retire();return;};
        if let Some(old)=self.latest{
            // Replay does not refresh. A contradictory same-time report
            // is not an observation of this single cumulative stream.
            if sample.tick<old.tick{return;}
            if sample.tick==old.tick{
                if sample.counts!=old.counts{self.retire();}
                return;
            }
            if sample.counts.tx<old.counts.tx||sample.counts.rx<old.counts.rx{self.retire();return;}
        }
        self.latest=Some(sample);
    }
    pub(super) fn snapshot(&mut self,now:u64)->Option<Counts>{
        if !self.clock(now){return None;}
        self.latest.filter(|s|now>=s.tick&&now-s.tick<TTL).map(|s|s.counts)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    const N:&str="1234567890abcdef1234567890abcdef";
    fn report(t:u64,tx:u64,rx:u64)->String{format!("VRFUSION_AUDIO_AGE_V1 {N} {t} {tx} {rx} END_AGE")}
    #[test]fn current_scope_ttl_regression(){
        let mut s=ReportState::new(N).unwrap();
        s.record(true,&report(100,30,40),true,false,100);
        assert_eq!(s.snapshot(100),Some(Counts{tx:30,rx:40}));
        s.record(false,&report(101,90,90),true,false,101);
        assert_eq!(s.snapshot(101),Some(Counts{tx:30,rx:40}));
        s.record(true,&report(100,30,40),true,false,102);
        assert_eq!(s.snapshot(2599),Some(Counts{tx:30,rx:40}));assert_eq!(s.snapshot(2600),None);
        s.record(true,&report(2600,31,41),true,false,2600);
        assert_eq!(s.snapshot(2600),Some(Counts{tx:31,rx:41}));
        s.record(true,&report(2601,30,41),true,false,2601);
        assert_eq!(s.snapshot(2601),None);
        s.record(true,&report(2602,90,90),true,false,2602);assert_eq!(s.snapshot(2602),None);
    }
    #[test]fn delayed_valid_source_recovers_without_restamping_or_reset(){
        let mut s=ReportState::new(N).unwrap();
        s.record(true,&report(100,30,40),true,false,2600); // exactly expired in the pipe
        assert_eq!(s.snapshot(2600),None);
        s.record(true,&report(200,31,44),true,false,2800); // another delayed cumulative receipt
        assert_eq!(s.snapshot(2800),None);
        s.record(true,&report(2801,31,44),true,false,2802); // unchanged counters, newer emission
        assert_eq!(s.snapshot(2802),Some(Counts{tx:31,rx:44}));
        s.record(true,&report(200,31,44),true,false,2803); // stale replay
        assert_eq!(s.snapshot(2803),Some(Counts{tx:31,rx:44}));
        assert_eq!(s.snapshot(5300),Some(Counts{tx:31,rx:44}));
        assert_eq!(s.snapshot(5301),None); // receipt/replay never refreshes TTL
        s.record(true,&report(2802,30,45),true,false,5302); // even delayed regressions fence the owner
        s.record(true,&report(5303,32,45),true,false,5303);
        assert_eq!(s.snapshot(5303),None);
    }
    #[test]fn contradictory_tick_and_stderr_clock_do_not_publish_evidence(){
        let mut s=ReportState::new(N).unwrap();
        s.record(true,&report(100,30,40),true,false,100);
        s.record(false,&report(200,90,90),true,false,99); // ignored entirely
        assert_eq!(s.snapshot(101),Some(Counts{tx:30,rx:40}));
        s.record(true,&report(100,31,40),true,false,102);
        s.record(true,&report(103,32,42),true,false,103);
        assert_eq!(s.snapshot(103),None);
    }
    #[test]fn terminal_and_bad_framing(){
        for bad in [format!("VRFUSION_AUDIO_AGE_CLEAR_V1 {N}"),report(200,0,0)+" extra",report(200,0,0).replace(N,"bad"),report(201,0,0)]{
            let mut s=ReportState::new(N).unwrap();
            s.record(true,&report(100,0,0),true,false,100);
            s.record(true,&bad,true,false,200);
            s.record(true,&report(201,1,1),true,false,201);
            assert_eq!(s.snapshot(201),None);
        }
        let mut s=ReportState::new(N).unwrap();
        s.record(true,&report(100,0,0),true,false,100);
        assert_eq!(s.snapshot(99),None);
        assert!(ReportState::new("00000000000000000000000000000000").is_none());
    }
}
