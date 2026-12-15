// SPDX-License-Identifier: MIT OR Apache-2.0

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { flushPromises, mount } from "@vue/test-utils";
import { defineComponent, h } from "vue";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { BlockEvent, HistoryEntry, ServiceEvent } from "@/services/types";

const hoisted = vi.hoisted(() => ({
  getHistory: vi.fn(),
  getBlockEvents: vi.fn(),
  emit: undefined as ((event: ServiceEvent) => void) | undefined,
}));
vi.mock("@/services/ipc", () => ({
  getHistory: hoisted.getHistory,
  getBlockEvents: hoisted.getBlockEvents,
  onServiceEvent: vi.fn((handler: (event: ServiceEvent) => void) => {
    hoisted.emit = handler;
    return Promise.resolve(() => undefined);
  }),
}));

import { useHistoryAttempts, useHistorySessions } from "./useHistory";

const MINUTE = 60_000;
const NOW = new Date(2026, 11, 14, 12, 0);
const PRESET = {
  focus_min: 25,
  short_break_min: 5,
  long_break_min: 15,
  cycles: 4,
};
const IDLE = {
  phase: "idle",
  cycle: 0,
  remaining_ms: 0,
  paused: false,
  lock: null,
  blocklist_id: null,
  preset: null,
  started_at_unix_ms: null,
  session_remaining_ms: null,
} as const;

function session(day: number, focusMin: number): HistoryEntry {
  return {
    started_at_unix_ms: new Date(2026, 11, day, 9).getTime(),
    blocklist_id: "work",
    preset: PRESET,
    lock: { kind: "none" },
    outcome: "completed",
    focus_ms: focusMin * MINUTE,
  };
}

function attempt(day: number, target = "youtube.com"): BlockEvent {
  return {
    at_unix_ms: new Date(2026, 11, day, 9).getTime(),
    kind: "site",
    target,
  };
}

function load<T>(use: () => T): T {
  let result!: T;
  mount(
    defineComponent({
      setup() {
        result = use();
        return () => h("div");
      },
    }),
    {
      global: {
        plugins: [
          [
            VueQueryPlugin,
            {
              queryClient: new QueryClient({
                defaultOptions: { queries: { retry: false } },
              }),
            },
          ],
        ],
      },
    },
  );
  return result;
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW);
  hoisted.getHistory.mockReset();
  hoisted.getBlockEvents.mockReset();
  hoisted.emit = undefined;
});

afterEach(() => {
  vi.useRealTimers();
});

describe("useHistorySessions", () => {
  it("reads every page of the range and adds the sessions up by day", async () => {
    hoisted.getHistory
      .mockResolvedValueOnce({ items: [session(14, 50)], next_offset: 1 })
      .mockResolvedValueOnce({ items: [session(8, 25)], next_offset: 2 })
      .mockResolvedValueOnce({ items: [session(7, 25)], next_offset: null });
    const result = load(() => useHistorySessions("week"));

    await vi.waitFor(() => expect(result.data.value).toBeDefined());
    expect(hoisted.getHistory).toHaveBeenCalledTimes(3);
    expect(hoisted.getHistory).toHaveBeenLastCalledWith("week", {
      offset: 2,
      limit: 100,
    });
    expect(result.data.value?.perDay).toEqual([1, 0, 0, 0, 0, 0, 2]);
    expect(result.data.value?.focusMs).toBe(75 * MINUTE);
  });

  it("stops at a next_offset that doesn't move forward", async () => {
    hoisted.getHistory.mockResolvedValue({
      items: [session(14, 25)],
      next_offset: 0,
    });
    const result = load(() => useHistorySessions("today"));

    await vi.waitFor(() => expect(result.data.value?.pomodoros).toBe(1));
    expect(hoisted.getHistory).toHaveBeenCalledTimes(1);
  });

  it("is read again when a session ends, not when one starts", async () => {
    hoisted.getHistory.mockResolvedValue({ items: [], next_offset: null });
    const result = load(() => useHistorySessions("week"));
    await vi.waitFor(() => expect(result.data.value).toBeDefined());
    await vi.waitFor(() => expect(hoisted.emit).toBeDefined());

    hoisted.emit?.({
      type: "state_changed",
      state: { ...IDLE, phase: "focus", cycle: 1, remaining_ms: 1000 },
    });
    await flushPromises();
    expect(hoisted.getHistory).toHaveBeenCalledTimes(1);

    hoisted.emit?.({ type: "state_changed", state: IDLE });
    await vi.waitFor(() => expect(hoisted.getHistory).toHaveBeenCalledTimes(2));
    hoisted.emit?.({ type: "session_ended", outcome: "completed" });
    await vi.waitFor(() => expect(hoisted.getHistory).toHaveBeenCalledTimes(3));
  });
});

describe("useHistoryAttempts", () => {
  it("stops at the first page with an attempt from before the range", async () => {
    hoisted.getBlockEvents
      .mockResolvedValueOnce({
        items: [attempt(14), attempt(13, "Steam")],
        next_offset: 2,
      })
      .mockResolvedValueOnce({
        items: [attempt(9), attempt(7)],
        next_offset: 4,
      });
    const result = load(() => useHistoryAttempts("week"));

    await vi.waitFor(() => expect(result.data.value).toBeDefined());
    expect(hoisted.getBlockEvents).toHaveBeenCalledTimes(2);
    expect(result.data.value).toEqual({
      total: 3,
      top: [
        { kind: "site", target: "youtube.com", count: 2 },
        { kind: "site", target: "Steam", count: 1 },
      ],
    });
  });

  it("is read again when a target is blocked", async () => {
    hoisted.getBlockEvents.mockResolvedValue({ items: [], next_offset: null });
    const result = load(() => useHistoryAttempts("today"));
    await vi.waitFor(() => expect(result.data.value).toBeDefined());
    await vi.waitFor(() => expect(hoisted.emit).toBeDefined());

    hoisted.emit?.({ type: "target_blocked", event: attempt(14) });
    await vi.waitFor(() =>
      expect(hoisted.getBlockEvents).toHaveBeenCalledTimes(2),
    );
  });
});
