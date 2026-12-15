// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.9, the **Settings** page. Test depth: standard.
// Criteria from the task's brief (numbered as there) and the MVP mockup
// docs/assets/mockups/07-settings.png. Keeping a choice across a restart of
// the app is in t3-9-reload.spec.ts.
//
//  - AC-1 the default preset in labeled number fields; Save sends
//    update_settings with it; out-of-range values are refused in the form
//    with a message and nothing sent; a service error shows a message and
//    keeps what the user typed
//      the_timer_fields_show_the_default_preset_and_save_sends_the_new_one
//      a_value_outside_the_limits_is_refused_with_a_message_and_nothing_is_sent
//      a_service_error_on_save_shows_a_message_and_keeps_the_typed_values
//  - AC-2 "Strict mode by default", kept in the app (nothing sent to the
//    service), turns the Timer page's strict switch on; the strict
//    confirmation still comes before a strict start
//      strict_by_default_turns_the_timer_strict_switch_on_and_the_confirmation_still_appears
//  - AC-3 System / English / Español switches the text at once; System is
//    the language Windows asks for
//      choosing_a_language_switches_the_text_at_once_and_system_follows_windows
//  - AC-4 System / Light / Dark: Light and Dark override the OS, System
//    follows it again
//      dark_and_light_override_the_os_theme
//      system_theme_follows_the_os_again
//  - AC-5 the blocking service's status, on the page and at the bottom of
//    the sidebar
//      the_service_status_reads_running_when_the_service_answers
//      the_service_status_reads_not_connected_when_ipc_fails
//  - AC-6 en and es, every control named
//      the_settings_page_reads_in_spanish_with_no_missing_translation
//      every_control_on_the_settings_page_has_an_accessible_name
//  - AC-7 the strict confirmation asks for the acknowledgment again when the
//    preset it sums up changes while it is open
//      the_acknowledgment_resets_when_the_default_preset_changes_while_the_confirmation_is_open
//    (StrictConfirmDialog already resets it since T-3.7; this test keeps
//    the whole path, settings read again to the dialog, from regressing.)
//
// Contract (QA's choices; the rest is the developer's):
//
// - The four durations are text or number fields (`<input>`, or reka-ui's
//   `NumberField`, role `spinbutton`) labeled "Focus", "Short break", "Long
//   break" and "Cycles" (es: "Enfoque", "Descanso corto", "Descanso largo",
//   "Ciclos"), as in the mockup. A value is typed by setting the field and
//   firing `input`, `change` and `blur`. A value out of range stays as typed
//   and is refused with a message; it is not silently clamped.
// - A button named "Save" (es: "Guardar") sends `update_settings`.
// - "Strict mode by default" (es: "Modo estricto por defecto") is a switch.
// - Language ("Language" / "Idioma") and theme ("Theme" / "Tema") are each
//   either a select (role `combobox`) or a radio group (role `radiogroup`
//   with `radio`s), named by their label. The options read "System",
//   "English", "Español" (es: "Sistema", "English", "Español") and "System",
//   "Light", "Dark" (es: "Sistema", "Claro", "Oscuro"). The chosen value
//   must show as the select's own text (so a select needs a rendered value).
// - The service status reads "running" / "not connected" (es: "en
//   ejecución" / "no conectado"); the sidebar is the outermost element
//   around the navigation that doesn't contain <main>.
// - Local choices live in the webview's storage, cleared before each test.
//
// Not covered here: pointer-only behavior of selects and popovers (jsdom
// misses it; checked in the running app).

