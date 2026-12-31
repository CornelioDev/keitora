// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.17, "Add the current site to a blocklist from the
// extension's popup" (docs/roadmap.md), the service worker's side. Test depth:
// critical. The popup is in t6-17-popup.spec.ts; the host's and the service's
// sides are in crates/keitora-nmh/tests/acceptance_t6_17.rs and
// crates/keitora-service/tests/acceptance_t6_17.rs.
//
// The contract, over `chrome.runtime.sendMessage`; the worker may answer
// later, and only answers the popup (path exactly `popup/index.html`):
//
//   { type: "keitora:blocklists" }
//     -> { type, lists: [{ id, name }] | null }
//   { type: "keitora:check-site", blocklistId, site } -> { type, result }
//   { type: "keitora:add-site", blocklistId, site }   -> { type, result }
//
//  - AC-1 the user chooses the blocklist
//      lists_every_page_of_blocklists_with_only_their_id_and_name
//      ends_a_paging_that_does_not_advance
//      gives_no_lists_when_they_cannot_be_read
//  - AC-2 whether the site can be added, or why not
//      judges_a_site_as_the_service_does (the service's own cases)
//      says_that_a_blocklist_is_full_only_when_nothing_else_stops_it
//      reads_the_blocklist_once_and_nothing_else_to_check
//      says_why_it_cannot_check
//      says_strict_without_asking_in_every_phase_of_a_strict_session
//      a_session_that_is_not_strict_lets_the_site_be_added
//  - AC-3 it can only add a site, and the service decides
//      sends_one_add_site_and_tells_what_the_service_answered
//      leaves_the_decision_to_the_service
//      never_adds_later_what_it_could_not_send
//      refuses_a_malformed_message_without_asking_the_host
//      answers_only_the_popup
//      blocks_an_added_site_in_a_running_session

import { readFileSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeWorkerFake,
  EXTENSION_ID,
  NOW,
  type Sender,
  type SentRequest,
  type ServiceTarget,
  appTarget,
  blockPageSender,
  blocklist,
  elapse,
  expectBlocked,
  expectNotBlocked,
  idleState,
  launchWorker,
  sessionState,
} from "./support/t4-2-worker";

const LISTS = "keitora:blocklists";
const CHECK = "keitora:check-site";
const ADD = "keitora:add-site";

/** Longer than the worker waits for an answer from the host. */
const PATIENCE_MS = 25_000;

const ORIGIN = `chrome-extension://${EXTENSION_ID}`;
const POPUP: Sender = {
  id: EXTENSION_ID,
  url: `${ORIGIN}/popup/index.html`,
  origin: ORIGIN,
};

/** The cases keitora-service's tests read too. */
const { cases } = JSON.parse(
  readFileSync(
    new URL(
      "../../../crates/keitora-service/tests/acceptance_fixtures/add_site.json",
      import.meta.url,
    ),
    "utf-8",
  ),
) as {
  cases: {
    name: string;
    targets: string[];
    exceptions: string[];
    site: string;
    result: string;
  }[];
};

let chrome: ChromeWorkerFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeWorkerFake();
  chrome.host.state = idleState();
  chrome.host.serve(blocklist("work", ["reddit.com"]));
  chrome.host.answers.set("add_site", () => added(false));
});

afterEach(() => {
  vi.useRealTimers();
});

function added(alreadyBlocked: boolean): unknown {
  return { type: "site_added", already_blocked: alreadyBlocked };
}

function failure(code: string, fields: Record<string, unknown> = {}): unknown {
  return { type: "error", error: { code, ...fields } };
}

/** The requests that only the popup causes, as they reached the host. */
function popupRequests(): SentRequest["payload"][] {
  return chrome.host
    .allRequests()
    .map((request) => request.payload)
    .filter(
      ({ type }) =>
        !["subscribe", "get_state", "report_extension"].includes(type),
    );
}

async function tell(message: unknown, waitMs = 0): Promise<unknown> {
  const answer = await chrome.ask(message, POPUP, waitMs);
  expect(answer.answered, JSON.stringify(message)).toBe(true);
  return answer.response;
}

