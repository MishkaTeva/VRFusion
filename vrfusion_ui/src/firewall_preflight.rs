//! L3 local Windows firewall profile settings evidence, not effective policy,
//! a selected interface, an individual rule, a reachability or causal verdict.
//! No addresses, ports, identifiers, rule names, raw errors or system changes.
//! The provider is invoked only by a future explicit local worker request.
use std::time::{Duration, Instant};

const SNAPSHOT_TTL: Duration = Duration::from_secs(30);
const PROFILE_MASK: i32 = 1 | 2 | 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub(super) enum Profile { Domain = 1, Private = 2, Public = 4 }
impl Profile {
    pub(super) const ALL: [Self; 3] = [Self::Domain, Self::Private, Self::Public];
    pub(super) fn bit(self) -> i32 { self as i32 }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Toggle { On, Off, #[default] Unknown }
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Inbound { Allow, Block, #[default] Unknown }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Settings {
    pub(super) enabled: Toggle,
    pub(super) default_inbound: Inbound,
    pub(super) block_all_inbound: Toggle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ProfileState { Inactive, Active(Settings) }

/// The array order is Domain, Private, Public. Unknown is deliberately
/// distinct from a known inactive profile or a queried setting being Off.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Snapshot { #[default] Unknown, Observed([ProfileState; 3]) }

impl Snapshot {
    pub(super) fn sanitized_json(self)->String{
        let observation=match self{
            Self::Unknown=>"null".into(),
            Self::Observed(profiles)=>{
                let toggle=|v|match v{Toggle::On=>"on",Toggle::Off=>"off",Toggle::Unknown=>"unknown"};
                let inbound=|v|match v{Inbound::Allow=>"allow",Inbound::Block=>"block",Inbound::Unknown=>"unknown"};
                let rows=["domain","private","public"].into_iter().zip(profiles).map(|(name,state)|match state{
                    ProfileState::Inactive=>format!(r#"{{"profile":"{name}","active":false}}"#),
                    ProfileState::Active(s)=>format!(r#"{{"profile":"{name}","active":true,"enabled":"{}","default_inbound":"{}","block_all_inbound":"{}"}}"#,
                        toggle(s.enabled),inbound(s.default_inbound),toggle(s.block_all_inbound)),
                }).collect::<Vec<_>>();
                format!("[{}]",rows.join(","))
            }
        };
        format!(r#"{{"schema_version":1,"scope":"pc_local_preflight","kind":"firewall_profiles","observation":{observation}}}"#)
    }
}

/// Provider boundary: only fixed numeric values from read-only getters.
/// No HRESULT, exception string, rule enumeration or system-specific identity.
pub(super) trait Provider {
    fn current_profiles(&mut self) -> Option<i32>;
    fn firewall_enabled(&mut self, profile: Profile) -> Option<i16>;
    fn default_inbound(&mut self, profile: Profile) -> Option<i32>;
    fn block_all_inbound(&mut self, profile: Profile) -> Option<i16>;
}

fn valid_mask(value: Option<i32>) -> Option<i32> {
    value.filter(|&n| n > 0 && n & !PROFILE_MASK == 0)
}
fn toggle(value: Option<i16>) -> Toggle {
    // VARIANT_TRUE = -1; VARIANT_FALSE = 0. Do not normalize other values.
    match value { Some(-1) => Toggle::On, Some(0) => Toggle::Off, _ => Toggle::Unknown }
}
fn inbound(value: Option<i32>) -> Inbound {
    // NET_FW_ACTION_BLOCK=0, NET_FW_ACTION_ALLOW=1 (not MAX or any other value).
    match value { Some(0) => Inbound::Block, Some(1) => Inbound::Allow, _ => Inbound::Unknown }
}

pub(super) fn read_with(provider: &mut impl Provider) -> Snapshot {
    let Some(mask) = valid_mask(provider.current_profiles()) else { return Snapshot::Unknown; };
    let mut profiles = [ProfileState::Inactive; 3];
    for (index, profile) in Profile::ALL.into_iter().enumerate() {
        if mask & profile.bit() == 0 { continue; }
        profiles[index] = ProfileState::Active(Settings {
            enabled: toggle(provider.firewall_enabled(profile)),
            default_inbound: inbound(provider.default_inbound(profile)),
            block_all_inbound: toggle(provider.block_all_inbound(profile)),
        });
    }
    // Multiple profiles may be active. A changed/unavailable/malformed
    // end mask invalidates the whole observation. Equal masks are not an
    // atomic snapshot or proof that no intervening change occurred.
    if valid_mask(provider.current_profiles()) != Some(mask) { return Snapshot::Unknown; }
    Snapshot::Observed(profiles)
}

/// Actual Windows adapter; call only inside the explicit dedicated worker.
/// COM initialization and every interface reference remain on this thread.
#[cfg(windows)]
pub(super) fn system_snapshot() -> Snapshot {
    use windows::core::IUnknown;
    use windows::Win32::Foundation::{S_FALSE, S_OK};
    use windows::Win32::NetworkManagement::WindowsFirewall::{INetFwPolicy2, NetFwPolicy2, NET_FW_PROFILE_TYPE2};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize,
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // Exactly one balance for the successful initialization below,
            // including S_FALSE. Never balance a failed initialization.
            unsafe { CoUninitialize() };
        }
    }
    struct LocalPolicy(INetFwPolicy2);
    impl Provider for LocalPolicy {
        fn current_profiles(&mut self) -> Option<i32> {
            unsafe { self.0.CurrentProfileTypes() }.ok()
        }
        fn firewall_enabled(&mut self, profile: Profile) -> Option<i16> {
            unsafe { self.0.get_FirewallEnabled(NET_FW_PROFILE_TYPE2(profile.bit())) }.ok().map(|value| value.0)
        }
        fn default_inbound(&mut self, profile: Profile) -> Option<i32> {
            unsafe { self.0.get_DefaultInboundAction(NET_FW_PROFILE_TYPE2(profile.bit())) }.ok().map(|value| value.0)
        }
        fn block_all_inbound(&mut self, profile: Profile) -> Option<i16> {
            unsafe { self.0.get_BlockAllInboundTraffic(NET_FW_PROFILE_TYPE2(profile.bit())) }.ok().map(|value| value.0)
        }
    }

    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if initialized != S_OK && initialized != S_FALSE { return Snapshot::Unknown; }
    let _apartment = Apartment;
    // Declaration order gives release-before-uninitialize even on unwinding.
    let Ok(policy): Result<INetFwPolicy2, _> = (unsafe {
        CoCreateInstance(&NetFwPolicy2, None::<&IUnknown>, CLSCTX_INPROC_SERVER)
    }) else { return Snapshot::Unknown; };
    let mut local = LocalPolicy(policy);
    let snapshot = read_with(&mut local);
    drop(local);
    snapshot
}

#[cfg(not(windows))]
pub(super) fn system_snapshot() -> Snapshot { Snapshot::Unknown }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Ticket(u64);
#[derive(Clone, Copy, Debug)]
struct Pending { ticket: Ticket, requested: Instant, invalid: bool }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Display { Idle, Reading, Expired, Ready(Snapshot) }

/// Pure lifecycle fence for one future worker. Expiration/rollback never
/// releases a pending worker's slot: only its matching actual completion
/// does. This bounds concurrent work, not the duration of a COM call.
#[derive(Default)]
pub(super) struct RequestState {
    generation: u64,
    highwater: Option<Instant>,
    pending: Option<Pending>,
    latest: Option<(Instant, Snapshot)>,
    expired: bool,
}
impl RequestState {
    fn fresh(requested: Instant, now: Instant) -> bool {
        now.checked_duration_since(requested).is_some_and(|age| age < SNAPSHOT_TTL)
    }
    fn observe_time(&mut self, now: Instant) -> bool {
        if self.highwater.is_some_and(|last| now < last) {
            if let Some(p) = &mut self.pending { p.invalid = true; }
            if self.latest.take().is_some() || self.pending.is_some() { self.expired = true; }
            return false;
        }
        self.highwater = Some(now);
        if let Some(p) = &mut self.pending {
            if !Self::fresh(p.requested, now) { p.invalid = true; self.expired = true; }
        }
        if self.latest.is_some_and(|(requested, _)| !Self::fresh(requested, now)) {
            self.latest = None;
            self.expired = true;
        }
        true
    }
    pub(super) fn has_pending(&self) -> bool { self.pending.is_some() }
    /// Call only on the explicit click; `enabled=false` (including preview)
    /// cannot allocate a ticket or replace a retained observation.
    pub(super) fn begin(&mut self, enabled: bool, now: Instant) -> Option<Ticket> {
        if !self.observe_time(now) || !enabled || self.pending.is_some() { return None; }
        let next = self.generation.checked_add(1)?;
        let ticket = Ticket(next);
        self.generation = next;
        self.latest = None;
        self.expired = false;
        self.pending = Some(Pending { ticket, requested: now, invalid: false });
        Some(ticket)
    }
    /// The caller may pass Unknown on spawn failure/disconnection/panic.
    /// Only completion of the actual worker may release an in-flight slot.
    /// The age is measured from request, never from result delivery.
    pub(super) fn complete(&mut self, ticket: Ticket, result: Snapshot, now: Instant) -> bool {
        let clock_current = self.observe_time(now);
        let Some(p) = self.pending.filter(|p| p.ticket == ticket) else { return false; };
        self.pending = None;
        if !clock_current || p.invalid || !Self::fresh(p.requested, now) {
            self.expired = true;
            return false;
        }
        self.latest = Some((p.requested, result));
        self.expired = false;
        true
    }
    pub(super) fn display(&mut self, now: Instant) -> Display {
        self.observe_time(now);
        if let Some(p) = self.pending { return if p.invalid { Display::Expired } else { Display::Reading }; }
        if let Some((_, snapshot)) = self.latest { return Display::Ready(snapshot); }
        if self.expired { Display::Expired } else { Display::Idle }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn sanitized_firewall_is_exact(){
        assert_eq!(Snapshot::Unknown.sanitized_json(),r#"{"schema_version":1,"scope":"pc_local_preflight","kind":"firewall_profiles","observation":null}"#);
        let value=Snapshot::Observed([ProfileState::Inactive,ProfileState::Active(Settings{enabled:Toggle::On,default_inbound:Inbound::Block,block_all_inbound:Toggle::Unknown}),ProfileState::Active(Settings{enabled:Toggle::Off,default_inbound:Inbound::Allow,block_all_inbound:Toggle::Off})]);
        assert_eq!(value.sanitized_json(),r#"{"schema_version":1,"scope":"pc_local_preflight","kind":"firewall_profiles","observation":[{"profile":"domain","active":false},{"profile":"private","active":true,"enabled":"on","default_inbound":"block","block_all_inbound":"unknown"},{"profile":"public","active":true,"enabled":"off","default_inbound":"allow","block_all_inbound":"off"}]}"#);
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "Explicit local read-only Firewall COM getters; never in CI"]
    fn local_system_firewall_snapshot_readonly() {
        let Snapshot::Observed(profiles) = system_snapshot() else {
            panic!("local firewall profile evidence unavailable; no firewall verdict");
        };
        let mut active=0;let mut known_fields=0;
        for profile in profiles {
            if let ProfileState::Active(s)=profile {
                active+=1;
                known_fields+=usize::from(s.enabled!=Toggle::Unknown);
                known_fields+=usize::from(s.default_inbound!=Inbound::Unknown);
                known_fields+=usize::from(s.block_all_inbound!=Toggle::Unknown);
            }
        }
        assert!(active>0 && known_fields>0 && known_fields<=3*active);
        println!("L3_FIREWALL_SYSTEM_READONLY active_profiles={active} known_setting_fields={known_fields}");
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call { Mask, Enabled(Profile), Default(Profile), All(Profile) }
    struct Fake {
        masks: [Option<i32>; 2],
        mask_reads: usize,
        calls: Vec<Call>,
        values: [(Option<i16>, Option<i32>, Option<i16>); 3],
    }
    impl Fake {
        fn new(first: Option<i32>, last: Option<i32>) -> Self {
            Self { masks: [first, last], mask_reads: 0, calls: Vec::new(),
                values: [(Some(-1), Some(0), Some(0)),
                         (Some(0), Some(1), Some(-1)),
                         (None, Some(2), Some(1))] }
        }
        fn index(profile: Profile) -> usize { Profile::ALL.iter().position(|&x| x == profile).unwrap() }
    }
    impl Provider for Fake {
        fn current_profiles(&mut self) -> Option<i32> {
            self.calls.push(Call::Mask);
            let result = self.masks[self.mask_reads];
            self.mask_reads += 1;
            result
        }
        fn firewall_enabled(&mut self, p: Profile) -> Option<i16> { self.calls.push(Call::Enabled(p)); self.values[Self::index(p)].0 }
        fn default_inbound(&mut self, p: Profile) -> Option<i32> { self.calls.push(Call::Default(p)); self.values[Self::index(p)].1 }
        fn block_all_inbound(&mut self, p: Profile) -> Option<i16> { self.calls.push(Call::All(p)); self.values[Self::index(p)].2 }
    }
    #[cfg(windows)]
    #[test]
    fn fixed_values_match_pinned_windows_sdk_bindings_without_activation() {
        use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
        use windows::Win32::NetworkManagement::WindowsFirewall::*;
        assert_eq!([Profile::Domain.bit(), Profile::Private.bit(), Profile::Public.bit()],
            [NET_FW_PROFILE2_DOMAIN.0, NET_FW_PROFILE2_PRIVATE.0, NET_FW_PROFILE2_PUBLIC.0]);
        assert_eq!(toggle(Some(VARIANT_FALSE.0)), Toggle::Off);
        assert_eq!(toggle(Some(VARIANT_TRUE.0)), Toggle::On);
        assert_eq!(inbound(Some(NET_FW_ACTION_BLOCK.0)), Inbound::Block);
        assert_eq!(inbound(Some(NET_FW_ACTION_ALLOW.0)), Inbound::Allow);
        assert_eq!(inbound(Some(NET_FW_ACTION_MAX.0)), Inbound::Unknown);
    }
    #[cfg(not(windows))]
    #[test]
    fn non_windows_has_no_system_observation() {
        assert_eq!(system_snapshot(), Snapshot::Unknown);
    }
    #[test]
    fn all_masks_query_only_single_active_profiles_and_fixed_order() {
        let expected = [Settings { enabled: Toggle::On, default_inbound: Inbound::Block, block_all_inbound: Toggle::Off },
                        Settings { enabled: Toggle::Off, default_inbound: Inbound::Allow, block_all_inbound: Toggle::On },
                        Settings::default()];
        for mask in 1..=7 {
            let mut fake = Fake::new(Some(mask), Some(mask));
            let mut states = [ProfileState::Inactive; 3];
            let mut calls = vec![Call::Mask];
            for (i,p) in Profile::ALL.into_iter().enumerate() {
                if mask & p.bit() != 0 {
                    states[i] = ProfileState::Active(expected[i]);
                    calls.extend([Call::Enabled(p), Call::Default(p), Call::All(p)]);
                }
            }
            calls.push(Call::Mask);
            assert_eq!(read_with(&mut fake), Snapshot::Observed(states));
            assert_eq!(fake.calls, calls);
        }
    }
    #[test]
    fn bad_masks_fail_closed_and_revocation_discards_every_field() {
        for bad in [None, Some(0), Some(-1), Some(8), Some(9), Some(i32::MAX), Some(i32::MIN)] {
            let mut start = Fake::new(bad, Some(1));
            assert_eq!(read_with(&mut start), Snapshot::Unknown);
            assert_eq!(start.calls, vec![Call::Mask]);
            let mut end = Fake::new(Some(1), bad);
            assert_eq!(read_with(&mut end), Snapshot::Unknown);
            assert_eq!(end.calls.len(), 5);
        }
        for end in [2,3,4,5,6,7] {
            let mut fake = Fake::new(Some(1), Some(end));
            assert_eq!(read_with(&mut fake), Snapshot::Unknown);
            assert_eq!(fake.calls.len(), 5);
        }
    }
    #[test]
    fn each_failure_or_unrecognized_value_is_unknown_not_false() {
        for bad in [None, Some(1), Some(-2), Some(i16::MAX), Some(i16::MIN)] {
            assert_eq!(toggle(bad), Toggle::Unknown);
        }
        for bad in [None, Some(-1), Some(2), Some(i32::MAX), Some(i32::MIN)] {
            assert_eq!(inbound(bad), Inbound::Unknown);
        }
        let mut fake = Fake::new(Some(1), Some(1));
        fake.values[0] = (None, Some(1), Some(-1));
        assert_eq!(read_with(&mut fake), Snapshot::Observed([
            ProfileState::Active(Settings { enabled: Toggle::Unknown, default_inbound: Inbound::Allow, block_all_inbound: Toggle::On }),
            ProfileState::Inactive, ProfileState::Inactive]));
    }
    #[test]
    fn explicit_only_preview_and_pending_do_not_allocate_or_replace() {
        let now = Instant::now();
        let mut state = RequestState::default();
        assert_eq!(state.display(now), Display::Idle);
        assert_eq!(state.begin(false, now), None);
        let first = state.begin(true, now).unwrap();
        assert_eq!(first, Ticket(1));
        assert!(state.has_pending());
        assert_eq!(state.display(now), Display::Reading);
        assert_eq!(state.begin(true, now), None);
        assert!(!state.complete(Ticket(2), Snapshot::Unknown, now));
        assert!(state.has_pending());
        assert!(state.complete(first, Snapshot::Unknown, now));
        assert_eq!(state.display(now), Display::Ready(Snapshot::Unknown));
        assert!(!state.has_pending());
        assert_eq!(state.begin(false, now), None);
        assert_eq!(state.display(now), Display::Ready(Snapshot::Unknown));
        assert_eq!(state.begin(true, now), Some(Ticket(2)));
        assert!(!state.complete(first, Snapshot::Unknown, now));
        assert!(state.has_pending());
    }
    #[test]
    fn expiry_from_request_no_backdated_completion_or_overlapping_worker() {
        let started = Instant::now();
        let near = started + SNAPSHOT_TTL - Duration::from_nanos(1);
        let expiry = started + SNAPSHOT_TTL;
        let mut state = RequestState::default();
        let first = state.begin(true, started).unwrap();
        assert_eq!(state.display(near), Display::Reading);
        assert_eq!(state.display(expiry), Display::Expired);
        assert!(state.has_pending());
        assert_eq!(state.begin(true, expiry), None);
        assert!(!state.complete(first, Snapshot::Unknown, expiry));
        assert!(!state.has_pending());
        let retry = state.begin(true, expiry).unwrap();
        let retry_near = expiry + SNAPSHOT_TTL - Duration::from_nanos(1);
        assert!(state.complete(retry, Snapshot::Unknown, retry_near));
        assert_eq!(state.display(retry_near), Display::Ready(Snapshot::Unknown));
        assert_eq!(state.display(expiry + SNAPSHOT_TTL), Display::Expired);
        assert!(!state.has_pending());
    }
    #[test]
    fn monotonic_rollback_never_revalidates_pending_or_published_snapshot() {
        let start = Instant::now();
        let later = start + Duration::from_secs(1);
        let mut state = RequestState::default();
        let first = state.begin(true, start).unwrap();
        assert_eq!(state.display(later), Display::Reading);
        assert_eq!(state.display(start), Display::Expired);
        assert_eq!(state.begin(true, later), None);
        assert!(!state.complete(first, Snapshot::Unknown, later));
        let retry = state.begin(true, later).unwrap();
        assert!(state.complete(retry, Snapshot::Unknown, later));
        assert_eq!(state.display(start), Display::Expired);
        assert_eq!(state.display(later), Display::Expired);
        assert_eq!(state.begin(true, start), None);
        assert!(state.begin(true, later).is_some());
    }
}
