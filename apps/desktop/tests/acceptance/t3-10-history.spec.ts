// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.10, "**History** page: sessions per day
// (shadcn-vue `Chart`), most-attempted targets", plus today's totals on the
// idle Timer page. Test depth: standard. Criteria from the task's brief
// (numbered as there) and the MVP mockups docs/assets/mockups/06-history.png
// and 01-timer-idle.png:
//
//  - AC-1 a 7 days / 30 days toggle (7 by default, keyboard-operable, its
//    selected state exposed); totals Pomodoros, Focus time, Blocked
//    attempts for today plus the 6 (or 29) previous local days, asked with
//    range `week` (or `month`), sessions counted from local midnight of the
//    first day, every page of get_history read; pomodoros of a session =
//    floor(focus_ms / (focus_min × 60 000)); block events read page by page
//    until one is older than the range or the last page
//      seven_days_is_the_default_and_shows_the_totals_of_today_and_the_six_days_before
//      thirty_days_chosen_with_the_keyboard_shows_the_totals_and_days_of_the_month (+AC-2)
//      blocked_attempts_are_counted_across_pages_of_block_events
//  - AC-2 one bar per local day, oldest first, the last "Today", zeros for
//    days without sessions, with a text alternative listing each day and its
//    count; tooltips never built from HTML strings
//      the_chart_lists_each_day_oldest_first_with_its_count_and_today_last
//      chart_tooltips_are_never_built_from_html_strings
//  - AC-3 the top 5 targets of the range by count, with their counts, as text
//      most_attempted_shows_the_top_five_targets_of_the_range_with_their_counts
//      a_target_with_markup_is_shown_as_text_and_creates_no_element
//  - AC-4 loading, empty and error states
//      while_loading_no_total_reads_zero
//      an_empty_range_shows_zero_totals_and_translated_empty_messages (+AC-7)
//      a_failed_request_shows_a_translated_error_without_the_service_text
//  - AC-5 refreshed when a session ends and when a target is blocked
//      a_session_ending_reloads_the_history
//      a_blocked_attempt_reloads_the_blocked_attempts
//  - AC-6 the idle Timer page shows today's three totals
//      the_idle_timer_page_shows_todays_pomodoros_focus_time_and_blocked_attempts
//  - AC-7 en and es through vue-i18n
//      the_history_page_and_the_today_cards_read_in_spanish
//
// Contract (QA's choices; the rest is the developer's):
//
// - "Now" is Monday 14 December 2026, 12:00 local time (support/t3-5), with
//   only `Date` faked; days are built with local `Date`s, so the tests hold
//   in any time zone.
// - The range controls are named "7 days" / "30 days" ("7 días" / "30
//   días"): tabs, radios or toggle buttons, selected state in
//   `aria-selected`, `aria-checked` or `aria-pressed` (or a checked radio
//   input). The keyboard chooses one with Space, as a browser does.
// - A total reads as its label then its value, in one element: "Pomodoros
//   10", "Focus time 5 h 19 min" (the app's `duration.*` wording; the
//   mockup's "Focus hours" / "Horas de enfoque" is accepted too), "Blocked
//   attempts 21". On the Timer page: "Pomodoros today", "Focus time",
//   "Blocked attempts" ("Pomodoros hoy", "Tiempo de enfoque", "Intentos
//   bloqueados").
// - The chart's text alternative is a list (`ul`/`ol`, one `li` per day) or a
//   table (one body row per day) named "Pomodoros per day" ("Pomodoros por
//   día") by `aria-label`, `aria-labelledby` or `<caption>`. It may be
//   visually hidden, not hidden from screen readers. Each entry names its
//   day so that no two entries read the same, and ends with its count (the
//   last number of the entry).
// - Most attempted: each target is followed by its count, in order.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { focusManager } from "@tanstack/vue-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { FOCUS_STATE, IDLE_STATE, tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  cleanupShell,
  goTo,
  mainArea,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  CLASSIC,
  CUSTOM,
  controlsIn,
  labelOf,
  nameOf,
  readableText,
  serveService,
  settle,
  type Preset,
} from "./support/t3-4-timer";
import { NOW, freezeClock, waitFor } from "./support/t3-5-session";