/** The `result` of a check or an addition, whose answer has nothing else. */
async function resultOf(
  type: string,
  site: unknown = "news.example",
  blocklistId: unknown = "work",
  waitMs = 0,
): Promise<unknown> {
  const answer = await tell({ type, blocklistId, site }, waitMs);
  const { result } = answer as { result?: unknown };
  expect(answer).toEqual({ type, result });
  return result;
}

describe("the blocklists", () => {
  function summaries(from: number, count: number) {
    return Array.from({ length: count }, (_, at) => ({
      id: `list-${from + at}`,
      name: `<b>List ${from + at}</b>`,
      color: "#336699",
    }));
  }

  it("lists_every_page_of_blocklists_with_only_their_id_and_name", async () => {
    const all = summaries(0, 230);
    chrome.host.answers.set("list_blocklists", ({ page }) => {
      const { offset, limit } = page as { offset: number; limit: number };
      const end = offset + limit;
      return {
        type: "blocklists",
        items: all.slice(offset, end),
        next_offset: end < all.length ? end : null,
      };
    });
    await launchWorker(chrome);

    expect(await tell({ type: LISTS })).toEqual({
      type: LISTS,
      lists: all.map(({ id, name }) => ({ id, name })),
    });
    expect(popupRequests()).toEqual(
      [0, 100, 200].map((offset) => ({
        type: "list_blocklists",
        page: { offset, limit: 100 },
      })),
    );
  });

  it.each([0, 100])(
    "ends_a_paging_that_does_not_advance: next page at %i",
    async (next) => {
      chrome.host.answers.set("list_blocklists", () => ({
        type: "blocklists",
        items: summaries(0, 100),
        next_offset: next,
      }));
      await launchWorker(chrome);

      const { answered } = await chrome.ask({ type: LISTS }, POPUP);

      expect(answered).toBe(true);
      expect(popupRequests().length).toBeLessThanOrEqual(2);
    },
  );

  it.each<[string, unknown]>([
    ["an error", failure("internal")],
    ["a host that is older than the extension", failure("not_permitted")],
    ["another answer", { type: "ok" }],
    ["no list", { type: "blocklists", items: "zq", next_offset: null }],
    ["no answer", undefined],
  ])("gives_no_lists_when_they_cannot_be_read: %s", async (_, second) => {
    // The second page fails: half of the lists would look like all of them.
    let pages = 0;
    chrome.host.answers.set("list_blocklists", () => {
      pages += 1;
      return pages === 1
        ? { type: "blocklists", items: summaries(0, 100), next_offset: 100 }
        : second;
    });
    await launchWorker(chrome);

    expect(await tell({ type: LISTS }, PATIENCE_MS)).toEqual({
      type: LISTS,
      lists: null,
    });
  });

  it("gives_no_lists_when_they_cannot_be_read: no host", async () => {
    chrome.host.failConnections = Number.POSITIVE_INFINITY;
    await launchWorker(chrome);

    expect(await tell({ type: LISTS }, PATIENCE_MS)).toEqual({
      type: LISTS,
      lists: null,
    });
  });
});

