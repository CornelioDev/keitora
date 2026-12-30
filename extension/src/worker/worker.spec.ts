// SPDX-License-Identifier: MIT OR Apache-2.0

// The worker's own choices beyond T-4.2's acceptance tests, run against the
// same stand-in for `chrome` (tests/acceptance/support/t4-2-worker.ts).

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  EXTENSION_ID,
  NOW,
  blocklist,
  elapse,
  expectBlocked,
  expectNotBlocked,
  launchWorker,
  sessionState,
  settle,
} from "../../tests/acceptance/support/t4-2-worker";

import { FIRST_LIST_RETRY_MS } from "./worker";

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("a blocklist that cannot be read", () => {
  it("is read again, with a growing wait, until it can be", async () => {
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.replyToBlocklist("work", {
      type: "error",
      error: { code: "internal" },
    });
    await launchWorker(chrome);
    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(1);

    await elapse(FIRST_LIST_RETRY_MS);
    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(2);
    await elapse(FIRST_LIST_RETRY_MS);
    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(2);

    chrome.host.serve(blocklist("work", ["reddit.com"]));
    await elapse(FIRST_LIST_RETRY_MS);
    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(3);
    expectBlocked(chrome, "https://reddit.com/");

    await elapse(120_000);
    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(3);
  });

  it("is not read again once the session no longer uses it", async () => {
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.ignoreBlocklist("work");
    await launchWorker(chrome);

    await elapse(20_000);
    chrome.host.serve(blocklist("work", ["reddit.com"]));
    chrome.host.setState(sessionState({ phase: "idle", blocklist_id: null }));
    await elapse(120_000);

    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(1);
    expectNotBlocked(chrome, "https://reddit.com/");
  });

  it("waits for the host to come back instead of asking a closed port", async () => {
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.ignoreBlocklist("work");
    await launchWorker(chrome);
    chrome.host.failConnections = Number.POSITIVE_INFINITY;

    chrome.host.port.drop();
    await elapse(10_000);
    chrome.host.failConnections = 0;
    chrome.host.serve(blocklist("work", ["reddit.com"]));
    await elapse(5_000);

    const reads = chrome.host.allRequests("get_blocklist");
    expect(reads.length).toBe(2);
    expectBlocked(chrome, "https://reddit.com/");
  });
});

describe("the host's other events", () => {
  it("are ignored", async () => {
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.serve(blocklist("work", ["reddit.com"]));
    await launchWorker(chrome);

    chrome.host.port.emit({ type: "session_ended", outcome: "completed" });
    chrome.host.port.emit({ type: "blocklist_changed", id: 42 });
    await elapse(0);

    expect(chrome.host.port.requests("get_blocklist")).toHaveLength(1);
    expectBlocked(chrome, "https://reddit.com/");
  });
});

describe("what the block page hears when nothing blocks", () => {
  beforeEach(async () => {
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    chrome.pageOpen = true;
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.serve(blocklist("work", ["reddit.com"]));
    await launchWorker(chrome);
  });

  it("is the last message until the rules are gone", async () => {
    chrome.dnr.failUpdates = 1;
    const before = chrome.pushes.length;

    chrome.host.setState(sessionState({ phase: "idle", blocklist_id: null }));
    await elapse(0);

    expect(chrome.pushes).toHaveLength(before);
    expect(
      (await chrome.ask({ type: "keitora:block-state" })).response,
    ).toMatchObject({ state: { phase: "focus" } });
  });

  it("is nothing once a focus names a list still unread", async () => {
    chrome.dnr.failUpdates = 1;
    chrome.host.setState(sessionState({ phase: "idle", blocklist_id: null }));
    await elapse(0);

    chrome.host.ignoreBlocklist("other");
    chrome.host.setState(sessionState({ blocklist_id: "other" }));
    await elapse(10_000);

    expect(chrome.pushes.at(-1)).toMatchObject({ state: { phase: "focus" } });
  });

  it("gives no reason for a focus that names no blocklist", async () => {
    chrome.host.setState(sessionState({ blocklist_id: null }));
    await elapse(0);

    expectNotBlocked(chrome, "https://reddit.com/");
    expect(chrome.pushes.at(-1)).toEqual({
      type: "keitora:block-state",
      state: null,
    });
  });
});

describe("browser events", () => {
  it("open no second connection while one is open", async () => {
    await launchWorker(chrome);

    for (const listener of chrome.onStartup.listeners) {
      listener();
    }
    for (const listener of chrome.onInstalled.listeners) {
      listener({ reason: "update" });
    }

    expect(chrome.host.ports).toHaveLength(1);
  });
});

describe("a popup that asks every second", () => {
  async function ask(): Promise<unknown> {
    const sender = {
      id: EXTENSION_ID,
      url: `chrome-extension://${EXTENSION_ID}/popup/index.html`,
    };
    const message = { type: "keitora:session" };
    return (await chrome.ask(message, sender)).response;
  }

  it("starts one attempt per question and leaves the backoff as it was", async () => {
    chrome.host.failConnections = Number.POSITIVE_INFINITY;
    await launchWorker(chrome);
    await elapse(60_000);
    const before = chrome.host.connectTimes.length;

    for (let second = 0; second < 5; second += 1) {
      await ask();
      await elapse(1_000);
    }
    expect(chrome.host.connectTimes).toHaveLength(before + 5);

    // With the popup closed, the next retry is five seconds after the last.
    await elapse(3_999);
    expect(chrome.host.connectTimes).toHaveLength(before + 5);
    await elapse(1);
    expect(chrome.host.connectTimes).toHaveLength(before + 6);
  });

  it("opens no second port while one is open", async () => {
    chrome.host.stateReply = { kind: "silent" };
    await launchWorker(chrome);

    await ask();
    await ask();

    expect(chrome.host.connectTimes).toHaveLength(1);
  });

  it.each([
    ["an error", { type: "error", error: { code: "internal" } }],
    ["an invalid state", { type: "state", state: { phase: "nap" } }],
  ])("hears unreachable after %s, then the last state", async (_, payload) => {
    chrome.host.stateReply = { kind: "payload", payload };
    await launchWorker(chrome);
    expect(await ask()).toMatchObject({ status: "unreachable" });

    chrome.host.setState(sessionState({ blocklist_id: null }));
    await settle();
    await elapse(60_000);

    expect(await ask()).toMatchObject({ status: "session" });
  });

  it("hears unreachable once the first read has had no answer in 20 s", async () => {
    chrome.host.stateReply = { kind: "silent" };
    await launchWorker(chrome);

    await elapse(19_999);
    expect(await ask()).toMatchObject({ status: "connecting" });
    await elapse(1);
    expect(await ask()).toMatchObject({ status: "unreachable" });
  });
});
