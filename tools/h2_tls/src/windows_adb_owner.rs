//! Windows authority for the already selected local ADB server. No discovery,
//! process control, network connection or trust in a serial/USB identity here.
//! Standalone checks: rustc --edition 2021 --test windows_adb_owner.rs
#![cfg(windows)]

use std::{
    cell::Cell,
    ffi::c_void,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

const ADB_PORT: u16 = 5037;
const LISTEN: u32 = 2;
const ESTABLISHED: u32 = 5;
const LOCAL: u32 = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());

#[link(name = "iphlpapi")]
extern "system" {
    fn GetExtendedTcpTable(
        table: *mut c_void,
        bytes: *mut u32,
        sort: i32,
        family: u32,
        class: i32,
        reserved: u32,
    ) -> u32;
}

#[repr(C)]
#[derive(Default)]
struct FileTime {
    low: u32,
    high: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> RawHandle;
    fn QueryFullProcessImageNameW(
        process: RawHandle,
        flags: u32,
        path: *mut u16,
        len: *mut u32,
    ) -> i32;
    fn GetProcessTimes(
        process: RawHandle,
        created: *mut FileTime,
        exited: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> i32;
    fn WaitForSingleObject(handle: RawHandle, millis: u32) -> u32;
}

// MIB_TCPTABLE_OWNER_PID: one DWORD count, then six DWORDs per IPv4
// MIB_TCPROW_OWNER_PID. All fields have DWORD alignment on Windows.
// Keep the snapshot private and ephemeral. Never log the table or query
// processes for unrelated rows.
fn snapshot() -> Option<Vec<u32>> {
    const AF_INET: u32 = 2;
    const TCP_TABLE_OWNER_PID_ALL: i32 = 5;
    const INSUFFICIENT_BUFFER: u32 = 122;
    const MAX_BYTES: u32 = 8 * 1024 * 1024;
    let mut table = vec![0u32; 4096];
    for _ in 0..3 {
        let capacity = (table.len() * 4) as u32;
        let mut size = capacity;
        // SAFETY: aligned, initialized DWORD buffer with exactly capacity writable bytes.
        let result = unsafe {
            GetExtendedTcpTable(
                table.as_mut_ptr().cast(),
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        match result {
            0 if size <= capacity && size.is_multiple_of(4) => {
                table.truncate((size / 4) as usize);
                return Some(table);
            }
            INSUFFICIENT_BUFFER if size > capacity && size <= MAX_BYTES => {
                table.resize(size.div_ceil(4) as usize, 0);
            }
            _ => return None,
        }
    }
    None
}

// Require one exact listener and, if supplied, one unambiguous reversed
// server-side connection. The listener's remote fields are undefined.
fn owner_pid(table: &[u32], server: u16, client: Option<u16>) -> Option<u32> {
    let (&count, words) = table.split_first()?;
    let rows = words.get(..(count as usize).checked_mul(6)?)?;
    let mut listener = None;
    let mut accepted = None;
    for &[state, local, port, remote, peer, pid] in rows.as_chunks::<6>().0 {
        if u16::from_be(port as u16) != server {
            continue;
        }
        if state == LISTEN {
            if local != LOCAL || pid == 0 || listener.is_some() {
                return None;
            }
            listener = Some(pid);
        } else if local == LOCAL && remote == LOCAL && client == Some(u16::from_be(peer as u16)) {
            if state != ESTABLISHED || accepted.is_some() {
                return None;
            }
            accepted = Some(pid);
        }
    }
    let pid = listener?;
    (client.is_none() || accepted == Some(pid)).then_some(pid)
}

fn creation(handle: &OwnedHandle) -> Option<u64> {
    let [mut start, mut end, mut kernel, mut user]: [FileTime; 4] = Default::default();
    // SAFETY: the handle is held throughout the call and outputs are distinct FILETIMEs.
    let ok = unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut start,
            &mut end,
            &mut kernel,
            &mut user,
        )
    };
    let value = (u64::from(start.high) << 32) | u64::from(start.low);
    (ok != 0 && value != 0).then_some(value)
}

fn image_matches(handle: &OwnedHandle, expected: &Path) -> bool {
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    // SAFETY: len is a capacity in UTF-16 units. Win32 excludes the trailing NUL on success.
    let ok = unsafe {
        QueryFullProcessImageNameW(handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut len)
    };
    ok != 0
        && len > 0
        && (len as usize) < path.len()
        && expected
            .as_os_str()
            .encode_wide()
            .eq(path[..len as usize].iter().copied())
}

fn selected_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let mut parts = path.components();
    matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && parts.next() == Some(Component::RootDir)
        && parts.all(|part| matches!(part, Component::Normal(_)))
        && path.file_name().is_some_and(|name| name == "adb.exe")
}

