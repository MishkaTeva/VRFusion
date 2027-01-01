//! Bounded, explicitly supplied measurement text. No file selectors, I/O,
//! telemetry or persistence; consumers receive only a transient local draft.
pub(crate) const MAX_BYTES:usize=67_000;
pub(crate) const MAX_ROWS:usize=258;
pub(crate) fn lines(raw:&str)->Option<Vec<&str>>{
    if raw.is_empty()||raw.len()>MAX_BYTES||!raw.ends_with('\n'){return None;}
    let rows:Vec<_>=raw.split_terminator('\n').map(|s|s.strip_suffix('\r').unwrap_or(s)).collect();
    if rows.len()>MAX_ROWS||rows.iter().any(|r|r.is_empty()||r.len()>512||r.bytes().any(|c|!(32..=126).contains(&c))){return None;}
    Some(rows)
}
pub(crate) fn fields<const N:usize>(s:&str)->Option<[&str;N]>{
    let mut dst=["";N];let mut src=s.split(' ');
    for d in &mut dst{let t=src.next()?;if t.is_empty()||t.len()>48{return None;}*d=t;}
    if src.next().is_some(){None}else{Some(dst)}
}
pub(crate) fn positive(s:&str)->Option<u64>{
    if s.len()>20||!s.as_bytes().first().is_some_and(|c|(b'1'..=b'9').contains(c))||!s.bytes().all(|c|c.is_ascii_digit()){return None;}
    s.parse().ok()
}
pub(crate) fn number(s:&str)->Option<f64>{
    // Rust accepts NaN/Inf; the explicit decimal grammar does not. Reject
    // nonzero underflow as well, matching the native independent-input CLI.
    let b=s.as_bytes();let mut i=0;let mut digits=0;let mut nonzero=false;
    if b.first().is_some_and(|c|*c==b'+'||*c==b'-'){i+=1;}
    while let Some(&c)=b.get(i).filter(|c|c.is_ascii_digit()){digits+=1;nonzero|=c!=b'0';i+=1;}
    if b.get(i)==Some(&b'.'){i+=1;while let Some(&c)=b.get(i).filter(|c|c.is_ascii_digit()){digits+=1;nonzero|=c!=b'0';i+=1;}}
    if digits==0{return None;}
    if b.get(i).is_some_and(|c|*c==b'e'||*c==b'E'){
        i+=1;if b.get(i).is_some_and(|c|*c==b'+'||*c==b'-'){i+=1;}
        let start=i;while b.get(i).is_some_and(|c|c.is_ascii_digit()){i+=1;}if start==i{return None;}
    }
    if i!=b.len(){return None;}
    let n=s.parse::<f64>().ok()?;(n.is_finite()&&(!nonzero||n!=0.)).then_some(n)
}

// The text widget must reject a whole insertion, not let its character limit
// truncate a paste into an apparently valid subset of the measured data.
pub(crate) fn valid_input(raw:&str)->bool{
    raw.len()<=MAX_BYTES&&raw.bytes().all(|c|(32..=126).contains(&c)||matches!(c,b'\r'|b'\n'))
}

pub(crate) struct Draft<T,E>{pub enabled:bool,pub text:String,pub confirmed:bool,pub result:Option<Result<T,E>>,pub purge_editor:bool,pub rejected_input:bool}
impl<T,E> Default for Draft<T,E>{fn default()->Self{Self{enabled:false,text:String::new(),confirmed:false,result:None,purge_editor:false,rejected_input:false}}}
impl<T,E> Draft<T,E>{
    pub fn clear(&mut self){*self=Self{purge_editor:true,..Self::default()};}
    pub fn reconcile(&mut self,allowed:bool){if !allowed&&(self.enabled||!self.text.is_empty()||self.result.is_some()||self.rejected_input){self.clear();}}
    pub fn open(&mut self,allowed:bool)->bool{self.clear();self.enabled=allowed;allowed}
    pub fn reject_input(&mut self){self.text.clear();self.result=None;self.confirmed=false;self.rejected_input=true;self.purge_editor=true;}
    pub fn edited(&mut self){self.result=None;self.confirmed=false;self.rejected_input=false;if !valid_input(&self.text){self.reject_input();}}
    pub fn can_calculate(&self)->bool{self.enabled&&self.confirmed&&!self.rejected_input&&!self.text.is_empty()&&valid_input(&self.text)}
    pub fn calculate(&mut self,allowed:bool,f:impl FnOnce(&str)->Result<T,E>)->bool{
        self.reconcile(allowed);if !self.can_calculate(){return false;}
        let raw=std::mem::take(&mut self.text);self.confirmed=false;self.purge_editor=true;self.result=Some(f(&raw));true
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn exact_bounded_framing(){assert_eq!(lines("H\r\nX\n"),Some(vec!["H","X"]));for s in ["H","H\n\n","H\rX\n","H\tX\n","ю\n"]{assert!(lines(s).is_none());}assert!(lines(&"A\n".repeat(MAX_ROWS+1)).is_none());assert_eq!(fields::<2>("a b"),Some(["a","b"]));assert!(fields::<2>("a  b").is_none());}
    #[test]fn canonical_numbers(){for s in ["0","-0","1.0","+1e-2",".1","1.","1e308"]{assert!(number(s).is_some(),"{s}");}for s in ["NaN","inf","1e999","1e-999","1,2","0x1","+",".","1e","1 2"]{assert!(number(s).is_none(),"{s}");}assert_eq!(positive("18446744073709551615"),Some(u64::MAX));for s in ["0","01","+1","18446744073709551616"]{assert!(positive(s).is_none());}}
    #[test]fn rejected_paste_cannot_restore_an_old_calculation_or_confirmation(){
        let mut d=Draft::<usize,()>::default();d.open(true);d.text="abc\n".into();d.confirmed=true;assert!(d.calculate(true,|s|Ok(s.len())));
        assert_eq!(d.result,Some(Ok(4)));d.reject_input();assert!(d.text.is_empty()&&d.result.is_none()&&!d.confirmed&&d.rejected_input&&d.purge_editor);
        d.confirmed=true;assert!(!d.can_calculate());d.text="valid\r\n".into();d.edited();assert!(!d.rejected_input&&!d.confirmed);d.confirmed=true;assert!(d.can_calculate());
        for input in ["\0".to_owned(),"\t".to_owned(),"ю".to_owned(),"A".repeat(MAX_BYTES+1)]{d.text=input;d.edited();assert!(d.rejected_input&&d.text.is_empty()&&!d.can_calculate());}
        d.reconcile(false);assert!(!d.enabled&&!d.rejected_input&&d.text.is_empty());
    }
    #[test]fn input_consumption_and_revocation(){let mut d=Draft::<usize,()>::default();assert!(!d.open(false));assert!(d.open(true));d.text="abc".into();assert!(!d.calculate(true,|_|Ok(3)));d.confirmed=true;assert!(d.calculate(true,|s|Ok(s.len())));assert!(d.text.is_empty()&&!d.confirmed&&d.purge_editor);assert_eq!(d.result,Some(Ok(3)));d.text="new".into();d.edited();assert!(d.result.is_none());d.reconcile(false);assert!(d.text.is_empty()&&!d.enabled);}
}
