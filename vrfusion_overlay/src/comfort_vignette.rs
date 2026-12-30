//! H5 comfort-vignette presentation & sort-order seam on public `6791ae7`.
//!
//! Uses the same `super::texture_backend::TextureBackend` interface as `F7`
//! (`silhouette_preview.rs`) and `RadarTexture`. Deliberately has NO UDP command,
//! file, socket, driver, VFRD, or unverified OpenVR `SetOverlaySortOrder` /
//! `GetOverlaySortOrder` vtable wiring.
//!
//! Verified missing runtime gates in `6791ae7` (why live activation stays OFF):
//!   1. `openvr_capi.h` is NOT bundled in `driver_vrfusion/openvr/` (only
//!      `openvr_driver.h` is present), so `IVROverlay_028` vtable slots for
//!      `SetOverlaySortOrder` and `GetOverlaySortOrder` cannot be verified here.
//!      Never guess C++ vtable slots.
//!   2. No authenticated local source for `stick_turn_rate_norm`, confirmed
//!      session `tracking_lost`, or explicit `reconnecting` exists yet. Never
//!      infer those from idle state or missing `VFRD` packets.
//!   3. Live SteamVR draw-order verification (`radar_hud`/`floor_grid` bright
//!      above a `0.65` vignette), FOV coverage, and comfort require hardware.
//!
//! Note: Phase 1 modulates ONLY `alpha` on a single static feathered radial RGBA
//! mask (one upload per continuous active period; fade-out suppresses and clears
//! the surface). `inner_radius` is computed strictly for parity with
//! `driver_vrfusion/src/comfort_vignette.h` and is NOT dynamically applied to
//! the mask geometry.

use super::texture_backend::TextureBackend;
use std::time::{Duration, Instant};

pub(super) const MAX_SAFE_ALPHA: f32 = 0.65;
pub(super) const ATTACK_TIME_MS: f32 = 120.0;
pub(super) const RELEASE_TIME_MS: f32 = 180.0;
pub(super) const MAX_STEP_MS: u64 = 100;
pub(super) const MAX_GAP_MS: u64 = 1000;
pub(super) const DEFAULT_STRENGTH: f32 = 0.55;
pub(super) const ACTIVE_THRESHOLD: f32 = 0.005;
pub(super) const INNER_RADIUS_MAX_SHRINK: f32 = 0.42;
pub(super) const ALPHA_EPSILON: f32 = 0.001;

pub(super) const MASK_W: usize = 128;
pub(super) const MASK_H: usize = 128;
pub(super) const MASK_RGBA_BYTES: usize = MASK_W * MASK_H * 4;
pub(super) const MASK_CLEAR_RADIUS: f32 = 0.55;
pub(super) const MASK_FULL_RADIUS: f32 = 1.0;

pub(super) const MAX_RECEIPT_AGE: Duration = Duration::from_millis(100);
pub(super) const MAX_LEASE: Duration = Duration::from_secs(30);

/// Required OpenVR overlay draw ordering (lower renders behind higher).
pub(super) const VIGNETTE_SORT_ORDER: u32 = 0;
pub(super) const CAMERA_SORT_ORDER: u32 = 10;
pub(super) const FLOOR_SORT_ORDER: u32 = 20;
pub(super) const RADAR_HUD_SORT_ORDER: u32 = 30;

/// Optional extension implemented once `SetOverlaySortOrder`/`GetOverlaySortOrder`
/// vtable slots are verified against `openvr_capi.h`.
pub(super) trait SortOrderBackend: TextureBackend {
    fn set_sort_order(&self, handle: u64, sort_order: u32) -> i32;
    fn get_sort_order(&self, handle: u64) -> Result<u32, i32>;
}

/// Overlay handles involved in sort-order verification. All present handles must
/// be non-zero and pairwise distinct so the vignette can never alias a safety layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OverlayHandles {
    pub vignette: u64,
    pub camera: Option<u64>,
    pub floor: u64,
    pub radar_hud: u64,
}

impl OverlayHandles {
    fn distinct_valid(self) -> bool {
        if self.vignette == 0 || self.floor == 0 || self.radar_hud == 0 {
            return false;
        }
        if self.vignette == self.floor
            || self.vignette == self.radar_hud
            || self.floor == self.radar_hud
        {
            return false;
        }
        if let Some(cam) = self.camera {
            if cam == 0 || cam == self.vignette || cam == self.floor || cam == self.radar_hud {
                return false;
            }
        }
        true
    }
}

/// Apply and read back overlay sort orders under one stable backend generation.
/// Returns `SafetyOrdering::Verified` ONLY if handles are distinct, every write
/// succeeds, every readback matches exactly, `vignette < min(floor, radar_hud)`,
/// and `generation()` did not change during the write/readback transaction.
/// The returned proof is bound to `handles.vignette` and `gen` and cannot be
/// forged or reused with another overlay handle outside this module.
pub(super) fn verify_and_apply_sort_order(
    backend: &impl SortOrderBackend,
    handles: OverlayHandles,
) -> SafetyOrdering {
    if !handles.distinct_valid() {
        return SafetyOrdering::Unverified;
    }
    let gen = backend.generation();
    let pairs: [(Option<u64>, u32); 4] = [
        (Some(handles.vignette), VIGNETTE_SORT_ORDER),
        (handles.camera, CAMERA_SORT_ORDER),
        (Some(handles.floor), FLOOR_SORT_ORDER),
        (Some(handles.radar_hud), RADAR_HUD_SORT_ORDER),
    ];

    for (opt_h, order) in pairs {
        if let Some(h) = opt_h {
            if backend.generation() != gen || backend.set_sort_order(h, order) != 0 {
                return SafetyOrdering::Unverified;
            }
        }
    }
    let mut read_v = None;
    let mut read_f = None;
    let mut read_r = None;
    for (opt_h, expected) in pairs {
        if let Some(h) = opt_h {
            if backend.generation() != gen {
                return SafetyOrdering::Unverified;
            }
            let Ok(actual) = backend.get_sort_order(h) else {
                return SafetyOrdering::Unverified;
            };
            if actual != expected {
                return SafetyOrdering::Unverified;
            }
            if h == handles.vignette {
                read_v = Some(actual);
            } else if h == handles.floor {
                read_f = Some(actual);
            } else if h == handles.radar_hud {
                read_r = Some(actual);
            }
        }
    }
    if backend.generation() != gen {
        return SafetyOrdering::Unverified;
    }
    let (Some(v), Some(f), Some(r)) = (read_v, read_f, read_r) else {
        return SafetyOrdering::Unverified;
    };
    let min_safety = f.min(r);
    if v < min_safety {
        SafetyOrdering::Verified(VerifiedSortOrder {
            vignette_handle: handles.vignette,
            backend_generation: gen,
            vignette_sort_order: v,
            safety_hud_sort_order: min_safety,
        })
    } else {
        SafetyOrdering::Unverified
    }
}

