// G2 offline diagnostic parity with tools/diagnostics/stick_calibration.h.
// Observed samples, not physical identity, stops, confidence regions or an
// applied driver calibration. No I/O, capture orchestration or persistence.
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

// Same prevalidated-slice invariant as observe_idle.
fn observe_sweep(samples: &[Sample], center: Point) -> Option<Range> {
    if !(MIN_SWEEP_SAMPLES..=MAX_SWEEP_SAMPLES).contains(&samples.len())
        || !(MIN_SWEEP_MS..=MAX_SWEEP_MS).contains(&(samples[samples.len()-1].time_ms - samples[0].time_ms))
    {
        return None;
    }
    let mut bins = [false; BINS];
    let mut previous = Point::default();
    let mut positive = 0.0;
    let mut negative = 0.0;
    let mut range = Range::default();
    for (i, sample) in samples.iter().enumerate() {
        let current = normalize(sample.raw).unwrap().sub(center);
        if current.norm() < MIN_SWEEP_RADIUS {
            return None;
        }
        let mut angle = current.y.atan2(current.x);
        if angle < 0.0 {
            angle += 2.0 * PI;
        }
        let bin = ((angle * BINS as f64 / (2.0 * PI)) as usize).min(BINS - 1);
        bins[bin] = true;
        if i != 0 {
            let step = previous.cross(current).atan2(previous.dot(current));
            if step.abs() > MAX_ANGULAR_STEP {
                return None;
            }
            if step >= 0.0 {
                positive += step;
            } else {
                negative -= step;
            }
        }
        previous = current;
        range.positive.x = range.positive.x.max(current.x);
        range.positive.y = range.positive.y.max(current.y);
        range.negative.x = range.negative.x.max(-current.x);
        range.negative.y = range.negative.y.max(-current.y);
    }
    let winding = (positive - negative).abs();
    (bins.iter().all(|covered| *covered)
        && (MIN_WINDING..=MAX_WINDING).contains(&winding)
        && positive.min(negative) <= MAX_REVERSE
        && range.positive.x >= MIN_AXIS_SPAN && range.positive.y >= MIN_AXIS_SPAN
        && range.negative.x >= MIN_AXIS_SPAN && range.negative.y >= MIN_AXIS_SPAN).then_some(range)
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
}