describe("the check of a site", () => {
  /** Serves `work` with an app and `sites`, filled up to `count` targets. */
  function serve(sites: string[], exceptions: string[], count = 0): void {
    const steam = appTarget("Steam", "steam.exe");
    const targets: ServiceTarget[] = [
      steam,
      ...sites.map((pattern) => ({ kind: "site" as const, pattern })),
    ];
    while (targets.length < count) {
      targets.push(steam);
    }
    chrome.host.serve(blocklist("work", [], { targets, exceptions }));
  }

  it("judges_a_site_as_the_service_does", async () => {
    await launchWorker(chrome);
    expect(cases.length).toBeGreaterThan(0);
    for (const { name, targets, exceptions, site, result } of cases) {
      serve(targets, exceptions);
      expect(await resultOf(CHECK, site), name).toBe(result);
    }
  });

  it("says_that_a_blocklist_is_full_only_when_nothing_else_stops_it", async () => {
    await launchWorker(chrome);
    serve(["old.example"], ["open.example"], 499);
    expect(await resultOf(CHECK)).toBe("can_add");

    serve(["old.example"], ["open.example"], 500);
    expect(await resultOf(CHECK)).toBe("full");
    expect(await resultOf(CHECK, "old.example")).toBe("already");
    expect(await resultOf(CHECK, "open.example")).toBe("excepted");
  });

  it("reads_the_blocklist_once_and_nothing_else_to_check", async () => {
    await launchWorker(chrome);

    expect(await resultOf(CHECK)).toBe("can_add");

    expect(popupRequests()).toEqual([{ type: "get_blocklist", id: "work" }]);
  });

  it.each<[string, unknown, string]>([
    ["an unknown blocklist", failure("not_found"), "not_found"],
    ["an error", failure("internal"), "failed"],
    ["another blocklist", { ...list("play") }, "failed"],
    [
      "a broken one",
      { type: "blocklist", blocklist: { id: "work" } },
      "failed",
    ],
    ["no answer", undefined, "failed"],
  ])("says_why_it_cannot_check: %s", async (_, answer, result) => {
    chrome.host.answers.set("get_blocklist", () => answer);
    await launchWorker(chrome);

    expect(await resultOf(CHECK, "news.example", "work", PATIENCE_MS)).toBe(
      result,
    );
  });

  it("says_why_it_cannot_check: no host", async () => {
    chrome.host.failConnections = Number.POSITIVE_INFINITY;
    await launchWorker(chrome);

    expect(await resultOf(CHECK, "news.example", "work", PATIENCE_MS)).toBe(
      "failed",
    );
  });

  it.each(["focus", "short_break", "long_break"] as const)(
    "says_strict_without_asking_in_every_phase_of_a_strict_session: %s",
    async (phase) => {
      // Another blocklist than the session's: strict locks them all.
      chrome.host.state = sessionState({ phase, blocklist_id: "play" });
      chrome.host.serve(blocklist("play", ["games.example"]));
      await launchWorker(chrome);
      const before = popupRequests().length;

      expect(await resultOf(CHECK)).toBe("strict");

      expect(popupRequests()).toHaveLength(before);
    },
  );

  it.each([{ kind: "none" }, { kind: "random_text", len: 8 }])(
    "a_session_that_is_not_strict_lets_the_site_be_added: $kind",
    async (lock) => {
      chrome.host.state = sessionState({ lock });
      await launchWorker(chrome);

      expect(await resultOf(CHECK)).toBe("can_add");
    },
  );
});

/** The `get_blocklist` answer with the blocklist `id`. */
function list(id: string): Record<string, unknown> {
  return { type: "blocklist", blocklist: blocklist(id, []) };
}

