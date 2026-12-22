// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.5's repeated sweeps of open tabs (docs/roadmap.md,
// issue #82; the security review's H1, M1 and L1). One sweep when enforcing
// starts is not enough: `tabs.update` resolves even when the page's
// `beforeunload` prompt makes the user stay (confirmed in Edge), the browser
// rejects it while the user drags a tab, and `tabs.query` can fail. The
// criterion, as the orchestrator set it:
//
//  - AC-6 while a list is enforced, the worker goes through the open tabs
//    again periodically, at most 15 s apart, so that a tab still on an
//    address the list blocks is sent to the block page again: after a
//    `tabs.update` that resolved without the tab leaving, after a rejected
//    `tabs.update`, and after a failed `tabs.query`
//      sends_a_tab_its_page_kept_to_the_block_page_again_within_15_s
//      retries_a_tab_update_the_browser_rejected
//      goes_through_the_tabs_again_after_a_tab_query_that_fails (reject,
//        throw)
//    tabs on the block page and tabs the list does not block are left alone
//    by the repeats
//      repeats_leave_the_block_page_and_unblocked_tabs_alone
//    the repeats stop when nothing is blocked any more
//      stops_repeating_when_nothing_is_blocked_any_more (session ends, break
//        that does not block)
//    and there is one cadence per enforced list, however often it changes
//      keeps_one_cadence_however_often_the_list_changes
//
// The tests move the faked clock by 15 s at a time, so any period up to 15 s
// passes; they never depend on the exact period.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  BLOCK_PAGE_PATH,
  ChromeWorkerFake,
  EXTENSION_ID,
  NOW,
  blocklist,
  elapse,
  expectTabBlocked,
  expectTabNotBlocked,
  idleState,
  launchBlocking,
  sessionState,
  settle,
  watchForEscapes,
} from "./support/t4-2-worker";

const BLOCK_PAGE = `chrome-extension://${EXTENSION_ID}${BLOCK_PAGE_PATH}`;

/** At most this long between two sweeps while a list is enforced. */
const PERIOD_MS = 15_000;

const WORK = blocklist("work", ["reddit.com"]);

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

/** Where the open tab `id` is now. */
function addressOf(id: number): string | undefined {
  return chrome.openTabs.find((tab) => tab.id === id)?.url;
}

describe("while a list is enforced", () => {
  it("sends_a_tab_its_page_kept_to_the_block_page_again_within_15_s", async () => {
    chrome.openTab("https://reddit.com/", 1);
    chrome.refuseToLeave(1);

    await launchBlocking(chrome, WORK);
    expect(chrome.tabSentTo(1)).toHaveLength(1);
    expect(addressOf(1)).toBe("https://reddit.com/");

    await elapse(PERIOD_MS);

    expect(chrome.tabSentTo(1)).toHaveLength(2);
    expectTabBlocked(chrome, "https://reddit.com/", 1);
    expect(addressOf(1)?.startsWith(BLOCK_PAGE)).toBe(true);

    // Once the tab is on the block page, the repeats leave it there.
    await elapse(4 * PERIOD_MS);
    expect(chrome.tabSentTo(1)).toHaveLength(2);
  });

  it("retries_a_tab_update_the_browser_rejected", async () => {
    const escapes = watchForEscapes();
    chrome.openTab("https://reddit.com/", 1);
    chrome.openTab("https://reddit.com/r/rust", 2);
    chrome.rejectUpdates(1);

    await launchBlocking(chrome, WORK);
    expectTabNotBlocked(chrome, "https://reddit.com/", 1);
    expectTabBlocked(chrome, "https://reddit.com/r/rust", 2);

    await elapse(PERIOD_MS);

    expectTabBlocked(chrome, "https://reddit.com/", 1);
    expect(addressOf(1)?.startsWith(BLOCK_PAGE)).toBe(true);
    expect(chrome.tabSentTo(2)).toHaveLength(1);
    expect(await escapes.stop()).toEqual([]);
  });

  it.each(["reject", "throw"] as const)(
    "goes_through_the_tabs_again_after_a_tab_query_that_fails: %s",
    async (failure) => {
      const escapes = watchForEscapes();
      chrome.openTab("https://reddit.com/", 1);
      chrome.tabQueryFailure = failure;

      await launchBlocking(chrome, WORK);
      expect(chrome.tabUpdates).toEqual([]);

      // Nothing else happens: no new list, no new state, no navigation.
      chrome.tabQueryFailure = null;
      await elapse(PERIOD_MS);

      expectTabBlocked(chrome, "https://reddit.com/", 1);
      expect(await escapes.stop()).toEqual([]);
    },
  );

  it("repeats_leave_the_block_page_and_unblocked_tabs_alone", async () => {
    chrome.openTab("https://reddit.com/", 1);
    chrome.openTab("https://news.example/", 2);
    chrome.openTab(`${BLOCK_PAGE}?url=https://reddit.com`, 3);

    await launchBlocking(chrome, WORK);
    await elapse(4 * PERIOD_MS);

    // The first sweep and at least one every 15 s since.
    expect(chrome.tabQueries.length).toBeGreaterThanOrEqual(5);
    expect(chrome.tabUpdates.map((update) => update.tabId)).toEqual([1]);
  });
});

