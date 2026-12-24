// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-5.6, desktop half: the Settings switch for the
// service's optional "block Task Manager and service management tools
// during strict sessions". Test depth: standard. What the service does
// with it is in crates/keitora-service/tests/acceptance_t5_6*.rs; the
// protocol's field in crates/keitora-ipc/tests/acceptance_t5_6.rs.
//
//  - DS-1 a labelled switch on the Settings page, reachable with the
//    keyboard, off by default (a service that doesn't send the field reads
//    off), described by a short text saying it applies from the next strict
//    session; turning it on sends update_settings once with the stored
//    default preset and `block_system_tools: true`, and nothing is kept in
//    the webview
//      the_switch_is_off_by_default_and_turning_it_on_sends_the_setting
//  - DS-2 a stored value on shows the switch on, in Spanish too; strict mode
//    doesn't lock it (settings only shape later sessions); saving the Timer
//    card keeps the setting instead of turning it off
//      the_switch_shows_the_stored_value_works_in_a_strict_session_and_save_keeps_it
//  - DS-3 when the service refuses the change, a message says so (not the
//    raw code) and the switch shows the stored value again
//      a_refused_change_shows_a_message_and_the_switch_goes_back
//  - DS-4 the frontend's `Settings` type carries the field, optional, as
//    the generated bindings describe it (checked by `pnpm typecheck`)
//      the_settings_type_carries_block_system_tools_as_an_optional_boolean
//
// Contract (QA's choices; the rest is the developer's):
//
// - The switch is a `switch` on the Settings page whose label mentions Task
//   Manager (en "Task Manager", es "Administrador de tareas"); its
//   aria-describedby text mentions the next strict session (en "next strict
//   session", es "próxima sesión estricta").
// - A change of the switch is sent at once with update_settings (no Save
//   button), with the default preset the service last answered.
// - The Timer card's Save button sends the stored value of the switch along
//   with the new preset.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";
import type { Settings } from "@/services/types";

import { PRESET, eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  cleanupShell,
  goTo,
  mainArea,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  CLASSIC,
  CUSTOM,
  RUNNING_STATES,
  controlsNamed,
  isDisabled,
  isOn,
  serveService,
  settle,
  snapshotText,
  textAddedSince,
  type Preset,
} from "./support/t3-4-timer";
import { settingsField, typeInto } from "./support/t5-6-settings-form";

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

const TEXTS = {
  en: {
    label: /\btask manager\b/i,
    description: /\bnext strict session\b/i,
    focus: /\bfocus\b/i,
    save: /^save\b/i,
  },
  es: {
    label: /\badministrador de tareas\b/i,
    description: /\bpróxima sesión estricta\b/i,
    focus: /\benfoque\b/i,
    save: /^guardar\b/i,
  },
} as const satisfies Record<Locale, Record<string, RegExp>>;

/** A message key shown instead of its translation, e.g. `settings.x.y`. */
const MESSAGE_KEY = /\b[a-z]\w*\.[a-z]\w*\.\w+/i;

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
});

afterEach(() => {
  cleanupShell();
  localStorage.clear();
  vi.restoreAllMocks();
});

/**
 * Serves the app with `stored` as the service's settings: get_settings
 * answers what update_settings last stored.
 */
function serveSettings(stored: unknown, state?: unknown): void {
  serveService(state === undefined ? {} : { state });
  tauri.on("settraytexts", () => null);
  tauri.on("setnotificationtexts", () => null);
  let current = stored;
  tauri.on("getsettings", () => current);
  tauri.on("updatesettings", (args) => {
    current = args?.settings;
    return null;
  });
}

async function openSettings(locale: Locale = "en"): Promise<Shell> {
  const shell = await mountShell({ locale });
  await goTo(shell, SETTINGS_PAGE);
  await settle();
  return shell;
}

/** The Settings page's switch for the system tools. */
function toolsSwitch(shell: Shell, locale: Locale = "en"): HTMLElement {
  const found = controlsNamed(mainArea(shell), "switch", TEXTS[locale].label);
  expect(
    found,
    `the Settings page has one switch labeled ${String(TEXTS[locale].label)}`,
  ).toHaveLength(1);
  return found[0];
}

/** The text of the elements that describe `element`. */
function descriptionOf(element: HTMLElement): string {
  return (element.getAttribute("aria-describedby") ?? "")
    .split(/\s+/)
    .filter((id) => id !== "")
    .map((id) => document.getElementById(id)?.textContent?.trim() ?? "")
    .join(" ");
}

