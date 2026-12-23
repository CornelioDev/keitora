// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.6, the service worker's side of the extension ⇄
// service heartbeat (docs/roadmap.md): "a supported browser without an active
// extension during a session, or one whose site access the user has withheld
// (#241), is treated as a blocked app". The service decides that from the
// worker's reports; what it does with them is tested in
// crates/keitora-service/tests/acceptance_t4_6.rs. Test depth: critical
// (native messaging, and what keeps the browser from being a way around the
// session).
//
// The design, as the orchestrator set it for this task:
//
//   D6 The worker asks `chrome.permissions.contains({ origins: ["http://*/*",
//      "https://*/*"] })` and sends `report_extension { site_access }` with
//      the answer: when it connects, on `permissions.onAdded` and `onRemoved`,
//      and every 30 s (a timer; no new permission, no `alarms`). Every 30 s
//      it also sends `get_state` again (#243), and it ignores a `get_state`
//      answer when a `state_changed` arrived after that request was sent.
//   D7 (#252) The block page's contract (t4-4-block-page.ts) gains, when
//      `state` is `null`, `reason`: `"idle"` when the service says no session
//      is running, `"unreachable"` when the worker has no state from the
//      service (the host is missing, or the state could not be read). A
//      state carries `paused`.
//
// This file covers:
//
//  - H1 the report, on connecting: `{ type: "report_extension", site_access }`
//    and nothing else, from a check of exactly the manifest's host access
//      reports_site_access_when_it_connects
//      reports_withheld_site_access_when_it_connects
//      access_to_https_alone_counts_as_withheld
//      reports_again_on_every_reconnection
//  - H2 the report, when the user changes the extension's site access (#241):
//    at once, with what the browser grants then
//      reports_at_once_when_site_access_is_withheld_or_given_back
//      reports_what_the_browser_grants_not_what_an_event_names
//  - H3 every 30 s, a report and a read of the state
//      reports_and_reads_the_state_again_every_30_seconds
//  - H4 a failing permission check never reports access, and breaks nothing
//      a_failing_permission_check_never_reports_access (reject, throw)
//  - H5 (#243) a state that could not be read is read again within 30 s
//      a_state_that_could_not_be_read_is_read_again_within_30_seconds
//        (an error, an invalid answer, no answer)
//  - H6 a `get_state` answer older than a `state_changed` is ignored
//      a_state_answer_older_than_a_state_change_is_ignored (at connecting,
//        on the periodic read)
//  - H7 (#252) what the block page is told when nothing is shown, and
//    whether the session is paused
//      tells_the_page_no_session_is_running
//      tells_the_page_the_service_cannot_be_reached (host missing, state
//        error)
//      tells_the_page_whether_the_session_is_paused
//
// The page's side of H7 is in t4-6-block-page.spec.ts.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  BLOCK_STATE,
  parseState,
  type BlockState,
} from "../../src/block-page/block-state";
import {
  ChromeWorkerFake,
  NOW,
  SITE_ORIGINS,
  blockPageSender,
  blocklist,
  elapse,
  expectBlocked,
  expectNotBlocked,
  idleState,
  launchBlocking,
  launchWorker,
  sessionState,
  settle,
  watchForEscapes,
} from "./support/t4-2-worker";

const WORK = blocklist("work", ["reddit.com"]);

/** The period of the heartbeat and of the state's re-read. */
const PERIOD_MS = 30_000;

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
});

afterEach(() => {
  vi.useRealTimers();
});

/** The `site_access` of every report on the latest port, in order. */
function reports(): unknown[] {
  return chrome.host.port
    .requests("report_extension")
    .map((request) => request.payload.site_access);
}

/** The `site_access` of the last report on the latest port. */
function lastReport(): unknown {
  return chrome.host.port.last("report_extension").payload.site_access;
}

/** Checks that every permission query asked about exactly the site access. */
function expectQueriesOfSiteAccess(): void {
  expect(chrome.permissionQueries.length).toBeGreaterThan(0);
  for (const query of chrome.permissionQueries) {
    const { origins, permissions } = query as {
      origins?: unknown[];
      permissions?: unknown[];
    };
    expect(
      [...(origins ?? [])].sort(),
      `the worker asks about the manifest's host access: ${JSON.stringify(query)}`,
    ).toEqual([...SITE_ORIGINS].sort());
    expect(permissions ?? []).toEqual([]);
  }
}

