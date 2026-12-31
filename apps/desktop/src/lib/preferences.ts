// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * The choices of the Settings page that stay in the app, not in the
 * service: the language, the theme, whether the Timer page starts with
 * strict mode on, the alarm, and whether to check for new versions, with the
 * last version dismissed. They live in the webview's `localStorage`, which
 * only this app reads, and are read once when the app starts.
 *
 * What is stored is treated as untrusted: a missing, unknown or malformed
 * value means the default (System, off for strict mode, the classic alarm
 * clock for the alarm, never asked about new versions), and a storage that can't be read or written is
 * ignored rather than stopping the app.
 */

import { detectLocale, SUPPORTED_LOCALES, type Locale } from "@/i18n";
import { isVersion } from "@/lib/updates";
import type { Alarm } from "@/services/types";

/** The language choices: Windows' language, or one the app has. */
export const LANGUAGE_PREFERENCES = ["system", ...SUPPORTED_LOCALES] as const;

/** A language choice of the Settings page. */
export type LanguagePreference = (typeof LANGUAGE_PREFERENCES)[number];

/** The theme choices: the operating system's theme, or a fixed one. */
export const THEME_PREFERENCES = ["system", "light", "dark"] as const;

/** A theme choice of the Settings page. */
export type ThemePreference = (typeof THEME_PREFERENCES)[number];

/** The alarms, in the order Settings offers them. */
export const ALARMS = [
  "none",
  "alarm_clock",
  "alarm_clock_double",
  "alarm_clock_soft",
  "chime",
  "bell",
  "marimba",
  "digital",
] as const satisfies readonly Alarm[];

/**
 * The answers to whether the app may check for new versions; null means it
 * was never asked.
 */
export type UpdateCheckPreference = "on" | "off" | null;

/** Every choice kept in the app. */
export interface Preferences {
  /** The app's language. */
  language: LanguagePreference;
  /** The app's theme. */
  theme: ThemePreference;
  /** Whether the Timer page's strict switch starts on. */
  strictByDefault: boolean;
  /** What sounds when a phase or a session ends. */
  alarm: Alarm;
  /** Whether the app checks for new versions. */
  updateCheck: UpdateCheckPreference;
  /** The newest version whose notice was dismissed. */
  dismissedVersion: string | null;
}

/** The choices of a first start, or of anything that can't be read. */
export const DEFAULT_PREFERENCES: Readonly<Preferences> = {
  language: "system",
  theme: "system",
  strictByDefault: false,
  alarm: "alarm_clock",
  updateCheck: null,
  dismissedVersion: null,
};

/** The `localStorage` key of each choice. */
export const PREFERENCE_KEYS: Readonly<Record<keyof Preferences, string>> = {
  language: "keitora.language",
  theme: "keitora.theme",
  strictByDefault: "keitora.strictByDefault",
  alarm: "keitora.alarm",
  updateCheck: "keitora.updateCheck",
  dismissedVersion: "keitora.dismissedVersion",
};

/**
 * Where the "Sound on phase change" switch, which the alarm replaced in
 * T-6.15, was stored: "false" if the user had turned it off.
 */
const OLD_SOUND_KEY = "keitora.soundOnPhaseChange";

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

/** Whether `value` is an alarm. */
export function isAlarm(value: unknown): value is Alarm {
  return ALARMS.some((alarm) => alarm === value);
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
 * The alarm stored in `storage`. If none was ever chosen, whoever had turned
 * the old switch off still gets no sound.
 */
function readAlarm(storage: Pick<Storage, "getItem"> | undefined): Alarm {
  const alarm = readItem(storage, PREFERENCE_KEYS.alarm);
  if (alarm === null && readItem(storage, OLD_SOUND_KEY) === "false") {
    return "none";
  }
  return isAlarm(alarm) ? alarm : DEFAULT_PREFERENCES.alarm;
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
  const updateCheck = readItem(storage, PREFERENCE_KEYS.updateCheck);
  const dismissed = readItem(storage, PREFERENCE_KEYS.dismissedVersion);
  return {
    language: isLanguagePreference(language)
      ? language
      : DEFAULT_PREFERENCES.language,
    theme: isThemePreference(theme) ? theme : DEFAULT_PREFERENCES.theme,
    strictByDefault: strict === "true",
    alarm: readAlarm(storage),
    updateCheck:
      updateCheck === "on" || updateCheck === "off" ? updateCheck : null,
    dismissedVersion: isVersion(dismissed) ? dismissed : null,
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
