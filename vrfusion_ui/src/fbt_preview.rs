use super::telemetry::{FbtOffsets, format_fbt_offsets, valid_fbt_offsets};
use std::sync::mpsc::{self,Receiver,TryRecvError};
use std::time::{Duration,Instant};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Key {
    pub id:u64,
    pub saved:[u8;8],
    pub saved_xyz:FbtOffsets,
    pub draft:[u8;8],
    pub draft_xyz:FbtOffsets,
}
impl Key {
    fn valid(self)->bool {
        self.id>0 && self.saved.iter().chain(self.draft.iter()).all(|v|*v<=100)
            && valid_fbt_offsets(&self.saved_xyz)&&valid_fbt_offsets(&self.draft_xyz)
    }
    fn request(self,nonce:u64)->String{
        let profile=|p:[u8;8]|p.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
        format!("GET_FBT_PREVIEW {} {} {} {} {} {}",nonce,self.id,profile(self.saved),format_fbt_offsets(&self.saved_xyz),profile(self.draft),format_fbt_offsets(&self.draft_xyz))
    }
}
type Rows=[(u16,u16);8];
fn parse(text:&str,nonce:u64,id:u64)->Option<Rows>{
    if text.len()>256{return None;}
    let mut fields=text.strip_prefix("FBT_PREVIEW_V1:")?.split(',');
    let n=fields.next()?.parse::<u64>().ok()?;
    let i=fields.next()?.parse::<u64>().ok()?;
    if n!=nonce||i!=id||n==0||i==0{return None;}
    let mut rows=[(0,0);8];
    for row in &mut rows{
        row.0=fields.next()?.parse::<u16>().ok().filter(|v|*v<=1351)?;
        row.1=fields.next()?.parse::<u16>().ok().filter(|v|*v<=1800)?;
    }
    fields.next().is_none().then_some(rows)
}
struct Reply{key:Key,when:Instant,rows:Option<Rows>}
#[derive(Default)]
pub(super) struct Preview{
    next:u64,
    pending:Option<(Receiver<Reply>,Key,bool)>,
    result:Option<Reply>,
}
impl Preview {
    pub fn busy(&self)->bool{self.pending.is_some()}
    pub fn start(&mut self,key:Key,port:u16){
        if self.busy()||!key.valid(){return;}
        self.result=None;
        self.next=self.next.wrapping_add(1).max(1);
        let nonce=self.next;
        let (tx,rx)=mpsc::channel();
        if std::thread::Builder::new().name("fbt-preview".into()).spawn(move||{
            let when=Instant::now();
            let rows=(||{
                let sock=super::connect_telemetry_udp(port,Duration::from_millis(250))?;
                let req=key.request(nonce);
                sock.send(req.as_bytes()).ok()?;
                let mut buf=[0;257];
                let n=sock.recv(&mut buf).ok()?;
                parse(std::str::from_utf8(&buf[..n]).ok()?,nonce,key.id)
            })();
            let _=tx.send(Reply{key,when,rows});
        }).is_ok(){self.pending=Some((rx,key,false));}
    }
    pub fn poll(&mut self,key:Option<Key>,now:Instant)->Option<Option<Rows>>{
        if let Some((rx,pending_key,invalidated))=&mut self.pending{
            *invalidated|=Some(*pending_key)!=key;
            let eligible=!*invalidated;
            match rx.try_recv(){
                Ok(reply)=>{self.pending=None;if eligible&&now.checked_duration_since(reply.when).is_none_or(|age|age<Duration::from_secs(1)){self.result=Some(reply);}},
                Err(TryRecvError::Disconnected)=>self.pending=None,
                Err(TryRecvError::Empty)=>{},
            }
        }
        // A worker can start after this frame captured now. Keep the matching
        // reply internally but never present it before its request time.
        if self.result.as_ref().is_some_and(|r|Some(r.key)!=key|| now.checked_duration_since(r.when).is_some_and(|age|age>=Duration::from_secs(10))){self.result=None;}
        self.result.as_ref().filter(|r|now.checked_duration_since(r.when).is_some()).map(|r|r.rows)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn key()->Key{Key{id:2,saved:[0;8],saved_xyz:[[0;3];8],draft:[1;8],draft_xyz:[[0;3];8]}}
    #[test]fn future_preview_reply_waits_for_receipt_time(){
        let k=key();let now=Instant::now();let received=now+Duration::from_millis(1);
        let (tx,rx)=mpsc::channel();let mut preview=Preview{pending:Some((rx,k,false)),..Default::default()};
        tx.send(Reply{key:k,when:received,rows:Some([(1,2);8])}).unwrap();
        assert!(preview.poll(Some(k),now).is_none(),"future reply must not be visible");
        assert_eq!(preview.poll(Some(k),received),Some(Some([(1,2);8])));
        assert!(preview.poll(Some(k),now).is_none(),"regressing poll time hides the preview");
        assert_eq!(preview.poll(Some(k),received),Some(Some([(1,2);8])));
        assert!(preview.poll(Some(k),received+Duration::from_secs(10)).is_none());
    }    #[test]fn strict_response_and_stale_result(){
        let text=format!("FBT_PREVIEW_V1:1,2{}",",5,1049".repeat(8));
        assert_eq!(parse(&text,1,2),Some([(5,1049);8]));
        assert!(parse(&text,2,2).is_none());
        assert!(parse(&text,1,3).is_none());
        assert!(parse(&(text.clone()+",1"),1,2).is_none());
        assert!(parse(&text.replace("1049","1801"),1,2).is_none());
        assert!(parse(&text.replace(",5,",",1352,"),1,2).is_none());
        let k=key();let now=Instant::now();
        let mut preview=Preview{result:Some(Reply{key:k,when:now,rows:parse(&text,1,2)}),..Default::default()};
        assert!(preview.poll(Some(k),now).is_some());
        let mut changed=k;changed.draft[1]=7;
        assert!(preview.poll(Some(changed),now).is_none());
        preview.result=Some(Reply{key:k,when:now,rows:Some([(0,0);8])});
        assert!(preview.poll(Some(k),now+Duration::from_secs(10)).is_none());
        assert!(k.request(1).len()<511);
        // A draft edited and then restored while the worker is in flight must not resurrect its reply.
        let (tx,rx)=mpsc::channel();
        preview.pending=Some((rx,k,false));
        assert!(preview.poll(Some(changed),now).is_none());
        tx.send(Reply{key:k,when:now,rows:Some([(0,0);8])}).unwrap();
        assert!(preview.poll(Some(k),now).is_none());

    }
}
