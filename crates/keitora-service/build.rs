// SPDX-License-Identifier: MIT OR Apache-2.0

//! Build script: makes Windows look for the DLLs that `keitora-service.exe`
//! imports in `System32` only.
//!
//! They are loaded before `main` can restrict the search
//! (`keitora_sys::library_loader`), and Windows would look first in the folder
//! of the program. The MSI also runs a copy of it as `SYSTEM` from Windows
//! Installer's own folder (ADR-0037).

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        // LOAD_LIBRARY_SEARCH_SYSTEM32.
        println!("cargo::rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
