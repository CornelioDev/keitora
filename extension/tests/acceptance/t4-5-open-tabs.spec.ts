// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.5, "Reload already-open tabs that match when a
// session starts" (docs/roadmap.md, issue #82). The request rules and the
// navigation listener only act on what loads from now on, so a page that was
// already open when blocking started would stay usable. Whenever the worker
// starts enforcing a blocklist, it goes through every open tab
// (`tabs.query({})`) and sends each one whose top-frame address the list
// blocks straight to the block page with `tabs.update`; not a reload, since a
// page the site's own service worker serves escapes the request rules. The
// criteria, as the orchestrator set them:
//
//  - AC-1 whenever enforcing starts (a focus starts, a break whose list
//    blocks during breaks, the active list changes or is read again with new
//    content, the first list after a restart of the worker or the browser,
//    issue #246), every open tab the list blocks goes to the block page,
//    decided like the navigation listener (exceptions and path rules
//    included); unblocked tabs, non-http(s) tabs and tabs on the block page
//    are left alone
//      sends_open_tabs_the_list_blocks_to_the_block_page_when_a_focus_starts
//      sends_open_tabs_away_when_the_worker_restarts_into_a_session
//      sends_open_tabs_away_when_a_break_whose_list_blocks_starts
//      sends_away_the_open_tabs_a_newly_active_list_blocks
//      sends_away_the_open_tabs_a_changed_list_now_blocks
//      sends_open_tabs_away_when_a_change_makes_the_list_block_in_the_break
//      sends_open_tabs_away_when_the_list_read_after_a_reconnection_is_new
//      judges_an_open_tab_like_the_shared_fixture (one test per case)
//      leaves_unblocked_pages_other_schemes_and_the_block_page_alone
//      does_not_send_a_tab_already_on_the_block_page_again
//  - AC-2 nothing is swept while nothing is blocked, or while what to block
//    is unknown
//      sends_no_tab_away_without_a_session_or_after_it_ends
//      sends_no_tab_away_during_a_break_that_does_not_block
//      sends_no_tab_away_while_the_host_is_missing
//      sends_no_tab_away_until_the_list_can_be_read
//  - AC-3 no new extension permission
//      needs_no_new_permission_to_go_through_open_tabs
//  - AC-4 a tab closed in between, or `tabs.query` failing or throwing,
//    throws nothing out of the worker and stops no other tab
//      a_tab_closed_before_it_is_sent_away_does_not_stop_the_others
//      a_failing_tab_query_leaves_the_worker_enforcing
//      a_tab_query_that_throws_leaves_the_worker_enforcing
//
// AC-5, the block page address, is in t4-5-block-page-address.spec.ts.

import { readFileSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  BLOCK_PAGE_PATH,
  ChromeWorkerFake,
  EXTENSION_ID,
  NOW,
  blocklist,
  elapse,
  expectBlocked,
  expectTabBlocked,
  expectTabNotBlocked,
  idleState,
  launchBlocking,
  launchWorker,
  persistedRule,
  sessionState,
  settle,
} from "./support/t4-2-worker";
import { applicable } from "./support/t4-3-fixture";

/** Blocks two sites whole and one path, and frees a subdomain. */
const WORK = blocklist(
  "work",
  ["reddit.com", "youtube.com/shorts", "google.com"],
  { exceptions: ["mail.google.com"] },
);

const BLOCK_PAGE = `chrome-extension://${EXTENSION_ID}${BLOCK_PAGE_PATH}`;

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

/** Open tabs in two windows, three of which {@link WORK} blocks. */
function openMixedTabs(): void {
  chrome.openTab("https://reddit.com/r/rust?sort=new#top", 1);
  chrome.openTab("https://old.reddit.com/", 2, 2);
  chrome.openTab("https://youtube.com/shorts/abc", 3, 2);
  chrome.openTab("https://youtube.com/watch?v=1", 4);
  chrome.openTab("https://mail.google.com/mail/u/0/", 5);
  chrome.openTab("https://news.example/", 6);
}

/** Checks that exactly the tabs of {@link openMixedTabs} WORK blocks went. */
function expectMixedTabsSentAway(): void {
  expectTabBlocked(chrome, "https://reddit.com/r/rust?sort=new#top", 1);
  expectTabBlocked(chrome, "https://old.reddit.com/", 2);
  expectTabBlocked(chrome, "https://youtube.com/shorts/abc", 3);
  expectTabNotBlocked(chrome, "https://youtube.com/watch?v=1", 4);
  expectTabNotBlocked(chrome, "https://mail.google.com/mail/u/0/", 5);
  expectTabNotBlocked(chrome, "https://news.example/", 6);
}

