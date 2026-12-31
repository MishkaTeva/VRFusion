//! L3 local listener snapshot. Never binds sockets, probes a host, or changes firewall.
//!
//! Only fixed VRFusion port-presence bits leave the table reader; IP/PID/paths
//! are never read from rows or exposed. A socket observation is not a conflict
//! verdict, and absence is not a firewall/reachability or bind guarantee.
use crate::text::Text;
use eframe::egui;
use std::ffi::c_void;
use std::sync::mpsc::{self,Receiver,TryRecvError};
use std::time::{Duration,Instant};

const UDP_PORTS:[u16;4]=[9550,9555,9556,9557];
const TCP_USB_PORTS:[u16;3]=[6004,6005,9552];
const MAX_TABLE_BYTES:usize=4*1024*1024;
const MAX_ATTEMPTS:usize=3;
const INSUFFICIENT_BUFFER:u32=122;
const SNAPSHOT_TTL:Duration=Duration::from_secs(30);
fn snapshot_fresh(requested:Instant,now:Instant)->bool{
    now.checked_duration_since(requested).is_some_and(|age|age<SNAPSHOT_TTL)
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Observed { Present, NoneObserved, Unknown }
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
struct Snapshot {
    udp4:Option<u8>,udp6:Option<u8>,tcp4:Option<u8>,tcp6:Option<u8>,
}
fn port_state(mask:Option<u8>,index:usize)->Observed {
    match mask {
        Some(bits) if bits&(1<<index)!=0=>Observed::Present,
        Some(_)=>Observed::NoneObserved,
        None=>Observed::Unknown,
    }
}
impl Snapshot {
    fn sanitized_json(self)->Option<String>{
        let mut rows=Vec::with_capacity(UDP_PORTS.len()+TCP_USB_PORTS.len());
        let state=|v:Observed|match v{Observed::Present=>"present",Observed::NoneObserved=>"none_observed",Observed::Unknown=>"unknown"};
        for (ports,protocol,v4,v6) in [
            (&UDP_PORTS[..],"udp",self.udp4,self.udp6),
            (&TCP_USB_PORTS[..],"tcp_usb_listener",self.tcp4,self.tcp6)]{
            let valid=(1u8<<ports.len())-1;
            if [v4,v6].into_iter().flatten().any(|bits|bits&!valid!=0){return None;}
            for (index,port) in ports.iter().enumerate(){
                rows.push(format!(r#"{{"protocol":"{protocol}","port":{port},"ipv4":"{}","ipv6":"{}"}}"#,
                    state(port_state(v4,index)),state(port_state(v6,index))));
            }
        }
        Some(format!(r#"{{"schema_version":1,"scope":"pc_local_preflight","kind":"local_sockets","observations":[{}]}}"#,rows.join(",")))
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Layout {
    first_row:usize,row_size:usize,port:usize,listen_state:Option<usize>,
}
fn parse_table(bytes:&[u8],layout:Layout,ports:&[u16])->Option<u8>{
    if ports.len()>8 || layout.first_row<4 || layout.row_size<4
        || layout.port.checked_add(4)?>layout.row_size
        || layout.listen_state.is_some_and(|offset|offset.checked_add(4).is_none_or(|end|end>layout.row_size)){
        return None;
    }
    let count=u32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let end=layout.first_row.checked_add(count.checked_mul(layout.row_size)?)?;
    let rows=bytes.get(layout.first_row..end)?;
    let mut found=0u8;
    for row in rows.chunks_exact(layout.row_size) {
        if let Some(offset)=layout.listen_state {
            // MIB_TCP_STATE_LISTEN = 2. Established/closing connections are
            // not local listeners, even when they use one of our ports.
            if u32::from_ne_bytes(row.get(offset..offset+4)?.try_into().ok()?)!=2{continue;}
        }
        // Win32 MIB ports are low-word network byte order; the high word
        // is not meaningful. Read exactly those two bytes, no address/PID.
        let port=u16::from_be_bytes(row.get(layout.port..layout.port+2)?.try_into().ok()?);
        if let Some(index)=ports.iter().position(|p|*p==port){found|=1u8<<index;}
    }
    Some(found)
}
fn query_table(mut query:impl FnMut(*mut c_void,&mut u32)->u32,layout:Layout,ports:&[u16])->Option<u8>{
    let mut needed=0u32;
    if query(std::ptr::null_mut(),&mut needed)!=INSUFFICIENT_BUFFER{return None;}
    for _ in 0..MAX_ATTEMPTS {
        let count=needed as usize;
        if !(4..=MAX_TABLE_BYTES).contains(&count){return None;}
        // MIB basic tables below have at most 4-byte alignment.
        let words=(count+3)/4;
        let mut buffer=vec![0u32;words];
        let capacity=words*4;
        let mut written=capacity as u32;
        match query(buffer.as_mut_ptr().cast(),&mut written){
            0=>{
                let len=written as usize;
                if len<4 || len>capacity{return None;}
                // All memory is initialized, and returned byte count was bounded.
                let bytes=unsafe{std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(),len)};
                return parse_table(bytes,layout,ports);
            },
            INSUFFICIENT_BUFFER if (written as usize)>capacity=>needed=written,
            _=>return None,
        }
    }
    None
}

#[cfg(windows)]
fn windows_layouts()->[Layout;4] {
    use std::mem::{align_of,offset_of,size_of};
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    const _:()=assert!(align_of::<MIB_UDPTABLE>()<=4 && align_of::<MIB_UDP6TABLE>()<=4
        && align_of::<MIB_TCPTABLE>()<=4 && align_of::<MIB_TCP6TABLE>()<=4);
    let udp4=Layout{first_row:offset_of!(MIB_UDPTABLE,table),row_size:size_of::<MIB_UDPROW>(),
        port:offset_of!(MIB_UDPROW,dwLocalPort),listen_state:None};
    let udp6=Layout{first_row:offset_of!(MIB_UDP6TABLE,table),row_size:size_of::<MIB_UDP6ROW>(),
        port:offset_of!(MIB_UDP6ROW,dwLocalPort),listen_state:None};
    let tcp4=Layout{first_row:offset_of!(MIB_TCPTABLE,table),row_size:size_of::<MIB_TCPROW_LH>(),
        port:offset_of!(MIB_TCPROW_LH,dwLocalPort),listen_state:Some(offset_of!(MIB_TCPROW_LH,Anonymous))};
    let tcp6=Layout{first_row:offset_of!(MIB_TCP6TABLE,table),row_size:size_of::<MIB_TCP6ROW>(),
        port:offset_of!(MIB_TCP6ROW,dwLocalPort),listen_state:Some(offset_of!(MIB_TCP6ROW,State))};
    [udp4,udp6,tcp4,tcp6]
}
#[cfg(windows)]
fn system_snapshot()->Snapshot {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    let [udp4,udp6,tcp4,tcp6]=windows_layouts();
    // IPv6 TCP_TABLE_BASIC_LISTENER is explicitly unsupported by GetExtendedTcpTable.
    // Use GetTcp6Table (no owner/PID fields) and filter State=LISTEN ourselves.
    Snapshot{
        udp4:query_table(|p,n|unsafe{GetExtendedUdpTable(p,n,0,AF_INET as u32,UDP_TABLE_BASIC,0)},udp4,&UDP_PORTS),
        udp6:query_table(|p,n|unsafe{GetUdp6Table(p.cast(),n,0)},udp6,&UDP_PORTS),
        tcp4:query_table(|p,n|unsafe{GetExtendedTcpTable(p,n,0,AF_INET as u32,TCP_TABLE_BASIC_LISTENER,0)},tcp4,&TCP_USB_PORTS),
        tcp6:query_table(|p,n|unsafe{GetTcp6Table(p.cast(),n,0)},tcp6,&TCP_USB_PORTS),
    }
}
#[cfg(not(windows))]
fn system_snapshot()->Snapshot {Snapshot::default()}

// A queued snapshot (or disconnected channel) alone does not establish that
// the reader has returned. Keep the actual worker slot until both agree.
enum Completion {
    Thread(std::thread::JoinHandle<()>),
    #[cfg(test)]
    Fake(std::sync::Arc<std::sync::atomic::AtomicBool>),
}
impl Completion {
    fn finished(&self)->bool {
        match self {
            Self::Thread(handle)=>handle.is_finished(),
            #[cfg(test)] Self::Fake(done)=>done.load(std::sync::atomic::Ordering::Acquire),
        }
    }
}
struct Worker { result:Receiver<Snapshot>, completion:Completion }
impl Worker {
    fn terminal(&self)->Option<Snapshot> {
        if !self.completion.finished(){return None;}
        match self.result.try_recv(){
            Ok(value)=>Some(value),
            Err(TryRecvError::Disconnected)=>Some(Snapshot::default()),
            Err(TryRecvError::Empty)=>None,
        }
    }
}
fn spawn_reader(read:impl FnOnce()->Snapshot+Send+'static)->Option<Worker>{
    let(tx,rx)=mpsc::sync_channel(1);
    let handle=std::thread::Builder::new().name("vrfusion-local-ports".into()).spawn(move||{
        let _=tx.send(read());
    }).ok()?;
    Some(Worker{result:rx,completion:Completion::Thread(handle)})
}
struct Pending { requested:Instant, worker:Worker, publish:bool, expired:bool }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Latest { Ready(Instant,Snapshot), Expired }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Display { Idle, Reading, RetiredPending, Expired, Ready(Snapshot) }
#[derive(Default)]
pub(super) struct Probe {
    pending:Option<Pending>,
    latest:Option<Latest>,
    highwater:Option<Instant>,
}
impl Probe {
    pub(super) fn suppress(&mut self){
        self.latest=None;
        if let Some(pending)=self.pending.as_mut(){pending.publish=false;}
    }
    fn observe_time(&mut self,now:Instant)->bool {
        if self.highwater.is_some_and(|last|now<last){
            // Retire evidence even when the clock is still past the request;
            // catching up may not revive a result or release an active worker.
            if let Some(pending)=self.pending.as_mut(){pending.expired=true;}
            if matches!(self.latest,Some(Latest::Ready(..))){self.latest=Some(Latest::Expired);}
            return false;
        }
        self.highwater=Some(now);true
    }

    fn request_with(&mut self,enabled:bool,requested:Instant,spawn:impl FnOnce()->Option<Worker>)->bool {
        if !self.observe_time(requested)||!enabled || self.pending.is_some(){return false;}
        self.latest=None;
        // Bound all rows by the earliest possible evidence time, including
        // worker scheduling and the time spent reading the four tables.
        match spawn(){
            Some(worker)=>self.pending=Some(Pending{requested,worker,publish:true,expired:false}),
            None=>self.latest=Some(Latest::Ready(requested,Snapshot::default())),
        }
        true
    }
    fn reconcile(&mut self,enabled:bool,now:Instant){
        self.observe_time(now);
        if !enabled{self.suppress();}
        if let Some(pending)=self.pending.as_mut(){
            if !snapshot_fresh(pending.requested,now){pending.expired=true;}
            if let Some(value)=pending.worker.terminal(){
                let pending=self.pending.take().expect("observed exact worker");
                if pending.publish && enabled {
                    self.latest=Some(if pending.expired{Latest::Expired}else{Latest::Ready(pending.requested,value)});
                }
            }
        }
        if matches!(self.latest,Some(Latest::Ready(requested,_)) if !snapshot_fresh(requested,now)){
            self.latest=Some(Latest::Expired);
        }
    }
    fn display(&mut self,enabled:bool,now:Instant)->Display {
        self.observe_time(now);
        if !enabled{return Display::Idle;}
        if let Some(pending)=self.pending.as_ref(){
            if !pending.publish{return Display::RetiredPending;}
            if pending.expired || !snapshot_fresh(pending.requested,now){return Display::Expired;}
            return Display::Reading;
        }
        match self.latest {
            Some(Latest::Ready(requested,value)) if snapshot_fresh(requested,now)=>Display::Ready(value),
            Some(_)=>Display::Expired,
            None=>Display::Idle,
        }
    }
    fn copy_candidate(&mut self,enabled:bool,now:Instant,shown:Snapshot)->Option<String>{
        self.reconcile(enabled,now);
        match self.display(enabled,now){
            Display::Ready(current) if current==shown=>current.sanitized_json(),
            _=>None,
        }
    }
    pub(super) fn ui(&mut self,ui:&mut egui::Ui,enabled:bool,en:bool){
        let enabled=enabled&&ui.is_enabled();
        self.reconcile(enabled,Instant::now());
        ui.collapsing(Text::LocalPortTitle.get(en),|ui|{
            self.body_with(ui,enabled,en,Instant::now(),||spawn_reader(system_snapshot));
        });
        // Reconcile completion/expiry even if the card is collapsed.
        if self.pending.is_some(){ui.ctx().request_repaint_after(Duration::from_millis(100));}
        else if matches!(self.display(enabled,Instant::now()),Display::Ready(_)){
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
    }
    fn body_with(&mut self,ui:&mut egui::Ui,enabled:bool,en:bool,now:Instant,
                 spawn:impl FnOnce()->Option<Worker>)->egui::Rect {
        let enabled=enabled&&ui.is_enabled();
        ui.label(Text::LocalPortHint.get(en));
        let response=ui.add_enabled(enabled&&self.pending.is_none(),egui::Button::new(Text::LocalPortRead.get(en)));
        if enabled&&response.clicked(){self.request_with(true,now,spawn);}
        match self.display(enabled,now){
            Display::Idle=>{},
            Display::Reading=>{ui.label(Text::LocalPortReading.get(en));},
            Display::RetiredPending=>{ui.label(Text::LocalPortStillPending.get(en));},
            Display::Expired=>{
                ui.label(if self.pending.is_some(){Text::LocalPortExpiredPending.get(en)}else{Text::LocalPortExpired.get(en)});
            },
            Display::Ready(snapshot)=>{
                let state=|observed|match observed{
                    Observed::Present=>Text::LocalPortPresent.get(en),
                    Observed::NoneObserved=>Text::LocalPortNone.get(en),
                    Observed::Unknown=>Text::LocalPortUnknown.get(en),
                };
                for (ports,protocol,v4,v6) in [
                    (&UDP_PORTS[..],"UDP",snapshot.udp4,snapshot.udp6),
                    (&TCP_USB_PORTS[..],"TCP (USB)",snapshot.tcp4,snapshot.tcp6)]{
                    for (index,port) in ports.iter().enumerate(){
                        ui.label(format!("{protocol} {port} · IPv4: {} · IPv6: {}",state(port_state(v4,index)),state(port_state(v6,index))));
                    }
                }
                crate::diagnostic_snapshot::copy_preflight_button(ui,enabled,en,||self.copy_candidate(enabled,Instant::now(),snapshot));
            }
        }
        response.rect
    }
}
#[cfg(test)]
mod tests{
    use super::*;

    #[test] fn preflight_copy_is_fixed_and_current(){
        let now=Instant::now();let value=Snapshot{udp4:Some(1),udp6:None,tcp4:Some(0),tcp6:Some(4)};
        let json=value.sanitized_json().unwrap();
        assert_eq!(json.matches("\"port\":").count(),7);
        assert!(json.contains(r#"{"protocol":"udp","port":9550,"ipv4":"present","ipv6":"unknown"}"#));
        assert!(json.contains(r#"{"protocol":"tcp_usb_listener","port":9552,"ipv4":"none_observed","ipv6":"present"}"#));
        assert!(Snapshot{udp4:Some(16),..value}.sanitized_json().is_none());
        let mut probe=Probe::default();probe.latest=Some(Latest::Ready(now,value));
        assert_eq!(probe.copy_candidate(true,now,value),Some(json));
        assert!(probe.copy_candidate(true,now,Snapshot::default()).is_none());
        assert!(probe.copy_candidate(true,now+SNAPSHOT_TTL,value).is_none());
        assert!(probe.copy_candidate(true,now,value).is_none());
        let mut probe=Probe::default();probe.latest=Some(Latest::Ready(now,value));
        assert!(probe.copy_candidate(false,now,value).is_none());
        assert!(probe.copy_candidate(true,now,value).is_none());
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "Explicit local IP Helper read-only snapshot; never in CI"]
    fn local_system_port_snapshot_readonly() {
        let sample = system_snapshot();
        let tables = [(sample.udp4, UDP_PORTS.len()), (sample.udp6, UDP_PORTS.len()),
                      (sample.tcp4, TCP_USB_PORTS.len()), (sample.tcp6, TCP_USB_PORTS.len())];
        let mut available=0;let mut present=0;let mut absent=0;
        for (mask, n) in tables {
            if let Some(bits)=mask {
                available+=1;
                assert_eq!(bits & !((1u8 << n)-1),0);
                present+=bits.count_ones() as usize;
                absent+=n-bits.count_ones() as usize;
            }
        }
        assert!(available>0,"all local tables unavailable; no port verdict");
        println!("L3_PORT_SYSTEM_READONLY tables={available}/4 observed_listener_slots={present} observed_absent_slots={absent}");
    }
    const UDP:Layout=Layout{first_row:4,row_size:8,port:4,listen_state:None};
    const TCP:Layout=Layout{first_row:4,row_size:20,port:8,listen_state:Some(0)};
    const UDP6:Layout=Layout{first_row:4,row_size:24,port:20,listen_state:None};
    const TCP6:Layout=Layout{first_row:4,row_size:52,port:24,listen_state:Some(0)};
    fn fixture(layout:Layout,ports:&[(u16,u32)])->Vec<u8>{
        let mut bytes=vec![0u8;layout.first_row+layout.row_size*ports.len()];
        bytes[..4].copy_from_slice(&(ports.len() as u32).to_ne_bytes());
        for(index,(port,state))in ports.iter().enumerate(){
            let row=layout.first_row+index*layout.row_size;
            bytes[row+layout.port..row+layout.port+2].copy_from_slice(&port.to_be_bytes());
            // Upper DWORD bits are irrelevant to the network-order port.
            bytes[row+layout.port+2..row+layout.port+4].copy_from_slice(&[0xAA,0xBB]);
            if let Some(offset)=layout.listen_state{
                bytes[row+offset..row+offset+4].copy_from_slice(&state.to_ne_bytes());
            }
        }
        bytes
    }
    #[cfg(windows)]
    #[test]fn fixture_layouts_match_actual_sdk_geometry(){
        assert_eq!(windows_layouts(),[UDP,UDP6,TCP,TCP6]);
    }
    #[test]fn fixed_masks_network_order_and_listener_state(){
        for layout in[UDP,UDP6]{
            let b=fixture(layout,&[(9550,0),(9556,0),(9550,0),(1234,0)]);
            assert_eq!(parse_table(&b,layout,&UDP_PORTS),Some(0b0101));
            assert_eq!(parse_table(&fixture(layout,&[]),layout,&UDP_PORTS),Some(0));
        }
        for layout in[TCP,TCP6]{
            let b=fixture(layout,&[(6004,5),(6005,2),(9552,2),(9999,2)]);
            assert_eq!(parse_table(&b,layout,&TCP_USB_PORTS),Some(0b110));
        }
        assert_eq!(port_state(None,0),Observed::Unknown);
        assert_eq!(port_state(Some(0),0),Observed::NoneObserved);
        assert_eq!(port_state(Some(1),0),Observed::Present);
    }
    #[test]fn malformed_lengths_and_layouts_fail_closed(){
        let mut b=fixture(UDP,&[(9550,0)]);
        assert_eq!(parse_table(&b[..b.len()-1],UDP,&UDP_PORTS),None);
        b[..4].copy_from_slice(&u32::MAX.to_ne_bytes());
        assert_eq!(parse_table(&b,UDP,&UDP_PORTS),None);
        assert_eq!(parse_table(&[],UDP,&UDP_PORTS),None);
        assert_eq!(parse_table(&b,Layout{port:usize::MAX,..UDP},&UDP_PORTS),None);
        assert_eq!(parse_table(&b,Layout{listen_state:Some(8),..UDP},&UDP_PORTS),None);
    }
    #[test]fn bounded_query_retries_errors_and_returned_size(){
        let b=fixture(UDP,&[(9555,0)]);
        let mut calls=0;
        let result=query_table(|p,n|{calls+=1;match calls{
            1=>{assert!(p.is_null());*n=4;INSUFFICIENT_BUFFER},
            2=>{*n=b.len() as u32;INSUFFICIENT_BUFFER},
            _=>{assert_eq!(*n as usize,b.len());unsafe{std::ptr::copy_nonoverlapping(b.as_ptr(),p.cast(),b.len())};*n=b.len() as u32;0}
        }},UDP,&UDP_PORTS);
        assert_eq!(result,Some(0b0010));assert_eq!(calls,3);
        assert_eq!(query_table(|_,_|5,UDP,&UDP_PORTS),None);
        assert_eq!(query_table(|_,n|{*n=u32::MAX;INSUFFICIENT_BUFFER},UDP,&UDP_PORTS),None);
        assert_eq!(query_table(|p,n|if p.is_null(){*n=4;INSUFFICIENT_BUFFER}else{*n=8;0},UDP,&UDP_PORTS),None);
        let mut retries=0;
        assert_eq!(query_table(|_,n|{retries+=1;*n+=4;INSUFFICIENT_BUFFER},UDP,&UDP_PORTS),None);
        assert_eq!(retries,1+MAX_ATTEMPTS);
    }
    #[test]fn empty_tables_require_successful_header_not_ambiguous_status(){
        // Microsoft documents null-buffer ERROR_INSUFFICIENT_BUFFER for
        // GetExtendedTcpTable/GetExtendedUdpTable. Neither these nor the
        // IPv6 GetTcp6Table/GetUdp6Table API documents ERROR_NO_DATA as a
        // valid empty MIB table; zero rows are represented by dwNumEntries=0.
        for (layout,ports) in [(UDP,&UDP_PORTS[..]),(UDP6,&UDP_PORTS[..]),
                              (TCP,&TCP_USB_PORTS[..]),(TCP6,&TCP_USB_PORTS[..])]{
            // No returned header: successful-looking zero size and errors
            // (50 unsupported, 232 no data) must never imply no listener.
            for code in [0,5,50,232]{
                let mut calls=0;
                let result=query_table(|p,n|{calls+=1;assert!(p.is_null());assert_eq!(*n,0);code},layout,ports);
                assert_eq!(result,None);assert_eq!(calls,1);
                assert_eq!(port_state(result,0),Observed::Unknown);
            }
            for code in [0,50,232]{
                let mut calls=0;
                let result=query_table(|p,n|{calls+=1;if p.is_null(){*n=4;INSUFFICIENT_BUFFER}else{*n=0;code}},layout,ports);
                assert_eq!(result,None);assert_eq!(calls,2);
                assert_eq!(port_state(result,0),Observed::Unknown);
            }
            let empty=fixture(layout,&[]);
            assert_eq!(empty.len(),4);
            let mut calls=0;
            let result=query_table(|p,n|{calls+=1;if p.is_null(){*n=4;INSUFFICIENT_BUFFER}else{
                assert_eq!(*n,4);
                unsafe{std::ptr::copy_nonoverlapping(empty.as_ptr(),p.cast(),empty.len())};
                *n=4;0
            }},layout,ports);
            assert_eq!(result,Some(0));assert_eq!(calls,2);
            assert_eq!(port_state(result,0),Observed::NoneObserved);
        }
    }
    fn fake_worker()->(mpsc::SyncSender<Snapshot>,std::sync::Arc<std::sync::atomic::AtomicBool>,Worker){
        let(tx,rx)=mpsc::sync_channel(1);
        let done=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        (tx,done.clone(),Worker{result:rx,completion:Completion::Fake(done)})
    }
    fn observed()->Snapshot{Snapshot{udp4:Some(1),..Default::default()}}
    #[test]fn delayed_reader_uses_request_time_not_completion(){
        let mut probe=Probe::default();
        let(start_tx,start_rx)=mpsc::sync_channel(1);
        let(release_tx,release_rx)=mpsc::sync_channel(1);
        let requested=Instant::now();
        assert!(probe.request_with(true,requested,||spawn_reader(move||{
            start_tx.send(Instant::now()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            observed()
        })));
        let start=start_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(requested<=start);
        assert_eq!(probe.pending.as_ref().unwrap().requested,requested);
        release_tx.send(()).unwrap();
        // Joining applies only to this synthetic test worker, not UI.
        let pending=probe.pending.take().unwrap();
        let Worker{result,completion}=pending.worker;
        let Completion::Thread(handle)=completion else{panic!("expected real synthetic worker")};
        handle.join().unwrap();
        assert_eq!(result.recv_timeout(Duration::from_secs(2)).unwrap(),observed());
        assert!(snapshot_fresh(requested,requested+SNAPSHOT_TTL-Duration::from_millis(1)));
        assert!(!snapshot_fresh(requested,requested+SNAPSHOT_TTL));
        assert!(!snapshot_fresh(requested,requested+SNAPSHOT_TTL+Duration::from_millis(1)));
        assert!(!snapshot_fresh(requested+Duration::from_millis(1),requested));
    }
    #[test]fn pending_expiry_and_queued_result_do_not_release_worker(){
        use std::sync::atomic::Ordering;
        let mut probe=Probe::default();let now=Instant::now();
        assert!(!probe.request_with(false,now,||panic!("disabled read")));
        let(tx,done,worker)=fake_worker();
        assert!(probe.request_with(true,now,||Some(worker)));
        tx.send(observed()).unwrap();
        let boundary=now+SNAPSHOT_TTL;
        probe.reconcile(true,boundary-Duration::from_millis(1));
        assert_eq!(probe.display(true,boundary-Duration::from_millis(1)),Display::Reading);
        let expired=boundary;
        probe.reconcile(true,expired);
        assert_eq!(probe.display(true,expired),Display::Expired);
        assert!(!probe.request_with(true,expired,||panic!("overlapping reader")));
        done.store(true,Ordering::Release);
        probe.reconcile(true,expired);
        assert!(probe.pending.is_none());
        assert_eq!(probe.latest,Some(Latest::Expired));
        assert_eq!(probe.display(true,now),Display::Expired,"old result cannot revive");
        assert!(probe.request_with(true,expired,||None));
        assert_eq!(probe.display(true,expired),Display::Ready(Snapshot::default()));
    }
    #[test]fn clock_rollback_never_republishes_port_observation() {
        use std::sync::atomic::Ordering;
        let t=Instant::now();let at=|s|t+Duration::from_secs(s);
        let mut probe=Probe::default();
        let(tx,done,worker)=fake_worker();
        assert!(probe.request_with(true,at(0),||Some(worker)));
        tx.send(observed()).unwrap();done.store(true,Ordering::Release);
        probe.reconcile(true,at(10));assert_eq!(probe.display(true,at(10)),Display::Ready(observed()));
        probe.reconcile(true,at(5));assert_eq!(probe.display(true,at(5)),Display::Expired);
        assert!(!probe.request_with(true,at(9),||panic!("rollback request")));
        probe.reconcile(true,at(10));assert_eq!(probe.display(true,at(10)),Display::Expired);
        let(tx,done,worker)=fake_worker();assert!(probe.request_with(true,at(10),||Some(worker)));
        probe.reconcile(true,at(20));probe.reconcile(true,at(15));
        tx.send(observed()).unwrap();done.store(true,Ordering::Release);
        probe.reconcile(true,at(20));assert_eq!(probe.display(true,at(20)),Display::Expired);
        assert!(probe.pending.is_none());
        assert!(probe.request_with(true,at(20),||None));
        assert_eq!(probe.display(true,at(20)),Display::Ready(Snapshot::default()));
    }

    #[test]fn terminal_channel_and_worker_completion_both_required(){
        use std::sync::atomic::Ordering;
        let now=Instant::now();let mut probe=Probe::default();
        let(tx,done,worker)=fake_worker();
        assert!(probe.request_with(true,now,||Some(worker)));
        drop(tx);probe.reconcile(true,now);
        assert!(probe.pending.is_some());
        done.store(true,Ordering::Release);probe.reconcile(true,now);
        assert_eq!(probe.display(true,now),Display::Ready(Snapshot::default()));
        let(tx,done,worker)=fake_worker();
        assert!(probe.request_with(true,now,||Some(worker)));
        done.store(true,Ordering::Release);probe.reconcile(true,now);
        assert!(probe.pending.is_some());
        drop(tx);probe.reconcile(true,now);
        assert!(probe.pending.is_none());
        assert_eq!(probe.display(true,now),Display::Ready(Snapshot::default()));
    }
    #[test]fn preview_close_revokes_pending_and_ready_output(){
        use std::sync::atomic::Ordering;
        let now=Instant::now();let mut probe=Probe::default();
        let(tx,done,worker)=fake_worker();
        assert!(probe.request_with(true,now,||Some(worker)));
        tx.send(observed()).unwrap();probe.suppress();
        probe.reconcile(false,now);
        assert_eq!(probe.display(false,now),Display::Idle);
        probe.reconcile(true,now);
        assert_eq!(probe.display(true,now),Display::RetiredPending);
        assert!(!probe.request_with(true,now,||panic!("retired worker still running")));
        done.store(true,Ordering::Release);probe.reconcile(true,now);
        assert!(probe.pending.is_none());assert_eq!(probe.display(true,now),Display::Idle);
        let(tx,done,worker)=fake_worker();
        assert!(probe.request_with(true,now,||Some(worker)));
        tx.send(observed()).unwrap();done.store(true,Ordering::Release);probe.reconcile(true,now);
        assert_eq!(probe.display(true,now),Display::Ready(observed()));
        probe.reconcile(false,now);probe.reconcile(true,now);
        assert_eq!(probe.display(true,now),Display::Idle);
        assert!(probe.request_with(true,now,||None));
        probe.reconcile(true,now+SNAPSHOT_TTL+Duration::from_millis(1));
        assert_eq!(probe.latest,Some(Latest::Expired));
    }
    fn paint(probe:&mut Probe,ctx:&egui::Context,enabled:bool,en:bool,now:Instant,
             events:Vec<egui::Event>,spawn:impl FnOnce()->Option<Worker>)->(egui::Rect,egui::FullOutput){
        let mut button=egui::Rect::NOTHING;let mut spawn=Some(spawn);
        let output=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(860.0,580.0))),events,..Default::default()},|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                probe.reconcile(enabled,now);
                button=probe.body_with(ui,enabled,en,now,spawn.take().unwrap());
            });
        });
        (button,output)
    }
    fn pointer(pos:egui::Pos2,pressed:bool)->Vec<egui::Event>{vec![
        egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}
    ]}
    fn shown(output:&egui::FullOutput,value:&str)->bool{
        output.shapes.iter().any(|entry|matches!(&entry.shape,egui::Shape::Text(t) if t.galley.text()==value))
    }
    #[test]fn actual_pointer_click_expired_busy_and_scope_labels_bilingual(){
        use std::sync::atomic::Ordering;
        for en in [false,true]{
            let now=Instant::now();let mut probe=Probe::default();let ctx=egui::Context::default();
            let(r,_)=paint(&mut probe,&ctx,false,en,now,vec![],||panic!("preview spawn"));
            paint(&mut probe,&ctx,false,en,now,pointer(r.center(),true),||panic!("disabled press"));
            paint(&mut probe,&ctx,false,en,now,pointer(r.center(),false),||panic!("disabled release"));
            assert!(probe.pending.is_none());
            let(r,_)=paint(&mut probe,&ctx,true,en,now,vec![],||panic!("render spawn"));
            let(tx,done,worker)=fake_worker();
            paint(&mut probe,&ctx,true,en,now,pointer(r.center(),true),||panic!("press spawn"));
            let(_,out)=paint(&mut probe,&ctx,true,en,now,pointer(r.center(),false),||Some(worker));
            assert!(shown(&out,Text::LocalPortReading.get(en)));assert!(probe.pending.is_some());
            tx.send(observed()).unwrap();
            let expired=now+SNAPSHOT_TTL+Duration::from_millis(1);
            let(r,out)=paint(&mut probe,&ctx,true,en,expired,vec![],||panic!("expired render spawn"));
            assert!(shown(&out,Text::LocalPortExpiredPending.get(en))&&!shown(&out,Text::LocalPortExpired.get(en)));
            paint(&mut probe,&ctx,true,en,expired,pointer(r.center(),true),||panic!("busy press"));
            paint(&mut probe,&ctx,true,en,expired,pointer(r.center(),false),||panic!("busy release"));
            done.store(true,Ordering::Release);
            let(_,out)=paint(&mut probe,&ctx,true,en,expired,vec![],||panic!("completion spawn"));
            assert!(shown(&out,Text::LocalPortExpired.get(en))&&!shown(&out,Text::LocalPortExpiredPending.get(en)));
            assert!(probe.pending.is_none());
            let(tx,done,worker)=fake_worker();assert!(probe.request_with(true,expired,||Some(worker)));
            tx.send(observed()).unwrap();done.store(true,Ordering::Release);
            let(_,out)=paint(&mut probe,&ctx,false,en,expired,vec![],||panic!("scope loss spawn"));
            let row=format!("UDP 9550 · IPv4: {} · IPv6: {}",Text::LocalPortPresent.get(en),Text::LocalPortUnknown.get(en));
            assert!(!shown(&out,&row));
            let(_,out)=paint(&mut probe,&ctx,true,en,expired,vec![],||panic!("reenable spawn"));
            assert!(!shown(&out,&row));
            let(tx,done,worker)=fake_worker();assert!(probe.request_with(true,expired,||Some(worker)));
            tx.send(observed()).unwrap();done.store(true,Ordering::Release);
            let(_,out)=paint(&mut probe,&ctx,true,en,expired,vec![],||panic!("fresh completion spawn"));
            assert!(shown(&out,&row));
        }
    }
}
