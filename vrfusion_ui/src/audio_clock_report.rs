//! B7: one explicitly requested, local playback capture-clock report.
//! No audio data, endpoint identity, rate, drift or latency inference. The
//! caller must fence this instance to its own launcher and retire it on
//! stop/route loss/EOF. Source ticks are native emission times in the same
//! Windows boot clock, not a measurement of capture or delivery latency.

const REPORT: &str = "VRFUSION_AUDIO_CLOCK_V1";
const CLEAR: &str = "VRFUSION_AUDIO_CLOCK_CLEAR_V1";
const NAMESPACE: &str = "VRFUSION_AUDIO_CLOCK_";
const MAX_RECORD_BYTES: usize = 192;
const FRESH_MS: u64 = 8_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Counts {
    pub packets: u64,
    pub pairs: u64,
    pub unusable: u64,
    pub no_delta: u64,
    // False means counting saturated, not a guarantee of clock precision.
    pub exact: bool,
}

impl Counts {
    fn valid(self) -> bool {
        self.pairs.checked_add(self.unusable)
            .and_then(|n| n.checked_add(self.no_delta)) == Some(self.packets)
            && (self.exact || self.packets == u64::MAX)
            // The first usable packet establishes the observer baseline;
            // it cannot contribute a positive delta in this fixed stream.
            && (self.pairs == 0 || self.no_delta != 0)
    }

