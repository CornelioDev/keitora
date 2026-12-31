// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.16, "Timer in the extension" (docs/roadmap.md), the
// service worker's side. Test depth: standard. The popup is in
// t6-16-popup.spec.ts, the manifest and the build in t6-16-packaging.spec.ts.
//
//  - AC-1 the icon shows the minutes left while a session runs, and nothing
//    when there is none or Keitora can't be reached
//      shows_the_minutes_left_rounded_up_as_time_passes
//      a_paused_session_keeps_its_number
//      clears_the_badge_when_the_session_ends
//      clears_the_badge_while_keitora_cannot_be_reached
//      clears_a_badge_left_by_an_earlier_worker
//      a_badge_that_cannot_be_set_does_not_stop_blocking
//  - AC-2 what the worker tells the popup, which only reads
//      tells_the_popup_the_session
//      says_connecting_only_until_it_knows
//      says_unreachable_until_a_state_arrives_again
//      tries_to_connect_at_once_when_the_popup_asks
//      answers_only_the_extensions_own_pages
//      asks_the_host_nothing_new_for_the_popup

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  EXTENSION_ID,
  NOW,
  PRESET,
  type Sender,
  blocklist,
  elapse,
  expectBlocked,
  idleState,
  launchBlocking,
  launchWorker,
  sessionState,
  settle,
} from "./support/t4-2-worker";

const SESSION = "keitora:session";
const WORK = blocklist("work", ["reddit.com"]);
const POPUP: Sender = {
  id: EXTENSION_ID,
  url: `chrome-extension://${EXTENSION_ID}/popup/index.html`,
  origin: `chrome-extension://${EXTENSION_ID}`,
};

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
  chrome.host.serve(WORK);
});

afterEach(() => {
  vi.useRealTimers();
});

function focus(overrides: Parameters<typeof sessionState>[0] = {}) {
  return sessionState({ blocklist_id: "work", ...overrides });
}

async function ask(sender: Sender = POPUP): Promise<unknown> {
  return (await chrome.ask({ type: SESSION }, sender)).response;
}

async function dropHost(): Promise<void> {
  chrome.host.port.drop();
  await settle();
}

describe("the badge on the icon", () => {
  it("shows_the_minutes_left_rounded_up_as_time_passes", async () => {
    chrome.host.state = focus({ remaining_ms: 25 * 60_000 });
    await launchWorker(chrome);
    expect(chrome.badge).toBe("25");
    // No more news from the service: the worker counts on its own.
    chrome.host.stateReply = { kind: "silent" };

    await elapse(1_000);
    expect(chrome.badge).toBe("25");
    await elapse(60_000);
    expect(chrome.badge).toBe("24");
    await elapse(23 * 60_000 + 30_000);
    expect(chrome.badge).toBe("1");
  });

  it("a_paused_session_keeps_its_number", async () => {
    chrome.host.state = focus({ paused: true, remaining_ms: 90_000 });
    await launchWorker(chrome);
    chrome.host.stateReply = { kind: "silent" };

    await elapse(5 * 60_000);

    expect(chrome.badge).toBe("2");
  });

  it("clears_the_badge_when_the_session_ends", async () => {
    chrome.host.state = focus({ phase: "short_break", remaining_ms: 300_000 });
    await launchWorker(chrome);
    expect(chrome.badge).toBe("5");

    chrome.host.setState(idleState());
    await elapse(2_000);

    expect(chrome.badge).toBe("");
  });

  it("clears_the_badge_while_keitora_cannot_be_reached", async () => {
    chrome.host.state = focus();
    await launchWorker(chrome);
    expect(chrome.badge).toBe("15");

    chrome.host.failConnections = Number.POSITIVE_INFINITY;
    await dropHost();
    expect(chrome.badge).toBe("");
    await elapse(61_000);
    expect(chrome.badge).toBe("");

    chrome.host.failConnections = 0;
    await elapse(10_000);
    expect(chrome.badge).toBe("15");
  });

  it("clears_a_badge_left_by_an_earlier_worker", async () => {
    chrome.badge = "17";
    chrome.host.stateReply = { kind: "silent" };

    await launchWorker(chrome);

    expect(chrome.badge).toBe("");
  });

  it("a_badge_that_cannot_be_set_does_not_stop_blocking", async () => {
    chrome.badgeFails = true;

    await launchBlocking(chrome, WORK);
    await elapse(61_000);

    expectBlocked(chrome, "https://reddit.com/");
  });
});

