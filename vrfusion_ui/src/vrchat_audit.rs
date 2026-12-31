//! Historical VRChat IK binding audit, matching the accepted Python diagnostic
//! grammar and chronology. No current-pose, identity, or placement authority.
//! Reports contain fixed roles and typed states only, never raw log strings,
//! role IDs from the input, timestamps, filenames or paths. No file I/O here.

use std::collections::HashMap;

pub(crate) const MAX_BYTES: usize = 32 * 1024 * 1024;
/// Actual line payload bytes, excluding CR/LF delimiters; the first BOM counts.
pub(crate) const MAX_LINE_BYTES: usize = 64 * 1024;
/// Bound the internal duplicate-ID index even for adversarial valid rows.
/// A larger distinct-ID set rejects the whole audit rather than omitting it.
const MAX_DISTINCT_IDS: usize = 4096;
const ROLE_COUNT: usize = 8;
const MARKER: &str = "[IK Debug Log]";
const TAG: &str = "[VRCTrackingManager]";
const PREPARING: &str = "Preparing for calibration...";
const BEGIN: &str = "Calibrating trackers...";
const APPLY: &str = "Applying calibration to avatar";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Waist, Chest, LeftFoot, RightFoot, LeftKnee, RightKnee, LeftElbow, RightElbow,
}
impl Role {
    pub(crate) const ALL: [Role; ROLE_COUNT] = [
        Self::Waist, Self::Chest, Self::LeftFoot, Self::RightFoot,
        Self::LeftKnee, Self::RightKnee, Self::LeftElbow, Self::RightElbow,
    ];
    fn name(self) -> &'static str {
        match self {
            Self::Waist => "waist", Self::Chest => "chest",
            Self::LeftFoot => "left_foot", Self::RightFoot => "right_foot",
            Self::LeftKnee => "left_knee", Self::RightKnee => "right_knee",
            Self::LeftElbow => "left_elbow", Self::RightElbow => "right_elbow",
        }
    }
    fn primary(self) -> u64 {
        match self {
            Self::Waist => 13, Self::Chest => 24, Self::LeftFoot => 11, Self::RightFoot => 12,
            Self::LeftKnee => 20, Self::RightKnee => 21, Self::LeftElbow => 18, Self::RightElbow => 19,
        }
    }
    fn secondary(self) -> Option<u64> {
        match self { Self::LeftElbow => Some(22), Self::RightElbow => Some(23), _ => None }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Seen {
    #[default]
    Missing,
    Expected,
    Unexpected,
}
impl Seen {
    fn record(&mut self, matched: bool) {
        if *self == Self::Unexpected || !matched { *self = Self::Unexpected; }
        else { *self = Self::Expected; }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RoleReport {
    pub(crate) primary: Seen,
    pub(crate) secondary: Seen, // optional, only the elbow historical IDs are expected
    pub(crate) duplicate_primary: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lifecycle { NoAttempt, Pending, Incomplete, Complete }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Evidence { Unknown, HistoricalMatch, ObservedMismatch, Incomplete }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) lifecycle: Lifecycle,
    pub(crate) evidence: Evidence,
    pub(crate) preparing: bool,
    pub(crate) roles: [RoleReport; ROLE_COUNT], // aligned with Role::ALL
    pub(crate) primary_count: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuditError { TooLarge, LineTooLong, InvalidUtf8, TooManyDistinctIds }

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Stamp {
    year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8,
}
impl Stamp {
    fn parse(s: &str) -> Option<Self> {
        let b=s.as_bytes();
        if b.len()!=19 || !s.is_ascii() || b[4]!=b'.' || b[7]!=b'.'
            || b[10]!=b' ' || b[13]!=b':' || b[16]!=b':' { return None; }
        fn num(b:&[u8])->Option<u16>{
            if !b.iter().all(u8::is_ascii_digit){return None;}
            Some(b.iter().fold(0_u16,|n,&digit|n*10+u16::from(digit-b'0')))
        }
        let year=num(&b[..4])?;
        let month=num(&b[5..7])? as u8;let day=num(&b[8..10])? as u8;
        let hour=num(&b[11..13])? as u8;let minute=num(&b[14..16])? as u8;let second=num(&b[17..])? as u8;
        if year==0||hour>=24||minute>=60||second>=60{return None;}
        let leap=year%4==0&&(year%100!=0||year%400==0);
        let days=match month {1|3|5|7|8|10|12=>31,4|6|9|11=>30,2 if leap=>29,2=>28,_=>return None};
        if day==0||day>days{return None;}
        Some(Self{year,month,day,hour,minute,second})
    }
}

// Python's regex \d and int accept decimal digits, not arbitrary Unicode
// numeric glyphs. Unicode 15 decimal zero starts (including ASCII). These
// are recognized solely to preserve malformed, non-ASCII evidence as
// uncertain: only canonical ASCII stamps/IDs ever advance chronology.
const DECIMAL_ZEROES: &[u32] = &[
    0x30,0x660,0x6f0,0x7c0,0x966,0x9e6,0xa66,0xae6,0xb66,0xbe6,0xc66,0xce6,
    0xd66,0xde6,0xe50,0xed0,0xf20,0x1040,0x1090,0x17e0,0x1810,0x1946,0x19d0,
    0x1a80,0x1a90,0x1b50,0x1bb0,0x1c40,0x1c50,0xa620,0xa8d0,0xa900,0xa9d0,
    0xa9f0,0xaa50,0xabf0,0xff10,0x104a0,0x10d30,0x11066,0x110f0,0x11136,0x111d0,
    0x112f0,0x11450,0x114d0,0x11650,0x116c0,0x11730,0x118e0,0x11950,0x11c50,
    0x11d50,0x11da0,0x11f50,0x16a60,0x16ac0,0x16b50,0x1d7ce,0x1d7d8,0x1d7e2,
    0x1d7ec,0x1d7f6,0x1e140,0x1e2f0,0x1e4f0,0x1e950,0x1fbf0,
];
fn decimal(c:char)->Option<u8>{
    if c.is_ascii_digit(){return Some(c as u8-b'0');}
    let code=c as u32;
    let i=DECIMAL_ZEROES.partition_point(|&zero|zero<=code).checked_sub(1)?;
    let digit=code-DECIMAL_ZEROES[i];
    (digit<10).then_some(digit as u8)
}
fn hspace(c:char)->bool{matches!(c,' '|'\t')}
fn py_space(c:char)->bool{c.is_whitespace()||matches!(c,'\u{1c}'..='\u{1f}')}
fn required_hspace(s:&str)->Option<&str>{
    let rest=s.trim_start_matches(hspace);
    (rest.len()!=s.len()).then_some(rest)
}
fn tagged(s:&str)->Option<&str>{
    required_hspace(s.strip_prefix(TAG)?)?.strip_prefix(MARKER)
}
fn debug_logger(s:&str)->Option<&str>{
    let after=required_hspace(s.strip_prefix("Debug")?)?;
    tagged(required_hspace(after.strip_prefix('-')?)?)
}
fn stamped_logger(s:&str)->Option<&str>{
    s.strip_prefix(MARKER).or_else(||tagged(s)).or_else(||debug_logger(s))
}
fn unstamped_logger(s:&str)->Option<&str>{
    stamped_logger(s).or_else(||{
        tagged(required_hspace(s.trim_start_matches(hspace).strip_prefix('-')?)?)
    })
}

// Shaped row starts exactly with the stamp pattern and observed logger; a
// shaped but invalid calendar is recognized without becoming authority.
fn stamped_row(line:&str)->Option<(Option<Stamp>,&str)>{
    let mut chars=line.char_indices();
    let mut end=0;
    for pattern in "dddd.dd.dd dd:dd:dd".chars(){
        let (i,c)=chars.next()?;
        // A newer Unicode numeric glyph not in the decimal table is only
        // recognized as an invalid shaped stamp, never calendar authority.
        let matches=if pattern=='d'{decimal(c).is_some()||c.is_numeric()}else{c==pattern};
        if !matches{return None;}
        end=i+c.len_utf8();
    }
    let body=stamped_logger(required_hspace(&line[end..])?)?;
    Some((Stamp::parse(&line[..end]),body))
}
fn debug_token(s:&str)->bool{
    (1..=32).contains(&s.len())&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'+'|b':'|b'-'))
}
fn date_time_like(s:&str)->bool{
    let b=s.as_bytes();
    let digits=b.iter().take_while(|c|c.is_ascii_digit()).count();
    if !(1..=4).contains(&digits)||!b.get(digits).is_some_and(|c|matches!(*c,b'.'|b':'|b'/'|b'-')){return false;}
    let tail=&b[digits+1..];
    (1..=27).contains(&tail.len())&&tail.iter().all(|c|c.is_ascii_alphanumeric()||matches!(*c,b'.'|b':'|b'/'|b'-'))
}
// Python UNSTAMPED_PREFIX permits up to two bounded malformed tokens before
// explicit Debug/logger; bare or tagged markers permit only date/time-like
// tokens. Never search an embedded marker or arbitrary chat substring.
fn unstamped_row(line:&str)->Option<&str>{
    if let Some(body)=unstamped_logger(line){return Some(body);}
    let mut rest=line;
    let mut debug_ok=true;let mut date_ok=true;
    for _ in 0..2 {
        let at=rest.find(hspace)?;
        let token=&rest[..at];
        rest=required_hspace(&rest[at..])?;
        debug_ok&=debug_token(token);date_ok&=date_time_like(token);
        if debug_ok {if let Some(body)=debug_logger(rest){return Some(body);}}
        if date_ok {if let Some(body)=unstamped_logger(rest){return Some(body);}}
        if !debug_ok&&!date_ok{break;}
    }
    None
}

#[derive(Clone,Copy)]
enum LifecycleRow { Preparing, Begin, Apply }
fn canonical_lifecycle_tail(kind:LifecycleRow,rest:&str)->bool{
    let tail=rest.trim_end_matches(py_space);
    if tail.is_empty(){return true;}
    if !matches!(kind,LifecycleRow::Apply){return false;}
    let Some(rest)=tail.strip_prefix("...") else{return false;};
    if rest.is_empty(){return true;}
    let Some(digits)=required_hspace(rest).and_then(|s|s.strip_prefix("type:"))
        .and_then(required_hspace) else{return false;};
    (1..=10).contains(&digits.len())&&digits.bytes().all(|b|b.is_ascii_digit())&&
        (digits.len()==1||!digits.starts_with('0'))
}
// Recognizable shaped prefixes with an unexpected tail are uncertainty only;
// they must never begin/reset a calibration or mark it applied.
fn lifecycle(body:&str,shaped:bool)->Option<(LifecycleRow,bool)>{
    let body=if shaped{body.trim_start_matches(py_space)}else{body.trim_start_matches(hspace)};
    for (prefix,kind) in [(PREPARING,LifecycleRow::Preparing),(BEGIN,LifecycleRow::Begin),(APPLY,LifecycleRow::Apply)]{
        if let Some(rest)=body.strip_prefix(prefix){
            if shaped||rest.is_empty()||rest.starts_with("...")||rest.starts_with(hspace){
                return Some((kind,canonical_lifecycle_tail(kind,rest)));
            }
        }
    }
    None
}

#[derive(Clone,Copy)]
struct Binding { index:usize, id:u64, secondary:bool, canonical:bool }
fn binding(body:&str)->Option<Binding>{
    let rest=body.trim_start_matches(py_space).strip_prefix("[Steam]")?.trim_start_matches(py_space)
        .strip_prefix("Avatar calibration for tracker: vrfusion_tracker_")?;
    let (name,rest)=rest.split_once(" as ")?;
    let index=Role::ALL.iter().position(|role|role.name()==name)?;
    let mut id=0_u64;let mut end=0;let mut count=0;
    for (i,c) in rest.char_indices(){
        let Some(digit)=decimal(c) else{break;};
        count+=1;if count>10{return None;}
        id=id*10+u64::from(digit);end=i+c.len_utf8();
    }
    if count==0{return None;}
    let digits=&rest[..end];
    let rest=rest[end..].strip_prefix(" (")?;
    let (secondary,tail)=if let Some(tail)=rest.strip_prefix("primary)"){(false,tail)}
        else{(true,rest.strip_prefix("secondary)")?)};
    let canonical=digits.is_ascii()&&(digits.len()==1||!digits.starts_with('0'))&&tail.trim_matches(py_space).is_empty();
    Some(Binding{index,id,secondary,canonical})
}
fn mentions_vrfusion(line:&str)->bool{
    line.as_bytes().windows(8).any(|window|window.eq_ignore_ascii_case(b"vrfusion"))
}

#[derive(Default)]
struct Attempt {
    applied:bool,
    any_binding:bool,
    roles:[RoleReport;ROLE_COUNT],
    // Input IDs exist only in this bounded ephemeral accumulator.
    primary_users:HashMap<u64,u8>,
}
impl Attempt {
    fn add(&mut self,b:Binding)->Result<(),AuditError>{
        let role=Role::ALL[b.index];
        self.any_binding=true;
        if b.secondary {self.roles[b.index].secondary.record(role.secondary()==Some(b.id));}
        else {
            self.roles[b.index].primary.record(role.primary()==b.id);
            let old=self.primary_users.get(&b.id).copied().unwrap_or(0);
            if old==0&&self.primary_users.len()>=MAX_DISTINCT_IDS{return Err(AuditError::TooManyDistinctIds);}
            let next=old|(1_u8<<b.index);
            self.primary_users.insert(b.id,next);
            if next.count_ones()>1 {
                for (i,row) in self.roles.iter_mut().enumerate(){if next&(1_u8<<i)!=0{row.duplicate_primary=true;}}
            }
        }
        Ok(())
    }
}
#[derive(Default)]
struct Audit {
    attempt:Option<Attempt>,
    preparing:bool,
    uncertain:bool,
    high_water:Option<Stamp>,
}
impl Audit {
    fn observe_stamp(&mut self,stamp:Option<Stamp>)->bool{
        let Some(stamp)=stamp else{return false;};
        if self.high_water.is_some_and(|old|stamp<old){return false;}
        self.high_water=Some(stamp);true
    }
    fn line(&mut self,line:&str)->Result<(),AuditError>{
        if !line.contains(MARKER){return Ok(());}
        let shaped=stamped_row(line);
        if let Some((stamp,body))=shaped{
            if let Some((kind,canonical))=lifecycle(body,true){
                // Invalid calendar/tail must not mutate lifecycle or the watermark.
                if stamp.is_none()||!canonical{self.uncertain=true;return Ok(());}
                let ordered=self.observe_stamp(stamp);
                match kind {
                    LifecycleRow::Preparing=>{self.uncertain|=!ordered;self.preparing=true;}
                    LifecycleRow::Begin=>{self.uncertain=!ordered;self.attempt=Some(Attempt::default());self.preparing=false;}
                    LifecycleRow::Apply=>{if let Some(attempt)=self.attempt.as_mut(){self.uncertain|=!ordered;attempt.applied=true;}}
                }
                return Ok(());
            }
        }
        let malformed=unstamped_row(line);
        if malformed.is_some_and(|body|lifecycle(body,false).is_some()){
            self.uncertain=true;return Ok(());
        }
        if mentions_vrfusion(line)&&(shaped.is_some()||malformed.is_some()){
            let Some((stamp,b))=shaped.and_then(|(stamp,body)|Some((stamp,binding(body)?))) else{
                if self.attempt.is_some(){self.uncertain=true;}
                return Ok(());
            };
            // Legacy-shaped parseable rows may be presented as observed, but
            // malformed/noncanonical rows cannot grant chronological evidence.
            let ordered=b.canonical&&self.observe_stamp(stamp);
            if let Some(attempt)=self.attempt.as_mut(){self.uncertain|=!ordered;attempt.add(b)?;}
        }
        Ok(())
    }
    fn report(self)->Report{
        let Some(attempt)=self.attempt else{
            return Report{lifecycle:Lifecycle::NoAttempt,evidence:Evidence::Unknown,
                preparing:self.preparing,roles:[RoleReport::default();ROLE_COUNT],primary_count:0};
        };
        let roles=attempt.roles;
        let primary_count=roles.iter().filter(|r|r.primary!=Seen::Missing).count() as u8;
        let evidence=if self.preparing||self.uncertain||!attempt.applied{Evidence::Unknown}
            else if roles.iter().any(|r|r.primary==Seen::Unexpected||r.secondary==Seen::Unexpected||r.duplicate_primary){
                Evidence::ObservedMismatch
            } else if primary_count<ROLE_COUNT as u8{Evidence::Incomplete}else{Evidence::HistoricalMatch};
        let lifecycle=if self.preparing{Lifecycle::Pending}
            else if attempt.applied&&attempt.any_binding{Lifecycle::Complete}else{Lifecycle::Incomplete};
        Report{lifecycle,evidence,preparing:self.preparing,roles,primary_count}
    }
}

/// Pure bounded analysis. Strict UTF-8 (unlike the Python CLI's replacement
/// decoder): malformed bytes reject the entire report rather than risk a
/// partial historical match. No default log lookup, partial result or tail.
pub(crate) fn audit_bytes(bytes:&[u8])->Result<Report,AuditError>{
    if bytes.len()>MAX_BYTES{return Err(AuditError::TooLarge);}
    let text=std::str::from_utf8(bytes).map_err(|_|AuditError::InvalidUtf8)?;
    let mut audit=Audit::default();
    // Python text mode universal newline semantics; the extra empty row of
    // CRLF is inert. Accept a final line without a delimiter.
    for (index,line) in text.split(['\r','\n']).enumerate(){
        if line.len()>MAX_LINE_BYTES{return Err(AuditError::LineTooLong);}
        let line=if index==0{line.strip_prefix('\u{feff}').unwrap_or(line)}else{line};
        audit.line(line)?;
    }
    Ok(audit.report())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(message:&str,time:&str)->String{
        format!("2026.12.25 {time} Debug      -  [VRCTrackingManager] [IK Debug Log] {message}")
    }
    fn standard(message:&str)->String{row(message,"15:00:00")}
    fn bind(name:&str,id:impl std::fmt::Display,kind:&str,time:&str)->String{
        row(&format!("[Steam] Avatar calibration for tracker: vrfusion_tracker_{name} as {id} ({kind})"),time)
    }
    fn primary(name:&str,id:impl std::fmt::Display)->String{bind(name,id,"primary","15:00:00")}
    fn full()->Vec<String>{
        let mut rows=vec![standard(BEGIN),standard(APPLY)];
        rows.extend(Role::ALL.iter().map(|role|primary(role.name(),role.primary())));
        rows
    }
    fn audit(rows:&[String])->Report{audit_bytes(rows.join("\n").as_bytes()).unwrap()}
    fn append(rows:&[String],extra:impl IntoIterator<Item=String>)->Vec<String>{
        rows.iter().cloned().chain(extra).collect()
    }
    fn at(rows:&[String],time:&str)->Vec<String>{
        rows.iter().map(|r|r.replace("15:00:00",time)).collect()
    }
    fn evidence(rows:&[String],wanted:Evidence){assert_eq!(audit(rows).evidence,wanted);}

    #[test]
    fn lifecycle_prefix_with_noncanonical_suffix_cannot_grant_or_reset(){
        let rows=full();
        let no_apply=append(&rows[..1],rows[2..].iter().cloned());
        for suffix in [" failed","... type: 11 failed","... type: 011","... type: +11",
                       "... type: 99999999999","... type: ١١","ization"]{
            let extra=row(&format!("{APPLY}{suffix}"),"23:59:59");
            let case=append(&no_apply,[extra]);
            let got=audit(&case);
            assert_eq!(got.lifecycle,Lifecycle::Incomplete);
            assert_eq!(got.evidence,Evidence::Unknown);
            evidence(&append(&case,rows.clone()),Evidence::HistoricalMatch);
        }
        for message in ["Calibrating trackers... cancelled","Preparing for calibration... failed",
                        "Applying calibration to avatar failed"]{
            let case=append(&rows,[row(message,"23:59:59")]);
            let got=audit(&case);
            assert_eq!(got.lifecycle,Lifecycle::Complete);
            assert_eq!(got.primary_count,8);
            assert!(!got.preparing);
            assert_eq!(got.evidence,Evidence::Unknown);
            evidence(&append(&case,rows.clone()),Evidence::HistoricalMatch);
        }
        for message in [APPLY,"Applying calibration to avatar...","Applying calibration to avatar... type: 11\t"]{
            let case=append(&[rows[0].clone(),standard(message)],rows[2..].iter().cloned());
            evidence(&case,Evidence::HistoricalMatch);
        }
    }

    #[test]
    fn lifecycle_roles_and_optional_elbows_match_python(){
        let rows=full();let report=audit(&rows);
        assert_eq!(report.lifecycle,Lifecycle::Complete);assert_eq!(report.evidence,Evidence::HistoricalMatch);
        assert_eq!(report.primary_count,8);
        assert!(report.roles.iter().all(|r|r.primary==Seen::Expected&&r.secondary==Seen::Missing&&!r.duplicate_primary));
        let with_secondary=append(&rows,[bind("left_elbow",22,"secondary","15:00:00"),bind("right_elbow",23,"secondary","15:00:00")]);
        let report=audit(&with_secondary);assert_eq!(report.primary_count,8);assert_eq!(report.evidence,Evidence::HistoricalMatch);
        assert_eq!(report.roles[6].secondary,Seen::Expected);assert_eq!(report.roles[7].secondary,Seen::Expected);
        let partial=audit(&rows[..rows.len()-1]);
        assert_eq!(partial.lifecycle,Lifecycle::Complete);assert_eq!(partial.evidence,Evidence::Incomplete);assert_eq!(partial.primary_count,7);
        let no_apply=append(&rows[..1],rows[2..].iter().cloned());
        for case in [vec![],no_apply,append(&rows,[standard(PREPARING)]),append(&rows,[standard(BEGIN)])]{
            evidence(&case,Evidence::Unknown);
        }
        let pending=audit(&[standard(PREPARING)]);assert_eq!(pending.lifecycle,Lifecycle::NoAttempt);assert!(pending.preparing);
        assert_eq!(audit(&[standard(BEGIN)]).lifecycle,Lifecycle::Incomplete);
        assert_eq!(audit(&[standard(BEGIN),standard(APPLY)]).lifecycle,Lifecycle::Incomplete);
        assert_eq!(audit(&[String::from("unrelated")]).lifecycle,Lifecycle::NoAttempt);
        let latest=append(&rows,[row(BEGIN,"15:01:00"),row(APPLY,"15:01:00"),
            bind("right_foot",12,"primary","15:01:00"),row(PREPARING,"15:02:00")]);
        let report=audit(&latest);assert_eq!(report.lifecycle,Lifecycle::Pending);assert!(report.preparing);
        assert_eq!(report.primary_count,1);assert_eq!(report.roles[0].primary,Seen::Missing);
    }

    #[test]
    fn chronological_pre_begin_backward_equal_and_fresh_recovery(){
        let rows=full();let early=at(&rows,"14:59:59");
        for case in [append(&rows[..2],early[2..].iter().cloned()),
            append(&append(&rows[..1],early[1..2].iter().cloned()),rows[2..].iter().cloned()),
            append(&rows,[early.last().unwrap().clone()])]{
            let report=audit(&case);assert_eq!(report.lifecycle,Lifecycle::Complete);assert_eq!(report.evidence,Evidence::Unknown);
            evidence(&append(&case,rows.clone()),Evidence::HistoricalMatch);
        }
        let newer=at(&rows,"15:10:00");let fresh=at(&rows,"15:11:00");
        let stale=append(&newer,rows.clone());
        assert_eq!(audit(&stale).primary_count,8);evidence(&stale,Evidence::Unknown);
        evidence(&append(&stale,fresh),Evidence::HistoricalMatch);
        let valid=append(&[rows[0].clone(),row(APPLY,"15:02:00")],
            at(&rows[2..],"15:03:00"));
        evidence(&valid,Evidence::HistoricalMatch);
        for extra in [bind("waist",13,"primary","15:01:00"),row(APPLY,"15:02:30"),row(PREPARING,"15:02:59")]{
            let case=append(&valid,[extra]);evidence(&case,Evidence::Unknown);
            evidence(&append(&case,at(&rows,"15:03:01")),Evidence::HistoricalMatch);
        }
        evidence(&append(&rows,rows.clone()),Evidence::HistoricalMatch);
        for extra in [row(APPLY,"15:01:00"),bind("waist",13,"primary","15:01:00")]{
            let case=append(&[extra],rows.clone());evidence(&case,Evidence::Unknown);
            evidence(&append(&case,at(&rows,"15:01:01")),Evidence::HistoricalMatch);
        }
        let before=at(&rows,"23:59:59");
        let after:Vec<_>=rows.iter().map(|r|r.replace("2026.12.25 15:00:00","2026.12.26 00:00:00")).collect();
        evidence(&append(&before,after.clone()),Evidence::HistoricalMatch);
        evidence(&append(&append(&before,after),before.clone()),Evidence::Unknown);
        let unrelated=row("Unrelated debug text","23:59:59");
        evidence(&append(&[unrelated.clone()],rows.clone()),Evidence::HistoricalMatch);
        evidence(&append(&append(&rows,[unrelated]),rows.clone()),Evidence::HistoricalMatch);
    }

    #[test]
    fn malformed_lifecycle_anchors_and_calendar_never_mutate_attempt(){
        let rows=full();let baseline=audit(&rows);
        for message in [PREPARING,BEGIN,"Applying calibration to avatar... type: 11"]{
            for prefix in ["[IK Debug Log]","Debug      -  [VRCTrackingManager] [IK Debug Log]",
                "2026.12.2 15:00:0 Debug      -  [VRCTrackingManager] [IK Debug Log]",
                "bad-date bad-time Debug      -  [VRCTrackingManager] [IK Debug Log]",
                "2026.02.30 15:00:00 [IK Debug Log]","2026.99.25 15:00:00 [IK Debug Log]",
                "0000.12.25 15:00:00 [IK Debug Log]","1900.02.29 15:00:00 [IK Debug Log]",
                "2026.12.25 24:00:00 [IK Debug Log]","２０２６.１２.２５ １５:００:００ [IK Debug Log]"]{
                let malformed=format!("{prefix} {message}");
                let report=audit(&append(&rows,[malformed.clone()]));
                assert_eq!((report.lifecycle,report.primary_count,report.roles,report.preparing),
                    (baseline.lifecycle,baseline.primary_count,baseline.roles,false));
                assert_eq!(report.evidence,Evidence::Unknown);
                assert_eq!(audit(&[malformed.clone()]).lifecycle,Lifecycle::NoAttempt);
                evidence(&append(&[malformed.clone()],rows.clone()),Evidence::HistoricalMatch);
                evidence(&append(&append(&rows,[malformed]),rows.clone()),Evidence::HistoricalMatch);
            }
        }
        let no_apply=append(&rows[..1],rows[2..].iter().cloned());
        let invalid=standard(APPLY).replace("2026.12.25","2026.02.30");
        assert_eq!(audit(&append(&no_apply,[invalid])).lifecycle,Lifecycle::Incomplete);
        let leap:Vec<_>=rows.iter().map(|r|r.replace("2026.12.25","2000.02.29")).collect();
        evidence(&leap,Evidence::HistoricalMatch);
        for stamp in ["2026.12.2 15:00:0","2026.12.2","15:00:0"]{
            for logger in [MARKER,"[VRCTrackingManager] [IK Debug Log]"]{
                for message in [PREPARING,BEGIN,"Applying calibration to avatar... type: 11",
                    "[Steam] Avatar calibration for tracker: vrfusion_tracker_waist as 13 (primary)"]{
                    let malformed=format!("{stamp} {logger} {message}");
                    let report=audit(&append(&rows,[malformed.clone()]));
                    assert_eq!(report.evidence,Evidence::Unknown);assert_eq!(report.roles,baseline.roles);
                    assert_eq!(report.lifecycle,Lifecycle::Complete);assert!(!report.preparing);
                    assert_eq!(audit(&[malformed.clone()]).lifecycle,Lifecycle::NoAttempt);
                    evidence(&append(&[malformed.clone()],rows.clone()),Evidence::HistoricalMatch);
                    evidence(&append(&append(&rows,[malformed]),rows.clone()),Evidence::HistoricalMatch);
                }
            }
        }
    }

    #[test]
    fn exact_logger_prefix_ignores_arbitrary_chat_and_quote(){
        let rows=full();let baseline=audit(&rows);
        for message in [PREPARING,BEGIN,"Applying calibration to avatar... type: 11",
            "[Steam] Avatar calibration for tracker: vrfusion_tracker_waist as 24 (primary)"]{
            let quoted=standard(message).replace(TAG,"[UserChat]");
            assert_eq!(audit(&append(&rows,[quoted])),baseline);
        }
        for prefix in ["[VRCTrackingManager] [IK Debug Log]",MARKER]{
            let simple:Vec<_>=rows.iter().map(|r|r.replace("Debug      -  [VRCTrackingManager] [IK Debug Log]",prefix)).collect();
            evidence(&simple,Evidence::HistoricalMatch);
        }
        for unrelated in [
            "2026.12.2 15:00:0 Debug - [UserChat] [IK Debug Log] Calibrating trackers...",
            "Somebody wrote \"[IK Debug Log] Applying calibration to avatar\"",
            "[IK Debug Log] Calibration settings are ordinary debug text",
            "bad-date bad-time [IK Debug Log] Calibrating trackers...",
            "someone wrote [VRCTrackingManager] [IK Debug Log] Applying calibration to avatar",
            "a word [IK Debug Log] Calibrating trackers...",
            "2026.12.2 15:00:0 extra [IK Debug Log] Preparing for calibration...",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa Debug - [VRCTrackingManager] [IK Debug Log] Calibrating trackers...",
            "2026.12.25 15:00:00 Debug - [UserChat] user [VRCTrackingManager] [IK Debug Log] Calibrating trackers...",
            "[IK Debug Log] Calibrating trackers...suffix",
        ]{
            assert_eq!(audit(&append(&rows,[unrelated.to_string()])),baseline,"{unrelated}");
        }
        let valid_hspace:Vec<_>=rows.iter().map(|r|r.replace(" Debug      -  ","\tDebug\t-\t")).collect();
        evidence(&valid_hspace,Evidence::HistoricalMatch);
    }

    #[test]
    fn bindings_mismatch_duplicates_private_unknown_and_recovery(){
        let rows=full();
        for extra in [primary("waist",24),bind("right_elbow",22,"secondary","15:00:00"),bind("waist",13,"secondary","15:00:00")]{
            evidence(&append(&rows,[extra]),Evidence::ObservedMismatch);
        }
        let swapped=audit(&[standard(BEGIN),standard(APPLY),primary("left_knee",11),primary("left_foot",12),
            primary("right_elbow",19),bind("right_elbow",23,"secondary","15:00:00")]);
        assert_eq!(swapped.primary_count,3);assert_eq!(swapped.evidence,Evidence::ObservedMismatch);
        assert_eq!(swapped.roles[2].primary,Seen::Unexpected);assert_eq!(swapped.roles[4].primary,Seen::Unexpected);
        assert_eq!(swapped.roles[3].primary,Seen::Missing);
        let duplicate=audit(&[standard(BEGIN),standard(APPLY),primary("left_knee",11),
            primary("left_foot",11),primary("left_foot",11),primary("unknown",15)]);
        assert_eq!(duplicate.primary_count,2);assert_eq!(duplicate.evidence,Evidence::Unknown);
        assert!(duplicate.roles[2].duplicate_primary&&duplicate.roles[4].duplicate_primary);
        let duplicate=audit(&append(&rows,[primary("waist",9_999_999_999_u64),primary("chest",9_999_999_999_u64)]));
        assert_eq!(duplicate.evidence,Evidence::ObservedMismatch);assert!(duplicate.roles[0].duplicate_primary&&duplicate.roles[1].duplicate_primary);
        evidence(&append(&rows,[primary("waist",13),primary("waist",13)]),Evidence::HistoricalMatch);
        for malformed in [bind("waist","013","primary","23:59:59"),
            bind("waist",13,"primary","23:59:59")+" unexpected suffix",
            primary("waist",13).split_once(" Debug").unwrap().1.to_string(),
            primary("private_fixture",1),primary("waist","private_fixture"),
            bind("waist",13,"new_kind","15:00:00"),primary("waist","9".repeat(5000)),
            primary("waist",13)+" private_fixture",standard("VRFusion_Tracker_v2"),
            standard("[Steam] Avatar calibration for tracker: VRFusion-v3"),
            bind("waist","１３","primary","23:59:59"),bind("waist",10_000_000_000_u64,"primary","23:59:59")]{
            let case=append(&rows,[malformed]);let report=audit(&case);
            assert_eq!(report.evidence,Evidence::Unknown);
            assert!(!format!("{report:?}").contains("private_fixture"));
            evidence(&append(&case,rows.clone()),Evidence::HistoricalMatch);
        }
        let malformed_calendar=primary("waist",13).replace("2026.12.25","2026.02.30");
        let report=audit(&[standard(BEGIN),standard(APPLY),malformed_calendar]);
        assert_eq!(report.lifecycle,Lifecycle::Complete);assert_eq!(report.primary_count,1);assert_eq!(report.evidence,Evidence::Unknown);
        let secondary_only=audit(&[standard(BEGIN),standard(APPLY),bind("left_elbow",22,"secondary","15:00:00")]);
        assert_eq!(secondary_only.lifecycle,Lifecycle::Complete);assert_eq!(secondary_only.primary_count,0);
        assert_eq!(secondary_only.evidence,Evidence::Incomplete);
    }

    #[test]
    fn bounded_bytes_lines_utf8_bom_and_distinct_ids(){
        let rows=full();let expected=audit(&rows);
        for delim in ["\n","\r\n","\r"]{
            let bytes=format!("\u{feff}{}",rows.join(delim));
            assert_eq!(audit_bytes(bytes.as_bytes()),Ok(expected));
        }
        let mut long=vec![b'x';MAX_LINE_BYTES];
        assert_eq!(audit_bytes(&long).unwrap().lifecycle,Lifecycle::NoAttempt);
        long.push(b'\n');long.extend_from_slice(rows.join("\n").as_bytes());
        assert_eq!(audit_bytes(&long),Ok(expected));
        long.insert(0,b'x');assert_eq!(audit_bytes(&long),Err(AuditError::LineTooLong));
        // The BOM counts toward the first line's actual byte bound.
        let mut bom=vec![0xef,0xbb,0xbf];bom.resize(MAX_LINE_BYTES,b'x');
        assert!(audit_bytes(&bom).is_ok());bom.push(b'x');assert_eq!(audit_bytes(&bom),Err(AuditError::LineTooLong));
        let mut max=rows.join("\n").into_bytes();max.push(b'\n');
        max.resize(MAX_BYTES,b'x');
        let start=rows.join("\n").len()+1;
        for i in (start+MAX_LINE_BYTES..MAX_BYTES).step_by(MAX_LINE_BYTES+1){max[i]=b'\n';}
        assert_eq!(audit_bytes(&max),Ok(expected));
        max.push(b'\n');assert_eq!(audit_bytes(&max),Err(AuditError::TooLarge));
        let mut invalid=rows.join("\n").into_bytes();invalid.extend_from_slice(&[b'\n',0xff]);
        assert_eq!(audit_bytes(&invalid),Err(AuditError::InvalidUtf8));
        let mut many=vec![standard(BEGIN),standard(APPLY)];
        many.extend((0..MAX_DISTINCT_IDS).map(|id|primary("waist",id)));
        assert_eq!(audit(&many).evidence,Evidence::ObservedMismatch);
        many.push(primary("waist",MAX_DISTINCT_IDS));
        assert_eq!(audit_bytes(many.join("\n").as_bytes()),Err(AuditError::TooManyDistinctIds));
    }
}
