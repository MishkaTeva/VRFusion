//! Standalone offline tests. All catalogs live in private throwaway directories.
#[path = "../src/profile_identity.rs"]
mod profile_identity;
#[path = "../src/profile_store.rs"]
mod profile_store;
use profile_store::*;
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "vrfusion-store-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn load(&self) -> Snapshot {
        Snapshot::load(&self.0).unwrap()
    }
    fn read(&self) -> Vec<u8> {
        fs::read(self.0.join(NAME)).unwrap()
    }
    fn put(&self, b: &[u8]) {
        fs::write(self.0.join(NAME), b).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        for name in [NAME, "vrfusion_profiles.lock", "vrfusion_profiles.new"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}
const ID: &str = "00000000-0000-4000-8000-000000000001";
const LOW: Optics = Optics {
    ipd_mm_x10: 500,
    neck_cm_x10: 0,
    scale_x100: 50,
    y: -400,
    divider: 0,
    ipd_shift: -100,
    hud_x100: 50,
    flip: false,
    roll: false,
};
const HIGH: Optics = Optics {
    ipd_mm_x10: 800,
    neck_cm_x10: 150,
    scale_x100: 150,
    y: 400,
    divider: 200,
    ipd_shift: 100,
    hud_x100: 160,
    flip: true,
    roll: true,
};
fn pair(slug: &str) -> Pair {
    Pair::new(ID, slug).unwrap()
}
fn sel(slug: &str) -> Selection {
    Selection::new(pair(slug), 1).unwrap()
}
fn save(s: &Snapshot, key: &Selection, value: Optics, intent: Intent) -> Snapshot {
    s.prepare_save(key, value, intent)
        .unwrap()
        .commit(&Mutex::new(Some(key.clone())))
        .unwrap()
}

#[test]
fn exact_ids_and_bounded_fixed_point() {
    for slug in ["", "a b", "a.b", "a/b", "a\\b", "профиль", &"a".repeat(33)] {
        assert!(Pair::new(ID, slug).is_err())
    }
    assert!(Pair::new(ID, &"Z".repeat(32)).is_ok());
    for id in [
        ID.replace("-4", "-1"),
        ID.replace("-8", "-7"),
        ID.replace("0", "A"),
        format!("{ID} "),
    ] {
        assert!(Pair::new(&id, "A").is_err())
    }
    assert!(Selection::new(pair("a"), 0).is_err());
    let d = Temp::new();
    for bad in [
        Optics {
            ipd_mm_x10: 499,
            ..LOW
        },
        Optics {
            neck_cm_x10: 151,
            ..HIGH
        },
        Optics {
            scale_x100: 49,
            ..LOW
        },
        Optics { y: 401, ..LOW },
        Optics { divider: -1, ..LOW },
        Optics {
            ipd_shift: 101,
            ..LOW
        },
        Optics {
            hud_x100: 161,
            ..LOW
        },
    ] {
        assert!(matches!(
            d.load().prepare_save(&sel("a"), bad, Intent::Create),
            Err(Error::Invalid)
        ));
    }
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 0);
}

#[test]
fn create_overwrite_import_and_rollback_are_explicit_and_pair_local() {
    let d = Temp::new();
    let a = sel("A");
    let b = sel("a");
    let s = save(&d.load(), &a, LOW, Intent::Create);
    assert!(s.prepare_save(&a, HIGH, Intent::Create).is_err());
    assert!(s.prepare_save(&b, HIGH, Intent::Overwrite).is_err());
    assert!(s.prepare_rollback(&b).is_err());
    let s = save(&s, &b, HIGH, Intent::Create);
    let p = s.prepare_import(&a, &pair("a"), Intent::Overwrite).unwrap();
    assert!(p.preview().unwrap() == HIGH && p.selection() == &a);
    assert!(d.load().selected(&a).unwrap() == LOW);
    let s = p.commit(&Mutex::new(Some(a.clone()))).unwrap();
    assert_eq!(s.generation(), 3);
    assert!(s.selected(&a).unwrap() == HIGH && s.prepare_rollback(&b).is_err());
    s.prepare_rollback(&a)
        .unwrap()
        .commit(&Mutex::new(Some(a.clone())))
        .unwrap();
    assert!(d.load().selected(&a).unwrap() == LOW && d.load().selected(&b).unwrap() == HIGH);
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
}

