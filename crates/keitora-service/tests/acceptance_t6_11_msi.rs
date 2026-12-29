// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance test for T-6.11: the beta's MSI. Test depth: critical. The rest
//! of the task is tested in
//! `extension/tests/acceptance/t6-11-extension-package.spec.ts`.
//!
//! It is static: it needs `KEITORA_TEST_MSI`, as `acceptance_t6_1_msi.rs`
//! explains, but no elevation, and installs nothing. The MSI must come from
//! `just beta`: one from `just msi` with other ids fails. Without the variable
//! it prints why it is skipped and passes. `cargo test -p keitora-service
//! --test acceptance_t6_11_msi -- --nocapture`.
//!
//! # Criteria covered
//!
//! - **AC-5** the MSI built for the beta allows only the beta's extension, in
//!   both browsers: `both_manifests_allow_only_the_beta_s_extension`.

#![cfg(test)]

#[path = "acceptance_t5_3/folders.rs"]
#[expect(dead_code, reason = "this file uses part of the folder helpers")]
mod folders;

#[path = "acceptance_t6_1/msi.rs"]
#[expect(dead_code, reason = "this file uses part of the MSI helpers")]
mod msi;

use std::fs;
use std::path::Path;

use msi::package;

/// The JSON file at `path`.
fn json(path: &Path) -> serde_json::Value {
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_slice(&bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn both_manifests_allow_only_the_beta_s_extension() {
    let Some(package) = package("both_manifests_allow_only_the_beta_s_extension") else {
        return;
    };
    let beta = json(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../extension")
            .join("beta-key.json"),
    );
    let id = beta["id"].as_str().expect("the beta's id");
    for name in ["chrome.json", "edge.json"] {
        assert_eq!(
            json(&package.files.join(name))["allowed_origins"],
            serde_json::json!([format!("chrome-extension://{id}/")]),
            "{name} allows the beta's extension and nothing else"
        );
    }
}
