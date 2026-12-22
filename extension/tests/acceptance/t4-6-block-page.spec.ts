// SPDX-License-Identifier: MIT OR Apache-2.0
// @vitest-environment jsdom

// Acceptance tests for T-4.6, the block page's side of #252: the page tells
// "no session is running" from "Keitora can't be reached", and a paused
// session's countdown stands still. Test depth: critical (it is part of the
// extension's task), sized as the bug it fixes. The service worker's side is
// in t4-6-heartbeat.spec.ts (H7).
//
// The contract of t4-4-block-page.ts gains two fields:
//
//   - When `state` is `null`, the message may carry `reason`: `"idle"` (the
//     service says no session is running) or `"unreachable"` (the worker has
//     no state from the service). Each has its own message, `blockPageIdle`
//     and `blockPageUnreachable`, in English and Spanish. Without a reason,
//     or with one the page doesn't know, the page says what it said before
//     (`blockPageNoData`).
//   - A state may carry `paused: true`; the page then shows the time left as
//     it is, without counting down. Without the field, a state is running.
//
//  - B1 the two reasons, each with its own message, and a push switches
//    between them
//      says_no_session_is_running_when_the_worker_says_so
//      says_keitora_cannot_be_reached_when_the_worker_says_so
//      a_push_changes_the_reason_shown
//      without_a_known_reason_it_says_what_it_said_before
//  - B2 a paused session's countdown stands still, and runs again on resume
//      the_countdown_stands_still_while_the_session_is_paused
//  - B3 both messages exist in English and in Spanish
//      both_locales_define_the_two_messages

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
  loadBlockPage,
  pageText,
  relaxedState,
  sentinels,
} from "./support/t4-4-block-page";

const IDLE = "blockPageIdle";
const UNREACHABLE = "blockPageUnreachable";
const NO_DATA = "blockPageNoData";

let chrome: ChromeFake;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  chrome = new ChromeFake();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** The message keys the page shows now. */
function shownKeys(): string[] {
  return sentinels(pageText()).map((sentinel) => sentinel.split(":")[0] ?? "");
}

describe("why there is no session to show (B1)", () => {
  it("says_no_session_is_running_when_the_worker_says_so", async () => {
    chrome.answerRaw({ type: BLOCK_STATE, state: null, reason: "idle" });

    await loadBlockPage(chrome);

    expect(pageText()).toContain(BLOCKED_HOST);
    expect(shownKeys()).toContain(IDLE);
    expect(shownKeys()).not.toContain(UNREACHABLE);
    expect(shownKeys()).not.toContain(NO_DATA);
  });

  it("says_keitora_cannot_be_reached_when_the_worker_says_so", async () => {
    chrome.answerRaw({ type: BLOCK_STATE, state: null, reason: "unreachable" });

    await loadBlockPage(chrome);

    expect(shownKeys()).toContain(UNREACHABLE);
    expect(shownKeys()).not.toContain(IDLE);
    expect(shownKeys()).not.toContain(NO_DATA);
  });

  it("a_push_changes_the_reason_shown", async () => {
    chrome.answerRaw({ type: BLOCK_STATE, state: null, reason: "unreachable" });
    await loadBlockPage(chrome);

    chrome.pushRaw({ type: BLOCK_STATE, state: null, reason: "idle" });
    await flush();

    expect(shownKeys()).toContain(IDLE);
    expect(shownKeys()).not.toContain(UNREACHABLE);
  });

  it.each([
    ["no reason", { type: BLOCK_STATE, state: null }],
    ["an unknown reason", { type: BLOCK_STATE, state: null, reason: "zq" }],
    [
      "a reason that is not text",
      { type: BLOCK_STATE, state: null, reason: 1 },
    ],
  ])(
    "without_a_known_reason_it_says_what_it_said_before (%s)",
    async (_label, message) => {
      chrome.answerRaw(message);

      await loadBlockPage(chrome);

      expect(shownKeys()).toContain(NO_DATA);
      expect(shownKeys()).not.toContain(IDLE);
      expect(shownKeys()).not.toContain(UNREACHABLE);
    },
  );
});

describe("a paused session (B2)", () => {
  it("the_countdown_stands_still_while_the_session_is_paused", async () => {
    chrome.answerRaw({
      type: BLOCK_STATE,
      state: { ...relaxedState({ remainingMs: 872_000 }), paused: true },
    });
    await loadBlockPage(chrome);
    expect(pageText()).toMatch(/\b14:32\b/);

    await flush(30_000);
    expect(pageText(), "paused: the time left stays").toMatch(/\b14:32\b/);

    // Resumed: the worker pushes the running state, read now.
    chrome.pushRaw({
      type: BLOCK_STATE,
      state: {
        ...relaxedState({ remainingMs: 872_000, asOf: Date.now() }),
        paused: false,
      },
    });
    await flush();
    await flush(30_000);
    expect(pageText()).toMatch(/\b14:02\b/);
  });
});

describe("the messages (B3)", () => {
  const LOCALES = join(
    dirname(fileURLToPath(import.meta.url)),
    "../../src/_locales",
  );

  function messages(locale: string): Record<string, { message?: unknown }> {
    return JSON.parse(
      readFileSync(join(LOCALES, locale, "messages.json"), "utf-8"),
    ) as Record<string, { message?: unknown }>;
  }

  it("both_locales_define_the_two_messages", () => {
    const en = messages("en");
    const es = messages("es");
    for (const key of [IDLE, UNREACHABLE]) {
      const english = en[key]?.message;
      const spanish = es[key]?.message;
      expect(typeof english, `${key} in English`).toBe("string");
      expect(typeof spanish, `${key} in Spanish`).toBe("string");
      expect(String(english).trim(), key).not.toBe("");
      expect(String(spanish).trim(), key).not.toBe("");
      expect(spanish, `${key} is translated`).not.toBe(english);
    }
    expect(en[IDLE]?.message).not.toBe(en[UNREACHABLE]?.message);
  });
});