/// Hold this instance from before USB selection until handoff. Epochs are
/// process-local, never persisted or derived from PID / creation time alone.
/// A failed check permanently revokes this instance. USB reselection needs a
/// separate owner generation even when this process has not changed.
pub struct DaemonOwner {
    handle: OwnedHandle,
    pid: u32,
    created: u64,
    port: u16,
    epoch: u64,
    revoked: Cell<bool>,
}

impl DaemonOwner {
    /// Caller supplies the trusted absolute Win32 path of its selected adb.exe.
    /// Exact image path equality is not a signature or file-integrity check.
    pub fn acquire(expected: &Path) -> Option<Self> {
        if !selected_path(expected) {
            return None;
        }
        Self::capture(expected, ADB_PORT)
    }

    fn capture(expected: &Path, port: u16) -> Option<Self> {
        const QUERY_LIMITED: u32 = 0x1000;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        static NEXT: AtomicU64 = AtomicU64::new(1);

        let pid = owner_pid(&snapshot()?, port, None)?;
        // SAFETY: one non-inheritable handle to the unique listener PID.
        let raw = unsafe { OpenProcess(QUERY_LIMITED | SYNCHRONIZE, 0, pid) };
        if raw.is_null() {
            return None;
        }
        // SAFETY: OpenProcess returned a new non-null handle, transferred once.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        if !image_matches(&handle, expected) {
            return None;
        }
        let created = creation(&handle)?;
        let epoch = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok()?;
        let owner = Self {
            handle,
            pid,
            created,
            port,
            epoch,
            revoked: Cell::new(false),
        };
        owner.verify(None)?;
        Some(owner)
    }

    fn alive(&self) -> bool {
        const WAIT_TIMEOUT: u32 = 258;
        // SAFETY: owned process handle has SYNCHRONIZE. No blocking wait.
        creation(&self.handle) == Some(self.created)
            && unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } == WAIT_TIMEOUT
    }

    /// Once the exact owned socket has been attested, a read through its
    /// lifetime can finish after FIN. Process death or observed revocation is
    /// still terminal; do not re-associate a replacement socket here.
    pub fn liveness_epoch(&self) -> Option<u64> {
        if self.revoked.get() || !self.alive() {
            self.revoked.set(true);
            return None;
        }
        Some(self.epoch)
    }

    /// Check a newly connected socket before sending anything. A closed peer
    /// (including buffered data after FIN) is not evidence of ESTABLISHED.
    /// Do not cache a positive result by numeric handle or endpoint tuple.
    pub fn verify(&self, stream: Option<&TcpStream>) -> Option<u64> {
        if self.revoked.replace(true) || !self.alive() {
            return None;
        }
        let client = match stream {
            None => None,
            Some(s) => {
                let SocketAddr::V4(local) = s.local_addr().ok()? else {
                    return None;
                };
                if *local.ip() != Ipv4Addr::LOCALHOST
                    || local.port() == 0
                    || local.port() == self.port
                    || s.peer_addr().ok()? != SocketAddr::from((Ipv4Addr::LOCALHOST, self.port))
                {
                    return None;
                }
                Some(local.port())
            }
        };
        if owner_pid(&snapshot()?, self.port, client)? != self.pid || !self.alive() {
            return None;
        }
        self.revoked.set(false);
        Some(self.epoch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env,
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        time::Duration,
    };

    const SERVER: u16 = 40737;
    const CLIENT: u16 = 51642;
    const PID: u32 = 777;

    fn row(state: u32, local: u16, remote: u16, pid: u32) -> [u32; 6] {
        [
            state,
            LOCAL,
            local.to_be().into(),
            LOCAL,
            remote.to_be().into(),
            pid,
        ]
    }
    fn table(rows: &[[u32; 6]]) -> Vec<u32> {
        let mut words = vec![rows.len() as u32];
        words.extend_from_slice(rows.as_flattened());
        words
    }

    #[test]
    fn exact_listener_and_reversed_server_tuple() {
        let mut listener = row(LISTEN, SERVER, 0, PID);
        listener[3] = 0xabababab;
        listener[4] = 0xcdcdcdcd;
        let server = row(ESTABLISHED, SERVER, CLIENT, PID);
        let client = row(ESTABLISHED, CLIENT, SERVER, PID + 1);
        let unrelated = row(ESTABLISHED, SERVER, CLIENT + 1, PID + 2);
        let rows = table(&[client, listener, unrelated, server]);
        assert_eq!(owner_pid(&rows, SERVER, None), Some(PID));
        assert_eq!(owner_pid(&rows, SERVER, Some(CLIENT)), Some(PID));
        assert_eq!(
            owner_pid(&table(&[listener, client]), SERVER, Some(CLIENT)),
            None
        );
        assert_eq!(owner_pid(&rows, SERVER, Some(CLIENT + 1)), None);
        assert_eq!(owner_pid(&rows, SERVER.swap_bytes(), Some(CLIENT)), None);
    }

    #[test]
    fn ambiguous_or_missing_listener_and_malformed_table_fail() {
        let listener = row(LISTEN, SERVER, 0, PID);
        let mut wildcard = listener;
        wildcard[1] = 0;
        let mut other = listener;
        other[1] = LOCAL + 1;
        for data in [
            vec![],
            vec![0],
            vec![u32::MAX],
            vec![1, 0, 0, 0, 0, 0],
            table(&[listener, listener]),
            table(&[wildcard]),
            table(&[other]),
            table(&[listener, wildcard]),
            table(&[listener, row(LISTEN, SERVER, 0, PID + 1)]),
            table(&[row(LISTEN, SERVER, 0, 0)]),
            table(&[row(ESTABLISHED, SERVER, CLIENT, PID)]),
        ] {
            assert_eq!(owner_pid(&data, SERVER, None), None);
        }
    }

    #[test]
    fn reject_fin_wrong_pid_address_and_duplicate_accepted_rows() {
        let listener = row(LISTEN, SERVER, 0, PID);
        let ok = row(ESTABLISHED, SERVER, CLIENT, PID);
        let mut wrong_local = ok;
        wrong_local[1] = 0;
        let mut wrong_remote = ok;
        wrong_remote[3] = LOCAL + 1;
        for bad in [
            wrong_local,
            wrong_remote,
            row(6, SERVER, CLIENT, PID),
            row(8, SERVER, CLIENT, PID),
            row(ESTABLISHED, SERVER, CLIENT, PID + 1),
            row(ESTABLISHED, SERVER, CLIENT + 1, PID),
        ] {
            assert_eq!(
                owner_pid(&table(&[listener, bad]), SERVER, Some(CLIENT)),
                None
            );
        }
        for duplicate in [
            ok,
            row(6, SERVER, CLIENT, PID),
            row(ESTABLISHED, SERVER, CLIENT, PID + 1),
        ] {
            assert_eq!(
                owner_pid(&table(&[listener, ok, duplicate]), SERVER, Some(CLIENT)),
                None
            );
        }
    }

    #[test]
    fn require_full_selected_executable_path() {
        assert!(selected_path(Path::new(r"C:\demo\adb.exe")));
        for bad in [
            r"adb.exe",
            r"C:adb.exe",
            r"\demo\adb.exe",
            r"\\example\test\adb.exe",
            r"C:\demo\other.exe",
            r"C:\demo\..\adb.exe",
            r"C:\demo\adb.exe:stream",
        ] {
            assert!(!selected_path(Path::new(bad)));
        }
    }

    fn listen() -> (TcpListener, u16) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_ne!(port, ADB_PORT);
        (listener, port)
    }

    #[test]
    fn real_ephemeral_stream_and_sticky_revocation() {
        let (listener, port) = listen();
        let exe = env::current_exe().unwrap();
        assert!(DaemonOwner::capture(&exe.with_file_name("other.exe"), port).is_none());
        let owner = DaemonOwner::capture(&exe, port).unwrap();
        let epoch = owner.verify(None).unwrap();
        assert_ne!(epoch, 0);
        let client =
            TcpStream::connect_timeout(&listener.local_addr().unwrap(), Duration::from_secs(2))
                .unwrap();
        let (accepted, _) = listener.accept().unwrap();
        assert_eq!(owner.verify(Some(&client)), Some(epoch));
        assert_eq!(owner.verify(Some(&accepted)), None);
        assert_eq!(owner.verify(Some(&client)), None);

        let renewed = DaemonOwner::capture(&exe, port).unwrap();
        assert_ne!(renewed.verify(Some(&client)).unwrap(), epoch);
        drop(accepted);
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert_eq!((&client).read(&mut [0]).unwrap(), 0);
        // Previously attested owned socket may finish buffered response/EOF
        // while the same held daemon remains alive; no tuple reacquisition.
        assert!(renewed.liveness_epoch().is_some());
        assert_eq!(renewed.verify(Some(&client)), None);
        assert_eq!(renewed.liveness_epoch(), None);
        assert_eq!(renewed.verify(None), None);
    }

    #[test]
    fn changed_creation_identity_or_missing_listener_revokes_live_process() {
        let (listener, port) = listen();
        let exe = env::current_exe().unwrap();
        let mut stale = DaemonOwner::capture(&exe, port).unwrap();
        stale.created ^= 1;
        assert_eq!(stale.verify(None), None);
        stale.created ^= 1;
        assert_eq!(stale.verify(None), None);
        let owner = DaemonOwner::capture(&exe, port).unwrap();
        drop(listener);
        assert!(owner.alive());
        assert_eq!(owner.verify(None), None);
    }

    #[test]
    fn held_process_handle_detects_child_exit() {
        // Only this test executable is used as the synthetic listener. The
        // ephemeral port crosses a private pipe, never the test log.
        const CHILD: &str = "VRFUSION_OWNER_FIXTURE_CHILD";
        if env::var_os(CHILD).is_some() {
            let (listener, port) = listen();
            println!("\nREADY {port}");
            std::io::stdout().flush().unwrap();
            // The parent signals only after connecting. No blocking accept if
            // the parent exits early, and no application data on the socket.
            std::io::stdin().read_exact(&mut [0]).unwrap();
            listener.set_nonblocking(true).unwrap();
            let (_accepted, _) = listener.accept().unwrap();
            println!("ACCEPTED");
            std::io::stdout().flush().unwrap();
            let mut end = [0];
            let _ = std::io::stdin().read(&mut end);
            return;
        }
        let exe = env::current_exe().unwrap();
        // The standalone and integrated Cargo test harnesses have different
        // qualified names; use the actual module path minus the crate prefix.
        let test_name = format!(
            "{}::held_process_handle_detects_child_exit",
            module_path!().split_once("::").unwrap().1
        );
        let mut child = Command::new(&exe)
            .args(["--exact", &test_name, "--nocapture"])
            .env(CHILD, "1")
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let port = stdout
            .by_ref()
            .lines()
            .map_while(Result::ok)
            .find_map(|line| line.strip_prefix("READY ")?.parse::<u16>().ok())
            .unwrap();
        assert_ne!(port, ADB_PORT);
        let owner = DaemonOwner::capture(&exe, port).unwrap();
        assert!(owner.pid == child.id());
        let epoch = owner.verify(None).unwrap();
        let stream = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            Duration::from_secs(2),
        )
        .unwrap();
        child.stdin.as_mut().unwrap().write_all(b"+").unwrap();
        let mut ack = String::new();
        stdout.read_line(&mut ack).unwrap();
        assert_eq!(ack.trim(), "ACCEPTED");
        assert_eq!(owner.verify(Some(&stream)), Some(epoch));
        // wait() closes the child's stdin, allowing a normal exit.
        assert!(child.wait().unwrap().success());
        assert!(!owner.alive());
        assert!(owner.verify(None).is_none());
    }
}
