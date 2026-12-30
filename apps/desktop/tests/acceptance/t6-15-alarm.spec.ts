// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.15, frontend half: the "Alarm" select of the
// Settings page (docs/roadmap.md). Test depth: standard. What Rust does with
// the alarm is in src-tauri/tests/acceptance_t6_15.rs and acceptance_t3_12.rs,
// the commands' bindings are in t3-1-bindings.spec.ts, and
// t3-1-permissions.spec.ts keeps the capability and the CSP as they are.
//
//  - AC-1 Settings offers several sounds and none, instead of the "Sound on
//    phase change" switch, in English and Spanish
//      the_alarm_select_offers_none_and_seven_sounds_and_replaces_the_switch
//      the_alarm_reads_in_spanish
//  - AC-2 the one chosen applies at once, and is kept in the app
//      choosing_an_alarm_applies_at_once_and_is_kept_in_the_app
//      the_alarm_of_the_last_time_is_used_from_the_start (whoever had turned
//      the old switch off stays with no sound)
//  - AC-3 each sound can be played there
//      play_plays_the_chosen_alarm_and_is_unavailable_with_none
//      a_sound_that_cannot_play_leaves_the_page_working
//
// Contract (QA's choices; the rest is the developer's):
//
// - A select (role `combobox`) labeled "Alarm" (es: "Alarma"), whose options
//   are "None", "Classic alarm clock", "Two-ring alarm clock", "Soft alarm
//   clock", "Chime", "Bell", "Marimba" and "Digital" (es: "Ninguna",
//   "Despertador clásico", "Despertador de dos toques", "Despertador suave",
//   "Campanilla", "Campana", "Marimba", "Digital"), in that order, and a
//   button whose name starts with "Play" (es: "Probar"). Their ids are
//   `none`, `alarm_clock` (the default), `alarm_clock_double`,
//   `alarm_clock_soft`, `chime`, `bell`, `marimba` and `digital`.
// - The choice goes to Rust as `alarm` in `set_notification_texts`, and is
//   stored under the `localStorage` key `keitora.alarm`. The button calls
//   `play_alarm` with `{ alarm }`.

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
  choose,
  controlsNamed,
  isDisabled,
  optionTexts,
  serveService,
  settle,
  valueOf,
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

const ALARM_KEY = "keitora.alarm";
/** Where the switch that the alarm replaces was stored. */
const OLD_KEY = "keitora.soundOnPhaseChange";

const NAMES = {
  en: { alarm: /^alarm\b/i, play: /^play\b/i },
  es: { alarm: /^alarma\b/i, play: /^probar\b/i },
} as const satisfies Record<Locale, Record<string, RegExp>>;

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
  serveService();
  tauri.on("settraytexts", () => null);
  tauri.on("setnotificationtexts", () => null);
  tauri.on("updatesettings", () => null);
  tauri.on("playalarm", () => null);
});

afterEach(() => {
  cleanupShell();
  localStorage.clear();
  vi.restoreAllMocks();
});

async function openSettings(locale: Locale = "en"): Promise<Shell> {
  const shell = await mountShell({ locale });
  await goTo(shell, SETTINGS_PAGE);
  await settle();
  return shell;
}

function alarmSelect(shell: Shell, locale: Locale = "en"): HTMLElement {
  const found = controlsNamed(mainArea(shell), "combobox", NAMES[locale].alarm);
  expect(found, "the Settings page has one alarm select").toHaveLength(1);
  return found[0];
}

function playButton(shell: Shell, locale: Locale = "en"): HTMLElement {
  const found = controlsNamed(mainArea(shell), "button", NAMES[locale].play);
  expect(found, "the Settings page has one play button").toHaveLength(1);
  return found[0];
}

/** The alarm Rust was given last. */
function lastAlarm(): unknown {
  return tauri.argsOf("setnotificationtexts").at(-1)?.alarm;
}