vi.mock("@tauri-apps/api/core", async () => {
  const { tauri: fake } = await import("./support/t3-2-tauri-fake");
  return { invoke: fake.invoke };
});
vi.mock("@tauri-apps/api/event", async () => {
  const { tauri: fake } = await import("./support/t3-2-tauri-fake");
  return { listen: fake.listen };
});
vi.mock("@tauri-apps/api/window", async () => {
  const { appWindow } = await import("./support/t3-3-shell");
  return { getCurrentWindow: () => appWindow };
});
vi.mock("@tauri-apps/api/webviewWindow", async () => {
  const { appWindow } = await import("./support/t3-3-shell");
  return { getCurrentWebviewWindow: () => appWindow };
});

const TIMER_PAGE = NAV_ITEMS[0];
const HISTORY_PAGE = NAV_ITEMS[2];
const MINUTE = 60_000;
const NOV = 10;
const DEC = 11;

/** A local time in 2026, in ms since the Unix epoch. */
function local(month: number, day: number, hour: number, minute = 0): number {
  return new Date(2026, month, day, hour, minute).getTime();
}

/** A finished session as get_history lists it. */
function session(
  startedAt: number,
  focusMin: number,
  preset: Preset = CLASSIC,
) {
  return {
    started_at_unix_ms: startedAt,
    blocklist_id: "work",
    preset,
    lock: { kind: "none" },
    outcome:
      focusMin >= preset.focus_min * preset.cycles ? "completed" : "stopped",
    focus_ms: focusMin * MINUTE,
  };
}

type Session = ReturnType<typeof session>;

/**
 * The sessions `week` returns, newest first. Pomodoros per day from Tue 8
 * to Mon 14 December: 5, 0, 0, 0, 2, 0, 3 (10); focus 319 min = 5 h 19 min.
 * The last one started before Tuesday's midnight and doesn't count.
 */
const WEEK: Session[] = [
  session(local(DEC, 14, 10), 25),
  session(local(DEC, 14, 8), 50),
  session(local(DEC, 12, 16), 90, CUSTOM), // 45-minute focus: 2
  session(local(DEC, 10, 10), 24), // stopped early: 0, but 24 min of focus
  session(local(DEC, 8, 15), 30), // 1
  session(local(DEC, 8, 9), 100), // a completed session: 4
  session(local(DEC, 7, 23), 50), // before the range
];

/**
 * `month`: WEEK, now all in range (Mon 7 adds 2), and Fri 20 November (2).
 * 30 days from Sun 15 November: 14 pomodoros, 419 min = 6 h 59 min.
 */
const MONTH: Session[] = [
  ...WEEK,
  session(local(NOV, 20, 9), 50),
  session(local(NOV, 14, 23, 30), 50), // before the range
];

/** `today`: 3 pomodoros, 1 h 15 min; the one from yesterday doesn't count. */
const TODAY: Session[] = [
  session(local(DEC, 14, 10), 25),
  session(local(DEC, 14, 8), 50),
  session(local(DEC, 13, 22), 50),
];

/** A block event as get_block_events and target_blocked carry it. */
interface BlockEvent {
  at_unix_ms: number;
  kind: "site" | "app";
  target: string;
}

const MARKUP = "<img src=x onerror=alert(document.domain)>";

/** Attempts per target in the week, most first; x.com has 5 more before it. */
const ATTEMPTS: [string, "site" | "app", number][] = [
  ["youtube.com", "site", 6],
  ["Discord", "app", 5],
  ["*.reddit.com", "site", 4],
  ["Steam", "app", 3],
  [MARKUP, "site", 2],
  ["x.com", "site", 1],
];

/**
 * The week's 21 attempts, newest first, the targets interleaved: 7 today
 * (from 11:35 back), 14 from Sunday 20:00 back, 5 hours apart. Then 5
 * attempts at x.com on Monday 7, before the range.
 */