/// Pure Rust mirror of `vrfusion::ComfortVignetteInput`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct VignetteInput {
    pub enabled: bool,
    pub timestamp_ms: u64,
    pub stick_turn_rate_norm: f32,
    pub tracking_lost: bool,
    pub reconnecting: bool,
    pub configured_strength: f32,
}

impl Default for VignetteInput {
    fn default() -> Self {
        Self {
            enabled: false,
            timestamp_ms: 0,
            stick_turn_rate_norm: 0.0,
            tracking_lost: false,
            reconnecting: false,
            configured_strength: DEFAULT_STRENGTH,
        }
    }
}

/// Pure Rust mirror of `vrfusion::ComfortVignetteOutput`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct VignetteOutput {
    pub alpha: f32,
    pub inner_radius: f32,
    pub active: bool,
    pub preserves_safety_alerts: bool,
}

impl Default for VignetteOutput {
    fn default() -> Self {
        Self {
            alpha: 0.0,
            inner_radius: 1.0,
            active: false,
            preserves_safety_alerts: true,
        }
    }
}

/// Pure Rust mirror of `vrfusion::ComfortVignettePolicy`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ComfortVignettePolicy {
    alpha: f32,
    has_timestamp: bool,
    last_timestamp_ms: u64,
}

impl ComfortVignettePolicy {
    pub(super) fn reset(&mut self) {
        self.alpha = 0.0;
        self.has_timestamp = false;
        self.last_timestamp_ms = 0;
    }

    pub(super) fn update(&mut self, input: VignetteInput) -> VignetteOutput {
        if !input.enabled {
            self.reset();
            return VignetteOutput::default();
        }
        if !input.stick_turn_rate_norm.is_finite() || !input.configured_strength.is_finite() {
            self.reset();
            return VignetteOutput::default();
        }
        if self.has_timestamp && input.timestamp_ms < self.last_timestamp_ms {
            self.reset();
            return VignetteOutput::default();
        }
        // Duplicate timestamps must stay immutable: never snap an active vignette to 0.
        if self.has_timestamp && input.timestamp_ms == self.last_timestamp_ms {
            return self.current();
        }

        let mut dt_ms = 0u64;
        if self.has_timestamp {
            let raw_dt = input.timestamp_ms - self.last_timestamp_ms;
            if raw_dt > MAX_GAP_MS && !input.tracking_lost && !input.reconnecting {
                self.alpha = 0.0;
            }
            dt_ms = raw_dt.min(MAX_STEP_MS);
        }
        self.has_timestamp = true;
        self.last_timestamp_ms = input.timestamp_ms;

        let cap = input.configured_strength.clamp(0.0, MAX_SAFE_ALPHA);
        let turn_norm = input.stick_turn_rate_norm.abs().clamp(0.0, 1.0);
        let mut target = turn_norm * cap;
        if input.tracking_lost || input.reconnecting {
            target = target.max(cap);
        }

        if dt_ms > 0 {
            if target > self.alpha {
                let step = (dt_ms as f32 / ATTACK_TIME_MS) * MAX_SAFE_ALPHA;
                self.alpha = target.min(self.alpha + step);
            } else if target < self.alpha {
                let step = (dt_ms as f32 / RELEASE_TIME_MS) * MAX_SAFE_ALPHA;
                self.alpha = target.max(self.alpha - step);
            }
        }

        self.alpha = self.alpha.clamp(0.0, MAX_SAFE_ALPHA);
        self.current()
    }

    pub(super) fn current(&self) -> VignetteOutput {
        let inner_radius = 1.0 - (self.alpha / MAX_SAFE_ALPHA) * INNER_RADIUS_MAX_SHRINK;
        VignetteOutput {
            alpha: self.alpha,
            inner_radius,
            active: self.alpha > ACTIVE_THRESHOLD,
            preserves_safety_alerts: true,
        }
    }
}

/// Process-local opaque owner/epoch/lease scope. Never a physical/device ID.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Scope {
    pub owner: u64,
    pub epoch: u64,
    pub lease: u64,
}

impl Scope {
    fn valid(self) -> bool {
        self.owner != 0 && self.epoch != 0 && self.lease != 0
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Lease {
    pub scope: Scope,
    pub opened: Instant,
    pub expires: Instant,
}

impl Lease {
    fn current(self, now: Instant) -> bool {
        self.scope.valid()
            && self
                .expires
                .checked_duration_since(self.opened)
                .is_some_and(|d| !d.is_zero() && d <= MAX_LEASE)
            && now >= self.opened
            && now < self.expires
    }
}

/// Opaque proof produced solely by `verify_and_apply_sort_order`.
/// Private fields prevent external fabrication or handle substitution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct VerifiedSortOrder {
    vignette_handle: u64,
    backend_generation: u64,
    vignette_sort_order: u32,
    safety_hud_sort_order: u32,
}

impl VerifiedSortOrder {
    pub(super) fn is_verified_for(self, handle: u64, generation: u64) -> bool {
        handle != 0
            && self.vignette_handle == handle
            && self.backend_generation == generation
            && self.vignette_sort_order < self.safety_hud_sort_order
    }
}

/// Compositor safety-ordering proof bound to one exact vignette handle and
/// backend generation. Unverified, wrong-handle, stale-generation, or inverted
/// ordering keeps H5 strictly inactive so it can never cover or mutate
/// `radar_hud` or `floor_grid`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SafetyOrdering {
    Unverified,
    Verified(VerifiedSortOrder),
}

