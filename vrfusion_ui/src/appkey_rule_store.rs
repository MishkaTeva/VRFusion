//! Explicit local storage for manually entered advisory rules only.
//! No native scene key, application profile, automatic read or Apply.
use crate::appkey_advice::{self,Field,Rule,Outcome};
use std::fs::{self,File,OpenOptions};
use std::io::{self,Read,Seek,SeekFrom,Write};
use std::path::{Path,PathBuf};

const NAME:&str="manual_appkey_rules.v1";
const LOCK:&str="manual_appkey_rules.lock";
const STAGE:&str="manual_appkey_rules.new";
const MAGIC:&[u8;5]=b"VRAK\x01";
const MAX_RULES:usize=16;
const MAX_KEY:usize=127;
const MAX:usize=5+1+MAX_RULES*(1+MAX_KEY+1+6)+4;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Error { Invalid, Missing, Busy, Stale, Io }
impl From<io::Error> for Error{fn from(_:io::Error)->Self{Self::Io}}
type Result<T>=std::result::Result<T,Error>;

// Deliberately no Debug or Display on key-bearing data.
#[derive(Clone,PartialEq,Eq)]
pub(crate) struct StoredRule {pub(crate) key:String,pub(crate) fields:Vec<Field>}

fn validate(rules:&[StoredRule])->Result<()>{
    if rules.len()>MAX_RULES{return Err(Error::Invalid);}
    let borrowed:Vec<_>=rules.iter().map(|r|Rule{app_key:&r.key,fields:&r.fields}).collect();
    if rules.iter().any(|r|r.key.len()>MAX_KEY||
        !matches!(appkey_advice::preview_manual(&borrowed,&r.key),Outcome::Proposed(_))){
        return Err(Error::Invalid);
    }
    Ok(())
}
fn crc(bytes:&[u8])->u32{
    let mut n=!0u32;
    for &b in bytes{n^=u32::from(b);for _ in 0..8{n=if n&1!=0{(n>>1)^0xedb88320}else{n>>1};}}
    !n
}
fn encode(rules:&[StoredRule])->Result<Vec<u8>>{
    validate(rules)?;
    let mut out=MAGIC.to_vec();out.push(rules.len() as u8);
    for rule in rules{
        out.push(rule.key.len() as u8);out.extend(rule.key.as_bytes());
        let mut values=[None;3];
        for field in &rule.fields{
            match *field{Field::ViewScaleX100(v)=>values[0]=Some(v),Field::VerticalOffset(v)=>values[1]=Some(v),Field::HudScaleX100(v)=>values[2]=Some(v)}
        }
        let mask=values.iter().enumerate().fold(0u8,|m,(i,v)|m|if v.is_some(){1<<i}else{0});out.push(mask);
        for value in values.into_iter().flatten(){out.extend(value.to_le_bytes());}
    }
    out.extend(crc(&out).to_le_bytes());Ok(out)
}
fn take<'a>(input:&mut &'a [u8],n:usize)->Result<&'a [u8]>{
    if input.len()<n{return Err(Error::Invalid);}
    let (a,b)=input.split_at(n);*input=b;Ok(a)
}
fn decode(bytes:&[u8])->Result<Vec<StoredRule>>{
    if !(10..=MAX).contains(&bytes.len()){return Err(Error::Invalid);}
    let (mut input,tail)=bytes.split_at(bytes.len()-4);
    if tail!=crc(input).to_le_bytes()||take(&mut input,5)?!=MAGIC{return Err(Error::Invalid);}
    let count=take(&mut input,1)?[0] as usize;
    if count>MAX_RULES{return Err(Error::Invalid);}
    let mut rules=Vec::new();
    for _ in 0..count{
        let len=take(&mut input,1)?[0] as usize;
        if !(1..=MAX_KEY).contains(&len){return Err(Error::Invalid);}
        let key=std::str::from_utf8(take(&mut input,len)?).map_err(|_|Error::Invalid)?.to_owned();
        let mask=take(&mut input,1)?[0];if mask==0||mask&!7!=0{return Err(Error::Invalid);}
        let mut fields=Vec::new();
        for i in 0..3{if mask&(1<<i)!=0{
            let v=i16::from_le_bytes(take(&mut input,2)?.try_into().map_err(|_|Error::Invalid)?);
            fields.push(match i{0=>Field::ViewScaleX100(v),1=>Field::VerticalOffset(v),_=>Field::HudScaleX100(v)});
        }}
        rules.push(StoredRule{key,fields});
    }
    if !input.is_empty(){return Err(Error::Invalid);}
    validate(&rules)?;
    // Reject noncanonical records, not just malformed ones.
    if encode(&rules)?.as_slice()!=bytes{return Err(Error::Invalid);}
    Ok(rules)
}
fn redirected(meta:&fs::Metadata)->bool{
    #[cfg(windows)] {use std::os::windows::fs::MetadataExt;if meta.file_attributes()&0x400!=0{return true;}}
    meta.file_type().is_symlink()
}
fn verify_dirs(path:&Path)->Result<()>{
    if !path.is_absolute()||path.components().any(|c|matches!(c,std::path::Component::ParentDir)){return Err(Error::Invalid);}
    for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev(){
        let meta=fs::symlink_metadata(dir)?;
        if !meta.is_dir()||redirected(&meta){return Err(Error::Invalid);}
    }Ok(())
}
fn root(base:&Path,create:bool)->Result<PathBuf>{
    verify_dirs(base)?;
    let mut dir=base.to_owned();
    for name in ["VRFusion","AppKeyRulesV1"]{
        dir.push(name);
        if create{match fs::create_dir(&dir){Ok(())=>{},Err(e)if e.kind()==io::ErrorKind::AlreadyExists=>{},Err(e)=>return Err(e.into())}}
        match verify_dirs(&dir){Ok(())=>{},Err(Error::Io) if !create&&!dir.exists()=>return Err(Error::Missing),Err(e)=>return Err(e)}
    }
    Ok(dir)
}
fn open_read(path:&Path)->Result<File>{
    let mut opts=OpenOptions::new();opts.read(true);
    #[cfg(windows)] {use std::os::windows::fs::OpenOptionsExt;opts.custom_flags(0x00200000);}// FILE_FLAG_OPEN_REPARSE_POINT
    let file=opts.open(path)?;
    let meta=file.metadata()?;
    if redirected(&meta)||!meta.is_file()||meta.len()>MAX as u64{return Err(Error::Invalid);}
    Ok(file)
}
fn read_current(dir:&Path)->Result<Option<Vec<u8>>>{
    verify_dirs(dir)?;
    let path=dir.join(NAME);
    match fs::symlink_metadata(&path){
        Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
        Err(e)=>return Err(e.into()),
        Ok(m)if redirected(&m)||!m.is_file()||m.len()>MAX as u64=>return Err(Error::Invalid),
        _=>{}
    }
    let file=open_read(&path)?;
    let mut data=Vec::new();file.take(MAX as u64+1).read_to_end(&mut data)?;
    verify_dirs(dir)?;decode(&data)?;Ok(Some(data))
}
struct Owned {path:PathBuf,file:Option<File>,remove:bool}
impl Owned{
    fn new(path:PathBuf)->Result<Self>{
        let file=OpenOptions::new().read(true).write(true).create_new(true).open(&path)
            .map_err(|e|if e.kind()==io::ErrorKind::AlreadyExists{Error::Busy}else{Error::Io})?;
        Ok(Self{path,file:Some(file),remove:true})
    }
}
impl Drop for Owned{fn drop(&mut self){drop(self.file.take());if self.remove{let _=fs::remove_file(&self.path);}}}

