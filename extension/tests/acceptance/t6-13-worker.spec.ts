// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.13, the service worker's side: it tells the block
// page that nothing blocks (`reason` `"idle"` or `"break"`, with `state`
// `null`) only once the browser's dynamic rules are really gone. The page
// opens the site again on that message (t6-13-block-page-return.spec.ts), so
// one sent early would have the leftover rule bring the page back, again and
// again. Test depth: critical.
//
// What the worker says while the rules are still there is not fixed here, only
// that it is neither `idle` nor `break`.
//
//  - W1 the reasons, as a push and as the answer to a read
//      says_break_in_a_break_that_does_not_block (short, long)
//      says_idle_when_the_session_ends_in_a_break
//      never_says_break_in_a_break_that_blocks
//      never_says_break_while_the_blocklist_is_unknown
//  - W2 nothing is said until the rules are gone
//      says_nothing_blocks_only_after_the_browser_removes_the_rules (idle,
//        break)
//      says_nothing_blocks_only_after_a_refused_removal_is_retried (idle,
//        break)
//      a_worker_that_starts_again_waits_for_the_leftover_rules_to_go
//  - W3 a focus that starts meanwhile
//      a_focus_that_starts_during_the_removal_silences_it
//      a_focus_that_starts_before_the_retry_silences_it
//  - W4 the exact address (maintainer's decision, 2026-12-29): the answer to
//    a block page's read gains `returnTo`, the last address the worker judged
//    blocked in that tab's top frame, without user info, when its host (with
//    port) is the one of the `url` parameter of `sender.url`. It is absent
//    otherwise, and in every push. That the block page's own address still
//    names only scheme and host is checked in t4-5-block-page-address.spec.ts.
//      gives_a_tab_back_the_exact_address_that_was_blocked
//      gives_the_last_address_blocked_in_the_tab
//      gives_no_address_to_anyone_else (four readers)
//      forgets_the_address_when_the_tab_goes_where_nothing_blocks
//      a_frame_inside_the_page_changes_nothing

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { BLOCK_STATE } from "../../src/block-page/block-state";
import {
  ChromeWorkerFake,
  NOW,
  blocklist,
  elapse,
  expectBlocked,
  expectNoRules,
  expectTabNotBlocked,
  idleState,
  launchBlocking,
  launchWorker,
  persistedRule,
  sessionState,
  settle,
  type Sender,
  type ServiceState,
} from "./support/t4-2-worker";

const SITE = "https://reddit.com/";
const WORK = blocklist("work", ["reddit.com"]);
const FOCUS = sessionState({ lock: { kind: "none" } });
const BREAK = sessionState({
  phase: "short_break",
  remaining_ms: 300_000,
  lock: { kind: "none" },
});

/** The two ways a session stops blocking, with the reason of each. */
const UNBLOCKS: [string, ServiceState][] = [
  ["idle", idleState()],
  ["break", BREAK],
];

/** Longer than any wait between the worker's own tries and reads. */
const LONG_MS = 65_000;

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  vi.spyOn(console, "warn").mockImplementation(() => {});
  chrome = new ChromeWorkerFake();
  chrome.pageOpen = true;
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** The reason of a message, which must follow the contract. */
function reasonOf(message: unknown): unknown {
  expect(message).toMatchObject({ type: BLOCK_STATE });
  const { state, reason } = message as { state?: unknown; reason?: unknown };
  if (reason !== undefined) {
    expect(state, "a reason goes with no state").toBe(null);
  }
  return reason;
}

/** The reason the worker answers a block page's read with. */
async function readReason(): Promise<unknown> {
  const answer = await chrome.ask({ type: BLOCK_STATE });
  expect(answer.answered, "the worker did not answer").toBe(true);
  return reasonOf(answer.response);
}

/** The reasons of the pushes that say that nothing blocks. */
function unblockedPushes(): unknown[] {
  return chrome.pushes
    .map(reasonOf)
    .filter((reason) => reason === "idle" || reason === "break");
}

/** Checks that no message, pushed or read, says that nothing blocks. */
async function expectSilent(): Promise<void> {
  expect(unblockedPushes(), "pushed too early").toEqual([]);
  expect(["idle", "break"], "answered too early").not.toContain(
    await readReason(),
  );
}

/** Checks that `reason` was pushed last, is read, and is true. */
async function expectSaid(reason: string): Promise<void> {
  expectNoRules(chrome);
  expect(reasonOf(chrome.pushes.at(-1)), "the last push").toBe(reason);
  expect(await readReason(), "the answer to a read").toBe(reason);
  // The page opens the site now: nothing sends the tab back.
  await chrome.navigate(SITE);
  expectTabNotBlocked(chrome, SITE);
}

/**
 * Makes the browser take its time over rule updates: from `hold` to
 * `release`, none is carried out or answered.
 */
