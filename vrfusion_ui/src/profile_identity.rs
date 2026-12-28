//! Pure G3/N2 profile/identity decision table (083/084/087/090/091 contract).
//!
//! No filesystem writes, no UI wiring, and no automatic fallback to foreign
//! last-known-good (LKG) profiles. Diagnostics expose only the category enum.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DecisionCategory {
    /// Exactly one active candidate matches the known install+profile pair and a whitelisted schema.
    AutoSelect,
    /// Candidate exists with a different pair; offer explicit preview + re-verify import.
    OfferExplicitImport,
    /// Explicit user-confirmed import passed full re-verification (distinct from AutoSelect!).
    AllowExplicitImport,
    /// Preview token no longer matches source/target pair, schema, content fingerprint, or generation.
    RejectStalePreview,
    /// No active candidates match and no safe automatic action exists.
    RejectMissing,
    /// Requested or stored install/profile identity is empty, has surrounding/control whitespace, or unknown.
    RejectUnknownIdentity,
    /// Any candidate schema is newer than the maximum whitelisted schema (fail closed; never overwrite).
    RejectNewerSchema,
    /// Any candidate schema is not in the explicit supported schema whitelist (including 0).
    RejectUnsupportedSchema,
    /// More than one active candidate claims the same (install_id, profile_id) pair (for ANY active pair).
    RejectDuplicateCandidate,
    /// Rollback target belongs to a different pair or is not marked as a rollback target.
    RejectForeignRollback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct IdentityPair<'a> {
    pub install_id: &'a str,
    pub profile_id: &'a str,
}

fn canonical_id(s: &str) -> bool {
    !s.is_empty() && s == s.trim() && s.bytes().all(|b| b > 0x20 && b <= 0x7E)
}

impl<'a> IdentityPair<'a> {
    pub fn is_valid(&self) -> bool {
        canonical_id(self.install_id) && canonical_id(self.profile_id)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProfileCandidate<'a> {
    pub pair: IdentityPair<'a>,
    pub schema_version: u32,
    pub content_fingerprint: u64,
    pub generation: u64,
    pub is_rollback_target: bool,
}

/// Immutable preview token binding source+target pair, schema, content fingerprint, and generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PreviewToken<'a> {
    pub source_pair: IdentityPair<'a>,
    pub target_pair: IdentityPair<'a>,
    pub schema_version: u32,
    pub content_fingerprint: u64,
    pub generation: u64,
}

fn classify_schema(schema: u32, supported_schemas: &[u32]) -> Option<DecisionCategory> {
    let max_supported = supported_schemas.iter().copied().max().unwrap_or(0);
    if max_supported == 0 || schema == 0 {
        return Some(DecisionCategory::RejectUnsupportedSchema);
    }
    if schema > max_supported {
        return Some(DecisionCategory::RejectNewerSchema);
    }
    if !supported_schemas.contains(&schema) {
        return Some(DecisionCategory::RejectUnsupportedSchema);
    }
    None
}

