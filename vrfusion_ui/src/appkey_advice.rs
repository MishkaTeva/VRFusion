//! F3 policy core only: caller-supplied exact AppKey rules and fresh scene evidence.
//! No scene discovery, settings writes, profile selection, persistence or Apply.
//! A caller must re-evaluate against its current known session/scene before
//! displaying each draft. Unknown or invalid evidence never yields a default.
use std::time::{Duration, Instant};

const MAX_RULES: usize = 16;
const MAX_KEY_BYTES: usize = 127;
const MAX_FIELDS: usize = 3;
// Match the existing VRChat diagnostic freshness window, but reject clock rollback.
const MAX_OBSERVATION_AGE: Duration = Duration::from_millis(1800);

// Deliberately separate from profile_store::Optics (which includes calibration).
// Bounds are the existing scale_x100, y and hud_x100 bounds in Optics::checked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Field {
    ViewScaleX100(i16),
    VerticalOffset(i16),
    HudScaleX100(i16),
}

/// Absence means no proposed change, never a default. No executable action.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Draft {
    pub(crate) view_scale_x100: Option<i16>,
    pub(crate) vertical_offset: Option<i16>,
    pub(crate) hud_scale_x100: Option<i16>,
}
impl Draft {
    fn checked(fields: &[Field]) -> Option<Self> {
        if fields.is_empty() || fields.len() > MAX_FIELDS { return None; }
        let mut draft = Self::default();
        for field in fields {
            match *field {
                Field::ViewScaleX100(v) if (50..=150).contains(&v) && draft.view_scale_x100.is_none() => draft.view_scale_x100 = Some(v),
                Field::VerticalOffset(v) if (-400..=400).contains(&v) && draft.vertical_offset.is_none() => draft.vertical_offset = Some(v),
                Field::HudScaleX100(v) if (50..=160).contains(&v) && draft.hud_scale_x100.is_none() => draft.hud_scale_x100 = Some(v),
                _ => return None, // range or duplicate field, even equal values
            }
        }
        Some(draft)
    }
}

/// These borrowed keys are local, explicit caller input. Intentionally no Debug
/// or Display on any key-bearing type; result categories never include keys.
pub(crate) struct Rule<'a> {
    pub(crate) app_key: &'a str,
    pub(crate) fields: &'a [Field],
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Scope {
    pub(crate) session_epoch: u64,
    pub(crate) scene_revision: u64,
}
impl Scope {
    fn valid(self) -> bool { self.session_epoch != 0 && self.scene_revision != 0 }
}

pub(crate) enum Scene<'a> {
    Missing,
    Ambiguous,
    Exact(&'a str),
}
pub(crate) struct Observation<'a> {
    pub(crate) scope: Scope,
    pub(crate) captured: Instant,
    pub(crate) scene: Scene<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outcome {
    InvalidRuleSet,
    AmbiguousRuleSet,
    MissingSession,
    StaleSession,
    StaleScene,
    MissingObservation,
    StaleObservation,
    MissingScene,
    AmbiguousScene,
    InvalidSceneKey,
    NoRule,
    Proposed(Draft),
}