function slowRules(): { hold(): void; release(): Promise<void> } {
  const api = chrome.dnr.api;
  const update = api.updateDynamicRules;
  let gate: Promise<void> = Promise.resolve();
  let open: () => void = () => {};
  api.updateDynamicRules = async (options, callback) => {
    await gate;
    return update(options, callback);
  };
  return {
    hold: () => {
      gate = new Promise((resolve) => {
        open = resolve;
      });
    },
    release: async () => {
      open();
      gate = Promise.resolve();
      await settle();
    },
  };
}

describe("why nothing blocks (W1)", () => {
  it.each(["short_break", "long_break"] as const)(
    "says_break_in_a_break_that_does_not_block (%s)",
    async (phase) => {
      await launchBlocking(chrome, WORK, FOCUS);
      await expectSilent();

      chrome.host.setState({ ...BREAK, phase });
      await settle();

      await expectSaid("break");
    },
  );

  it("says_idle_when_the_session_ends_in_a_break", async () => {
    // The rules went when the break started: there are none left to remove.
    await launchBlocking(chrome, WORK, FOCUS);
    chrome.host.setState(BREAK);
    await settle();

    chrome.host.setState(idleState());
    await settle();

    await expectSaid("idle");
  });

  it("never_says_break_in_a_break_that_blocks", async () => {
    await launchBlocking(chrome, { ...WORK, block_during_breaks: true }, FOCUS);

    chrome.host.setState(BREAK);
    await elapse(LONG_MS);

    await expectSilent();
    expectBlocked(chrome, SITE);
  });

  it("never_says_break_while_the_blocklist_is_unknown", async () => {
    // Whether the break blocks is in the blocklist, which can't be read.
    chrome.dnr.preload([persistedRule(1, "reddit.com")]);
    chrome.host.state = BREAK;
    chrome.host.ignoreBlocklist("work");

    await launchWorker(chrome);
    await elapse(LONG_MS);

    await expectSilent();
    expectBlocked(chrome, SITE);
  });
});

describe("waiting for the rules to go (W2)", () => {
  it.each(UNBLOCKS)(
    "says_nothing_blocks_only_after_the_browser_removes_the_rules (%s)",
    async (reason, state) => {
      const rules = slowRules();
      await launchBlocking(chrome, WORK, FOCUS);
      expectBlocked(chrome, SITE);

      rules.hold();
      chrome.host.setState(state);
      await settle();
      await expectSilent();
      // Nor when the periodic read brings the same state again.
      await elapse(LONG_MS);
      expectBlocked(chrome, SITE);
      await expectSilent();

      await rules.release();

      await expectSaid(reason);
    },
  );

  it.each(UNBLOCKS)(
    "says_nothing_blocks_only_after_a_refused_removal_is_retried (%s)",
    async (reason, state) => {
      await launchBlocking(chrome, WORK, FOCUS);

      chrome.dnr.failUpdates = 2;
      chrome.host.setState(state);
      await settle();
      expectBlocked(chrome, SITE);
      await expectSilent();

      // The first retry, a second later, is refused too.
      await elapse(1_000);
      expect(chrome.dnr.failUpdates).toBe(0);
      expectBlocked(chrome, SITE);
      await expectSilent();

      await elapse(10_000);

      await expectSaid(reason);
    },
  );

  it("a_worker_that_starts_again_waits_for_the_leftover_rules_to_go", async () => {
    const rules = slowRules();
    chrome.dnr.preload([persistedRule(1, "reddit.com")]);
    chrome.host.state = idleState();

    rules.hold();
    await launchWorker(chrome);
    expectBlocked(chrome, SITE);
    await expectSilent();

    await rules.release();

    await expectSaid("idle");
  });
});

describe("a focus that starts meanwhile (W3)", () => {
  it("a_focus_that_starts_during_the_removal_silences_it", async () => {
    const rules = slowRules();
    await launchBlocking(chrome, WORK, FOCUS);

    rules.hold();
    chrome.host.setState(BREAK);
    await settle();
    chrome.host.setState({ ...FOCUS, cycle: 3 });
    await settle();
    await rules.release();
    await elapse(LONG_MS);

    await expectSilent();
    expectBlocked(chrome, SITE);
    expect(chrome.pushes.at(-1)).toMatchObject({
      state: { phase: "focus", cycle: 3 },
    });
  });

  it("a_focus_that_starts_before_the_retry_silences_it", async () => {
    await launchBlocking(chrome, WORK, FOCUS);

    chrome.dnr.failUpdates = 1;
    chrome.host.setState(idleState());
    await settle();
    chrome.host.setState({ ...FOCUS, cycle: 1 });
    await elapse(LONG_MS);

    await expectSilent();
    expectBlocked(chrome, SITE);
  });
});