describe("adding a site", () => {
  const site = (kind: string) => failure("validation", { field: "site", kind });

  it.each<[unknown, string]>([
    [added(false), "added"],
    [added(true), "already"],
    [
      failure("strict_session_locked", { reason: "until_timer_ends" }),
      "strict",
    ],
    [failure("not_found"), "not_found"],
    [site("invalid"), "excepted"],
    [site("too_many"), "full"],
    [site("not_a_site_pattern"), "invalid"],
    // A host, or a service, older than the extension.
    [failure("not_permitted"), "failed"],
    [failure("malformed"), "failed"],
    [failure("internal"), "failed"],
    [{ type: "ok" }, "failed"],
    [{ type: "site_added" }, "failed"],
    [undefined, "failed"],
  ])(
    "sends_one_add_site_and_tells_what_the_service_answered: %j, %s",
    async (answer, result) => {
      chrome.host.answers.set("add_site", () => answer);
      await launchWorker(chrome);

      expect(await resultOf(ADD, "news.example", "work", PATIENCE_MS)).toBe(
        result,
      );

      const sent = popupRequests().filter(({ type }) => type === "add_site");
      expect(sent).toEqual([
        { type: "add_site", blocklist_id: "work", site: "news.example" },
      ]);
    },
  );

  it("leaves_the_decision_to_the_service", async () => {
    // By what the worker knows, each of these would be refused.
    chrome.host.state = sessionState({ blocklist_id: "work" });
    await launchWorker(chrome);

    expect(await resultOf(ADD, "reddit.com")).toBe("added");
    expect(await resultOf(ADD, "news.example", "gone")).toBe("added");

    expect(chrome.host.allRequests("add_site")).toHaveLength(2);
  });

  it("never_adds_later_what_it_could_not_send", async () => {
    chrome.host.failConnections = Number.POSITIVE_INFINITY;
    await launchWorker(chrome);
    expect(await resultOf(ADD, "news.example", "work", PATIENCE_MS)).toBe(
      "failed",
    );

    chrome.host.failConnections = 0;
    await elapse(60_000);

    expect(chrome.host.openPorts).toHaveLength(1);
    expect(chrome.host.allRequests("add_site")).toEqual([]);
  });

  it("refuses_a_malformed_message_without_asking_the_host", async () => {
    await launchWorker(chrome);
    const sites = [
      undefined,
      null,
      7,
      ["news.example"],
      "",
      "news.example/live",
      "news.example\\live",
      "*.news.example",
      "https://news.example",
      "news.example:8443",
      "user@news.example",
      "news.example?q=1",
      "news..example",
      "news\n.example",
      `${"a".repeat(600)}.example`,
    ];
    const ids = [undefined, null, 7, "", "../work", "a b", "a".repeat(65)];
    for (const type of [CHECK, ADD]) {
      for (const one of sites) {
        const message = { type, blocklistId: "work", site: one };
        expect(await tell(message), JSON.stringify(message)).toEqual({
          type,
          result: "invalid",
        });
      }
      for (const blocklistId of ids) {
        const message = { type, blocklistId, site: "news.example" };
        expect(await tell(message), JSON.stringify(message)).toEqual({
          type,
          result: "invalid",
        });
      }
    }
    expect(popupRequests()).toEqual([]);
  });

  it("answers_only_the_popup", async () => {
    await launchWorker(chrome);
    const blockPage = blockPageSender("https://news.example/");
    const senders: Record<string, Sender> = {
      "the block page": blockPage,
      "the block page in a frame of a site": {
        ...blockPage,
        tab: { id: 3, url: "https://evil.example/" },
        frameId: 4,
      },
      "the block page naming the popup": {
        ...POPUP,
        url: `${ORIGIN}/block-page/index.html?url=/popup/index.html#/popup/index.html`,
      },
      "another page of the extension": {
        ...POPUP,
        url: `${ORIGIN}/popup/other.html`,
      },
      "a longer path": { ...POPUP, url: `${ORIGIN}/popup/index.html/x` },
      "the popup's path in a site": {
        ...POPUP,
        url: "https://evil.example/popup/index.html",
      },
      "a content script": { id: EXTENSION_ID, url: "https://evil.example/" },
      "another extension": { ...POPUP, id: "otherextensionxxxxxxxxxxxxxxxxxx" },
      "no address": { id: EXTENSION_ID },
    };
    const messages = [
      { type: LISTS },
      { type: CHECK, blocklistId: "work", site: "news.example" },
      { type: ADD, blocklistId: "work", site: "news.example" },
      // Nor does it say that a message is malformed.
      { type: ADD },
    ];
    for (const [name, sender] of Object.entries(senders)) {
      for (const message of messages) {
        const { answered } = await chrome.ask(message, sender);
        expect(answered, `${name}: ${message.type}`).toBe(false);
      }
    }
    expect(popupRequests()).toEqual([]);

    expect(await resultOf(ADD)).toBe("added");
  });

  it("blocks_an_added_site_in_a_running_session", async () => {
    chrome.host.state = sessionState({ lock: { kind: "none" } });
    chrome.host.answers.set("add_site", () => {
      chrome.host.changeBlocklist(
        blocklist("work", ["reddit.com", "news.example"]),
      );
      return added(false);
    });
    await launchWorker(chrome);
    expectNotBlocked(chrome, "https://www.news.example/live");

    expect(await resultOf(ADD)).toBe("added");

    expectBlocked(chrome, "https://www.news.example/live");
  });
});