/** What the worker answers the block page's read. */
async function blockPageMessage(): Promise<Record<string, unknown>> {
  const answer = await chrome.ask({ type: BLOCK_STATE }, blockPageSender());
  expect(answer.answered, "the worker answers the block page").toBe(true);
  expect(answer.response).toMatchObject({ type: BLOCK_STATE });
  return answer.response as Record<string, unknown>;
}

describe("the report on connecting (H1)", () => {
  it("reports_site_access_when_it_connects", async () => {
    await launchWorker(chrome);

    const sent = chrome.host.port.requests("report_extension");
    expect(sent, "one report as it connects").toHaveLength(1);
    expect(sent[0]).toMatchObject({ v: 1, kind: "request" });
    // Nothing but site_access: the service tells the browser on its own.
    expect(sent[0]?.payload).toEqual({
      type: "report_extension",
      site_access: true,
    });
    expectQueriesOfSiteAccess();
  });

  it("reports_withheld_site_access_when_it_connects", async () => {
    chrome.granted.clear();

    await launchWorker(chrome);

    expect(reports()).toEqual([false]);
    expectQueriesOfSiteAccess();
  });

  it("access_to_https_alone_counts_as_withheld", async () => {
    chrome.granted.delete("http://*/*");

    await launchWorker(chrome);

    expect(reports()).toEqual([false]);
  });

  it("reports_again_on_every_reconnection", async () => {
    await launchWorker(chrome);
    chrome.withholdSiteAccess();
    await settle();

    chrome.host.port.drop();
    await elapse(500);

    expect(chrome.host.ports).toHaveLength(2);
    expect(reports(), "the new port gets a report at once").toEqual([false]);
  });
});

describe("the report when site access changes (H2, #241)", () => {
  it("reports_at_once_when_site_access_is_withheld_or_given_back", async () => {
    await launchWorker(chrome);
    expect(reports()).toEqual([true]);

    chrome.withholdSiteAccess();
    await settle();
    expect(reports(), "withheld: reported without waiting").toEqual([
      true,
      false,
    ]);

    chrome.grantSiteAccess();
    await settle();
    expect(reports(), "given back: reported without waiting").toEqual([
      true,
      false,
      true,
    ]);
    expectQueriesOfSiteAccess();
  });

  it("reports_what_the_browser_grants_not_what_an_event_names", async () => {
    await launchWorker(chrome);
    chrome.withholdSiteAccess();
    await settle();

    // The user gives back https only: an onAdded fires, but the extension
    // still can't redirect http pages.
    chrome.grantSiteAccess(["https://*/*"]);
    await settle();

    expect(lastReport()).toBe(false);
  });
});

describe("the periodic report and read (H3, #243)", () => {
  it("reports_and_reads_the_state_again_every_30_seconds", async () => {
    await launchWorker(chrome);
    const port = chrome.host.port;
    const count = (type: string): number => port.requests(type).length;
    expect([count("report_extension"), count("get_state")]).toEqual([1, 1]);

    await elapse(PERIOD_MS - 1_000);
    expect(
      [count("report_extension"), count("get_state")],
      "nothing more before 30 s",
    ).toEqual([1, 1]);

    await elapse(1_000);
    expect([count("report_extension"), count("get_state")]).toEqual([2, 2]);

    await elapse(2 * PERIOD_MS);
    expect([count("report_extension"), count("get_state")]).toEqual([4, 4]);
    expect(chrome.host.ports, "all on the one open port").toHaveLength(1);
    expect(reports().every((value) => value === true)).toBe(true);
  });
});

describe("a permission check that fails (H4)", () => {
  it.each(["reject", "throw"] as const)(
    "a_failing_permission_check_never_reports_access (%s)",
    async (failure) => {
      const escapes = watchForEscapes();
      chrome.permissionFailure = failure;

      await launchBlocking(chrome, WORK);
      chrome.withholdSiteAccess();
      chrome.grantSiteAccess();
      await settle();
      await elapse(PERIOD_MS);

      expect(
        reports().filter((value) => value !== false),
        "the worker can't tell, so it never says it has access",
      ).toEqual([]);
      // The worker goes on enforcing.
      expectBlocked(chrome, "https://reddit.com/");
      expect(await escapes.stop()).toEqual([]);
    },
  );
});

