//! AC for ROADMAP task 0.2: `magpie_lints::float_money` fires on a fixture
//! crate — and stays silent on the crates it polices.
//!
//! magpie-core is checked from here (rather than from its own tests) so that
//! magpie-core keeps zero workspace dependencies, dev or otherwise.

use std::path::{Path, PathBuf};

use magpie_lints::float_money;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn test_float_money_fires_on_fixture_crate() {
    let fixture = manifest_dir().join("tests/fixtures/float_money/src");
    let findings = float_money(&fixture).expect("fixture tree should be readable");
    let tokens: Vec<&str> = findings.iter().map(|f| f.token.as_str()).collect();
    // balance_dollars: f64 param slice + f64 return; to_cents: f32 param.
    assert_eq!(tokens, vec!["f64", "f64", "f32"], "findings: {findings:#?}");
    assert!(findings.iter().all(|f| f.file.ends_with("lib.rs")));
}

#[test]
fn test_float_money_is_clean_on_magpie_core() {
    assert_crate_is_float_free(&manifest_dir().join("../magpie-core/src"));
}

#[test]
fn test_float_money_is_clean_on_own_sources() {
    assert_crate_is_float_free(&manifest_dir().join("src"));
}

fn assert_crate_is_float_free(src: &Path) {
    let findings = float_money(src).expect("source tree should be readable");
    assert!(
        findings.is_empty(),
        "floats may not touch money:\n{}",
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
}