#[test]
fn bounded_and_deterministic() {
    let d = Temp::new();
    let e = Temp::new();
    for (root, rev) in [(&d, false), (&e, true)] {
        let mut s = root.load();
        for i in 0..8 {
            let k = sel(&format!("{:032}", if rev { 7 - i } else { i }));
            s = save(&s, &k, LOW, Intent::Create);
            s = save(&s, &k, HIGH, Intent::Overwrite);
        }
        assert!(matches!(
            s.prepare_save(&sel("ninth"), LOW, Intent::Create),
            Err(Error::Full)
        ));
    }
    assert_eq!(d.read().len(), 837);
    assert!(d.read() == e.read());
}

// Recompute a valid envelope to exercise schema checks independently of CRC.
fn seal(b: &mut [u8]) {
    let n = b.len() - 4;
    let mut crc = u32::MAX;
    for byte in &b[..n] {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    b[n..].copy_from_slice(&(!crc).to_le_bytes());
}
#[test]
fn invalid_documents_never_replaced_even_by_queued_writer() {
    let d = Temp::new();
    let k = sel("a");
    let s = save(&d.load(), &k, LOW, Intent::Create);
    let original = d.read();
    let mut bad = vec![
        vec![],
        vec![0; 838],
        original[..original.len() - 1].to_vec(),
    ];
    let mut damaged = original.clone();
    damaged[55] ^= 1;
    bad.push(damaged);
    for (index, value) in [
        (4, 2),
        (4, 0),
        (16, 9),
        (17, b'X'),
        (54, b'.'),
        (69, 2),
        (71, 2),
        (56, 255),
    ] {
        let mut b = original.clone();
        b[index] = value;
        seal(&mut b);
        bad.push(b);
    }
    let mut extra = original.clone();
    extra.push(0);
    seal(&mut extra);
    bad.push(extra);
    let mut duplicate = original.clone();
    duplicate.splice(17..17, original[17..original.len() - 4].iter().copied());
    duplicate[16] = 2;
    seal(&mut duplicate);
    bad.push(duplicate);
    for b in bad {
        d.put(&b);
        assert!(Snapshot::load(&d.0).is_err());
        assert!(s
            .prepare_save(&k, HIGH, Intent::Overwrite)
            .unwrap()
            .commit(&Mutex::new(Some(k.clone())))
            .is_err());
        assert!(d.read() == b);
    }
    let mut max = original;
    max[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
    seal(&mut max);
    d.put(&max);
    assert!(matches!(
        d.load().prepare_save(&k, HIGH, Intent::Overwrite),
        Err(Error::Exhausted)
    ));
    assert!(d.read() == max);
}

#[test]
fn same_generation_source_or_target_drift_invalidates_import() {
    let d = Temp::new();
    let a = sel("A");
    let b = sel("B");
    let s = save(&d.load(), &a, LOW, Intent::Create);
    let s = save(&s, &b, HIGH, Intent::Create);
    let bytes = d.read();
    // Flip only a boolean so both versions remain valid after resealing.
    for offset in [69, 124] {
        let mut changed = bytes.clone();
        changed[offset] ^= 1;
        seal(&mut changed);
        d.put(&changed);
        assert_eq!(d.load().generation(), s.generation());
        let p = s.prepare_import(&a, &pair("B"), Intent::Overwrite).unwrap();
        assert!(matches!(
            p.commit(&Mutex::new(Some(a.clone()))),
            Err(Error::Stale)
        ));
        assert!(d.read() == changed);
    }
}

#[test]
fn stale_epoch_revoke_mid_write_and_io_failure_keep_old_catalog() {
    let d = Temp::new();
    let k = sel("A");
    let s = save(&d.load(), &k, LOW, Intent::Create);
    let bytes = d.read();
    let make = || s.prepare_save(&k, HIGH, Intent::Overwrite).unwrap();
    for wrong in [
        None,
        Some(sel("B")),
        Some(Selection::new(pair("A"), 2).unwrap()),
    ] {
        assert!(matches!(
            make().commit(&Mutex::new(wrong)),
            Err(Error::Stale)
        ));
    }
    let current = Mutex::new(Some(k.clone()));
    let fail = make().simulate_write(&current, |f, b| {
        f.write_all(&b[..5])?;
        Err(io::ErrorKind::Other.into())
    });
    assert!(matches!(fail, Err(Error::Io)));
    let canceled = make().simulate_write(&current, |f, b| {
        f.write_all(b)?;
        *current.lock().unwrap() = None;
        Ok(())
    });
    assert!(matches!(canceled, Err(Error::Stale)));
    assert!(bytes == d.read());
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
}

#[test]
fn successful_but_inexact_stage_cannot_replace_last_known_good() {
    let d=Temp::new();
    let key=sel("A");
    let snapshot=save(&d.load(),&key,LOW,Intent::Create);
    let bytes=d.read();
    let current=Mutex::new(Some(key.clone()));
    for mode in 0..3 {
        let pending=snapshot.prepare_save(&key,HIGH,Intent::Overwrite).unwrap();
        let result=pending.simulate_write(&current,|file,expected|{
            match mode {
                0=>file.write_all(&expected[..expected.len()-1])?,
                1=>{let mut altered=expected.to_vec();altered[8]^=1;file.write_all(&altered)?;},
                _=>{file.write_all(expected)?;file.write_all(&[0])?;},
            }
            file.sync_all()
        });
        assert!(matches!(result,Err(Error::Io)));
        assert_eq!(d.read(),bytes);
        assert!(d.load().selected(&key).unwrap()==LOW);
        assert_eq!(fs::read_dir(&d.0).unwrap().count(),1);
    }
    let final_snapshot=save(&d.load(),&key,HIGH,Intent::Overwrite);
    assert!(final_snapshot.selected(&key).unwrap()==HIGH);
    assert!(final_snapshot.prepare_rollback(&key).unwrap().preview().unwrap()==LOW);
}

#[test]
fn stale_lock_or_orphan_is_preserved() {
    let d = Temp::new();
    let k = sel("A");
    let s = d.load();
    for name in ["vrfusion_profiles.lock", "vrfusion_profiles.new"] {
        let path = d.0.join(name);
        fs::write(&path, b"foreign").unwrap();
        let p = s.prepare_save(&k, HIGH, Intent::Create).unwrap();
        assert!(matches!(
            p.commit(&Mutex::new(Some(k.clone()))),
            Err(Error::Busy)
        ));
        assert!(fs::read(&path).unwrap() == b"foreign");
        assert!(!d.0.join(NAME).exists());
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn only_one_writer_can_publish_from_same_snapshot() {
    let d = Temp::new();
    let s = d.load();
    let k = sel("A");
    let current = Mutex::new(Some(k.clone()));
    let barrier = std::sync::Barrier::new(2);
    let run = |value| {
        let p = s.prepare_save(&k, value, Intent::Create).unwrap();
        barrier.wait();
        p.commit(&current)
    };
    std::thread::scope(|scope| {
        let other = scope.spawn(|| run(HIGH));
        let first = run(LOW);
        let second = other.join().unwrap();
        assert!(matches!(
            (first, second),
            (Ok(_), Err(Error::Busy | Error::Stale)) | (Err(Error::Busy | Error::Stale), Ok(_))
        ));
    });
    assert_eq!(d.load().generation(), 1);
}

#[test]
fn reselect_same_pair_during_stage_invalidates_pending_write() {
    let d = Temp::new();
    let a = sel("A");
    let s = save(&d.load(), &a, LOW, Intent::Create);
    let bytes = d.read();
    let current = Mutex::new(Some(a.clone()));
    let p = s.prepare_save(&a, HIGH, Intent::Overwrite).unwrap();
    let result = p.simulate_write(&current, |f, b| {
        f.write_all(b)?;
        *current.lock().unwrap() = Some(Selection::new(pair("B"), 2).unwrap());
        *current.lock().unwrap() = Some(Selection::new(pair("A"), 3).unwrap());
        Ok(())
    });
    assert!(matches!(result, Err(Error::Stale)));
    assert!(d.read() == bytes);
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
}

#[cfg(any(unix, windows))]
#[test]
#[cfg_attr(windows, ignore = "requires Windows symlink creation rights")]
fn linked_catalog_and_root_are_rejected() {
    #[cfg(unix)]
    use std::os::unix::fs::{symlink as link_dir, symlink as link_file};
    #[cfg(windows)]
    use std::os::windows::fs::{symlink_dir as link_dir, symlink_file as link_file};
    let source = Temp::new();
    let sandbox = Temp::new();
    let key = sel("A");
    save(&source.load(), &key, LOW, Intent::Create);
    let original = source.read();
    let pending = sandbox
        .load()
        .prepare_save(&key, HIGH, Intent::Create)
        .unwrap();
    let catalog = sandbox.0.join(NAME);
    link_file(source.0.join(NAME), &catalog)
        .expect("symlink fixture requires link creation rights");
    let rejected = matches!(Snapshot::load(&sandbox.0), Err(Error::Invalid));
    let blocked = pending.commit(&Mutex::new(Some(key))).is_err();
    fs::remove_file(catalog).unwrap();
    assert!(rejected && blocked);
    let alias = sandbox.0.join("alias");
    link_dir(&source.0, &alias).unwrap();
    let rejected = matches!(Snapshot::load(&alias), Err(Error::Invalid));
    #[cfg(windows)]
    fs::remove_dir(alias).unwrap();
    #[cfg(unix)]
    fs::remove_file(alias).unwrap();
    assert!(rejected);
    assert!(source.read() == original);
    eprintln!("PASS linked catalog and root denied");
}

#[test]
fn captured_deadline_blocks_expired_and_inflight_commits() {
    use std::time::{Duration, Instant};
    let d = Temp::new();
    let a = sel("A");
    let s = save(&d.load(), &a, LOW, Intent::Create);
    let bytes = d.read();
    let current = Mutex::new(Some(a.clone()));
    let make = || s.prepare_save(&a, HIGH, Intent::Overwrite).unwrap();
    let start = Instant::now();
    assert!(matches!(
        make().commit_with_deadline(&current, start),
        Err(Error::Stale)
    ));
    let deadline = start + Duration::from_secs(3);
    let calls = std::cell::Cell::new(0);
    let result = make().commit_until(&current, deadline, || {
        let n = calls.get();
        calls.set(n + 1);
        assert!(d.0.join("vrfusion_profiles.lock").exists());
        assert_eq!(d.0.join("vrfusion_profiles.new").exists(), n == 1);
        assert!(current.try_lock().is_err());
        if n == 0 {
            start
        } else {
            deadline
        }
    });
    assert_eq!(calls.get(), 2);
    assert!(matches!(result, Err(Error::Stale)));
    assert!(d.read() == bytes);
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
    assert!(make()
        .commit_with_deadline(&current, Instant::now() + Duration::from_secs(60))
        .is_ok());
}

#[test]
fn import_catalog_choices_are_opaque_distinct_and_snapshot_bound() {
    let t = Temp::new();
    let a = Selection::new(Pair::new(ID, "same").unwrap(), 1).unwrap();
    let b = Selection::new(
        Pair::new("00000000-0000-4000-8000-000000000002", "same").unwrap(),
        1,
    )
    .unwrap();
    let dest = sel("dest");
    let snap = save(&t.load(), &a, LOW, Intent::Create);
    let snap = save(&snap, &b, HIGH, Intent::Create);
    let snap = save(&snap, &dest, HIGH, Intent::Create);
    let choices = snap.import_sources(&dest);
    assert_eq!(choices.len(), 2);
    assert!(choices[0] != choices[1]);
    assert_eq!(choices[0].profile_slug(), "same");
    assert_eq!(choices[1].profile_slug(), "same");
    assert_eq!(snap.import_sources(&a).len(), 2);
    let pending = snap
        .prepare_import(&dest, &choices[0], Intent::Overwrite)
        .unwrap();
    assert!(pending.preview().unwrap() == LOW);
    let changed = save(&snap, &a, HIGH, Intent::Overwrite);
    assert!(matches!(
        pending.commit(&Mutex::new(Some(dest.clone()))),
        Err(Error::Stale)
    ));
    assert!(changed.selected(&dest).unwrap() == HIGH);
    assert!(t.load().selected(&dest).unwrap() == HIGH);
}