describe("the popup's read", () => {
  it("tells_the_popup_the_session", async () => {
    chrome.host.state = focus();
    await launchWorker(chrome);

    const session = {
      phase: "focus",
      cycle: 2,
      cycles: PRESET.cycles,
      remainingMs: 872_000,
      asOf: NOW,
      paused: false,
    };
    await elapse(3_000);
    expect(await ask()).toEqual({ type: SESSION, status: "session", session });

    chrome.host.setState(focus({ paused: true, preset: null }));
    await settle();
    expect(await ask()).toMatchObject({
      status: "session",
      session: { paused: true, cycles: null },
    });

    chrome.host.setState(idleState());
    await settle();
    expect(await ask()).toEqual({ type: SESSION, status: "idle" });
  });

  it("says_connecting_only_until_it_knows", async () => {
    chrome.host.stateReply = { kind: "silent" };
    await launchWorker(chrome);
    expect(await ask()).toEqual({ type: SESSION, status: "connecting" });

    chrome.host.setState(idleState());
    await settle();

    expect(await ask()).toEqual({ type: SESSION, status: "idle" });
  });

  it("says_unreachable_until_a_state_arrives_again", async () => {
    // The port cannot even be opened.
    chrome.host.throwOnConnect = true;
    await launchWorker(chrome);
    expect(await ask()).toEqual({ type: SESSION, status: "unreachable" });

    // A port opens, but the service has not said anything yet.
    chrome.host.throwOnConnect = false;
    chrome.host.stateReply = { kind: "silent" };
    await elapse(10_000);
    expect(await ask()).toEqual({ type: SESSION, status: "unreachable" });

    chrome.host.setState(focus());
    await settle();
    expect(await ask()).toMatchObject({ status: "session" });

    // And the port is lost.
    chrome.host.failConnections = Number.POSITIVE_INFINITY;
    await dropHost();
    expect(await ask()).toEqual({ type: SESSION, status: "unreachable" });
    await elapse(7_000);
    expect(await ask()).toEqual({ type: SESSION, status: "unreachable" });
  });

  it("tries_to_connect_at_once_when_the_popup_asks", async () => {
    chrome.host.state = focus();
    await launchWorker(chrome);
    await dropHost();
    expect(chrome.host.openPorts).toHaveLength(0);

    await ask();

    expect(Date.now()).toBe(NOW);
    expect(chrome.host.openPorts).toHaveLength(1);
    expect(await ask()).toMatchObject({ status: "session" });
    // The retry that was waiting does not open a second port.
    await elapse(10_000);
    expect(chrome.host.openPorts).toHaveLength(1);
  });

  it("answers_only_the_extensions_own_pages", async () => {
    chrome.host.state = focus();
    await launchWorker(chrome);

    for (const sender of [
      { ...POPUP, id: "otherextensionxxxxxxxxxxxxxxxxxx" },
      { id: EXTENSION_ID, url: "https://reddit.com/", tab: { id: 3 } },
    ]) {
      const answer = await chrome.ask({ type: SESSION }, sender);
      expect(answer.answered).toBe(false);
    }
    expect((await chrome.ask({ type: SESSION }, POPUP)).answered).toBe(true);
  });

  it("asks_the_host_nothing_new_for_the_popup", async () => {
    chrome.host.state = focus();
    await launchWorker(chrome);

    await ask();
    await dropHost();
    await ask();

    const types = chrome.host.allRequests().map((one) => one.payload.type);
    for (const type of types) {
      expect([
        "subscribe",
        "get_state",
        "get_blocklist",
        "report_extension",
      ]).toContain(type);
    }
  });
});
