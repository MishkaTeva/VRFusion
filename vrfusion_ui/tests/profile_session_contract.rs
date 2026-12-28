#[path = "../src/profile_identity.rs"]
mod profile_identity;
#[path = "../src/profile_session.rs"]
mod profile_session;
#[path = "../src/profile_store.rs"]
#[allow(dead_code)]
mod profile_store;
use profile_session::*;
use profile_store::Pair;
use std::time::{Duration, Instant};

fn pair(slug: &str) -> Pair {
    Pair::new("00000000-0000-4000-8000-000000000001", slug).unwrap()
}
fn end(t: Instant, n: u64) -> Instant {
    t + Duration::from_secs(n)
}
type Session = ProfileSession<&'static str>;
fn lan(s: &mut Session, t: Instant) -> ProfilePermit {
    s.observe(Some(("lan", end(t, 5))), Some((pair("A"), end(t, 3))), t);
    s.profile_permit(t).unwrap()
}

#[test]
fn lan_usb_unknown_lan_invalidates_completion_and_manual_queue() {
    let t = Instant::now();
    let mut s = Session::default();
    let old = lan(&mut s, t);
    assert!(s.observe(Some(("usb", end(t, 5))), None, t));
    assert!(!old.valid_at(t) && old.shared_selection().lock().unwrap().is_none());
    assert!(s.profile_permit(t).is_none());
    let manual = s.manual_permit(t).unwrap();
    assert!(manual.valid_at(t));
    let new = lan(&mut s, t);
    assert!(!manual.valid_at(t) && !old.send_permit().valid_at(t));
    assert!(old.selection() != new.selection());
    assert!(std::ptr::eq(old.shared_selection(), new.shared_selection()));
    assert!(old.shared_selection().lock().unwrap().as_ref() == Some(new.selection()));
}

#[test]
fn refresh_cannot_extend_queued_permit_or_revive_expired_epoch() {
    let t = Instant::now();
    let mut s = Session::default();
    let old = lan(&mut s, t);
    let fresh = lan(&mut s, end(t, 1));
    assert_eq!(old.deadline(), end(t, 3));
    assert!(old.send_permit().same_epoch(&fresh.send_permit()));
    assert!(!old.valid_at(end(t, 3)) && fresh.valid_at(end(t, 3)));
    assert!(s.manual_permit(end(t, 4)).is_none());
    let after = lan(&mut s, end(t, 4));
    assert!(fresh.selection() != after.selection());
}

#[test]
fn same_route_revoke_pair_change_and_identity_loss() {
    let t = Instant::now();
    let mut s = Session::default();
    let a = lan(&mut s, t);
    s.revoke();
    let b = lan(&mut s, t);
    assert!(!a.valid_at(t) && a.selection() != b.selection());
    assert!(s.observe(Some(("lan", end(t, 5))), Some((pair("B"), end(t, 3))), t));
    assert!(!b.valid_at(t));
    let manual = s.manual_permit(t).unwrap();
    assert!(s.observe(Some(("lan", end(t, 5))), None, t));
    assert!(!manual.valid_at(t) && s.profile_permit(t).is_none());
    assert!(s.manual_permit(t).unwrap().valid_at(t));
}

#[test]
fn route_deadline_shortening_and_drop_revoke() {
    let t = Instant::now();
    let mut s = Session::default();
    let old = lan(&mut s, t);
    assert!(s.observe(Some(("lan", end(t, 1))), Some((pair("A"), end(t, 4))), t));
    let new = s.profile_permit(t).unwrap();
    assert_eq!(new.deadline(), end(t, 1));
    assert!(!old.valid_at(t) && !new.valid_at(end(t, 1)));
    drop(s);
    assert!(!new.send_permit().valid_at(t) && new.shared_selection().lock().unwrap().is_none());
}

#[test]
fn no_route_or_foreign_session_cannot_authorize() {
    let t = Instant::now();
    let mut s = Session::default();
    s.observe(Some(("lan", t)), Some((pair("A"), end(t, 3))), t);
    assert!(s.manual_permit(t).is_none() && s.profile_permit(t).is_none());
    let mut other = Session::default();
    let p = lan(&mut s, t);
    let q = lan(&mut other, t);
    assert!(!p.send_permit().same_epoch(&q.send_permit()));
    assert_eq!(format!("{:?}", p.send_permit()), "Permit(<redacted>)");
}
#[test]
fn same_address_reselection_blocks_old_commit() {
    use profile_store::{Error, Intent, Optics, Snapshot};
    let t = Instant::now();
    let mut s = Session::default();
    let old = lan(&mut s, t);
    let root = std::env::temp_dir().join(format!(
        "vrfusion-session-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let values = Optics {
        ipd_mm_x10: 640,
        neck_cm_x10: 0,
        scale_x100: 100,
        y: 0,
        divider: 0,
        ipd_shift: 0,
        hud_x100: 100,
        flip: false,
        roll: false,
    };
    let p = Snapshot::load(&root)
        .unwrap()
        .prepare_save(old.selection(), values, Intent::Create)
        .unwrap();
    s.revoke();
    let current = lan(&mut s, t);
    assert!(matches!(
        p.commit_with_deadline(old.shared_selection(), old.deadline()),
        Err(Error::Stale)
    ));
    assert!(current.valid_at(t));
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn runtime_clock_and_external_revocation_do_not_require_paint() {
    let now = Instant::now();
    let past = now.checked_sub(Duration::from_secs(5)).unwrap();
    let mut s = Session::default();
    let expired = lan(&mut s, past);
    assert!(!expired.valid_now() && !expired.send_permit().valid_now());
    let old = lan(&mut s, now);
    assert!(old.valid_now() && old.send_permit().valid_now());
    let revoker = s.binding_revoker();
    let revision = revoker.invalidate();
    assert!(!old.valid_now() && old.shared_selection().lock().unwrap().is_none());
    s.observe_fenced(
        Some(("lan", end(now, 5))),
        Some((pair("A"), end(now, 3))),
        now,
        0,
    );
    assert!(s.profile_permit(now).is_none());
    s.observe_fenced(
        Some(("lan", end(now, 5))),
        Some((pair("A"), end(now, 3))),
        now,
        revision,
    );
    let new = s.profile_permit(now).unwrap();
    assert!(new.valid_now());
    assert!(!new.send_permit().same_epoch(&old.send_permit()));
    drop(s);
    assert!(!new.valid_now() && !new.send_permit().valid_now());
}
