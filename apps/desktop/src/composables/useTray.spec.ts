// SPDX-License-Identifier: MIT OR Apache-2.0

import { mount } from "@vue/test-utils";
import { describe, expect, it, vi } from "vitest";
import { defineComponent, h, nextTick } from "vue";

import { createAppI18n } from "@/i18n";

const hoisted = vi.hoisted(() => ({
  setTrayTexts: vi.fn(),
}));
vi.mock("@/services/ipc", () => ({ setTrayTexts: hoisted.setTrayTexts }));

import { useTray } from "./useTray";

function mountWithTray(locale: "en" | "es") {
  const i18n = createAppI18n(locale);
  const wrapper = mount(
    defineComponent({
      setup() {
        useTray();
        return () => h("div");
      },
    }),
    { global: { plugins: [i18n] } },
  );
  return { wrapper, i18n };
}

describe("useTray", () => {
  it("sends the tooltip templates with the placeholders the tray fills in", () => {
    hoisted.setTrayTexts.mockReset().mockResolvedValue(undefined);
    const { wrapper } = mountWithTray("en");

    expect(hoisted.setTrayTexts).toHaveBeenCalledTimes(1);
    expect(hoisted.setTrayTexts).toHaveBeenCalledWith({
      open: "Open Keitora",
      stop: "Stop session",
      quit: "Quit Keitora",
      focus: "Focus",
      short_break: "Short break",
      long_break: "Long break",
      tooltip: "Keitora: {phase} · {time}",
      tooltip_paused: "Keitora: {phase} · {time} (paused)",
      tooltip_idle: "Keitora: no session",
    });
    wrapper.unmount();
  });

  it("sends the texts again when the language changes, and not otherwise", async () => {
    hoisted.setTrayTexts.mockReset().mockResolvedValue(undefined);
    const { wrapper, i18n } = mountWithTray("en");

    i18n.global.locale.value = "es";
    await nextTick();

    expect(hoisted.setTrayTexts).toHaveBeenCalledTimes(2);
    expect(hoisted.setTrayTexts).toHaveBeenLastCalledWith(
      expect.objectContaining({
        stop: "Detener sesión",
        tooltip: "Keitora: {phase} · quedan {time}",
      }),
    );
    wrapper.unmount();
  });

  it("ignores a refusal from the tray", async () => {
    hoisted.setTrayTexts
      .mockReset()
      .mockRejectedValue({ code: "validation", field: "texts.open" });

    const { wrapper } = mountWithTray("en");
    await nextTick();

    expect(hoisted.setTrayTexts).toHaveBeenCalledTimes(1);
    wrapper.unmount();
  });
});