function weekEvents(): BlockEvent[] {
  const left = ATTEMPTS.map(([target, kind, count]) => ({
    target,
    kind,
    count,
  }));
  const order: { target: string; kind: "site" | "app" }[] = [];
  while (left.some((entry) => entry.count > 0)) {
    for (const entry of left) {
      if (entry.count > 0) {
        order.push({ target: entry.target, kind: entry.kind });
        entry.count -= 1;
      }
    }
  }
  const inRange = order.map((entry, i) => ({
    ...entry,
    at_unix_ms:
      i < 7
        ? NOW.getTime() - (i + 1) * 25 * MINUTE
        : local(DEC, 13, 20) - (i - 7) * 5 * 60 * MINUTE,
  }));
  const before = [1, 2, 3, 4, 5].map((i) => ({
    target: "x.com",
    kind: "site" as const,
    at_unix_ms: local(DEC, 7, 22) - i * MINUTE,
  }));
  return [...inRange, ...before];
}

/** Pages `items` by the request's offset, at most `size` per page. */
function paged(
  items: unknown[],
  args: Record<string, unknown> | undefined,
  size: number,
) {
  const page = (args?.page ?? {}) as { offset?: unknown; limit?: unknown };
  const offset = typeof page.offset === "number" ? page.offset : 0;
  const limit =
    typeof page.limit === "number" ? Math.min(page.limit, size) : size;
  const end = offset + limit;
  return {
    items: items.slice(offset, end),
    next_offset: end < items.length ? end : null,
  };
}

/**
 * The fake service: the idle state, and history and block events by range.
 * History comes 2 sessions per page, so the page must follow `next_offset`.
 */
function serveHistory(
  setup: {
    sessions?: Partial<Record<string, Session[]>>;
    events?: BlockEvent[];
  } = {},
): { sessions: Partial<Record<string, Session[]>>; events: BlockEvent[] } {
  serveService();
  const data = {
    sessions: setup.sessions ?? { week: WEEK, month: MONTH, today: TODAY },
    events: setup.events ?? weekEvents(),
  };
  tauri.on("gethistory", (args) =>
    paged(data.sessions[String(args?.range)] ?? [], args, 2),
  );
  tauri.on("getblockevents", (args) => paged(data.events, args, 100));
  return data;
}

async function openHistory(locale: Locale = "en"): Promise<Shell> {
  const shell = await mountShell({ locale });
  await goTo(shell, HISTORY_PAGE);
  await settle();
  return shell;
}

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

// --- Reading the page ---------------------------------------------------------

const TOTALS = {
  en: {
    pomodoros: /pomodoros/,
    focus: /focus (?:time|hours)/,
    blocked: /blocked attempts/,
  },
  es: {
    pomodoros: /pomodoros/,
    focus: /(?:tiempo|horas) de enfoque/,
    blocked: /intentos bloqueados/,
  },
} as const;

const TODAY_CARDS = {
  en: {
    pomodoros: /pomodoros today/,
    focus: /focus time/,
    blocked: /blocked attempts/,
  },
  es: {
    pomodoros: /pomodoros hoy/,
    focus: /tiempo de enfoque/,
    blocked: /intentos bloqueados/,
  },
} as const;

/** Whether some element in `root` reads `label` then `value` (a pattern). */
function readsStat(root: Element, label: RegExp, value: string): boolean {
  const pattern = new RegExp(
    `^(?:${label.source})\\s*:?\\s*${value}(?:\\s|$)`,
    "i",
  );
  return [root, ...root.querySelectorAll("*")].some((element) =>
    pattern.test(readableText(element)),
  );
}

function expectStat(shell: Shell, label: RegExp, value: string): void {
  expect(
    readsStat(mainArea(shell), label, escapeRegExp(value)),
    `a total should read ${String(label)} then "${value}"; the page reads: ${readableText(mainArea(shell))}`,
  ).toBe(true);
}