import { focusManager } from "@tanstack/vue-query";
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
  setPrefersDark,
  type Shell,
} from "./support/t3-3-shell";
import {
  CLASSIC,
  CUSTOM,
  choose,
  controlsIn,
  controlsNamed,
  cyclesPattern,
  enabledStartButtons,
  isDisabled,
  isOn,
  labelOf,
  nameOf,
  readableText,
  serveService,
  settle,
  snapshotText,
  startButton,
  strictSwitch,
  textAddedSince,
  valueOf,
  type Preset,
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
const TIMER_PAGE = NAV_ITEMS[0];

/** The page's labels in each language (MVP mockup, es). */
const LABELS = {
  en: {
    focus_min: /\bfocus\b/i,
    short_break_min: /\bshort break\b/i,
    long_break_min: /\blong break\b/i,
    cycles: /\bcycles\b/i,
    save: /^save\b/i,
    strictDefault: /\bstrict mode by default\b/i,
    language: /\blanguage\b/i,
    theme: /\btheme\b/i,
    running: /\brunning\b/i,
    notConnected: /\bnot connected\b/i,
  },
  es: {
    focus_min: /\benfoque\b/i,
    short_break_min: /\bdescanso corto\b/i,
    long_break_min: /\bdescanso largo\b/i,
    cycles: /\bciclos\b/i,
    save: /^guardar\b/i,
    strictDefault: /\bmodo estricto por defecto\b/i,
    language: /\bidioma\b/i,
    theme: /\btema\b/i,
    running: /\ben ejecución\b/i,
    notConnected: /\bno conectado\b/i,
  },
} as const satisfies Record<Locale, Record<string, RegExp>>;

type Field = keyof Preset;
const FIELDS: Field[] = [
  "focus_min",
  "short_break_min",
  "long_break_min",
  "cycles",
];

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
});

afterEach(() => {
  cleanupShell();
  focusManager.setFocused(undefined);
  localStorage.clear();
  vi.restoreAllMocks();
  for (const key of ["languages", "language"]) {
    Reflect.deleteProperty(window.navigator, key);
  }
});

/**
 * Serves the app with `preset` as the default; update_settings succeeds and
 * get_settings answers what it last stored.
 */
function serveSettings(preset: Preset = CLASSIC): void {
  serveService({ defaultPreset: preset });
  let current: unknown = { default_preset: preset };
  tauri.on("getsettings", () => current);
  tauri.on("updatesettings", (args) => {
    current = args?.settings;
    return null;
  });
}

/** Starts the app on the Settings page and waits for the preset to load. */
async function openSettings(
  options: { locale?: Locale; prefersDark?: boolean } = {},
): Promise<Shell> {
  const shell = await mountShell(options);
  await goTo(shell, SETTINGS_PAGE);
  await settle();
  return shell;
}

/** The one text or number field of the page whose label matches. */
function field(
  shell: Shell,
  name: Field,
  locale: Locale = "en",
): HTMLInputElement {
  const found = controlsIn(mainArea(shell)).filter(
    (control) =>
      control instanceof HTMLInputElement &&
      ["text", "number", ""].includes(control.type) &&
      LABELS[locale][name].test(labelOf(control)),
  );
  expect(
    found,
    `the Settings page has one field labeled ${String(LABELS[locale][name])}`,
  ).toHaveLength(1);
  return found[0] as HTMLInputElement;
}

/** Types `value` into a field the way a person would, then leaves it. */
async function typeInto(input: HTMLInputElement, value: string): Promise<void> {
  input.focus();
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new Event("change", { bubbles: true }));
  input.blur();
  await settle();
}

function saveButton(shell: Shell, locale: Locale = "en"): HTMLElement {
  const found = controlsNamed(mainArea(shell), "button", LABELS[locale].save);
  expect(found, "the Settings page has one Save button").toHaveLength(1);
  return found[0];
}

function strictDefaultSwitch(shell: Shell, locale: Locale = "en"): HTMLElement {
  const found = controlsNamed(
    mainArea(shell),
    "switch",
    LABELS[locale].strictDefault,
  );
  expect(
    found,
    "the Settings page has one strict-by-default switch",
  ).toHaveLength(1);
  return found[0];
}

/** The select or radio group whose label matches. */
function choice(shell: Shell, group: RegExp): HTMLElement {
  const root = mainArea(shell);
  const found = [
    ...controlsNamed(root, "combobox", group),
    ...[...root.querySelectorAll<HTMLElement>('[role="radiogroup"]')].filter(
      (element) => group.test(labelOf(element)),
    ),
  ];
  expect(
    found,
    `the Settings page has one select or radio group named ${String(group)}`,
  ).toHaveLength(1);
  return found[0];
}

function radiosOf(group: HTMLElement): HTMLElement[] {
  return [
    ...group.querySelectorAll<HTMLElement>(
      '[role="radio"], input[type="radio"]',
    ),
  ];
}