/** The settings of every update_settings sent so far. */
function sentSettings(): unknown[] {
  return tauri.argsOf("updatesettings").map((args) => args?.settings);
}

describe("block system tools during strict sessions (T-5.6)", () => {
  it("the_switch_is_off_by_default_and_turning_it_on_sends_the_setting", async () => {
    // A service that doesn't send the field: off.
    serveSettings({ default_preset: CUSTOM });
    const shell = await openSettings();

    const toggle = toolsSwitch(shell);
    await eventually(() => {
      expect(isOn(toolsSwitch(shell)), "off by default").toBe(false);
    });
    expect(isDisabled(toggle), "it can be used").toBe(false);
    expect(
      toggle.getAttribute("tabindex"),
      "it is reachable with the keyboard",
    ).not.toBe("-1");
    expect(toggle.getAttribute("aria-labelledby"), "labelled").toBeTruthy();
    const described = descriptionOf(toggle);
    expect(described, "says when it applies").toMatch(TEXTS.en.description);
    expect(described, "translated, not a message key").not.toMatch(MESSAGE_KEY);
    const stored = localStorage.length;

    toolsSwitch(shell).click();
    await settle();

    await eventually(() => {
      expect(sentSettings(), "sent once, with the stored preset").toEqual([
        { default_preset: CUSTOM, block_system_tools: true },
      ]);
      expect(isOn(toolsSwitch(shell)), "now on").toBe(true);
    });
    expect(localStorage.length, "nothing kept in the webview").toBe(stored);
  });

  it("the_switch_shows_the_stored_value_works_in_a_strict_session_and_save_keeps_it", async () => {
    serveSettings(
      { default_preset: CLASSIC, block_system_tools: true },
      RUNNING_STATES["strict focus"],
    );
    const shell = await openSettings("es");

    await eventually(() => {
      expect(isOn(toolsSwitch(shell, "es")), "on, as stored").toBe(true);
      expect(settingsField(shell, TEXTS.es.focus).value).toBe("25");
    });
    expect(
      isDisabled(toolsSwitch(shell, "es")),
      "strict mode doesn't lock it",
    ).toBe(false);
    expect(descriptionOf(toolsSwitch(shell, "es"))).toMatch(
      TEXTS.es.description,
    );

    await typeInto(settingsField(shell, TEXTS.es.focus), "50");
    const save = controlsNamed(mainArea(shell), "button", TEXTS.es.save);
    expect(save, "one Save button").toHaveLength(1);
    save[0].click();
    await settle();

    await eventually(() => {
      expect(sentSettings(), "the new preset, and the setting kept on").toEqual(
        [
          {
            default_preset: { ...CLASSIC, focus_min: 50 } satisfies Preset,
            block_system_tools: true,
          },
        ],
      );
    });
    expect(isOn(toolsSwitch(shell, "es")), "still on").toBe(true);
  });

  it("a_refused_change_shows_a_message_and_the_switch_goes_back", async () => {
    serveSettings({ default_preset: CLASSIC, block_system_tools: false });
    tauri.on("updatesettings", () => {
      throw { code: "service_unavailable" };
    });
    const shell = await openSettings();
    await eventually(() => {
      expect(isOn(toolsSwitch(shell)), "off, as stored").toBe(false);
    });
    const before = snapshotText();

    toolsSwitch(shell).click();
    await settle();

    await eventually(() => {
      expect(tauri.count("updatesettings"), "asked once").toBe(1);
      expect(isOn(toolsSwitch(shell)), "back to what is stored").toBe(false);
      expect(textAddedSince(before), "a message appears").not.toBe("");
    });
    const message = textAddedSince(before);
    expect(message, "not the raw code").not.toMatch(/service_unavailable/);
    expect(message, "translated, not a message key").not.toMatch(MESSAGE_KEY);
  });

  it("the_settings_type_carries_block_system_tools_as_an_optional_boolean", () => {
    // Type checks, enforced by `pnpm typecheck`; inert at run time.
    const on = {
      default_preset: PRESET,
      block_system_tools: true,
    } satisfies Settings;
    const withoutIt = { default_preset: PRESET } satisfies Settings;
    const text = { default_preset: PRESET, block_system_tools: "yes" };
    // @ts-expect-error -- the setting is a boolean, never a string
    const wrong: Settings = text;
    expect([on, withoutIt, wrong]).toHaveLength(3);
  });
});