/** Whether a total reads zero ("0", "0 min", "0 h"). */
function readsZero(shell: Shell, label: RegExp): boolean {
  return readsStat(mainArea(shell), label, "0");
}

const RANGE_NAMES = {
  en: { 7: /^7\s*days$/i, 30: /^30\s*days$/i },
  es: { 7: /^7\s*días$/i, 30: /^30\s*días$/i },
} as const;

function rangeControl(
  shell: Shell,
  days: 7 | 30,
  locale: Locale = "en",
): HTMLElement {
  const found = controlsIn(mainArea(shell)).filter((element) =>
    RANGE_NAMES[locale][days].test(nameOf(element)),
  );
  expect(found.length, `one control named "${days} days" (${locale})`).toBe(1);
  return found[0];
}

function isSelected(element: HTMLElement): boolean {
  if (element instanceof HTMLInputElement) return element.checked;
  return ["aria-selected", "aria-checked", "aria-pressed"].some(
    (attribute) => element.getAttribute(attribute) === "true",
  );
}

/** Space on a control, as a browser handles it: keys, then a native click. */
async function pressSpace(element: HTMLElement): Promise<void> {
  element.focus();
  const down = new KeyboardEvent("keydown", {
    key: " ",
    code: "Space",
    bubbles: true,
    cancelable: true,
  });
  element.dispatchEvent(down);
  const up = new KeyboardEvent("keyup", {
    key: " ",
    code: "Space",
    bubbles: true,
    cancelable: true,
  });
  element.dispatchEvent(up);
  const native = element.tagName === "BUTTON" || element.tagName === "INPUT";
  if (native && !down.defaultPrevented && !up.defaultPrevented) element.click();
  await settle();
}

const CHART_NAME = {
  en: /pomodoros per day/i,
  es: /pomodoros por día/i,
} as const;
const TODAY_WORD = { en: /\btoday\b/i, es: /\bhoy\b/i } as const;

/** The chart's text alternative: each day's label and count, in order. */
function chartDays(
  shell: Shell,
  locale: Locale = "en",
): { label: string; count: number }[] {
  const candidates = [
    ...mainArea(shell).querySelectorAll<HTMLElement>("table, ul, ol"),
  ].filter((element) => {
    const caption = element.querySelector("caption")?.textContent ?? "";
    const name = `${labelOf(element)} ${caption}`;
    return CHART_NAME[locale].test(name) && readableText(element) !== "";
  });
  expect(
    candidates.length,
    `one list or table named ${String(CHART_NAME[locale])}, the chart's text alternative`,
  ).toBe(1);
  const container = candidates[0];
  const rows =
    container.tagName === "TABLE"
      ? [...container.querySelectorAll("tr")].filter(
          (row) => row.querySelector("td") !== null,
        )
      : [...container.querySelectorAll(":scope > li")];
  return rows.map((row) => {
    const text = readableText(row);
    const numbers = text.match(/\d+/g) ?? [];
    expect(
      numbers.length,
      `the entry "${text}" ends with its count`,
    ).toBeGreaterThan(0);
    const last = numbers[numbers.length - 1];
    const at = text.lastIndexOf(last);
    return {
      label: `${text.slice(0, at)}${text.slice(at + last.length)}`.trim(),
      count: Number(last),
    };
  });
}

function expectChart(
  shell: Shell,
  counts: number[],
  locale: Locale = "en",
): void {
  const days = chartDays(shell, locale);
  expect(
    days.map((day) => day.count),
    "one count per day, oldest first",
  ).toEqual(counts);
  expect(days[days.length - 1].label, "the last day is today").toMatch(
    TODAY_WORD[locale],
  );
  expect(
    new Set(days.map((day) => day.label)).size,
    "each entry names its own day",
  ).toBe(days.length);
}

function rangesAsked(): unknown[] {
  return tauri.argsOf("gethistory").map((args) => args?.range);
}

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
  freezeClock(NOW);
});