/** Picks an option of a select or radio group. */
async function pick(
  shell: Shell,
  group: RegExp,
  option: RegExp,
): Promise<void> {
  const control = choice(shell, group);
  if (control.getAttribute("role") !== "radiogroup") {
    await choose(control, option);
    return;
  }
  const radio = radiosOf(control).find((r) => option.test(nameOf(r)));
  expect(radio, `the group offers ${String(option)}`).toBeDefined();
  (radio as HTMLElement).click();
  await settle();
}

/** What a select or radio group shows as chosen. */
function picked(shell: Shell, group: RegExp): string {
  const control = choice(shell, group);
  if (control.getAttribute("role") !== "radiogroup") return valueOf(control);
  return radiosOf(control)
    .filter((radio) => isOn(radio) || (radio as HTMLInputElement).checked)
    .map((radio) => nameOf(radio))
    .join(" ");
}

/** The sidebar: the outermost element around the nav without <main>. */
function sidebarText(shell: Shell): string {
  const main = mainArea(shell);
  let element = shell.host.querySelector("nav") as HTMLElement | null;
  expect(element, "the shell has a navigation").not.toBeNull();
  while (
    element?.parentElement !== null &&
    element?.parentElement !== undefined &&
    !element.parentElement.contains(main)
  ) {
    element = element.parentElement;
  }
  return readableText(element as HTMLElement);
}

function isDark(): boolean {
  return document.documentElement.classList.contains("dark");
}

describe("timer durations and cycles (T-3.9)", () => {
  it("the_timer_fields_show_the_default_preset_and_save_sends_the_new_one", async () => {
    serveSettings(CUSTOM);
    const shell = await openSettings();

    await eventually(() => {
      for (const name of FIELDS) {
        expect(field(shell, name).value, name).toBe(String(CUSTOM[name]));
      }
    });

    await typeInto(field(shell, "focus_min"), "50");
    await typeInto(field(shell, "cycles"), "6");
    saveButton(shell).click();
    await settle();

    await eventually(() => {
      expect(tauri.argsOf("updatesettings")).toHaveLength(1);
    });
    const sent = tauri.argsOf("updatesettings")[0]?.settings as {
      default_preset: Preset;
    };
    expect(sent.default_preset).toEqual({
      ...CUSTOM,
      focus_min: 50,
      cycles: 6,
    });
  });

  it.each([
    ["focus_min", "121"],
    ["short_break_min", "31"],
    ["long_break_min", "0"],
    ["cycles", "9"],
  ] as const)(
    "a_value_outside_the_limits_is_refused_with_a_message_and_nothing_is_sent (%s = %s)",
    async (name, value) => {
      serveSettings(CLASSIC);
      const shell = await openSettings();
      await eventually(() => {
        expect(field(shell, "focus_min").value).toBe("25");
      });
      const before = snapshotText();

      await typeInto(field(shell, name), value);
      saveButton(shell).click();
      await settle();

      expect(tauri.count("updatesettings"), "nothing is sent").toBe(0);
      expect(field(shell, name).value, "the typed value stays").toBe(value);
      expect(
        textAddedSince(before),
        "a message says the value isn't accepted",
      ).not.toBe("");
    },
  );

  it("a_service_error_on_save_shows_a_message_and_keeps_the_typed_values", async () => {
    serveSettings(CLASSIC);
    tauri.on("updatesettings", () => {
      throw { code: "service_unavailable" };
    });
    const shell = await openSettings();
    await eventually(() => {
      expect(field(shell, "focus_min").value).toBe("25");
    });
    await typeInto(field(shell, "focus_min"), "50");
    const before = snapshotText();

    saveButton(shell).click();
    await settle();

    expect(tauri.count("updatesettings")).toBe(1);
    await eventually(() => {
      const added = textAddedSince(before);
      expect(added, "an error message appears").not.toBe("");
      expect(added, "the raw error code isn't shown").not.toMatch(
        /service_unavailable/,
      );
    });
    expect(field(shell, "focus_min").value, "the typed value stays").toBe("50");
  });
});

