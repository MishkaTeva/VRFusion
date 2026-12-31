//! Recent actual completed host-call batch; not a measurement of physical accuracy.
use std::time::{Duration,Instant};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Receipt{pub age_ms:u16,pub span_ms:u8,pub states:[u8;8]}
impl Receipt{
    pub(super) fn parse(raw:&str)->Option<Self>{
        fn num(s:&str)->Option<u16>{if s.is_empty()||s.len()>3||s.len()>1&&s.starts_with('0')||!s.bytes().all(|b|b.is_ascii_digit()){return None;}s.parse().ok()}
        let mut f=raw.split(',');if f.next()!=Some("1"){return None;}
        let age_ms=num(f.next()?)?;let span=num(f.next()?)?;let states:[u8;8]=f.next()?.as_bytes().try_into().ok()?;
        if age_ms>=250||span>=100||span>age_ms||states.iter().any(|&b|!matches!(b,b'-'|b'D'|b'I'|b'F'|b'H'|b'V'|b'L'))||f.next().is_some(){return None;}
        Some(Self{age_ms,span_ms:span as u8,states})
    }
    pub(super) fn at_poll(mut self,request:Instant,now:Instant)->Option<Self>{
        let age=Duration::from_millis(self.age_ms.into()).saturating_add(now.checked_duration_since(request)?);
        if age>=Duration::from_secs(1){return None;}self.age_ms=age.as_millis() as u16;Some(self)
    }
}
#[cfg(test)]mod tests{
    use super::*;use crate::telemetry::DriverSample;
    #[test]fn exact_completed_batch_age_and_codes(){
        let now=Instant::now();let value="1,10,3,VIFHDL-V";
        let status=format!("FBT_SUBMISSION={value}");let s=DriverSample::parse(&status,now);
        assert_eq!(s.fbt_submission(now),Some(Receipt{age_ms:10,span_ms:3,states:*b"VIFHDL-V"}));
        assert_eq!(s.fbt_submission(now+Duration::from_millis(989)).unwrap().age_ms,999);
        assert!(s.fbt_submission(now+Duration::from_millis(990)).is_none());assert!(s.fbt_submission(now-Duration::from_millis(1)).is_none());
        for bad in ["1,250,3,VIFHDL-V","1,10,11,VIFHDL-V","1,120,100,VIFHDL-V","2,10,3,VIFHDL-V","1,+10,3,VIFHDL-V","1,010,3,VIFHDL-V","1,10,3,VIFHDL-","1,10,3,VIFHDL-?","1,10,3,VIFHDL-V,0"]{assert!(Receipt::parse(bad).is_none(),"{bad}");}
        for bad in [format!("{status};{status}"),format!("FBT_SUBMISSION ={value}"),format!("{status};FBT_SUBMISSION")]{assert!(DriverSample::parse(&bad,now).fbt_submission(now).is_none());}
        assert!(DriverSample::parse("DEPTH_AGE=0",now).fbt_submission(now).is_none());
        assert_eq!(Receipt::parse("1,0,0,--------").unwrap().states,*b"--------");
    }
}
