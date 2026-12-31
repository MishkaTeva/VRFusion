//! H6: one local, manual PnP metadata census. Camera-function evidence only;
//! no Kinect SDK slot, selected ADB transport, bus load or fault attribution.
//! No device interfaces are opened. Only fixed categories/counts leave the
//! worker; DEVINST aliases and property values are never displayed/exported.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const MAX_DEVICES: usize = 1024;
const MAX_CAMERAS: usize = 8;
const MAX_TRACE: usize = 32;
const CAMERA_IDS: [&str; 2] = ["USB\\VID_045E&PID_02AE", "USB\\VID_045E&PID_02BF"];
// Kinect v1 / Kinect for Windows camera product IDs (not audio, motor or v2).
// See OpenKinect/libfreenect src/freenect_internal.h, PID_NUI_CAMERA/K4W_CAMERA.
// Android AOSP adb/adb.h (ADB_CLASS/ADB_SUBCLASS/ADB_PROTOCOL). Metadata only.
const ADB_COMPATIBLE: &str = "USB\\CLASS_FF&SUBCLASS_42&PROT_01";
// Microsoft system-defined device setup classes: USB is reserved for hubs
// and host controllers (not peripherals); exact in-box service separates roles.
const USB_CLASS: &str = "{36FC9E60-C465-11CF-8056-444553540000}";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Relation {
    #[default]
    Unknown,
    SameNearestHub,
    SharedUpstreamHub,
    SharedController,
    DifferentControllers,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ProblemKind {
    #[default]
    None,
    FailedStart10,
    Disabled22,
    FailedPostStart43,
    Other,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ProblemCounts {
    pub(super) failed_start_10: u8,
    pub(super) disabled_22: u8,
    pub(super) failed_post_start_43: u8,
    pub(super) other: u8,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Snapshot {
    #[default]
    Unknown,
    Observed {
        cameras: u8,
        // Number of camera-function devnodes reporting DN_HAS_PROBLEM;
        // None means at least one status was unavailable or inconsistent.
        problem_cameras: Option<u8>,
        // Fixed-category PnP problem counts matching problem_cameras;
        // None when any camera status was unavailable or inconsistent.
        problem_codes: Option<ProblemCounts>,
        relation: Relation,
        // Compatible-ID advertisement only, not ADB authorization/identity.
        adb_interfaces: Option<u16>,
    },
}

type Alias = u32; // ephemeral local DEVINST, not an external identity
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role { Hub, Controller }
#[derive(Clone, Copy, PartialEq, Eq)]
struct Node { alias: Alias, role: Role, parent: Option<Alias> }
#[derive(Clone, PartialEq, Eq)]
struct Branch(Vec<Node>);
#[derive(Clone, PartialEq, Eq)]
struct Camera { endpoint: Alias, problem: Option<ProblemKind>, branch: Option<Branch> }
#[derive(Clone, PartialEq, Eq)]
struct Census { cameras: Vec<Camera>, adb_interfaces: Option<Vec<Alias>> }

impl Snapshot {
    pub(super) fn sanitized_json(self)->Option<String>{
        fn num<T:std::fmt::Display>(v:Option<T>)->String{v.map(|n|n.to_string()).unwrap_or_else(||"null".into())}
        let observation=match self{
            Self::Unknown=>"null".into(),
            Self::Observed{cameras,problem_cameras,problem_codes,relation,adb_interfaces}=>{
                if usize::from(cameras)>MAX_CAMERAS||adb_interfaces.is_some_and(|n|usize::from(n)>MAX_DEVICES)||
                    (cameras!=2&&relation!=Relation::Unknown){return None;}
                let codes=match (problem_cameras,problem_codes){
                    (None,None)=>"null".into(),
                    (Some(n),Some(c)) if n<=cameras&&u16::from(n)==u16::from(c.failed_start_10)+u16::from(c.disabled_22)+u16::from(c.failed_post_start_43)+u16::from(c.other)=>
                        format!(r#"{{"code_10":{},"code_22":{},"code_43":{},"other":{}}}"#,c.failed_start_10,c.disabled_22,c.failed_post_start_43,c.other),
                    _=>return None,
                };
                let relation=match relation{
                    Relation::Unknown=>"unknown",Relation::SameNearestHub=>"same_nearest_hub",
                    Relation::SharedUpstreamHub=>"shared_upstream_hub",Relation::SharedController=>"shared_controller",
                    Relation::DifferentControllers=>"different_controllers",
                };
                format!(r#"{{"camera_functions":{cameras},"problem_cameras":{},"problem_codes":{codes},"relationship":"{relation}","adb_compatible_interfaces":{},"selected_phone_mapping":"unknown"}}"#,num(problem_cameras),num(adb_interfaces))
            }
        };
        Some(format!(r#"{{"schema_version":1,"scope":"pc_local_preflight","kind":"usb_topology","observation":{observation}}}"#))
    }
}

/// One normalized metadata view. No unknown/software ancestor is skipped.
/// Controller is terminal by definition; don't walk PCI/ACPI/machine parents.
fn trace(endpoint: Alias, mut parent: impl FnMut(Alias) -> Option<Alias>,
         mut role: impl FnMut(Alias) -> Option<Role>) -> Option<Branch> {
    if endpoint == 0 { return None; }
    let mut branch = Vec::new();
    let mut current = endpoint;
    for _ in 1..MAX_TRACE { // endpoint counts toward the 32-node bound
        let next = parent(current)?;
        if next == 0 || next == endpoint || branch.iter().any(|node: &Node| node.alias == next) { return None; }
        let kind = role(next)?;
        if kind == Role::Controller {
            if branch.is_empty() { return None; }
            branch.push(Node { alias: next, role: kind, parent: None });
            // Every earlier hub points to the next observed node.
            for i in 0..branch.len()-1 { let next=branch[i+1].alias; branch[i].parent=Some(next); }
            return Some(Branch(branch));
        }
        branch.push(Node { alias: next, role: kind, parent: None });
        current = next;
    }
    None
}

fn relation(cameras: &[Camera]) -> Relation {
    // Only the two distinct recognized camera-function devnodes can be
    // compared. Never pick an arbitrary pair from more than two nodes.
    let [a, b] = cameras else { return Relation::Unknown; };
    if a.endpoint == b.endpoint { return Relation::Unknown; }
    let (Some(Branch(left)), Some(Branch(right))) = (&a.branch, &b.branch) else { return Relation::Unknown; };
    if left.iter().chain(right.iter()).any(|n| n.alias == a.endpoint || n.alias == b.endpoint) { return Relation::Unknown; }
    for x in left {
        for y in right {
            if x.alias == y.alias && x != y { return Relation::Unknown; }
        }
    }
    let (Some(lc), Some(rc)) = (left.last(), right.last()) else { return Relation::Unknown; };
    if lc.role != Role::Controller || rc.role != Role::Controller { return Relation::Unknown; }
    let shared_hub = left.iter().any(|x| x.role == Role::Hub && right.contains(x));
    if lc != rc {
        // A shared hub cannot have two different verified terminal parents.
        return if shared_hub { Relation::Unknown } else { Relation::DifferentControllers };
    }
    if left.first() == right.first() { Relation::SameNearestHub }
    else if shared_hub { Relation::SharedUpstreamHub }
    else { Relation::SharedController }
}

fn summarize(mut first: Census, mut second: Census) -> Snapshot {
    // Require two complete, consistent camera inventories and traces, not
    // merely equal exported counts. These are observations, NOT an atomic
    // PnP snapshot or absence of an unobserved intervening topology change.
    for census in [&mut first, &mut second] {
        if census.cameras.len() > MAX_CAMERAS { return Snapshot::Unknown; }
        census.cameras.sort_by_key(|camera| camera.endpoint);
        if census.cameras.windows(2).any(|pair| pair[0].endpoint == pair[1].endpoint) { return Snapshot::Unknown; }
        if let Some(adb) = &mut census.adb_interfaces {
            if adb.len() > MAX_DEVICES { return Snapshot::Unknown; }
            adb.sort_unstable();
            if adb.windows(2).any(|pair| pair[0] == pair[1]) { return Snapshot::Unknown; }
        }
    }
    if first.cameras != second.cameras { return Snapshot::Unknown; }
    let adb_interfaces = if first.adb_interfaces == second.adb_interfaces {
        first.adb_interfaces.map(|list| list.len() as u16)
    } else { None };
    let mut problems = Some(0u8);
    let mut codes = Some(ProblemCounts::default());
    for camera in &first.cameras {
        match camera.problem {
            None => {
                problems = None;
                codes = None;
            }
            Some(ProblemKind::None) => {}
            Some(kind) => {
                problems = problems.map(|n| n + 1);
                codes = codes.map(|mut c| {
                    match kind {
                        ProblemKind::FailedStart10 => c.failed_start_10 += 1,
                        ProblemKind::Disabled22 => c.disabled_22 += 1,
                        ProblemKind::FailedPostStart43 => c.failed_post_start_43 += 1,
                        ProblemKind::Other => c.other += 1,
                        ProblemKind::None => {}
                    }
                    c
                });
            }
        }
    }
    Snapshot::Observed { cameras: first.cameras.len() as u8, problem_cameras: problems,
        problem_codes: codes, relation: relation(&first.cameras), adb_interfaces }
}

fn ascii_eq(value: &[u16], expected: &str) -> bool {
    value.len() == expected.len() && value.iter().zip(expected.bytes()).all(|(&c,b)|
        u8::try_from(c).is_ok_and(|v| v.eq_ignore_ascii_case(&b)))
}
fn exact_sz(raw: &[u16], expected: &str) -> bool {
    raw.strip_suffix(&[0]).is_some_and(|s| ascii_eq(s, expected))
}
/// Strictly consume a whole REG_MULTI_SZ including its terminal empty item.
/// Return bit flags only; no string/identifier crosses this parser boundary.
fn matching_ids(raw: &[u16], expected: &[&str]) -> Option<u8> {
    let mut bits = 0;
    let mut rest = raw;
    if rest.len() < 2 || !rest.ends_with(&[0,0]) || expected.len() > 8 { return None; }
    loop {
        let end = rest.iter().position(|&v| v == 0)?;
        if end == 0 { return (rest.iter().all(|v| *v == 0)).then_some(bits); }
        for (index, value) in expected.iter().enumerate() {
            if ascii_eq(&rest[..end], value) { bits |= 1u8 << index; }
        }
        rest = &rest[end + 1..];
    }
}
fn classify_problem(has_problem: bool, code: u32) -> Option<ProblemKind> {
    if has_problem != (code != 0) { return None; }
    Some(match code {
        0 => ProblemKind::None,
        10 => ProblemKind::FailedStart10,
        22 => ProblemKind::Disabled22,
        43 => ProblemKind::FailedPostStart43,
        _ => ProblemKind::Other,
    })
}
fn usb_role(class: &[u16], service: &[u16]) -> Option<Role> {
    if !exact_sz(class, USB_CLASS) { return None; }
    if ["USBHUB", "USBHUB3"].iter().any(|v| exact_sz(service, v)) { Some(Role::Hub) }
    else if ["USBXHCI", "USBEHCI", "USBOHCI", "USBUHCI"].iter().any(|v| exact_sz(service, v)) { Some(Role::Controller) }
    else { None }
}

/// Cooperative guard checked between WinAPI calls only; cannot force-abort
/// a system call that has already entered the OS.
#[cfg(any(windows, test))]
fn within(deadline: Instant, cancel: &AtomicBool) -> bool {
    !cancel.load(Ordering::Acquire) && Instant::now() < deadline
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::{mem::size_of, ptr, time::Duration};
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_Registry_PropertyW, CM_Get_DevNode_Status, CM_Get_Parent,
        CM_DRP_CLASSGUID, CM_DRP_COMPATIBLEIDS, CM_DRP_HARDWAREID, CM_DRP_SERVICE,
        CR_SUCCESS, CR_NO_SUCH_VALUE, DN_HAS_PROBLEM,
        DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO, SP_DEVINFO_DATA,
        SetupDiGetClassDevsW, SetupDiEnumDeviceInfo, SetupDiDestroyDeviceInfoList,
    };
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NO_MORE_ITEMS};

    const MAX_PROPERTY_UNITS: usize = 4096;
    // Win32 REG_SZ / REG_MULTI_SZ values from WinNT.h.
    const REG_SZ: u32 = 1;
    const REG_MULTI_SZ: u32 = 7;
    const BUDGET: Duration = Duration::from_secs(5);
    struct DeviceList(HDEVINFO);
    impl Drop for DeviceList {
        fn drop(&mut self) { unsafe { SetupDiDestroyDeviceInfoList(self.0); } }
    }

    /// None = failed/unavailable/malformed. Some(None) = property absent.
    /// A fixed-size caller buffer avoids even trusting an OS-reported size
    /// for allocation; a too-large property is unknown, never truncated.
    fn read_prop(node: Alias, key: u32, kind: u32, deadline: Instant, cancel: &AtomicBool) -> Option<Option<Vec<u16>>> {
        if !within(deadline, cancel) { return None; }
        let mut buf = vec![0u16; MAX_PROPERTY_UNITS];
        let mut bytes = (buf.len() * size_of::<u16>()) as u32;
        let mut ty = 0u32;
        let code = unsafe { CM_Get_DevNode_Registry_PropertyW(node,key,&mut ty,buf.as_mut_ptr().cast(),&mut bytes,0) };
        if code == CR_NO_SUCH_VALUE { return Some(None); }
        if code != CR_SUCCESS || ty != kind || bytes < 2 || bytes % 2 != 0 || bytes as usize > buf.len()*2 { return None; }
        buf.truncate(bytes as usize/2);
        Some(Some(buf))
    }
    fn parent(node: Alias, deadline: Instant, cancel: &AtomicBool) -> Option<Alias> {
        if !within(deadline, cancel) { return None; }
        let mut out = 0;
        (unsafe { CM_Get_Parent(&mut out, node, 0) } == CR_SUCCESS).then_some(out)
    }
    fn role(node: Alias, deadline: Instant, cancel: &AtomicBool) -> Option<Role> {
        let class = read_prop(node,CM_DRP_CLASSGUID,REG_SZ,deadline,cancel).flatten()?;
        let service = read_prop(node,CM_DRP_SERVICE,REG_SZ,deadline,cancel).flatten()?;
        usb_role(&class,&service)
    }
    fn problem(node: Alias, deadline: Instant, cancel: &AtomicBool) -> Option<ProblemKind> {
        if !within(deadline, cancel) { return None; }
        let (mut flags,mut code) = (0,0);
        if unsafe { CM_Get_DevNode_Status(&mut flags,&mut code,node,0) } != CR_SUCCESS { return None; }
        classify_problem(flags & DN_HAS_PROBLEM != 0, code)
    }
    fn census(deadline: Instant, cancel: &AtomicBool) -> Option<Census> {
        if !within(deadline, cancel) { return None; }
        // SetupDi accepts a PnP enumerator name; this reads present USB
        // devnode metadata, not interfaces/handles to camera or phone I/O.
        let usb = [b'U' as u16,b'S' as u16,b'B' as u16,0];
        let list = unsafe { SetupDiGetClassDevsW(ptr::null(),usb.as_ptr(),ptr::null_mut(),DIGCF_ALLCLASSES|DIGCF_PRESENT) };
        if list == -1 { return None; } // HDEVINFO is isize / INVALID_HANDLE_VALUE
        let list = DeviceList(list);
        let mut cameras = Vec::new();
        let mut adb_interfaces = Some(Vec::new());
        let mut seen = Vec::new();
        // One sentinel call at MAX_DEVICES distinguishes exact full input
        // from truncation. Never use a partial census as a count.
        for index in 0..=MAX_DEVICES {
            if !within(deadline, cancel) { return None; }
            let mut info: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
            info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
            if unsafe { SetupDiEnumDeviceInfo(list.0,index as u32,&mut info) } == 0 {
                return (unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS && within(deadline, cancel))
                    .then_some(Census { cameras, adb_interfaces });
            }
            let node = info.DevInst;
            if index == MAX_DEVICES || node == 0 || seen.contains(&node) { return None; }
            seen.push(node);
            let ids = read_prop(node,CM_DRP_HARDWAREID,REG_MULTI_SZ,deadline,cancel).flatten()?;
            // Require one exact known camera function ID, not VID-only,
            // friendly names, interface suffixes or Kinect SDK slots.
            match matching_ids(&ids,&CAMERA_IDS)? {
                0 => {},
                1|2 => {
                    if cameras.len() == MAX_CAMERAS { return None; }
                    cameras.push(Camera { endpoint:node, problem:problem(node,deadline,cancel),
                        branch:trace(node,|v| parent(v,deadline,cancel),|v| role(v,deadline,cancel)) });
                },
                _ => return None,
            }
            if adb_interfaces.is_some() {
                // The exact advertised class/subclass/protocol is not a
                // binding to the selected phone/transport, nor proof of ADB.
                let compatible=match read_prop(node,CM_DRP_COMPATIBLEIDS,REG_MULTI_SZ,deadline,cancel) {
                    Some(Some(ids))=>matching_ids(&ids,&[ADB_COMPATIBLE]),
                    Some(None)=>Some(0),
                    None=>None,
                };
                match compatible {
                    Some(0)=>{},
                    Some(1)=>{if let Some(list)=&mut adb_interfaces {list.push(node);}},
                    _=>adb_interfaces=None,
                }
            }
        }
        None
    }
    pub(super) fn read(cancel: &AtomicBool) -> Snapshot {
        let deadline = Instant::now()+BUDGET;
        let Some(first)=census(deadline,cancel) else { return Snapshot::Unknown; };
        let Some(second)=census(deadline,cancel) else { return Snapshot::Unknown; };
        if !within(deadline,cancel) { return Snapshot::Unknown; }
        summarize(first,second)
    }
}

#[cfg(windows)]
pub(super) fn system_snapshot(cancel: &AtomicBool) -> Snapshot { system::read(cancel) }
#[cfg(not(windows))]
pub(super) fn system_snapshot(_cancel: &AtomicBool) -> Snapshot { Snapshot::Unknown }

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "Explicit local PnP metadata census; never in CI"]
    fn local_system_usb_snapshot_readonly() {
        let cancelled = AtomicBool::new(true);
        assert_eq!(system_snapshot(&cancelled),Snapshot::Unknown);
        let active = AtomicBool::new(false);
        let Snapshot::Observed { cameras, problem_cameras, problem_codes, relation, adb_interfaces } = system_snapshot(&active) else {
            panic!("PnP census unavailable or unstable; no USB topology verdict");
        };
        assert!(usize::from(cameras)<=MAX_CAMERAS);
        if let Some(count)=problem_cameras { assert!(count<=cameras); }
        if let Some(codes)=problem_codes {
            let sum=u16::from(codes.failed_start_10)+u16::from(codes.disabled_22)+u16::from(codes.failed_post_start_43)+u16::from(codes.other);
            assert_eq!(Some(sum),problem_cameras.map(u16::from));
        }
        if cameras<2 { assert_eq!(relation,Relation::Unknown); }
        println!("H6_USB_SYSTEM_READONLY camera_nodes={cameras} problem_nodes={problem_cameras:?} relation={relation:?} adb_compatible_nodes={adb_interfaces:?}");
    }
    fn branch(endpoint:Alias,path:&[(Alias,Role)]) -> Option<Branch> {
        trace(endpoint,|v| if v==endpoint { path.first().map(|n|n.0) }
            else { path.windows(2).find(|p|p[0].0==v).map(|p|p[1].0) },
            |v| path.iter().find(|p|p.0==v).map(|p|p.1))
    }
    fn camera(endpoint:Alias,path:&[(Alias,Role)]) -> Camera {
        Camera { endpoint,problem:Some(ProblemKind::None),branch:branch(endpoint,path) }
    }
    fn census(cameras:Vec<Camera>) -> Census { Census { cameras,adb_interfaces:Some(vec![100]) } }
    fn classified(a:Camera,b:Camera) -> Relation { relation(&[a,b]) }
    #[test]
    fn two_camera_function_paths_distinguish_hubs_and_controller() {
        use Role::*;
        let a=camera(10,&[(20,Hub),(30,Hub),(40,Controller)]);
        let b=camera(11,&[(20,Hub),(30,Hub),(40,Controller)]);
        assert_eq!(classified(a.clone(),b),Relation::SameNearestHub);
        let b=camera(11,&[(21,Hub),(30,Hub),(40,Controller)]);
        assert_eq!(classified(a.clone(),b),Relation::SharedUpstreamHub);
        let b=camera(11,&[(21,Hub),(31,Hub),(40,Controller)]);
        assert_eq!(classified(a.clone(),b),Relation::SharedController);
        let b=camera(11,&[(21,Hub),(31,Hub),(41,Controller)]);
        assert_eq!(classified(a,b),Relation::DifferentControllers);
    }
    #[test]
    fn incomplete_cycle_conflicting_ancestor_and_ambiguous_pairs_are_unknown() {
        use Role::*;
        let a=camera(10,&[(20,Hub),(30,Hub),(40,Controller)]);
        assert!(trace(10,|_|Some(10),|_|Some(Hub)).is_none());
        assert!(trace(10,|_|Some(0),|_|Some(Hub)).is_none());
        assert!(trace(0,|_|Some(10),|_|Some(Hub)).is_none());
        assert!(trace(10,|v|Some(v+1),|_|Some(Hub)).is_none());
        let mut deep:Vec<_>=(20..50).map(|id|(id,Hub)).collect();deep.push((50,Controller));
        assert!(branch(10,&deep).is_some());
        *deep.last_mut().unwrap()=(50,Hub);deep.push((51,Controller));
        assert!(branch(10,&deep).is_none());
        assert!(branch(10,&[(40,Controller)]).is_none());
        let no_role=trace(10,|_|Some(20),|_|None);
        assert!(no_role.is_none());
        let b=camera(11,&[(21,Hub),(30,Hub),(41,Controller)]);
        assert_eq!(classified(a.clone(),b),Relation::Unknown);
        assert_eq!(classified(a.clone(),a.clone()),Relation::Unknown);
        assert_eq!(classified(a.clone(),camera(11,&[(21,Hub)])),Relation::Unknown);
        assert_eq!(relation(&[a.clone(),camera(11,&[(21,Hub),(40,Controller)]),camera(12,&[(22,Hub),(40,Controller)])]),Relation::Unknown);
        assert_eq!(relation(&[a]),Relation::Unknown);
    }
    #[test]
    fn repeated_census_requires_stable_aliases_paths_and_status_and_masks_uncertain_adb() {
        use Role::*;
        let mut a=census(vec![camera(10,&[(20,Hub),(40,Controller)]),camera(11,&[(21,Hub),(40,Controller)])]);
        a.cameras[1].problem=Some(ProblemKind::FailedStart10);
        let mut b=a.clone(); b.cameras.reverse();
        let expected_codes=Some(ProblemCounts{failed_start_10:1,disabled_22:0,failed_post_start_43:0,other:0});
        assert_eq!(summarize(a.clone(),b.clone()),Snapshot::Observed{cameras:2,problem_cameras:Some(1),problem_codes:expected_codes,relation:Relation::SharedController,adb_interfaces:Some(1)});
        b.adb_interfaces=Some(vec![101]);
        assert_eq!(summarize(a.clone(),b.clone()),Snapshot::Observed{cameras:2,problem_cameras:Some(1),problem_codes:expected_codes,relation:Relation::SharedController,adb_interfaces:None});
        let mut flipped=a.clone();flipped.cameras[1].problem=Some(ProblemKind::Other);
        assert_eq!(summarize(a.clone(),flipped),Snapshot::Unknown);
        b.cameras[0].endpoint=12;
        assert_eq!(summarize(a.clone(),b),Snapshot::Unknown);
        let mut b=a.clone();b.cameras[0].problem=None;
        assert_eq!(summarize(a.clone(),b),Snapshot::Unknown);
        let mut b=a.clone(); b.cameras[0].branch=None;
        assert_eq!(summarize(a.clone(),b),Snapshot::Unknown);
        a.cameras[0].problem=None;
        assert!(matches!(summarize(a.clone(),a),Snapshot::Observed{problem_cameras:None,problem_codes:None,..}));
        let duplicate=census(vec![camera(10,&[(20,Hub),(40,Controller)]),camera(10,&[(21,Hub),(40,Controller)])]);
        assert_eq!(summarize(duplicate.clone(),duplicate),Snapshot::Unknown);
        let oversized=census((1..=9).map(|endpoint|Camera{endpoint,problem:None,branch:None}).collect());
        assert_eq!(summarize(oversized.clone(),oversized),Snapshot::Unknown);
    }
    fn sz(s:&str)->Vec<u16> { s.encode_utf16().chain([0]).collect() }
    fn multi(values:&[&str])->Vec<u16> { values.iter().flat_map(|v|sz(v)).chain([0]).collect() }
    #[test]
    fn exact_usb_metadata_allowlists_and_termination() {
        assert_eq!(matching_ids(&multi(&["usb\\vid_045e&pid_02ae", "USB\\VID_045E&PID_02AE&REV_0100"]),&CAMERA_IDS),Some(1));
        assert_eq!(matching_ids(&multi(&["USB\\VID_045E&PID_02AE&MI_00", "USB\\VID_045E&PID_02AD"]),&CAMERA_IDS),Some(0));
        assert_eq!(matching_ids(&multi(&[CAMERA_IDS[0],CAMERA_IDS[1]]),&CAMERA_IDS),Some(3));
        assert_eq!(matching_ids(&sz(CAMERA_IDS[0]),&CAMERA_IDS),None);
        let mut bad=multi(&[CAMERA_IDS[0]]);bad.extend(multi(&[CAMERA_IDS[1]]));
        assert_eq!(matching_ids(&bad,&CAMERA_IDS),None);
        assert_eq!(matching_ids(&multi(&["USB\\Class_ff&SubClass_42&Prot_01"]),&[ADB_COMPATIBLE]),Some(1));
        assert_eq!(matching_ids(&multi(&["USB\\Class_ff&SubClass_42"]),&[ADB_COMPATIBLE]),Some(0));
        assert!(matches!(usb_role(&sz(USB_CLASS),&sz("USBHub3")),Some(Role::Hub)));
        assert!(matches!(usb_role(&sz(USB_CLASS),&sz("USBXHCI")),Some(Role::Controller)));
        assert!(usb_role(&sz("{unknown}"),&sz("USBHUB3")).is_none());
        assert!(usb_role(&sz(USB_CLASS),&sz("usbccgp")).is_none());
    }
    #[test]
    fn cooperative_cancel_and_deadline_stop_between_calls() {
        let now = Instant::now();
        let cancel = AtomicBool::new(false);
        assert!(within(now + std::time::Duration::from_secs(5), &cancel));
        assert!(!within(now, &cancel));
        cancel.store(true, Ordering::Release);
        assert!(!within(now + std::time::Duration::from_secs(5), &cancel));
    }
    #[test]
    fn classify_problem_requires_consistent_flag_and_code_and_tallies_all_buckets() {
        use Role::*;
        assert_eq!(classify_problem(false, 0), Some(ProblemKind::None));
        assert_eq!(classify_problem(true, 10), Some(ProblemKind::FailedStart10));
        assert_eq!(classify_problem(true, 22), Some(ProblemKind::Disabled22));
        assert_eq!(classify_problem(true, 43), Some(ProblemKind::FailedPostStart43));
        assert_eq!(classify_problem(true, 28), Some(ProblemKind::Other));
        // Inconsistent DN_HAS_PROBLEM vs code must fail closed to None.
        assert_eq!(classify_problem(true, 0), None);
        assert_eq!(classify_problem(false, 10), None);
        assert_eq!(classify_problem(false, 22), None);
        assert_eq!(classify_problem(false, 43), None);
        assert_eq!(classify_problem(false, 28), None);
        let mut c = census(vec![
            camera(10, &[(20, Hub), (40, Controller)]),
            camera(11, &[(21, Hub), (40, Controller)]),
            camera(12, &[(22, Hub), (40, Controller)]),
            camera(13, &[(23, Hub), (40, Controller)]),
        ]);
        c.cameras[0].problem = Some(ProblemKind::FailedStart10);
        c.cameras[1].problem = Some(ProblemKind::Disabled22);
        c.cameras[2].problem = Some(ProblemKind::FailedPostStart43);
        c.cameras[3].problem = Some(ProblemKind::Other);
        assert_eq!(summarize(c.clone(), c.clone()), Snapshot::Observed {
            cameras: 4,
            problem_cameras: Some(4),
            problem_codes: Some(ProblemCounts { failed_start_10: 1, disabled_22: 1, failed_post_start_43: 1, other: 1 }),
            relation: Relation::Unknown,
            adb_interfaces: Some(1),
        });
        let mut flipped = c.clone();
        flipped.cameras[1].problem = Some(ProblemKind::FailedPostStart43);
        assert_eq!(summarize(c.clone(), flipped), Snapshot::Unknown);
        // One unknown camera masks both problem_cameras and problem_codes.
        c.cameras[3].problem = None;
        assert_eq!(summarize(c.clone(), c), Snapshot::Observed {
            cameras: 4, problem_cameras: None, problem_codes: None,
            relation: Relation::Unknown, adb_interfaces: Some(1),
        });
    }
}
