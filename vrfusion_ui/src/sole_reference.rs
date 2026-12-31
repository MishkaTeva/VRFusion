//! Recent raw Kinect ankle/foot heights above its own estimated plane; not
//! measured sole contact or calibration accuracy. No raw XYZ/body ID.
use std::time::{Duration,Instant};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Receipt{pub count:u8,pub span_ms:u16,pub age_ms:u16,pub depth_mm:[u16;2],pub heights:[(i16,i16,i16);4]}
impl Receipt{
    pub(super) fn parse(text:&str)->Option<Self>{
        fn num(s:&str)->Option<i16>{if s.is_empty()||s.len()>5{return None;}let n=s.parse::<i16>().ok()?;(n.to_string()==s).then_some(n)}
        let mut f=text.split(',');if f.next()!=Some("1"){return None;}
        let count=num(f.next()?)?;let span=num(f.next()?)?;let age=num(f.next()?)?;
        if !(18..=64).contains(&count)||span<750||!(0..250).contains(&age)||i32::from(span)+i32::from(age)>=2000{return None;}
        let mut depth_mm=[0;2];for d in &mut depth_mm{let n=num(f.next()?)?;if !(500..=4500).contains(&n){return None;}*d=n as u16;}
        let mut heights=[(0,0,0);4];for triple in &mut heights{let mean=num(f.next()?)?;let lo=num(f.next()?)?;let hi=num(f.next()?)?;
            if lo< -100||hi>500||lo>mean||mean>hi{return None;}*triple=(mean,lo,hi);}
        f.next().is_none().then_some(Self{count:count as u8,span_ms:span as u16,age_ms:age as u16,depth_mm,heights})
    }
    pub(super) fn at_poll(mut self,request:Instant,now:Instant)->Option<Self>{
        let age=Duration::from_millis(self.age_ms.into()).saturating_add(now.checked_duration_since(request)?);
        if age>=Duration::from_secs(1){return None;}self.age_ms=age.as_millis() as u16;Some(self)
    }
}
#[cfg(test)]mod tests{
    use super::*;use crate::telemetry::DriverSample;
    #[test]fn raw_reference_report_exact_bounds_and_receipt_age(){
        let now=Instant::now();let body="1,20,855,5,2000,2100,100,95,105,110,110,110,20,18,22,30,30,30";
        let status=format!("SOLE_REFERENCE={body}");let sample=DriverSample::parse(&status,now);
        let r=sample.sole_reference(now).unwrap();assert_eq!(r.depth_mm,[2000,2100]);assert_eq!(r.heights[0],(100,95,105));
        assert_eq!(sample.sole_reference(now+Duration::from_millis(994)).unwrap().age_ms,999);
        assert!(sample.sole_reference(now+Duration::from_millis(995)).is_none());assert!(sample.sole_reference(now-Duration::from_millis(1)).is_none());
        for bad in [format!("{status};{status}"),format!("SOLE_REFERENCE ={body}"),format!("{status};SOLE_REFERENCE"),format!("{status},1"),status.replace("20,855,5","17,855,5"),status.replace("20,855,5","20,749,5"),status.replace("20,855,5","20,1750,250"),status.replace("20,855,5","020,855,5"),status.replace("2000,2100","499,2100"),status.replace("100,95,105","100,101,105"),status.replace("100,95,105","100,-101,105"),status.replace("100,95,105","100,95,501")]{assert!(DriverSample::parse(&bad,now).sole_reference(now).is_none(),"{bad}");}
        assert!(DriverSample::parse("DEPTH_AGE=0",now).sole_reference(now).is_none());
    }
}
