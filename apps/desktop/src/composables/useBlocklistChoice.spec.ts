// SPDX-License-Identifier: MIT OR Apache-2.0

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia, type Pinia } from "pinia";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { defineComponent, h } from "vue";

const hoisted = vi.hoisted(() => ({ listBlocklists: vi.fn() }));
vi.mock("@/services/ipc", () => ({
  listBlocklists: hoisted.listBlocklists,
  upsertBlocklist: vi.fn(),
  deleteBlocklist: vi.fn(),
  onServiceEvent: () => Promise.resolve(() => {}),
}));

import { useUiStore } from "@/stores/ui";

import { useBlocklistChoice } from "./useBlocklistChoice";

const WORK = { id: "work", name: "Work", color: "#3366ff" };
const SOCIAL = { id: "social", name: "Social", color: "#ff3366" };

let pinia: Pinia;

function load() {
  let result!: ReturnType<typeof useBlocklistChoice>;
  mount(
    defineComponent({
      setup() {
        result = useBlocklistChoice();
        return () => h("div");
      },
    }),
    {
      global: {
        plugins: [
          pinia,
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

function serve(items: unknown[]): void {
  hoisted.listBlocklists.mockResolvedValue({ items, next_offset: null });
}

beforeEach(() => {
  hoisted.listBlocklists.mockReset();
  pinia = createPinia();
  setActivePinia(pinia);
});

describe("useBlocklistChoice", () => {
  it("is loading until the blocklists arrive", () => {
    hoisted.listBlocklists.mockReturnValue(new Promise(() => {}));

    expect(load().status.value).toBe("loading");
  });

  it("chooses the first blocklist when none was chosen", async () => {
    serve([WORK, SOCIAL]);
    const choice = load();

    await vi.waitFor(() => {
      expect(choice.status.value).toBe("ready");
    });
    expect(useUiStore().selectedBlocklistId).toBe("work");
    expect(choice.selected.value).toEqual(WORK);
  });

  it("keeps a choice made earlier", async () => {
    useUiStore().selectBlocklist("social");
    serve([WORK, SOCIAL]);
    const choice = load();

    await vi.waitFor(() => {
      expect(choice.selected.value).toEqual(SOCIAL);
    });
  });

  it("reports a choice that no longer exists without replacing it", async () => {
    useUiStore().selectBlocklist("deleted");
    serve([WORK]);
    const choice = load();

    await vi.waitFor(() => {
      expect(choice.status.value).toBe("missing");
    });
    expect(useUiStore().selectedBlocklistId).toBe("deleted");
    expect(choice.selected.value).toBeUndefined();

    choice.select("work");

    expect(choice.status.value).toBe("ready");
  });

  it("reports no blocklists and a list that can't be read", async () => {
    serve([]);
    const empty = load();
    await vi.waitFor(() => {
      expect(empty.status.value).toBe("empty");
    });
    expect(useUiStore().selectedBlocklistId).toBeNull();

    hoisted.listBlocklists.mockRejectedValue({ code: "service_unavailable" });
    const failed = load();
    await vi.waitFor(() => {
      expect(failed.status.value).toBe("error");
    });
  });
});
