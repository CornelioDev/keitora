// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.2: the worker fails closed, and it trusts the host
// no more than the service trusts the extension. Carried over from the T-4.1
// review: a 500-target blocklist can exceed the browser's 1 MiB limit and
// come back from the host as `frame_too_large`, and a service frame over
// 8 MiB is dropped by the host without a word, hence the 20 s timeout. The
// criteria are listed in t4-2-connection.spec.ts.
//
//  - AC-6 a blocklist that cannot be read keeps the rules in place
//      an_error_answer_keeps_the_rules (frame_too_large, not_found, internal,
//        not_permitted)
//      a_new_list_that_cannot_be_read_keeps_the_previous_rules
//      an_answer_that_does_not_validate_keeps_the_rules (six answers)
//      the_host_leaving_before_it_answers_keeps_the_rules
//      keeps_blocking_while_the_host_is_unreachable
//      an_answer_within_20_seconds_is_applied
//      no_answer_within_20_seconds_keeps_the_rules_and_a_late_one_changes_nothing
//  - AC-6 rules left by a previous run stay until a valid state says nothing
//    blocks
//      keeps_them_while_the_host_is_missing
//      keeps_them_while_the_state_goes_unanswered
//      keeps_them_when_the_first_state_is_an_error
//      keeps_them_when_the_first_state_does_not_validate
//      keeps_them_when_the_first_blocklist_cannot_be_read
//      removes_them_once_a_valid_state_says_nothing_blocks (idle, break)
//  - AC-7 frames from the host are untrusted
//      ignores_a_malformed_frame (eleven frames)
//      ignores_a_response_to_a_request_it_never_sent
//      ignores_a_second_answer_to_the_same_request
//      ignores_a_state_with_invalid_fields (nine states)
//      skips_an_invalid_pattern_and_applies_the_others (thirteen patterns)
//      skips_a_pattern_longer_than_512_bytes
//    (a blocklist over 500 targets is one of the answers that do not validate)

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  NOW,
  blocklist,
  elapse,
  expectBlocked,
  expectNoRules,
  expectNotBlocked,
  idleState,
  launchBlocking,
  launchWorker,
  persistedRule,
  sessionState,
  settle,
  type ServiceState,
} from "./support/t4-2-worker";

const WORK = blocklist("work", ["reddit.com"]);
/** What the worker would apply if it believed a bad answer. */
const OTHER = blocklist("work", ["youtube.com"]);

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

/** Checks that the rules of `WORK` are still what the browser applies. */
function expectWorkStillBlocked(): void {
  expectBlocked(chrome, "https://reddit.com/");
  expectNotBlocked(chrome, "https://youtube.com/");
}

