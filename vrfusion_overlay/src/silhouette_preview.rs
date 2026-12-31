//! F7 presentation seam only. There is deliberately no command, file, socket,
//! camera, SDK or runtime source for these receipts. An authorized in-process
//! calibration owner must supply current evidence on every render tick and own
//! a dedicated, initially hidden overlay handle. Nothing here proves identity,
//! physical geometry, calibration accuracy or safety.
use super::texture_backend::TextureBackend;
use std::time::{Duration, Instant};

const MASK_W: usize = 40;
const MASK_H: usize = 30;
const MASK_BYTES: usize = MASK_W * MASK_H / 8;
const MAX_AGE: Duration = Duration::from_millis(100);
// Bounded explicit preview lease, never renewed by image delivery.
const MAX_LEASE: Duration = Duration::from_secs(30);
const TILE: usize = 4;
pub(super) const PREVIEW_W: usize = 164;
pub(super) const PREVIEW_H: usize = 140;
const RGBA_BYTES: usize = PREVIEW_W * PREVIEW_H * 4;
const MASK_X: usize = 2;
const MASK_Y: usize = 18;

// Opaque process-local owner and lease revisions, not physical identity.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Scope {
    pub owner: u64,
    pub epoch: u64,
    pub lease: u64,
}
impl Scope {
    fn valid(self) -> bool { self.owner != 0 && self.epoch != 0 && self.lease != 0 }
}

#[derive(Clone, Copy)]
pub(super) struct Lease {
    pub scope: Scope,
    pub opened: Instant,
    pub expires: Instant,
}
impl Lease {
    fn current(self, now: Instant) -> bool {
        self.scope.valid()
            && self.expires.checked_duration_since(self.opened).is_some_and(|d| !d.is_zero() && d <= MAX_LEASE)
            && now >= self.opened && now < self.expires
    }
}

// `Exact` is a caller assertion of independent unique player binding, owner,
// current epoch and receipt, not a way to infer those from the bitmap itself.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Current {
    Missing,
    Ambiguous,
    Exact { scope: Scope, sequence: u64 },
}

pub(super) struct Receipt<'a> {
    pub scope: Scope,
    pub sequence: u64,
    // Same local monotonic clock as Lease/now. Never use a receive timestamp
    // to rejuvenate an old capture or compare different process clocks.
    pub captured: Instant,
    pub mask: &'a [u8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Presentation {
    Visible,
    Hidden,
    // No claim that stale content is physically invisible when suppression
    // calls fail. Caller must retry/retire/destroy its dedicated handle.
    SuppressionFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OpenError {
    InvalidInput,
    // Even if Drop retries suppression, its outcome is not returned here.
    // Stop using and destroy the caller-owned dedicated handle.
    SuppressionFailed,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Accepted { sequence: u64, captured: Instant, mask: [u8; MASK_BYTES] }

/// The backend is the very same RGBA texture interface used by the production
/// OpenVR/D3D11 overlay. Keep it borrowed until close/Drop and do not reuse the
/// handle for other layers. Caller must keep ticking while the handle exists;
/// expiry is checked at each tick, not an asynchronous timer.
pub(super) struct Preview<'a, B: TextureBackend> {
    backend: &'a B,
    handle: u64,
    lease: Lease,
    closed: bool,
    high_sequence: u64,
    last_tick: Instant,
    accepted: Option<Accepted>,
    visible: bool,
    suppressed: bool,
    generation: u64,
    pixels: Vec<u8>,
}
impl<'a, B: TextureBackend> Preview<'a, B> {
    // Never open on zero handle, missing opt-in or invalid/expired lease.
    // `enabled` must be explicitly supplied by the current calibration owner.
    pub(super) fn open(backend: &'a B, handle: u64, lease: Lease, enabled: bool, now: Instant) -> Result<Self, OpenError> {
        if handle == 0 || !enabled || !lease.current(now) { return Err(OpenError::InvalidInput); }
        let mut p = Self { backend, handle, lease, closed: false, high_sequence: 0, last_tick: now,
            accepted: None, visible: false, suppressed: false, generation: backend.generation(), pixels: vec![0; RGBA_BYTES] };
        // Clear any unexpected prior texture before first rendering. If the
        // caller's dedicated surface cannot be reset, no preview is opened.
        if p.suppress() != Presentation::Hidden { return Err(OpenError::SuppressionFailed); }
        Ok(p)
    }