describe("alarm (T-6.15)", () => {
  it("the_alarm_select_offers_none_and_seven_sounds_and_replaces_the_switch", async () => {
    const shell = await openSettings();

    expect(valueOf(alarmSelect(shell)), "the default").toBe(
      "Classic alarm clock",
    );
    expect(await optionTexts(alarmSelect(shell))).toEqual([
      "None",
      "Classic alarm clock",
      "Two-ring alarm clock",
      "Soft alarm clock",
      "Chime",
      "Bell",
      "Marimba",
      "Digital",
    ]);
    expect(
      controlsNamed(mainArea(shell), "switch", /\bsound\b/i),
      "the old switch is gone",
    ).toHaveLength(0);
  });

  it("the_alarm_reads_in_spanish", async () => {
    const shell = await openSettings("es");

    expect(valueOf(alarmSelect(shell, "es"))).toBe("Despertador clásico");
    expect(await optionTexts(alarmSelect(shell, "es"))).toEqual([
      "Ninguna",
      "Despertador clásico",
      "Despertador de dos toques",
      "Despertador suave",
      "Campanilla",
      "Campana",
      "Marimba",
      "Digital",
    ]);
    expect(isDisabled(playButton(shell, "es"))).toBe(false);
  });

  it("choosing_an_alarm_applies_at_once_and_is_kept_in_the_app", async () => {
    const shell = await openSettings();

    await choose(alarmSelect(shell), /^bell$/i);

    expect(valueOf(alarmSelect(shell))).toBe("Bell");
    await eventually(() => {
      expect(lastAlarm(), "given to Rust at once").toBe("bell");
    });
    expect(
      tauri.argsOf("setnotificationtexts").at(-1)?.texts,
      "with the texts",
    ).toMatchObject({ focus_title: expect.any(String) });
    expect(localStorage.getItem(ALARM_KEY), "kept in the webview").toBe("bell");
    expect(
      tauri.count("updatesettings"),
      "nothing is sent to the service",
    ).toBe(0);
  });

  it.each([
    ["the alarm chosen", { [ALARM_KEY]: "marimba" }, "marimba", "Marimba"],
    [
      "the two-ring clock chosen",
      { [ALARM_KEY]: "alarm_clock_double" },
      "alarm_clock_double",
      "Two-ring alarm clock",
    ],
    [
      "the soft clock chosen",
      { [ALARM_KEY]: "alarm_clock_soft" },
      "alarm_clock_soft",
      "Soft alarm clock",
    ],
    ["the chime chosen", { [ALARM_KEY]: "chime" }, "chime", "Chime"],
    [
      "an unknown alarm",
      { [ALARM_KEY]: "siren" },
      "alarm_clock",
      "Classic alarm clock",
    ],
    ["the old switch, off", { [OLD_KEY]: "false" }, "none", "None"],
    [
      "the old switch, on",
      { [OLD_KEY]: "true" },
      "alarm_clock",
      "Classic alarm clock",
    ],
    [
      "an alarm chosen after turning the old switch off",
      { [OLD_KEY]: "false", [ALARM_KEY]: "bell" },
      "bell",
      "Bell",
    ],
  ])(
    "the_alarm_of_the_last_time_is_used_from_the_start: %s",
    async (_what, stored, alarm, shown) => {
      for (const [key, value] of Object.entries(stored)) {
        localStorage.setItem(key, value);
      }

      const shell = await openSettings();

      expect(
        tauri.argsOf("setnotificationtexts")[0]?.alarm,
        "given to Rust from the start",
      ).toBe(alarm);
      expect(valueOf(alarmSelect(shell))).toBe(shown);
    },
  );

  it("play_plays_the_chosen_alarm_and_is_unavailable_with_none", async () => {
    const shell = await openSettings();

    expect(isDisabled(playButton(shell))).toBe(false);
    playButton(shell).click();
    await settle();
    expect(tauri.argsOf("playalarm")).toEqual([{ alarm: "alarm_clock" }]);

    await choose(alarmSelect(shell), /^digital$/i);
    const before = tauri.count("playalarm");
    playButton(shell).click();
    await settle();
    expect(tauri.argsOf("playalarm").slice(before)).toEqual([
      { alarm: "digital" },
    ]);

    await choose(alarmSelect(shell), /^none$/i);
    expect(isDisabled(playButton(shell)), "there is nothing to play").toBe(
      true,
    );
    const silent = tauri.count("playalarm");
    playButton(shell).click();
    await settle();
    expect(tauri.count("playalarm")).toBe(silent);
  });

  it("a_sound_that_cannot_play_leaves_the_page_working", async () => {
    tauri.on("playalarm", () => {
      throw { code: "internal" };
    });
    const shell = await openSettings();

    playButton(shell).click();
    await settle();

    expect(tauri.count("playalarm")).toBe(1);
    expect(mainHeading(shell)).toBe("Settings");
    await choose(alarmSelect(shell), /^marimba$/i);
    expect(valueOf(alarmSelect(shell))).toBe("Marimba");
  });
});
