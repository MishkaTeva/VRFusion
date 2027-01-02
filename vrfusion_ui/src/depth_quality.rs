//! E4 camera-image coverage presentation. Missing measurements stay absent.
//! An edge bit describes an entire reported edge, not any one cell's cause.
use super::telemetry::DriverSample;
use std::time::{Duration,Instant};

// The authoritative sample count and extrema are from the same driver-side
// depth window; repeated UDP polls do not contribute additional samples.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(super) struct Stability {
    pub count:u8,pub span_ms:u16,pub age_ms:u16,
    pub ranges:[(u8,u8);9],
}
impl Stability {
    pub(super) fn parse(raw:&str)->Option<Self>{
        fn num(s:&str)->Option<u16>{if s.is_empty()||s.len()>4||s.len()>1&&s.starts_with('0')||!s.bytes().all(|b|b.is_ascii_digit()){return None;}s.parse().ok()}
        let mut f=raw.split(',');if f.next()!=Some("1"){return None;}
        let count=num(f.next()?)?;let span_ms=num(f.next()?)?;let age_ms=num(f.next()?)?;
        if !(8..=64).contains(&count)||span_ms<750||age_ms>=300||span_ms.checked_add(age_ms)? >=2000{return None;}
        let mut ranges=[(0,0);9];for pair in &mut ranges{let lo=num(f.next()?)?;let hi=num(f.next()?)?;if lo>hi||hi>100{return None;}*pair=(lo as u8,hi as u8);}
        f.next().is_none().then_some(Self{count:count as u8,span_ms,age_ms,ranges})
    }
    pub(super) fn at_poll(mut self,received:Instant,now:Instant)->Option<Self>{
        let age=Duration::from_millis(self.age_ms.into()).saturating_add(now.checked_duration_since(received)?);
        if age>=Duration::from_secs(1)||Duration::from_millis(self.span_ms.into()).saturating_add(age)>=Duration::from_secs(2){return None;}self.age_ms=age.as_millis() as u16;Some(self)
    }
}

