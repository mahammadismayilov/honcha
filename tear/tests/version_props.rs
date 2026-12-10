//! Property tests for opencopper::version (tear-pbt, runs under `cargo test`).
//!
//! Run from the repo root:  cargo test --manifest-path tear/Cargo.toml

use opencopper::version::{is_newer_version, parse_version};
use tear_pbt::prelude::*;

/// Version-ish strings: numeric dotted parts with optional "v" prefix or
/// "-suffix", plus junk. Small numbers so boundary collisions (0.9 vs 0.10)
/// are common.
fn versionish() -> Gen<String> {
    gen::one_of([
        gen::vec(gen::u32_range(0..=30), 2..=4)
            .map(|parts| parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(".")),
        gen::vec(gen::u32_range(0..=30), 3..=3)
            .map(|parts| format!("v{}.{}.{}", parts[0], parts[1], parts[2])),
        gen::vec(gen::u32_range(0..=30), 3..=3)
            .map(|parts| format!("{}.{}.{}-rc.1", parts[0], parts[1], parts[2])),
        gen::one_of([
            gen::constant("".to_string()),
            gen::constant("v".to_string()),
            gen::constant("abc".to_string()),
            gen::constant("1.2.3.4.5".to_string()),
            gen::constant("99999999999999999999.0.0".to_string()),
        ]),
    ])
}

#[tear_pbt::test]
fn is_newer_is_irreflexive() {
    property(versionish(), |_cx, a| {
        assert!(
            !is_newer_version(&a, &a),
            "is_newer_version({a:?}, {a:?}) must be false"
        );
    })
    .check();
}

#[tear_pbt::test]
fn is_newer_matches_numeric_tuple_order() {
    property(gen::tuple((versionish(), versionish())), |_cx, (a, b)| {
        let expected = parse_version(&a) > parse_version(&b);
        assert_eq!(
            is_newer_version(&a, &b),
            expected,
            "is_newer_version({a:?}, {b:?}) disagrees with tuple order {:?} > {:?}",
            parse_version(&a),
            parse_version(&b)
        );
    })
    .check();
}

#[tear_pbt::test]
fn is_newer_is_antisymmetric_for_distinct_versions() {
    property(gen::tuple((versionish(), versionish())), |_cx, (a, b)| {
        let pa = parse_version(&a);
        let pb = parse_version(&b);
        if pa != pb {
            assert_ne!(
                is_newer_version(&a, &b),
                is_newer_version(&b, &a),
                "exactly one direction may be newer for {a:?} vs {b:?}"
            );
        }
    })
    .check();
}

#[tear_pbt::test]
fn is_newer_is_transitive() {
    property(
        gen::tuple((versionish(), versionish(), versionish())),
        |_cx, (a, b, c)| {
            if is_newer_version(&a, &b) && is_newer_version(&b, &c) {
                assert!(
                    is_newer_version(&a, &c),
                    "transitivity broken: {a:?} > {b:?} > {c:?} but not {a:?} > {c:?}"
                );
            }
        },
    )
    .check();
}

#[tear_pbt::test]
fn numeric_not_lexicographic() {
    // A string comparison would rank "0.10.0" below "0.9.0"; versions must not.
    property(
        gen::tuple((gen::u32_range(0..=30), gen::u32_range(0..=30))),
        |_cx, (x, y)| {
            let hi = format!("0.{}.0", x.max(y) + 1);
            let lo = format!("0.{}.0", x.min(y));
            assert!(is_newer_version(&hi, &lo), "{hi:?} must be newer than {lo:?}");
            assert!(!is_newer_version(&lo, &hi));
        },
    )
    .check();
}

#[tear_pbt::test]
fn parse_version_never_panics() {
    property(gen::string(), |_cx, s| {
        let _ = parse_version(&s);
        let _ = parse_version(&format!("v{}", s.trim_start_matches('v')));
    })
    .check();
}
