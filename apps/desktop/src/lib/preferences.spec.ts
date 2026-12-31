// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  DEFAULT_PREFERENCES,
  isDarkTheme,
  localeFor,
  PREFERENCE_KEYS,
  readPreferences,
  savePreference,
} from "./preferences";

/** A `Storage` stand-in holding `items`. */
function storageWith(items: Record<string, string> = {}): Storage {
  const map = new Map(Object.entries(items));
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (key) => map.get(key) ?? null,
    key: (index) => [...map.keys()][index] ?? null,
    removeItem: (key) => map.delete(key),
    setItem: (key, value) => map.set(key, value),
  };
}

/** A storage that refuses every read and write, as a blocked one does. */
const BLOCKED: Storage = {
  length: 0,
  clear: () => {},
  getItem: () => {
    throw new DOMException("blocked", "SecurityError");
  },
  key: () => null,
  removeItem: () => {},
  setItem: () => {
    throw new DOMException("full", "QuotaExceededError");
  },
};

describe("readPreferences", () => {
  it("gives the defaults on a first start", () => {
    expect(readPreferences(storageWith())).toEqual(DEFAULT_PREFERENCES);
    expect(readPreferences(undefined)).toEqual(DEFAULT_PREFERENCES);
  });

  it("reads what savePreference stored", () => {
    const storage = storageWith();
    savePreference(storage, "language", "es");
    savePreference(storage, "theme", "dark");
    savePreference(storage, "strictByDefault", true);
    savePreference(storage, "alarm", "bell");
    savePreference(storage, "updateCheck", "off");
    savePreference(storage, "dismissedVersion", "1.2.3-beta.4");

    expect(readPreferences(storage)).toEqual({
      language: "es",
      theme: "dark",
      strictByDefault: true,
      alarm: "bell",
      updateCheck: "off",
      dismissedVersion: "1.2.3-beta.4",
    });
  });

  it("falls back to the default for each value it doesn't know", () => {
    const storage = storageWith({
      [PREFERENCE_KEYS.language]: "fr",
      [PREFERENCE_KEYS.theme]: "Dark",
      [PREFERENCE_KEYS.strictByDefault]: "yes",
      [PREFERENCE_KEYS.alarm]: "Bell",
      [PREFERENCE_KEYS.updateCheck]: "true",
      [PREFERENCE_KEYS.dismissedVersion]: "<b>9</b>",
    });

    expect(readPreferences(storage)).toEqual(DEFAULT_PREFERENCES);
  });

  it("keeps no sound for whoever had turned the old switch off", () => {
    const old = { "keitora.soundOnPhaseChange": "false" };

    expect(readPreferences(storageWith(old)).alarm).toBe("none");
    expect(
      readPreferences(
        storageWith({ ...old, [PREFERENCE_KEYS.alarm]: "digital" }),
      ).alarm,
      "an alarm chosen since counts more",
    ).toBe("digital");
    expect(
      readPreferences(storageWith({ "keitora.soundOnPhaseChange": "true" }))
        .alarm,
    ).toBe("alarm_clock");
  });

  it("keeps a stored chime, the default before the alarm clocks", () => {
    const storage = storageWith({ [PREFERENCE_KEYS.alarm]: "chime" });

    expect(readPreferences(storage).alarm).toBe("chime");
  });

  it("ignores a storage that can't be used", () => {
    expect(readPreferences(BLOCKED)).toEqual(DEFAULT_PREFERENCES);
    expect(() => {
      savePreference(BLOCKED, "theme", "dark");
    }).not.toThrow();
  });
});

describe("localeFor", () => {
  it("is the chosen locale, whatever Windows asks for", () => {
    expect(localeFor("en", ["es-ES"])).toBe("en");
    expect(localeFor("es", ["en-US"])).toBe("es");
  });

  it("is Windows' language for System", () => {
    expect(localeFor("system", ["es-MX", "en-US"])).toBe("es");
    expect(localeFor("system", ["fr-FR"])).toBe("en");
  });
});

describe("isDarkTheme", () => {
  it("follows the system for System only", () => {
    expect(isDarkTheme("system", true)).toBe(true);
    expect(isDarkTheme("system", false)).toBe(false);
    expect(isDarkTheme("dark", false)).toBe(true);
    expect(isDarkTheme("light", true)).toBe(false);
  });
});