    fn suppress(&mut self) -> Presentation {
        self.visible = false;
        self.pixels.fill(0);
        // Attempt every independent suppression mechanism even on error;
        // no successful call is assumed to imply another call succeeded.
        let generation = self.backend.generation();
        let a = self.backend.alpha(self.handle, 0.0);
        let stable_a = generation == self.backend.generation();
        let h = self.backend.hide(self.handle);
        let stable_h = generation == self.backend.generation();
        let c = self.backend.clear(self.handle);
        let stable_c = generation == self.backend.generation();
        self.generation = generation;
        self.suppressed = a == 0 && h == 0 && c == 0 && stable_a && stable_h && stable_c;
        if self.suppressed { Presentation::Hidden } else { Presentation::SuppressionFailed }
    }
    pub(super) fn close(&mut self) -> Presentation {
        self.closed = true;
        self.accepted = None;
        if self.suppressed && self.backend.generation() == self.generation { Presentation::Hidden } else { self.suppress() }
    }

    fn time_current(&mut self, captured: Instant, now: Instant) -> bool {
        if now < self.last_tick || !self.lease.current(now) { return false; }
        self.last_tick = now;
        now.checked_duration_since(captured).is_some_and(|age| age < MAX_AGE)
    }

    // Both current ownership and the receipt clock must be live queries, not
    // cached snapshots. Recheck around potentially blocking backend calls.
    fn presentation_current(&mut self, expected: Current, captured: Instant, generation: u64,
        current: &mut impl FnMut() -> Current, clock: &mut impl FnMut() -> Instant) -> bool {
        self.backend.generation() == generation && current() == expected
            && self.time_current(captured, clock()) && self.backend.generation() == generation
    }
    pub(super) fn tick_with_clock(&mut self, mut current: impl FnMut() -> Current, receipt: Option<&Receipt<'_>>, mut clock: impl FnMut() -> Instant) -> Presentation {
        let now = clock();
        if self.closed || now < self.last_tick || !self.lease.current(now) { return self.close(); }
        self.last_tick = now;
        let expected = current();
        let Current::Exact { scope, sequence } = expected else { return self.close(); };
        if scope != self.lease.scope || sequence == 0 || sequence < self.high_sequence { return self.close(); }
        // No retained content after a missing/invalid receipt. Retire this
        // lease rather than allow an old receipt to resurrect it later.
        let Some(receipt) = receipt else { return self.close(); };
        if receipt.scope != scope || receipt.sequence != sequence || receipt.captured < self.lease.opened
            || !now.checked_duration_since(receipt.captured).is_some_and(|age| age < MAX_AGE) {
            return self.close();
        }
        let Ok(mask) = <[u8; MASK_BYTES]>::try_from(receipt.mask) else { return self.close(); };
        if !mask.iter().any(|&b| b != 0) { return self.close(); }
        let next = Accepted { sequence, captured: receipt.captured, mask };
        if let Some(previous) = self.accepted {
            if sequence == previous.sequence && next != previous { return self.close(); }
            // A newer sequence cannot precede the previous capture.
            if sequence > previous.sequence && next.captured < previous.captured { return self.close(); }
        }
        let generation = self.backend.generation();
        if generation != self.generation {
            self.generation = generation;
            if self.suppress() != Presentation::Hidden || self.generation != generation { return self.close(); }
        }
        // A shared backend cannot provide atomic suppression/presentation.
        // Sample generation before returning every visible result, including
        // the cached-receipt path. A change during a call retires this lease.
        if self.visible && self.accepted == Some(next) {
            return if self.presentation_current(expected,next.captured,generation,&mut current,&mut clock) { Presentation::Visible } else { self.close() };
        }
        // Before replacing a previous picture, suppress it rather than leave
        // stale content on the compositor if any subsequent call fails.
        if !self.suppressed && self.suppress() != Presentation::Hidden { return self.close(); }
        if self.generation != generation || self.backend.generation() != generation { return self.close(); }
        render(&mut self.pixels, &next.mask);
        self.suppressed = false;
        if !self.presentation_current(expected,next.captured,generation,&mut current,&mut clock)
            || self.backend.upload(self.handle, &self.pixels, PREVIEW_W as u32, PREVIEW_H as u32) != 0
            || !self.presentation_current(expected,next.captured,generation,&mut current,&mut clock)
            || self.backend.alpha(self.handle, 1.0) != 0
            || !self.presentation_current(expected,next.captured,generation,&mut current,&mut clock)
            || self.backend.show(self.handle) != 0
            || !self.presentation_current(expected,next.captured,generation,&mut current,&mut clock) {
            return self.close();
        }
        self.high_sequence = sequence;
        self.accepted = Some(next);
        self.visible = true;
        Presentation::Visible
    }
}
impl<B: TextureBackend> Drop for Preview<'_, B> {
    fn drop(&mut self) { let _ = self.close(); }
}

