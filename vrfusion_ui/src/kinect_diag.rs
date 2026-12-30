//! Bounded parser for the driver's local-only `GET_KINECT_DIAG` reply.
//! No IO, IDs, strings from the peer, or action authorization. A received
//! lifecycle phase can be old/stalled; only the transport sample has a TTL.
use std::time::{Duration, Instant};

pub(crate) const MAX_REPLY_BYTES: usize = 1024;
pub(crate) const SAMPLE_TTL: Duration = Duration::from_secs(2);

macro_rules! wire_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub(crate) enum $name { $($variant),+ }
        impl $name {
            fn parse(value: &str) -> Option<Self> {
                match value { $($wire => Some(Self::$variant),)+ _ => None }
            }
        }
    }
}
wire_enum!(KinectInit {
    NotStarted => "not_started", Starting => "starting", EnumerateFailed => "enumerate_failed",
    NoSensor => "no_sensor", CreateFailed => "create_failed", InitializeFailed => "initialize_failed",
    Running => "running", Stopped => "stopped",
});
wire_enum!(KinectEnable {
    NotAttempted => "not_attempted", EventMissing => "event_missing", Failed => "failed", Enabled => "enabled",
});
wire_enum!(KinectConnection {
    Unknown => "unknown", Connected => "connected", Disconnected => "disconnected", Other => "other",
});
wire_enum!(KinectAcquisition {
    None => "none", Timeout => "timeout", WaitFailed => "wait_failed", ReadFailed => "read_failed", Frame => "frame",
});
wire_enum!(KinectSelection {
    Waiting => "waiting", Selected => "selected", ReselectRequired => "reselect_required",
});
wire_enum!(KinectOutcome {
    None => "none", Selected => "selected", Empty => "empty", Ambiguous => "ambiguous",
    InvalidId => "invalid_id", Foreign => "foreign", Duplicate => "duplicate", InvalidClock => "invalid_clock",
    Terminal => "terminal",
});
wire_enum!(KinectTerminal {
    None => "none", Gap => "gap", InvalidClock => "invalid_clock", Disconnect => "disconnect",
});
wire_enum!(SdkPhase {
    None => "none", InventoryCount => "inventory_count", InventoryCreate => "inventory_create",
    InventoryId => "inventory_id", InventoryStatus => "inventory_status", InventoryRelease => "inventory_release",
    InventoryFinalCount => "inventory_final_count", OpenById => "open_by_id", SelectedId => "selected_id",
    SelectedStatus => "selected_status", InitializeFull => "initialize_full", InitializeSkeleton => "initialize_skeleton",
    EnableSkeleton => "enable_skeleton", OpenColor => "open_color", OpenDepth => "open_depth",
    PreIrId => "pre_ir_id", PreIrStatus => "pre_ir_status", IrOn => "ir_on", FinalReadyId => "final_ready_id",
    FinalReadyStatus => "final_ready_status", RuntimeReadyId => "runtime_ready_id", RuntimeReadyStatus => "runtime_ready_status",
    CleanupReadyId => "cleanup_ready_id", CleanupReadyStatus => "cleanup_ready_status", IrOff => "ir_off",
    WorkerJoin => "worker_join", Shutdown => "shutdown", Release => "release", Stopped => "stopped",
});
wire_enum!(PhaseStatus { None => "none", Entering => "entering", Complete => "complete", Error => "error" });

