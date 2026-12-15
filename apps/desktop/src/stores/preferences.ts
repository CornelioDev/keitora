// SPDX-License-Identifier: MIT OR Apache-2.0

import { defineStore } from "pinia";
import { ref } from "vue";

import {
  readPreferences,
  savePreference,
  webStorage,
  type LanguagePreference,
  type ThemePreference,
} from "@/lib/preferences";

/**
 * The Settings page's choices that stay in the app (src/lib/preferences.ts):
 * read from the webview's storage when the store is first used, and saved
 * there on every change. Nothing here is sent to the service.
 *
 * The store only keeps the choices; the app shell applies the theme, the
 * Settings page switches the language, and the `ui` store follows strict
 * by default.
 */
export const usePreferencesStore = defineStore("preferences", () => {
  const stored = readPreferences(webStorage());

  /** The app's language: System or a fixed one. */
  const language = ref<LanguagePreference>(stored.language);
  /** The app's theme: System or a fixed one. */
  const theme = ref<ThemePreference>(stored.theme);
  /** Whether the Timer page's strict switch starts on. */
  const strictByDefault = ref(stored.strictByDefault);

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

  return {
    language,
    theme,
    strictByDefault,
    setLanguage,
    setTheme,
    setStrictByDefault,
  };
});
