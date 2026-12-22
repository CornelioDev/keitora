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
} from "./support/t4-2-worker";
import {
  NOT_A_BROWSER_REQUEST,
  applicable,
  fixture,
  isBrowserRequest,
} from "./support/t4-3-fixture";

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
