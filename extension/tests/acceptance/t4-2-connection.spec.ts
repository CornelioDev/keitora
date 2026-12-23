// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.2, "Extension service worker: connects to the
// host, receives the active blocklist, applies dynamic `declarativeNetRequest`
// rules (redirect to block page)" (docs/roadmap.md). Test depth: critical
// (extension permissions and native messaging, docs/workflow.md).
//
// The criteria, as the orchestrator set them for this task:
//
//   AC-1 Manifest: `permissions` exactly `declarativeNetRequestWithHostAccess`
//        and `nativeMessaging`, `host_permissions` exactly http and https, no
//        `externally_connectable`, no `key`; the CSP and the web accessible
//        resources stay (t4-2-manifest.spec.ts).
//   AC-2 Connection: `connectNative("io.github.corneliodev.keitora")`, then
//        `subscribe` and `get_state` as valid v1 envelopes with unique ids;
//        on disconnect, reconnect after 0.5 s doubling to a 5 s cap,
//        subscribing and reading the state again each time (this file).
//   AC-3 Which phases block: focus, and a break whose blocklist has
//        `block_during_breaks`; a paused session keeps blocking; idle or a
//        break without it removes the worker's rules (t4-2-blocking.spec.ts).
//   AC-4 Active blocklist: `get_blocklist {id}` for `state.blocklist_id`,
//        read again on `blocklist_changed` for that id and whenever the id
//        changes; `state_changed` drives updates (t4-2-blocking.spec.ts).
//   AC-5 Rules: one redirect per host-only site target, main_frame and
//        sub_frame, to `/block-page/index.html?url=…` naming the request's
//        host; domains cover subdomains by whole labels, `*.x` is `x`, Unicode
//        is punycode, an IP covers only itself; app targets ignored; path
//        targets and exceptions not applied yet (fail closed until T-4.3,
//        whose tests replace that part: t4-3-*.spec.ts); old rules replaced
//        in one update (t4-2-rules.spec.ts).
//   AC-6 Fail closed: a blocklist that cannot be read (error response, an
//        answer that does not validate, the host disconnecting, no answer in
//        20 s) keeps the existing rules; rules from before a restart stay
//        until a valid state says nothing blocks (t4-2-fail-closed.spec.ts).
//   AC-7 Untrusted host input: bad frames are ignored without crashing or
//        changing rules; at most 500 targets; an invalid or over-long pattern
//        is skipped while the others apply (t4-2-fail-closed.spec.ts).
//   AC-8 Block page contract `keitora:block-state` of T-4.4: answer only the
//        extension's own pages, only that read, with a validated state or
//        null; push every change; no external listener
//        (t4-2-block-state.spec.ts).
//
// This file covers AC-2:
//
//      the_shipped_service_worker_starts_the_worker
//      connects_to_the_keitora_native_host
//      subscribes_and_reads_the_state_when_it_connects
//      sends_only_valid_v1_requests_with_unique_ids (amended in T-4.6, which
//        adds the heartbeat `report_extension`)
//      opens_no_second_connection_while_the_host_stays_up
//      reconnects_half_a_second_after_the_host_goes_away
//      backs_off_doubling_up_to_five_seconds_while_the_host_is_missing
//      subscribes_and_reads_the_state_again_on_every_reconnection
//      applies_a_blocklist_change_missed_while_disconnected
//      keeps_trying_when_connecting_throws

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  HOST_NAME,
  NOW,
  blocklist,
  elapse,
  expectBlocked,
  expectNotBlocked,
  launchBlocking,
  launchWorker,
  sessionState,
  settle,
} from "./support/t4-2-worker";