/// The producer saturates missing, backwards-clock and >=99999ms observations
/// to the same sentinel. It is not safe to interpret it as an exact duration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Age { Known(u32), UnavailableOrClamped }
impl Age {
    fn parse(value: &str) -> Option<Self> {
        match canonical_u32(value)? {
            n @ 0..=99998 => Some(Self::Known(n)),
            99999 => Some(Self::UnavailableOrClamped),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct AcquisitionCounts {
    pub(crate) frames: u32,
    pub(crate) wait_timeout: u32,
    pub(crate) wait_failed: u32,
    pub(crate) read_failed: u32,
    pub(crate) enable_failed: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct OutcomeCounts {
    pub(crate) selected: u32,
    pub(crate) empty: u32,
    pub(crate) ambiguous: u32,
    pub(crate) invalid_id: u32,
    pub(crate) foreign: u32,
    pub(crate) duplicate: u32,
    pub(crate) invalid_clock: u32,
    pub(crate) blocked: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PhaseDiagnostic {
    pub(crate) phase: SdkPhase,
    pub(crate) status: PhaseStatus,
    pub(crate) age: Age,
    pub(crate) update_age: Age,
    pub(crate) calls: u32,
    pub(crate) last_error: SdkPhase,
    pub(crate) last_error_age: Age,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct KinectDiag {
    pub(crate) init: KinectInit,
    pub(crate) enable: KinectEnable,
    pub(crate) connection: KinectConnection,
    pub(crate) acquisition: KinectAcquisition,
    pub(crate) selection: KinectSelection,
    pub(crate) last_outcome: KinectOutcome,
    pub(crate) terminal: KinectTerminal,
    pub(crate) last_tracked: Option<u8>,
    pub(crate) last_position_only: Option<u8>,
    pub(crate) last_invalid_id: Option<u8>,
    pub(crate) last_matches: Option<u8>,
    pub(crate) fbt_mask_fresh: bool,
    pub(crate) poll_age: Age,
    pub(crate) frame_age: Age,
    pub(crate) accept_age: Age,
    pub(crate) acquisition_counts: AcquisitionCounts,
    pub(crate) outcome_counts: OutcomeCounts,
    pub(crate) sdk: PhaseDiagnostic,
}

fn canonical_u32(value: &str) -> Option<u32> {
    if value.is_empty() || value.len() > 10 || (value.len() > 1 && value.starts_with('0'))
        || !value.bytes().all(|b| b.is_ascii_digit()) { return None; }
    value.parse().ok()
}
fn candidate_count(value: &str) -> Option<Option<u8>> {
    if value == "-1" { return Some(None); }
    let n = canonical_u32(value)?;
    (n <= 6).then_some(Some(n as u8))
}

impl KinectDiag {
    /// V1 is an exact fixed-field protocol from the current producer. Reject
    /// older V1 snapshots without lifecycle phase, unknown/reordered/duplicate
    /// fields, malformed values, extra bytes and incomplete datagrams.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_REPLY_BYTES || !text.is_ascii() { return None; }
        let mut fields = text.strip_prefix("KINECT_DIAG_V1:")?.split(';');
        let mut get = |key| {
            let (field, value) = fields.next()?.split_once('=')?;
            (field == key).then_some(value)
        };
        let result = Self {
            init: KinectInit::parse(get("INIT")?)?,
            enable: KinectEnable::parse(get("ENABLE")?)?,
            connection: KinectConnection::parse(get("CONNECTION")?)?,
            acquisition: KinectAcquisition::parse(get("ACQUIRE")?)?,
            selection: KinectSelection::parse(get("SELECT")?)?,
            last_outcome: KinectOutcome::parse(get("LAST_OUTCOME")?)?,
            terminal: KinectTerminal::parse(get("TERMINAL")?)?,
            last_tracked: candidate_count(get("LAST_TRACKED")?)?,
            last_position_only: candidate_count(get("LAST_POSITION_ONLY")?)?,
            last_invalid_id: candidate_count(get("LAST_INVALID_ID")?)?,
            last_matches: candidate_count(get("LAST_MATCHES")?)?,
            fbt_mask_fresh: match get("FBT_MASK_FRESH")? { "0" => false, "1" => true, _ => return None },
            poll_age: Age::parse(get("POLL_AGE_MS")?)?,
            frame_age: Age::parse(get("FRAME_AGE_MS")?)?,
            accept_age: Age::parse(get("ACCEPT_AGE_MS")?)?,
            acquisition_counts: AcquisitionCounts {
                frames: canonical_u32(get("FRAMES")?)?,
                wait_timeout: canonical_u32(get("WAIT_TIMEOUT")?)?,
                wait_failed: canonical_u32(get("WAIT_FAILED")?)?,
                read_failed: canonical_u32(get("READ_FAILED")?)?,
                enable_failed: canonical_u32(get("ENABLE_FAILED")?)?,
            },
            outcome_counts: OutcomeCounts {
                selected: canonical_u32(get("SELECTED")?)?,
                empty: canonical_u32(get("EMPTY")?)?,
                ambiguous: canonical_u32(get("AMBIGUOUS")?)?,
                invalid_id: canonical_u32(get("INVALID_ID")?)?,
                foreign: canonical_u32(get("FOREIGN")?)?,
                duplicate: canonical_u32(get("DUPLICATE")?)?,
                invalid_clock: canonical_u32(get("INVALID_CLOCK")?)?,
                blocked: canonical_u32(get("BLOCKED")?)?,
            },
            sdk: PhaseDiagnostic {
                phase: SdkPhase::parse(get("PHASE")?)?,
                status: PhaseStatus::parse(get("PHASE_STATUS")?)?,
                age: Age::parse(get("PHASE_AGE_MS")?)?,
                update_age: Age::parse(get("PHASE_UPDATE_AGE_MS")?)?,
                calls: canonical_u32(get("PHASE_CALLS")?)?,
                last_error: SdkPhase::parse(get("PHASE_LAST_ERROR")?)?,
                last_error_age: Age::parse(get("PHASE_LAST_ERROR_AGE_MS")?)?,
            },
        };
        if fields.next().is_some() { return None; }
        // Per-frame counts are physically bounded by the SDK's six slots;
        // no cross-snapshot assumptions about body state vs lifecycle phase.
        match (result.last_tracked, result.last_position_only, result.last_invalid_id) {
            (None, None, None) if result.last_matches.is_none() => {},
            (Some(t), Some(p), Some(i)) if t + p <= 6 && i <= t
                && result.last_matches.is_none_or(|m| m <= t) => {},
            _ => return None,
        }
        // The independent phase snapshot itself is coherent by construction.
        if (result.sdk.phase == SdkPhase::None) != (result.sdk.status == PhaseStatus::None)
            || (result.sdk.phase == SdkPhase::Stopped && result.sdk.status != PhaseStatus::Complete)
            || (result.sdk.status == PhaseStatus::Error && result.sdk.last_error != result.sdk.phase)
            || result.sdk.last_error == SdkPhase::Stopped
            || (result.sdk.last_error == SdkPhase::None && result.sdk.last_error_age != Age::UnavailableOrClamped) {
            return None;
        }
        Some(result)
    }
}

/// Independent one-shot software observation; no raw coordinates or IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct JointShadowReceipt {
    pub(crate) states:[u8;20],
    pub(crate) age_at_receipt:Duration,
    received:Instant,
    deadline:Instant,
}
impl JointShadowReceipt {
    pub(crate) fn parse(body:&str,requested:Instant,received:Instant)->Option<Self> {
        let delay=received.checked_duration_since(requested)?;
        let mut fields=body.split(';');
        if fields.next()? != "STATE=observed" {return None;}
        let age=canonical_u32(fields.next()?.strip_prefix("AGE_MS=")?)?;
        let states:[u8;20]=fields.next()?.strip_prefix("JOINTS=")?.as_bytes().try_into().ok()?;
        if fields.next().is_some()||!states.iter().all(|b|matches!(*b,b'M'|b'H'|b'R'|b'L')) {return None;}
        let age_at_receipt=Duration::from_millis(age.into()).checked_add(delay)?;
        if age_at_receipt>=Duration::from_millis(150) {return None;}
        Some(Self {states,age_at_receipt,received,deadline:requested.checked_add(SAMPLE_TTL)?})
    }
    fn at(&self,now:Instant)->Option<&Self> {
        (now>=self.received&&now<self.deadline).then_some(self)
    }
}

wire_enum!(BudgetTier { Full => "full", Half => "half", Low => "low" });
/// A separate query of the measured-work policy, not a measured frame rate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BudgetReceipt {
    pub(crate) tier:BudgetTier,
    pub(crate) age_at_receipt:Duration,
    received:Instant,
    deadline:Instant,
}
impl BudgetReceipt {
    pub(crate) fn parse(body:&str,requested:Instant,received:Instant)->Option<Self> {
        let delay=received.checked_duration_since(requested)?;
        let mut fields=body.split(';');
        if fields.next()? != "STATE=observed" {return None;}
        let tier=BudgetTier::parse(fields.next()?.strip_prefix("TIER=")?)?;
        let age=canonical_u32(fields.next()?.strip_prefix("AGE_MS=")?)?;
        if fields.next().is_some(){return None;}
        let age_at_receipt=Duration::from_millis(age.into()).checked_add(delay)?;
        if age_at_receipt>=Duration::from_millis(150){return None;}
        Some(Self {tier,age_at_receipt,received,deadline:requested.checked_add(SAMPLE_TTL)?})
    }
    fn at(&self,now:Instant)->Option<&Self>{
        (now>=self.received&&now<self.deadline).then_some(self)
    }
}

/// Transport freshness from request start; discard on route/lifecycle changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct KinectDiagSample {
    diagnostic: KinectDiag,
    joints: Option<JointShadowReceipt>,
    budget: Option<BudgetReceipt>,
    received: Instant,
    deadline: Instant,
}
impl KinectDiagSample {
    pub(crate) fn parse(text: &str, request_started: Instant, received: Instant) -> Option<Self> {
        let deadline = request_started.checked_add(SAMPLE_TTL)?;
        if received < request_started || received >= deadline { return None; }
        Some(Self { diagnostic: KinectDiag::parse(text)?, joints:None, budget:None, received, deadline })
    }
    pub(crate) fn with_joints(mut self,joints:Option<JointShadowReceipt>)->Self {self.joints=joints;self}
    pub(crate) fn joints_at(&self,now:Instant)->Option<&JointShadowReceipt> {self.current_at(now)?;self.joints.as_ref()?.at(now)}
    pub(crate) fn with_budget(mut self,budget:Option<BudgetReceipt>)->Self {self.budget=budget;self}
    pub(crate) fn budget_at(&self,now:Instant)->Option<&BudgetReceipt>{self.current_at(now)?;self.budget.as_ref()?.at(now)}
    pub(crate) fn current_at(&self, now: Instant) -> Option<&KinectDiag> {
        (now >= self.received && now < self.deadline).then_some(&self.diagnostic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_receipt_strict_grammar_and_independent_age(){
        let t=Instant::now();
        let half="STATE=observed;TIER=half;AGE_MS=25";
        let receipt=BudgetReceipt::parse(half,t,t+Duration::from_millis(124)).unwrap();
        assert_eq!(receipt.tier,BudgetTier::Half);
        assert_eq!(receipt.age_at_receipt,Duration::from_millis(149));
        assert!(receipt.at(t).is_none());
        assert!(receipt.at(t+SAMPLE_TTL-Duration::from_millis(1)).is_some());
        assert!(receipt.at(t+SAMPLE_TTL).is_none());
        assert!(BudgetReceipt::parse(half,t,t+Duration::from_millis(125)).is_none());
        assert!(BudgetReceipt::parse(half,t+Duration::from_millis(1),t).is_none());
        for invalid in ["STATE=unknown","STATE=observed;TIER=half;AGE_MS=150","STATE=observed;TIER=half;AGE_MS=01",
            "STATE=observed;TIER=15;AGE_MS=0","STATE=observed;TIER=low;AGE_MS=0;ID=42"] {
            assert!(BudgetReceipt::parse(invalid,t,t).is_none(),"{invalid}");
        }
    }
    #[test]
    fn joint_shadow_rejects_bad_age_scope_and_categories() {
        let t=Instant::now();
        let body="STATE=observed;AGE_MS=25;JOINTS=MMMMHHHRRRLLLLLLLLLL";
        let receipt=JointShadowReceipt::parse(body,t,t+Duration::from_millis(124)).unwrap();
        assert_eq!(receipt.age_at_receipt,Duration::from_millis(149));
        assert!(receipt.at(t).is_none());
        assert!(receipt.at(t+SAMPLE_TTL-Duration::from_millis(1)).is_some());
        assert!(receipt.at(t+SAMPLE_TTL).is_none());
        assert!(JointShadowReceipt::parse(body,t,t+Duration::from_millis(125)).is_none());
        assert!(JointShadowReceipt::parse(body,t+Duration::from_millis(1),t).is_none());
        for body in ["STATE=unknown;AGE_MS=99999;JOINTS=--------------------",
            "STATE=observed;AGE_MS=150;JOINTS=MMMMMMMMMMMMMMMMMMMM",
            "STATE=observed;AGE_MS=01;JOINTS=MMMMMMMMMMMMMMMMMMMM",
            "STATE=observed;AGE_MS=1;JOINTS=MMMMMMMMMMMMMMMMMMM-",
            "STATE=observed;AGE_MS=1;JOINTS=MMMMMMMMMMMMMMMMMMM",
            "STATE=observed;AGE_MS=1;JOINTS=MMMMMMMMMMMMMMMMMMMM;ID=42"] {
            assert!(JointShadowReceipt::parse(body,t,t).is_none(),"{body}");
        }
    }

    // Exact current driver field sequence, representative synthetic hung init:
    // transport is fresh even when the SDK phase age is very old.
    const SAMPLE: &str = concat!(
        "KINECT_DIAG_V1:INIT=starting;ENABLE=not_attempted;CONNECTION=unknown;ACQUIRE=none;SELECT=waiting;LAST_OUTCOME=none;TERMINAL=none",
        ";LAST_TRACKED=-1;LAST_POSITION_ONLY=-1;LAST_INVALID_ID=-1;LAST_MATCHES=-1;FBT_MASK_FRESH=0;POLL_AGE_MS=19000;FRAME_AGE_MS=99999;ACCEPT_AGE_MS=99999",
        ";FRAMES=0;WAIT_TIMEOUT=0;WAIT_FAILED=0;READ_FAILED=0;ENABLE_FAILED=0;SELECTED=0;EMPTY=0;AMBIGUOUS=0;INVALID_ID=0;FOREIGN=0;DUPLICATE=0;INVALID_CLOCK=0;BLOCKED=0",
        ";PHASE=initialize_full;PHASE_STATUS=entering;PHASE_AGE_MS=18000;PHASE_UPDATE_AGE_MS=18000;PHASE_CALLS=19;PHASE_LAST_ERROR=none;PHASE_LAST_ERROR_AGE_MS=99999"
    );
    #[test]
    fn exact_current_hung_initialization() {
        let d = KinectDiag::parse(SAMPLE).unwrap();
        assert_eq!(d.init, KinectInit::Starting);
        assert_eq!(d.sdk.phase, SdkPhase::InitializeFull);
        assert_eq!(d.sdk.status, PhaseStatus::Entering);
        assert_eq!(d.sdk.age, Age::Known(18000));
        assert_eq!(d.sdk.calls, 19);
        assert_eq!(d.last_tracked, None);
        assert_eq!(d.accept_age, Age::UnavailableOrClamped);
        assert!(!d.fbt_mask_fresh);
    }
    #[test]
    fn runtime_body_counts_and_saturated_counters() {
        let s = SAMPLE.replace("INIT=starting", "INIT=running").replace("ENABLE=not_attempted", "ENABLE=enabled")
            .replace("CONNECTION=unknown", "CONNECTION=connected").replace("ACQUIRE=none", "ACQUIRE=frame")
            .replace("SELECT=waiting", "SELECT=selected").replace("LAST_OUTCOME=none", "LAST_OUTCOME=selected")
            .replace("LAST_TRACKED=-1;LAST_POSITION_ONLY=-1;LAST_INVALID_ID=-1;LAST_MATCHES=-1", "LAST_TRACKED=2;LAST_POSITION_ONLY=4;LAST_INVALID_ID=1;LAST_MATCHES=1")
            .replace("FBT_MASK_FRESH=0", "FBT_MASK_FRESH=1").replace("FRAMES=0", "FRAMES=4294967295")
            .replace("SELECTED=0", "SELECTED=4294967295").replace("PHASE=initialize_full;PHASE_STATUS=entering", "PHASE=runtime_ready_status;PHASE_STATUS=complete")
            .replace("PHASE_CALLS=19", "PHASE_CALLS=4294967295");
        let d = KinectDiag::parse(&s).unwrap();
        assert_eq!(d.last_tracked, Some(2)); assert_eq!(d.last_position_only, Some(4));
        assert_eq!(d.last_invalid_id, Some(1)); assert_eq!(d.last_matches, Some(1));
        assert_eq!(d.acquisition_counts.frames, u32::MAX); assert_eq!(d.outcome_counts.selected, u32::MAX);
        assert_eq!(d.sdk.calls, u32::MAX); assert!(d.fbt_mask_fresh);
    }
    #[test]
    fn strict_bad_fields_and_old_protocol_fail_closed() {
        for (old, bad) in [
            ("INIT=starting", "INIT=unexpected"), ("ENABLE=not_attempted", "ENABLE=enabled;ENABLE=enabled"),
            ("CONNECTION=unknown", "CONNECTION=connected=private"), ("ACQUIRE=none", "ACQUIRE=none\n"),
            ("SELECT=waiting", "SELECT= WAITING"), ("TERMINAL=none", "TERMINAL=Неизвестно"),
            ("LAST_TRACKED=-1", "LAST_TRACKED=7"), ("LAST_TRACKED=-1", "LAST_TRACKED=-2"),
            ("LAST_TRACKED=-1", "LAST_TRACKED=0"), ("FBT_MASK_FRESH=0", "FBT_MASK_FRESH=2"),
            ("FRAME_AGE_MS=99999", "FRAME_AGE_MS=100000"), ("FRAMES=0", "FRAMES=4294967296"),
            ("FRAMES=0", "FRAMES=00"), ("FRAMES=0", "FRAMES=+1"),
            ("WAIT_TIMEOUT=0;WAIT_FAILED=0", "WAIT_FAILED=0;WAIT_TIMEOUT=0"),
            ("PHASE=initialize_full", "PHASE=initialize_full\0"), ("PHASE_STATUS=entering", "PHASE_STATUS=unknown"),
            ("PHASE_STATUS=entering", "PHASE_STATUS=error"), ("PHASE_LAST_ERROR=none", "PHASE_LAST_ERROR=stopped"),
            ("PHASE_LAST_ERROR_AGE_MS=99999", "PHASE_LAST_ERROR_AGE_MS=0"),
        ] { assert!(KinectDiag::parse(&SAMPLE.replace(old, bad)).is_none(), "accepted malformed {old}"); }
        for bad in [SAMPLE.split(";PHASE=").next().unwrap().to_string(), format!("{SAMPLE};"),
                    format!("{SAMPLE};FRAMES=0"), format!("{SAMPLE}\n"), "x".repeat(MAX_REPLY_BYTES + 1)] {
            assert!(KinectDiag::parse(&bad).is_none());
        }
    }
    #[test]
    fn transport_deadline_does_not_hide_hung_phase_or_allow_delayed_replies() {
        let start = Instant::now(); let received = start + Duration::from_millis(100);
        let sample = KinectDiagSample::parse(SAMPLE, start, received).unwrap();
        assert!(sample.current_at(start).is_none());
        assert_eq!(sample.current_at(received).unwrap().sdk.age, Age::Known(18000));
        assert!(sample.current_at(start + SAMPLE_TTL - Duration::from_millis(1)).is_some());
        assert!(sample.current_at(start + SAMPLE_TTL).is_none());
        assert!(KinectDiagSample::parse(SAMPLE, received, start).is_none());
        assert!(KinectDiagSample::parse(SAMPLE, start, start + SAMPLE_TTL).is_none());
        let stalled = SAMPLE.replace("PHASE_AGE_MS=18000", "PHASE_AGE_MS=99999");
        assert_eq!(KinectDiagSample::parse(&stalled,start,received).unwrap().current_at(received).unwrap().sdk.age, Age::UnavailableOrClamped);
    }
    #[test]
    fn phase_error_retained_and_stopped_are_distinct() {
        let error = SAMPLE.replace("PHASE_STATUS=entering", "PHASE_STATUS=error")
            .replace("PHASE_LAST_ERROR=none", "PHASE_LAST_ERROR=initialize_full")
            .replace("PHASE_LAST_ERROR_AGE_MS=99999", "PHASE_LAST_ERROR_AGE_MS=5");
        let d = KinectDiag::parse(&error).unwrap();
        assert_eq!(d.sdk.status, PhaseStatus::Error); assert_eq!(d.sdk.last_error, SdkPhase::InitializeFull);
        let stopped = error.replace("PHASE=initialize_full;PHASE_STATUS=error", "PHASE=stopped;PHASE_STATUS=complete");
        let d = KinectDiag::parse(&stopped).unwrap();
        assert_eq!(d.sdk.phase, SdkPhase::Stopped); assert_eq!(d.sdk.last_error_age, Age::Known(5));
    }
}