describe("reading the state again (H5, #243)", () => {
  it.each([
    [
      "an error",
      {
        kind: "payload",
        payload: { type: "error", error: { code: "internal" } },
      },
    ],
    [
      "an invalid answer",
      { kind: "payload", payload: { type: "state", state: { phase: "x" } } },
    ],
    ["no answer", { kind: "silent" }],
  ] as const)(
    "a_state_that_could_not_be_read_is_read_again_within_30_seconds (%s)",
    async (_label, reply) => {
      chrome.host.state = sessionState({ blocklist_id: "work" });
      chrome.host.serve(WORK);
      chrome.host.stateReply = reply;

      await launchWorker(chrome);
      expectNotBlocked(chrome, "https://reddit.com/");

      // The service's engine comes up; it publishes no state_changed.
      chrome.host.stateReply = { kind: "state" };
      await elapse(PERIOD_MS);

      expectBlocked(chrome, "https://reddit.com/");
    },
  );
});

describe("a state answer older than a state change (H6)", () => {
  it("a_state_answer_older_than_a_state_change_is_ignored (at connecting)", async () => {
    chrome.host.serve(WORK);
    chrome.host.stateReply = { kind: "silent" };
    await launchWorker(chrome);
    const read = chrome.host.port.last("get_state");

    // The session starts while the read is on its way...
    chrome.host.setState(sessionState({ blocklist_id: "work" }));
    await settle();
    expectBlocked(chrome, "https://reddit.com/");

    // ...and the read's answer, from before it, arrives late.
    chrome.host.port.respond(read, { type: "state", state: idleState() });
    await settle();

    expectBlocked(chrome, "https://reddit.com/");
  });

  it("a_state_answer_older_than_a_state_change_is_ignored (on the periodic read)", async () => {
    await launchBlocking(chrome, WORK);
    chrome.host.stateReply = { kind: "silent" };
    await elapse(PERIOD_MS);
    const reads = chrome.host.port.requests("get_state");
    expect(reads.length, "the periodic read was sent").toBe(2);
    const read = reads[1];

    // The session ends while the read is on its way...
    chrome.host.setState(idleState());
    await settle();
    expectNotBlocked(chrome, "https://reddit.com/");

    // ...and the read's answer, from before it, arrives late.
    if (read !== undefined) {
      chrome.host.port.respond(read, {
        type: "state",
        state: sessionState({ blocklist_id: "work" }),
      });
    }
    await settle();

    expectNotBlocked(chrome, "https://reddit.com/");
  });
});

describe("what the block page is told (H7, #252)", () => {
  it("tells_the_page_no_session_is_running", async () => {
    chrome.host.state = idleState();

    await launchWorker(chrome);

    const message = await blockPageMessage();
    expect(message.state).toBe(null);
    expect(message.reason).toBe("idle");
  });

  it("tells_the_page_the_service_cannot_be_reached (the host is missing)", async () => {
    chrome.host.failConnections = Number.POSITIVE_INFINITY;

    await launchWorker(chrome);
    await elapse(1_000);

    const message = await blockPageMessage();
    expect(message.state).toBe(null);
    expect(message.reason).toBe("unreachable");
  });

  it("tells_the_page_the_service_cannot_be_reached (the state can't be read)", async () => {
    chrome.host.stateReply = {
      kind: "payload",
      payload: { type: "error", error: { code: "internal" } },
    };

    await launchWorker(chrome);

    const message = await blockPageMessage();
    expect(message.state).toBe(null);
    expect(message.reason).toBe("unreachable");
  });

  it("tells_the_page_whether_the_session_is_paused", async () => {
    const relaxed = { lock: { kind: "none" } };
    await launchBlocking(
      chrome,
      WORK,
      sessionState({ ...relaxed, paused: false }),
    );
    const running = parseState((await blockPageMessage()).state);
    expect(running, "the page accepts the state").not.toBe(null);
    expect((running as BlockState & { paused?: unknown }).paused).toBe(false);

    chrome.host.setState(sessionState({ ...relaxed, paused: true }));
    await settle();

    const paused = parseState((await blockPageMessage()).state);
    expect(paused, "the page accepts the state").not.toBe(null);
    expect((paused as BlockState & { paused?: unknown }).paused).toBe(true);
    const pushed = chrome.pushes.at(-1) as { state?: unknown } | undefined;
    expect(
      (parseState(pushed?.state) as (BlockState & { paused?: unknown }) | null)
        ?.paused,
      "the open pages are told at once",
    ).toBe(true);
  });
});
