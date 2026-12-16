// SPDX-License-Identifier: MIT OR Apache-2.0

// The sums the History page and the Timer page's "today" cards show, worked
// out from what `get_history` and `get_block_events` return. Pure functions:
// the caller passes the time, so they don't read the clock.

import type { BlockEvent, HistoryEntry, TargetKind } from "@/services/types";

/**
 * The ranges the app shows, and the local days each one covers: today, or
 * today and the 6 (or 29) days before. They are also the `get_history`
 * ranges the app asks for.
 */
export const RANGE_DAYS = { today: 1, week: 7, month: 30 } as const;

/** A range the app shows: today, the last 7 days or the last 30. */
export type DaysRange = keyof typeof RANGE_DAYS;

/** A run of whole local days, today last. */
export interface DayRange {
  /** Local midnight of each day, oldest first. */
  starts: number[];
  /** Local midnight after the last day: the range ends before it. */
  end: number;
}

/**
 * The last `count` local days at `now`, today included: 7 gives today and
 * the 6 days before. Days are built from the calendar date, so a day with a
 * daylight saving change is still one day (23 or 25 hours long).
 */
export function lastDays(now: Date, count: number): DayRange {
  const year = now.getFullYear();
  const month = now.getMonth();
  const day = now.getDate();
  const days = Math.max(1, Math.floor(count));
  const starts = Array.from({ length: days }, (_, index) =>
    new Date(year, month, day - (days - 1) + index).getTime(),
  );
  return { starts, end: new Date(year, month, day + 1).getTime() };
}

/** Where `at` (ms since the Unix epoch) falls in `range`: its day, or -1. */
export function dayIndex(range: DayRange, at: number): number {
  if (!(at < range.end)) return -1;
  for (let index = range.starts.length - 1; index >= 0; index -= 1) {
    if (at >= range.starts[index]) return index;
  }
  return -1;
}

/**
 * The pomodoros a session completed: its whole focus phases, its focus time
 * divided by its preset's focus length, rounded down.
 */
export function pomodorosOf(entry: HistoryEntry): number {
  const phaseMs = entry.preset.focus_min * 60_000;
  if (!(phaseMs > 0) || !(entry.focus_ms > 0)) return 0;
  return Math.floor(entry.focus_ms / phaseMs);
}

/** What the sessions of a range add up to. */
export interface SessionTotals {
  /** Pomodoros per day, oldest first, one per day of the range. */
  perDay: number[];
  /** All the pomodoros of the range. */
  pomodoros: number;
  /** All the focus time of the range, in milliseconds. */
  focusMs: number;
}

/**
 * Adds up the sessions that started in `range`, by the local day they
 * started on. Sessions outside it are left out.
 */
export function sumSessions(
  entries: readonly HistoryEntry[],
  range: DayRange,
): SessionTotals {
  const perDay = range.starts.map(() => 0);
  let pomodoros = 0;
  let focusMs = 0;
  for (const entry of entries) {
    const index = dayIndex(range, entry.started_at_unix_ms);
    if (index < 0) continue;
    const count = pomodorosOf(entry);
    perDay[index] += count;
    pomodoros += count;
    if (entry.focus_ms > 0) focusMs += entry.focus_ms;
  }
  return { perDay, pomodoros, focusMs };
}

/** The block events that happened in `range`. */
export function attemptsIn(
  events: readonly BlockEvent[],
  range: DayRange,
): BlockEvent[] {
  return events.filter((event) => dayIndex(range, event.at_unix_ms) >= 0);
}

/** A site or an application, and how many times it was blocked. */
export interface AttemptCount {
  kind: TargetKind;
  /** The pattern or the program's name, as the service recorded it. */
  target: string;
  count: number;
}

/**
 * The `limit` targets blocked most often, most first. A site and an
 * application with the same name are counted apart. Among targets with the
 * same count, the one blocked most recently comes first, given the events
 * newest first, as the service lists them.
 */
export function mostAttempted(
  events: readonly BlockEvent[],
  limit: number,
): AttemptCount[] {
  const counts = new Map<string, AttemptCount>();
  for (const event of events) {
    const key = `${event.kind}\u0000${event.target}`;
    const found = counts.get(key);
    if (found === undefined) {
      counts.set(key, { kind: event.kind, target: event.target, count: 1 });
    } else {
      found.count += 1;
    }
  }
  // `sort` is stable, so equal counts keep the order they were first seen in.
  return [...counts.values()]
    .sort((a, b) => b.count - a.count)
    .slice(0, Math.max(0, limit));
}
