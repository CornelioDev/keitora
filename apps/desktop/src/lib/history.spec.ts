// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import type { BlockEvent, HistoryEntry } from "@/services/types";

import {
  attemptsIn,
  dayIndex,
  lastDays,
  mostAttempted,
  pomodorosOf,
  sumSessions,
} from "./history";

const MINUTE = 60_000;
const CLASSIC = {
  focus_min: 25,
  short_break_min: 5,
  long_break_min: 15,
  cycles: 4,
};

/** A local time in December 2026, in ms since the Unix epoch. */
function dec(day: number, hour: number, minute = 0): number {
  return new Date(2026, 11, day, hour, minute).getTime();
}

function entry(
  startedAt: number,
  focusMin: number,
  focusLength = 25,
): HistoryEntry {
  return {
    started_at_unix_ms: startedAt,
    blocklist_id: "work",
    preset: { ...CLASSIC, focus_min: focusLength },
    lock: { kind: "none" },
    outcome: "stopped",
    focus_ms: focusMin * MINUTE,
  };
}

function blocked(
  at: number,
  target: string,
  kind: "site" | "app" = "site",
): BlockEvent {
  return { at_unix_ms: at, kind, target };
}

const NOW = new Date(2026, 11, 14, 12, 0);

describe("lastDays", () => {
  it("covers today and the days before it, from local midnight", () => {
    const week = lastDays(NOW, 7);
    expect(week.starts).toHaveLength(7);
    expect(week.starts[0]).toBe(dec(8, 0));
    expect(week.starts[6]).toBe(dec(14, 0));
    expect(week.end).toBe(dec(15, 0));
  });

  it("is today alone for one day, and never empty", () => {
    expect(lastDays(NOW, 1)).toEqual({ starts: [dec(14, 0)], end: dec(15, 0) });
    expect(lastDays(NOW, 0).starts).toEqual([dec(14, 0)]);
  });

  it("crosses into the previous month", () => {
    const month = lastDays(NOW, 30);
    expect(month.starts[0]).toBe(new Date(2026, 10, 15).getTime());
  });
});

describe("dayIndex", () => {
  const week = lastDays(NOW, 7);

  it("finds the local day a time falls on", () => {
    expect(dayIndex(week, dec(8, 0))).toBe(0);
    expect(dayIndex(week, dec(8, 23, 59))).toBe(0);
    expect(dayIndex(week, dec(9, 0))).toBe(1);
    expect(dayIndex(week, dec(14, 23, 59))).toBe(6);
  });

  it("leaves out times before the first day and from tomorrow on", () => {
    expect(dayIndex(week, dec(7, 23, 59))).toBe(-1);
    expect(dayIndex(week, dec(15, 0))).toBe(-1);
    expect(dayIndex(week, Number.NaN)).toBe(-1);
  });
});

describe("pomodorosOf", () => {
  it("counts whole focus phases of the session's preset", () => {
    expect(pomodorosOf(entry(0, 25))).toBe(1);
    expect(pomodorosOf(entry(0, 49))).toBe(1);
    expect(pomodorosOf(entry(0, 100))).toBe(4);
    expect(pomodorosOf(entry(0, 90, 45))).toBe(2);
  });

  it("is 0 for a session stopped during its first focus", () => {
    expect(pomodorosOf(entry(0, 24))).toBe(0);
    expect(pomodorosOf(entry(0, 0))).toBe(0);
  });

  it("is 0 for values the service never sends", () => {
    expect(pomodorosOf(entry(0, 50, 0))).toBe(0);
    expect(pomodorosOf(entry(0, -50))).toBe(0);
  });
});

describe("sumSessions", () => {
  it("adds up pomodoros by day and the focus time of the range", () => {
    const totals = sumSessions(
      [
        entry(dec(14, 10), 25),
        entry(dec(14, 8), 50),
        entry(dec(12, 16), 90, 45),
        entry(dec(10, 10), 24),
        entry(dec(8, 9), 100),
        entry(dec(7, 23), 50), // before the range
      ],
      lastDays(NOW, 7),
    );
    expect(totals.perDay).toEqual([4, 0, 0, 0, 2, 0, 3]);
    expect(totals.pomodoros).toBe(9);
    expect(totals.focusMs).toBe(289 * MINUTE);
  });

  it("is zero for every day without sessions", () => {
    expect(sumSessions([], lastDays(NOW, 3))).toEqual({
      perDay: [0, 0, 0],
      pomodoros: 0,
      focusMs: 0,
    });
  });
});

describe("attemptsIn", () => {
  it("keeps the events of the range only", () => {
    const inside = blocked(dec(13, 9), "youtube.com");
    expect(
      attemptsIn(
        [blocked(dec(15, 0), "x.com"), inside, blocked(dec(7, 22), "x.com")],
        lastDays(NOW, 7),
      ),
    ).toEqual([inside]);
  });
});

describe("mostAttempted", () => {
  it("lists the targets blocked most often, most first, up to the limit", () => {
    const events = [
      blocked(6, "Steam", "app"),
      blocked(5, "youtube.com"),
      blocked(4, "Discord", "app"),
      blocked(3, "youtube.com"),
      blocked(2, "Discord", "app"),
      blocked(1, "youtube.com"),
    ];
    expect(mostAttempted(events, 2)).toEqual([
      { kind: "site", target: "youtube.com", count: 3 },
      { kind: "app", target: "Discord", count: 2 },
    ]);
  });

  it("puts the most recently blocked first among equal counts", () => {
    const events = [blocked(2, "b.com"), blocked(1, "a.com")];
    expect(mostAttempted(events, 5).map((item) => item.target)).toEqual([
      "b.com",
      "a.com",
    ]);
  });

  it("counts a site and an app with the same name apart", () => {
    const events = [blocked(2, "steam", "app"), blocked(1, "steam", "site")];
    expect(mostAttempted(events, 5)).toHaveLength(2);
  });

  it("is empty without events or with no room", () => {
    expect(mostAttempted([], 5)).toEqual([]);
    expect(mostAttempted([blocked(1, "x.com")], 0)).toEqual([]);
  });
});
