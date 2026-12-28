//! Independent, synthetic G3/N2 checks. No device, config or UI access.
#[path = "../src/profile_identity.rs"]
mod identity;

use identity::DecisionCategory::*;
use identity::*;

const A: IdentityPair<'static> = IdentityPair {
    install_id: "00000000-0000-4000-8000-000000000001",
    profile_id: "headset-a",
};
const B: IdentityPair<'static> = IdentityPair {
    install_id: "00000000-0000-4000-8000-000000000002",
    ..A
};
const C: IdentityPair<'static> = IdentityPair {
    profile_id: "headset-c",
    ..A
};
const ACTIVE: ProfileCandidate<'static> = ProfileCandidate {
    pair: A,
    schema_version: 2,
    generation: 4,
    content_fingerprint: 99,
    is_rollback_target: false,
};

fn candidate(pair: IdentityPair<'static>, schema_version: u32) -> ProfileCandidate<'static> {
    ProfileCandidate {
        pair,
        schema_version,
        ..ACTIVE
    }
}

#[test]
fn mixed_catalog_is_order_independent() {
    let unknown = IdentityPair {
        profile_id: " ",
        ..B
    };
    for (neighbor, expected) in [
        (ACTIVE, RejectDuplicateCandidate),
        (candidate(A, 0), RejectUnsupportedSchema),
        (candidate(B, 0), RejectUnsupportedSchema),
        (candidate(A, 3), RejectNewerSchema),
        (candidate(B, u32::MAX), RejectNewerSchema),
        (candidate(unknown, 2), RejectUnknownIdentity),
        (candidate(B, 2), AutoSelect),
        (candidate(C, 2), AutoSelect),
    ] {
        for catalog in [[ACTIVE, neighbor], [neighbor, ACTIVE]] {
            assert_eq!(decide_selection(&[2], A, &catalog), expected);
        }
    }
}

#[test]
fn newer_schema_blocks_even_with_duplicate_and_broken_entries() {
    let mut catalog = [ACTIVE, ACTIVE, candidate(B, 0), candidate(C, 3)];
    for _ in 0..catalog.len() {
        assert_eq!(decide_selection(&[2], A, &catalog), RejectNewerSchema);
        catalog.rotate_left(1);
    }
}

#[test]
fn reserves_are_never_active_or_foreign_fallbacks() {
    for pair in [A, B, C] {
        let reserve = ProfileCandidate {
            pair,
            is_rollback_target: true,
            ..ACTIVE
        };
        assert_eq!(decide_selection(&[2], A, &[reserve]), RejectMissing);
        assert_eq!(decide_selection(&[2], A, &[reserve, ACTIVE]), AutoSelect);
        if pair != A {
            assert_eq!(decide_rollback(&[2], A, reserve), RejectForeignRollback);
        }
        assert_eq!(
            confirm_explicit_import(&[2], A, preview(pair), reserve),
            RejectForeignRollback
        );
    }
}

#[test]
fn changed_source_requires_another_preview() {
    assert_eq!(
        decide_selection(&[2], A, &[candidate(B, 2)]),
        OfferExplicitImport
    );
    for changed in [A, C] {
        assert_eq!(
            confirm_explicit_import(&[2], A, preview(B), candidate(changed, 2)),
            RejectStalePreview
        );
    }
}

fn preview(source_pair: IdentityPair<'static>) -> PreviewToken<'static> {
    PreviewToken {
        source_pair,
        target_pair: A,
        schema_version: 2,
        generation: ACTIVE.generation,
        content_fingerprint: ACTIVE.content_fingerprint,
    }
}

#[test]
fn import_permission_is_explicit_and_bound_to_preview() {
    let source = candidate(B, 2);
    assert_eq!(
        confirm_explicit_import(&[1, 2], A, preview(B), candidate(B, 1)),
        RejectStalePreview
    );
    let confirm = |target, current| confirm_explicit_import(&[2], target, preview(B), current);
    assert_eq!(confirm(A, source), AllowExplicitImport);
    assert_eq!(confirm(C, source), RejectStalePreview);
    for changed in [
        ProfileCandidate {
            generation: 5,
            ..source
        },
        ProfileCandidate {
            content_fingerprint: 100,
            ..source
        },
    ] {
        assert_eq!(confirm(A, changed), RejectStalePreview);
    }
}

#[test]
fn schema_gap_blocks_every_entry_point() {
    let allowed = &[3, 1];
    let reserve = ProfileCandidate {
        is_rollback_target: true,
        ..ACTIVE
    };
    assert_eq!(
        decide_selection(allowed, A, &[ACTIVE]),
        RejectUnsupportedSchema
    );
    assert_eq!(
        decide_rollback(allowed, A, reserve),
        RejectUnsupportedSchema
    );
    assert_eq!(
        confirm_explicit_import(allowed, A, preview(B), candidate(B, 2)),
        RejectUnsupportedSchema
    );
}

#[test]
fn different_supported_versions_do_not_resolve_duplicates() {
    let older = ProfileCandidate {
        content_fingerprint: 88,
        generation: 3,
        ..candidate(A, 1)
    };
    for catalog in [[ACTIVE, older], [older, ACTIVE]] {
        assert_eq!(
            decide_selection(&[1, 2], A, &catalog),
            RejectDuplicateCandidate
        );
    }
}

#[test]
fn foreign_duplicates_and_noncanonical_ids_block_selection() {
    let b = candidate(B, 2);
    for catalog in [[ACTIVE, b, b], [b, ACTIVE, b], [b, b, ACTIVE]] {
        assert_eq!(
            decide_selection(&[2], A, &catalog),
            RejectDuplicateCandidate
        );
    }
    for id in [" x", "x ", "x y", "x\ty"] {
        let invalid = IdentityPair {
            install_id: id,
            ..A
        };
        assert_eq!(
            decide_selection(&[2], invalid, &[candidate(invalid, 2)]),
            RejectUnknownIdentity
        );
    }
}
