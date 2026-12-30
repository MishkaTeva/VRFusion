//! Recommendation-only counterpart to tools/diagnostics/adaptive_arbiter.h.
//! No commands or numeric settings can be returned. Caps and HDR intent stay
//! with the user, including during recovery.
use super::VramPressure as Vram;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Health {
    #[default]
    Unknown,
    Ok,
    Pressure,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Thermal {
    #[default]
    Unknown,
    Normal,
    Warm,
    Hot,
    Critical,
}
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Evidence {
    pub thermal: Thermal,
    pub vram: Option<Vram>,
    pub tracking: Health,
    pub gpu: Health,
    pub encoder: Health,
    pub decoder: Health,
    pub network: Health,
    pub codec_unstable: Option<bool>,
    pub pip: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Advice {
    Cool,
    LowerFps,
    PausePip,
    LowerScale,
    CheckCodec,
    LowerBitrate,
    UserDefaults,
}

impl Evidence {
    fn local_healthy(self) -> bool {
        self.thermal == Thermal::Normal
            && self.vram == Some(Vram::Normal)
            && self.codec_unstable == Some(false)
            && [self.tracking, self.gpu, self.encoder, self.decoder]
                .iter()
                .all(|v| *v == Health::Ok)
    }

    fn desired(self) -> Option<Advice> {
        use Advice::*;
        if self.thermal == Thermal::Critical {
            return Some(Cool);
        }
        if self.thermal == Thermal::Hot {
            return Some(LowerFps);
        }
        if self.tracking == Health::Pressure {
            return (self.pip == Some(true)).then_some(PausePip);
        }
        if matches!(self.vram, Some(Vram::High | Vram::OverBudget)) || self.gpu == Health::Pressure
        {
            return Some(LowerScale);
        }
        if self.thermal == Thermal::Warm {
            return self.pip.map(|on| if on { PausePip } else { LowerBitrate });
        }
        if self.encoder == Health::Pressure {
            return Some(LowerBitrate);
        }
        if self.codec_unstable == Some(true) || self.decoder == Health::Pressure {
            return Some(CheckCodec);
        }
        (self.network == Health::Pressure && self.local_healthy()).then_some(LowerBitrate)
    }
}

#[derive(Default)]
pub(super) struct Arbiter {
    last_sample: Option<u64>,
    issued: Option<(u64, Advice)>,
    current: Option<Advice>,
    recovery: u8,
}

impl Arbiter {
    // The sample clock belongs to the producer. Polling a cached receipt
    // cannot run down the cooldown, count recovery or reissue an action.
    pub(super) fn observe(&mut self, at: u64, evidence: Evidence) -> Option<Advice> {
        let critical = evidence.thermal == Thermal::Critical;
        if let Some(last) = self.last_sample {
            if at < last {
                self.recovery = 0;
                return None;
            }
            if at == last && !critical {
                return self.current;
            }
            if at - last > 15_000 {
                self.recovery = 0;
            }
        }
        self.last_sample = Some(at);
        let ready = self.issued.is_none_or(|(time, _)| at - time >= 3000);
        let mut desired = evidence.desired();
        if ready
            && evidence.local_healthy()
            && evidence.network == Health::Ok
            && self.issued.is_some_and(|(_, a)| a != Advice::UserDefaults)
        {
            self.recovery += 1;
            if self.recovery == 4 {
                desired = Some(Advice::UserDefaults);
            }
        } else {
            self.recovery = 0;
        }
        self.current = None;
        if let Some(action) = desired {
            if self.issued.is_none_or(|(_, a)| a != action) {
                if !ready && !critical {
                    return None;
                }
                self.issued = Some((at, action));
                self.recovery = 0;
            }
            self.current = Some(action);
        }
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn healthy() -> Evidence {
        Evidence {
            thermal: Thermal::Normal,
            vram: Some(Vram::Normal),
            gpu: Health::Ok,
            encoder: Health::Ok,
            decoder: Health::Ok,
            network: Health::Ok,
            tracking: Health::Ok,
            codec_unstable: Some(false),
            pip: Some(false),
        }
    }
    #[test]
    fn priority_cooldown_and_critical_override_follow_cpp_trace() {
        let mut a = Arbiter::default();
        let mut e = Evidence {
            vram: Some(Vram::High),
            network: Health::Pressure,
            ..healthy()
        };
        assert_eq!(a.observe(1000, e), Some(Advice::LowerScale));
        e.thermal = Thermal::Hot;
        assert_eq!(a.observe(1000, e), Some(Advice::LowerScale));
        assert_eq!(a.observe(1500, e), None);
        assert_eq!(a.observe(1550, Evidence::default()), None);
        assert_eq!(a.observe(1599, e), None);
        e.thermal = Thermal::Critical;
        assert_eq!(a.observe(1599, e), Some(Advice::Cool));
        assert_eq!(a.observe(1598, healthy()), None);
        assert_eq!(a.issued, Some((1599, Advice::Cool)));
        for t in [1600, 4598, 4599, 4599, 4600, 4601] {
            assert_eq!(a.observe(t, healthy()), None);
        }
        assert_eq!(a.observe(4602, healthy()), Some(Advice::UserDefaults));
        assert_eq!(a.observe(4603, healthy()), None);
    }
    #[test]
    fn missing_local_evidence_never_blames_network() {
        let mut e = Evidence {
            network: Health::Pressure,
            ..Default::default()
        };
        assert_eq!(e.desired(), None);
        e = Evidence {
            network: Health::Pressure,
            ..healthy()
        };
        assert_eq!(e.desired(), Some(Advice::LowerBitrate));
        e.codec_unstable = None;
        assert_eq!(e.desired(), None);
        e.vram = Some(Vram::Elevated);
        e.codec_unstable = Some(false);
        assert_eq!(e.desired(), None);
        e.vram = Some(Vram::OverBudget);
        e.tracking = Health::Pressure;
        assert_eq!(e.desired(), None);
        e.pip = Some(true);
        assert_eq!(e.desired(), Some(Advice::PausePip));
        e.thermal = Thermal::Hot;
        assert_eq!(e.desired(), Some(Advice::LowerFps));
    }
    #[test]
    fn repeated_samples_gap_and_unknown_do_not_restore_user_caps() {
        let mut a = Arbiter::default();
        let hot = Evidence {
            thermal: Thermal::Hot,
            ..healthy()
        };
        assert_eq!(a.observe(1, hot), Some(Advice::LowerFps));
        for t in [4000, 4001, 4002, 20003, 20004, 20005] {
            assert_eq!(a.observe(t, healthy()), None);
        }
        assert_eq!(a.observe(20006, Evidence::default()), None);
        assert_eq!(a.observe(20007, healthy()), None);
        assert_eq!(a.issued, Some((1, Advice::LowerFps)));
    }
}