fn canonical_key(key: &str) -> bool {
    (1..=MAX_KEY_BYTES).contains(&key.len()) && key.bytes().all(|b|
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn validated_drafts(rules: &[Rule<'_>]) -> Result<[Draft; MAX_RULES], Outcome> {
    if rules.len() > MAX_RULES { return Err(Outcome::InvalidRuleSet); }
    let mut drafts = [Draft::default(); MAX_RULES];
    for (i, rule) in rules.iter().enumerate() {
        if !canonical_key(rule.app_key) { return Err(Outcome::InvalidRuleSet); }
        let Some(draft) = Draft::checked(rule.fields) else { return Err(Outcome::InvalidRuleSet); };
        drafts[i] = draft;
    }
    for (i, rule) in rules.iter().enumerate() {
        if rules[..i].iter().any(|other| other.app_key == rule.app_key) {
            return Err(Outcome::AmbiguousRuleSet);
        }
    }
    Ok(drafts)
}

/// Explicit, hypothetical user input. This is intentionally NOT `propose`: it
/// manufactures no session/scene evidence and cannot represent a live match.
/// The result has the same numeric constraints and exact matching semantics.
pub(crate) fn preview_manual(rules: &[Rule<'_>], candidate: &str) -> Outcome {
    let drafts = match validated_drafts(rules) { Ok(d) => d, Err(e) => return e };
    if !canonical_key(candidate) { return Outcome::InvalidSceneKey; }
    match rules.iter().position(|rule| rule.app_key == candidate) {
        Some(i) => Outcome::Proposed(drafts[i]),
        None => Outcome::NoRule,
    }
}

/// Validate every rule before examining scene evidence, including unmatched rules.
/// No wildcard/prefix/case-folding, no arbitrary winner, no implicit settings.
/// `current` must represent the caller's verified current owned session and
/// exact scene revision; this function never manufactures either observation.
pub(crate) fn propose(rules: &[Rule<'_>], observation: Option<&Observation<'_>>,
                      current: Option<Scope>, now: Instant) -> Outcome {
    let drafts = match validated_drafts(rules) { Ok(d) => d, Err(e) => return e };
    let Some(current) = current.filter(|s| s.valid()) else { return Outcome::MissingSession; };
    let Some(observation) = observation else { return Outcome::MissingObservation; };
    if observation.scope.session_epoch != current.session_epoch { return Outcome::StaleSession; }
    if observation.scope.scene_revision != current.scene_revision { return Outcome::StaleScene; }
    if !now.checked_duration_since(observation.captured).is_some_and(|age| age < MAX_OBSERVATION_AGE) {
        return Outcome::StaleObservation;
    }
    let key = match observation.scene {
        Scene::Missing => return Outcome::MissingScene,
        Scene::Ambiguous => return Outcome::AmbiguousScene,
        Scene::Exact(key) if canonical_key(key) => key,
        Scene::Exact(_) => return Outcome::InvalidSceneKey,
    };
    match rules.iter().position(|rule| rule.app_key == key) {
        Some(i) => Outcome::Proposed(drafts[i]),
        None => Outcome::NoRule,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIRST: &str = "fixture.App-A";
    const SECOND: &str = "fixture.App-B";
    const SCOPE: Scope = Scope { session_epoch: 7, scene_revision: 3 };
    const FIELDS: &[Field] = &[Field::HudScaleX100(120), Field::VerticalOffset(-15)];
    fn rule(key: &str) -> Rule<'_> { Rule { app_key: key, fields: FIELDS } }
    fn exact(key: &str, at: Instant) -> Observation<'_> {
        Observation { scope: SCOPE, captured: at, scene: Scene::Exact(key) }
    }
    fn check(rules: &[Rule<'_>], key: &str) -> Outcome {
        let at = Instant::now(); propose(rules, Some(&exact(key, at)), Some(SCOPE), at)
    }
    fn expected() -> Outcome { Outcome::Proposed(Draft { view_scale_x100: None, vertical_offset: Some(-15), hud_scale_x100: Some(120) }) }

    #[test]
    fn explicit_manual_preview_is_hypothetical_and_exact() {
        assert_eq!(preview_manual(&[rule(FIRST)], FIRST), expected());
        assert_eq!(preview_manual(&[rule(FIRST)], "fixture.app-A"), Outcome::NoRule);
        assert_eq!(preview_manual(&[rule(FIRST)], "fixture.App-A-extra"), Outcome::NoRule);
        assert_eq!(preview_manual(&[rule(FIRST), rule(FIRST)], FIRST), Outcome::AmbiguousRuleSet);
        assert_eq!(preview_manual(&[rule(FIRST)], "fixture.*"), Outcome::InvalidSceneKey);
        assert_eq!(preview_manual(&[rule(FIRST)], ""), Outcome::InvalidSceneKey);
        assert_eq!(preview_manual(&[], FIRST), Outcome::NoRule);
    }

    #[test]
    fn exact_manual_rules_never_match_prefix_case_or_default() {
        let other = [Field::ViewScaleX100(100)];
        let rules = [rule(FIRST), Rule { app_key: SECOND, fields: &other }];
        assert_eq!(check(&rules, FIRST), expected());
        assert_eq!(check(&rules, SECOND), Outcome::Proposed(Draft { view_scale_x100: Some(100), vertical_offset: None, hud_scale_x100: None }));
        for key in ["fixture.app-A", "fixture.App", "fixture.App-A-extra", "fixture.App-C"] {
            assert_eq!(check(&rules, key), Outcome::NoRule);
        }
        assert_eq!(check(&[], FIRST), Outcome::NoRule);
    }
    #[test]
    fn invalid_or_duplicate_rules_anywhere_reject_whole_set() {
        assert_eq!(check(&[rule(FIRST),rule(SECOND),rule(SECOND)], FIRST), Outcome::AmbiguousRuleSet);
        assert_eq!(check(&[rule(FIRST),rule(FIRST)], FIRST), Outcome::AmbiguousRuleSet);
        let bad_fields = [Field::HudScaleX100(161)];
        assert_eq!(check(&[rule(FIRST),Rule{app_key:SECOND,fields:&bad_fields}],FIRST),Outcome::InvalidRuleSet);
        for key in ["", " fixture.App-A", "fixture.App-A ", "fixture.*", "fixture.\0A", "fixture.\nA", "fixture/other", "fixture.я"] {
            assert_eq!(check(&[rule(FIRST),rule(key)], FIRST), Outcome::InvalidRuleSet);
            assert_eq!(check(&[rule(FIRST)], key), Outcome::InvalidSceneKey);
        }
        let max_key = "a".repeat(MAX_KEY_BYTES);
        assert_eq!(check(&[rule(&max_key)], &max_key), expected());
        let too_long = "a".repeat(MAX_KEY_BYTES + 1);
        assert_eq!(check(&[rule(&too_long)], FIRST), Outcome::InvalidRuleSet);
        assert_eq!(check(&[rule(FIRST)], &too_long), Outcome::InvalidSceneKey);
        let keys: Vec<_> = (0..=MAX_RULES).map(|i|format!("fixture.{i}")).collect();
        let many: Vec<_> = keys.iter().map(|k|rule(k)).collect();
        assert_eq!(check(&many[..MAX_RULES], &keys[MAX_RULES-1]), expected());
        assert_eq!(check(&many, FIRST), Outcome::InvalidRuleSet);
    }
    #[test]
    fn source_bounded_fields_reject_duplicate_and_unset_rules() {
        for fields in [
            &[Field::ViewScaleX100(50),Field::VerticalOffset(-400),Field::HudScaleX100(50)][..],
            &[Field::ViewScaleX100(150),Field::VerticalOffset(400),Field::HudScaleX100(160)][..],
        ] { assert!(matches!(check(&[Rule{app_key:FIRST,fields}],FIRST),Outcome::Proposed(_))); }
        for fields in [
            &[][..], &[Field::ViewScaleX100(49)][..], &[Field::ViewScaleX100(151)][..],
            &[Field::VerticalOffset(-401)][..], &[Field::VerticalOffset(401)][..],
            &[Field::HudScaleX100(49)][..], &[Field::HudScaleX100(161)][..],
            &[Field::VerticalOffset(0),Field::VerticalOffset(0)][..],
            &[Field::HudScaleX100(50),Field::HudScaleX100(60)][..],
            &[Field::ViewScaleX100(50),Field::VerticalOffset(0),Field::HudScaleX100(50),Field::ViewScaleX100(60)][..],
        ] { assert_eq!(check(&[Rule{app_key:FIRST,fields}],FIRST),Outcome::InvalidRuleSet); }
    }
    #[test]
    fn evidence_is_bound_to_current_session_scene_and_monotonic_capture() {
        let at=Instant::now();let rules=[rule(FIRST)];let prior=exact(FIRST,at);
        assert_eq!(propose(&rules,None,Some(SCOPE),at),Outcome::MissingObservation);
        assert_eq!(propose(&rules,Some(&prior),None,at),Outcome::MissingSession);
        for invalid in [Scope{session_epoch:0,..SCOPE},Scope{scene_revision:0,..SCOPE}] {
            assert_eq!(propose(&rules,Some(&prior),Some(invalid),at),Outcome::MissingSession);
        }
        assert_eq!(propose(&rules,Some(&prior),Some(Scope{session_epoch:8,..SCOPE}),at),Outcome::StaleSession);
        assert_eq!(propose(&rules,Some(&prior),Some(Scope{scene_revision:4,..SCOPE}),at),Outcome::StaleScene);
        assert_eq!(propose(&rules,Some(&prior),Some(SCOPE),at+MAX_OBSERVATION_AGE-Duration::from_millis(1)),expected());
        assert_eq!(propose(&rules,Some(&prior),Some(SCOPE),at+MAX_OBSERVATION_AGE),Outcome::StaleObservation);
        let future=exact(FIRST,at+Duration::from_millis(1));
        assert_eq!(propose(&rules,Some(&future),Some(SCOPE),at),Outcome::StaleObservation);
        let replacement_scope=Scope{session_epoch:8,scene_revision:1};
        let replacement=Observation{scope:replacement_scope,captured:at,scene:Scene::Exact(SECOND)};
        assert_eq!(propose(&rules,Some(&replacement),Some(replacement_scope),at),Outcome::NoRule);
        assert_eq!(propose(&rules,Some(&prior),Some(replacement_scope),at),Outcome::StaleSession);
    }
    #[test]
    fn missing_ambiguous_evidence_is_never_an_application_and_output_has_no_keys() {
        let at=Instant::now();let rules=[rule(FIRST)];
        let missing=Observation{scope:SCOPE,captured:at,scene:Scene::Missing};
        let ambiguous=Observation{scope:SCOPE,captured:at,scene:Scene::Ambiguous};
        assert_eq!(propose(&rules,Some(&missing),Some(SCOPE),at),Outcome::MissingScene);
        assert_eq!(propose(&rules,Some(&ambiguous),Some(SCOPE),at),Outcome::AmbiguousScene);
        let result=check(&rules,FIRST);
        assert!(!format!("{result:?}").contains(FIRST));
        assert_eq!(result,expected());
    }
}