describe("a blocklist that cannot be read", () => {
  it.each([
    { code: "frame_too_large", max: 1_048_576 },
    { code: "not_found" },
    { code: "internal" },
    { code: "not_permitted" },
  ])("an_error_answer_keeps_the_rules ($code)", async (error) => {
    await launchBlocking(chrome, WORK);
    chrome.host.replyToBlocklist("work", { type: "error", error });

    chrome.host.notifyBlocklistChanged("work");
    await settle();

    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(2);
    expectWorkStillBlocked();
  });

  it("a_new_list_that_cannot_be_read_keeps_the_previous_rules", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.replyToBlocklist("big", {
      type: "error",
      error: { code: "frame_too_large", max: 1_048_576 },
    });

    chrome.host.setState(sessionState({ blocklist_id: "big" }));
    await settle();

    expect(chrome.host.port.last("get_blocklist").payload.id).toBe("big");
    expectWorkStillBlocked();
  });

  const tooMany = blocklist(
    "work",
    Array.from({ length: 501 }, (_, at) => `site-${at}.example`),
  );
  it.each([
    ["no blocklist", { type: "blocklist" }],
    ["a null blocklist", { type: "blocklist", blocklist: null }],
    [
      "targets that are not a list",
      { type: "blocklist", blocklist: { ...OTHER, targets: "youtube.com" } },
    ],
    [
      "a block_during_breaks that is not a boolean",
      { type: "blocklist", blocklist: { ...OTHER, block_during_breaks: "no" } },
    ],
    ["more than 500 targets", { type: "blocklist", blocklist: tooMany }],
    ["the answer to another request", { type: "state", state: idleState() }],
  ])(
    "an_answer_that_does_not_validate_keeps_the_rules (%s)",
    async (_label, payload) => {
      await launchBlocking(chrome, WORK);
      chrome.host.replyToBlocklist("work", payload);

      chrome.host.notifyBlocklistChanged("work");
      await settle();

      expect(chrome.host.port.requests("get_blocklist")).toHaveLength(2);
      expectWorkStillBlocked();
      expectNotBlocked(chrome, "https://site-0.example/");
    },
  );

  it("the_host_leaving_before_it_answers_keeps_the_rules", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.ignoreBlocklist("work");
    chrome.host.notifyBlocklistChanged("work");
    await settle();

    chrome.host.port.drop();
    await settle();

    expectWorkStillBlocked();
  });

  it("keeps_blocking_while_the_host_is_unreachable", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.failConnections = Number.POSITIVE_INFINITY;

    chrome.host.port.drop();
    await elapse(60_000);

    expect(chrome.host.ports.length).toBeGreaterThan(2);
    expectWorkStillBlocked();
  });

  it("an_answer_within_20_seconds_is_applied", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.ignoreBlocklist("work");
    chrome.host.notifyBlocklistChanged("work");
    await settle();
    const request = chrome.host.port.last("get_blocklist");

    await elapse(19_000);
    chrome.host.port.respond(request, { type: "blocklist", blocklist: OTHER });
    await settle();

    expectBlocked(chrome, "https://youtube.com/");
    expectNotBlocked(chrome, "https://reddit.com/");
  });

  it("no_answer_within_20_seconds_keeps_the_rules_and_a_late_one_changes_nothing", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.ignoreBlocklist("work");
    chrome.host.notifyBlocklistChanged("work");
    await settle();
    const request = chrome.host.port.last("get_blocklist");

    await elapse(20_001);
    expectWorkStillBlocked();

    // A frame the host dropped never comes; one that comes this late is
    // stale, and the worker has given up on it.
    chrome.host.port.respond(request, { type: "blocklist", blocklist: OTHER });
    await settle();

    expectWorkStillBlocked();
  });
});

describe("rules left by a previous run", () => {
  beforeEach(() => {
    chrome.dnr.preload([persistedRule(3, "persisted.example")]);
  });

  it("keeps_them_while_the_host_is_missing", async () => {
    chrome.host.failConnections = Number.POSITIVE_INFINITY;

    await launchWorker(chrome);
    await elapse(60_000);

    expectBlocked(chrome, "https://persisted.example/");
  });

  it("keeps_them_while_the_state_goes_unanswered", async () => {
    chrome.host.stateReply = { kind: "silent" };

    await launchWorker(chrome);
    await elapse(60_000);

    expectBlocked(chrome, "https://persisted.example/");
  });

  it("keeps_them_when_the_first_state_is_an_error", async () => {
    chrome.host.stateReply = {
      kind: "payload",
      payload: { type: "error", error: { code: "internal" } },
    };

    await launchWorker(chrome);

    expectBlocked(chrome, "https://persisted.example/");
  });

  it("keeps_them_when_the_first_state_does_not_validate", async () => {
    chrome.host.stateReply = {
      kind: "payload",
      payload: { type: "state", state: { phase: "idle" } },
    };

    await launchWorker(chrome);

    expectBlocked(chrome, "https://persisted.example/");
  });

  it("keeps_them_when_the_first_blocklist_cannot_be_read", async () => {
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.replyToBlocklist("work", {
      type: "error",
      error: { code: "internal" },
    });

    await launchWorker(chrome);

    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(1);
    expectBlocked(chrome, "https://persisted.example/");
  });

  it.each([
    ["idle", idleState()],
    ["a break that does not block", sessionState({ phase: "short_break" })],
  ])(
    "removes_them_once_a_valid_state_says_nothing_blocks (%s)",
    async (_label, state) => {
      chrome.host.state = state;
      chrome.host.serve(WORK);

      await launchWorker(chrome);

      expectNoRules(chrome);
    },
  );
});

