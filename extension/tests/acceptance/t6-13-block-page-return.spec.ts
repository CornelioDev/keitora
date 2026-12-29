// SPDX-License-Identifier: MIT OR Apache-2.0
// @vitest-environment jsdom

// Acceptance tests for T-6.13, the block page's side: the page opens the site
// again when nothing blocks it any more, and says what is true until then.
// Test depth: critical for when it may leave, standard for the texts. The
// service worker's side is in t6-13-worker.spec.ts.
//
// The contract of t4-6-block-page.spec.ts gains the reason `"break"`: a
// session is running, but its break doesn't block. `idle` and `break` mean
// that nothing blocks now; no other reason does.
//
// How the page leaves: `window.location.replace(address)`, with `window`'s own
// `location`, so that the back button doesn't land on the block page. jsdom's
// `location` can't be observed, so these tests put a stand-in at
// `window.location`; any other way of navigating by it fails them. Whether the
// page is a tab's top frame is `window.top === window`.
//
//  - R1 on `idle` and `break`, as the answer or as a push, the page opens the
//    site's scheme and host with `location.replace`, once per load
//      opens_the_site_when_the_first_answer_says_nothing_blocks (idle, break)
//      opens_the_site_when_a_push_says_nothing_blocks (idle, break)
//      opens_only_the_scheme_and_host_of_the_address (three addresses)
//      leaves_only_once_however_many_messages_come
//  - R2 with no valid site it stays, and says so without naming one
//      stays_when_the_address_names_no_site (five addresses)
//  - R3 it never leaves for anything else
//      never_leaves_on_an_answer_that_does_not_say_nothing_blocks
//      never_leaves_on_a_push_that_does_not_say_nothing_blocks
//      never_leaves_when_no_answer_comes
//      believes_only_the_service_worker (three senders)
//      an_answer_older_than_a_pushed_session_does_not_make_it_leave
//      a_countdown_that_reaches_zero_does_not_make_it_leave
//  - R4 in a frame it stays, and shows the text
//      never_leaves_inside_a_frame
//  - R5 the texts
//      the_heading_does_not_say_blocked_when_nothing_blocks (idle, break)
//      the_heading_still_says_blocked_when_keitora_cannot_tell
//      both_locales_define_the_new_messages

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  BLOCKED_HOST,
  BLOCK_STATE,
  ChromeFake,
  NOW,
  flush,
  focusState,
  loadBlockPage,
  pageText,
  relaxedState,
  sentinels,
} from "./support/t4-4-block-page";

const SITE = `https://${BLOCKED_HOST}/`;
const HEADING = "blockPageHeading";
const HEADING_UNKNOWN = "blockPageHeadingUnknownSite";
const UNBLOCKED = "blockPageHeadingUnblocked";
const UNBLOCKED_UNKNOWN = "blockPageHeadingUnblockedUnknownSite";
const BREAK = "blockPageBreak";

/** What the page says for each reason that means nothing blocks. */
const TEXTS = { idle: "blockPageIdle", break: BREAK };
const REASONS = ["idle", "break"] as const;

/** The worker's message when it has no session to show. */
function nothing(reason?: unknown): Record<string, unknown> {
  return reason === undefined
    ? { type: BLOCK_STATE, state: null }
    : { type: BLOCK_STATE, state: null, reason };
}

/** Messages that don't say that nothing blocks. */
const KEEPS_BLOCKING: [string, unknown][] = [
  ["a focus", { type: BLOCK_STATE, state: relaxedState() }],
  ["a strict focus", { type: BLOCK_STATE, state: focusState() }],
  [
    "a paused session",
    { type: BLOCK_STATE, state: { ...relaxedState(), paused: true } },
  ],
  [
    "a break that blocks",
    { type: BLOCK_STATE, state: relaxedState({ phase: "short_break" }) },
  ],
  ["a session with a reason", { ...nothing("idle"), state: focusState() }],
  [
    "a state it can't read, with a reason",
    { ...nothing("idle"), state: { phase: "focus" } },
  ],
  ["unreachable", nothing("unreachable")],
  ["no reason", nothing()],
  ["an unknown reason", nothing("zq")],
  ["a reason that is not text", nothing(["idle"])],
  ["another type", { ...nothing("idle"), type: "keitora:other" }],
  ["a reason with no state", { type: BLOCK_STATE, reason: "idle" }],
];

let chrome: ChromeFake;
/** The addresses the page opened with `location.replace`, in order. */
let replaced: string[];
/** Any other navigation through `location`, which leaves a history entry. */
let otherwise: string[];

