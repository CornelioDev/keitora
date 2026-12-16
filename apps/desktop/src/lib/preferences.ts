// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * The choices of the Settings page that stay in the app, not in the
 * service: the language, the theme, whether the Timer page starts with
 * strict mode on, and whether a phase change plays a sound. They live in the webview's `localStorage`, which only
 * this app reads, and are read once when the app starts.
 *
 * What is stored is treated as untrusted: a missing, unknown or malformed
 * value means the default (System, off for strict mode, on for the sound), and a storage that can't be
 * read or written is ignored rather than stopping the app.
 */

import { detectLocale, SUPPORTED_LOCALES, type Locale } from "@/i18n";

/** The language choices: Windows' language, or one the app has. */
export const LANGUAGE_PREFERENCES = ["system", ...SUPPORTED_LOCALES] as const;

/** A language choice of the Settings page. */
export type LanguagePreference = (typeof LANGUAGE_PREFERENCES)[number];

/** The theme choices: the operating system's theme, or a fixed one. */
export const THEME_PREFERENCES = ["system", "light", "dark"] as const;

/** A theme choice of the Settings page. */
export type ThemePreference = (typeof THEME_PREFERENCES)[number];

/** Every choice kept in the app. */
export interface Preferences {
  /** The app's language. */
  language: LanguagePreference;
  /** The app's theme. */
  theme: ThemePreference;
  /** Whether the Timer page's strict switch starts on. */
  strictByDefault: boolean;
  /**
   * Whether a phase change, or a completed session, plays Windows'
   * notification sound.
   */
  soundOnPhaseChange: boolean;
}

/** The choices of a first start, or of anything that can't be read. */
export const DEFAULT_PREFERENCES: Readonly<Preferences> = {
  language: "system",
  theme: "system",
  strictByDefault: false,
  soundOnPhaseChange: true,
};

/** The `localStorage` key of each choice. */
export const PREFERENCE_KEYS: Readonly<Record<keyof Preferences, string>> = {
  language: "keitora.language",
  theme: "keitora.theme",
  strictByDefault: "keitora.strictByDefault",
  soundOnPhaseChange: "keitora.soundOnPhaseChange",
};

/** Whether `value` is a language choice. */
export function isLanguagePreference(
  value: unknown,
): value is LanguagePreference {
  return LANGUAGE_PREFERENCES.some((choice) => choice === value);
}

/** Whether `value` is a theme choice. */
export function isThemePreference(value: unknown): value is ThemePreference {
  return THEME_PREFERENCES.some((choice) => choice === value);
}

/**
 * The webview's `localStorage`, or `undefined` where it can't be reached
 * (reading the property itself throws when storage is blocked).
 */
export function webStorage(): Storage | undefined {
  try {
    return globalThis.localStorage;
  } catch {
    return undefined;
  }
}

/** The stored value of `key`, or null if it is missing or unreadable. */
function readItem(
  storage: Pick<Storage, "getItem"> | undefined,
  key: string,
): string | null {
  try {
    return storage?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

/**
 * The choices stored in `storage`, each one falling back to its default
 * when it is missing or isn't one the app knows.
 */
export function readPreferences(
  storage: Pick<Storage, "getItem"> | undefined,
): Preferences {
  const language = readItem(storage, PREFERENCE_KEYS.language);
  const theme = readItem(storage, PREFERENCE_KEYS.theme);
  const strict = readItem(storage, PREFERENCE_KEYS.strictByDefault);
  const sound = readItem(storage, PREFERENCE_KEYS.soundOnPhaseChange);
  return {
    language: isLanguagePreference(language)
      ? language
      : DEFAULT_PREFERENCES.language,
    theme: isThemePreference(theme) ? theme : DEFAULT_PREFERENCES.theme,
    strictByDefault: strict === "true",
    // On unless it was turned off.
    soundOnPhaseChange: sound !== "false",
  };
}

/**
 * Stores one choice. A storage that refuses it (full, or blocked) is
 * ignored: the choice still applies until the app closes.
 */
export function savePreference<K extends keyof Preferences>(
  storage: Pick<Storage, "setItem"> | undefined,
  key: K,
  value: Preferences[K],
): void {
  try {
    storage?.setItem(PREFERENCE_KEYS[key], String(value));
  } catch {
    // Nothing to undo: the choice is kept in memory only.
  }
}

/**
 * The locale for a language choice: the chosen one, or for System the one
 * `detectLocale` picks from the user's preferred `languages`.
 */
export function localeFor(
  preference: LanguagePreference,
  languages: readonly string[],
): Locale {
  return preference === "system" ? detectLocale(languages) : preference;
}

/** Whether the app is dark for a theme choice, given the system's theme. */
export function isDarkTheme(
  preference: ThemePreference,
  systemDark: boolean,
): boolean {
  return preference === "dark" || (preference === "system" && systemDark);
}