describe("frames from the host", () => {
  const idleEvent = { type: "state_changed", state: idleState() };

  it.each([
    ["null", null],
    ["a string", "state_changed"],
    ["a number", 42],
    ["a list", [{ v: 1, id: "e-9", kind: "event", payload: idleEvent }]],
    ["an empty object", {}],
    [
      "protocol version 2",
      { v: 2, id: "e-9", kind: "event", payload: idleEvent },
    ],
    [
      "a version written as text",
      { v: "1", id: "e-9", kind: "event", payload: idleEvent },
    ],
    [
      "an unknown kind",
      { v: 1, id: "e-9", kind: "command", payload: idleEvent },
    ],
    [
      "an unknown event",
      { v: 1, id: "e-9", kind: "event", payload: { type: "unblock_all" } },
    ],
    ["an event with no payload", { v: 1, id: "e-9", kind: "event" }],
    [
      "a payload that is text",
      { v: 1, id: "e-9", kind: "event", payload: "state_changed" },
    ],
  ])("ignores_a_malformed_frame (%s)", async (_label, frame) => {
    await launchBlocking(chrome, WORK);

    chrome.host.port.deliver(frame);
    await settle();
    expectWorkStillBlocked();

    // The worker is still listening.
    chrome.host.setState(idleState());
    await settle();
    expectNoRules(chrome);
  });

  it("ignores_a_response_to_a_request_it_never_sent", async () => {
    await launchBlocking(chrome, WORK);

    chrome.host.port.respond("forged-1", { type: "state", state: idleState() });
    chrome.host.port.respond("forged-2", {
      type: "blocklist",
      blocklist: OTHER,
    });
    await settle();

    expectWorkStillBlocked();
  });

  it("ignores_a_second_answer_to_the_same_request", async () => {
    await launchBlocking(chrome, WORK);
    const answered = chrome.host.port.last("get_blocklist");

    chrome.host.port.respond(answered, { type: "blocklist", blocklist: OTHER });
    await settle();

    expectWorkStillBlocked();
  });

  function without(state: ServiceState, field: keyof ServiceState): unknown {
    const copy: Partial<ServiceState> = { ...state };
    Reflect.deleteProperty(copy, field);
    return copy;
  }

  it.each([
    ["an unknown phase", { ...sessionState(), phase: "holiday" }],
    ["no phase", without(sessionState(), "phase")],
    [
      "a remaining time written as text",
      { ...sessionState(), remaining_ms: "872000" },
    ],
    ["a negative remaining time", { ...sessionState(), remaining_ms: -1 }],
    [
      "a paused flag that is not a boolean",
      { ...sessionState(), paused: "no" },
    ],
    [
      "a blocklist id that is a number",
      { ...sessionState(), blocklist_id: 42 },
    ],
    [
      "an idle state with a cycle written as text",
      { ...idleState(), cycle: "0" },
    ],
    ["an idle state with no paused flag", without(idleState(), "paused")],
    ["no state at all", null],
  ])("ignores_a_state_with_invalid_fields (%s)", async (_label, state) => {
    await launchBlocking(chrome, WORK);

    chrome.host.port.emit({ type: "state_changed", state });
    await settle();

    expectWorkStillBlocked();
  });
});

describe("patterns", () => {
  it.each([
    "",
    "*",
    "*.",
    ".",
    "https://evil.example",
    "evil.example:8080",
    "user@evil.example",
    ".evil.example",
    "evil..example",
    "ev il.example",
    "evil.example?x=1",
    "*.*.evil.example",
    "evil.*.example",
  ])(
    "skips_an_invalid_pattern_and_applies_the_others (%j)",
    async (pattern) => {
      await launchBlocking(chrome, blocklist("work", [pattern, "reddit.com"]));

      expectBlocked(chrome, "https://reddit.com/");
      expectNotBlocked(chrome, "https://evil.example/");
      expectNotBlocked(chrome, "https://unrelated.example/");
    },
  );

  it("skips_a_pattern_longer_than_512_bytes", async () => {
    // Labels of at most 63 bytes, so the URL parser accepts the host.
    const long = `${"b".repeat(17)}.${Array.from({ length: 8 }, () => "a".repeat(60)).join(".")}.example`;
    expect(new TextEncoder().encode(long).length).toBe(513);

    await launchBlocking(chrome, blocklist("work", [long, "reddit.com"]));

    expectBlocked(chrome, "https://reddit.com/");
    expectNotBlocked(chrome, `https://${long}/`);
  });
});
