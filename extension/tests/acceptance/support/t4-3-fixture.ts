// SPDX-License-Identifier: MIT OR Apache-2.0

// The shared fixture of T-1.4
// (crates/keitora-core/tests/acceptance/site_matcher.json, whose `semantics`
// say what each case means), as the extension's acceptance tests read it:
// the T-4.3 rules and navigation listener (t4-3-fixture.spec.ts) and the
// T-4.5 sweep of open tabs (t4-5-open-tabs.spec.ts).

import { readFileSync } from "node:fs";

import type { ServiceTarget } from "./t4-2-worker";

/** One case of the fixture. */
export interface FixtureCase {
  name: string;
  note?: string;
  targets: ServiceTarget[];
  exceptions: string[];
  url: string;
  blocked: boolean;
}

interface Fixture {
  cases: FixtureCase[];
  pattern_validation: { valid: string[] };
}

/** The fixture, as keitora-core's tests read it. */
export const fixture = JSON.parse(
  readFileSync(
    new URL(
      "../../../../crates/keitora-core/tests/acceptance/site_matcher.json",
      import.meta.url,
    ),
    "utf-8",
  ),
) as Fixture;

/**
 * The cases whose URL no browser hands to the extension's rules, with the
 * reason. The extension's host access, and so every rule it writes, covers
 * http and https requests only; the fixture expects each of these not to be
 * blocked, which is what the browser does with them anyway.
 */
export const NOT_A_BROWSER_REQUEST: Record<string, string> = {
  ftp_url_is_not_blocked:
    "Chrome and Edge no longer load ftp: addresses, and the extension's host access is http and https only",
  file_url_is_not_blocked:
    "a local file is not a network request, and the extension has no file access",
  about_url_is_not_blocked:
    "about:blank is made by the browser itself, never requested",
  data_url_is_not_blocked:
    "a data: address carries its own content and is never requested",
  browser_page_is_not_blocked:
    "the browser's own pages are out of every extension's reach",
  extension_page_is_not_blocked:
    "another extension's page is outside this extension's host access",
  url_without_a_scheme_is_not_blocked:
    "not a URL: the browser searches for it or adds a scheme first, which gives another address",
  scheme_relative_url_is_not_blocked:
    "not a full URL: a browser resolves it against a page before requesting it",
  empty_url_is_not_blocked: "there is nothing to request",
  url_without_a_host_is_not_blocked:
    "the browser refuses an https address without a host before any request",
  url_with_a_space_in_the_host_is_not_blocked:
    "the browser refuses the address, or searches for it, before any request",
  url_with_an_invalid_port_is_not_blocked:
    "the browser refuses a port above 65535 before any request",
};

/** Whether a browser can request `url`: an http(s) address that parses. */
export function isBrowserRequest(url: string): boolean {
  try {
    const { protocol } = new URL(url);
    return protocol === "http:" || protocol === "https:";
  } catch {
    return false;
  }
}

/** The cases a browser request can carry. */
export const applicable = fixture.cases.filter(
  (fixtureCase) => !(fixtureCase.name in NOT_A_BROWSER_REQUEST),
);