const WORK = blocklist("work", ["reddit.com"]);

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("connecting to the host", () => {
  it("the_shipped_service_worker_starts_the_worker", async () => {
    vi.stubGlobal("chrome", chrome.api);
    vi.resetModules();

    await import("../../src/service-worker");
    await settle();

    expect(chrome.host.names).toEqual([HOST_NAME]);
    expect(chrome.host.port.requests("subscribe")).toHaveLength(1);
  });

  it("connects_to_the_keitora_native_host", async () => {
    await launchWorker(chrome);

    expect(chrome.host.names).toEqual(["io.github.corneliodev.keitora"]);
  });

  it("subscribes_and_reads_the_state_when_it_connects", async () => {
    await launchWorker(chrome);

    const types = chrome.host.port.requests().map((one) => one.payload.type);
    expect(types).toContain("subscribe");
    expect(types).toContain("get_state");
  });

  it("sends_only_valid_v1_requests_with_unique_ids", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.notifyBlocklistChanged("work");
    await settle();
    chrome.host.port.drop();
    await elapse(500);
    chrome.host.port.drop();
    await elapse(1_000);

    const sent = chrome.host.allSent();
    expect(chrome.host.ports.length).toBeGreaterThanOrEqual(3);
    const ids: string[] = [];
    for (const message of sent) {
      expect(message).toMatchObject({ v: 1, kind: "request" });
      const { id, payload } = message as {
        id: unknown;
        payload: { type: unknown; id?: unknown; site_access?: unknown };
      };
      expect(typeof id).toBe("string");
      // keitora-ipc: 1 to 64 ASCII letters, digits and `-`.
      expect(id).toMatch(/^[A-Za-z0-9-]{1,64}$/);
      ids.push(id as string);
      // The host forwards only these four; anything else is `not_permitted`.
      // `report_extension` is T-4.6's heartbeat (t4-6-heartbeat.spec.ts).
      expect([
        "subscribe",
        "get_state",
        "get_blocklist",
        "report_extension",
      ]).toContain(payload.type);
      if (payload.type === "get_blocklist") {
        expect(payload.id).toBe("work");
      }
      if (payload.type === "report_extension") {
        expect(typeof payload.site_access).toBe("boolean");
      }
    }
    expect(new Set(ids).size).toBe(ids.length);
    expect(chrome.host.allRequests("get_blocklist").length).toBeGreaterThan(1);
  });

  it("opens_no_second_connection_while_the_host_stays_up", async () => {
    await launchBlocking(chrome, WORK);

    await elapse(60_000);

    expect(chrome.host.ports).toHaveLength(1);
    expect(chrome.host.port.connected).toBe(true);
    expectBlocked(chrome, "https://reddit.com/");
  });
});

describe("reconnecting", () => {
  it("reconnects_half_a_second_after_the_host_goes_away", async () => {
    await launchBlocking(chrome, WORK);

    chrome.host.port.drop();
    await elapse(499);
    expect(chrome.host.ports).toHaveLength(1);

    await elapse(1);
    expect(chrome.host.ports).toHaveLength(2);
    expect(chrome.host.connectTimes[1]).toBe(NOW + 500);
  });

  it("backs_off_doubling_up_to_five_seconds_while_the_host_is_missing", async () => {
    chrome.host.failConnections = Number.POSITIVE_INFINITY;
    await launchWorker(chrome);

    await elapse(60_000);

    const times = chrome.host.connectTimes;
    const gaps = times.slice(1).map((time, at) => time - (times[at] ?? 0));
    expect(gaps.slice(0, 6)).toEqual([500, 1_000, 2_000, 4_000, 5_000, 5_000]);
    expect(gaps.length).toBeGreaterThan(6);
    for (const gap of gaps.slice(4)) {
      expect(gap).toBe(5_000);
    }
  });

  it("subscribes_and_reads_the_state_again_on_every_reconnection", async () => {
    chrome.host.failConnections = 2;
    await launchWorker(chrome);
    await elapse(500 + 1_000);
    expect(chrome.host.ports).toHaveLength(3);

    chrome.host.port.drop();
    await elapse(5_000);

    expect(chrome.host.ports.length).toBeGreaterThanOrEqual(4);
    // The two connections that reached the host.
    for (const port of chrome.host.ports.slice(2, 4)) {
      expect(port.requests("subscribe")).toHaveLength(1);
      expect(port.requests("get_state").length).toBeGreaterThanOrEqual(1);
    }
  });

  it("applies_a_blocklist_change_missed_while_disconnected", async () => {
    await launchBlocking(chrome, WORK);

    chrome.host.port.drop();
    // Edited while the worker could not hear `blocklist_changed`.
    chrome.host.serve(blocklist("work", ["youtube.com"]));
    chrome.host.state = sessionState({ blocklist_id: "work" });
    await elapse(500);

    expectBlocked(chrome, "https://youtube.com/");
    expectNotBlocked(chrome, "https://reddit.com/");
  });

  it("keeps_trying_when_connecting_throws", async () => {
    chrome.host.throwOnConnect = true;
    await launchWorker(chrome);

    chrome.host.throwOnConnect = false;
    chrome.host.state = sessionState({ blocklist_id: "work" });
    chrome.host.serve(WORK);
    await elapse(5_000);

    expect(chrome.host.ports.length).toBeGreaterThanOrEqual(1);
    expect(chrome.host.port.requests("subscribe")).toHaveLength(1);
    expectBlocked(chrome, "https://reddit.com/");
  });
});