describe("when nothing is blocked any more", () => {
  it.each([
    ["the session ends", idleState()],
    [
      "a break that does not block starts",
      sessionState({ phase: "short_break", lock: null, blocklist_id: "work" }),
    ],
  ])("stops_repeating_when_nothing_is_blocked_any_more: %s", async (_, end) => {
    chrome.openTab("https://reddit.com/", 1);
    chrome.refuseToLeave(1, 40);
    await launchBlocking(chrome, WORK);
    await elapse(PERIOD_MS);
    expect(chrome.tabSentTo(1).length).toBeGreaterThanOrEqual(2);

    chrome.host.setState(end);
    await settle();
    const queries = chrome.tabQueries.length;
    const updates = chrome.tabUpdates.length;
    await elapse(8 * PERIOD_MS);

    expect(chrome.tabQueries).toHaveLength(queries);
    expect(chrome.tabUpdates).toHaveLength(updates);
    expect(addressOf(1)).toBe("https://reddit.com/");
  });
});

describe("when the enforced list changes", () => {
  it("keeps_one_cadence_however_often_the_list_changes", async () => {
    chrome.openTab("https://news.example/", 6);
    await launchBlocking(chrome, WORK);

    // How many sweeps one minute holds with the list enforced from the start.
    await elapse(4 * PERIOD_MS);
    const before = chrome.tabQueries.length;
    await elapse(4 * PERIOD_MS);
    const oneCadence = chrome.tabQueries.length - before;
    expect(oneCadence).toBeGreaterThanOrEqual(4);

    // The list changes, another becomes active, the same state arrives again,
    // the session ends and another starts, and the host reconnects.
    chrome.host.changeBlocklist(blocklist("work", ["reddit.com", "x.com"]));
    await settle();
    chrome.host.changeBlocklist(WORK);
    await settle();
    chrome.host.serve(blocklist("study", ["youtube.com"]));
    chrome.host.setState(sessionState({ blocklist_id: "study" }));
    await settle();
    chrome.host.setState(sessionState({ blocklist_id: "study" }));
    await settle();
    chrome.host.setState(idleState());
    await settle();
    chrome.host.setState(sessionState({ blocklist_id: "work" }));
    await settle();
    chrome.host.port.drop();
    await elapse(5_000);
    expect(chrome.host.openPorts).toHaveLength(1);

    const after = chrome.tabQueries.length;
    await elapse(4 * PERIOD_MS);

    expect(chrome.tabQueries.length - after).toBeLessThanOrEqual(
      oneCadence + 1,
    );
    expect(chrome.tabUpdates).toEqual([]);
  });
});
