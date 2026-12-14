// SPDX-License-Identifier: MIT OR Apache-2.0

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { defineComponent, h } from "vue";

const hoisted = vi.hoisted(() => ({ getSettings: vi.fn() }));
vi.mock("@/services/ipc", () => ({
  getSettings: hoisted.getSettings,
  updateSettings: vi.fn(),
}));

import { BUILT_IN_PRESETS } from "@/lib/presets";

import { usePresetChoice } from "./usePresetChoice";

const CUSTOM = {
  focus_min: 45,
  short_break_min: 10,
  long_break_min: 20,
  cycles: 3,
};

function load() {
  let result!: ReturnType<typeof usePresetChoice>;
  mount(
    defineComponent({
      setup() {
        result = usePresetChoice();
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
  hoisted.getSettings.mockReset();
});

describe("usePresetChoice", () => {
  it("lists the user's default first and chooses it", async () => {
    hoisted.getSettings.mockResolvedValue({ default_preset: CUSTOM });
    const choice = load();

    await vi.waitFor(() => {
      expect(choice.ready.value).toBe(true);
    });

    expect(choice.options.value.map((o) => o.key)).toEqual([
      "default",
      ...BUILT_IN_PRESETS.map((entry) => entry.id),
    ]);
    expect(choice.selected.value).toMatchObject({
      key: "default",
      isDefault: true,
      preset: CUSTOM,
    });
  });

  it("marks a built-in preset as the default instead of listing it twice", async () => {
    hoisted.getSettings.mockResolvedValue({
      default_preset: { ...BUILT_IN_PRESETS[1].preset },
    });
    const choice = load();

    await vi.waitFor(() => {
      expect(choice.ready.value).toBe(true);
    });

    expect(choice.options.value).toHaveLength(BUILT_IN_PRESETS.length);
    expect(choice.options.value.filter((o) => o.isDefault)).toEqual([
      expect.objectContaining({ key: BUILT_IN_PRESETS[1].id }),
    ]);
    expect(choice.selected.value.key).toBe(BUILT_IN_PRESETS[1].id);
  });

  it("keeps what the user picked", async () => {
    hoisted.getSettings.mockResolvedValue({ default_preset: CUSTOM });
    const choice = load();
    await vi.waitFor(() => {
      expect(choice.ready.value).toBe(true);
    });

    choice.select("classic");

    expect(choice.selected.value.key).toBe("classic");
  });

  it("falls back to the default when the pick no longer exists", async () => {
    hoisted.getSettings.mockResolvedValue({ default_preset: CUSTOM });
    const choice = load();
    await vi.waitFor(() => {
      expect(choice.ready.value).toBe(true);
    });

    choice.select("gone");

    expect(choice.selected.value.key).toBe("default");
  });

  it("offers the built-in presets when the settings can't be read", async () => {
    hoisted.getSettings.mockRejectedValue({ code: "service_unavailable" });
    const choice = load();

    expect(choice.ready.value).toBe(false);
    await vi.waitFor(() => {
      expect(choice.ready.value).toBe(true);
    });

    expect(choice.options.value.some((o) => o.isDefault)).toBe(false);
    expect(choice.selected.value.key).toBe("classic");
  });
});
