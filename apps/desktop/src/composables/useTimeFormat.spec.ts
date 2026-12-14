// SPDX-License-Identifier: MIT OR Apache-2.0

import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import { defineComponent, h } from "vue";

import { createAppI18n, type Locale } from "@/i18n";

import { useTimeFormat } from "./useTimeFormat";

function load(locale: Locale) {
  let result!: ReturnType<typeof useTimeFormat>;
  mount(
    defineComponent({
      setup() {
        result = useTimeFormat();
        return () => h("div");
      },
    }),
    { global: { plugins: [createAppI18n(locale)] } },
  );
  return result;
}

describe("useTimeFormat", () => {
  it("writes lengths with hours only when there are any", () => {
    const { formatDuration } = load("en");

    expect(formatDuration(45)).toBe("45 min");
    expect(formatDuration(120)).toBe("2 h");
    expect(formatDuration(130)).toBe("2 h 10 min");
  });

  it("writes a time of day as each language does", () => {
    const afternoon = new Date(2026, 11, 11, 14, 10);

    expect(load("en").formatTimeOfDay(afternoon)).toMatch(/^2:10\sPM$/);
    expect(load("es").formatTimeOfDay(afternoon)).toBe("14:10");
  });

  it("tells which hour a time of day shows", () => {
    const afternoon = new Date(2026, 11, 11, 13, 5);
    const night = new Date(2026, 11, 11, 1, 5);

    expect(load("en").shownHour(afternoon)).toBe(1);
    expect(load("es").shownHour(afternoon)).toBe(13);
    expect(load("es").shownHour(night)).toBe(1);
  });
});
