// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * Helpers shared by the T-3.5 acceptance tests: the Timer page while a
 * session runs ("**Active session** page: remaining time, phase, cycle,
 * `StrictLockBanner`, disabled Stop with explanation, blocks this session").
 *
 * The page is started inside the real app shell (support/t3-3-shell.ts) with
 * the Tauri boundary faked (support/t3-2-tauri-fake.ts), and read the way a
 * person reads it (support/t3-4-timer.ts). The only component the tests look
 * for by file is the one docs/ui-stack.md names:
 * `src/components/StrictLockBanner.vue`.
 *
 * Time: the tests that watch the countdown or the periodic refresh use
 * `useFakeClock`, which fakes the clock and every timer but `setImmediate`,
 * so `flushPromises` still works; `waitFor` replaces `eventually` there.
 */

import { flushPromises } from "@vue/test-utils";
import { expect, vi } from "vitest";
import type { Component } from "vue";

import { tauri } from "./t3-2-tauri-fake";
import { mainArea, type Shell } from "./t3-3-shell";
import {
  CLASSIC,
  WORK,
  controlsNamed,
  isDisabled,
  readableText,
  serveService,
  settle,
  tidy,
} from "./t3-4-timer";

/** 12:00 local time on a Monday: "now" in every test. */
export const NOW = new Date(2026, 11, 14, 12, 0, 0);

const MINUTE = 60_000;

/** `NOW` plus some minutes, in ms since the Unix epoch. */
export function at(minutesFromNow: number): number {
  return NOW.getTime() + minutesFromNow * MINUTE;
}

/**
 * A strict session 40 minutes in: focus of cycle 2 of 4 (classic preset),
 * 15:00 left in the phase; the session then runs short break 5, focus 25,
 * short break 5, focus 25, long break 15, so it ends at about 13:30.
 */
export const STRICT_FOCUS = {
  phase: "focus",
  cycle: 2,
  remaining_ms: 15 * MINUTE,
  paused: false,
  lock: { kind: "until_timer_ends" },
  blocklist_id: WORK.id,
  preset: CLASSIC,
  started_at_unix_ms: at(-40),
  session_remaining_ms: 90 * MINUTE,
};

/** The same session without a lock. */
export const FREE_FOCUS = { ...STRICT_FOCUS, lock: { kind: "none" } };

/** The short break after the focus of cycle 2, without a lock. */
export const FREE_BREAK = {
  ...FREE_FOCUS,
  phase: "short_break",
  remaining_ms: 5 * MINUTE,
  session_remaining_ms: 75 * MINUTE,
};

/** A session stopped only by typing a random text. */
export const RANDOM_TEXT_FOCUS = {
  ...STRICT_FOCUS,
  lock: { kind: "random_text", len: 20 },
};

/** What the Work blocklist blocks. */
export const WORK_TARGETS = [
  { kind: "site", pattern: "youtube.com" },
  { kind: "site", pattern: "*.reddit.com" },
  { kind: "app", name: "Discord", ids: { windows_exe: "Discord.exe" } },
];

/** A block event, as `get_block_events` and `target_blocked` carry it. */
export interface BlockEvent {
  at_unix_ms: number;
  kind: "site" | "app";
  target: string;
}

/**
 * Attempts during the session (newest first) and one from before it. Their
 * targets are not in WORK_TARGETS, so each name shows up once on the page.
 */
export const SESSION_EVENTS: BlockEvent[] = [
  { at_unix_ms: at(-5), kind: "app", target: "Steam" },
  { at_unix_ms: at(-9), kind: "site", target: "twitch.tv" },
  { at_unix_ms: at(-23), kind: "site", target: "old.reddit.com" },
];
export const EARLIER_EVENT: BlockEvent = {
  at_unix_ms: at(-41),
  kind: "app",
  target: "Minesweeper",
};

/** What the fake service answers; each part has a default. */
export interface SessionSetup {
  /** `get_state`: a value, or a function for one that changes. */
  state?: unknown;
  /** The targets of every blocklist (`get_blocklist`). */
  targets?: unknown[];
  /** `get_block_events`, newest first. */
  events?: BlockEvent[] | (() => BlockEvent[]);
}

/**
 * Makes the fake service answer the page, with every session command
 * succeeding. A test that needs one to fail or wait registers its own
 * handler afterwards.
 */
export function serveSession(setup: SessionSetup = {}): void {
  serveService({ state: STRICT_FOCUS });
  const state = setup.state ?? STRICT_FOCUS;
  tauri.on("getstate", () =>
    typeof state === "function" ? (state as () => unknown)() : state,
  );
  const targets = setup.targets ?? WORK_TARGETS;
  tauri.on("getblocklist", (args) => ({
    ...WORK,
    id: typeof args?.id === "string" ? args.id : WORK.id,
    targets,
    exceptions: [],
    block_during_breaks: false,
  }));
  const events = setup.events ?? [...SESSION_EVENTS, EARLIER_EVENT];
  tauri.on("getblockevents", () => ({
    items: typeof events === "function" ? events() : events,
    next_offset: null,
  }));
  for (const command of [
    "pausesession",
    "resumesession",
    "stopsession",
    "skipbreak",
  ]) {
    tauri.on(command, () => null);
  }
}

/** The commands that change a running session. */
export const SESSION_COMMANDS = [
  "pausesession",
  "resumesession",
  "stopsession",
  "skipbreak",
] as const;

/** How many session-changing commands were sent. */
export function sessionCommandsSent(): number {
  return SESSION_COMMANDS.reduce(
    (sum, command) => sum + tauri.count(command),
    0,
  );
}

// --- Time ---------------------------------------------------------------------

/**
 * Fakes the clock at `NOW` and every timer the page may count with, but not
 * `setImmediate`, which `flushPromises` needs.
 */
export function useFakeClock(now: Date = NOW): void {
  vi.useFakeTimers({
    toFake: [
      "Date",
      "setTimeout",
      "clearTimeout",
      "setInterval",
      "clearInterval",
      ...(typeof globalThis.requestAnimationFrame === "function"
        ? (["requestAnimationFrame", "cancelAnimationFrame"] as const)
        : []),
    ],
  });
  vi.setSystemTime(now);
}

/** Fakes only the clock, for tests that read times but don't wait. */
export function freezeClock(now: Date = NOW): void {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(now);
}

/** Lets the page settle; with a fake clock, without moving it. */
async function settleOnce(): Promise<void> {
  await flushPromises();
  if (vi.isFakeTimers()) await vi.advanceTimersByTimeAsync(0);
}

/**
 * Waits until `check` stops throwing. With a fake clock the clock doesn't
 * move; with a real one, it waits a little between tries.
 */
export async function waitFor(check: () => void): Promise<void> {
  let last: unknown;
  for (let i = 0; i < 60; i += 1) {
    try {
      check();
      return;
    } catch (error) {
      last = error;
      await settleOnce();
      if (!vi.isFakeTimers()) {
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
    }
  }
  throw last;
}

/** Moves the fake clock on, firing what is due, and lets the page settle. */
export async function passTime(ms: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(ms);
  for (let round = 0; round < 5; round += 1) await settleOnce();
}

// --- Reading the page ---------------------------------------------------------

/** The text of the main area, with no part hidden from people. */
export function screenText(shell: Shell): string {
  return readableText(mainArea(shell));
}

/** The names of the session's buttons, in English and Spanish. */
export const BUTTONS = {
  en: {
    pause: /\bpause\b/i,
    resume: /\bresume\b/i,
    stop: /\bstop\b/i,
    skip: /\bskip\b/i,
  },
  es: {
    pause: /\bpausar\b/i,
    resume: /\breanudar\b/i,
    stop: /\bdetener\b/i,
    skip: /\bsaltar\b/i,
  },
} as const;

/** The buttons in the main area whose name matches. */
export function buttonsNamed(shell: Shell, name: RegExp): HTMLElement[] {
  return controlsNamed(mainArea(shell), "button", name);
}

/** The one button in the main area whose name matches. */
export function theButton(shell: Shell, name: RegExp): HTMLElement {
  const found = buttonsNamed(shell, name);
  expect(found.length, `one button named ${String(name)}`).toBe(1);
  return found[0];
}

/**
 * Checks that a button is shown but can't be used, and says why in text a
 * person can see, which `aria-describedby` points at (no tooltip). Returns
 * that text.
 */
export function expectExplainedDisabled(
  shell: Shell,
  button: HTMLElement,
  what: string,
): string {
  expect(isDisabled(button), `${what} is disabled`).toBe(true);
  const ids = (button.getAttribute("aria-describedby") ?? "")
    .split(/\s+/)
    .filter((id) => id !== "");
  expect(ids.length, `${what} points at its explanation`).toBeGreaterThan(0);
  const texts = ids.map((id) => {
    const element = document.getElementById(id);
    expect(element, `${what}'s explanation #${id} exists`).not.toBeNull();
    const target = element as HTMLElement;
    expect(
      mainArea(shell).contains(target) &&
        target.closest('[role="tooltip"]') === null,
      `${what}'s explanation is text on the page, not a tooltip`,
    ).toBe(true);
    return readableText(target);
  });
  const explanation = tidy(texts.join(" "));
  expect(explanation, `${what}'s explanation is visible text`).not.toBe("");
  expect(
    readableText(mainArea(shell)),
    `${what}'s explanation is shown, not only announced`,
  ).toContain(explanation);
  return explanation;
}

/** The time of day `ms` reads in a language, as `Intl` writes it. */
export function timeOfDay(ms: number, locale: "en" | "es" = "en"): string {
  return tidy(
    new Intl.DateTimeFormat(locale, { timeStyle: "short" }).format(
      new Date(ms),
    ),
  );
}

// --- The StrictLockBanner component -------------------------------------------

// import.meta.glob resolves from this file, in tests/acceptance/support/.
const bannerModules = import.meta.glob<{ default: Component }>(
  "../../../src/components/StrictLockBanner.vue",
);

/** src/components/StrictLockBanner.vue (docs/ui-stack.md). */
export async function loadStrictLockBanner(): Promise<Component> {
  const load = bannerModules["../../../src/components/StrictLockBanner.vue"];
  expect(
    load,
    "src/components/StrictLockBanner.vue should exist (docs/ui-stack.md, 'Custom components')",
  ).toBeDefined();
  return (await (load as () => Promise<{ default: Component }>)()).default;
}

/** The banners the page shows, as elements in the main area. */
export function bannersOf(shell: Shell, banner: Component): HTMLElement[] {
  return shell.wrapper
    .findAllComponents(banner)
    .map((found) => found.element as unknown)
    .filter(
      (element): element is HTMLElement =>
        element instanceof HTMLElement && mainArea(shell).contains(element),
    );
}

export { settle };