    fn follows(self, previous: Self) -> bool {
        // Once saturation occurred, the native partition is frozen.
        if !previous.exact {
            return self == previous;
        }
        self.packets >= previous.packets && self.pairs >= previous.pairs
            && self.unusable >= previous.unusable && self.no_delta >= previous.no_delta
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Report {
    emitted: u64,
    counts: Counts,
}

enum Message {
    Report(Report),
    Clear,
}

// No Debug implementation for this owner or its messages: the correlation
// value is private, ephemeral, and never a tracker/audio lease or identity.
pub(crate) struct ReportState {
    nonce: String,
    retired: bool,
    last_now: Option<u64>,
    latest: Option<Report>,
}

/// Reserved records must not enter the ordinary launcher log, even when the
/// correlation value is wrong or the grammar is malformed. The caller must
/// route this namespace before other nonce-based diagnostics.
pub(crate) fn has_namespace(line: &str) -> bool {
    line.contains(NAMESPACE)
}

fn valid_nonce(value: &str) -> bool {
    value.len() == 32
        && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && value.bytes().any(|b| b != b'0')
}

fn decimal(value: &str) -> Option<u64> {
    if value.is_empty() || value.len() > 20 || !value.bytes().all(|b| b.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0')) {
        return None;
    }
    value.parse().ok()
}

fn parse(line: &str, nonce: &str) -> Option<Message> {
    if line.len() > MAX_RECORD_BYTES || !line.is_ascii() {
        return None;
    }
    let mut fields = line.split(' ');
    let verb = fields.next()?;
    if fields.next()? != nonce {
        return None;
    }
    if verb == CLEAR {
        return fields.next().is_none().then_some(Message::Clear);
    }
    if verb != REPORT {
        return None;
    }
    let emitted = decimal(fields.next()?).filter(|v| *v != 0)?;
    let counts = Counts {
        packets: decimal(fields.next()?)?,
        pairs: decimal(fields.next()?)?,
        unusable: decimal(fields.next()?)?,
        no_delta: decimal(fields.next()?)?,
        exact: match fields.next()? {
            "0" => false,
            "1" => true,
            _ => return None,
        },
    };
    (fields.next().is_none() && counts.valid()).then_some(Message::Report(Report { emitted, counts }))
}

impl ReportState {
    pub(crate) fn new(nonce: &str) -> Option<Self> {
        valid_nonce(nonce).then(|| Self {
            nonce: nonce.to_owned(),
            retired: false,
            last_now: None,
            latest: None,
        })
    }

    /// The caller invokes this on any observed loss of owner or audio stream.
    /// No later stdout record can revive this same invocation.
    pub(crate) fn retire(&mut self) {
        self.retired = true;
        self.latest = None;
    }

    fn clock(&mut self, now: u64) -> bool {
        if self.retired {
            return false;
        }
        if self.last_now.is_some_and(|previous| now < previous) {
            self.retire();
            return false;
        }
        self.last_now = Some(now);
        true
    }

    /// Returns true for reserved namespace records so neither valid nor
    /// malformed messages are put in the ordinary launcher detail. Only
    /// exact current-nonce stdout records with a complete line terminator
    /// can update evidence; malformed current-nonce records retire it.
    /// Wrong-nonce noise is not evidence about this owner.
    pub(crate) fn record(
        &mut self, stdout: bool, line: &str, terminated: bool, oversized: bool, now: u64,
    ) -> bool {
        if !has_namespace(line) {
            return false;
        }
        if self.retired || !line.contains(self.nonce.as_str()) {
            return true;
        }
        if !self.clock(now) {
            return true;
        }
        if !stdout || !terminated || oversized {
            self.retire();
            return true;
        }
        match parse(line, &self.nonce) {
            Some(Message::Clear) => self.retire(),
            Some(Message::Report(report)) => {
                if report.emitted > now {
                    self.retire();
                    return true;
                }
                if let Some(previous) = self.latest {
                    if report.emitted < previous.emitted
                        || (report.emitted == previous.emitted && report != previous)
                        || !report.counts.follows(previous.counts) {
                        self.retire();
                        return true;
                    }
                    if report == previous {
                        return true; // duplicate never changes emission time
                    }
                }
                // A stale but well-formed record still fences cumulative
                // order; the getter will not present it as fresh.
                self.latest = Some(report);
            }
            None => self.retire(),
        }
        true
    }

    /// Exact native source age, not time since the line was read by the UI.
    /// Only typed cumulative counts leave this state; no raw ticks/nonce.
    pub(crate) fn snapshot(&mut self, now: u64) -> Option<Counts> {
        if !self.clock(now) {
            return None;
        }
        let report = self.latest?;
        now.checked_sub(report.emitted)
            .filter(|age| *age < FRESH_MS)
            .map(|_| report.counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONCE: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    fn message(nonce: &str, at: u64, counts: Counts) -> String {
        format!("{REPORT} {nonce} {at} {} {} {} {} {}", counts.packets, counts.pairs,
            counts.unusable, counts.no_delta, u8::from(counts.exact))
    }

    fn counts(pairs: u64, unusable: u64, no_delta: u64) -> Counts {
        Counts { packets: pairs + unusable + no_delta, pairs, unusable, no_delta, exact: true }
    }

    fn state() -> ReportState {
        ReportState::new(NONCE).unwrap()
    }

    fn emit(s: &mut ReportState, at: u64, values: Counts, receipt: u64) {
        assert!(s.record(true, &message(NONCE, at, values), true, false, receipt));
    }

    #[test]
    fn exact_correlation_and_reserved_namespace() {
        for bad in ["", "0", "00000000000000000000000000000000",
            "0123456789ABCDEF0123456789ABCDEF", "0123456789abcdef0123456789abcdeg",
            "0123456789abcdef0123456789abcdef\n"] {
            assert!(ReportState::new(bad).is_none());
        }
        let mut s = state();
        let zero = counts(0, 0, 0);
        assert!(s.record(true, &message(OTHER, 1, zero), true, false, 1));
        assert!(s.record(false, &format!("foreign {CLEAR} {OTHER}"), false, true, 1));
        assert_eq!(s.snapshot(1), None);
        assert!(!s.record(true, "VRFUSION_STAGE_CLEAR_V1", true, false, 1));
        emit(&mut s, 2, zero, 2);
        assert_eq!(s.snapshot(2), Some(zero)); // zero is valid, not missing
        assert!(s.record(true, &format!("{CLEAR} {OTHER}"), true, false, 3));
        assert_eq!(s.snapshot(3), Some(zero));
        assert!(has_namespace(&format!("warning {REPORT} {OTHER}")));
        assert!(!has_namespace("VRAUDIO_CAPTURE_CLOCK_V1 packets=0"));
    }

    #[test]
    fn exact_source_freshness_duplicate_and_idle_counts() {
        let mut s = state();
        let one = counts(1, 0, 1);
        emit(&mut s, 100, one, 100);
        assert_eq!(s.snapshot(8_099), Some(one));
        emit(&mut s, 100, one, 8_099); // exact duplicate, never re-stamp
        assert_eq!(s.snapshot(8_100), None);
        emit(&mut s, 8_101, one, 8_101); // valid newer idle report
        assert_eq!(s.snapshot(8_101), Some(one));
        let more = counts(2, 1, 1);
        emit(&mut s, 8_102, more, 8_102);
        assert_eq!(s.snapshot(8_102), Some(more));
        // Audio evidence is independent of ordinary native stage retirement.
        assert!(!s.record(true, "VRFUSION_STAGE_CLEAR_V1", true, false, 8_103));
        assert_eq!(s.snapshot(8_103), Some(more));
        assert_eq!(s.snapshot(16_102), None);
    }

    #[test]
    fn delayed_source_is_not_fresh_and_cannot_reset_counters() {
        let mut s = state();
        emit(&mut s, 1, counts(2, 1, 1), 8_001);
        assert_eq!(s.snapshot(8_001), None);
        emit(&mut s, 8_002, counts(1, 1, 1), 8_002);
        assert_eq!(s.snapshot(8_002), None); // cumulative regression retires
        emit(&mut s, 8_003, counts(3, 1, 1), 8_003);
        assert_eq!(s.snapshot(8_003), None);
        let mut recovered = state();
        emit(&mut recovered, 8_003, counts(3, 1, 1), 8_003);
        assert_eq!(recovered.snapshot(8_003), Some(counts(3, 1, 1)));
    }

    #[test]
    fn malformed_current_records_tombstone_without_raw_fields() {
        let good = message(NONCE, 10, counts(1, 1, 1));
        let malformed = [
            format!(" {good}"),
            format!("{good} "),
            format!("{good} extra"),
            good.replace(" 10 ", " 010 "),
            good.replace(" 10 ", " 0 "),
            good.replace(" 10 ", " +10 "),
            good.replace(" 10 ", " 18446744073709551616 "),
            good.replace(" 10 ", " ١٠ "),
            good.replace(" 10 ", " 10\t"),
            good.replace(" 3 1 1 1 1", " 4 1 1 1 1"),
            good.replace(" 3 1 1 1 1", " 3 1 1 1 0"),
            good.replace(" 3 1 1 1 1", " 3 1 1 1 2"),
            good.replace(" 3 1 1 1 1", " 3 2 1 0 1"), // a pair needs an initial no-delta observation
            format!("{REPORT} {NONCE} 10 0 18446744073709551615 1 0 1"),
            format!("VRFUSION_AUDIO_CLOCK_V2 {NONCE} 10 0 0 0 0 1"),
            format!("{CLEAR} {NONCE} unexpected"),
            format!("{good}{}", "x".repeat(MAX_RECORD_BYTES)),
        ];
        for line in malformed {
            let mut s = state();
            emit(&mut s, 9, counts(0, 0, 1), 9);
            assert!(s.record(true, &line, true, false, 10));
            assert_eq!(s.snapshot(10), None);
            emit(&mut s, 11, counts(2, 1, 1), 11);
            assert_eq!(s.snapshot(11), None);
        }
        for (stdout, terminated, oversized) in [(false, true, false), (true, false, false), (true, true, true)] {
            let mut s = state();
            assert!(s.record(stdout, &good, terminated, oversized, 10));
            emit(&mut s, 11, counts(2, 1, 1), 11);
            assert_eq!(s.snapshot(11), None);
        }
    }

    #[test]
    fn rollback_future_and_conflicting_duplicates_are_not_evidence() {
        for (at, values, receipt) in [
            (11, counts(1, 1, 1), 10), // future source clock
            (9, counts(1, 1, 1), 11),  // decreasing source
            (10, counts(2, 1, 1), 11), // conflicting duplicate
            (11, counts(0, 2, 2), 11), // a component cannot regress despite total growth
            (11, counts(1, 1, 1), 9),  // receipt clock rollback
        ] {
            let mut s = state();
            emit(&mut s, 10, counts(1, 1, 1), 10);
            emit(&mut s, at, values, receipt);
            assert_eq!(s.snapshot(12), None);
            emit(&mut s, 13, counts(3, 2, 2), 13);
            assert_eq!(s.snapshot(13), None);
        }
        let mut s = state();
        emit(&mut s, 10, counts(1, 1, 1), 10);
        assert_eq!(s.snapshot(11), Some(counts(1, 1, 1)));
        assert_eq!(s.snapshot(10), None); // UI/read clock also cannot regress
        emit(&mut s, 12, counts(2, 1, 1), 12);
        assert_eq!(s.snapshot(12), None);
    }

    #[test]
    fn saturation_partition_and_no_exactness_revival() {
        let maximum = counts(u64::MAX - 2, 1, 1);
        let saturated = Counts { exact: false, ..maximum };
        let mut s = state();
        emit(&mut s, 1, maximum, 1);
        assert_eq!(s.snapshot(1), Some(maximum));
        emit(&mut s, 2, saturated, 2);
        assert_eq!(s.snapshot(2), Some(saturated));
        emit(&mut s, 3, saturated, 3); // the frozen partition may be re-reported
        assert_eq!(s.snapshot(3), Some(saturated));
        emit(&mut s, 4, maximum, 4);
        assert_eq!(s.snapshot(4), None);
        let mut changed = state();
        emit(&mut changed, 1, saturated, 1);
        emit(&mut changed, 2, Counts { pairs: u64::MAX - 1, unusable: 0, ..saturated }, 2);
        assert_eq!(changed.snapshot(2), None);
        let mut invalid = state();
        let impossible = Counts { packets: 0, pairs: u64::MAX, unusable: 1, no_delta: 0, exact: true };
        emit(&mut invalid, 1, impossible, 1);
        assert_eq!(invalid.snapshot(1), None);
    }

    #[test]
    fn clear_and_owner_loss_permanently_retire_only_the_current_owner() {
        for explicit in [false, true] {
            let mut old = state();
            let packet = counts(1, 0, 1);
            emit(&mut old, 1, packet, 1);
            if explicit {
                assert!(old.record(true, &format!("{CLEAR} {NONCE}"), true, false, 2));
            } else {
                old.retire(); // caller's observed stop/EOF/route loss
            }
            assert_eq!(old.snapshot(2), None);
            emit(&mut old, 3, packet, 3);
            assert_eq!(old.snapshot(3), None);
            let mut replacement = ReportState::new(OTHER).unwrap();
            assert!(replacement.record(true, &message(NONCE, 3, packet), true, false, 3));
            assert_eq!(replacement.snapshot(3), None);
            assert!(replacement.record(true, &message(OTHER, 4, packet), true, false, 4));
            assert_eq!(replacement.snapshot(4), Some(packet));
        }
    }
}