afterEach(() => {
  cleanupShell();
  focusManager.setFocused(undefined);
  localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// --- AC-1, AC-2: range, totals and the chart ----------------------------------

describe("totals and pomodoros per day (T-3.10, AC-1 and AC-2)", () => {
  it("seven_days_is_the_default_and_shows_the_totals_of_today_and_the_six_days_before", async () => {
    serveHistory();
    const shell = await openHistory();

    await waitFor(() => {
      expect(isSelected(rangeControl(shell, 7)), "7 days is selected").toBe(
        true,
      );
      expect(isSelected(rangeControl(shell, 30)), "30 days is not").toBe(false);
      expect(rangesAsked()).toContain("week");
      expectStat(shell, TOTALS.en.pomodoros, "10");
      expectStat(shell, TOTALS.en.focus, "5 h 19 min");
      expectStat(shell, TOTALS.en.blocked, "21");
    });
  });

  it("the_chart_lists_each_day_oldest_first_with_its_count_and_today_last", async () => {
    serveHistory();
    const shell = await openHistory();

    await waitFor(() => expectChart(shell, [5, 0, 0, 0, 2, 0, 3]));
  });

  it("thirty_days_chosen_with_the_keyboard_shows_the_totals_and_days_of_the_month", async () => {
    serveHistory();
    const shell = await openHistory();
    await waitFor(() => expectStat(shell, TOTALS.en.pomodoros, "10"));

    await pressSpace(rangeControl(shell, 30));

    const month = Array.from({ length: 30 }, () => 0);
    month[5] = 2; // Fri 20 November
    month[22] = 2; // Mon 7 December
    month[23] = 5;
    month[27] = 2;
    month[29] = 3; // today
    await waitFor(() => {
      expect(isSelected(rangeControl(shell, 30)), "30 days is selected").toBe(
        true,
      );
      expect(isSelected(rangeControl(shell, 7)), "7 days no longer is").toBe(
        false,
      );
      expect(rangesAsked()).toContain("month");
      expectStat(shell, TOTALS.en.pomodoros, "14");
      expectStat(shell, TOTALS.en.focus, "6 h 59 min");
      expectStat(shell, TOTALS.en.blocked, "26");
      expectChart(shell, month);
    });
  });

  it("blocked_attempts_are_counted_across_pages_of_block_events", async () => {
    // 130 attempts today, then 20 before the range: two pages of 100.
    const events: BlockEvent[] = [
      ...Array.from({ length: 130 }, (_, i) => ({
        at_unix_ms: NOW.getTime() - (i + 1) * 5 * MINUTE,
        kind: "site" as const,
        target: "youtube.com",
      })),
      ...Array.from({ length: 20 }, (_, i) => ({
        at_unix_ms: local(DEC, 6, 12) - i * MINUTE,
        kind: "site" as const,
        target: "youtube.com",
      })),
    ];
    serveHistory({ events });
    const shell = await openHistory();

    await waitFor(() => {
      expectStat(shell, TOTALS.en.blocked, "130");
      expect(tauri.count("getblockevents")).toBeGreaterThanOrEqual(2);
    });
  });

  it("chart_tooltips_are_never_built_from_html_strings", () => {
    // shadcn-vue's chart/utils.ts renders tooltips to an HTML string; the
    // app's own code must not, nor put any string into the DOM as markup.
    const src = join(
      dirname(fileURLToPath(import.meta.url)),
      "..",
      "..",
      "src",
    );
    const files: string[] = [];
    const walk = (dir: string): void => {
      for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) walk(path);
        else if (/\.(?:vue|ts)$/.test(name) && !name.endsWith(".spec.ts"))
          files.push(path);
      }
    };
    for (const dir of ["pages", "components", "composables", "lib"])
      walk(join(src, dir));
    const own = files.filter(
      (path) => !/[\\/]components[\\/]ui[\\/]/.test(path),
    );
    const offending = own.filter((path) => {
      const code = readFileSync(path, "utf8");
      return (
        /componentToString|v-html|innerHTML|outerHTML|insertAdjacentHTML/.test(
          code,
        ) ||
        (/@unovis/.test(code) && /:(?:template|triggers)=/.test(code))
      );
    });
    expect(offending, "files that build markup from strings").toEqual([]);
  });
});