/** Puts a `location` that records instead of navigating at `window`. */
function observeLocation(): void {
  const real = window.location;
  replaced = [];
  otherwise = [];
  vi.stubGlobal("location", {
    get href() {
      return real.href;
    },
    set href(address: string) {
      otherwise.push(address);
    },
    get search() {
      return real.search;
    },
    get origin() {
      return real.origin;
    },
    get protocol() {
      return real.protocol;
    },
    get host() {
      return real.host;
    },
    get pathname() {
      return real.pathname;
    },
    get hash() {
      return real.hash;
    },
    toString: () => real.href,
    replace: (address: string | URL) => {
      replaced.push(String(address));
    },
    assign: (address: string | URL) => {
      otherwise.push(String(address));
    },
    reload: () => {
      otherwise.push("reload");
    },
  });
}

/** The message keys the page shows now. */
function shownKeys(): string[] {
  return sentinels(pageText()).map((sentinel) => sentinel.split(":")[0] ?? "");
}

/** Checks that the page is still there, also some seconds later. */
async function expectStays(): Promise<void> {
  await flush(5_000);
  expect(replaced, "the page left").toEqual([]);
  expect(otherwise, "the page left").toEqual([]);
}

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeFake();
  observeLocation();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("going back to the site (R1)", () => {
  it.each(REASONS)(
    "opens_the_site_when_the_first_answer_says_nothing_blocks (%s)",
    async (reason) => {
      chrome.answerRaw(nothing(reason));

      await loadBlockPage(chrome);

      expect(replaced).toEqual([SITE]);
      expect(otherwise).toEqual([]);
    },
  );

  it.each(REASONS)(
    "opens_the_site_when_a_push_says_nothing_blocks (%s)",
    async (reason) => {
      chrome.answerWith(focusState());
      await loadBlockPage(chrome);
      expect(replaced).toEqual([]);

      chrome.pushRaw(nothing(reason));
      await flush();

      expect(replaced).toEqual([SITE]);
      expect(otherwise).toEqual([]);
    },
  );

  it.each([
    [
      "http://user:pw@shop.example.org:8080/a/b?c=d#e",
      false,
      "http://shop.example.org:8080/",
    ],
    ["https://old.reddit.com", true, "https://old.reddit.com/"],
    ["http://127.0.0.1/x", false, "http://127.0.0.1/"],
  ])(
    "opens_only_the_scheme_and_host_of_the_address (%s)",
    async (blockedUrl, raw, site) => {
      chrome.answerRaw(nothing("idle"));

      await loadBlockPage(chrome, { blockedUrl, raw });

      expect(replaced).toEqual([site]);
    },
  );

  it("leaves_only_once_however_many_messages_come", async () => {
    chrome.answerRaw(nothing("break"));
    await loadBlockPage(chrome);

    chrome.pushRaw(nothing("break"));
    chrome.pushRaw(nothing("idle"));
    await flush(5_000);
    chrome.pushRaw({ type: BLOCK_STATE, state: focusState() });
    chrome.pushRaw(nothing("idle"));
    await flush(5_000);

    expect(replaced).toEqual([SITE]);
    expect(otherwise).toEqual([]);
  });
});

describe("no site to go back to (R2)", () => {
  it.each([
    ["none", null],
    ["not an address", "news.example.org"],
    ["a script", "javascript:alert(1)//https://news.example.org/"],
    ["another scheme", "ftp://news.example.org/"],
    ["a host longer than DNS allows", `https://${"a.".repeat(130)}org/`],
  ])(
    "stays_when_the_address_names_no_site (%s)",
    async (_label, blockedUrl) => {
      chrome.answerRaw(nothing("idle"));

      await loadBlockPage(chrome, { blockedUrl });

      await expectStays();
      expect(shownKeys()).toContain(UNBLOCKED_UNKNOWN);
      expect(shownKeys()).toContain(TEXTS.idle);
      expect(shownKeys()).not.toContain(HEADING_UNKNOWN);
    },
  );
});