/**
 * Collects what escapes the worker without being handled until `stop` is
 * called: rejected promises nobody caught and exceptions thrown from a
 * callback. Leaves real time running for a moment first, so that Node
 * reports them.
 */
function watchForEscapes(): { stop: () => Promise<unknown[]> } {
  const escaped: unknown[] = [];
  const record = (reason: unknown): void => {
    escaped.push(reason);
  };
  process.on("unhandledRejection", record);
  process.on("uncaughtException", record);
  return {
    stop: async () => {
      vi.useRealTimers();
      await new Promise((resolve) => setTimeout(resolve, 10));
      process.off("unhandledRejection", record);
      process.off("uncaughtException", record);
      return escaped;
    },
  };
}

describe("when the worker starts enforcing a list", () => {
  it("sends_open_tabs_the_list_blocks_to_the_block_page_when_a_focus_starts", async () => {
    chrome.host.serve(WORK);
    chrome.host.state = idleState();
    openMixedTabs();
    await launchWorker(chrome);
    expect(chrome.tabUpdates).toEqual([]);

    chrome.host.setState(sessionState({ blocklist_id: "work" }));
    await settle();

    expectMixedTabsSentAway();
    // The block page gets the site, never the path, query or fragment.
    expect(JSON.stringify(chrome.tabUpdates)).not.toMatch(/rust|sort|top|abc/);
  });

  it("sends_open_tabs_away_when_the_worker_restarts_into_a_session", async () => {
    // Issue #246: the worker (or the whole browser) starts again while a
    // session runs, with the pages it had open restored.
    chrome.dnr.preload([persistedRule(1, "reddit.com")]);
    openMixedTabs();

    await launchBlocking(chrome, WORK);

    expectMixedTabsSentAway();
  });

  it("sends_open_tabs_away_when_a_break_whose_list_blocks_starts", async () => {
    chrome.host.serve(
      blocklist("work", ["reddit.com"], { block_during_breaks: true }),
    );
    chrome.host.state = idleState();
    chrome.openTab("https://reddit.com/", 1);
    chrome.openTab("https://news.example/", 2);
    await launchWorker(chrome);

    chrome.host.setState(
      sessionState({ phase: "short_break", lock: null, blocklist_id: "work" }),
    );
    await settle();

    expectTabBlocked(chrome, "https://reddit.com/", 1);
    expectTabNotBlocked(chrome, "https://news.example/", 2);
  });

  it("sends_away_the_open_tabs_a_newly_active_list_blocks", async () => {
    chrome.openTab("https://reddit.com/", 1);
    chrome.openTab("https://youtube.com/shorts/abc", 3);
    chrome.openTab("https://news.example/", 6);
    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));
    expectTabBlocked(chrome, "https://reddit.com/", 1);
    expectTabNotBlocked(chrome, "https://youtube.com/shorts/abc", 3);

    chrome.host.serve(blocklist("study", ["youtube.com/shorts"]));
    chrome.host.setState(sessionState({ blocklist_id: "study" }));
    await settle();

    expectTabBlocked(chrome, "https://youtube.com/shorts/abc", 3);
    expectTabNotBlocked(chrome, "https://news.example/", 6);
    expect(chrome.tabSentTo(1)).toHaveLength(1);
  });

  it("sends_away_the_open_tabs_a_changed_list_now_blocks", async () => {
    chrome.openTab("https://youtube.com/shorts/abc", 3);
    chrome.openTab("https://youtube.com/watch?v=1", 4);
    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));
    expect(chrome.tabUpdates).toEqual([]);

    chrome.host.changeBlocklist(
      blocklist("work", ["reddit.com", "youtube.com/shorts"]),
    );
    await settle();

    expectTabBlocked(chrome, "https://youtube.com/shorts/abc", 3);
    expectTabNotBlocked(chrome, "https://youtube.com/watch?v=1", 4);
  });

  it("sends_open_tabs_away_when_a_change_makes_the_list_block_in_the_break", async () => {
    chrome.openTab("https://reddit.com/", 1);
    await launchBlocking(
      chrome,
      blocklist("work", ["reddit.com"]),
      sessionState({ phase: "short_break", lock: null }),
    );
    expect(chrome.tabUpdates).toEqual([]);

    chrome.host.changeBlocklist(
      blocklist("work", ["reddit.com"], { block_during_breaks: true }),
    );
    await settle();

    expectTabBlocked(chrome, "https://reddit.com/", 1);
  });

  it("sends_open_tabs_away_when_the_list_read_after_a_reconnection_is_new", async () => {
    chrome.openTab("https://youtube.com/shorts/abc", 3);
    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));

    // The list changes while the host is away: the event is missed, and only
    // the read after reconnecting tells.
    chrome.host.port.drop();
    chrome.host.serve(blocklist("work", ["reddit.com", "youtube.com/shorts"]));
    await elapse(5_000);

    expect(chrome.host.openPorts).toHaveLength(1);
    expectTabBlocked(chrome, "https://youtube.com/shorts/abc", 3);
  });
});

