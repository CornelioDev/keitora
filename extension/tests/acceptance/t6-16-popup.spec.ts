// SPDX-License-Identifier: MIT OR Apache-2.0
// @vitest-environment jsdom

// Acceptance tests for T-6.16, "Timer in the extension" (docs/roadmap.md), the
// popup. Test depth: standard. The fake `chrome.i18n` answers every key with
// `[[key]]` or `[[key:a|b]]`, so no test depends on the names of the messages
// or on their wording.
//
//  - AC-2 the popup shows the phase, the cycle, the time left and whether the
//    session is paused, or that there is no session or that Keitora can't be
//    reached; it only reads
//      shows_the_phase_the_cycle_and_the_time_left_counting_down
//      shows_that_the_session_is_paused_and_holds_the_time
//      leaves_the_cycle_out_when_the_session_has_no_cycles
//      says_that_there_is_no_session
//      says_it_cannot_reach_keitora_when_it_cannot_tell
//      waits_three_seconds_while_the_worker_is_connecting
//      offers_nothing_to_press
//      takes_its_text_and_language_from_the_locales

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ChromeFake,
  NOW,
  controls,
  flush,
  loadExtensionPage,
  withoutSentinels,
} from "./support/t4-4-block-page";

const SESSION = "keitora:session";
const CLOCK = /\d\d:\d\d/;

let chrome: ChromeFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeFake();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function answer(status: string, session?: Record<string, unknown>): void {
  chrome.answerRaw({
    type: SESSION,
    status,
    ...(session === undefined
      ? {}
      : {
          session: {
            phase: "focus",
            cycle: 2,
            cycles: 4,
            remainingMs: 872_000,
            asOf: NOW,
            paused: false,
            ...session,
          },
        }),
  });
}

/** Opens the popup afresh, at the same instant every time. */
async function open(): Promise<void> {
  vi.clearAllTimers();
  vi.setSystemTime(NOW);
  chrome.sent.length = 0;
  await loadExtensionPage(
    chrome,
    "popup/index.html",
    "",
    () => import("../../src/popup/popup"),
  );
}

/** The text a person sees: what is in no hidden element. */
function visible(): string {
  const body = document.body.cloneNode(true) as HTMLElement;
  for (const element of body.querySelectorAll("[hidden], script")) {
    element.remove();
  }
  return (body.textContent ?? "").replace(/\s+/g, " ").trim();
}

async function textFor(status: string): Promise<string> {
  answer(status);
  await open();
  return visible();
}

describe("the popup", () => {
  it("shows_the_phase_the_cycle_and_the_time_left_counting_down", async () => {
    answer("session", {});
    await open();
    const focus = visible();
    expect(focus).toContain("14:32");
    expect(focus).toMatch(/\[\[\w+:2\|4\]\]/);
    expect(chrome.sent).toEqual([{ type: SESSION }]);

    await flush(3_000);
    expect(visible()).toContain("14:29");
    expect(chrome.sent.length).toBeGreaterThanOrEqual(4);
    for (const message of chrome.sent) {
      expect(message).toEqual({ type: SESSION });
    }

    // Read ten seconds ago, and of another phase.
    answer("session", { phase: "short_break", asOf: NOW - 10_000 });
    await open();
    expect(visible()).toContain("14:22");
    expect(visible().replace("14:22", "14:32")).not.toBe(focus);
  });

  it("shows_that_the_session_is_paused_and_holds_the_time", async () => {
    answer("session", {});
    await open();
    const running = visible();

    answer("session", { paused: true, asOf: NOW - 10_000 });
    await open();
    await flush(3_000);

    expect(visible()).toContain("14:32");
    expect(visible()).not.toBe(running);
  });

  it("leaves_the_cycle_out_when_the_session_has_no_cycles", async () => {
    answer("session", { cycles: null });
    await open();

    expect(visible()).toContain("14:32");
    expect(visible()).not.toMatch(/:2\||null/);
  });

  it("says_that_there_is_no_session", async () => {
    const idle = await textFor("idle");
    const unreachable = await textFor("unreachable");

    for (const text of [idle, unreachable]) {
      expect(text).toContain("[[");
      expect(text).not.toMatch(CLOCK);
    }
    expect(idle).not.toBe(unreachable);
  });

  it.each([
    ["no answer", () => chrome.neverAnswer()],
    ["a rejected send", () => chrome.failWith()],
    ["a malformed answer", () => answer("session")],
  ])("says_it_cannot_reach_keitora_when_it_cannot_tell: %s", async (_, set) => {
    const unreachable = await textFor("unreachable");

    set();
    await open();
    await flush(5_000);

    expect(visible()).toBe(unreachable);
  });

  it("waits_three_seconds_while_the_worker_is_connecting", async () => {
    const unreachable = await textFor("unreachable");

    answer("connecting");
    await open();
    await flush(1_000);
    expect(visible()).not.toBe(unreachable);
    await flush(3_000);
    expect(visible()).toBe(unreachable);

    // Keitora comes back while the popup is open.
    answer("session", { asOf: NOW + 4_000 });
    await flush(1_000);
    expect(visible()).toMatch(CLOCK);
  });

  it("offers_nothing_to_press", async () => {
    answer("session", {});
    await open();

    expect(visible()).toMatch(CLOCK);
    expect(controls()).toEqual([]);
  });

  it("takes_its_text_and_language_from_the_locales", async () => {
    chrome.uiLanguage = "es-419";
    for (const [status, session] of [
      ["session", { paused: true }],
      ["session", { phase: "long_break" }],
      ["idle", undefined],
      ["unreachable", undefined],
    ] as const) {
      answer(status, session);
      await open();
      const words = withoutSentinels(`${visible()} ${document.title}`);
      expect(words).not.toMatch(/\p{L}/u);
    }
    expect(document.documentElement.lang).toMatch(/^es\b/);
    expect(document.title).toMatch(/\[\[.+\]\]/);

    const here = dirname(fileURLToPath(import.meta.url));
    for (const locale of ["en", "es"]) {
      const path = join(here, `../../src/_locales/${locale}/messages.json`);
      const messages = JSON.parse(readFileSync(path, "utf-8")) as object;
      for (const key of chrome.keys) {
        expect(messages, `${locale} ${key}`).toHaveProperty(key);
      }
    }
  });
});
