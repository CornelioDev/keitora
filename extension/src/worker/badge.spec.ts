// SPDX-License-Identifier: MIT OR Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { contrast, resolve } from "../../tests/support/contrast";
import type { SessionView } from "../popup/session-state";

import { BADGE_COLORS, SessionBadge, minutesLeft } from "./badge";

const NOW = 1_000_000;
const FOCUS: SessionView = {
  phase: "focus",
  cycle: 1,
  cycles: 4,
  remainingMs: 25 * 60_000,
  asOf: NOW,
  paused: false,
};

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
});

afterEach(() => {
  vi.useRealTimers();
});

function fakeAction() {
  return {
    setBadgeText: vi.fn(() => Promise.resolve()),
    setBadgeBackgroundColor: vi.fn(() => Promise.resolve()),
    setBadgeTextColor: vi.fn(() => Promise.resolve()),
  };
}

describe("minutesLeft", () => {
  it.each([
    [25 * 60_000, 25],
    [24 * 60_000 + 1, 25],
    [24 * 60_000, 24],
    [60_000, 1],
    [1, 1],
    [0, 1],
  ])("of %d ms is %d", (remainingMs, minutes) => {
    expect(minutesLeft({ ...FOCUS, remainingMs }, NOW)).toBe(minutes);
  });
});

describe("the badge", () => {
  it("is written once a minute, with one timer that ends with the last", () => {
    const action = fakeAction();
    const badge = new SessionBadge(action);
    badge.show({ status: "session", session: FOCUS });
    badge.show({ status: "session", session: FOCUS });
    expect(vi.getTimerCount()).toBe(1);
    action.setBadgeText.mockClear();

    vi.advanceTimersByTime(59_999);
    expect(action.setBadgeText).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(action.setBadgeText.mock.calls).toEqual([[{ text: "24" }]]);

    vi.advanceTimersByTime(60 * 60_000);
    expect(action.setBadgeText).toHaveBeenCalledTimes(24);
    expect(action.setBadgeText).toHaveBeenLastCalledWith({ text: "1" });
    expect(vi.getTimerCount()).toBe(0);
  });

  it("changes colour only with the phase or a pause", () => {
    const action = fakeAction();
    const badge = new SessionBadge(action);
    for (const change of [
      {},
      { remainingMs: 60_000 },
      { paused: true },
      { phase: "short_break" as const },
      { phase: "long_break" as const },
    ]) {
      badge.show({ status: "session", session: { ...FOCUS, ...change } });
    }

    expect(action.setBadgeBackgroundColor.mock.calls).toEqual([
      [{ color: BADGE_COLORS.focus }],
      [{ color: BADGE_COLORS.paused }],
      [{ color: BADGE_COLORS.break }],
    ]);
  });

  it("survives a browser that throws", () => {
    const fail = () => {
      throw new Error("no badge");
    };
    const badge = new SessionBadge({
      setBadgeText: fail,
      setBadgeBackgroundColor: fail,
      setBadgeTextColor: fail,
    });

    expect(() => {
      badge.show({ status: "session", session: FOCUS });
    }).not.toThrow();
  });

  it.each(["focus", "break", "paused"] as const)(
    "has readable text in %s",
    (name) => {
      const ratio = contrast(
        resolve({}, BADGE_COLORS.text),
        resolve({}, BADGE_COLORS[name]),
      );

      expect(ratio).toBeGreaterThanOrEqual(4.5);
    },
  );
});