// Without the behavior of R1 these pass on their own: they guard its limits.
describe("staying while something may block (R3)", () => {
  it.each(KEEPS_BLOCKING)(
    "never_leaves_on_an_answer_that_does_not_say_nothing_blocks (%s)",
    async (_label, message) => {
      chrome.answerRaw(message);

      await loadBlockPage(chrome);

      await expectStays();
    },
  );

  it("never_leaves_on_a_push_that_does_not_say_nothing_blocks", async () => {
    chrome.answerWith(focusState());
    await loadBlockPage(chrome);

    for (const [, message] of KEEPS_BLOCKING) {
      chrome.pushRaw(message);
      await expectStays();
    }
  });

  it("never_leaves_when_no_answer_comes", async () => {
    chrome.failWith();
    await loadBlockPage(chrome);
    await expectStays();

    chrome.throwOnSend();
    await loadBlockPage(chrome);
    await expectStays();

    chrome.answerRaw(undefined);
    await loadBlockPage(chrome);
    await expectStays();
  });

  it.each<[string, (id: string) => unknown]>([
    ["a page of the extension", (id) => ({ id, tab: { id: 9 }, frameId: 0 })],
    ["another extension", () => ({ id: "otherextensionxxxxxxxxxxxxxxxxxx" })],
    ["no sender", () => null],
  ])("believes_only_the_service_worker (%s)", async (_label, sender) => {
    chrome.answerWith(focusState());
    await loadBlockPage(chrome);

    chrome.pushRaw(nothing("idle"), sender(chrome.api.runtime.id));
    chrome.pushRaw(nothing("break"), sender(chrome.api.runtime.id));

    await expectStays();
  });

  it("an_answer_older_than_a_pushed_session_does_not_make_it_leave", async () => {
    let answer: (message: unknown) => void = () => {};
    chrome.answerRaw(
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    await loadBlockPage(chrome);

    chrome.pushRaw({ type: BLOCK_STATE, state: focusState() });
    answer(nothing("idle"));

    await expectStays();
  });

  it("a_countdown_that_reaches_zero_does_not_make_it_leave", async () => {
    chrome.answerWith(relaxedState({ remainingMs: 3_000 }));
    await loadBlockPage(chrome);

    await flush(60_000);

    expect(pageText()).toMatch(/\b00:00\b/);
    await expectStays();
  });
});

describe("inside a frame of another page (R4)", () => {
  it("never_leaves_inside_a_frame", async () => {
    const framing = {};
    vi.stubGlobal("top", framing);
    vi.stubGlobal("parent", framing);
    chrome.answerRaw(nothing("idle"));

    await loadBlockPage(chrome);

    await expectStays();
    expect(shownKeys()).toContain(UNBLOCKED);
    expect(shownKeys()).toContain(TEXTS.idle);

    chrome.pushRaw(nothing("break"));
    await expectStays();
    expect(shownKeys()).toContain(BREAK);
  });
});

describe("what the page says (R5)", () => {
  it.each(REASONS)(
    "the_heading_does_not_say_blocked_when_nothing_blocks (%s)",
    async (reason) => {
      chrome.answerRaw(nothing(reason));

      await loadBlockPage(chrome);

      expect(sentinels(pageText())).toContain(`${UNBLOCKED}:${BLOCKED_HOST}`);
      expect(shownKeys()).not.toContain(HEADING);
      expect(shownKeys()).toContain(TEXTS[reason]);
      expect(shownKeys()).not.toContain("blockPageNoData");
    },
  );

  it("the_heading_still_says_blocked_when_keitora_cannot_tell", async () => {
    for (const message of [nothing("unreachable"), nothing()]) {
      chrome.answerRaw(message);

      await loadBlockPage(chrome);

      expect(sentinels(pageText())).toContain(`${HEADING}:${BLOCKED_HOST}`);
      expect(shownKeys()).not.toContain(UNBLOCKED);
    }
  });

  it("both_locales_define_the_new_messages", () => {
    const [en, es] = ["en", "es"].map(
      (locale) =>
        JSON.parse(
          readFileSync(
            join(
              dirname(fileURLToPath(import.meta.url)),
              "../../src/_locales",
              locale,
              "messages.json",
            ),
            "utf-8",
          ),
        ) as Record<string, { message?: string; placeholders?: object }>,
    );
    for (const key of [UNBLOCKED, UNBLOCKED_UNKNOWN, BREAK]) {
      const english = en?.[key]?.message ?? "";
      const spanish = es?.[key]?.message ?? "";
      expect(english.trim(), `${key} in English`).not.toBe("");
      expect(spanish.trim(), `${key} in Spanish`).not.toBe("");
      expect(spanish, `${key} is translated`).not.toBe(english);
    }
    for (const messages of [en, es]) {
      expect(
        JSON.stringify(messages?.[UNBLOCKED]),
        "the heading takes the host",
      ).toContain("$1");
    }
  });
});
