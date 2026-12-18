// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.2: the service worker's side of the block page's
// `keitora:block-state` contract, which T-4.4 defined
// (support/t4-4-block-page.ts) and left open for T-4.2 (docs/roadmap.md,
// "Open for T-4.2 (from the T-4.4 review)"). The page believes a state only
// from the extension's own id; the worker, in turn, answers only the
// extension's own pages, only that read, and only with a state the page's own
// checks (`parseState` in src/block-page/block-state.ts) accept. The criteria
// are listed in t4-2-connection.spec.ts.
//
//  - AC-8 the read: `{ type, state }`, `state` always present, `null` when
//    nothing is blocking or the state is unknown; the service state mapped
//    and validated with the page's ranges
//      answers_the_page_with_the_session_that_is_blocking
//      reports_a_session_without_the_strict_lock_as_not_strict (none,
//        random_text)
//      reports_a_break_that_blocks
//      answers_null_when_no_session_is_running
//      answers_null_during_a_break_that_does_not_block
//      answers_null_before_the_state_is_known
//      answers_null_for_a_state_the_page_would_reject (three states)
//  - AC-8 the pushes: `{ type, state }` on every state change
//      pushes_every_change_to_the_open_pages
//      pushes_null_when_a_break_stops_blocking
//      a_push_with_no_page_open_breaks_nothing
//  - AC-8 who is answered, and what
//      answers_only_pages_of_its_own_extension (two senders)
//      answers_nothing_but_the_read (six messages)
//      registers_no_listener_for_other_extensions_or_web_pages

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  BLOCK_STATE,
  parseState,
  remainingAt,
  type BlockState,
} from "../../src/block-page/block-state";
import {
  ChromeWorkerFake,
  EXTENSION_ID,
  NOW,
  blockPageSender,
  blocklist,
  expectBlocked,
  expectNoRules,
  idleState,
  launchBlocking,
  launchWorker,
  sessionState,
  settle,
  type Sender,
} from "./support/t4-2-worker";

const WORK = blocklist("work", ["reddit.com"]);
const WORK_IN_BREAKS = blocklist("work", ["reddit.com"], {
  block_during_breaks: true,
});
const READ = { type: BLOCK_STATE };

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

/**
 * Checks that a message follows the contract: the type, a `state` that is
 * present, and either `null` or a state the page accepts exactly as it is.
 * Returns the state.
 */
function contractState(message: unknown): BlockState | null {
  expect(message).toMatchObject({ type: BLOCK_STATE });
  expect(Object.hasOwn(message as object, "state"), "state is missing").toBe(
    true,
  );
  const { state } = message as { state: unknown };
  if (state === null) {
    return null;
  }
  const parsed = parseState(state);
  expect(parsed, `the page would reject ${JSON.stringify(state)}`).not.toBe(
    null,
  );
  expect(state).toEqual(parsed);
  return parsed;
}

/** Asks as a block page would, and returns the state of the answer. */
async function read(
  sender: Sender = blockPageSender(),
): Promise<BlockState | null> {
  const answer = await chrome.ask(READ, sender);
  expect(answer.answered, "the worker did not answer the block page").toBe(
    true,
  );
  return contractState(answer.response);
}

/** Checks every push the worker made, and returns their states in order. */
function pushedStates(): (BlockState | null)[] {
  return chrome.pushes.map(contractState);
}

describe("answering the block page", () => {
  it("answers_the_page_with_the_session_that_is_blocking", async () => {
    await launchBlocking(chrome, WORK, sessionState());

    const state = await read();

    expect(state).toMatchObject({
      phase: "focus",
      cycle: 2,
      cycles: 4,
      strict: true,
      // The strict lock ends with the session: the active time left in the
      // whole session, from when the state was read.
      strictEndsAt: NOW + 3_000_000,
    });
    expect(remainingAt(state as BlockState, Date.now())).toBe(872_000);
  });

  it.each([{ kind: "none" }, { kind: "random_text", len: 12 }])(
    "reports_a_session_without_the_strict_lock_as_not_strict ($kind)",
    async (lock) => {
      await launchBlocking(chrome, WORK, sessionState({ lock }));

      const state = await read();

      expect(state).toMatchObject({ strict: false, strictEndsAt: null });
    },
  );

  it("reports_a_break_that_blocks", async () => {
    await launchBlocking(
      chrome,
      WORK_IN_BREAKS,
      sessionState({ phase: "long_break", cycle: 4, remaining_ms: 900_000 }),
    );

    const state = await read();

    expect(state).toMatchObject({ phase: "long_break", cycle: 4, cycles: 4 });
    expect(remainingAt(state as BlockState, Date.now())).toBe(900_000);
  });

  it("answers_null_when_no_session_is_running", async () => {
    chrome.host.state = idleState();
    await launchWorker(chrome);

    expect(await read()).toBe(null);
  });

  it("answers_null_during_a_break_that_does_not_block", async () => {
    await launchBlocking(chrome, WORK, sessionState({ phase: "short_break" }));

    expect(await read()).toBe(null);
  });

  it("answers_null_before_the_state_is_known", async () => {
    chrome.host.stateReply = { kind: "silent" };
    await launchWorker(chrome);

    expect(await read()).toBe(null);
  });

  it.each([
    ["a cycle beyond the session's cycles", sessionState({ cycle: 5 })],
    [
      "more than a day left in the phase",
      sessionState({ remaining_ms: 25 * 60 * 60 * 1000 }),
    ],
    ["a session with no preset", sessionState({ preset: null })],
  ])(
    "answers_null_for_a_state_the_page_would_reject (%s)",
    async (_label, state) => {
      await launchBlocking(chrome, WORK, state);

      expect(await read()).toBe(null);
      pushedStates();
    },
  );
});

