// SPDX-License-Identifier: MIT OR Apache-2.0

import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, describe, expect, it, vi } from "vitest";
import { defineComponent, h, nextTick } from "vue";

import { createAppI18n } from "@/i18n";
import { usePreferencesStore } from "@/stores/preferences";

const hoisted = vi.hoisted(() => ({
  setNotificationTexts: vi.fn(),
}));
vi.mock("@/services/ipc", () => ({
  setNotificationTexts: hoisted.setNotificationTexts,
}));

import { useNotifications } from "./useNotifications";

function mountWithNotifications(locale: "en" | "es") {
  const i18n = createAppI18n(locale);
  const pinia = createPinia();
  setActivePinia(pinia);
  const wrapper = mount(
    defineComponent({
      setup() {
        useNotifications();
        return () => h("div");
      },
    }),
    { global: { plugins: [i18n, pinia] } },
  );
  return { wrapper, i18n };
}

afterEach(() => {
  localStorage.clear();
});

describe("useNotifications", () => {
  it("sends the texts with {app} kept for Rust, and the default alarm", () => {
    hoisted.setNotificationTexts.mockReset().mockResolvedValue(undefined);
    const { wrapper } = mountWithNotifications("en");

    expect(hoisted.setNotificationTexts).toHaveBeenCalledTimes(1);
    expect(hoisted.setNotificationTexts).toHaveBeenCalledWith(
      expect.objectContaining({
        short_break_title: "Short break",
        app_blocked_body: "{app} was closed: it's blocked during this session.",
      }),
      "alarm_clock",
    );
    wrapper.unmount();
  });

  it("sends them again when the language or the alarm changes", async () => {
    hoisted.setNotificationTexts.mockReset().mockResolvedValue(undefined);
    const { wrapper, i18n } = mountWithNotifications("en");

    i18n.global.locale.value = "es";
    await nextTick();
    expect(hoisted.setNotificationTexts).toHaveBeenLastCalledWith(
      expect.objectContaining({ short_break_title: "Descanso corto" }),
      "alarm_clock",
    );

    usePreferencesStore().setAlarm("none");
    await nextTick();
    expect(hoisted.setNotificationTexts).toHaveBeenCalledTimes(3);
    expect(hoisted.setNotificationTexts).toHaveBeenLastCalledWith(
      expect.objectContaining({ short_break_title: "Descanso corto" }),
      "none",
    );
    wrapper.unmount();
  });

  it("ignores a refusal from Rust", async () => {
    hoisted.setNotificationTexts
      .mockReset()
      .mockRejectedValue({ code: "validation", field: "texts.focus_title" });

    const { wrapper } = mountWithNotifications("en");
    await nextTick();

    expect(hoisted.setNotificationTexts).toHaveBeenCalledTimes(1);
    wrapper.unmount();
  });
});
