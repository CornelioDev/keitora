// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.12, frontend half: the interface gives Rust the
// notifications' texts, and the Settings page has a "Sound on phase change"
// switch. Test depth: standard. Rust owns the notifications and has no
// translations, so the interface sends every text through vue-i18n, with
// the switch, through the local command `set_notification_texts` (args
// `{ texts, sound }`): when the app starts, when the language changes and
// when the switch changes. What Rust does with them is in
// src-tauri/tests/acceptance_t3_12.rs; the command's binding is in the
// amended t3-1-bindings.spec.ts; the capability stays as it is
// (t3-1-permissions.spec.ts: no `notification:*` permission).
//
//  - NS-1 on startup, the app sends the notifications' texts in its
//    language, with `{app}` kept for Rust, and `sound: true` by default
//      the_app_sends_the_notification_texts_in_english_with_sound_on_when_it_starts
//  - NS-2 when the language changes, it sends them again in the new language
//      the_app_sends_the_notification_texts_again_in_spanish_when_the_language_changes
//  - NS-3 Settings has a labeled, keyboard-reachable "Sound on phase change"
//    switch, on by default; turning it off sends `sound: false` at once,
//    keeps the choice in the app (nothing sent to the service) and in the
//    webview's storage
//      the_sound_switch_is_on_by_default_and_turning_it_off_sends_sound_off
//  - NS-4 a stored "off" is used from the start, and the switch reads in
//    Spanish
//      a_stored_sound_off_is_sent_at_startup_and_shown_off_in_spanish
//  - NS-5 if Rust refuses the texts, the app goes on working
//      the_app_keeps_working_when_the_notification_texts_are_refused
//
// Contract (QA's choices; the rest is the developer's):
//
// - `texts` has the string fields `focus_title`, `focus_body`,
//   `short_break_title`, `short_break_body`, `long_break_title`,
//   `long_break_body`, `session_complete_title`, `session_complete_body`,
//   `app_blocked_title` and `app_blocked_body`, the last one with the
//   literal placeholder `{app}` for the program's name; `sound` is a
//   boolean. The titles name what happened: in English "focus", "short
//   break", "long break", "complete" and "blocked"; in Spanish "enfoque" or
//   "concentr…", "descanso corto", "descanso largo", "complet…" and
//   "bloquead…".
// - The texts are sent from the app's component tree (src/App.vue or what
//   it renders), as for the tray (T-3.11).
// - The switch is a `switch` labeled "Sound on phase change" (es: its label
//   has "sonido") on the Settings page. Its choice is stored under the
//   `localStorage` key `keitora.soundOnPhaseChange`, as "true" or "false"
//   (ADR-0024's `keitora.*` keys, src/lib/preferences.ts); anything else
//   there means on.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  cleanupShell,
  goTo,
  mainArea,
  mainHeading,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  controlsNamed,
  isDisabled,
  isOn,
  serveService,
  settle,
} from "./support/t3-4-timer";

vi.mock("@tauri-apps/api/core", async () => {
  const { tauri: fake } = await import("./support/t3-2-tauri-fake");
  return { invoke: fake.invoke };
});
vi.mock("@tauri-apps/api/event", async () => {
  const { tauri: fake } = await import("./support/t3-2-tauri-fake");
  return { listen: fake.listen };
});
vi.mock("@tauri-apps/api/window", async () => {
  const { appWindow } = await import("./support/t3-3-shell");
  return { getCurrentWindow: () => appWindow };
});
vi.mock("@tauri-apps/api/webviewWindow", async () => {
  const { appWindow } = await import("./support/t3-3-shell");
  return { getCurrentWebviewWindow: () => appWindow };
});

const SETTINGS_PAGE = NAV_ITEMS[3];

const STORAGE_KEY = "keitora.soundOnPhaseChange";

const FIELDS = [
  "focus_title",
  "focus_body",
  "short_break_title",
  "short_break_body",
  "long_break_title",
  "long_break_body",
  "session_complete_title",
  "session_complete_body",
  "app_blocked_title",
  "app_blocked_body",
] as const;

type NotificationTexts = Record<(typeof FIELDS)[number], string>;

interface Sent {
  texts: NotificationTexts | undefined;
  sound: unknown;
}

const TITLES = {
  en: {
    focus_title: /\bfocus/i,
    short_break_title: /\bshort break\b/i,
    long_break_title: /\blong break\b/i,
    session_complete_title: /\bcomplete/i,
    app_blocked_title: /\bblocked\b/i,
  },
  es: {
    focus_title: /\b(enfoque|concentr)/i,
    short_break_title: /\bdescanso corto\b/i,
    long_break_title: /\bdescanso largo\b/i,
    session_complete_title: /\bcomplet/i,
    app_blocked_title: /\bbloquead/i,
  },
} as const satisfies Record<Locale, Record<string, RegExp>>;

const SWITCH_LABEL = {
  en: /\bsound on phase change\b/i,
  es: /\bsonido\b/i,
} as const satisfies Record<Locale, RegExp>;

/** Every `set_notification_texts` call so far, in order. */
function sent(): Sent[] {
  return tauri.argsOf("setnotificationtexts").map((args) => ({
    texts: args?.texts as NotificationTexts | undefined,
    sound: args?.sound,
  }));
}