describe("which open tabs go to the block page", () => {
  it.each(applicable.map((fixtureCase) => [fixtureCase.name, fixtureCase]))(
    "judges_an_open_tab_like_the_shared_fixture: %s",
    async (_name, fixtureCase) => {
      chrome.openTab(fixtureCase.url, 1);

      await launchBlocking(
        chrome,
        blocklist("work", [], {
          targets: fixtureCase.targets,
          exceptions: fixtureCase.exceptions,
        }),
      );

      if (fixtureCase.blocked) {
        expectTabBlocked(chrome, fixtureCase.url);
      } else {
        expectTabNotBlocked(chrome, fixtureCase.url);
      }
    },
  );

  it("leaves_unblocked_pages_other_schemes_and_the_block_page_alone", async () => {
    // One tab the list blocks, so that the sweep is known to have run.
    chrome.openTab("https://reddit.com/", 1);
    chrome.openTab("https://news.example/reddit.com", 2);
    chrome.openTab("chrome://settings/", 3);
    chrome.openTab("edge://newtab/", 4);
    chrome.openTab("file:///C:/Users/me/reddit.com/index.html", 5);
    chrome.openTab("about:blank", 6);
    chrome.openTab("view-source:https://reddit.com/", 7);
    // The extension can read this one's address: blob: is not http(s).
    chrome.openTab(
      "blob:https://reddit.com/0b7c6e4a-36f4-4b9a-a3c2-6d4f0e5a1b2c",
      8,
    );
    // The block page, in the format it is given now and in an older one.
    chrome.openTab(`${BLOCK_PAGE}?url=https://reddit.com`, 9);
    chrome.openTab(
      `${BLOCK_PAGE}?url=${encodeURIComponent("https://reddit.com")}`,
      10,
    );
    chrome.openTab(
      "chrome-extension://otherextensionxxxxxxxxxxxxxxxxxx/reddit.com",
      11,
    );

    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));

    expectTabBlocked(chrome, "https://reddit.com/", 1);
    expect(chrome.tabUpdates.map((update) => update.tabId)).toEqual([1]);
  });

  it("does_not_send_a_tab_already_on_the_block_page_again", async () => {
    chrome.openTab("https://reddit.com/", 1);
    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));
    expectTabBlocked(chrome, "https://reddit.com/", 1);

    chrome.host.changeBlocklist(
      blocklist("work", ["reddit.com", "youtube.com"]),
    );
    await settle();

    expect(chrome.tabSentTo(1)).toHaveLength(1);
  });
});

describe("while nothing is blocked, or what to block is unknown", () => {
  it("sends_no_tab_away_without_a_session_or_after_it_ends", async () => {
    chrome.host.serve(blocklist("work", ["reddit.com"]));
    chrome.host.state = idleState();
    chrome.openTab("https://reddit.com/", 1);
    await launchWorker(chrome);
    chrome.host.setState(idleState());
    await settle();
    expectTabNotBlocked(chrome, "https://reddit.com/", 1);

    chrome.host.setState(sessionState({ blocklist_id: "work" }));
    await settle();
    expectTabBlocked(chrome, "https://reddit.com/", 1);

    chrome.host.setState(idleState());
    await settle();
    chrome.openTab("https://reddit.com/", 2);
    chrome.host.setState(idleState());
    await settle();

    expectTabNotBlocked(chrome, "https://reddit.com/", 2);
  });

  it("sends_no_tab_away_during_a_break_that_does_not_block", async () => {
    chrome.openTab("https://reddit.com/", 1);

    await launchBlocking(
      chrome,
      blocklist("work", ["reddit.com"]),
      sessionState({ phase: "long_break", lock: null }),
    );

    expect(chrome.tabUpdates).toEqual([]);
  });

  it("sends_no_tab_away_while_the_host_is_missing", async () => {
    // A previous run's rules stay, so the browser still blocks the site, but
    // with no state the worker has nothing to judge open tabs by.
    chrome.dnr.preload([persistedRule(1, "reddit.com")]);
    chrome.host.failConnections = Number.POSITIVE_INFINITY;
    chrome.openTab("https://reddit.com/", 1);

    await launchWorker(chrome);
    await elapse(60_000);

    expect(chrome.tabUpdates).toEqual([]);
    expectBlocked(chrome, "https://reddit.com/");
  });

  it("sends_no_tab_away_until_the_list_can_be_read", async () => {
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.replyToBlocklist("work", {
      type: "error",
      error: { code: "internal" },
    });
    chrome.openTab("https://reddit.com/", 1);
    await launchWorker(chrome);
    expect(chrome.tabUpdates).toEqual([]);

    // The worker reads the list again a second later, and this time gets it.
    chrome.host.serve(blocklist("work", ["reddit.com"]));
    await elapse(1_000);

    expectTabBlocked(chrome, "https://reddit.com/", 1);
  });
});