describe("strict mode by default (T-3.9)", () => {
  it("strict_by_default_turns_the_timer_strict_switch_on_and_the_confirmation_still_appears", async () => {
    serveSettings(CLASSIC);
    const shell = await openSettings();
    expect(isOn(strictDefaultSwitch(shell)), "off until turned on").toBe(false);

    strictDefaultSwitch(shell).click();
    await settle();
    expect(isOn(strictDefaultSwitch(shell))).toBe(true);
    expect(
      tauri.count("updatesettings"),
      "kept in the app, not sent to the service",
    ).toBe(0);

    await goTo(shell, TIMER_PAGE);
    await eventually(() => {
      expect(enabledStartButtons(shell)).toHaveLength(1);
      expect(isOn(strictSwitch(shell)), "the next session is strict").toBe(
        true,
      );
    });

    startButton(shell).click();
    await eventually(() => {
      const dialogs = [
        ...document.querySelectorAll<HTMLElement>('[role="alertdialog"]'),
      ].filter((dialog) => readableText(dialog) !== "");
      expect(dialogs, "the strict confirmation opens").toHaveLength(1);
    });
    expect(tauri.count("startsession"), "nothing starts without it").toBe(0);
  });
});

describe("language (T-3.9)", () => {
  it("choosing_a_language_switches_the_text_at_once_and_system_follows_windows", async () => {
    // Windows asks for Spanish, so "System" means Spanish here.
    Object.defineProperty(window.navigator, "languages", {
      configurable: true,
      get: () => Object.freeze(["es-ES"]),
    });
    Object.defineProperty(window.navigator, "language", {
      configurable: true,
      get: () => "es-ES",
    });
    serveSettings();
    const shell = await openSettings({ locale: "es" });
    expect(picked(shell, LABELS.es.language)).toMatch(/\bsistema\b/i);

    await pick(shell, LABELS.es.language, /^english\b/i);
    expect(mainHeading(shell)).toBe("Settings");
    expect(sidebarText(shell)).toMatch(/\bTimer\b/);
    expect(picked(shell, LABELS.en.language)).toMatch(/^english\b/i);

    await pick(shell, LABELS.en.language, /^system\b/i);
    expect(mainHeading(shell), "System is Windows' language").toBe("Ajustes");
    expect(sidebarText(shell)).toMatch(/\bTemporizador\b/);
  });
});

describe("theme (T-3.9)", () => {
  it("dark_and_light_override_the_os_theme", async () => {
    serveSettings();
    const shell = await openSettings({ prefersDark: false });
    expect(picked(shell, LABELS.en.theme)).toMatch(/\bsystem\b/i);

    await pick(shell, LABELS.en.theme, /^dark\b/i);
    expect(isDark(), "Dark on a light OS").toBe(true);
    expect(picked(shell, LABELS.en.theme)).toMatch(/\bdark\b/i);

    setPrefersDark(true);
    await pick(shell, LABELS.en.theme, /^light\b/i);
    expect(isDark(), "Light on a dark OS").toBe(false);
    setPrefersDark(false);
    setPrefersDark(true);
    await settle();
    expect(isDark(), "Light stays when the OS changes").toBe(false);
  });

  it("system_theme_follows_the_os_again", async () => {
    serveSettings();
    const shell = await openSettings({ prefersDark: true });
    await pick(shell, LABELS.en.theme, /^light\b/i);
    expect(isDark()).toBe(false);

    await pick(shell, LABELS.en.theme, /^system\b/i);
    expect(isDark(), "System on a dark OS").toBe(true);
    setPrefersDark(false);
    await settle();
    expect(isDark(), "and follows it when it changes").toBe(false);
  });
});

describe("the blocking service's status (T-3.9)", () => {
  it("the_service_status_reads_running_when_the_service_answers", async () => {
    serveSettings();
    const shell = await openSettings();

    await eventually(() => {
      const page = readableText(mainArea(shell));
      expect(page).toMatch(/\bblocking service\b/i);
      expect(page).toMatch(LABELS.en.running);
      expect(page).not.toMatch(LABELS.en.notConnected);
      expect(sidebarText(shell)).toMatch(LABELS.en.running);
    });
  });

  it("the_service_status_reads_not_connected_when_ipc_fails", async () => {
    for (const command of ["getstate", "getsettings", "listblocklists"]) {
      tauri.on(command, () => {
        throw { code: "service_unavailable" };
      });
    }
    const shell = await openSettings();

    await eventually(() => {
      expect(readableText(mainArea(shell))).toMatch(LABELS.en.notConnected);
      expect(sidebarText(shell)).toMatch(LABELS.en.notConnected);
    });
  });
});

