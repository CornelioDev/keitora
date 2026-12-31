// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fuzzes `keitora_core::site::SiteMatcher`, which parses site patterns and
//! URLs (WHATWG URL parsing, IDNA) as a browser does. The input is UTF-8
//! text: a site pattern, a newline, then a URL.
//!
//! Checks, besides "no panic":
//!
//! - an empty blocklist blocks nothing;
//! - a pattern that `SitePattern::check` calls `NotASitePattern` blocks
//!   nothing, as the matcher promises;
//! - an exception wins over the same pattern as a target when it has no
//!   path, so no `/` and no `\`, which the matcher reads as `/` (with a
//!   path, an ambiguous URL path is blocked on purpose: see the
//!   `keitora_core::site` documentation), except on the bare domain `x` of a
//!   pattern `www.x`, which only the target covers;
//! - the answer depends only on the URL: asking twice gives the same one.

#![no_main]
#![forbid(unsafe_code)]

use keitora_core::model::{Blocklist, SitePattern, Target, ValidationErrorKind};
use keitora_core::site::SiteMatcher;
use libfuzzer_sys::fuzz_target;
use url::Url;

/// A blocklist with these site targets and exceptions, and nothing else.
fn blocklist(targets: &[&str], exceptions: &[&str]) -> Blocklist {
    Blocklist {
        id: "fuzz".to_owned(),
        name: "Fuzz".to_owned(),
        color: "#000000".to_owned(),
        targets: targets
            .iter()
            .map(|pattern| Target::Site {
                pattern: SitePattern::new(*pattern),
            })
            .collect(),
        exceptions: exceptions
            .iter()
            .map(|pattern| SitePattern::new(*pattern))
            .collect(),
        block_during_breaks: false,
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let (pattern, url) = text.split_once('\n').unwrap_or((text, ""));

    assert!(!SiteMatcher::new(&blocklist(&[], &[])).is_blocked(url));

    let matcher = SiteMatcher::new(&blocklist(&[pattern], &[]));
    let blocked = matcher.is_blocked(url);
    assert_eq!(matcher.is_blocked(url), blocked, "the same answer twice");
    if SitePattern::new(pattern).check() == Err(ValidationErrorKind::NotASitePattern) {
        assert!(!blocked, "a pattern the matcher can't use blocks nothing");
    }

    if !pattern.contains(['/', '\\']) {
        let excepted = SiteMatcher::new(&blocklist(&[pattern], &[pattern]));
        if excepted.is_blocked(url) {
            // Then the pattern is `www.` and the URL's host, literally.
            let url = Url::parse(url).expect("only a URL is blocked");
            let host = url.host_str().expect("a website has a host");
            let www = format!("http://www.{}/", host.trim_end_matches('.'));
            assert!(matcher.is_blocked(&www), "only a www. target covers more");
            assert!(!excepted.is_blocked(&www), "an exception wins");
        }
    }
});