// Comparisons of already-acquired SDK metadata. Counts neither establish
// co-capture nor associate player labels or tracking IDs.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(super) struct PairCadence {
    pub count:u8,pub span_ms:u16,pub age_ms:u16,
    pub equal:u8,pub depth_earlier:u8,pub depth_later:u8,
}
impl PairCadence {
    pub(super) fn parse(raw:&str)->Option<Self>{
        fn num(s:&str)->Option<u16>{if s.is_empty()||s.len()>4||s.len()>1&&s.starts_with('0')||!s.bytes().all(|b|b.is_ascii_digit()){return None;}s.parse().ok()}
        let mut f=raw.split(',');if f.next()!=Some("1"){return None;}
        let count=num(f.next()?)?;let span_ms=num(f.next()?)?;let age_ms=num(f.next()?)?;
        let equal=num(f.next()?)?;let earlier=num(f.next()?)?;let later=num(f.next()?)?;
        if f.next().is_some()||!(8..=64).contains(&count)||span_ms<500||age_ms>=250||
            span_ms.checked_add(age_ms)? >=2000||equal.checked_add(earlier)?.checked_add(later)?!=count{return None;}
        Some(Self{count:count as u8,span_ms,age_ms,equal:equal as u8,depth_earlier:earlier as u8,depth_later:later as u8})
    }
    pub(super) fn at_poll(mut self,received:Instant,now:Instant)->Option<Self>{
        let age=std::time::Duration::from_millis(self.age_ms.into()).saturating_add(now.checked_duration_since(received)?);
        if age>=std::time::Duration::from_millis(1000)||u64::from(self.span_ms)+age.as_millis() as u64>=2000{return None;}
        self.age_ms=age.as_millis() as u16;Some(self)
    }
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(super) struct RawPip {pub copied:bool,pub age_ms:u16}
impl RawPip {
    pub(super) fn parse(raw:&str)->Option<Self>{
        let mut f=raw.split(',');if f.next()!=Some("1"){return None;}
        let copied=match f.next()?{"0"=>false,"1"=>true,_=>return None};
        let age=f.next()?;if f.next().is_some()||age.is_empty()||age.len()>3||age.len()>1&&age.starts_with('0')||!age.bytes().all(|b|b.is_ascii_digit()){return None;}
        let age_ms=age.parse::<u16>().ok()?;(age_ms<500).then_some(Self{copied,age_ms})
    }
    pub(super) fn at_poll(mut self,received:Instant,now:Instant)->Option<Self>{
        let age=std::time::Duration::from_millis(self.age_ms.into()).saturating_add(now.checked_duration_since(received)?);
        if age>=std::time::Duration::from_millis(1000){return None;}self.age_ms=age.as_millis() as u16;Some(self)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) percent: u8,
    pub(super) flagged_edge: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GridPresentation {
    pub(super) cells: [[Cell; 3]; 3],
    pub(super) low_edge_bits: u8,
}
impl GridPresentation {
    pub(super) fn from_sample(sample: Option<DriverSample>, now: Instant) -> Option<Self> {
        let (values, bits) = sample?.depth_grid9(now)?;
        if bits > 15 || values.iter().any(|&v| v > 100) { return None; }
        let cells = std::array::from_fn(|r| std::array::from_fn(|c| Cell {
            percent: values[r * 3 + c],
            flagged_edge: (r == 0 && bits & 1 != 0) || (r == 2 && bits & 2 != 0)
                || (c == 0 && bits & 4 != 0) || (c == 2 && bits & 8 != 0),
        }));
        Some(Self {cells, low_edge_bits: bits})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn raw_pip_receipt_distinguishes_absent_unknown_and_copied(){
        let now=Instant::now();
        let copied=DriverSample::parse("RAW_PIP=1,1,499",now);
        assert!(copied.raw_pip(now).unwrap().copied);
        assert!(copied.raw_pip(now+Duration::from_millis(500)).is_some());
        assert!(copied.raw_pip(now+Duration::from_millis(501)).is_none());
        assert!(copied.raw_pip(now-Duration::from_millis(1)).is_none());
        assert!(!DriverSample::parse("RAW_PIP=1,0,20",now).raw_pip(now).unwrap().copied);
        for bad in ["CAM_READY=1","RAW_PIP=1,2,0","RAW_PIP=1,1,500","RAW_PIP=1,1,01","RAW_PIP=1,1,0;RAW_PIP=1,0,0","RAW_PIP =1,1,0","RAW_PIP=1,1,0;RAW_PIP"]{
            assert!(DriverSample::parse(bad,now).raw_pip(now).is_none(),"{bad}");
        }
    }
    #[test]
    fn pair_cadence_strict_counts_and_age(){
        let now=Instant::now();let status="DEPTH_PAIR=1,8,560,3,3,3,2";
        let sample=DriverSample::parse(status,now);let p=sample.depth_pair(now).unwrap();
        assert_eq!((p.count,p.span_ms,p.age_ms,p.equal,p.depth_earlier,p.depth_later),(8,560,3,3,3,2));
        assert!(sample.depth_pair(now+Duration::from_millis(996)).is_some());
        assert!(sample.depth_pair(now+Duration::from_millis(997)).is_none());
        assert!(sample.depth_pair(now-Duration::from_millis(1)).is_none());
        for malformed in [format!("{status};{status}"),format!("{status};DEPTH_PAIR"),status.replace("DEPTH_PAIR=","DEPTH_PAIR ="),format!("{status},1"),
            status.replace("1,8","1,08"),status.replace("560","499"),status.replace("560","1998"),status.replace(",3,3,3,2",",250,3,3,2"),
            status.replace(",3,3,3,2",",3,4,3,2"),status.replace(",3,3,3,2",",3,-1,3,6")]{assert!(DriverSample::parse(&malformed,now).depth_pair(now).is_none(),"{malformed}");}
        assert!(DriverSample::parse("DEPTH_AGE=0",now).depth_pair(now).is_none());
        let near=DriverSample::parse("DEPTH_PAIR=1,8,1900,20,8,0,0",now);
        assert!(near.depth_pair(now+Duration::from_millis(79)).is_some());
        assert!(near.depth_pair(now+Duration::from_millis(80)).is_none());
    }
    #[test]
    fn stability_window_receipt_is_bounded_and_expires_without_new_poll(){
        let now=Instant::now();let body="1,8,770,30,0,7,1,8,2,9,3,10,4,11,5,12,6,13,7,14,8,15";
        let status=format!("DEPTH_STABILITY={body}");let sample=DriverSample::parse(&status,now);
        let r=sample.depth_stability(now).unwrap();assert_eq!((r.count,r.span_ms,r.age_ms),(8,770,30));assert_eq!(r.ranges[8],(8,15));
        assert_eq!(sample.depth_stability(now+Duration::from_millis(969)).unwrap().age_ms,999);
        assert!(sample.depth_stability(now+Duration::from_millis(970)).is_none());assert!(sample.depth_stability(now-Duration::from_millis(1)).is_none());
        for bad in [format!("{status};{status}"),format!("DEPTH_STABILITY ={body}"),format!("{status};DEPTH_STABILITY"),format!("{status},1"),status.replace("1,8,770,30","1,7,770,30"),status.replace("1,8,770,30","1,8,749,30"),status.replace("1,8,770,30","1,8,1700,300"),status.replace("1,8,770,30","1,8,1990,30"),status.replace("0,7,1,8","8,7,1,8"),status.replace("8,15","8,101"),status.replace("1,8,770,30","1,08,770,30")]{assert!(DriverSample::parse(&bad,now).depth_stability(now).is_none(),"{bad}");}
        let legacy=DriverSample::parse("DEPTH_AGE=0;DEPTH_GRID9=0,0,0,0,0,0,0,0,0;DEPTH_EDGE_BITS=0",now);assert!(legacy.depth_stability(now).is_none());assert!(legacy.depth_grid9(now).is_some());
        let long_body="1,8,1900,20,0,7,1,8,2,9,3,10,4,11,5,12,6,13,7,14,8,15";
        let long_status=format!("DEPTH_AGE=20;DEPTH_GRID9=1,2,3,4,5,6,7,8,9;DEPTH_EDGE_BITS=0;DEPTH_STABILITY={long_body}");
        let long=DriverSample::parse(&long_status,now);
        assert_eq!(long.depth_stability(now).unwrap().age_ms,20);
        assert!(long.depth_stability(now-Duration::from_millis(1)).is_none());
        assert_eq!(long.depth_stability(now+Duration::from_millis(79)).unwrap().age_ms,99);
        assert!(long.depth_stability(now+Duration::from_millis(80)).is_none());
        assert!(long.depth_stability(now+Duration::from_millis(81)).is_none());
        assert!(long.depth_grid9(now+Duration::from_millis(80)).is_some());
    }
    #[test]
    fn independently_present_grid_without_lcr_and_respect_age() {
        let received = Instant::now();
        let s = DriverSample::parse("DEPTH_AGE=100;DEPTH_GRID9=1,2,3,4,5,6,7,8,9;DEPTH_EDGE_BITS=6",received);
        assert_eq!(s.depth_coverage(received),None);
        let g = GridPresentation::from_sample(Some(s),received).unwrap();
        assert_eq!(g.cells.map(|row| row.map(|c| c.percent)),[[1,2,3],[4,5,6],[7,8,9]]);
        assert_eq!(g.cells.map(|row| row.map(|c| c.flagged_edge)),[[true,false,false],[true,false,false],[true,true,true]]);
        assert!(GridPresentation::from_sample(Some(s),received+Duration::from_millis(899)).is_some());
        assert!(GridPresentation::from_sample(Some(s),received+Duration::from_millis(900)).is_none());
        assert!(GridPresentation::from_sample(Some(s),received-Duration::from_millis(1)).is_none());
    }
    #[test]
    fn edge_masks_and_missing_are_distinct_from_zero_coverage() {
        let now=Instant::now();
        assert!(GridPresentation::from_sample(None,now).is_none());
        let partial=DriverSample::parse("DEPTH_COV=10,20,30;DEPTH_AGE=0",now);
        assert!(GridPresentation::from_sample(Some(partial),now).is_none());
        for bits in 0..=15 {
            let status=format!("DEPTH_AGE=0;DEPTH_GRID9=0,0,0,0,0,0,0,0,0;DEPTH_EDGE_BITS={bits}");
            let g=GridPresentation::from_sample(Some(DriverSample::parse(&status,now)),now).unwrap();
            assert_eq!(g.low_edge_bits,bits);
            assert_eq!(g.cells[1][1],Cell{percent:0,flagged_edge:false});
            assert_eq!(g.cells[0][1].flagged_edge,bits&1!=0);
            assert_eq!(g.cells[2][1].flagged_edge,bits&2!=0);
            assert_eq!(g.cells[1][0].flagged_edge,bits&4!=0);
            assert_eq!(g.cells[1][2].flagged_edge,bits&8!=0);
        }
        let malformed=DriverSample::parse("DEPTH_GRID9=101,0,0,0,0,0,0,0,0;DEPTH_EDGE_BITS=0;DEPTH_AGE=0",now);
        assert!(GridPresentation::from_sample(Some(malformed),now).is_none());
    }
}
