// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.5: the block page is given the blocked site in one
// format, whoever sends the tab there (a carry-over of T-4.3's review). The
// request rules redirect to `<block page>?url=\1\2` (rules.ts), which puts
// the request's scheme and host (with its port) in the address unencoded:
// `?url=https://reddit.com`. The navigation listener and the sweep of open
// tabs must give exactly that address too. The other criteria are listed in
// t4-5-open-tabs.spec.ts.
//
//  - AC-5 the listener and the sweep give the block page the site in the
//    `?url=scheme://host[:port]` form of the request rules' redirect
//      the_navigation_listener_names_the_site_as_the_request_rules_do
//      the_sweep_of_open_tabs_names_the_site_as_the_request_rules_do

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  BLOCK_PAGE_PATH,
  ChromeWorkerFake,
  EXTENSION_ID,
  NOW,
  blocklist,
  launchBlocking,
} from "./support/t4-2-worker";

const BLOCK_PAGE = `chrome-extension://${EXTENSION_ID}${BLOCK_PAGE_PATH}`;

/** Blocks two sites whole and one path. */
const WORK = blocklist("work", [
  "reddit.com",
  "localhost",
  "youtube.com/shorts",
]);

/**
 * Pages WORK blocks, by tab, with the block page address each must get. A
 * site blocked whole is also checked against the request rules' redirect.
 */
const PAGES: { tabId: number; url: string; to: string; wholeSite: boolean }[] =
  [
    {
      tabId: 1,
      url: "https://reddit.com/r/rust?sort=new#top",
      to: `${BLOCK_PAGE}?url=https://reddit.com`,
      wholeSite: true,
    },
    {
      tabId: 2,
      url: "http://localhost:8765/admin",
      to: `${BLOCK_PAGE}?url=http://localhost:8765`,
      wholeSite: true,
    },
    {
      tabId: 3,
      url: "https://user:secret@old.reddit.com:8443/x",
      to: `${BLOCK_PAGE}?url=https://old.reddit.com:8443`,
      wholeSite: true,
    },
    {
      tabId: 4,
      url: "https://www.youtube.com/shorts/abc",
      to: `${BLOCK_PAGE}?url=https://www.youtube.com`,
      wholeSite: false,
    },
  ];

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

/** Checks every page of {@link PAGES} got exactly its address. */
function expectSentInTheRulesFormat(): void {
  for (const page of PAGES) {
    expect(chrome.tabSentTo(page.tabId), page.url).toEqual([page.to]);
    if (page.wholeSite) {
      expect(chrome.verdict(page.url), page.url).toEqual({
        kind: "redirect",
        to: page.to,
      });
    }
  }
}

describe("the block page address", () => {
  it("the_navigation_listener_names_the_site_as_the_request_rules_do", async () => {
    await launchBlocking(chrome, WORK);

    for (const page of PAGES) {
      await chrome.navigate(page.url, "commit", { tabId: page.tabId });
    }

    expectSentInTheRulesFormat();
  });

  it("the_sweep_of_open_tabs_names_the_site_as_the_request_rules_do", async () => {
    for (const page of PAGES) {
      chrome.openTab(page.url, page.tabId);
    }

    await launchBlocking(chrome, WORK);

    expectSentInTheRulesFormat();
  });
});