describe("the manifest", () => {
  it("needs_no_new_permission_to_go_through_open_tabs", () => {
    // Host access to http(s) pages already shows those tabs' addresses to
    // `tabs.query`, and `tabs.update` needs no permission: no `tabs`, no
    // `storage`.
    const manifest = JSON.parse(
      readFileSync(
        new URL("../../src/manifest.json", import.meta.url),
        "utf-8",
      ),
    ) as { permissions: string[]; host_permissions: string[] };

    expect([...manifest.permissions].sort()).toEqual([
      "declarativeNetRequestWithHostAccess",
      "nativeMessaging",
      "webNavigation",
    ]);
    expect([...manifest.host_permissions].sort()).toEqual([
      "http://*/*",
      "https://*/*",
    ]);
  });
});

describe("when going through the tabs fails", () => {
  it("a_tab_closed_before_it_is_sent_away_does_not_stop_the_others", async () => {
    const escapes = watchForEscapes();
    chrome.openTab("https://reddit.com/a", 1);
    chrome.openTab("https://reddit.com/b", 2);
    chrome.openTab("https://reddit.com/c", 3);
    chrome.closeAfterQuery.add(1);
    chrome.closeAfterQuery.add(2);

    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));

    expectTabNotBlocked(chrome, "https://reddit.com/a", 1);
    expectTabNotBlocked(chrome, "https://reddit.com/b", 2);
    expectTabBlocked(chrome, "https://reddit.com/c", 3);
    // The worker goes on enforcing.
    await chrome.navigate("https://reddit.com/", "commit", { tabId: 9 });
    expectTabBlocked(chrome, "https://reddit.com/", 9);
    expect(await escapes.stop()).toEqual([]);
  });

  it("a_failing_tab_query_leaves_the_worker_enforcing", async () => {
    const escapes = watchForEscapes();
    chrome.tabQueryFailure = "reject";
    chrome.openTab("https://reddit.com/", 1);

    await launchBlocking(chrome, blocklist("work", ["reddit.com"]));

    expectBlocked(chrome, "https://reddit.com/");
    await chrome.navigate("https://reddit.com/", "commit", { tabId: 9 });
    expectTabBlocked(chrome, "https://reddit.com/", 9);

    // The next time enforcing starts, the tabs are gone through again.
    chrome.tabQueryFailure = null;
    chrome.openTab("https://youtube.com/", 3);
    chrome.host.changeBlocklist(
      blocklist("work", ["reddit.com", "youtube.com"]),
    );
    await settle();

    expectTabBlocked(chrome, "https://youtube.com/", 3);
    expect(await escapes.stop()).toEqual([]);
  });

  it("a_tab_query_that_throws_leaves_the_worker_enforcing", async () => {
    const escapes = watchForEscapes();
    chrome.host.serve(blocklist("work", ["reddit.com"]));
    chrome.host.state = idleState();
    chrome.tabQueryFailure = "throw";
    chrome.openTab("https://reddit.com/", 1);
    await launchWorker(chrome);

    expect(() => {
      chrome.host.setState(sessionState({ blocklist_id: "work" }));
    }).not.toThrow();
    await settle();

    expectBlocked(chrome, "https://reddit.com/");
    await chrome.navigate("https://reddit.com/", "commit", { tabId: 9 });
    expectTabBlocked(chrome, "https://reddit.com/", 9);

    chrome.tabQueryFailure = null;
    chrome.openTab("https://youtube.com/", 3);
    chrome.host.changeBlocklist(
      blocklist("work", ["reddit.com", "youtube.com"]),
    );
    await settle();

    expectTabBlocked(chrome, "https://youtube.com/", 3);
    expect(await escapes.stop()).toEqual([]);
  });
});
