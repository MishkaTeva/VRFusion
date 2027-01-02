//! Phone-local decoder activity, no cross-device timestamps or display FPS inferred.
use std::time::{Duration,Instant};
const MAX_AGE:Duration=Duration::from_secs(4);
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct DecoderActivity {
    generation:u64,seq:u64,
    pub interval:Duration,
    pub local_only:bool,pub complete_au:bool,
    pub queued:u32,pub timeouts:u32,pub too_large:u32,pub ready:u32,pub coalesced:u32,pub submitted:u32,
    pub stale_pts_dropped:Option<u32>,
    pub input_bytes:Option<u64>,
    received:Instant,age_at_receipt:Duration,
}
impl DecoderActivity {
    pub fn parse_modern(text:&str,request:Instant,received:Instant)->Option<Self>{
        let body=text.trim().strip_prefix("STAT:")?;
        let mut matches=body.split(';').filter_map(|s|s.strip_prefix("DEC_ACTIVITY_V1="));
        let raw=matches.next()?;
        if matches.next().is_some()||raw.len()>256{return None;}
        let mut parts=raw.split(',');
        let mut nums=[0u64;12];
        for n in &mut nums{
            let field=parts.next()?;
            if field.is_empty()||!field.bytes().all(|b|b.is_ascii_digit()){return None;}
            *n=field.parse().ok()?;
        }
        if parts.next().is_some()||nums[0]==0||nums[1]==0||nums[2]>=4000||!(2000..=10000).contains(&nums[3])||
            nums[4]>1||nums[5]>1||nums[6..].iter().any(|n|*n>100000)||nums[10]>nums[9]||nums[11]>nums[9]-nums[10]{return None;}
        // The additive group is optional. Only the exact same immutable window
        // may contribute a disjoint drop count. Missing/malformed older extensions
        // must never turn into a reported zero or poison the valid V1 base.
        let stale_pts_dropped=(||{
            let mut fields=body.split(';').filter_map(|s|s.strip_prefix("DEC_STALE_PTS_V1="));
            let raw=fields.next()?;
            if fields.next().is_some()||raw.len()>64{return None;}
            let mut parts=raw.split(',');let mut n=[0u64;3];
            for v in &mut n{let s=parts.next()?;if s.is_empty()||!s.bytes().all(|b|b.is_ascii_digit()){return None;}*v=s.parse().ok()?;}
            if parts.next().is_some()||n[0]!=nums[0]||n[1]!=nums[1]||n[2]>nums[9]-nums[10]-nums[11]{return None;}
            Some(n[2] as u32)
        })();
        // Bytes describe exactly the queued picture input units in this same
        // immutable decoder interval, not link bytes or delivered frames.
        let input_bytes=(||{
            let mut fields=body.split(';').filter_map(|s|s.strip_prefix("DEC_INPUT_BYTES_V1="));
            let raw=fields.next()?;if fields.next().is_some()||raw.len()>80{return None;}
            let mut parts=raw.split(',');let mut n=[0u64;3];
            for v in &mut n{let s=parts.next()?;if s.is_empty()||!s.bytes().all(|b|b.is_ascii_digit()){return None;}*v=s.parse().ok()?;if v.to_string()!=s{return None;}}
            if parts.next().is_some()||n[0]!=nums[0]||n[1]!=nums[1]||nums[6]==0||n[2]<nums[6]||n[2]>nums[6]*16_777_216{return None;}
            Some(n[2])
        })();
        // Conservative bound: source-relative age + entire command RTT, never subtract device clocks.
        let age=Duration::from_millis(nums[2]).checked_add(received.checked_duration_since(request)?)?;
        if age>=MAX_AGE{return None;}
        Some(Self {generation:nums[0],seq:nums[1],interval:Duration::from_millis(nums[3]),local_only:nums[4]==1,complete_au:nums[5]==1,
            queued:nums[6] as u32,timeouts:nums[7] as u32,too_large:nums[8] as u32,ready:nums[9] as u32,coalesced:nums[10] as u32,submitted:nums[11] as u32,stale_pts_dropped,input_bytes,received,age_at_receipt:age})
    }
    pub(super) fn input_mbps(self)->Option<f64>{self.input_bytes.map(|n|n as f64*8.0/(self.interval.as_secs_f64()*1_000_000.0))}
    pub(super) fn fresh_at(self,now:Instant)->bool{self.age(now).is_some()}
    // Android Sample.at is the publish/end time of a Window, and interval is
    // now-from at publication. Receipt age already charges the full RTT.
    // Add one millisecond for Android's elapsedRealtime integer quantization;
    // compare the conservative start, not merely the status request time.
    fn interval_after(self,now:Instant,floor:Instant)->bool{
        let Some(span)=self.age(now).and_then(|age|age.checked_add(self.interval))
            .and_then(|span|span.checked_add(Duration::from_millis(1))) else{return false;};
        now.checked_sub(span).is_some_and(|start|start>=floor)
    }
    fn age(self,now:Instant)->Option<Duration>{
        let age=self.age_at_receipt.checked_add(now.checked_duration_since(self.received)?)?;
        (age<MAX_AGE).then_some(age)
    }
}
/// Separate UI-owned Start scope; first current selected binding becomes the owner.
/// Any conflicting phone identity invalidates the scope for its remaining lifetime.
pub(crate) struct Owner<K>{
    started:Instant,key:Option<K>,route:Option<(u64,Instant)>,owned_observed_at:Option<Instant>,invalidated:bool,last:Option<DecoderActivity>,valid_last:bool,
}
impl<K:Clone+Eq> Owner<K>{
    pub fn new(started:Instant)->Self{Self{started,key:None,route:None,owned_observed_at:None,invalidated:false,last:None,valid_last:false}}
    pub fn observe(&mut self,key:Option<&K>,route:Option<(u64,Instant)>,sample:Option<DecoderActivity>,now:Instant)->Option<DecoderActivity>{
        if self.route!=route{
            self.route=route;self.owned_observed_at=route.map(|_|now);self.valid_last=false;
        }
        if self.invalidated{self.valid_last=false;return None;}
        let Some((_,floor))=route else{self.valid_last=false;return None;};
        let Some(key)=key else{self.valid_last=false;return None;};
        if self.key.as_ref().is_some_and(|k|k!=key){self.invalidated=true;self.last=None;return None;}
        self.key=Some(key.clone());
        let Some(sample)=sample else{self.valid_last=false;return None;};
        // H3 may have observed a route before we acquired owned Start. The
        // entire interval must follow the first owned-active observation too.
        let owned_floor=self.owned_observed_at?;
        if !sample.interval_after(now,self.started.max(floor).max(owned_floor)){self.valid_last=false;return None;}
        if let Some(old)=self.last{
            if sample.generation<old.generation||(sample.generation==old.generation&&sample.seq<old.seq){self.valid_last=false;return None;}
            if sample.generation==old.generation&&sample.seq==old.seq{
                // Same phone sample cannot become fresher by rereading it or
                // survive a route transition/absence. Keep its old watermark.
                return self.current(Some(key),route,now);
            }
        }
        self.last=Some(sample);self.valid_last=true;
        Some(sample)
    }
    pub fn current(&self,key:Option<&K>,route:Option<(u64,Instant)>,now:Instant)->Option<DecoderActivity>{
        let (_,floor)=route?;
        if self.invalidated||!self.valid_last||self.route!=route||self.key.as_ref()!=key{return None;}
        let owned_floor=self.owned_observed_at?;
        self.last.filter(|sample|sample.interval_after(now,self.started.max(floor).max(owned_floor)))
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn stale_pts_optional_exact_sample_and_bounds(){
        let at=Instant::now();let base="STAT:DEC_ACTIVITY_V1=4,1,100,2000,0,1,20,1,0,12,2,8";
        let parse=|extra:&str|DecoderActivity::parse_modern(&format!("{base}{extra}"),at,at).unwrap().stale_pts_dropped;
        assert_eq!(parse(""),None);
        assert_eq!(parse(";DEC_STALE_PTS_V1=4,1,0"),Some(0));
        assert_eq!(parse(";DEC_STALE_PTS_V1=4,1,2"),Some(2));
        for bad in [";DEC_STALE_PTS_V1=4,1,3",";DEC_STALE_PTS_V1=5,1,2",";DEC_STALE_PTS_V1=4,2,2",
            ";DEC_STALE_PTS_V1=4,1,-1",";DEC_STALE_PTS_V1=4,1,1,0",";DEC_STALE_PTS_V1=4,1,2;DEC_STALE_PTS_V1=4,1,0"]{
            assert_eq!(parse(bad),None,"{bad}");
        }
        let later=at+Duration::from_secs(3);let route=Some((0,at));let mut owner=Owner::new(at);
        assert!(owner.observe(Some(&7),route,None,at).is_none());
        let original=DecoderActivity::parse_modern(base,later,later).unwrap();
        assert_eq!(owner.observe(Some(&7),route,Some(original),later).unwrap().stale_pts_dropped,None);
        let revised=DecoderActivity::parse_modern(&format!("{base};DEC_STALE_PTS_V1=4,1,2"),later,later).unwrap();
        assert_eq!(owner.observe(Some(&7),route,Some(revised),later).unwrap().stale_pts_dropped,None);
        assert!(owner.observe(Some(&7),route,None,later).is_none());
        assert!(owner.observe(Some(&7),route,Some(revised),later).is_none());
    }
    #[test]fn input_payload_same_window_exact_and_never_resurrected(){
        let at=Instant::now();let base="STAT:DEC_ACTIVITY_V1=4,1,100,2000,0,1,20,1,0,12,2,8";
        let parse=|extra:&str|DecoderActivity::parse_modern(&format!("{base}{extra}"),at,at).unwrap();
        assert_eq!(parse("").input_mbps(),None);
        let good=parse(";DEC_INPUT_BYTES_V1=4,1,375000");assert_eq!((good.input_bytes,good.input_mbps()),(Some(375000),Some(1.5)));
        for bad in [";DEC_INPUT_BYTES_V1=4,2,375000",";DEC_INPUT_BYTES_V1=5,1,375000",";DEC_INPUT_BYTES_V1=4,1,0",";DEC_INPUT_BYTES_V1=4,1,19",";DEC_INPUT_BYTES_V1=4,1,335544321",";DEC_INPUT_BYTES_V1=4,1,0375000",";DEC_INPUT_BYTES_V1=4,1,375000,1",";DEC_INPUT_BYTES_V1=4,1,375000;DEC_INPUT_BYTES_V1=4,1,1"]{assert_eq!(parse(bad).input_bytes,None,"{bad}");}
        let later=at+Duration::from_secs(3);let route=Some((0,at));let mut owner=Owner::new(at);
        assert!(owner.observe(Some(&7),route,None,at).is_none());
        let original=DecoderActivity::parse_modern(base,later,later).unwrap();
        assert_eq!(owner.observe(Some(&7),route,Some(original),later).unwrap().input_bytes,None);
        let revised=DecoderActivity::parse_modern(&format!("{base};DEC_INPUT_BYTES_V1=4,1,375000"),later,later).unwrap();
        assert_eq!(owner.observe(Some(&7),route,Some(revised),later).unwrap().input_bytes,None);
        assert!(owner.observe(Some(&7),route,None,later).is_none());
        assert!(owner.observe(Some(&7),route,Some(revised),later).is_none());
    }
    #[test]fn modern_group_rtt_ttl_owner_and_duplicate(){
        let start=Instant::now();
        let receive=start+Duration::from_secs(3);
        let text="STAT:X=1;DEC_ACTIVITY_V1=4,1,100,2000,1,0,20,1,0,10,2,8";
        let a=DecoderActivity::parse_modern(text,receive-Duration::from_millis(100),receive).unwrap();
        assert!(a.local_only&&!a.complete_au);
        assert!(DecoderActivity::parse_modern(&(text.to_string()+";DEC_ACTIVITY_V1=4,1,100,2000,1,0,20,1,0,10,2,8"),receive,receive).is_none());
        assert!(DecoderActivity::parse_modern(&text.replace(",2,8",",2,9"),receive,receive).is_none());
        assert!(DecoderActivity::parse_modern(text,receive-Duration::from_secs(4),receive).is_none());
        let mut owner=Owner::new(start);
        assert!(owner.observe(Some(&1),None,Some(a),start).is_none());
        assert!(owner.observe(Some(&1),Some((0,start)),None,start).is_none());
        assert_eq!(owner.observe(Some(&1),Some((0,start)),Some(a),receive),Some(a));
        let later=receive+Duration::from_secs(2);
        let repeat=DecoderActivity::parse_modern(text,later,later).unwrap();
        assert_eq!(owner.observe(Some(&1),Some((0,start)),Some(repeat),later),Some(a));
        assert!(owner.observe(Some(&1),Some((0,start)),None,later).is_none());
        assert!(owner.observe(Some(&1),Some((0,start)),Some(repeat),later).is_none()); // absent/flush must not resurrect duplicate
        assert!(owner.observe(Some(&1),Some((0,start)),Some(repeat),receive+Duration::from_secs(4)).is_none());
        assert!(owner.observe(Some(&2),Some((0,start)),Some(a),receive).is_none());
        assert!(owner.observe(Some(&1),Some((0,start)),Some(a),receive).is_none());
        let mut newer=Owner::new(receive);
        assert!(newer.observe(Some(&1),Some((0,start)),Some(a),receive).is_none());
    }
    #[test]fn route_floor_whole_window_and_revocation(){
        let start=Instant::now();let floor=start+Duration::from_secs(3);
        let key=7;
        let sample=|seq:u64,age:u64,received:Instant,rtt:u64|DecoderActivity::parse_modern(
            &format!("STAT:DEC_ACTIVITY_V1=4,{seq},{age},2000,0,1,20,1,0,10,2,8"),
            received-Duration::from_millis(rtt),received).unwrap();
        let mut own=Owner::new(start);
        // H3 route existed earlier, but the first owned-active observation is floor.
        let route=Some((1,start));
        assert!(own.observe(Some(&key),route,None,floor).is_none());
        let at=floor+Duration::from_millis(2101); // 2000 interval +100 age +1 quantization
        let old=sample(1,100,at-Duration::from_millis(1),0);
        assert!(own.observe(Some(&key),route,Some(old),at).is_none()); // whole window pre-floor by 1ms
        let inflight=sample(2,100,at,1);
        assert!(own.observe(Some(&key),route,Some(inflight),at).is_none()); // RTT contributes
        let good=sample(3,100,at,0);
        assert_eq!(own.observe(Some(&key),route,Some(good),at),Some(good)); // exact conservative floor
        assert_eq!(own.current(Some(&key),route,at),Some(good));
        assert!(own.current(Some(&key),Some((2,start)),at).is_none()); // changed epoch even same instant
        assert!(own.current(Some(&key),None,at).is_none());
        assert_eq!(own.current(Some(&key),route,at+Duration::from_millis(3899)),Some(good));
        assert!(own.current(Some(&key),route,at+Duration::from_millis(3900)).is_none());
        let changed=at+Duration::from_millis(1);let new_route=Some((2,changed));
        assert!(own.observe(Some(&key),new_route,Some(good),changed).is_none());
        let new_at=changed+Duration::from_millis(2101);
        let reread=sample(3,100,new_at,0);
        assert!(own.observe(Some(&key),new_route,Some(reread),new_at).is_none()); // no old sequence resurrection
        let next=sample(4,100,new_at,0);
        assert_eq!(own.observe(Some(&key),new_route,Some(next),new_at),Some(next));
        assert!(own.observe(Some(&key),None,None,new_at).is_none());
        let recovered=Some((2,new_at));let recovered_at=new_at+Duration::from_millis(2101);
        assert!(own.observe(Some(&key),recovered,None,new_at).is_none());
        assert!(own.observe(Some(&key),recovered,Some(sample(4,100,recovered_at,0)),recovered_at).is_none());
        let later=sample(5,100,recovered_at,0);
        assert_eq!(own.observe(Some(&key),recovered,Some(later),recovered_at),Some(later));
        assert!(own.observe(Some(&8),recovered,Some(later),recovered_at).is_none());
        assert!(own.observe(Some(&key),recovered,Some(later),recovered_at).is_none());
    }
    #[test]fn lan_120hz_multi_window_and_eof_no_resurrection(){
        let start=Instant::now();
        let mut owner=Owner::new(start);
        assert!(owner.observe(Some(&7),Some((0,start)),None,start).is_none());
        // Sanitized real-shaped synthetic coverage (not an exact wire replay; receipt had field 241 vs log 240):
        // synthetic generation 9001, seq 1->2->3, EXT_CAPS_V1=7, local_only=0, interval=2000/2001ms, age<=1987ms.
        let t1=start+Duration::from_millis(4100);
        let s1=DecoderActivity::parse_modern(
            "STAT:EXT_CAPS_V1=7;DEC_ACTIVITY_V1=9001,1,1987,2000,0,0,239,0,0,239,0,239",
            t1-Duration::from_millis(12),t1).unwrap();
        assert!(!s1.local_only&&s1.interval==Duration::from_millis(2000)&&s1.submitted==239);
        assert_eq!(owner.observe(Some(&7),Some((0,start)),Some(s1),t1),Some(s1));
        // Duplicate seq=1 at a later poll cannot freshen past original expiry.
        let t1_dup=t1+Duration::from_millis(500);
        let s1_dup=DecoderActivity::parse_modern(
            "STAT:EXT_CAPS_V1=7;DEC_ACTIVITY_V1=9001,1,1987,2000,0,0,239,0,0,239,0,239",
            t1_dup-Duration::from_millis(10),t1_dup).unwrap();
        assert_eq!(owner.observe(Some(&7),Some((0,start)),Some(s1_dup),t1_dup),Some(s1));
        assert!(owner.observe(Some(&7),Some((0,start)),Some(s1_dup),t1+Duration::from_millis(2002)).is_none());
        let t2=t1+Duration::from_millis(2005);
        let s2=DecoderActivity::parse_modern(
            "STAT:EXT_CAPS_V1=7;DEC_ACTIVITY_V1=9001,2,150,2001,0,0,242,0,0,242,0,242",
            t2-Duration::from_millis(10),t2).unwrap();
        assert_eq!(owner.observe(Some(&7),Some((0,start)),Some(s2),t2),Some(s2));
        let t3=t2+Duration::from_millis(2000);
        let s3=DecoderActivity::parse_modern(
            "STAT:EXT_CAPS_V1=7;DEC_ACTIVITY_V1=9001,3,120,2000,0,0,240,0,0,240,0,240",
            t3-Duration::from_millis(10),t3).unwrap();
        assert_eq!(owner.observe(Some(&7),Some((0,start)),Some(s3),t3),Some(s3));
        // EOF removes the field; re-reading seq=3 after EOF must not resurrect it.
        let t_eof=t3+Duration::from_millis(250);
        assert!(owner.observe(Some(&7),Some((0,start)),None,t_eof).is_none());
        assert!(owner.observe(Some(&7),Some((0,start)),Some(s3),t_eof+Duration::from_millis(10)).is_none());
    }
}