// --- AC-3: most attempted -----------------------------------------------------

describe("most attempted targets (T-3.10, AC-3)", () => {
  it("most_attempted_shows_the_top_five_targets_of_the_range_with_their_counts", async () => {
    serveHistory();
    const shell = await openHistory();

    const inOrder = new RegExp(
      ATTEMPTS.slice(0, 5)
        .map(
          ([target, , count]) =>
            `${escapeRegExp(target)}[^\\d]{0,30}?\\b${count}\\b`,
        )
        .join(".*?"),
    );
    await waitFor(() => {
      const text = readableText(mainArea(shell));
      expect(text, "the top five, most first, each with its count").toMatch(
        inOrder,
      );
      expect(
        text,
        "x.com is sixth (its older attempts don't count)",
      ).not.toMatch(/(?:^|\s)x\.com\b/);
    });
  });

  it("a_target_with_markup_is_shown_as_text_and_creates_no_element", async () => {
    serveHistory();
    const shell = await openHistory();

    await waitFor(() =>
      expect(readableText(mainArea(shell))).toContain(MARKUP),
    );
    expect(
      mainArea(shell).querySelector("img"),
      "no <img> was created",
    ).toBeNull();
    expect(
      mainArea(shell).querySelector("[onerror]"),
      "no onerror attribute",
    ).toBeNull();
  });
});

// --- AC-4: loading, empty, error ----------------------------------------------

describe("loading, empty and error states (T-3.10, AC-4)", () => {
  it("while_loading_no_total_reads_zero", async () => {
    serveHistory();
    const never = (): Promise<never> => new Promise<never>(() => {});
    tauri.on("gethistory", never);
    tauri.on("getblockevents", never);
    const shell = await openHistory();

    for (const label of Object.values(TOTALS.en)) {
      expect(
        readsZero(shell, label),
        `${String(label)} doesn't read 0 while loading`,
      ).toBe(false);
    }
    const main = mainArea(shell);
    const loading =
      main.querySelector(
        '[aria-busy="true"], [role="status"], [role="progressbar"], [data-slot="skeleton"]',
      ) !== null || /\bloading\b/i.test(readableText(main));
    expect(loading, "the page shows that it is loading").toBe(true);
  });

  it("an_empty_range_shows_zero_totals_and_translated_empty_messages", async () => {
    const EMPTY = {
      en: {
        chart: /\bno (?:focus )?(?:sessions|pomodoros)\b/i,
        list: /\bno (?:blocked )?attempts\b|\bnothing (?:was )?blocked\b/i,
      },
      es: {
        chart: /(?:no hay|ningún|ninguna|sin) (?:sesiones|sesión|pomodoros?)/i,
        list: /(?:no hay|ningún|sin) (?:intentos|bloqueos)|nada bloqueado/i,
      },
    } as const;
    for (const locale of ["en", "es"] as const) {
      tauri.reset();
      serveHistory({ sessions: {}, events: [] });
      const shell = await openHistory(locale);

      await waitFor(() => {
        const text = readableText(mainArea(shell));
        expect(text, `chart empty message (${locale})`).toMatch(
          EMPTY[locale].chart,
        );
        expect(text, `most-attempted empty message (${locale})`).toMatch(
          EMPTY[locale].list,
        );
        expect(
          readsZero(shell, TOTALS[locale].pomodoros),
          `0 pomodoros (${locale})`,
        ).toBe(true);
        expect(
          readsZero(shell, TOTALS[locale].blocked),
          `0 attempts (${locale})`,
        ).toBe(true);
      });
      cleanupShell();
    }
  });

  it("a_failed_request_shows_a_translated_error_without_the_service_text", async () => {
    serveHistory();
    tauri.on("gethistory", () => {
      throw {
        code: "internal",
        message: "database is locked at C:\\keitora.db",
      };
    });
    const shell = await openHistory();

    await waitFor(() => {
      expect(readableText(mainArea(shell))).toMatch(
        /\b(?:couldn't|could not|can't|cannot|unable|failed)\b/i,
      );
    });
    const text = readableText(mainArea(shell));
    expect(text, "no raw service text").not.toMatch(
      /database is locked|keitora\.db/i,
    );
    expect(
      readsZero(shell, TOTALS.en.pomodoros),
      "no misleading 0 pomodoros",
    ).toBe(false);
  });
});

