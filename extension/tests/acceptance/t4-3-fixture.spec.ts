// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.3: the extension decides every site like
// keitora-core does, checked against the shared fixture of T-1.4
// (crates/keitora-core/tests/acceptance/site_matcher.json, whose
// `semantics` say what each case means). Each case's blocklist is enforced
// by the real worker, and its URL is judged by what the browser would do with
// a request for it under the worker's rules (support/t4-2-dnr.ts): blocked
// means it lands on the block page, naming the request's host or a domain
// above it (the pattern's host; see expectBlocked). Each case is also judged
// by the worker's navigation listener, as a page that reaches the tab with
// no request the rules see (a site's own service worker serves it): blocked
// means the worker sends the tab to the block page. The criteria are listed
// in t4-3-paths-exceptions.spec.ts.
//
//  - AC-3 every case a browser request can carry gives the fixture's
//    decision, for a page and for a frame
//      decides_like_the_shared_fixture (one test per case, named after it)
//  - AC-6 the navigation listener decides every such case like the fixture
//      sends_a_committed_page_away_like_the_shared_fixture (one test per
//        case)
//  - AC-3 the cases no browser request can carry are listed with the reason,
//    and nothing else is left out
//      leaves_out_only_the_cases_no_browser_request_can_carry
//  - AC-3 every pattern the fixture calls valid blocks its own address
//      every_pattern_the_fixture_calls_valid_blocks_its_own_address (one test
//        per pattern)

import { readFileSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  NOW,
  blocklist,
  expectBlocked,
  expectNotBlocked,
  expectTabBlocked,
  expectTabNotBlocked,
  launchBlocking,
  type ServiceTarget,
} from "./support/t4-2-worker";

interface FixtureCase {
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

const fixture = JSON.parse(
  readFileSync(
    new URL(
      "../../../crates/keitora-core/tests/acceptance/site_matcher.json",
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
const NOT_A_BROWSER_REQUEST: Record<string, string> = {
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
function isBrowserRequest(url: string): boolean {
  try {
    const { protocol } = new URL(url);
    return protocol === "http:" || protocol === "https:";
  } catch {
    return false;
  }
}

const applicable = fixture.cases.filter(
  (fixtureCase) => !(fixtureCase.name in NOT_A_BROWSER_REQUEST),
);

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("the shared fixture of T-1.4", () => {
  it("leaves_out_only_the_cases_no_browser_request_can_carry", () => {
    const leftOut = fixture.cases
      .filter((fixtureCase) => !isBrowserRequest(fixtureCase.url))
      .map((fixtureCase) => fixtureCase.name)
      .sort();

    expect(leftOut).toEqual(Object.keys(NOT_A_BROWSER_REQUEST).sort());
    for (const fixtureCase of fixture.cases) {
      if (fixtureCase.name in NOT_A_BROWSER_REQUEST) {
        expect(fixtureCase.blocked, fixtureCase.name).toBe(false);
      }
    }
    expect(applicable.length).toBeGreaterThan(150);
  });

  it.each(applicable.map((fixtureCase) => [fixtureCase.name, fixtureCase]))(
    "decides_like_the_shared_fixture: %s",
    async (_name, fixtureCase) => {
      await launchBlocking(
        chrome,
        blocklist("work", [], {
          targets: fixtureCase.targets,
          exceptions: fixtureCase.exceptions,
        }),
      );

      for (const type of ["main_frame", "sub_frame"] as const) {
        if (fixtureCase.blocked) {
          expectBlocked(chrome, fixtureCase.url, type);
        } else {
          expectNotBlocked(chrome, fixtureCase.url, type);
        }
      }
      // Every rule the worker wrote was one Chrome accepts.
      expect(chrome.dnr.refused).toEqual([]);
    },
  );

  it.each(applicable.map((fixtureCase) => [fixtureCase.name, fixtureCase]))(
    "sends_a_committed_page_away_like_the_shared_fixture: %s",
    async (_name, fixtureCase) => {
      await launchBlocking(
        chrome,
        blocklist("work", [], {
          targets: fixtureCase.targets,
          exceptions: fixtureCase.exceptions,
        }),
      );

      await chrome.navigate(fixtureCase.url);

      if (fixtureCase.blocked) {
        expectTabBlocked(chrome, fixtureCase.url);
      } else {
        expectTabNotBlocked(chrome, fixtureCase.url);
      }
    },
  );

  it.each(fixture.pattern_validation.valid)(
    "every_pattern_the_fixture_calls_valid_blocks_its_own_address (%j)",
    async (pattern) => {
      await launchBlocking(chrome, blocklist("work", [pattern]));

      expectBlocked(chrome, `https://${pattern.replace(/^\*\./, "")}`);
      expect(chrome.dnr.refused).toEqual([]);
    },
  );
});
