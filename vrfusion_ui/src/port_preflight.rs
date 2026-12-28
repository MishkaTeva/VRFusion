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
    now.checked_duration_since(requested).is_some_and(|age|age<=SNAPSHOT_TTL)
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Observed { Present, NoneObserved, Unknown }
#[derive(Clone,Copy,Debug,Default)]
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

#[derive(Default)]
pub(super) struct Probe {
    pending:Option<Receiver<(Instant,Snapshot)>>,
    latest:Option<(Instant,Snapshot)>,
}
impl Probe {
    fn request_with(&mut self,enabled:bool,read:impl FnOnce()->Snapshot+Send+'static){
        if !enabled || self.pending.is_some(){return;}
        self.latest=None;
        // Bound all rows by the earliest possible evidence time, including
        // worker scheduling and the time spent reading the four tables.
        let requested=Instant::now();
        let(tx,rx)=mpsc::sync_channel(1);
        match std::thread::Builder::new().name("vrfusion-local-ports".into()).spawn(move||{
            let snapshot=read();
            let _=tx.send((requested,snapshot));
        }){
            Ok(_)=>self.pending=Some(rx),
            Err(_)=>self.latest=Some((Instant::now(),Snapshot::default())),
        }
    }
    fn poll(&mut self){
        if let Some(rx)=&self.pending {
            match rx.try_recv(){
                Ok(result)=>{self.latest=Some(result);self.pending=None;},
                Err(TryRecvError::Disconnected)=>{self.latest=Some((Instant::now(),Snapshot::default()));self.pending=None;},
                Err(TryRecvError::Empty)=>{},
            }
        }
    }
    pub(super) fn ui(&mut self,ui:&mut egui::Ui,enabled:bool,en:bool){
        self.poll();
        ui.collapsing(Text::LocalPortTitle.get(en),|ui|{
            ui.label(Text::LocalPortHint.get(en));
            if ui.add_enabled(enabled&&self.pending.is_none(),egui::Button::new(Text::LocalPortRead.get(en))).clicked(){
                self.request_with(enabled,system_snapshot);
            }
            if self.pending.is_some(){
                ui.label(Text::LocalPortReading.get(en));
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }else if let Some((captured,snapshot))=self.latest{
                if !snapshot_fresh(captured,Instant::now()){
                    ui.label(Text::LocalPortExpired.get(en));
                }else{
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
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
                }
            }
        });
    }
}
#[cfg(test)]
mod tests{
    use super::*;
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
    #[test]fn delayed_reader_uses_request_time_not_completion(){
        let mut probe=Probe::default();
        let(start_tx,start_rx)=mpsc::sync_channel(1);
        let(release_tx,release_rx)=mpsc::sync_channel(1);
        probe.request_with(true,move||{
            start_tx.send(Instant::now()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            Snapshot{udp4:Some(1),..Default::default()}
        });
        let start=start_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        release_tx.send(()).unwrap();
        let (requested,result)=probe.pending.take().unwrap().recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(requested<=start);
        assert_eq!(result.udp4,Some(1));
        assert!(snapshot_fresh(requested,requested+SNAPSHOT_TTL));
        assert!(!snapshot_fresh(requested,requested+SNAPSHOT_TTL+Duration::from_millis(1)));
        assert!(!snapshot_fresh(requested+Duration::from_millis(1),requested));
    }
    #[test]fn preview_or_busy_never_starts_an_extra_reader(){
        let mut probe=Probe::default();
        probe.request_with(false,||panic!("disabled read"));
        assert!(probe.pending.is_none());
        let(tx,rx)=mpsc::sync_channel(1);
        probe.pending=Some(rx);
        probe.request_with(true,||panic!("busy second read"));
        assert!(probe.pending.is_some());
        tx.send((Instant::now(),Snapshot{udp4:Some(1),..Default::default()})).unwrap();
        probe.poll();
        assert_eq!(probe.latest.unwrap().1.udp4,Some(1));
        assert!(probe.pending.is_none());
    }
}
