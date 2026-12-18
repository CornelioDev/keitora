// SPDX-License-Identifier: MIT OR Apache-2.0

// The worker's own choices beyond T-4.2's acceptance tests, run against the
// same stand-in for `chrome` (tests/acceptance/support/t4-2-worker.ts).

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  NOW,
  blocklist,
  elapse,
  expectBlocked,
  expectNotBlocked,
  launchWorker,
  sessionState,
} from "../../tests/acceptance/support/t4-2-worker";

import { FIRST_LIST_RETRY_MS } from "./worker";

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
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
