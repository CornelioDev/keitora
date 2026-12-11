// SPDX-License-Identifier: MIT OR Apache-2.0

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { defineComponent, h } from "vue";

import type { StartSessionRequest } from "@/services/types";

const hoisted = vi.hoisted(() => ({ startSession: vi.fn() }));
vi.mock("@/services/ipc", () => ({ startSession: hoisted.startSession }));

import { queryKeys } from "./queryKeys";
import { errorCode, useStartSession } from "./useStartSession";

const REQUEST: StartSessionRequest = {
  blocklist_id: "work",
  preset: { focus_min: 25, short_break_min: 5, long_break_min: 15, cycles: 4 },
  lock: { kind: "none" },
};

function load() {
  const queryClient = new QueryClient();
  const invalidate = vi.spyOn(queryClient, "invalidateQueries");
  let result!: ReturnType<typeof useStartSession>;
  mount(
    defineComponent({
      setup() {
        result = useStartSession();
        return () => h("div");
      },
    }),
    { global: { plugins: [[VueQueryPlugin, { queryClient }]] } },
  );
  return { result, invalidate };
}

beforeEach(() => {
  hoisted.startSession.mockReset();
});

describe("useStartSession", () => {
  it("sends the request once and fetches the state again", async () => {
    hoisted.startSession.mockResolvedValue(undefined);
    const { result, invalidate } = load();

    await result.start(REQUEST);

    expect(hoisted.startSession).toHaveBeenCalledExactlyOnceWith(REQUEST);
    expect(invalidate).toHaveBeenCalledWith({
      queryKey: queryKeys.engineState,
    });
    expect(result.pending.value).toBe(false);
    expect(result.error.value).toBeNull();
  });

  it("refuses a second start while the first is pending", async () => {
    let release!: () => void;
    hoisted.startSession.mockReturnValue(
      new Promise<void>((resolve) => {
        release = resolve;
      }),
    );
    const { result } = load();

    const first = result.start(REQUEST);
    void result.start(REQUEST);
    expect(result.pending.value).toBe(true);
    release();
    await first;

    expect(hoisted.startSession).toHaveBeenCalledTimes(1);
    expect(result.pending.value).toBe(false);
  });

  it("keeps the error's code until the next attempt", async () => {
    hoisted.startSession.mockRejectedValueOnce({ code: "service_unavailable" });
    const { result, invalidate } = load();

    await result.start(REQUEST);

    expect(result.error.value).toBe("service_unavailable");
    expect(invalidate).not.toHaveBeenCalled();

    hoisted.startSession.mockResolvedValue(undefined);
    const retry = result.start(REQUEST);
    expect(result.error.value).toBeNull();
    await retry;
    await flushPromises();
    expect(result.error.value).toBeNull();
  });
});

describe("errorCode", () => {
  it("reads the code of a service error", () => {
    expect(errorCode({ code: "internal", message: "x" })).toBe("internal");
  });

  it("reads unknown when there is no usable code", () => {
    for (const value of [
      new Error("boom"),
      "service_unavailable",
      null,
      undefined,
      { code: 7 },
      { code: "" },
    ]) {
      expect(errorCode(value)).toBe("unknown");
    }
  });
});