describe("the Settings page's text and accessibility (T-3.9)", () => {
  it("the_settings_page_reads_in_spanish_with_no_missing_translation", async () => {
    const warn = vi.spyOn(console, "warn");
    const error = vi.spyOn(console, "error");
    serveSettings();
    const shell = await openSettings({ locale: "es" });
    await eventually(() => {
      expect(field(shell, "focus_min", "es").value).toBe("25");
      expect(sidebarText(shell)).toMatch(LABELS.es.running);
    });
    for (const name of FIELDS) field(shell, name, "es");
    strictDefaultSwitch(shell, "es");
    choice(shell, LABELS.es.language);
    choice(shell, LABELS.es.theme);
    const page = readableText(mainArea(shell));
    expect(page).toMatch(/\bservicio de bloqueo\b/i);
    expect(page).toMatch(LABELS.es.running);

    const before = snapshotText();
    await typeInto(field(shell, "focus_min", "es"), "0");
    saveButton(shell, "es").click();
    await settle();
    expect(textAddedSince(before), "the refusal is explained").not.toBe("");

    const text = readableText(mainArea(shell));
    expect(text, "no message key is shown").not.toMatch(
      /\b[a-z]+\.[a-z][a-zA-Z]+\b/,
    );
    const logged = [...warn.mock.calls, ...error.mock.calls].map((args) =>
      args.map(String).join(" "),
    );
    expect(
      logged.filter((message) => /i18n|translat|missing/i.test(message)),
      "vue-i18n warns when a message is missing",
    ).toEqual([]);
  });

  it("every_control_on_the_settings_page_has_an_accessible_name", async () => {
    serveSettings();
    const shell = await openSettings();
    await eventually(() => {
      expect(field(shell, "focus_min").value).toBe("25");
    });

    const controls = controlsIn(mainArea(shell));
    expect(controls.length).toBeGreaterThanOrEqual(8);
    for (const control of controls) {
      expect(nameOf(control), control.outerHTML.slice(0, 120)).not.toBe("");
    }
  });
});

describe("the strict confirmation after a settings change (T-3.9)", () => {
  it("the_acknowledgment_resets_when_the_default_preset_changes_while_the_confirmation_is_open", async () => {
    serveSettings(CLASSIC);
    const shell = await mountShell();
    await eventually(() => {
      expect(enabledStartButtons(shell)).toHaveLength(1);
    });
    strictSwitch(shell).click();
    await settle();
    await eventually(() => {
      expect(isOn(strictSwitch(shell))).toBe(true);
    });
    startButton(shell).click();
    let dialog: HTMLElement | undefined;
    await eventually(() => {
      dialog = [
        ...document.querySelectorAll<HTMLElement>('[role="alertdialog"]'),
      ].find((d) => readableText(d) !== "");
      expect(dialog).toBeDefined();
    });
    const open = dialog as HTMLElement;
    const box = (): HTMLElement => {
      const found = controlsIn(open).filter(
        (c) => c.getAttribute("role") === "checkbox",
      );
      expect(found).toHaveLength(1);
      return found[0];
    };
    box().click();
    await settle();
    expect(isOn(box())).toBe(true);

    // The default changes in the service, and the app reads it again when
    // its window regains focus.
    tauri.on("getsettings", () => ({ default_preset: CUSTOM }));
    focusManager.setFocused(false);
    focusManager.setFocused(true);
    await settle();

    await eventually(() => {
      expect(readableText(open)).toMatch(cyclesPattern(CUSTOM.cycles));
      expect(isOn(box()), "the acknowledgment is asked for again").toBe(false);
    });
    const confirm = controlsNamed(
      open,
      "button",
      /\bstart\b.*\bstrict\b|\bstrict\b.*\bstart\b/i,
    );
    expect(confirm).toHaveLength(1);
    expect(isDisabled(confirm[0]), "and Start waits for it").toBe(true);
  });
});
