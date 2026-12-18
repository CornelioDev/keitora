// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.2: which phases of a session block, and which
// blocklist is the active one. The criteria are listed in
// t4-2-connection.spec.ts.
//
//  - AC-3 focus blocks, and so does a break whose blocklist blocks during
//    breaks; a paused session keeps blocking; idle, or a break without
//    `block_during_breaks`, removes the worker's rules
//      focus_applies_the_active_blocklist
//      a_paused_focus_keeps_blocking
//      a_break_blocks_when_the_list_blocks_during_breaks (short and long)
//      a_paused_break_keeps_blocking_when_the_list_blocks_during_breaks
//      a_break_removes_the_rules_when_the_list_does_not_block_during_breaks
//        (short and long)
//      idle_applies_no_rule
//      the_end_of_the_session_removes_the_rules
//      blocking_returns_when_the_next_focus_starts
//  - AC-4 the active blocklist is the one the state names, read with
//    `get_blocklist {id}`, read again on `blocklist_changed` for that id and
//    whenever the id changes; `state_changed` drives updates
//      reads_the_blocklist_the_state_names
//      reads_the_blocklist_again_when_the_service_says_it_changed
//      ignores_a_change_to_another_blocklist
//      switches_to_the_blocklist_a_new_state_names
//      an_answer_for_a_list_that_is_no_longer_active_is_not_applied

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  NOW,
  blocklist,
  expectBlocked,
  expectNoRules,
  expectNotBlocked,
  idleState,
  launchBlocking,
  launchWorker,
  sessionState,
  settle,
} from "./support/t4-2-worker";

const WORK = blocklist("work", ["reddit.com"]);
const WORK_IN_BREAKS = blocklist("work", ["reddit.com"], {
  block_during_breaks: true,
});
const PLAY = blocklist("play", ["youtube.com"]);

const BREAKS = ["short_break", "long_break"] as const;

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("which phases block", () => {
  it("focus_applies_the_active_blocklist", async () => {
    await launchBlocking(chrome, WORK);

    expectBlocked(chrome, "https://reddit.com/");
  });

  it("a_paused_focus_keeps_blocking", async () => {
    // Only a session without the strict lock can be paused (T-1.6).
    await launchBlocking(
      chrome,
      WORK,
      sessionState({ paused: true, lock: { kind: "none" } }),
    );

    expectBlocked(chrome, "https://reddit.com/");
  });

  it.each(BREAKS)(
    "a_break_blocks_when_the_list_blocks_during_breaks (%s)",
    async (phase) => {
      await launchBlocking(chrome, WORK_IN_BREAKS, sessionState({ phase }));

      expectBlocked(chrome, "https://reddit.com/");
    },
  );

  it("a_paused_break_keeps_blocking_when_the_list_blocks_during_breaks", async () => {
    await launchBlocking(
      chrome,
      WORK_IN_BREAKS,
      sessionState({
        phase: "short_break",
        paused: true,
        lock: { kind: "none" },
      }),
    );

    expectBlocked(chrome, "https://reddit.com/");
  });

  it.each(BREAKS)(
    "a_break_removes_the_rules_when_the_list_does_not_block_during_breaks (%s)",
    async (phase) => {
      await launchBlocking(chrome, WORK);
      expectBlocked(chrome, "https://reddit.com/");

      chrome.host.setState(sessionState({ phase, remaining_ms: 300_000 }));
      await settle();

      expectNoRules(chrome);
      expectNotBlocked(chrome, "https://reddit.com/");
    },
  );

  it("idle_applies_no_rule", async () => {
    chrome.host.state = idleState();
    chrome.host.serve(WORK);

    await launchWorker(chrome);

    expectNoRules(chrome);
  });

  it("the_end_of_the_session_removes_the_rules", async () => {
    await launchBlocking(chrome, WORK);

    chrome.host.setState(idleState());
    await settle();

    expectNoRules(chrome);
  });

  it("blocking_returns_when_the_next_focus_starts", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.setState(sessionState({ phase: "short_break" }));
    await settle();
    expectNoRules(chrome);

    chrome.host.setState(sessionState({ phase: "focus", cycle: 3 }));
    await settle();

    expectBlocked(chrome, "https://reddit.com/");
  });
});

describe("the active blocklist", () => {
  it("reads_the_blocklist_the_state_names", async () => {
    const deep = blocklist("deep-work-2", ["news.example"]);

    await launchBlocking(chrome, deep);

    expect(chrome.host.port.last("get_blocklist").payload.id).toBe(
      "deep-work-2",
    );
    expectBlocked(chrome, "https://news.example/");
  });

  it("reads_the_blocklist_again_when_the_service_says_it_changed", async () => {
    await launchBlocking(chrome, WORK);

    chrome.host.changeBlocklist(blocklist("work", ["youtube.com"]));
    await settle();

    expectBlocked(chrome, "https://youtube.com/");
    expectNotBlocked(chrome, "https://reddit.com/");
  });

  it("ignores_a_change_to_another_blocklist", async () => {
    await launchBlocking(chrome, WORK);

    chrome.host.changeBlocklist(PLAY);
    await settle();

    expectBlocked(chrome, "https://reddit.com/");
    expectNotBlocked(chrome, "https://youtube.com/");
  });

  it("switches_to_the_blocklist_a_new_state_names", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.serve(PLAY);

    chrome.host.setState(sessionState({ blocklist_id: "play" }));
    await settle();

    expect(chrome.host.port.last("get_blocklist").payload.id).toBe("play");
    expectBlocked(chrome, "https://youtube.com/");
    expectNotBlocked(chrome, "https://reddit.com/");
  });

  it("an_answer_for_a_list_that_is_no_longer_active_is_not_applied", async () => {
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.ignoreBlocklist("work");
    await launchWorker(chrome);
    const late = chrome.host.port.last("get_blocklist");
    expect(late.payload.id).toBe("work");

    chrome.host.serve(PLAY);
    chrome.host.setState(sessionState({ blocklist_id: "play" }));
    await settle();
    expectBlocked(chrome, "https://youtube.com/");

    // The answer for `work` arrives after the session moved to `play`.
    chrome.host.port.respond(late, { type: "blocklist", blocklist: WORK });
    await settle();

    expectBlocked(chrome, "https://youtube.com/");
    expectNotBlocked(chrome, "https://reddit.com/");
  });
});