fn rect(pixels: &mut [u8], x: usize, y: usize, w: usize, h: usize, color: [u8; 4]) {
    for row in y..y+h {
        for col in x..x+w {
            let i = (row * PREVIEW_W + col) * 4;
            pixels[i..i+4].copy_from_slice(&color);
        }
    }
}
// Tiny literal label, not a world-space silhouette or an inferred skeleton.
fn label(pixels: &mut [u8], x: usize, y: usize, text: &str) {
    let glyph = |ch| match ch {
        b'A' => [0b010,0b101,0b111,0b101,0b101], b'C' => [0b011,0b100,0b100,0b100,0b011],
        b'E' => [0b111,0b100,0b110,0b100,0b111], b'I' => [0b111,0b010,0b010,0b010,0b111],
        b'K' => [0b101,0b101,0b110,0b101,0b101], b'L' => [0b100,0b100,0b100,0b100,0b111],
        b'M' => [0b101,0b111,0b111,0b101,0b101], b'O' => [0b010,0b101,0b101,0b101,0b010],
        b'P' => [0b110,0b101,0b110,0b100,0b100], b'R' => [0b110,0b101,0b110,0b101,0b101],
        b'S' => [0b011,0b100,0b010,0b001,0b110], b'V' => [0b101,0b101,0b101,0b101,0b010],
        b'W' => [0b101,0b101,0b111,0b111,0b101], _ => [0;5],
    };
    for (i,ch) in text.bytes().enumerate() {
        for (dy,bits) in glyph(ch).into_iter().enumerate() {
            for dx in 0..3 {
                if bits & (1 << (2-dx)) != 0 { rect(pixels,x+i*4+dx,y+dy,1,1,[255,210,120,255]); }
            }
        }
    }
}
fn render(pixels: &mut [u8], mask: &[u8; MASK_BYTES]) {
    pixels.fill(0);
    rect(pixels,0,0,PREVIEW_W,PREVIEW_H,[16,20,28,230]);
    label(pixels,2,2,"CAL PREVIEW");
    label(pixels,2,10,"COARSE MASK");
    rect(pixels,MASK_X,MASK_Y,MASK_W*TILE,MASK_H*TILE,[8,10,16,255]);
    // Driver contract: row-major 40x30 tile grid, low bit is lowest x.
    // Exact tile rectangles only: no interpolation, contours, depth or pose.
    for i in 0..MASK_W*MASK_H {
        if mask[i/8] & (1 << (i%8)) != 0 {
            rect(pixels,MASK_X+(i%MASK_W)*TILE,MASK_Y+(i/MASK_W)*TILE,TILE,TILE,[80,200,225,255]);
        }
    }
}