/** Waits for a `set_notification_texts` call after the first `after`. */
async function nextSent(after: number, what: string): Promise<Sent> {
  await eventually(() => {
    expect(sent().length, what).toBeGreaterThan(after);
  });
  const last = sent().at(-1);
  expect(last, what).toBeDefined();
  return last as Sent;
}

/** Checks that `texts` is a full set of notification texts in `locale`. */
function expectTexts(
  texts: NotificationTexts | undefined,
  locale: Locale,
): void {
  expect(
    texts,
    "set_notification_texts was called with { texts }",
  ).toBeDefined();
  for (const field of FIELDS) {
    const text = texts?.[field];
    expect(typeof text, `texts.${field} is a string`).toBe("string");
    expect(text, `texts.${field} is translated, not a message key`).not.toMatch(
      /^[\w-]+(\.[\w-]+)+$/,
    );
    expect(text?.trim(), `texts.${field} isn't empty`).not.toBe("");
  }
  for (const [field, pattern] of Object.entries(TITLES[locale])) {
    expect(
      texts?.[field as keyof NotificationTexts],
      `texts.${field} (${locale})`,
    ).toMatch(pattern);
  }
  expect(
    texts?.app_blocked_body.split("{app}").length,
    "texts.app_blocked_body keeps {app} once for Rust",
  ).toBe(2);
}

/** The Settings page's sound switch. */
function soundSwitch(shell: Shell, locale: Locale = "en"): HTMLElement {
  const found = controlsNamed(mainArea(shell), "switch", SWITCH_LABEL[locale]);
  expect(
    found.length,
    `the Settings page has one switch labeled ${String(SWITCH_LABEL[locale])}`,
  ).toBe(1);
  return found[0];
}

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
  tauri.on("settraytexts", () => null);
  tauri.on("updatesettings", () => null);
});

afterEach(() => {
  cleanupShell();
  localStorage.clear();
  vi.restoreAllMocks();
});

describe("notifications (T-3.12)", () => {
  it("the_app_sends_the_notification_texts_in_english_with_sound_on_when_it_starts", async () => {
    serveService();
    tauri.on("setnotificationtexts", () => null);

    await mountShell({ locale: "en" });
    await settle();

    const first = await nextSent(0, "set_notification_texts on startup");
    expectTexts(first.texts, "en");
    expect(first.sound, "the sound is on by default").toBe(true);
  });

  it("the_app_sends_the_notification_texts_again_in_spanish_when_the_language_changes", async () => {
    serveService();
    tauri.on("setnotificationtexts", () => null);
    const shell = await mountShell({ locale: "en" });
    await settle();
    await nextSent(0, "set_notification_texts on startup");
    const before = sent().length;

    shell.i18n.global.locale.value = "es";
    await settle();

    const again = await nextSent(
      before,
      "set_notification_texts again after the language changed",
    );
    expectTexts(again.texts, "es");
    expect(again.sound, "the sound switch hasn't changed").toBe(true);
  });

  it("the_sound_switch_is_on_by_default_and_turning_it_off_sends_sound_off", async () => {
    serveService();
    tauri.on("setnotificationtexts", () => null);
    const shell = await mountShell({ locale: "en" });
    await goTo(shell, SETTINGS_PAGE);
    await settle();

    const toggle = soundSwitch(shell);
    expect(isOn(toggle), "on by default").toBe(true);
    expect(isDisabled(toggle), "it can be used").toBe(false);
    expect(
      toggle.getAttribute("tabindex"),
      "it is reachable with the keyboard",
    ).not.toBe("-1");
    await nextSent(0, "set_notification_texts on startup");
    const before = sent().length;

    toggle.click();
    await settle();

    expect(isOn(soundSwitch(shell)), "now off").toBe(false);
    const off = await nextSent(
      before,
      "set_notification_texts after the switch",
    );
    expect(off.sound, "the sound is off for Rust at once").toBe(false);
    expectTexts(off.texts, "en");
    expect(localStorage.getItem(STORAGE_KEY), "kept in the webview").toBe(
      "false",
    );
    expect(
      tauri.count("updatesettings"),
      "kept in the app, not sent to the service",
    ).toBe(0);
  });

  it("a_stored_sound_off_is_sent_at_startup_and_shown_off_in_spanish", async () => {
    localStorage.setItem(STORAGE_KEY, "false");
    serveService();
    tauri.on("setnotificationtexts", () => null);

    const shell = await mountShell({ locale: "es" });
    await settle();
    const first = await nextSent(0, "set_notification_texts on startup");
    expect(first.sound, "the stored choice is used from the start").toBe(false);
    expectTexts(first.texts, "es");

    await goTo(shell, SETTINGS_PAGE);
    await settle();
    expect(isOn(soundSwitch(shell, "es")), "the switch shows it off").toBe(
      false,
    );
  });

  it("the_app_keeps_working_when_the_notification_texts_are_refused", async () => {
    serveService();
    tauri.on("setnotificationtexts", () => {
      throw {
        code: "validation",
        field: "texts.app_blocked_body",
        kind: "invalid",
      };
    });

    const shell = await mountShell({ locale: "en" });
    await settle();

    await eventually(() => {
      expect(tauri.count("setnotificationtexts")).toBeGreaterThan(0);
    });
    await settle();
    expect(mainHeading(shell), "the Timer screen still shows").toBe("Timer");
    await goTo(shell, SETTINGS_PAGE);
    await settle();
    expect(mainHeading(shell), "the Settings page still opens").toBe(
      "Settings",
    );
  });
});