/// Evaluates whether one candidate set permits automatic selection without writes.
/// Rollback entries are excluded from ordinary selection.
/// Prohibitions (newer/unsupported schema, unknown identity, ANY duplicate active pair) ALWAYS beat AutoSelect.
/// Uniqueness is per exact (install_id, profile_id) pair so coexisting distinct valid profiles A + B remain valid.
pub(crate) fn decide_selection(
    supported_schemas: &[u32],
    expected: IdentityPair<'_>,
    candidates: &[ProfileCandidate<'_>],
) -> DecisionCategory {
    if supported_schemas.is_empty() || supported_schemas.iter().copied().max().unwrap_or(0) == 0 {
        return DecisionCategory::RejectUnsupportedSchema;
    }
    if !expected.is_valid() {
        return DecisionCategory::RejectUnknownIdentity;
    }

    let mut exact_matches = 0usize;
    let mut has_newer_schema = false;
    let mut has_unsupported_schema = false;
    let mut has_unknown_identity = false;
    let mut has_foreign_valid = false;
    let mut has_any_duplicate = false;
    let mut saw_active = false;

    for (i, c) in candidates.iter().enumerate() {
        if c.is_rollback_target {
            continue;
        }
        saw_active = true;
        if !c.pair.is_valid() {
            has_unknown_identity = true;
            continue;
        }
        if let Some(err) = classify_schema(c.schema_version, supported_schemas) {
            match err {
                DecisionCategory::RejectNewerSchema => has_newer_schema = true,
                _ => has_unsupported_schema = true,
            }
            continue;
        }
        for other in &candidates[i + 1..] {
            if !other.is_rollback_target && other.pair == c.pair {
                has_any_duplicate = true;
            }
        }
        if c.pair == expected {
            exact_matches += 1;
        } else {
            has_foreign_valid = true;
        }
    }

    if !saw_active {
        return DecisionCategory::RejectMissing;
    }
    if has_newer_schema {
        return DecisionCategory::RejectNewerSchema;
    }
    if has_unsupported_schema {
        return DecisionCategory::RejectUnsupportedSchema;
    }
    if has_unknown_identity {
        return DecisionCategory::RejectUnknownIdentity;
    }
    if has_any_duplicate || exact_matches > 1 {
        return DecisionCategory::RejectDuplicateCandidate;
    }
    if exact_matches == 1 {
        return DecisionCategory::AutoSelect;
    }
    if has_foreign_valid {
        return DecisionCategory::OfferExplicitImport;
    }
    DecisionCategory::RejectMissing
}

/// Evaluates rollback eligibility: allowed ONLY inside the exact same pair and a whitelisted schema.
pub(crate) fn decide_rollback(
    supported_schemas: &[u32],
    expected: IdentityPair<'_>,
    target: ProfileCandidate<'_>,
) -> DecisionCategory {
    if let Some(err) = classify_schema(target.schema_version, supported_schemas) {
        return err;
    }
    if !expected.is_valid() || !target.pair.is_valid() {
        return DecisionCategory::RejectUnknownIdentity;
    }
    if !target.is_rollback_target || target.pair != expected {
        return DecisionCategory::RejectForeignRollback;
    }
    DecisionCategory::AutoSelect
}

/// Re-verifies an explicit user-confirmed import of a previewed source candidate into `token.target_pair`.
/// Returns `AllowExplicitImport` (NEVER `AutoSelect`) ONLY if source pair, target pair, schema,
/// content fingerprint, and generation all match the immutable PreviewToken and the candidate is active.
/// Any drift returns `RejectStalePreview`.
pub(crate) fn confirm_explicit_import(
    supported_schemas: &[u32],
    expected_target: IdentityPair<'_>,
    token: PreviewToken<'_>,
    current_candidate: ProfileCandidate<'_>,
) -> DecisionCategory {
    if let Some(err) = classify_schema(current_candidate.schema_version, supported_schemas) {
        return err;
    }
    if !expected_target.is_valid()
        || !token.target_pair.is_valid()
        || !token.source_pair.is_valid()
        || !current_candidate.pair.is_valid()
    {
        return DecisionCategory::RejectUnknownIdentity;
    }
    if token.generation == 0
        || current_candidate.generation == 0
        || token.content_fingerprint == 0
        || current_candidate.content_fingerprint == 0
    {
        return DecisionCategory::RejectUnknownIdentity;
    }
    if current_candidate.is_rollback_target {
        return DecisionCategory::RejectForeignRollback;
    }
    if token.target_pair != expected_target
        || current_candidate.pair != token.source_pair
        || current_candidate.schema_version != token.schema_version
        || current_candidate.content_fingerprint != token.content_fingerprint
        || current_candidate.generation != token.generation
    {
        return DecisionCategory::RejectStalePreview;
    }
    DecisionCategory::AllowExplicitImport
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMAS: &[u32] = &[1, 3]; // deliberately omits 2 to prove explicit whitelist (not <=)!
    const PAIR_A: IdentityPair<'static> = IdentityPair { install_id: "inst-a", profile_id: "prof-1" };
    const PAIR_B: IdentityPair<'static> = IdentityPair { install_id: "inst-b", profile_id: "prof-1" };
    const PAIR_A2: IdentityPair<'static> = IdentityPair { install_id: "inst-a", profile_id: "prof-2" };

    fn cand(pair: IdentityPair<'static>, schema: u32, fp: u64, gen: u64, rb: bool) -> ProfileCandidate<'static> {
        ProfileCandidate { pair, schema_version: schema, content_fingerprint: fp, generation: gen, is_rollback_target: rb }
    }

    #[test]
    fn exact_single_candidate_auto_selects_and_rejects_unlisted_older_schema() {
        let ok = [cand(PAIR_A, 3, 100, 1, false)];
        assert_eq!(decide_selection(SCHEMAS, PAIR_A, &ok), DecisionCategory::AutoSelect);

        // Schema 2 is < max(3) but NOT in SCHEMAS whitelist -> RejectUnsupportedSchema!
        let unlisted = [cand(PAIR_A, 2, 100, 1, false)];
        assert_eq!(decide_selection(SCHEMAS, PAIR_A, &unlisted), DecisionCategory::RejectUnsupportedSchema);

        let coexisting = [cand(PAIR_A, 3, 100, 1, false), cand(PAIR_B, 1, 200, 1, false)];
        assert_eq!(decide_selection(SCHEMAS, PAIR_A, &coexisting), DecisionCategory::AutoSelect);
    }

    #[test]
    fn surrounding_or_internal_whitespace_in_id_is_rejected() {
        let padded = IdentityPair { install_id: " inst-a", profile_id: "prof-1" };
        assert_eq!(decide_selection(SCHEMAS, padded, &[cand(PAIR_A, 3, 1, 1, false)]), DecisionCategory::RejectUnknownIdentity);
        let spaced = IdentityPair { install_id: "inst a", profile_id: "prof-1" };
        assert_eq!(decide_selection(SCHEMAS, PAIR_A, &[cand(spaced, 3, 1, 1, false)]), DecisionCategory::RejectUnknownIdentity);
    }

    #[test]
    fn mixed_prohibitions_and_any_duplicate_pair_always_beat_auto_select() {
        assert_eq!(
            decide_selection(SCHEMAS, PAIR_A, &[cand(PAIR_A, 3, 1, 1, false), cand(PAIR_A, 1, 2, 1, false)]),
            DecisionCategory::RejectDuplicateCandidate
        );
        // Duplicate foreign pair B/3 + B/3 also fails closed!
        assert_eq!(
            decide_selection(
                SCHEMAS,
                PAIR_A,
                &[cand(PAIR_A, 3, 1, 1, false), cand(PAIR_B, 3, 2, 1, false), cand(PAIR_B, 3, 3, 1, false)]
            ),
            DecisionCategory::RejectDuplicateCandidate
        );
        assert_eq!(
            decide_selection(SCHEMAS, PAIR_A, &[cand(PAIR_A, 3, 1, 1, false), cand(PAIR_A, 0, 2, 1, false)]),
            DecisionCategory::RejectUnsupportedSchema
        );
        assert_eq!(
            decide_selection(SCHEMAS, PAIR_A, &[cand(PAIR_A, 3, 1, 1, false), cand(IdentityPair { install_id: " ", profile_id: "p" }, 3, 2, 1, false)]),
            DecisionCategory::RejectUnknownIdentity
        );
        assert_eq!(
            decide_selection(SCHEMAS, PAIR_A, &[cand(PAIR_A, 3, 1, 1, false), cand(PAIR_B, 4, 2, 1, false)]),
            DecisionCategory::RejectNewerSchema
        );
        assert_eq!(decide_selection(&[], PAIR_A, &[cand(PAIR_A, 1, 1, 1, false)]), DecisionCategory::RejectUnsupportedSchema);
        assert_eq!(decide_selection(SCHEMAS, PAIR_A, &[]), DecisionCategory::RejectMissing);
    }

    #[test]
    fn rollback_entries_are_excluded_from_ordinary_selection() {
        assert_eq!(decide_selection(SCHEMAS, PAIR_A, &[cand(PAIR_A, 3, 1, 1, true)]), DecisionCategory::RejectMissing);
        assert_eq!(
            decide_selection(SCHEMAS, PAIR_A, &[cand(PAIR_A, 3, 1, 1, false), cand(PAIR_A, 3, 2, 1, true)]),
            DecisionCategory::AutoSelect
        );
    }

    #[test]
    fn rollback_is_restricted_to_same_pair_and_whitelisted_schema() {
        assert_eq!(decide_rollback(SCHEMAS, PAIR_A, cand(PAIR_A, 3, 1, 1, true)), DecisionCategory::AutoSelect);
        assert_eq!(decide_rollback(SCHEMAS, PAIR_A, cand(PAIR_B, 3, 1, 1, true)), DecisionCategory::RejectForeignRollback);
        assert_eq!(decide_rollback(SCHEMAS, PAIR_A, cand(PAIR_A, 3, 1, 1, false)), DecisionCategory::RejectForeignRollback);
        assert_eq!(decide_rollback(SCHEMAS, PAIR_A, cand(PAIR_A, 2, 1, 1, true)), DecisionCategory::RejectUnsupportedSchema);
        assert_eq!(decide_rollback(SCHEMAS, PAIR_A, cand(PAIR_A, 4, 1, 1, true)), DecisionCategory::RejectNewerSchema);
    }

    #[test]
    fn explicit_import_returns_allow_explicit_and_rejects_any_preview_drift() {
        let token = PreviewToken { source_pair: PAIR_B, target_pair: PAIR_A, schema_version: 3, content_fingerprint: 0xABCD, generation: 7 };
        assert_eq!(
            confirm_explicit_import(SCHEMAS, PAIR_A, token, cand(PAIR_B, 3, 0xABCD, 7, false)),
            DecisionCategory::AllowExplicitImport
        );
        // Schema drifted 3 -> 1 -> RejectStalePreview!
        assert_eq!(
            confirm_explicit_import(SCHEMAS, PAIR_A, token, cand(PAIR_B, 1, 0xABCD, 7, false)),
            DecisionCategory::RejectStalePreview
        );
        // Content fingerprint drifted -> RejectStalePreview!
        assert_eq!(
            confirm_explicit_import(SCHEMAS, PAIR_A, token, cand(PAIR_B, 3, 0xABCE, 7, false)),
            DecisionCategory::RejectStalePreview
        );
        // Generation drifted -> RejectStalePreview!
        assert_eq!(
            confirm_explicit_import(SCHEMAS, PAIR_A, token, cand(PAIR_B, 3, 0xABCD, 8, false)),
            DecisionCategory::RejectStalePreview
        );
        // Target drifted -> RejectStalePreview!
        assert_eq!(
            confirm_explicit_import(SCHEMAS, PAIR_A2, token, cand(PAIR_B, 3, 0xABCD, 7, false)),
            DecisionCategory::RejectStalePreview
        );
        // Rollback entry cannot be imported as active.
        assert_eq!(
            confirm_explicit_import(SCHEMAS, PAIR_A, token, cand(PAIR_B, 3, 0xABCD, 7, true)),
            DecisionCategory::RejectForeignRollback
        );
    }
}
