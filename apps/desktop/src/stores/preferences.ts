// SPDX-License-Identifier: MIT OR Apache-2.0

import { defineStore } from "pinia";
import { ref } from "vue";

import {
  readPreferences,
  savePreference,
  webStorage,
  type LanguagePreference,
  type ThemePreference,
  type UpdateCheckPreference,
} from "@/lib/preferences";
import type { Alarm } from "@/services/types";

/**
 * The Settings page's choices that stay in the app (src/lib/preferences.ts):
 * read from the webview's storage when the store is first used, and saved
 * there on every change. Nothing here is sent to the service.
 *
 * The store only keeps the choices; the app shell applies the theme, the
 * Settings page switches the language, the `ui` store follows strict by
 * default, useNotifications gives Rust the alarm, and useUpdateCheck asks for
 * new versions while the answer is "on".
 */
export const usePreferencesStore = defineStore("preferences", () => {
  const stored = readPreferences(webStorage());

  /** The app's language: System or a fixed one. */
  const language = ref<LanguagePreference>(stored.language);
  /** The app's theme: System or a fixed one. */
  const theme = ref<ThemePreference>(stored.theme);
  /** Whether the Timer page's strict switch starts on. */
  const strictByDefault = ref(stored.strictByDefault);
  /** What sounds when a phase or a session ends (useNotifications). */
  const alarm = ref<Alarm>(stored.alarm);

  /** Whether to check for new versions; null until it is answered. */
  const updateCheck = ref<UpdateCheckPreference>(stored.updateCheck);
  /** The newest version whose notice was dismissed. */
  const dismissedVersion = ref(stored.dismissedVersion);

  function setLanguage(value: LanguagePreference): void {
    language.value = value;
    savePreference(webStorage(), "language", value);
  }

  function setTheme(value: ThemePreference): void {
    theme.value = value;
    savePreference(webStorage(), "theme", value);
  }

  function setStrictByDefault(value: boolean): void {
    strictByDefault.value = value;
    savePreference(webStorage(), "strictByDefault", value);
  }

  function setAlarm(value: Alarm): void {
    alarm.value = value;
    savePreference(webStorage(), "alarm", value);
  }

  function setUpdateCheck(value: "on" | "off"): void {
    updateCheck.value = value;
    savePreference(webStorage(), "updateCheck", value);
  }

  function dismissVersion(version: string): void {
    dismissedVersion.value = version;
    savePreference(webStorage(), "dismissedVersion", version);
  }

  return {
    language,
    theme,
    strictByDefault,
    alarm,
    updateCheck,
    dismissedVersion,
    setLanguage,
    setTheme,
    setStrictByDefault,
    setAlarm,
    setUpdateCheck,
    dismissVersion,
  };
});