describe("the address to go back to (W4)", () => {
  /**
   * The block page the worker sent the tab `tabId` to, as a sender: its id
   * and address, the tab's id, and the frame.
   */
  function blockPageIn(tabId: number): Sender {
    const url = chrome.tabSentTo(tabId).at(-1);
    if (url === undefined) {
      throw new Error(`tab ${tabId} was not sent to the block page`);
    }
    return { id: chrome.api.runtime.id, url, tab: { id: tabId }, frameId: 0 };
  }

  /** The worker's answer to a read from `sender`. */
  async function answerTo(sender: Sender): Promise<object> {
    const answer = await chrome.ask({ type: BLOCK_STATE }, sender);
    expect(answer.answered, "the worker did not answer").toBe(true);
    reasonOf(answer.response);
    return answer.response as object;
  }

  afterEach(() => {
    for (const push of chrome.pushes) {
      expect(push, "a push reaches every page").not.toHaveProperty("returnTo");
    }
  });

  it("gives_a_tab_back_the_exact_address_that_was_blocked", async () => {
    // Tab 1 was open when the focus started; the others go there during it.
    chrome.openTab("https://reddit.com/r/rust?sort=new#top", 1);
    await launchBlocking(chrome, WORK, FOCUS);
    await chrome.navigate(
      "http://me:pw@old.reddit.com:8080/a?b=c#d",
      "commit",
      {
        tabId: 2,
      },
    );
    await chrome.navigate("https://www.reddit.com/r/vue/?x", "history", {
      tabId: 3,
    });
    const addresses: [number, string][] = [
      [1, "https://reddit.com/r/rust?sort=new#top"],
      [2, "http://old.reddit.com:8080/a?b=c#d"],
      [3, "https://www.reddit.com/r/vue/?x"],
    ];

    for (const [tabId, returnTo] of addresses) {
      expect(await answerTo(blockPageIn(tabId))).toMatchObject({
        state: { phase: "focus" },
        returnTo,
      });
    }

    // And still once nothing blocks, as when the page is reloaded then.
    chrome.host.setState(idleState());
    await settle();
    for (const [tabId, returnTo] of addresses) {
      expect(await answerTo(blockPageIn(tabId))).toMatchObject({
        reason: "idle",
        returnTo,
      });
    }
  });

  it("gives_the_last_address_blocked_in_the_tab", async () => {
    await launchBlocking(chrome, WORK, FOCUS);

    await chrome.navigate("https://reddit.com/first", "commit", { tabId: 4 });
    await chrome.navigate("https://reddit.com/second", "commit", { tabId: 4 });

    expect(await answerTo(blockPageIn(4))).toMatchObject({
      returnTo: "https://reddit.com/second",
    });
  });

  it.each<[string, (page: Sender) => Sender]>([
    ["another tab", (page) => ({ ...page, tab: { id: 5 } })],
    ["a frame of the tab", (page) => ({ ...page, frameId: 3 })],
    [
      "a block page of another host",
      (page) => ({ ...page, url: page.url?.replace("reddit", "old.reddit") }),
    ],
    [
      "a block page of another port",
      (page) => ({ ...page, url: `${page.url ?? ""}:8443` }),
    ],
  ])("gives_no_address_to_anyone_else (%s)", async (_label, reader) => {
    await launchBlocking(chrome, WORK, FOCUS);
    await chrome.navigate("https://reddit.com/mine", "commit", { tabId: 4 });
    const page = blockPageIn(4);
    expect(await answerTo(page)).toHaveProperty("returnTo");

    expect(await answerTo(reader(page))).not.toHaveProperty("returnTo");
  });

  it("forgets_the_address_when_the_tab_goes_where_nothing_blocks", async () => {
    await launchBlocking(chrome, WORK, FOCUS);
    await chrome.navigate("https://reddit.com/old", "commit", { tabId: 4 });
    const page = blockPageIn(4);
    expect(await answerTo(page)).toHaveProperty("returnTo");

    // A short link that redirects to reddit.com: only the rules see that
    // request, so the worker doesn't know the address it was for.
    await chrome.navigate("https://short.example/x", "commit", { tabId: 4 });

    expect(await answerTo(page)).not.toHaveProperty("returnTo");
  });

  it("a_frame_inside_the_page_changes_nothing", async () => {
    await launchBlocking(chrome, WORK, FOCUS);
    await chrome.navigate("https://reddit.com/top", "commit", { tabId: 4 });
    const page = blockPageIn(4);

    for (const url of ["https://reddit.com/embed", "https://ads.example/"]) {
      await chrome.navigate(url, "commit", { tabId: 4, frameId: 3 });

      expect(await answerTo(page), url).toMatchObject({
        returnTo: "https://reddit.com/top",
      });
    }
  });
});