describe("pushing to the block page", () => {
  it("pushes_every_change_to_the_open_pages", async () => {
    chrome.pageOpen = true;
    await launchBlocking(chrome, WORK_IN_BREAKS);

    const changes = [
      sessionState({ phase: "short_break", remaining_ms: 300_000 }),
      sessionState({ phase: "focus", cycle: 3, remaining_ms: 1_500_000 }),
      idleState(),
    ];
    const seen: (BlockState | null)[] = [];
    for (const change of changes) {
      const before = chrome.pushes.length;
      chrome.host.setState(change);
      await settle();
      expect(chrome.pushes.length).toBeGreaterThan(before);
      seen.push(pushedStates().at(-1) ?? null);
    }

    expect(seen[0]).toMatchObject({ phase: "short_break", cycle: 2 });
    expect(seen[1]).toMatchObject({ phase: "focus", cycle: 3 });
    expect(remainingAt(seen[1] as BlockState, Date.now())).toBe(1_500_000);
    expect(seen[2]).toBe(null);
    expect(Object.hasOwn(chrome.pushes.at(-1) as object, "state")).toBe(true);
  });

  it("pushes_null_when_a_break_stops_blocking", async () => {
    chrome.pageOpen = true;
    await launchBlocking(chrome, WORK);

    chrome.host.setState(sessionState({ phase: "short_break" }));
    await settle();

    expect(pushedStates().at(-1)).toBe(null);
  });

  it("a_push_with_no_page_open_breaks_nothing", async () => {
    // `sendMessage` rejects when no page listens, as Chrome's does; an
    // unhandled rejection would fail this test.
    chrome.pageOpen = false;
    await launchBlocking(chrome, WORK);

    chrome.host.setState(sessionState({ phase: "focus", cycle: 3 }));
    await settle();
    chrome.host.setState(idleState());
    await settle();

    expect(chrome.pushes.length).toBeGreaterThan(0);
    expectNoRules(chrome);
    expect(await read()).toBe(null);
  });
});

describe("who is answered, and what", () => {
  it.each<[string, Sender]>([
    [
      "another extension",
      {
        id: "otherextensionxxxxxxxxxxxxxxxxxx",
        url: "chrome-extension://otherextensionxxxxxxxxxxxxxxxxxx/page.html",
        origin: "chrome-extension://otherextensionxxxxxxxxxxxxxxxxxx",
        tab: { id: 9 },
        frameId: 0,
      },
    ],
    [
      "a sender with no id",
      {
        url: "https://evil.example/",
        origin: "https://evil.example",
        tab: { id: 9 },
        frameId: 0,
      },
    ],
  ])("answers_only_pages_of_its_own_extension (%s)", async (_label, sender) => {
    await launchBlocking(chrome, WORK);

    const answer = await chrome.ask(READ, sender);

    expect(answer.answered).toBe(false);
  });

  it.each([
    ["a stop request", { type: "keitora:stop" }],
    ["a protocol request", { type: "stop_session" }],
    [
      "a whole envelope",
      {
        v: 1,
        id: "page-1",
        kind: "request",
        payload: { type: "stop_session" },
      },
    ],
    ["the type as a bare string", BLOCK_STATE],
    ["null", null],
    ["a near miss of the type", { type: `${BLOCK_STATE}-all` }],
  ])("answers_nothing_but_the_read (%s)", async (_label, message) => {
    await launchBlocking(chrome, WORK);
    const sentBefore = chrome.host.allSent().length;

    const answer = await chrome.ask(message, blockPageSender());

    expect(answer.answered).toBe(false);
    // Nothing a page says reaches the host, and nothing changes.
    expect(chrome.host.allSent()).toHaveLength(sentBefore);
    expectBlocked(chrome, "https://reddit.com/");
  });

  it("registers_no_listener_for_other_extensions_or_web_pages", async () => {
    await launchBlocking(chrome, WORK);

    expect(chrome.onMessageExternal.listeners).toHaveLength(0);
    expect(chrome.onConnectExternal.listeners).toHaveLength(0);
    // The page's own read still works, from the extension's own id.
    expect(blockPageSender().id).toBe(EXTENSION_ID);
    expect(await read()).not.toBe(null);
  });
});