// --- AC-5: refresh --------------------------------------------------------------

describe("refreshing (T-3.10, AC-5)", () => {
  it("a_session_ending_reloads_the_history", async () => {
    const data = serveHistory();
    const shell = await openHistory();
    await waitFor(() => expectStat(shell, TOTALS.en.pomodoros, "10"));

    tauri.emit({ type: "state_changed", state: FOCUS_STATE });
    await settle();
    data.sessions.week = [session(local(DEC, 14, 11), 50), ...WEEK];
    tauri.emit({
      type: "state_changed",
      state: {
        ...IDLE_STATE,
        preset: null,
        started_at_unix_ms: null,
        session_remaining_ms: null,
      },
    });

    await waitFor(() => {
      expectStat(shell, TOTALS.en.pomodoros, "12");
      expectStat(shell, TOTALS.en.focus, "6 h 9 min");
    });
  });

  it("a_blocked_attempt_reloads_the_blocked_attempts", async () => {
    const data = serveHistory();
    const shell = await openHistory();
    await waitFor(() => expectStat(shell, TOTALS.en.blocked, "21"));

    const attempt: BlockEvent = {
      at_unix_ms: NOW.getTime() - 1000,
      kind: "app",
      target: "Steam",
    };
    data.events = [attempt, ...data.events];
    tauri.emit({ type: "target_blocked", event: attempt });

    await waitFor(() => expectStat(shell, TOTALS.en.blocked, "22"));
  });
});

// --- AC-6, AC-7: today on the Timer page, Spanish ---------------------------------

describe("today on the Timer page, and Spanish (T-3.10, AC-6 and AC-7)", () => {
  it("the_idle_timer_page_shows_todays_pomodoros_focus_time_and_blocked_attempts", async () => {
    serveHistory();
    const shell = await mountShell();
    await goTo(shell, TIMER_PAGE);
    await settle();

    await waitFor(() => {
      expect(rangesAsked()).toContain("today");
      expectStat(shell, TODAY_CARDS.en.pomodoros, "3");
      expectStat(shell, TODAY_CARDS.en.focus, "1 h 15 min");
      expectStat(shell, TODAY_CARDS.en.blocked, "7");
    });
  });

  it("the_history_page_and_the_today_cards_read_in_spanish", async () => {
    serveHistory();
    const shell = await openHistory("es");

    await waitFor(() => {
      expect(isSelected(rangeControl(shell, 7, "es"))).toBe(true);
      rangeControl(shell, 30, "es");
      expectStat(shell, TOTALS.es.pomodoros, "10");
      expectStat(shell, TOTALS.es.focus, "5 h 19 min");
      expectStat(shell, TOTALS.es.blocked, "21");
      expectChart(shell, [5, 0, 0, 0, 2, 0, 3], "es");
      expect(readableText(mainArea(shell))).toMatch(/más intentados/i);
    });
    expect(readableText(mainArea(shell)), "no English left").not.toMatch(
      /\b(?:today|days|focus time|blocked attempts|most attempted|per day)\b/i,
    );

    await goTo(shell, TIMER_PAGE);
    await waitFor(() => {
      expectStat(shell, TODAY_CARDS.es.pomodoros, "3");
      expectStat(shell, TODAY_CARDS.es.focus, "1 h 15 min");
      expectStat(shell, TODAY_CARDS.es.blocked, "7");
    });
  });
});
