// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.3: the findings of the T-4.2 review that were
// assigned to this task. The criteria are listed in
// t4-3-paths-exceptions.spec.ts.
//
//  - AC-5 a failed `updateDynamicRules` is retried, not left stale forever
//      retries_a_rule_update_the_browser_failed
//      keeps_the_rules_in_place_and_does_not_hammer_while_updates_keep_failing
//      a_retry_never_brings_back_an_older_rule_set
//  - AC-5 `object` requests (plugins, `<object>` and `<embed>`) are
//    redirected too
//      redirects_objects_as_well_as_pages_and_frames
//  - AC-5 the block page's channel checks the sender's `url` (QA L2 of T-4.2)
//      answers_no_sender_outside_its_own_origin (three senders)
//  - AC-5 the blocklist read's backoff starts again for a newly named list
//      a_new_list_is_read_again_one_second_after_a_failure

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { BLOCK_STATE } from "../../src/block-page/block-state";
import {
  ChromeWorkerFake,
  EXTENSION_ID,
  BLOCK_PAGE_PATH,
  NOW,
  blockPageSender,
  blocklist,
  elapse,
  expectBlocked,
  expectNotBlocked,
  launchBlocking,
  launchWorker,
  persistedRule,
  sessionState,
  settle,
  type Sender,
} from "./support/t4-2-worker";

const WORK = blocklist("work", ["reddit.com"]);

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("a rule update the browser fails", () => {
  it("retries_a_rule_update_the_browser_failed", async () => {
    chrome.dnr.preload([persistedRule(1, "older.example")]);
    chrome.dnr.failUpdates = 1;

    await launchBlocking(chrome, WORK);
    // No other event comes: the worker must try again on its own.
    await elapse(60_000);

    expect(chrome.dnr.attempts).toBeGreaterThanOrEqual(2);
    expectBlocked(chrome, "https://reddit.com/");
    expectNotBlocked(chrome, "https://older.example/");
  });

  it("keeps_the_rules_in_place_and_does_not_hammer_while_updates_keep_failing", async () => {
    chrome.dnr.preload([persistedRule(1, "older.example")]);
    chrome.dnr.failUpdates = 1_000_000;

    await launchBlocking(chrome, WORK);
    await elapse(60_000);

    // Retried, but not in a loop: at most about two tries a second.
    expect(chrome.dnr.attempts).toBeGreaterThanOrEqual(2);
    expect(chrome.dnr.attempts).toBeLessThanOrEqual(120);
    expectBlocked(chrome, "https://older.example/");
  });

  it("a_retry_never_brings_back_an_older_rule_set", async () => {
    chrome.dnr.failUpdates = 1;
    await launchBlocking(chrome, WORK);

    chrome.host.changeBlocklist(blocklist("work", ["youtube.com"]));
    await settle();
    await elapse(60_000);

    expectBlocked(chrome, "https://youtube.com/");
    expectNotBlocked(chrome, "https://reddit.com/");
  });
});

describe("what is redirected", () => {
  it("redirects_objects_as_well_as_pages_and_frames", async () => {
    await launchBlocking(
      chrome,
      blocklist("work", ["reddit.com", "youtube.com/shorts"]),
    );

    expectBlocked(chrome, "https://reddit.com/player.swf", "object");
    expectBlocked(chrome, "https://youtube.com/shorts/1", "object");
    expectNotBlocked(chrome, "https://youtube.com/watch?v=1", "object");
    expectNotBlocked(chrome, "https://example.com/player.swf", "object");
  });
});

describe("the block page's channel", () => {
  const pageUrl = `chrome-extension://${EXTENSION_ID}${BLOCK_PAGE_PATH}`;
  it.each<[string, Sender]>([
    [
      "a content script on a web page",
      {
        id: EXTENSION_ID,
        url: "https://evil.example/page",
        origin: "https://evil.example",
        tab: { id: 9, url: "https://evil.example/page" },
        frameId: 0,
      },
    ],
    ["a sender with its id but no url", { id: EXTENSION_ID, tab: { id: 9 } }],
    [
      "an origin that only starts like its own",
      {
        id: EXTENSION_ID,
        url: pageUrl.replace(EXTENSION_ID, `${EXTENSION_ID}x`),
        origin: `chrome-extension://${EXTENSION_ID}x`,
        tab: { id: 9 },
        frameId: 0,
      },
    ],
  ])(
    "answers_no_sender_outside_its_own_origin (%s)",
    async (_label, sender) => {
      await launchBlocking(chrome, WORK);

      const answer = await chrome.ask({ type: BLOCK_STATE }, sender);

      expect(answer.answered).toBe(false);
      // Its own page is still answered.
      expect(
        (await chrome.ask({ type: BLOCK_STATE }, blockPageSender())).answered,
      ).toBe(true);
    },
  );
});

describe("reading the blocklist again after a failure", () => {
  it("a_new_list_is_read_again_one_second_after_a_failure", async () => {
    const failure = { type: "error", error: { code: "internal" } };
    chrome.host.state = sessionState({ blocklist_id: "a" });
    chrome.host.replyToBlocklist("a", failure);
    await launchWorker(chrome);
    // List `a` keeps failing, so its wait has grown well past a second.
    await elapse(64_000);
    const readsOfA = chrome.host
      .allRequests("get_blocklist")
      .filter((request) => request.payload.id === "a");
    expect(readsOfA.length).toBeGreaterThanOrEqual(6);

    chrome.host.replyToBlocklist("b", failure);
    chrome.host.setState(sessionState({ blocklist_id: "b" }));
    await settle();
    expect(
      chrome.host
        .allRequests("get_blocklist")
        .filter((request) => request.payload.id === "b"),
    ).toHaveLength(1);
    chrome.host.serve(blocklist("b", ["youtube.com"]));

    await elapse(1_000);

    expectBlocked(chrome, "https://youtube.com/");
  });
});