impl SafetyOrdering {
    pub(super) fn is_verified_for(self, handle: u64, generation: u64) -> bool {
        match self {
            SafetyOrdering::Unverified => false,
            SafetyOrdering::Verified(proof) => proof.is_verified_for(handle, generation),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Current {
    Missing,
    Ambiguous,
    Exact { scope: Scope, sequence: u64 },
}

/// Explicit, independently supplied state receipt for one monotonic frame.
/// `stick_turn_rate_norm: None` means no real thumbstick source exists (never guessed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Receipt {
    pub scope: Scope,
    pub sequence: u64,
    pub captured: Instant,
    pub timestamp_ms: u64,
    pub enabled: bool,
    pub stick_turn_rate_norm: Option<f32>,
    pub tracking_lost: bool,
    pub reconnecting: bool,
    pub configured_strength: f32,
}

impl Receipt {
    fn same_payload(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.sequence == other.sequence
            && self.captured == other.captured
            && self.timestamp_ms == other.timestamp_ms
            && self.enabled == other.enabled
            && match (self.stick_turn_rate_norm, other.stick_turn_rate_norm) {
                (None, None) => true,
                (Some(a), Some(b)) => a.to_bits() == b.to_bits(),
                _ => false,
            }
            && self.tracking_lost == other.tracking_lost
            && self.reconnecting == other.reconnecting
            && self.configured_strength.to_bits() == other.configured_strength.to_bits()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Presentation {
    Visible { alpha: u32 },
    Hidden,
    SuppressionFailed,
}

impl Presentation {
    fn visible(alpha: f32) -> Self {
        Self::Visible {
            alpha: alpha.to_bits(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OpenError {
    InvalidInput,
    SafetyOrderingUnverified,
    SuppressionFailed,
}

/// Generate a pure-black `(0, 0, 0, a)` feathered radial RGBA mask.
/// Center is fully transparent (`a = 0`); corners are opaque (`a = 255`) so
/// `TextureBackend::alpha` directly scales edge opacity into `[0, MAX_SAFE_ALPHA]`.
pub(super) fn build_radial_mask() -> Vec<u8> {
    let mut rgba = vec![0u8; MASK_RGBA_BYTES];
    let inv_span = 1.0 / (MASK_FULL_RADIUS - MASK_CLEAR_RADIUS);
    for y in 0..MASK_H {
        let ny = ((y as f32 + 0.5) / MASK_H as f32) * 2.0 - 1.0;
        for x in 0..MASK_W {
            let nx = ((x as f32 + 0.5) / MASK_W as f32) * 2.0 - 1.0;
            let r = (nx * nx + ny * ny).sqrt();
            let t = ((r - MASK_CLEAR_RADIUS) * inv_span).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            let a = (smooth * 255.0).round().clamp(0.0, 255.0) as u8;
            let idx = (y * MASK_W + x) * 4;
            rgba[idx + 3] = a;
        }
    }
    rgba
}

/// Offline presentation seam for H5 comfort vignette over `TextureBackend`.
/// Keeps one static radial mask uploaded per continuous active period (ordinary
/// fade-out suppresses and clears the surface, so a later activation re-uploads
/// cleanly). Modulates opacity solely via `alpha(...)`, failing closed on any
/// ambiguity, expiry, unverified sort order, generation change (retiring the
/// presenter so a new `open(...)` must re-verify `SafetyOrdering`), or backend error.
pub(super) struct VignettePresenter<'a, B: TextureBackend> {
    backend: &'a B,
    handle: u64,
    lease: Lease,
    ordering: SafetyOrdering,
    policy: ComfortVignettePolicy,
    mask: Vec<u8>,
    closed: bool,
    high_sequence: u64,
    last_tick: Instant,
    last_accepted: Option<Receipt>,
    generation: u64,
    uploaded: bool,
    visible: bool,
    suppressed: bool,
    sent_alpha: f32,
}

impl<'a, B: TextureBackend> VignettePresenter<'a, B> {
    fn open(
        backend: &'a B,
        handle: u64,
        lease: Lease,
        ordering: SafetyOrdering,
        enabled: bool,
        now: Instant,
    ) -> Result<Self, OpenError> {
        if handle == 0 || !enabled || !lease.current(now) {
            return Err(OpenError::InvalidInput);
        }
        let initial_generation = backend.generation();
        if !ordering.is_verified_for(handle, initial_generation) {
            return Err(OpenError::SafetyOrderingUnverified);
        }
        let mut p = Self {
            backend,
            handle,
            lease,
            ordering,
            policy: ComfortVignettePolicy::default(),
            mask: build_radial_mask(),
            closed: false,
            high_sequence: 0,
            last_tick: now,
            last_accepted: None,
            generation: initial_generation,
            uploaded: false,
            visible: false,
            suppressed: false,
            sent_alpha: 0.0,
        };
        if p.suppress() != Presentation::Hidden || p.generation != initial_generation {
            return Err(OpenError::SuppressionFailed);
        }
        Ok(p)
    }

    /// Production-linked convenience constructor that verifies sort orders
    /// across all overlay handles via write + readback before opening.
    pub(super) fn open_with_sort_order(
        backend: &'a B,
        handles: OverlayHandles,
        lease: Lease,
        enabled: bool,
        now: Instant,
    ) -> Result<Self, OpenError>
    where
        B: SortOrderBackend,
    {
        if !handles.distinct_valid() || !enabled || !lease.current(now) {
            return Err(OpenError::InvalidInput);
        }
        let ordering = verify_and_apply_sort_order(backend, handles);
        Self::open(backend, handles.vignette, lease, ordering, enabled, now)
    }

    fn suppress(&mut self) -> Presentation {
        self.visible = false;
        self.uploaded = false;
        self.sent_alpha = 0.0;
        let generation = self.backend.generation();
        let a = self.backend.alpha(self.handle, 0.0);
        let stable_a = generation == self.backend.generation();
        let h = self.backend.hide(self.handle);
        let stable_h = generation == self.backend.generation();
        let c = self.backend.clear(self.handle);
        let stable_c = generation == self.backend.generation();
        self.generation = generation;
        self.suppressed = a == 0 && h == 0 && c == 0 && stable_a && stable_h && stable_c;
        if self.suppressed {
            Presentation::Hidden
        } else {
            Presentation::SuppressionFailed
        }
    }

    pub(super) fn close(&mut self) -> Presentation {
        self.closed = true;
        self.policy.reset();
        self.last_accepted = None;
        if self.suppressed && self.backend.generation() == self.generation {
            Presentation::Hidden
        } else {
            self.suppress()
        }
    }

    fn time_current(&mut self, captured: Instant, now: Instant) -> bool {
        if now < self.last_tick || !self.lease.current(now) {
            return false;
        }
        self.last_tick = now;
        now.checked_duration_since(captured)
            .is_some_and(|age| age < MAX_RECEIPT_AGE)
    }

    pub(super) fn tick_with_clock(
        &mut self,
        current: Current,
        receipt: Option<&Receipt>,
        mut clock: impl FnMut() -> Instant,
    ) -> Presentation {
        let now = clock();
        if self.closed
            || !self.ordering.is_verified_for(self.handle, self.generation)
            || now < self.last_tick
            || !self.lease.current(now)
        {
            return self.close();
        }
        self.last_tick = now;

        let Current::Exact { scope, sequence } = current else {
            return self.close();
        };
        if scope != self.lease.scope || sequence == 0 || sequence < self.high_sequence {
            return self.close();
        }
        let Some(receipt) = receipt else {
            return self.close();
        };
        if receipt.scope != scope
            || receipt.sequence != sequence
            || receipt.captured < self.lease.opened
            || !now
                .checked_duration_since(receipt.captured)
                .is_some_and(|age| age < MAX_RECEIPT_AGE)
        {
            return self.close();
        }
        if !receipt.configured_strength.is_finite()
            || receipt
                .stick_turn_rate_norm
                .is_some_and(|v| !v.is_finite())
        {
            return self.close();
        }
        if let Some(prev) = self.last_accepted {
            if sequence == prev.sequence && !receipt.same_payload(&prev) {
                return self.close();
            }
            if sequence > prev.sequence
                && (receipt.captured < prev.captured || receipt.timestamp_ms < prev.timestamp_ms)
            {
                return self.close();
            }
        }

        // Any backend generation change retires this presenter so a new open()
        // must re-confirm SafetyOrdering on the recreated compositor/device.
        let generation = self.backend.generation();
        if generation != self.generation {
            return self.close();
        }

        let policy_out = self.policy.update(VignetteInput {
            enabled: receipt.enabled,
            timestamp_ms: receipt.timestamp_ms,
            // Never fabricate stick turn rate when no real source is attached.
            stick_turn_rate_norm: receipt.stick_turn_rate_norm.unwrap_or(0.0),
            tracking_lost: receipt.tracking_lost,
            reconnecting: receipt.reconnecting,
            configured_strength: receipt.configured_strength,
        });

        self.high_sequence = sequence;
        self.last_accepted = Some(*receipt);

        if !receipt.enabled || !policy_out.active {
            if !self.suppressed {
                let suppressed = self.suppress();
                if suppressed != Presentation::Hidden {
                    return self.close();
                }
            }
            return if self.backend.generation() == generation {
                Presentation::Hidden
            } else {
                self.close()
            };
        }

        if !self.uploaded {
            if !self.time_current(receipt.captured, clock())
                || self.backend.generation() != generation
            {
                return self.close();
            }
            // Clear suppressed BEFORE calling upload so any partial upload or
            // post-upload expiry/generation failure always runs full cleanup.
            self.suppressed = false;
            if self
                .backend
                .upload(self.handle, &self.mask, MASK_W as u32, MASK_H as u32)
                != 0
                || self.backend.generation() != generation
                || !self.time_current(receipt.captured, clock())
            {
                return self.close();
            }
            self.uploaded = true;
        }

        if !self.visible || (policy_out.alpha - self.sent_alpha).abs() >= ALPHA_EPSILON {
            if self.backend.generation() != generation {
                return self.close();
            }
            self.suppressed = false;
            if self.backend.alpha(self.handle, policy_out.alpha) != 0
                || self.backend.generation() != generation
                || !self.time_current(receipt.captured, clock())
            {
                return self.close();
            }
            self.sent_alpha = policy_out.alpha;
        }

        if !self.visible {
            if self.backend.generation() != generation {
                return self.close();
            }
            self.suppressed = false;
            if self.backend.show(self.handle) != 0
                || self.backend.generation() != generation
                || !self.time_current(receipt.captured, clock())
            {
                return self.close();
            }
            self.visible = true;
        }

        // Even a cached frame with no backend calls needs final freshness and
        // generation evidence. Report only the opacity actually sent.
        if self.time_current(receipt.captured, clock())
            && self.backend.generation() == generation
        {
            Presentation::visible(self.sent_alpha)
        } else {
            self.close()
        }
    }

    pub(super) fn current_policy(&self) -> VignetteOutput {
        self.policy.current()
    }
}

impl<B: TextureBackend> Drop for VignettePresenter<'_, B> {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    #[derive(Default)]
    struct MockState {
        generation: u64,
        uploads: u64,
        alphas: Vec<f32>,
        shows: u64,
        hides: u64,
        clears: u64,
        clear_attempts: u64,
        touched_handles: Vec<(u64, &'static str)>,
        sort_orders: HashMap<u64, u32>,
        fail_upload: bool,
        fail_alpha: bool,
        fail_show: bool,
        fail_hide: bool,
        fail_clear: bool,
        fail_set_sort: bool,
        fail_get_sort: bool,
        corrupt_readback: Option<(u64, u32)>,
        bump_gen_on_show: bool,
        bump_gen_on_hide: bool,
        bump_gen_on_get_sort: bool,
    }

    #[derive(Default)]
    struct MockBackend {
        state: RefCell<MockState>,
    }

    impl TextureBackend for MockBackend {
        fn generation(&self) -> u64 {
            self.state.borrow().generation
        }
        fn upload(&self, handle: u64, _rgba: &[u8], _w: u32, _h: u32) -> i32 {
            let mut s = self.state.borrow_mut();
            s.touched_handles.push((handle, "upload"));
            if s.fail_upload {
                return -1;
            }
            s.uploads += 1;
            0
        }
        fn alpha(&self, handle: u64, value: f32) -> i32 {
            let mut s = self.state.borrow_mut();
            s.touched_handles.push((handle, "alpha"));
            if s.fail_alpha {
                return -2;
            }
            s.alphas.push(value);
            0
        }
        fn show(&self, handle: u64) -> i32 {
            let mut s = self.state.borrow_mut();
            s.touched_handles.push((handle, "show"));
            if s.bump_gen_on_show {
                s.generation += 1;
                s.bump_gen_on_show = false;
            }
            if s.fail_show {
                return -3;
            }
            s.shows += 1;
            0
        }
        fn hide(&self, handle: u64) -> i32 {
            let mut s = self.state.borrow_mut();
            s.touched_handles.push((handle, "hide"));
            if s.bump_gen_on_hide {
                s.generation += 1;
                s.bump_gen_on_hide = false;
            }
            if s.fail_hide {
                return -4;
            }
            s.hides += 1;
            0
        }
        fn clear(&self, handle: u64) -> i32 {
            let mut s = self.state.borrow_mut();
            s.touched_handles.push((handle, "clear"));
            s.clear_attempts += 1;
            if s.fail_clear {
                return -5;
            }
            s.clears += 1;
            0
        }
    }

    impl SortOrderBackend for MockBackend {
        fn set_sort_order(&self, handle: u64, sort_order: u32) -> i32 {
            let mut s = self.state.borrow_mut();
            if s.fail_set_sort {
                return -10;
            }
            s.sort_orders.insert(handle, sort_order);
            0
        }
        fn get_sort_order(&self, handle: u64) -> Result<u32, i32> {
            let mut s = self.state.borrow_mut();
            if s.bump_gen_on_get_sort {
                s.generation += 1;
                s.bump_gen_on_get_sort = false;
            }
            if s.fail_get_sort {
                return Err(-11);
            }
            if let Some((bad_h, bad_val)) = s.corrupt_readback {
                if handle == bad_h {
                    return Ok(bad_val);
                }
            }
            s.sort_orders.get(&handle).copied().ok_or(-12)
        }
    }

    fn base_lease(now: Instant) -> Lease {
        Lease {
            scope: Scope {
                owner: 1,
                epoch: 2,
                lease: 3,
            },
            opened: now,
            expires: now + Duration::from_secs(10),
        }
    }

    fn valid_handles() -> OverlayHandles {
        OverlayHandles {
            vignette: 101,
            camera: Some(102),
            floor: 103,
            radar_hud: 104,
        }
    }

    fn verified_order_for(vignette_handle: u64, backend_generation: u64) -> SafetyOrdering {
        SafetyOrdering::Verified(VerifiedSortOrder {
            vignette_handle,
            backend_generation,
            vignette_sort_order: VIGNETTE_SORT_ORDER,
            safety_hud_sort_order: FLOOR_SORT_ORDER,
        })
    }

    fn make_receipt(lease: Lease, seq: u64, now: Instant, ts_ms: u64) -> Receipt {
        Receipt {
            scope: lease.scope,
            sequence: seq,
            captured: now,
            timestamp_ms: ts_ms,
            enabled: true,
            stick_turn_rate_norm: Some(1.0),
            tracking_lost: false,
            reconnecting: false,
            configured_strength: 0.55,
        }
    }

    #[test]
    fn sort_order_verification_requires_distinct_handles_readback_and_stable_generation() {
        let now = Instant::now();
        let lease = base_lease(now);

        // Happy path: write + readback + generation match -> Verified & open_with_sort_order Ok.
        {
            let backend = MockBackend::default();
            let ord = verify_and_apply_sort_order(&backend, valid_handles());
            assert_eq!(
                ord,
                SafetyOrdering::Verified(VerifiedSortOrder {
                    vignette_handle: 101,
                    backend_generation: 0,
                    vignette_sort_order: VIGNETTE_SORT_ORDER,
                    safety_hud_sort_order: FLOOR_SORT_ORDER,
                })
            );
            let mut p = VignettePresenter::open_with_sort_order(
                &backend,
                valid_handles(),
                lease,
                true,
                now,
            )
            .unwrap();
            assert_eq!(p.close(), Presentation::Hidden);
        }

        // Aliased handles (vignette == floor or vignette == hud or cam == floor) must be rejected.
        for bad in [
            OverlayHandles {
                vignette: 103,
                ..valid_handles()
            },
            OverlayHandles {
                vignette: 104,
                ..valid_handles()
            },
            OverlayHandles {
                camera: Some(103),
                ..valid_handles()
            },
            OverlayHandles {
                floor: 0,
                ..valid_handles()
            },
        ] {
            let backend = MockBackend::default();
            assert_eq!(
                verify_and_apply_sort_order(&backend, bad),
                SafetyOrdering::Unverified
            );
            assert_eq!(
                VignettePresenter::open_with_sort_order(&backend, bad, lease, true, now).err(),
                Some(OpenError::InvalidInput)
            );
            assert_eq!(backend.state.borrow().uploads, 0);
            assert!(backend.state.borrow().touched_handles.is_empty());
            assert!(backend.state.borrow().sort_orders.is_empty());
        }

        // Failed write, failed readback, corrupted readback, or generation drift -> Unverified.
        {
            let b1 = MockBackend::default();
            b1.state.borrow_mut().fail_set_sort = true;
            assert_eq!(
                verify_and_apply_sort_order(&b1, valid_handles()),
                SafetyOrdering::Unverified
            );

            let b2 = MockBackend::default();
            b2.state.borrow_mut().fail_get_sort = true;
            assert_eq!(
                verify_and_apply_sort_order(&b2, valid_handles()),
                SafetyOrdering::Unverified
            );

            let b3 = MockBackend::default();
            b3.state.borrow_mut().corrupt_readback = Some((101, 25)); // readback >= floor(20)
            assert_eq!(
                verify_and_apply_sort_order(&b3, valid_handles()),
                SafetyOrdering::Unverified
            );

            let b4 = MockBackend::default();
            b4.state.borrow_mut().bump_gen_on_get_sort = true;
            assert_eq!(
                verify_and_apply_sort_order(&b4, valid_handles()),
                SafetyOrdering::Unverified
            );
            let b5 = MockBackend::default();
            b5.state.borrow_mut().bump_gen_on_get_sort = true;
            assert_eq!(
                VignettePresenter::open_with_sort_order(&b5, valid_handles(), lease, true, now)
                    .err(),
                Some(OpenError::SafetyOrderingUnverified)
            );
        }
    }

    #[test]
    fn policy_matches_cpp_golden_trace() {
        let mut p = ComfortVignettePolicy::default();
        let o0 = p.update(VignetteInput::default());
        assert_eq!(o0.alpha, 0.0);
        assert_eq!(o0.inner_radius, 1.0);
        assert!(!o0.active);
        assert!(o0.preserves_safety_alerts);

        let o1 = p.update(VignetteInput {
            enabled: true,
            timestamp_ms: 1000,
            stick_turn_rate_norm: 1.0,
            configured_strength: 0.99,
            ..Default::default()
        });
        assert_eq!(o1.alpha, 0.0);
        let o2 = p.update(VignetteInput {
            enabled: true,
            timestamp_ms: 1060,
            stick_turn_rate_norm: 1.0,
            configured_strength: 0.99,
            ..Default::default()
        });
        assert!((o2.alpha - 0.325).abs() < 1e-6);
        assert!((o2.inner_radius - 0.79).abs() < 1e-6);
        assert!(o2.active);
        let o_dup = p.update(VignetteInput {
            enabled: true,
            timestamp_ms: 1060,
            stick_turn_rate_norm: 0.0,
            configured_strength: 0.55,
            ..Default::default()
        });
        assert_eq!(o_dup.alpha, o2.alpha);
        let o3 = p.update(VignetteInput {
            enabled: true,
            timestamp_ms: 1160,
            stick_turn_rate_norm: 1.0,
            configured_strength: 0.99,
            ..Default::default()
        });
        assert!((o3.alpha - 0.65).abs() < 1e-6);
        assert!((o3.inner_radius - 0.58).abs() < 1e-6);
        let o4 = p.update(VignetteInput {
            enabled: true,
            timestamp_ms: 1250,
            stick_turn_rate_norm: 0.0,
            configured_strength: 0.55,
            ..Default::default()
        });
        assert!((o4.alpha - 0.325).abs() < 1e-6);
        assert_eq!(
            p.update(VignetteInput {
                enabled: true,
                timestamp_ms: 2500,
                stick_turn_rate_norm: 0.0,
                configured_strength: 0.55,
                ..Default::default()
            })
            .alpha,
            0.0
        );
        let o_lost1 = p.update(VignetteInput {
            enabled: true,
            timestamp_ms: 2600,
            tracking_lost: true,
            configured_strength: 0.55,
            ..Default::default()
        });
        assert!((o_lost1.alpha - (100.0f32 / 120.0 * 0.65).min(0.55)).abs() < 1e-6);
        assert!(
            (p.update(VignetteInput {
                enabled: true,
                timestamp_ms: 5000,
                tracking_lost: true,
                configured_strength: 0.55,
                ..Default::default()
            })
            .alpha
                - 0.55)
                .abs()
                < 1e-6
        );
        assert_eq!(
            p.update(VignetteInput {
                enabled: true,
                timestamp_ms: 4999,
                tracking_lost: true,
                configured_strength: 0.55,
                ..Default::default()
            })
            .alpha,
            0.0
        );
        let _ = p.update(VignetteInput {
            enabled: true,
            timestamp_ms: 6000,
            stick_turn_rate_norm: 1.0,
            configured_strength: 0.55,
            ..Default::default()
        });
        assert_eq!(
            p.update(VignetteInput {
                enabled: true,
                timestamp_ms: 6050,
                stick_turn_rate_norm: f32::NAN,
                configured_strength: 0.55,
                ..Default::default()
            })
            .alpha,
            0.0
        );
    }

    #[test]
    fn radial_mask_is_pure_black_centered_and_monotonic() {
        let mask = build_radial_mask();
        assert_eq!(mask.len(), MASK_RGBA_BYTES);
        for px in mask.chunks_exact(4) {
            assert_eq!(&px[..3], &[0, 0, 0]);
        }
        let alpha_at = |x: usize, y: usize| mask[(y * MASK_W + x) * 4 + 3];
        assert_eq!(alpha_at(MASK_W / 2, MASK_H / 2), 0);
        assert_eq!(alpha_at(0, 0), 255);
        assert_eq!(alpha_at(MASK_W - 1, MASK_H - 1), 255);
        let mut prev = 0u8;
        for x in (MASK_W / 2)..MASK_W {
            let a = alpha_at(x, MASK_H / 2);
            assert!(a >= prev);
            prev = a;
        }
    }

    #[test]
    fn sort_order_proof_rejects_handle_substitution_without_touching_hud() {
        let now = Instant::now();
        let lease = base_lease(now);
        let handles = OverlayHandles {
            vignette: 1,
            camera: None,
            floor: 2,
            radar_hud: 3,
        };
        let backend = MockBackend::default();
        let ord = verify_and_apply_sort_order(&backend, handles);
        assert!(ord.is_verified_for(1, 0));
        assert!(!ord.is_verified_for(2, 0));
        assert!(!ord.is_verified_for(3, 0));
        assert!(!ord.is_verified_for(0, 0));

        // Codex #481 reproducer: reusing proof for radar_hud (3) or floor (2)
        // must fail before alpha/hide/clear/upload/show is ever invoked.
        assert_eq!(
            VignettePresenter::open(&backend, 3, lease, ord, true, now).err(),
            Some(OpenError::SafetyOrderingUnverified)
        );
        assert_eq!(
            VignettePresenter::open(&backend, 2, lease, ord, true, now).err(),
            Some(OpenError::SafetyOrderingUnverified)
        );
        assert!(backend.state.borrow().touched_handles.is_empty());

        // Matching vignette handle (1) opens cleanly and touches only handle 1.
        let mut p = VignettePresenter::open(&backend, 1, lease, ord, true, now).unwrap();
        assert_eq!(p.close(), Presentation::Hidden);
        assert!(!backend.state.borrow().touched_handles.is_empty());
        assert!(backend
            .state
            .borrow()
            .touched_handles
            .iter()
            .all(|(h, _)| *h == 1));
    }

    #[test]
    fn stale_verified_order_and_open_gen_drift_fail_closed() {
        let now = Instant::now();
        let lease = base_lease(now);
        // Stale gen-0 proof rejected on gen-1 open; fresh gen-1 proof accepted.
        {
            let backend = MockBackend::default();
            {
                let mut p = VignettePresenter::open(
                    &backend,
                    31,
                    lease,
                    verified_order_for(31, 0),
                    true,
                    now,
                )
                .unwrap();
                assert_eq!(p.close(), Presentation::Hidden);
            }
            backend.state.borrow_mut().generation = 1;
            assert_eq!(
                VignettePresenter::open(
                    &backend,
                    31,
                    lease,
                    verified_order_for(31, 0),
                    true,
                    now
                )
                .err(),
                Some(OpenError::SafetyOrderingUnverified)
            );
            let mut p2 = VignettePresenter::open(
                &backend,
                31,
                lease,
                verified_order_for(31, 1),
                true,
                now,
            )
            .unwrap();
            assert_eq!(p2.close(), Presentation::Hidden);
        }
        // Drift between open() initial snapshot and suppress() snapshot (0 -> 1).
        {
            struct DriftOnSecondGen {
                calls: Cell<u64>,
                uploads: Cell<u64>,
                shows: Cell<u64>,
            }
            impl TextureBackend for DriftOnSecondGen {
                fn generation(&self) -> u64 {
                    let c = self.calls.get();
                    self.calls.set(c + 1);
                    if c == 0 {
                        0
                    } else {
                        1
                    }
                }
                fn upload(&self, _h: u64, _rgba: &[u8], _w: u32, _h2: u32) -> i32 {
                    self.uploads.set(self.uploads.get() + 1);
                    0
                }
                fn alpha(&self, _h: u64, _v: f32) -> i32 {
                    0
                }
                fn show(&self, _h: u64) -> i32 {
                    self.shows.set(self.shows.get() + 1);
                    0
                }
                fn hide(&self, _h: u64) -> i32 {
                    0
                }
                fn clear(&self, _h: u64) -> i32 {
                    0
                }
            }
            let backend = DriftOnSecondGen {
                calls: Cell::new(0),
                uploads: Cell::new(0),
                shows: Cell::new(0),
            };
            assert_eq!(
                VignettePresenter::open(&backend, 32, lease, verified_order_for(32, 0), true, now)
                    .err(),
                Some(OpenError::SuppressionFailed)
            );
            assert_eq!(backend.uploads.get(), 0);
            assert_eq!(backend.shows.get(), 0);
        }
    }

    #[test]
    fn cached_visible_receipt_expiry_runs_final_suppression() {
        let t0 = Instant::now();
        let lease = base_lease(t0);
        let backend = MockBackend::default();
        let mut p =
            VignettePresenter::open(&backend, 51, lease, verified_order_for(51, 0), true, t0)
                .unwrap();
        let r0 = make_receipt(lease, 1, t0, 1000);
        assert_eq!(
            p.tick_with_clock(
                Current::Exact { scope: lease.scope, sequence: 1 },
                Some(&r0),
                || t0
            ),
            Presentation::Hidden
        );
        let t1 = t0 + Duration::from_millis(50);
        let r1 = make_receipt(lease, 2, t1, 1050);
        assert!(matches!(
            p.tick_with_clock(
                Current::Exact { scope: lease.scope, sequence: 2 },
                Some(&r1),
                || t1
            ),
            Presentation::Visible { .. }
        ));
        let before = {
            let state = backend.state.borrow();
            (state.uploads, state.shows, state.hides, state.clear_attempts)
        };
        // Same immutable receipt, no upload/alpha/show needed. It is current
        // at entry but expires precisely at the final presentation check.
        let times = [
            t1 + MAX_RECEIPT_AGE - Duration::from_millis(1),
            t1 + MAX_RECEIPT_AGE,
        ];
        let mut calls = 0usize;
        assert_eq!(
            p.tick_with_clock(
                Current::Exact { scope: lease.scope, sequence: 2 },
                Some(&r1),
                || {
                    let t = times[calls.min(times.len() - 1)];
                    calls += 1;
                    t
                }
            ),
            Presentation::Hidden
        );
        assert!(p.closed);
        let state = backend.state.borrow();
        assert_eq!((state.uploads, state.shows), (before.0, before.1));
        assert!(state.hides > before.2);
        assert!(state.clear_attempts > before.3);
        assert_eq!(state.alphas.last(), Some(&0.0));
    }

    #[test]
    fn visible_alpha_reports_the_actual_applied_value_under_epsilon() {
        let t0 = Instant::now();
        let lease = base_lease(t0);
        let backend = MockBackend::default();
        let mut p =
            VignettePresenter::open(&backend, 52, lease, verified_order_for(52, 0), true, t0)
                .unwrap();
        let r0 = make_receipt(lease, 1, t0, 1000);
        let _ = p.tick_with_clock(
            Current::Exact { scope: lease.scope, sequence: 1 },
            Some(&r0),
            || t0
        );
        let t1 = t0 + Duration::from_millis(100);
        let mut r1 = make_receipt(lease, 2, t1, 1100);
        r1.configured_strength = 0.25;
        assert_eq!(
            p.tick_with_clock(
                Current::Exact { scope: lease.scope, sequence: 2 },
                Some(&r1),
                || t1
            ),
            Presentation::visible(0.25)
        );
        let alpha_calls = backend.state.borrow().alphas.len();
        let t2 = t1 + Duration::from_millis(1);
        let mut r2 = make_receipt(lease, 3, t2, 1101);
        r2.configured_strength = 0.2505;
        assert_eq!(
            p.tick_with_clock(
                Current::Exact { scope: lease.scope, sequence: 3 },
                Some(&r2),
                || t2
            ),
            Presentation::visible(0.25)
        );
        assert!((p.current_policy().alpha - 0.2505).abs() < 1e-6);
        assert_eq!(backend.state.borrow().alphas.len(), alpha_calls);
        assert_eq!(backend.state.borrow().alphas.last(), Some(&0.25));

        let t3 = t2 + Duration::from_millis(1);
        let mut r3 = make_receipt(lease, 4, t3, 1102);
        r3.configured_strength = 0.252;
        assert_eq!(
            p.tick_with_clock(
                Current::Exact { scope: lease.scope, sequence: 4 },
                Some(&r3),
                || t3
            ),
            Presentation::visible(0.252)
        );
        assert_eq!(backend.state.borrow().alphas.len(), alpha_calls + 1);
        assert_eq!(backend.state.borrow().alphas.last(), Some(&0.252));
    }

    #[test]
    fn post_upload_expiry_gen_retirement_and_stale_aba_session_fail_closed() {
        let t0 = Instant::now();
        let lease = base_lease(t0);

        // 1. One upload per continuous active period; gen bump retires presenter.
        {
            let backend = MockBackend::default();
            let mut p =
                VignettePresenter::open(&backend, 9, lease, verified_order_for(9, 0), true, t0)
                    .unwrap();
            let mut r0 = make_receipt(lease, 1, t0, 1000);
            r0.stick_turn_rate_norm = None;
            assert_eq!(
                p.tick_with_clock(
                    Current::Exact {
                        scope: lease.scope,
                        sequence: 1
                    },
                    Some(&r0),
                    || t0
                ),
                Presentation::Hidden
            );
            assert_eq!(backend.state.borrow().uploads, 0);
            for i in 0..10u64 {
                let now = t0 + Duration::from_millis(i * 20);
                let rec = Receipt {
                    scope: lease.scope,
                    sequence: 2 + i,
                    captured: now,
                    timestamp_ms: 1020 + i * 20,
                    enabled: true,
                    stick_turn_rate_norm: None,
                    tracking_lost: true,
                    reconnecting: false,
                    configured_strength: 0.50,
                };
                assert!(matches!(
                    p.tick_with_clock(
                        Current::Exact {
                            scope: lease.scope,
                            sequence: rec.sequence
                        },
                        Some(&rec),
                        || now
                    ),
                    Presentation::Visible { .. }
                ));
            }
            assert_eq!(backend.state.borrow().uploads, 1);
            assert_eq!(backend.state.borrow().shows, 1);
            backend.state.borrow_mut().generation += 1;
            let now = t0 + Duration::from_millis(220);
            let rec = Receipt {
                scope: lease.scope,
                sequence: 20,
                captured: now,
                timestamp_ms: 1220,
                enabled: true,
                stick_turn_rate_norm: None,
                tracking_lost: true,
                reconnecting: false,
                configured_strength: 0.50,
            };
            assert_eq!(
                p.tick_with_clock(
                    Current::Exact {
                        scope: lease.scope,
                        sequence: 20
                    },
                    Some(&rec),
                    || now
                ),
                Presentation::Hidden
            );
            assert!(p.closed);
            assert_eq!(backend.state.borrow().uploads, 1);
        }

        // 2. Post-upload expiry ([t1, t1, t1 + 100ms]) with fail_clear returns SuppressionFailed.
        {
            let backend = MockBackend::default();
            let mut p =
                VignettePresenter::open(&backend, 21, lease, verified_order_for(21, 0), true, t0)
                    .unwrap();
            let r1 = make_receipt(lease, 1, t0, 1000);
            let _ = p.tick_with_clock(
                Current::Exact {
                    scope: lease.scope,
                    sequence: 1,
                },
                Some(&r1),
                || t0,
            );
            let clears_before = backend.state.borrow().clear_attempts;
            backend.state.borrow_mut().fail_clear = true;
            let t1 = t0 + Duration::from_millis(50);
            let r2 = make_receipt(lease, 2, t1, 1050);
            let ticks = [t1, t1, t1 + MAX_RECEIPT_AGE];
            let mut idx = 0usize;
            assert_eq!(
                p.tick_with_clock(
                    Current::Exact {
                        scope: lease.scope,
                        sequence: 2
                    },
                    Some(&r2),
                    || {
                        let v = ticks[idx.min(ticks.len() - 1)];
                        idx += 1;
                        v
                    }
                ),
                Presentation::SuppressionFailed
            );
            assert_eq!(backend.state.borrow().shows, 0);
            assert!(backend.state.borrow().clear_attempts > clears_before);
        }

        // 3. Stale confirmation from prior session after idle/epoch change is rejected.
        {
            let backend = MockBackend::default();
            let stale = make_receipt(lease, 1, t0, 1000);
            {
                let mut old =
                    VignettePresenter::open(&backend, 24, lease, verified_order_for(24, 0), true, t0)
                        .unwrap();
                let _ = old.tick_with_clock(
                    Current::Exact {
                        scope: lease.scope,
                        sequence: 1,
                    },
                    Some(&stale),
                    || t0,
                );
            }
            let t1 = t0 + Duration::from_millis(30);
            let new_lease = Lease {
                scope: Scope {
                    owner: 1,
                    epoch: 3,
                    lease: 4,
                },
                opened: t1,
                expires: t1 + Duration::from_secs(10),
            };
            let mut new_p =
                VignettePresenter::open(&backend, 24, new_lease, verified_order_for(24, 0), true, t1)
                    .unwrap();
            assert_eq!(
                new_p.tick_with_clock(
                    Current::Exact {
                        scope: new_lease.scope,
                        sequence: 1
                    },
                    Some(&stale),
                    || t1
                ),
                Presentation::Hidden
            );
            assert!(new_p.closed);
            assert_eq!(backend.state.borrow().uploads, 0);
        }
    }
}
