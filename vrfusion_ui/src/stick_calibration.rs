// G2 offline diagnostic parity with tools/diagnostics/stick_calibration.h.
// Observed samples, not physical identity, stops, confidence regions or an
// applied driver calibration. Pure capture orchestration only; no I/O or persistence.
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stick {
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    TransitionFirst,
    SweepFirst,
    TransitionSecond,
    SweepSecond,
}
impl Phase {
    fn order(self) -> usize {
        match self {
            Self::Idle => 0,
            Self::TransitionFirst => 1,
            Self::SweepFirst => 2,
            Self::TransitionSecond => 3,
            Self::SweepSecond => 4,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RawPoint {
    pub(crate) x: i32,
    pub(crate) y: i32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Point {
    pub(crate) x: f64,
    pub(crate) y: f64,
}
impl Point {
    fn add(self, b: Self) -> Self {
        Self { x: self.x + b.x, y: self.y + b.y }
    }
    fn sub(self, b: Self) -> Self {
        Self { x: self.x - b.x, y: self.y - b.y }
    }
    fn scale(self, s: f64) -> Self {
        Self { x: self.x * s, y: self.y * s }
    }
    fn norm(self) -> f64 {
        self.x.hypot(self.y)
    }
    fn dot(self, b: Self) -> f64 {
        self.x * b.x + self.y * b.y
    }
    fn cross(self, b: Self) -> f64 {
        self.x * b.y - self.y * b.x
    }
    fn finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) raw: RawPoint,
    pub(crate) epoch: u64,
    pub(crate) time_ms: u64,
    pub(crate) stick: Stick,
    pub(crate) phase: Phase,
}
// Rust encodes Accepted as Ok(Candidate); invalid enum values are
// unrepresentable, rather than silently treated as either stick/phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    InvalidInput,
    InsufficientIdle,
    ExcessiveCenter,
    UnstableIdle,
    InsufficientSweep,
    InconsistentSweep,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Noise {
    pub(crate) covariance_xx: f64,
    pub(crate) covariance_xy: f64,
    pub(crate) covariance_yy: f64,
    pub(crate) major_std_dev: f64,
    pub(crate) minor_std_dev: f64,
    pub(crate) angle_radians: f64,
    pub(crate) angle_defined: bool,
    // Empirical all-sample envelope with one-count regularizer, not probability.
    pub(crate) envelope_major: f64,
    pub(crate) envelope_minor: f64,
    pub(crate) max_radius: f64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Range {
    pub(crate) negative: Point,
    pub(crate) positive: Point,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Candidate {
    pub(crate) stick: Stick,
    pub(crate) center: Point,
    pub(crate) noise: Noise,
    pub(crate) repeatable_observed: Range,
    pub(crate) first_observed: Range,
    pub(crate) second_observed: Range,
}

// Match C++ prototype hypotheses, not validated controller specifications.
pub(crate) const MIN_IDLE_SAMPLES: usize = 32;
pub(crate) const MAX_IDLE_SAMPLES: usize = 512;
pub(crate) const MIN_SWEEP_SAMPLES: usize = 64;
pub(crate) const MAX_SWEEP_SAMPLES: usize = 1024;
pub(crate) const MAX_TRANSITION_SAMPLES: usize = 256;
pub(crate) const MAX_SAMPLES: usize = MAX_IDLE_SAMPLES + 2 * MAX_SWEEP_SAMPLES + 2 * MAX_TRANSITION_SAMPLES;
const BINS: usize = 16;
pub(crate) const MAX_GAP_MS: u64 = 200;
// A diagnostic raw observation is only as fresh as the start of its local
// native read. This is a conservative receipt bracket, not hardware time.
pub(crate) fn observation_window_current(started: std::time::Instant, received: std::time::Instant,
    checked: std::time::Instant) -> bool {
    started <= received && received <= checked && checked.checked_duration_since(started)
        .is_some_and(|age| age <= std::time::Duration::from_millis(MAX_GAP_MS))
}

pub(crate) const MIN_IDLE_MS: u64 = 2000;
pub(crate) const MAX_IDLE_MS: u64 = 5000;
pub(crate) const MIN_SWEEP_MS: u64 = 1500;
pub(crate) const MAX_SWEEP_MS: u64 = 15000;
pub(crate) const MAX_TRANSITION_MS: u64 = 3000;
pub(crate) const MAX_CAPTURE_MS: u64 = 41000;
const MAX_CENTER: f64 = 0.20;
const MAX_IDLE_RADIUS: f64 = 0.08;
const MAX_IDLE_DRIFT: f64 = 0.02;
const MIN_SWEEP_RADIUS: f64 = 0.60;
const MIN_AXIS_SPAN: f64 = 0.55;
const MAX_SPAN_DIFFERENCE: f64 = 0.08;
const MAX_ANGULAR_STEP: f64 = PI / 3.0;
const MAX_REVERSE: f64 = PI / 3.0;
const MIN_WINDING: f64 = 2.0 * PI - PI / 8.0;
const MAX_WINDING: f64 = 2.0 * PI + PI / 4.0;
const RAW_COUNT: f64 = 1.0 / 32767.0;

pub(crate) fn normalize(raw: RawPoint) -> Option<Point> {
    if !(-32768..=32767).contains(&raw.x) || !(-32768..=32767).contains(&raw.y) {
        return None;
    }
    Some(Point {
        x: (-1.0_f64).max(f64::from(raw.x) / 32767.0),
        y: (-1.0_f64).max(f64::from(raw.y) / 32767.0),
    })
}

fn idle_duration_ok(samples: &[Sample]) -> bool {
    (MIN_IDLE_SAMPLES..=MAX_IDLE_SAMPLES).contains(&samples.len())
        && (MIN_IDLE_MS..=MAX_IDLE_MS).contains(&(samples[samples.len()-1].time_ms - samples[0].time_ms))
}

// Only called on slices after fit's complete raw/time/phase validation.
fn observe_idle(samples: &[Sample]) -> Result<(Point, Noise), Status> {
    let count = samples.len();
    let origin = normalize(samples[0].raw).unwrap();
    let mut sum = Point::default();
    let mut first = Point::default();
    let mut second = Point::default();
    for (i, sample) in samples.iter().enumerate() {
        let p = normalize(sample.raw).unwrap().sub(origin);
        sum = sum.add(p);
        if i < count / 2 {
            first = first.add(p);
        } else {
            second = second.add(p);
        }
    }
    let center = origin.add(sum.scale(1.0 / count as f64));
    if center.x.abs() > MAX_CENTER || center.y.abs() > MAX_CENTER {
        return Err(Status::ExcessiveCenter);
    }
    first = first.scale(1.0 / (count / 2) as f64);
    second = second.scale(1.0 / (count - count / 2) as f64);
    if first.sub(second).norm() > MAX_IDLE_DRIFT {
        return Err(Status::UnstableIdle);
    }
    let (mut xx, mut xy, mut yy, mut max_radius) = (0.0, 0.0, 0.0, 0.0_f64);
    for sample in samples {
        let d = normalize(sample.raw).unwrap().sub(center);
        max_radius = max_radius.max(d.norm());
        xx += d.x * d.x;
        xy += d.x * d.y;
        yy += d.y * d.y;
    }
    if max_radius > MAX_IDLE_RADIUS {
        return Err(Status::UnstableIdle);
    }
    let inv = 1.0 / count as f64;
    xx *= inv;
    xy *= inv;
    yy *= inv;
    let discriminant = (xx - yy).hypot(2.0 * xy);
    let major = (0.0_f64).max((xx + yy + discriminant) / 2.0);
    let minor = (0.0_f64).max((xx + yy - discriminant) / 2.0);
    let angle_defined = discriminant > 1e-18;
    let angle = if angle_defined { 0.5 * (2.0 * xy).atan2(xx - yy) } else { 0.0 };
    let u = Point { x: angle.cos(), y: angle.sin() };
    let v = Point { x: -u.y, y: u.x };
    let reg_major = (major + RAW_COUNT * RAW_COUNT).sqrt();
    let reg_minor = (minor + RAW_COUNT * RAW_COUNT).sqrt();
    let mut radius = 0.0_f64;
    for sample in samples {
        let d = normalize(sample.raw).unwrap().sub(center);
        radius = radius.max((d.dot(u) / reg_major).hypot(d.dot(v) / reg_minor));
    }
    Ok((center, Noise {
        covariance_xx: xx,
        covariance_xy: xy,
        covariance_yy: yy,
        major_std_dev: major.sqrt(),
        minor_std_dev: minor.sqrt(),
        angle_radians: angle,
        angle_defined,
        envelope_major: reg_major * radius,
        envelope_minor: reg_minor * radius,
        max_radius,
    }))
}

// Shared sweep accumulator: the batch estimator and guided capture use the
// exact same geometry/coverage, so progress cannot invent a second fit policy.
#[derive(Default)]
struct SweepProgress {
    bins: [bool; BINS],
    previous: Option<Point>,
    positive: f64,
    negative: f64,
    range: Range,
}
impl SweepProgress {
    fn push(&mut self, current: Point) -> bool {
        if current.norm() < MIN_SWEEP_RADIUS { return false; }
        if let Some(previous) = self.previous {
            let step = previous.cross(current).atan2(previous.dot(current));
            if step.abs() > MAX_ANGULAR_STEP { return false; }
            if step >= 0.0 { self.positive += step; } else { self.negative -= step; }
        }
        let mut angle = current.y.atan2(current.x);
        if angle < 0.0 { angle += 2.0 * PI; }
        let bin = ((angle * BINS as f64 / (2.0 * PI)) as usize).min(BINS - 1);
        self.bins[bin] = true;
        self.previous = Some(current);
        self.range.positive.x = self.range.positive.x.max(current.x);
        self.range.positive.y = self.range.positive.y.max(current.y);
        self.range.negative.x = self.range.negative.x.max(-current.x);
        self.range.negative.y = self.range.negative.y.max(-current.y);
        true
    }
    fn sector_mask(&self) -> u16 {
        self.bins.iter().enumerate().fold(0u16, |mask, (i, &hit)| {
            if hit { mask | (1u16 << i) } else { mask }
        })
    }
    fn winding(&self) -> f64 { (self.positive - self.negative).abs() }
    fn qualified(&self, count: usize, duration: u64) -> bool {
        (MIN_SWEEP_SAMPLES..=MAX_SWEEP_SAMPLES).contains(&count)
            && (MIN_SWEEP_MS..=MAX_SWEEP_MS).contains(&duration)
            && self.bins.iter().all(|covered| *covered)
            && (MIN_WINDING..=MAX_WINDING).contains(&self.winding())
            && self.positive.min(self.negative) <= MAX_REVERSE
            && self.range.positive.x >= MIN_AXIS_SPAN && self.range.positive.y >= MIN_AXIS_SPAN
            && self.range.negative.x >= MIN_AXIS_SPAN && self.range.negative.y >= MIN_AXIS_SPAN
    }
}
// Same prevalidated-slice invariant as observe_idle.
fn observe_sweep(samples: &[Sample], center: Point) -> Option<Range> {
    if !(MIN_SWEEP_SAMPLES..=MAX_SWEEP_SAMPLES).contains(&samples.len()) { return None; }
    let duration = samples[samples.len()-1].time_ms - samples[0].time_ms;
    if !(MIN_SWEEP_MS..=MAX_SWEEP_MS).contains(&duration) { return None; }
    let mut progress = SweepProgress::default();
    for sample in samples {
        if !progress.push(normalize(sample.raw).unwrap().sub(center)) { return None; }
    }
    progress.qualified(samples.len(), duration).then_some(progress.range)
}

fn same_range(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= MAX_SPAN_DIFFERENCE && (a.y - b.y).abs() <= MAX_SPAN_DIFFERENCE
}
fn min_range(a: Point, b: Point) -> Point {
    Point { x: a.x.min(b.x), y: a.y.min(b.y) }
}

pub(crate) fn fit(samples: &[Sample]) -> Result<Candidate, Status> {
    let count = samples.len();
    if !(MIN_IDLE_SAMPLES + 2 * MIN_SWEEP_SAMPLES..=MAX_SAMPLES).contains(&count) {
        return Err(Status::InvalidInput);
    }
    let epoch = samples[0].epoch;
    let stick = samples[0].stick;
    if epoch == 0 || samples[0].phase != Phase::Idle {
        return Err(Status::InvalidInput);
    }
    let mut counts = [0_usize; 5];
    let mut phase = 0;
    for (i, s) in samples.iter().enumerate() {
        if normalize(s.raw).is_none() || s.epoch != epoch || s.stick != stick || s.time_ms == 0
            || (i != 0 && (s.time_ms <= samples[i-1].time_ms || s.time_ms - samples[i-1].time_ms > MAX_GAP_MS))
        {
            return Err(Status::InvalidInput);
        }
        let next = s.phase.order();
        let direct = (phase == 0 && next == 2) || (phase == 2 && next == 4);
        if next < phase || (next > phase + 1 && !direct) {
            return Err(Status::InvalidInput);
        }
        phase = next;
        counts[phase] += 1;
    }
    if samples[count - 1].time_ms - samples[0].time_ms > MAX_CAPTURE_MS {
        return Err(Status::InvalidInput);
    }
    let idle = counts[0];
    if !idle_duration_ok(&samples[..idle]) {
        return Err(Status::InsufficientIdle);
    }
    let first_sweep = idle + counts[1];
    let second_sweep = first_sweep + counts[2] + counts[3];
    if counts[1] > MAX_TRANSITION_SAMPLES || counts[3] > MAX_TRANSITION_SAMPLES {
        return Err(Status::InvalidInput);
    }
    if counts[2] == 0 || counts[4] == 0 {
        return Err(Status::InsufficientSweep);
    }
    // Both adjacent gaps count. All transition points were validated above,
    // but no transition point contributes to the actual diagnostic fit.
    if samples[first_sweep].time_ms - samples[idle - 1].time_ms > MAX_TRANSITION_MS
        || samples[second_sweep].time_ms - samples[first_sweep + counts[2] - 1].time_ms > MAX_TRANSITION_MS
    {
        return Err(Status::InvalidInput);
    }
    let (center, noise) = observe_idle(&samples[..idle])?;
    let a = observe_sweep(&samples[first_sweep..first_sweep + counts[2]], center)
        .ok_or(Status::InsufficientSweep)?;
    let b = observe_sweep(&samples[second_sweep..], center).ok_or(Status::InsufficientSweep)?;
    if !same_range(a.negative, b.negative) || !same_range(a.positive, b.positive) {
        return Err(Status::InconsistentSweep);
    }
    let repeatable_observed = Range {
        negative: min_range(a.negative, b.negative),
        positive: min_range(a.positive, b.positive),
    };
    Ok(Candidate { stick, center, noise, repeatable_observed, first_observed: a, second_observed: b })
}

// Center/range preview only, not physical calibration or ellipse shaping.
pub(crate) fn preview(candidate: &Candidate, raw: RawPoint) -> Option<Point> {
    let p = normalize(raw)?;
    let c = candidate.center;
    let r = candidate.repeatable_observed;
    if !c.finite() || !r.negative.finite() || !r.positive.finite()
        || c.x.abs() > MAX_CENTER || c.y.abs() > MAX_CENTER
        || r.negative.x < MIN_AXIS_SPAN || r.negative.y < MIN_AXIS_SPAN
        || r.positive.x < MIN_AXIS_SPAN || r.positive.y < MIN_AXIS_SPAN
        || r.negative.x > 1.0 + c.x || r.negative.y > 1.0 + c.y
        || r.positive.x > 1.0 - c.x || r.positive.y > 1.0 - c.y
    {
        return None;
    }
    let d = p.sub(c);
    let axis = |value: f64, negative: f64, positive: f64| {
        (value / if value < 0.0 { negative } else { positive }).clamp(-1.0, 1.0)
    };
    Some(Point { x: axis(d.x, r.negative.x, r.positive.x), y: axis(d.y, r.negative.y, r.positive.y) })
}


// Guided capture uses caller-observed scope (route/eligibility) and actual
// host timestamps. The scope is not a physical XInput controller identity.
// This helper cannot detect events the caller did not observe. The UI must
// pass None immediately on any known focus/route/session/selection loss.
pub(crate) const CAPTURE_INTERVAL_MS: u64 = 20;
const EDGE_READY_SAMPLES: u8 = 3;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WizardFailure {
    ScopeLost,
    InvalidClock,
    SampleGap,
    Limit,
    InvalidSample,
    Fit(Status),
    Exhausted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WizardStage {
    Inactive,
    Capturing(Phase),
    Ready,
    Cancelled,
    Failed(WizardFailure),
}
/// Read-only, aggregate guidance from the same admitted samples used for fit.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum CaptureProgress {
    Idle{samples:usize,required:usize,observed_ms:u64,required_ms:u64},
    Edge{consecutive:u8,required:u8,remaining_ms:u64},
    Sweep{samples:usize,required:usize,covered:usize,sectors:usize,sector_mask:u16,winding_deg:u16,observed_ms:u64,remaining_ms:u64},
}
pub(crate) struct CaptureWizard<K> {
    epoch: u64, // never reuse a capture generation, including after cancellation
    scope: Option<K>,
    stick: Option<Stick>,
    stage: WizardStage,
    started_ms: u64,
    last_seen_ms: u64,
    samples: Vec<Sample>, // private, discarded on completion or retirement
    phase_start: usize,
    transition_origin_ms: u64,
    center: Option<Point>,
    edge_ready: u8,
    sweep: SweepProgress,
    result: Option<Candidate>,
}
impl<K> Default for CaptureWizard<K> {
    fn default() -> Self {
        Self { epoch: 0, scope: None, stick: None, stage: WizardStage::Inactive,
            started_ms: 0, last_seen_ms: 0, samples: Vec::new(), phase_start: 0,
            transition_origin_ms: 0, center: None, edge_ready: 0,
            sweep: SweepProgress::default(), result: None }
    }
}
impl<K: Eq> CaptureWizard<K> {
    fn discard_trace(&mut self) {
        self.samples = Vec::new(); self.phase_start = 0;
        self.transition_origin_ms = 0; self.center = None;
        self.edge_ready = 0; self.sweep = SweepProgress::default();
    }
    fn retire(&mut self, stage: WizardStage) {
        self.discard_trace(); self.scope = None; self.stick = None;
        self.result = None; self.stage = stage;
    }
    fn fail(&mut self, failure: WizardFailure) -> bool {
        self.retire(WizardStage::Failed(failure)); false
    }
    pub(crate) fn cancel(&mut self) { self.retire(WizardStage::Cancelled); }
    pub(crate) fn start(&mut self, scope: Option<K>, stick: Stick, now_ms: u64) -> bool {
        self.retire(WizardStage::Inactive);
        let Some(scope) = scope else { return self.fail(WizardFailure::ScopeLost); };
        if now_ms == 0 { return self.fail(WizardFailure::InvalidClock); }
        let Some(epoch) = self.epoch.checked_add(1) else { return self.fail(WizardFailure::Exhausted); };
        self.epoch = epoch; self.scope = Some(scope); self.stick = Some(stick);
        self.started_ms = now_ms; self.last_seen_ms = now_ms;
        self.stage = WizardStage::Capturing(Phase::Idle); true
    }
    pub(crate) fn stage(&self) -> WizardStage { self.stage }
    pub(crate) fn selected_stick(&self) -> Option<Stick> { self.stick }
    fn reconcile(&mut self, scope: Option<&K>, now_ms: u64) -> bool {
        if !matches!(self.stage, WizardStage::Capturing(_) | WizardStage::Ready) { return false; }
        if scope.is_none() || self.scope.as_ref() != scope { return self.fail(WizardFailure::ScopeLost); }
        if now_ms == 0 || now_ms < self.last_seen_ms { return self.fail(WizardFailure::InvalidClock); }
        self.last_seen_ms = now_ms;
        if let WizardStage::Capturing(phase) = self.stage {
            let last = self.samples.last().map_or(self.started_ms, |s| s.time_ms);
            if now_ms - last > MAX_GAP_MS { return self.fail(WizardFailure::SampleGap); }
            let first = self.samples.first().map_or(self.started_ms, |s| s.time_ms);
            if now_ms - first > MAX_CAPTURE_MS { return self.fail(WizardFailure::Limit); }
            let phase_first = self.samples.get(self.phase_start).map_or(last, |s| s.time_ms);
            let too_long = match phase {
                Phase::Idle => now_ms - phase_first > MAX_IDLE_MS,
                Phase::TransitionFirst | Phase::TransitionSecond => now_ms - self.transition_origin_ms > MAX_TRANSITION_MS,
                Phase::SweepFirst | Phase::SweepSecond => now_ms - phase_first > MAX_SWEEP_MS,
            };
            if too_long { return self.fail(WizardFailure::Limit); }
        }
        true
    }
    // No new observation, phase transition or clock advancement. A stale
    // display receipt must not make progress appear current after scope loss.
    pub(crate) fn progress(&self,scope:Option<&K>,now_ms:u64)->Option<CaptureProgress>{
        let WizardStage::Capturing(phase)=self.stage else{return None;};
        if scope.is_none()||self.scope.as_ref()!=scope||now_ms<self.last_seen_ms{return None;}
        let last=self.samples.last().map_or(self.started_ms,|s|s.time_ms);
        if now_ms.checked_sub(last)?>MAX_GAP_MS{return None;}
        let samples=self.samples.len().checked_sub(self.phase_start)?;
        let observed_ms=match (self.samples.get(self.phase_start),self.samples.last()){
            (Some(first),Some(last))=>last.time_ms.checked_sub(first.time_ms)?,
            _=>0,
        };
        match phase{
            Phase::Idle=>Some(CaptureProgress::Idle{samples,required:MIN_IDLE_SAMPLES,observed_ms,required_ms:MIN_IDLE_MS}),
            Phase::TransitionFirst|Phase::TransitionSecond=>Some(CaptureProgress::Edge{
                consecutive:self.edge_ready,required:EDGE_READY_SAMPLES+1,
                remaining_ms:MAX_TRANSITION_MS.checked_sub(now_ms.checked_sub(self.transition_origin_ms)?)?}),
            Phase::SweepFirst|Phase::SweepSecond=>Some(CaptureProgress::Sweep{
                samples,required:MIN_SWEEP_SAMPLES,covered:self.sweep.bins.iter().filter(|v|**v).count(),sectors:BINS,
                sector_mask:self.sweep.sector_mask(),
                winding_deg:self.sweep.winding().to_degrees().floor() as u16,observed_ms,
                remaining_ms:MAX_SWEEP_MS.checked_sub(now_ms.checked_sub(self.samples.get(self.phase_start)?.time_ms)?)?}),
        }
    }
    fn interval_due(&self, now_ms: u64) -> bool {
        self.samples.last().is_none_or(|s| now_ms - s.time_ms >= CAPTURE_INTERVAL_MS)
    }
    // Call on every observed UI frame, even when no sample is due. No catch-up.
    pub(crate) fn due(&mut self, scope: Option<&K>, now_ms: u64) -> bool {
        self.reconcile(scope,now_ms) && matches!(self.stage,WizardStage::Capturing(_)) && self.interval_due(now_ms)
    }
    pub(crate) fn candidate(&mut self, scope: Option<&K>, now_ms: u64) -> Option<Candidate> {
        if self.reconcile(scope,now_ms) && self.stage == WizardStage::Ready { self.result } else { None }
    }
    fn enter_transition(&mut self, phase: Phase, now_ms: u64) {
        self.stage = WizardStage::Capturing(phase); self.phase_start = self.samples.len();
        self.transition_origin_ms = now_ms; self.edge_ready = 0;
        self.sweep = SweepProgress::default();
    }
    // One actual post-poll host receipt. Same values at later actual times are
    // legitimate idle observations; duplicate/early timestamps never append.
    pub(crate) fn observe(&mut self, scope: Option<&K>, now_ms: u64, raw: RawPoint) -> bool {
        if !self.reconcile(scope,now_ms) { return false; }
        let WizardStage::Capturing(mut phase) = self.stage else { return false; };
        let Some(point) = normalize(raw) else { return self.fail(WizardFailure::InvalidSample); };
        if !self.interval_due(now_ms) { return false; }
        if self.samples.len() >= MAX_SAMPLES { return self.fail(WizardFailure::Limit); }
        if matches!(phase,Phase::TransitionFirst|Phase::TransitionSecond) {
            let outer = point.sub(self.center.expect("validated idle")).norm() >= MIN_SWEEP_RADIUS;
            // Three actual consecutive outer samples remain transition-only;
            // the next actual outer sample starts the sweep (never reused).
            if self.edge_ready == EDGE_READY_SAMPLES && outer {
                phase = if phase == Phase::TransitionFirst { Phase::SweepFirst } else { Phase::SweepSecond };
                self.stage = WizardStage::Capturing(phase); self.phase_start = self.samples.len();
                self.sweep = SweepProgress::default();
            } else {
                self.edge_ready = if outer { (self.edge_ready + 1).min(EDGE_READY_SAMPLES) } else { 0 };
            }
        }
        let cap = match phase {
            Phase::Idle => MAX_IDLE_SAMPLES,
            Phase::TransitionFirst|Phase::TransitionSecond => MAX_TRANSITION_SAMPLES,
            Phase::SweepFirst|Phase::SweepSecond => MAX_SWEEP_SAMPLES,
        };
        let count = self.samples.len() - self.phase_start + 1;
        if count > cap { return self.fail(WizardFailure::Limit); }
        self.samples.push(Sample { raw, epoch:self.epoch, time_ms:now_ms,
            stick:self.stick.expect("active stick"), phase });
        let duration = now_ms - self.samples[self.phase_start].time_ms;
        match phase {
            Phase::Idle => {
                let idle = &self.samples[self.phase_start..];
                if idle_duration_ok(idle) {
                    match observe_idle(idle) {
                        Ok((center,_)) => { self.center = Some(center); self.enter_transition(Phase::TransitionFirst,now_ms); }
                        Err(status) => return self.fail(WizardFailure::Fit(status)),
                    }
                } else if count == cap || duration == MAX_IDLE_MS { return self.fail(WizardFailure::Fit(Status::InsufficientIdle)); }
            }
            Phase::TransitionFirst|Phase::TransitionSecond => {
                // At the exact cap the next eligible sweep sample may still
                // arrive, but no additional transition point can be accepted.
                if now_ms-self.transition_origin_ms == MAX_TRANSITION_MS { return self.fail(WizardFailure::Limit); }
                if count == cap && self.edge_ready < EDGE_READY_SAMPLES { return self.fail(WizardFailure::Limit); }
            }
            Phase::SweepFirst|Phase::SweepSecond => {
                if !self.sweep.push(point.sub(self.center.expect("validated idle")))
                    || self.sweep.positive.min(self.sweep.negative) > MAX_REVERSE
                    || self.sweep.winding() > MAX_WINDING {
                    // Guided capture stops on overshoot rather than silently
                    // asking for a reverse correction; batch fit unchanged.
                    return self.fail(WizardFailure::Fit(Status::InsufficientSweep));
                }
                if self.sweep.qualified(count,duration) {
                    if phase == Phase::SweepFirst { self.enter_transition(Phase::TransitionSecond,now_ms); }
                    else {
                        match fit(&self.samples) {
                            Ok(candidate) => { self.discard_trace(); self.result = Some(candidate); self.stage = WizardStage::Ready; }
                            Err(status) => return self.fail(WizardFailure::Fit(status)),
                        }
                    }
                } else if count == cap || duration == MAX_SWEEP_MS {
                    return self.fail(WizardFailure::Fit(Status::InsufficientSweep));
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const IDLE: usize = 41;
    const SWEEP: usize = 97;
    #[derive(Clone, Copy)]
    struct Fixture {
        cx: i32, cy: i32, x_neg: i32, x_pos: i32, y_neg: i32, y_pos: i32,
    }
    impl Default for Fixture {
        fn default() -> Self {
            Self { cx: 2000, cy: -1200, x_neg: 24000, x_pos: 26000, y_neg: 26000, y_pos: 28000 }
        }
    }
    fn raw(x: i32, y: i32) -> RawPoint { RawPoint { x, y } }
    fn trace(f: Fixture, noise: i32) -> Vec<Sample> {
        let mut out = Vec::new();
        let mut time = 100;
        for i in 0..IDLE {
            let n = match i % 4 { 0 => noise, 2 => -noise, _ => 0 };
            out.push(Sample { raw: raw(f.cx+n, f.cy+n), epoch: 9, time_ms: time, stick: Stick::Left, phase: Phase::Idle });
            time += 50;
        }
        for pass in 0..2 {
            for i in 0..SWEEP {
                let a = (if pass == 0 { 1.0 } else { -1.0 }) * 2.0 * PI * i as f64 / (SWEEP-1) as f64;
                let x = a.cos();
                let y = a.sin();
                out.push(Sample {
                    raw: raw(f.cx + (x * f64::from(if x < 0.0 { f.x_neg } else { f.x_pos })).round() as i32,
                             f.cy + (y * f64::from(if y < 0.0 { f.y_neg } else { f.y_pos })).round() as i32),
                    epoch: 9, time_ms: time, stick: Stick::Left,
                    phase: if pass == 0 { Phase::SweepFirst } else { Phase::SweepSecond },
                });
                time += 20;
            }
        }
        out
    }
    fn original() -> Vec<Sample> { trace(Fixture::default(), 0) }
    fn close(a: f64, b: f64) { assert!((a-b).abs() <= 1e-9, "{a} != {b}"); }
    fn reject(samples: &[Sample], reason: Status) { assert_eq!(fit(samples), Err(reason)); }

    #[test]
    fn direct_fit_and_preview_match_cpp_fixture() {
        assert_eq!(normalize(raw(-32768,32767)), Some(Point { x:-1.0, y:1.0 }));
        assert!(normalize(raw(-32769,0)).is_none() && normalize(raw(0,32768)).is_none());
        let c = fit(&original()).unwrap();
        close(c.center.x, 2000.0/32767.0);
        close(c.center.y, -1200.0/32767.0);
        close(c.repeatable_observed.negative.x, 24000.0/32767.0);
        close(c.repeatable_observed.positive.x, 26000.0/32767.0);
        close(c.repeatable_observed.negative.y, 26000.0/32767.0);
        close(c.repeatable_observed.positive.y, 28000.0/32767.0);
        assert_eq!(c.first_observed, c.second_observed);
        assert!(!c.noise.angle_defined);
        assert_eq!((c.noise.major_std_dev,c.noise.minor_std_dev,c.noise.envelope_major,c.noise.envelope_minor), (0.0,0.0,0.0,0.0));
        let p = preview(&c,raw(2000,-1200)).unwrap();
        close(p.x,0.0); close(p.y,0.0);
        let p = preview(&c,raw(15000,-14200)).unwrap();
        close(p.x,0.5); close(p.y,-0.5);
        let p = preview(&c,raw(-32768,32767)).unwrap();
        close(p.x,-1.0); close(p.y,1.0);
        let mut previous = -1.0;
        for x in (-32768..=32767).step_by(17) {
            let p = preview(&c,raw(x,-1200)).unwrap();
            assert!(p.x >= previous); previous = p.x;
        }
        let mut malformed = c; malformed.repeatable_observed.negative.x = 0.0;
        assert!(preview(&malformed,raw(0,0)).is_none());
        malformed = c; malformed.center.x = f64::NAN;
        assert!(preview(&malformed,raw(0,0)).is_none());
        malformed = c; malformed.repeatable_observed.positive.x = f64::INFINITY;
        assert!(preview(&malformed,raw(0,0)).is_none());
        malformed = c; malformed.repeatable_observed.positive.x = 1.0;
        assert!(preview(&malformed,raw(0,0)).is_none());
        assert!(preview(&c,raw(32768,0)).is_none());
        let mut t = trace(Fixture { cx:0,cy:0,x_neg:32768,x_pos:32767,y_neg:32768,y_pos:32767 },0);
        for s in &mut t { s.stick = Stick::Right; }
        let full = fit(&t).unwrap(); assert_eq!(full.stick, Stick::Right);
        close(full.repeatable_observed.negative.x,1.0); close(full.repeatable_observed.positive.y,1.0);
        let mut t = original();
        for i in 0..SWEEP { let p = t[IDLE+i].raw; t[IDLE+SWEEP+i].raw=p; }
        assert_eq!(fit(&t).unwrap(),c); // same direction is also valid
    }

    #[test]
    fn idle_noise_matches_cpp_covariance_and_empirical_envelope() {
        let t = trace(Fixture::default(),300);
        let c = fit(&t).unwrap(); let n = c.noise;
        assert!(n.angle_defined && n.covariance_xx>0.0 && n.covariance_xy>0.0);
        close(n.covariance_xx,n.covariance_yy); close(n.covariance_xx,n.covariance_xy);
        close(n.minor_std_dev,0.0); close(n.angle_radians,PI/4.0);
        assert!(n.major_std_dev>0.0 && n.envelope_major>0.0 && n.envelope_minor>0.0 && n.max_radius>0.0);
        for sample in &t[..IDLE] {
            let d = normalize(sample.raw).unwrap().sub(c.center);
            let a=(d.x*n.angle_radians.cos()+d.y*n.angle_radians.sin())/n.envelope_major;
            let b=(-d.x*n.angle_radians.sin()+d.y*n.angle_radians.cos())/n.envelope_minor;
            assert!(a.hypot(b)<=1.0+1e-9);
        }
        let mut t = original();
        for (i,s) in t[..IDLE].iter_mut().enumerate() {
            s.raw.x+=if i%2!=0 {300} else {-300};
            s.raw.y+=if i%4<2 {100} else {-100};
        }
        let n=fit(&t).unwrap().noise;
        assert!(n.major_std_dev>n.minor_std_dev && n.minor_std_dev>0.0);
    }

    // Mirror the C++ fixture, including the actual time on *every* sample.
    fn transition(t: &mut Vec<Sample>, next:usize, phase:Phase, count:usize, duration:u64) {
        let end=t[next-1].time_ms;
        let old_start=t[next].time_ms;
        let points:Vec<_>=(0..count).map(|i| Sample {
            raw: raw(if i%2!=0 {32767} else {-32768},if i%3!=0 {0} else {32767}),
            epoch:t[next].epoch, time_ms:end+duration*(i+1) as u64/(count+1) as u64, stick:t[next].stick, phase,
        }).collect();
        for s in &mut t[next..] { s.time_ms+=end+duration-old_start; }
        t.splice(next..next, points);
    }

    #[test]
    fn explicit_continuous_transitions_match_cpp_and_exclude_samples() {
        let original=trace(Fixture::default(),300);
        let baseline = fit(&original).unwrap();
        let same=|t:&[Sample]| assert_eq!(fit(t),Ok(baseline));
        let mut t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,19,2000); same(&t);
        transition(&mut t,IDLE+19+SWEEP,Phase::TransitionSecond,11,1200); same(&t);
        t=original.clone(); transition(&mut t,IDLE+SWEEP,Phase::TransitionSecond,19,2000); same(&t);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,256,3000); same(&t);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,257,3000); reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,29,3001); reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE+SWEEP,Phase::TransitionSecond,29,3001); reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,9,2010); reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,9,2000); same(&t);
        t[IDLE+1].epoch+=1; reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,19,2000);
        t[IDLE+1].stick=Stick::Right; reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,19,2000);
        t[IDLE+1].time_ms=t[IDLE].time_ms; reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,19,2000);
        t[IDLE+1].raw.x=32768; reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionSecond,19,2000); reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE+SWEEP,Phase::TransitionFirst,19,2000); reject(&t,Status::InvalidInput);
        t=original.clone();
        for s in &mut t[IDLE..IDLE+SWEEP] { s.phase=Phase::TransitionFirst; }
        reject(&t,Status::InvalidInput);
        t=original.clone(); transition(&mut t,IDLE,Phase::TransitionFirst,19,2000);
        let p=t[IDLE+19].raw; for s in &mut t[IDLE+19..IDLE+19+SWEEP] { s.raw=p; }
        reject(&t,Status::InsufficientSweep);
        t=original.clone();
        for (i,s) in t[..IDLE].iter_mut().enumerate() { s.time_ms=100+5000*i as u64/(IDLE-1) as u64; }
        for i in 0..SWEEP {
            t[IDLE+i].time_ms=5120+15000*i as u64/(SWEEP-1) as u64;
            t[IDLE+SWEEP+i].time_ms=20140+15000*i as u64/(SWEEP-1) as u64;
        }
        transition(&mut t,IDLE,Phase::TransitionFirst,29,3000);
        transition(&mut t,IDLE+29+SWEEP,Phase::TransitionSecond,29,3000);
        assert_eq!(t.last().unwrap().time_ms-t[0].time_ms, MAX_CAPTURE_MS); same(&t);
        t.last_mut().unwrap().time_ms+=1; reject(&t,Status::InvalidInput);
    }

    #[test]
    fn rejects_cpp_invalid_traces_at_same_status() {
        let original=original();
        let mut t=original.clone(); t[3].epoch+=1; reject(&t,Status::InvalidInput);
        t=original.clone(); t[3].stick=Stick::Right; reject(&t,Status::InvalidInput);
        t=original.clone(); t[3].time_ms=t[2].time_ms; reject(&t,Status::InvalidInput);
        t=original.clone(); for s in &mut t[3..] {s.time_ms+=150;} assert!(fit(&t).is_ok());
        for s in &mut t[3..] {s.time_ms+=1;} reject(&t,Status::InvalidInput);
        t=original.clone(); t[3].raw.x=32768; reject(&t,Status::InvalidInput);
        t=original.clone(); t[3].phase=Phase::SweepSecond; reject(&t,Status::InvalidInput);
        t=original.clone(); t[0].epoch=0; reject(&t,Status::InvalidInput);
        t=original.clone(); t[0].time_ms=0; reject(&t,Status::InvalidInput);
        t=original.clone(); for (i,s) in t.iter_mut().enumerate(){s.time_ms=100+i as u64;} reject(&t,Status::InsufficientIdle);
        t=original.clone(); let mut time=100;
        for s in &mut t {s.time_ms=time;time+=if s.phase==Phase::Idle {150} else {20};} reject(&t,Status::InsufficientIdle);
        t=original.clone(); let mut time=100;
        for s in &mut t {s.time_ms=time;time+=if s.phase==Phase::Idle {50} else {10};} reject(&t,Status::InsufficientSweep);
        t=original.clone(); for i in 0..SWEEP { t[IDLE+i].raw=original[IDLE+i/2].raw; } reject(&t,Status::InsufficientSweep);
        t=original.clone(); for s in &mut t[..IDLE] {s.raw.x=9000;} reject(&t,Status::ExcessiveCenter);
        t=original.clone(); for (i,s) in t[..IDLE].iter_mut().enumerate(){s.raw.x+=if i<IDLE/2 {1000} else {-1000};} reject(&t,Status::UnstableIdle);
        t=original.clone(); t[2].raw.y+=5000; reject(&t,Status::UnstableIdle);
        t=original.clone(); for s in &mut t[IDLE..IDLE+SWEEP]{s.raw=raw(28000,-1200);} reject(&t,Status::InsufficientSweep);
        t=original.clone(); t[IDLE+10].raw=raw(2000,-1200); reject(&t,Status::InsufficientSweep);
        t=original.clone(); let p=t[IDLE+10].raw; t[IDLE+10].raw=t[IDLE+50].raw; t[IDLE+50].raw=p; reject(&t,Status::InsufficientSweep);
        t=original.clone(); for i in 0..SWEEP {t[IDLE+i].raw=original[IDLE+(i*2)%(SWEEP-1)].raw;} reject(&t,Status::InsufficientSweep);
        t=original.clone(); for s in &mut t[IDLE+SWEEP..]{s.raw.x=2000+(f64::from(s.raw.x-2000)*0.86) as i32;} reject(&t,Status::InconsistentSweep);
        reject(&[],Status::InvalidInput);
        reject(&vec![original[0];MAX_SAMPLES+1],Status::InvalidInput);
    }

    #[test]
    fn progress_only_uses_admitted_samples_and_current_scope(){
        let key=7_u64;let mut w=CaptureWizard::default();
        assert!(w.start(Some(key),Stick::Left,100));
        assert_eq!(w.progress(Some(&key),100),Some(CaptureProgress::Idle{samples:0,required:32,observed_ms:0,required_ms:2000}));
        for i in 0..40{assert!(w.observe(Some(&key),100+i*50,raw(0,0)));}
        assert_eq!(w.progress(Some(&key),2050),Some(CaptureProgress::Idle{samples:40,required:32,observed_ms:1950,required_ms:2000}));
        assert_eq!(w.progress(Some(&key),2190),w.progress(Some(&key),2050)); // wall clock cannot invent an observation
        assert!(w.progress(Some(&key),2251).is_none());
        assert!(w.progress(Some(&8),2050).is_none());
        assert!(w.progress(None,2050).is_none());
        assert!(w.observe(Some(&key),2100,raw(0,0)));
        assert_eq!(w.progress(Some(&key),2100),Some(CaptureProgress::Edge{consecutive:0,required:4,remaining_ms:3000}));
        for i in 1..=3{assert!(w.observe(Some(&key),2100+i*50,raw(30000,0)));}
        assert_eq!(w.progress(Some(&key),2250),Some(CaptureProgress::Edge{consecutive:3,required:4,remaining_ms:2850}));
        assert!(w.observe(Some(&key),2300,raw(30000,0)));
        assert_eq!(w.progress(Some(&key),2300),Some(CaptureProgress::Sweep{samples:1,required:64,covered:1,sectors:16,sector_mask:1,winding_deg:0,observed_ms:0,remaining_ms:15000}));
        assert!(w.observe(Some(&key),2350,raw(29000,8000)));
        let Some(CaptureProgress::Sweep{samples,covered,sector_mask,winding_deg,observed_ms,..})=w.progress(Some(&key),2350)else{panic!("sweep")};
        assert_eq!(samples,2);assert_eq!(covered,1);assert_eq!(sector_mask,1);assert!((14..=16).contains(&winding_deg));assert_eq!(observed_ms,50);
        w.cancel();assert!(w.progress(Some(&key),2350).is_none());
    }

    #[test]
    fn sweep_sector_mask_covers_all_16_bins_asymmetric_and_resets_second_sweep() {
        // Every individual bin maps strictly to raw (+X right, +Y up) angle [bin*22.5, (bin+1)*22.5).
        for bin in 0..BINS {
            let mut sp = SweepProgress::default();
            let mid = (bin as f64 + 0.5) * (2.0 * PI / BINS as f64);
            assert!(sp.push(Point { x: mid.cos(), y: mid.sin() }));
            assert_eq!(sp.sector_mask(), 1u16 << bin, "bin {bin}");
            assert_eq!(sp.bins.iter().filter(|v| **v).count(), 1);
        }
        // Asymmetric subset leaves exact missing sectors unlit; >60 deg jump does not pollute mask.
        let mut partial = SweepProgress::default();
        assert!(partial.push(Point { x: 0.98, y: 0.17 }));  // bin 0 (~10 deg, +X/+Y)
        assert!(!partial.push(Point { x: -0.1, y: 0.9 }));  // rejected jump (> MAX_ANGULAR_STEP)
        assert!(partial.push(Point { x: 0.57, y: 0.82 }));  // bin 2 (~55 deg, leaves bin 1 dark)
        assert_eq!(partial.sector_mask(), (1u16 << 0) | (1u16 << 2));
        // Second-sweep transition resets sector_mask cleanly so old SweepFirst bins never leak.
        let key = 9_u64;
        let mut w = CaptureWizard::default();
        assert!(w.start(Some(key), Stick::Left, 100));
        let mut t = 100_u64;
        for _ in 0..41 { assert!(w.observe(Some(&key), t, raw(0, 0))); t += 50; }
        assert_eq!(w.stage(), WizardStage::Capturing(Phase::TransitionFirst));
        for _ in 0..4 { assert!(w.observe(Some(&key), t, raw(30000, 0))); t += 20; }
        assert_eq!(w.stage(), WizardStage::Capturing(Phase::SweepFirst));
        for i in 1..97 {
            let ang = 2.0 * PI * (i as f64) / 96.0;
            let p = raw((ang.cos() * 28000.0).round() as i32, (ang.sin() * 28000.0).round() as i32);
            assert!(w.observe(Some(&key), t, p));
            t += 20;
            if matches!(w.stage(), WizardStage::Capturing(Phase::TransitionSecond)) { break; }
        }
        assert_eq!(w.stage(), WizardStage::Capturing(Phase::TransitionSecond));
        assert!(w.progress(Some(&key), t - 20).is_some_and(|p| matches!(p, CaptureProgress::Edge { .. })));
        // Enter SweepSecond on -X edge (bin 8 = 0x0100); prior SweepFirst bins must be cleared.
        for _ in 0..4 { assert!(w.observe(Some(&key), t, raw(-30000, -1000))); t += 20; }
        assert_eq!(w.stage(), WizardStage::Capturing(Phase::SweepSecond));
        let Some(CaptureProgress::Sweep { covered, sector_mask, .. }) = w.progress(Some(&key), t - 20) else { panic!("sweep2"); };
        assert_eq!(covered, 1);
        assert_eq!(sector_mask, 1u16 << 8);
        assert!(w.progress(None, t - 20).is_none());
        assert!(w.progress(Some(&999), t - 20).is_none());
        assert!(w.progress(Some(&key), t - 20 + MAX_GAP_MS + 1).is_none());
    }

    #[test]
    fn wizard_actual_cadence_scope_and_no_backfill() {
        let key=7_u64;let mut w=CaptureWizard::default();
        assert_eq!(w.stage(),WizardStage::Inactive);
        assert!(!w.observe(Some(&key),100,raw(0,0))&&w.samples.is_empty());
        assert!(!w.start(None,Stick::Left,100));
        assert!(w.start(Some(key),Stick::Right,100));
        assert_eq!(w.selected_stick(),Some(Stick::Right));
        assert!(w.due(Some(&key),100)&&w.observe(Some(&key),100,raw(0,0)));
        assert!(!w.due(Some(&key),119)&&!w.observe(Some(&key),119,raw(0,0)));
        assert!(w.observe(Some(&key),120,raw(0,0)));
        assert!(!w.observe(Some(&key),120,raw(0,0))&&w.samples.len()==2);
        assert!(w.observe(Some(&key),320,raw(0,0))&&w.samples.len()==3); // no catch-up
        assert!(!w.due(Some(&key),521));
        assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::SampleGap));assert!(w.samples.is_empty());
        let previous=w.epoch;
        assert!(w.start(Some(key),Stick::Left,600)&&w.epoch>previous);
        assert!(w.observe(Some(&key),600,raw(0,0)));
        assert!(!w.due(None,601));assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::ScopeLost));
        assert!(!w.observe(Some(&key),620,raw(0,0))&&w.samples.is_empty());
        assert!(w.start(Some(key),Stick::Left,800));assert!(w.due(Some(&key),810));
        assert!(!w.observe(Some(&key),809,raw(0,0)));assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::InvalidClock));
        assert!(w.start(Some(key),Stick::Left,900));assert!(!w.observe(Some(&key),900,raw(32768,0)));
        assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::InvalidSample));
        w.epoch=u64::MAX;assert!(!w.start(Some(key),Stick::Left,1000));assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::Exhausted));
    }

    fn wizard_idle(w:&mut CaptureWizard<u64>, key:&u64, time:&mut u64) {
        for i in 0..IDLE {
            assert!(w.observe(Some(key),*time,raw(2000,-1200)));
            if i+1<IDLE { assert_eq!(w.stage(),WizardStage::Capturing(Phase::Idle)); }
            *time+=50;
        }
        assert_eq!(w.stage(),WizardStage::Capturing(Phase::TransitionFirst));
    }
    fn wizard_edge(w:&mut CaptureWizard<u64>,key:&u64,time:&mut u64,transition:Phase,sweep:Phase) {
        assert!(w.observe(Some(key),*time,raw(2000,-1200)));*time+=20;
        assert_eq!(w.stage(),WizardStage::Capturing(transition));
        for _ in 0..3 {
            assert!(w.observe(Some(key),*time,raw(28000,-1200)));*time+=20;
            assert_eq!(w.stage(),WizardStage::Capturing(transition));
        }
        let before=w.samples.len();
        assert!(w.observe(Some(key),*time,raw(28000,-1200)));*time+=20;
        assert_eq!(w.stage(),WizardStage::Capturing(sweep));
        assert_eq!(w.samples.len(),before+1);assert_eq!(w.samples.last().unwrap().phase,sweep);
    }
    #[test]
    fn wizard_two_exact_sweeps_and_scoped_preview() {
        let key=11_u64;let mut time=100;let mut w=CaptureWizard::default();
        assert!(w.start(Some(key),Stick::Left,time));wizard_idle(&mut w,&key,&mut time);
        wizard_edge(&mut w,&key,&mut time,Phase::TransitionFirst,Phase::SweepFirst);
        let t=original();
        for sample in &t[IDLE+1..IDLE+SWEEP] {
            assert!(w.observe(Some(&key),time,sample.raw));time+=20;
            if w.stage()==WizardStage::Capturing(Phase::TransitionSecond) {break;}
        }
        assert_eq!(w.stage(),WizardStage::Capturing(Phase::TransitionSecond));
        assert!(w.candidate(Some(&key),time).is_none());
        wizard_edge(&mut w,&key,&mut time,Phase::TransitionSecond,Phase::SweepSecond);
        for sample in &t[IDLE+SWEEP+1..] {
            assert!(w.observe(Some(&key),time,sample.raw));time+=20;
            if w.stage()==WizardStage::Ready {break;}
        }
        assert_eq!(w.stage(),WizardStage::Ready);assert!(w.samples.is_empty());
        assert_eq!(w.candidate(Some(&key),time),Some(fit(&t).unwrap()));
        assert!(!w.due(Some(&key),time)&&!w.observe(Some(&key),time,raw(0,0)));
        assert!(w.candidate(Some(&12),time).is_none());assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::ScopeLost));
        assert!(w.candidate(Some(&key),time).is_none()); // no resurrection
        w.cancel();assert_eq!(w.stage(),WizardStage::Cancelled);
    }

    #[test]
    fn wizard_idle_count_edge_and_terminal_caps() {
        let key=9_u64;let mut w=CaptureWizard::default();let mut time=100;
        assert!(w.start(Some(key),Stick::Left,time));
        for _ in 0..21 {assert!(w.observe(Some(&key),time,raw(0,0)));time+=100;}
        assert_eq!(w.stage(),WizardStage::Capturing(Phase::Idle)); // 2s but count <32
        for _ in 0..11 {assert!(w.observe(Some(&key),time,raw(0,0)));time+=100;}
        assert_eq!(w.stage(),WizardStage::Capturing(Phase::TransitionFirst));
        for _ in 0..3 {assert!(w.observe(Some(&key),time,raw(32767,0)));time+=20;}
        assert!(w.observe(Some(&key),time,raw(0,0)));time+=20; // ready revoked before first sweep
        assert_eq!(w.stage(),WizardStage::Capturing(Phase::TransitionFirst));assert_eq!(w.edge_ready,0);
        while time-w.transition_origin_ms<MAX_TRANSITION_MS {
            assert!(w.observe(Some(&key),time,raw(0,0)));time+=20;
        }
        assert!(!w.observe(Some(&key),time,raw(0,0)));assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::Limit));
        assert!(w.samples.is_empty());
        time+=100;assert!(w.start(Some(key),Stick::Left,time));wizard_idle(&mut w,&key,&mut time);
        wizard_edge(&mut w,&key,&mut time,Phase::TransitionFirst,Phase::SweepFirst);
        assert!(!w.observe(Some(&key),time,raw(2000,-1200)));assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::Fit(Status::InsufficientSweep)));
    }

    #[test]
    fn wizard_transition_interruption_cannot_reuse_trace_or_edge_credit() {
        let key = 9_u64;
        let other = 10_u64;
        // A known route/scope change, a missing route, and explicit cancel
        // must all discard a nearly-ready transition, not just pause it.
        for interruption in [Some(Some(&other)), Some(None), None] {
            let mut time = 100;
            let mut w = CaptureWizard::default();
            assert!(w.start(Some(key), Stick::Left, time));
            wizard_idle(&mut w, &key, &mut time);
            for _ in 0..EDGE_READY_SAMPLES {
                assert!(w.observe(Some(&key), time, raw(28000, -1200)));
                time += CAPTURE_INTERVAL_MS;
            }
            assert_eq!(w.stage(), WizardStage::Capturing(Phase::TransitionFirst));
            assert_eq!(w.edge_ready, EDGE_READY_SAMPLES);
            let old_epoch = w.epoch;
            if let Some(scope) = interruption {
                // Observe loss just one millisecond after the last actual
                // sample, before another sample is due. Returning to A on
                // the next due observation cannot resurrect the old trace.
                assert!(!w.due(scope, time - CAPTURE_INTERVAL_MS + 1));
                assert_eq!(w.stage(), WizardStage::Failed(WizardFailure::ScopeLost));
            } else {
                w.cancel();
                assert_eq!(w.stage(), WizardStage::Cancelled);
            }
            assert!(w.samples.is_empty());
            assert_eq!(w.edge_ready, 0);
            assert!(w.center.is_none() && w.selected_stick().is_none());
            assert!(!w.due(Some(&key), time));
            assert!(!w.observe(Some(&key), time, raw(28000, -1200)));
            assert!(w.candidate(Some(&key), time).is_none());

            time += CAPTURE_INTERVAL_MS;
            assert!(w.start(Some(key), Stick::Right, time));
            assert_eq!(w.epoch, old_epoch + 1);
            assert_eq!(w.stage(), WizardStage::Capturing(Phase::Idle));
            assert!(w.observe(Some(&key), time, raw(0, 0)));
            assert_eq!(w.samples.len(), 1);
            assert_eq!(w.samples[0], Sample { raw:raw(0, 0), epoch:old_epoch + 1,
                time_ms:time, stick:Stick::Right, phase:Phase::Idle });
            assert_eq!(w.edge_ready, 0);
            assert!(w.center.is_none());
        }
    }


    #[test]
    fn wizard_transition_exact_whole_deadline_and_fast_circle_hold() {
        let key=9_u64;let mut w=CaptureWizard::default();let mut time=100;
        assert!(w.start(Some(key),Stick::Left,time));wizard_idle(&mut w,&key,&mut time);
        let origin=w.transition_origin_ms;
        for i in 1..=14 {
            let raw=if i>=12 {raw(28000,-1200)} else {raw(2000,-1200)};
            assert!(w.observe(Some(&key),origin+200*i,raw));
        }
        assert!(w.observe(Some(&key),origin+3000,raw(28000,-1200)));
        assert_eq!(w.stage(),WizardStage::Capturing(Phase::SweepFirst));
        assert_eq!(w.samples[w.phase_start].time_ms-origin,MAX_TRANSITION_MS);
        let start=origin+3000;let t=original();
        for i in 1..=48 {
            assert!(w.observe(Some(&key),start+20*i as u64,t[IDLE+2*i].raw));
            assert_eq!(w.stage(),WizardStage::Capturing(Phase::SweepFirst));
        }
        // A fast but covered circle ends before minimum sample count/time.
        // Holding the actual outer point completes that evidence, no new turn.
        for i in 49..75 {
            assert!(w.observe(Some(&key),start+20*i,raw(28000,-1200)));
            assert_eq!(w.stage(),WizardStage::Capturing(Phase::SweepFirst));
        }
        assert!(w.observe(Some(&key),start+1500,raw(28000,-1200)));
        assert_eq!(w.stage(),WizardStage::Capturing(Phase::TransitionSecond));
        assert!(w.candidate(Some(&key),start+1500).is_none());

        time=start+1700;assert!(w.start(Some(key),Stick::Left,time));wizard_idle(&mut w,&key,&mut time);
        let origin=w.transition_origin_ms;
        assert!(!w.observe(Some(&key),origin+1,raw(2000,-1200))); // early, not appended
        for i in 0..14 {
            let raw=if i>=12 {raw(28000,-1200)} else {raw(2000,-1200)};
            assert!(w.observe(Some(&key),origin+21+200*i,raw));
        }
        assert!(w.observe(Some(&key),origin+2801,raw(28000,-1200)));
        // Adjacent gap is exactly 200 ms, but whole transition exceeds 3s.
        assert!(!w.observe(Some(&key),origin+3001,raw(28000,-1200)));
        assert_eq!(w.stage(),WizardStage::Failed(WizardFailure::Limit));
    }

}
