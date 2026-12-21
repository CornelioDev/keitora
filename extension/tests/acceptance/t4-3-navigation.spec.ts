// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.3: the navigation listener (AC-6, listed with the
// other criteria in t4-3-paths-exceptions.spec.ts). Request rules never see
// a page that a site's own service worker serves, an address changed with
// `history.pushState`, or a fragment change, so the worker also judges each
// top-frame navigation that `webNavigation` reports and sends a tab whose
// address the list blocks to the block page with `tabs.update`. Every case
// of the shared fixture goes through the listener too
// (t4-3-fixture.spec.ts); this file covers the rest of AC-6:
//
//  - a page served without a request rule seeing it
//      sends_a_page_its_own_service_worker_served_to_the_block_page
//  - in-page navigations
//      sends_the_tab_away_when_the_page_pushes_a_blocked_address
//      sends_the_tab_away_when_the_page_pushes_its_way_out_of_an_exception
//      sends_the_tab_away_when_only_the_fragment_of_a_blocked_page_changes
//  - frames stay with the request rules
//      leaves_navigations_inside_frames_to_the_rules
//  - only while a list is enforced, as the rules are
//      sends_nothing_without_a_session_or_before_the_list_arrives
//      sends_nothing_during_a_break_that_frees_the_list
//      stops_when_the_session_ends
//      keeps_enforcing_the_list_while_the_service_is_out_of_reach

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  NOW,
  blocklist,
  elapse,
  expectTabBlocked,
  expectTabNotBlocked,
  idleState,
  launchBlocking,
  launchWorker,
  sessionState,
  settle,
} from "./support/t4-2-worker";

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("pages no request rule sees", () => {
  it("sends_a_page_its_own_service_worker_served_to_the_block_page", async () => {
    await launchBlocking(
      chrome,
      blocklist("work", ["127.0.0.1/shorts", "localhost"]),
    );

    await chrome.navigate(
      "http://127.0.0.1:8765/shorts/secret-id?t=1",
      "commit",
      {
        tabId: 1,
      },
    );
    await chrome.navigate("http://localhost:8765/x", "commit", { tabId: 2 });
    await chrome.navigate("http://127.0.0.1:8765/", "commit", { tabId: 3 });

    expectTabBlocked(chrome, "http://127.0.0.1:8765/shorts/secret-id?t=1", 1);
    expectTabBlocked(chrome, "http://localhost:8765/x", 2);
    expectTabNotBlocked(chrome, "http://127.0.0.1:8765/", 3);
    // Sent once, and the block page itself is never sent anywhere.
    expect(chrome.tabSentTo(1)).toHaveLength(1);
    // The block page gets the host, never the path or query.
    expect(JSON.stringify(chrome.tabUpdates)).not.toMatch(/shorts|secret/);
  });
});

describe("in-page navigations", () => {
  it("sends_the_tab_away_when_the_page_pushes_a_blocked_address", async () => {
    await launchBlocking(chrome, blocklist("work", ["youtube.com/shorts"]));
    await chrome.navigate("https://www.youtube.com/watch?v=1");
    expectTabNotBlocked(chrome, "https://www.youtube.com/watch?v=1");

    await chrome.navigate("https://www.youtube.com/shorts/abc", "history");

    expectTabBlocked(chrome, "https://www.youtube.com/shorts/abc");
  });

  it("sends_the_tab_away_when_the_page_pushes_its_way_out_of_an_exception", async () => {
    await launchBlocking(
      chrome,
      blocklist("work", ["youtube.com"], {
        exceptions: ["youtube.com/feed/subscriptions"],
      }),
    );
    await chrome.navigate("https://www.youtube.com/feed/subscriptions");
    await chrome.navigate(
      "https://www.youtube.com/feed/subscriptions?flow=2",
      "history",
    );
    expectTabNotBlocked(chrome, "https://www.youtube.com/feed/subscriptions");

    await chrome.navigate("https://www.youtube.com/watch?v=1", "history");

    expectTabBlocked(chrome, "https://www.youtube.com/watch?v=1");
  });

  it("sends_the_tab_away_when_only_the_fragment_of_a_blocked_page_changes", async () => {
    await launchBlocking(chrome, blocklist("work", ["youtube.com/shorts"]));

    await chrome.navigate("https://youtube.com/shorts#x", "fragment", {
      tabId: 1,
    });
    await chrome.navigate("https://youtube.com/watch#/shorts", "fragment", {
      tabId: 2,
    });

    expectTabBlocked(chrome, "https://youtube.com/shorts#x", 1);
    expectTabNotBlocked(chrome, "https://youtube.com/watch#/shorts", 2);
  });

  it("leaves_navigations_inside_frames_to_the_rules", async () => {
    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));

    for (const how of ["commit", "history", "fragment"] as const) {
      await chrome.navigate("https://reddit.com/embed#x", how, { frameId: 3 });
    }

    expect(chrome.tabUpdates).toEqual([]);
  });
});

describe("only while a list is enforced", () => {
  it("sends_nothing_without_a_session_or_before_the_list_arrives", async () => {
    const work = blocklist("work", ["reddit.com"]);
    chrome.host.state = idleState();
    chrome.host.ignoreBlocklist("work");
    await launchWorker(chrome);
    await chrome.navigate("https://reddit.com/", "commit", { tabId: 1 });

    chrome.host.setState(sessionState({ blocklist_id: "work" }));
    await settle();
    await chrome.navigate("https://reddit.com/", "commit", { tabId: 2 });

    expectTabNotBlocked(chrome, "https://reddit.com/", 1);
    expectTabNotBlocked(chrome, "https://reddit.com/", 2);

    chrome.host.changeBlocklist(work);
    await settle();
    await chrome.navigate("https://reddit.com/", "commit", { tabId: 3 });

    expectTabBlocked(chrome, "https://reddit.com/", 3);
  });

  it("sends_nothing_during_a_break_that_frees_the_list", async () => {
    await launchBlocking(
      chrome,
      blocklist("work", ["reddit.com"]),
      sessionState({ phase: "short_break", lock: null }),
    );

    await chrome.navigate("https://reddit.com/");

    expectTabNotBlocked(chrome, "https://reddit.com/");
  });

  it("stops_when_the_session_ends", async () => {
    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));
    await chrome.navigate("https://reddit.com/", "commit", { tabId: 1 });
    expectTabBlocked(chrome, "https://reddit.com/", 1);

    chrome.host.setState(idleState());
    await settle();
    await chrome.navigate("https://reddit.com/", "commit", { tabId: 2 });

    expectTabNotBlocked(chrome, "https://reddit.com/", 2);
  });

  it("keeps_enforcing_the_list_while_the_service_is_out_of_reach", async () => {
    await launchBlocking(chrome, blocklist("work", ["youtube.com/shorts"]));
    chrome.host.failConnections = Number.POSITIVE_INFINITY;

    chrome.host.port.drop();
    await elapse(60_000);
    await chrome.navigate("https://youtube.com/shorts/1", "history");

    expectTabBlocked(chrome, "https://youtube.com/shorts/1");
  });
});
