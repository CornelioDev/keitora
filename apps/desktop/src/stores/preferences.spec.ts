// SPDX-License-Identifier: MIT OR Apache-2.0

import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { nextTick } from "vue";

import { PREFERENCE_KEYS } from "@/lib/preferences";

import { usePreferencesStore } from "./preferences";
import { useUiStore } from "./ui";

beforeEach(() => {
  localStorage.clear();
  setActivePinia(createPinia());
});

afterEach(() => {
  localStorage.clear();
});

describe("usePreferencesStore", () => {
  it("starts from what the webview's storage holds", () => {
    localStorage.setItem(PREFERENCE_KEYS.theme, "light");
    localStorage.setItem(PREFERENCE_KEYS.language, "nonsense");

    const store = usePreferencesStore();

    expect(store.theme).toBe("light");
    expect(store.language).toBe("system");
    expect(store.strictByDefault).toBe(false);
  });

  it("stores every change", () => {
    const store = usePreferencesStore();

    store.setLanguage("es");
    store.setTheme("dark");
    store.setStrictByDefault(true);
    store.setAlarm("marimba");

    expect(localStorage.getItem(PREFERENCE_KEYS.language)).toBe("es");
    expect(localStorage.getItem(PREFERENCE_KEYS.theme)).toBe("dark");
    expect(localStorage.getItem(PREFERENCE_KEYS.strictByDefault)).toBe("true");
    expect(localStorage.getItem(PREFERENCE_KEYS.alarm)).toBe("marimba");
  });
});

describe("useUiStore and strict by default", () => {
  it("starts the strict switch as strict by default says", () => {
    localStorage.setItem(PREFERENCE_KEYS.strictByDefault, "true");

    expect(useUiStore().strictRequested).toBe(true);
  });

  it("follows a change of strict by default", async () => {
    const ui = useUiStore();
    const preferences = usePreferencesStore();

    preferences.setStrictByDefault(true);
    await nextTick();
    expect(ui.strictRequested).toBe(true);

    ui.setStrictRequested(false);
    preferences.setStrictByDefault(false);
    await nextTick();
    expect(ui.strictRequested).toBe(false);
    preferences.setStrictByDefault(true);
    await nextTick();
    expect(ui.strictRequested).toBe(true);
  });
});
