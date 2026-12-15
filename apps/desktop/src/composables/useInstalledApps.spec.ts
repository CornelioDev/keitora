// SPDX-License-Identifier: MIT OR Apache-2.0

import { flushPromises, mount } from "@vue/test-utils";
import { defineComponent, h } from "vue";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { InstalledApp, PageRequest } from "@/services/types";

const hoisted = vi.hoisted(() => ({ listInstalledApps: vi.fn() }));
vi.mock("@/services/ipc", () => ({
  listInstalledApps: hoisted.listInstalledApps,
}));

import {
  MAX_APP_PAGES,
  listAllInstalledApps,
  useInstalledApps,
} from "./useInstalledApps";

function app(n: number): InstalledApp {
  return {
    name: `App ${n}`,
    windows_exe: `app${n}.exe`,
    path: `C:\\Apps\\app${n}.exe`,
    running: false,
  };
}

/** Serves `count` apps, `size` per page. */
function serve(count: number, size: number): void {
  hoisted.listInstalledApps.mockImplementation((page: PageRequest) => {
    const end = Math.min(page.offset + size, count);
    const items = Array.from({ length: end - page.offset }, (_, i) =>
      app(page.offset + i),
    );
    return Promise.resolve({
      items,
      next_offset: end < count ? end : null,
    });
  });
}

function offsets(): number[] {
  return hoisted.listInstalledApps.mock.calls.map(
    ([page]) => (page as PageRequest).offset,
  );
}

beforeEach(() => {
  hoisted.listInstalledApps.mockReset();
});

describe("listAllInstalledApps", () => {
  it("follows next_offset to the last page, 100 at a time", async () => {
    serve(250, 100);
    const all = await listAllInstalledApps();
    expect(all).toHaveLength(250);
    expect(offsets()).toEqual([0, 100, 200]);
    for (const [page] of hoisted.listInstalledApps.mock.calls) {
      expect((page as PageRequest).limit).toBe(100);
    }
  });

  it("stops after the page bound and keeps what it read", async () => {
    hoisted.listInstalledApps.mockImplementation((page: PageRequest) =>
      Promise.resolve({
        items: [app(page.offset)],
        next_offset: page.offset + 1,
      }),
    );
    const all = await listAllInstalledApps();
    expect(all).toHaveLength(MAX_APP_PAGES);
    expect(hoisted.listInstalledApps).toHaveBeenCalledTimes(MAX_APP_PAGES);
  });

  it("stops at a page that doesn't move forward or is empty", async () => {
    hoisted.listInstalledApps.mockResolvedValueOnce({
      items: [app(0)],
      next_offset: 0,
    });
    expect(await listAllInstalledApps()).toEqual([app(0)]);

    hoisted.listInstalledApps.mockResolvedValueOnce({
      items: [],
      next_offset: 5,
    });
    expect(await listAllInstalledApps()).toEqual([]);
    expect(hoisted.listInstalledApps).toHaveBeenCalledTimes(2);
  });

  it("stops once it is no longer wanted", async () => {
    serve(10, 1);
    let wanted = true;
    hoisted.listInstalledApps.mockImplementationOnce(() => {
      wanted = false;
      return Promise.resolve({ items: [app(0)], next_offset: 1 });
    });
    expect(await listAllInstalledApps(() => wanted)).toEqual([app(0)]);
    expect(hoisted.listInstalledApps).toHaveBeenCalledTimes(1);
  });
});

describe("useInstalledApps", () => {
  function setup() {
    let result!: ReturnType<typeof useInstalledApps>;
    const wrapper = mount(
      defineComponent({
        setup() {
          result = useInstalledApps();
          return () => h("div");
        },
      }),
    );
    return { result, wrapper };
  }

  it("loads, fails, and loads again", async () => {
    const { result } = setup();
    expect(result.status.value).toBe("idle");

    hoisted.listInstalledApps.mockRejectedValueOnce({
      code: "service_unavailable",
    });
    const failing = result.load();
    expect(result.status.value).toBe("pending");
    await failing;
    expect(result.status.value).toBe("error");

    serve(2, 100);
    await result.load();
    expect(result.status.value).toBe("success");
    expect(result.apps.value).toEqual([app(0), app(1)]);
  });

  it("drops the answer of a load that was stopped or replaced", async () => {
    const { result } = setup();
    let answer: (value: unknown) => void = () => {};
    hoisted.listInstalledApps.mockImplementationOnce(
      () => new Promise((resolve) => (answer = resolve)),
    );
    const first = result.load();
    result.stop();
    answer({ items: [app(9)], next_offset: null });
    await first;
    await flushPromises();
    expect(result.status.value).toBe("idle");
    expect(result.apps.value).toEqual([]);
  });
});