pub(crate) fn load(base:&Path)->Result<Vec<StoredRule>>{
    let dir=root(base,false)?;
    decode(&read_current(&dir)?.ok_or(Error::Missing)?)
}
pub(crate) fn save(base:&Path,rules:&[StoredRule])->Result<()>{
    let bytes=encode(rules)?; // No directory creation for invalid inputs.
    let dir=root(base,true)?;
    let _lock=Owned::new(dir.join(LOCK))?;
    let prior=read_current(&dir)?; // Only a valid dedicated file may be replaced.
    let mut stage=Owned::new(dir.join(STAGE))?;
    let file=stage.file.as_mut().ok_or(Error::Io)?;
    file.write_all(&bytes)?;file.sync_all()?;file.seek(SeekFrom::Start(0))?;
    let mut exact=Vec::new();file.take(MAX as u64+1).read_to_end(&mut exact)?;
    if exact!=bytes{return Err(Error::Io);}
    drop(stage.file.take());
    if read_current(&dir)?!=prior{return Err(Error::Stale);}
    // Verify the exact named stage again after closing the writer. The root
    // remains an application-private stable directory, not an adversarial
    // same-user security boundary.
    let mut named=Vec::new();open_read(&stage.path)?.take(MAX as u64+1).read_to_end(&mut named)?;
    if named!=bytes{return Err(Error::Stale);}
    verify_dirs(&dir)?;
    fs::rename(&stage.path,dir.join(NAME))?;stage.remove=false;
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    fn sample()->Vec<StoredRule>{vec![StoredRule{key:"fixture.X".into(),fields:vec![Field::ViewScaleX100(113),Field::VerticalOffset(-22),Field::HudScaleX100(92)]},StoredRule{key:"fixture.x".into(),fields:vec![Field::HudScaleX100(80)]}]}
    #[test]fn strict_canonical_roundtrip_and_corruption(){
        let r=sample();let bytes=encode(&r).unwrap();assert!(decode(&bytes).unwrap()==r);
        assert!(decode(&encode(&[]).unwrap()).unwrap().is_empty());
        for i in 0..bytes.len(){let mut changed=bytes.clone();changed[i]^=1;assert!(decode(&changed).is_err());}
        for n in 0..bytes.len(){assert!(decode(&bytes[..n]).is_err());}
        let mut more=bytes.clone();more.push(0);assert!(decode(&more).is_err());
        let mut duplicate=sample();duplicate.push(duplicate[0].clone());assert_eq!(encode(&duplicate),Err(Error::Invalid));
        let mut invalid=sample();invalid[0].key="bad*".into();assert_eq!(encode(&invalid),Err(Error::Invalid));
        invalid=sample();invalid[0].fields.push(Field::ViewScaleX100(110));assert_eq!(encode(&invalid),Err(Error::Invalid));
        invalid=sample();invalid[0].fields=vec![Field::HudScaleX100(161)];assert_eq!(encode(&invalid),Err(Error::Invalid));
    }
    #[test]fn valid_crc_does_not_authorize_invalid_duplicate_or_unknown_mask(){
        let mut bytes=encode(&[StoredRule{key:"one".into(),fields:vec![Field::HudScaleX100(100)]}]).unwrap();
        let data=bytes.len()-4;bytes[10]=8; // magic + count + length + "one" + mask
        let check=crc(&bytes[..data]).to_le_bytes();bytes[data..].copy_from_slice(&check);
        assert!(decode(&bytes).is_err());
        let single=encode(&[StoredRule{key:"one".into(),fields:vec![Field::HudScaleX100(100)]}]).unwrap();
        let mut duplicate=single[..single.len()-4].to_vec();duplicate[5]=2;
        duplicate.extend(&single[6..single.len()-4]);let check=crc(&duplicate);duplicate.extend(check.to_le_bytes());
        assert!(decode(&duplicate).is_err());
    }
    #[test]fn explicit_save_load_replace_busy_and_corrupt_preservation(){
        let base=std::env::temp_dir().join(format!("vrfusion-appkey-rules-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&base).unwrap();assert!(matches!(load(&base),Err(Error::Missing)));assert!(!base.join("VRFusion").exists());
        save(&base,&sample()).unwrap();assert!(load(&base).unwrap()==sample());
        let dir=root(&base,false).unwrap();let target=dir.join(NAME);
        let before=fs::read(&target).unwrap();fs::write(dir.join(LOCK),b"foreign").unwrap();
        assert_eq!(save(&base,&[]),Err(Error::Busy));assert_eq!(fs::read(&target).unwrap(),before);
        fs::remove_file(dir.join(LOCK)).unwrap();
        fs::write(dir.join(STAGE),b"foreign stage").unwrap();
        assert_eq!(save(&base,&[]),Err(Error::Busy));assert_eq!(fs::read(&target).unwrap(),before);
        assert_eq!(fs::read(dir.join(STAGE)).unwrap(),b"foreign stage");
        fs::remove_file(dir.join(STAGE)).unwrap();
        save(&base,&[]).unwrap();assert!(load(&base).unwrap().is_empty());
        fs::write(&target,b"unrelated").unwrap();assert_eq!(save(&base,&sample()),Err(Error::Invalid));assert_eq!(fs::read(&target).unwrap(),b"unrelated");
        fs::remove_file(target).unwrap();fs::remove_dir(dir).unwrap();fs::remove_dir(base.join("VRFusion")).unwrap();fs::remove_dir(base).unwrap();
    }
}
