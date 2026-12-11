// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.4, "**Timer** page (idle): `TimerRing`, preset
// select, blocklist select, strict switch, Start": its text in both
// languages, and its keyboard and screen-reader access. Criteria from
// AGENTS.md ("No hard-coded UI strings", "WCAG 2.2 AA: keyboard reachable,
// visible focus, labels on all controls"), the MVP mockup
// docs/assets/mockups/01-timer-idle.png, which is in Spanish, and the scope
// decisions taken for this task (numbered as in the task's brief):
//
//  - AC-9 every visible string goes through vue-i18n, in English and in
//    Spanish (the Spanish wording is the mockup's); the page uses no message
//    the locale files lack; every control has an accessible name; the
//    selects, the switch and Start are reachable with Tab and work with the
//    keyboard
//      the_page_reads_in_spanish_as_in_the_mockup
//      the_page_reads_in_english
//      the_presets_are_named_in_spanish
//      a_failed_start_says_the_service_is_unavailable_in_spanish
//      changing_the_language_translates_the_page
//      the_page_shows_no_missing_translation
//      every_control_on_the_page_has_an_accessible_name
//      the_controls_are_reachable_with_tab_in_a_sensible_order
//      a_preset_can_be_chosen_with_the_keyboard_alone
//
// That en.json and es.json have the same keys is already checked for the
// whole app by t0-10-locale-files.spec.ts, and raw text in templates by the
// lint rule of t0-10-raw-text-lint.spec.ts.

import { flushPromises } from "@vue/test-utils";
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  vi,
  type MockInstance,
} from "vitest";
import { nextTick } from "vue";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  cleanupShell,
  mainArea,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  CLASSIC,
  CUSTOM,
  WORK,
  blocklistSelect,
  choose,
  controlsIn,
  enabledStartButtons,
  loadTimerRing,
  nameOf,
  optionTexts,
  pageText,
  presetSelect,
  readableText,
  ringOf,
  serveService,
  settle,
  showsPreset,
  snapshotText,
  startButton,
  strictSwitch,
  textAddedSince,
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

/** 12:00 local time, the "now" of the estimated end. */
const NOON = new Date(2026, 11, 11, 12, 0, 0);

let warn: MockInstance<typeof console.warn>;
let error: MockInstance<typeof console.error>;

beforeEach(() => {
  tauri.reset();
  warn = vi.spyOn(console, "warn");
  error = vi.spyOn(console, "error");
});

afterEach(() => {
  cleanupShell();
  vi.useRealTimers();
  warn.mockRestore();
  error.mockRestore();
  vi.clearAllMocks();
});

function freezeClock(now: Date): void {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(now);
}

/** Switches the app's language, as the setting of T-3.9 will. */
async function switchTo(shell: Shell, locale: "en" | "es"): Promise<void> {
  shell.i18n.global.locale.value = locale;
  await nextTick();
  await flushPromises();
}

function inDocumentOrder(first: Element, second: Element): boolean {
  return Boolean(
    first.compareDocumentPosition(second) & Node.DOCUMENT_POSITION_FOLLOWING,
  );
}

describe("the Timer page's text (T-3.4)", () => {
  it("the_page_reads_in_spanish_as_in_the_mockup", async () => {
    freezeClock(NOON);
    serveService({ defaultPreset: CLASSIC });
    const TimerRing = await loadTimerRing();
    const shell = await mountShell({ locale: "es" });

    await eventually(() => {
      const text = pageText(shell);
      expect(text).toContain("Temporizador");
      expect(text).toContain("Listo para tu próximo bloque de enfoque");
      expect(text).toMatch(/\bCiclo 1 de 4\b/);
      expect(text).toMatch(/\bEnfoque\s*25\b/);
      expect(text).toMatch(/\bDescanso\s*5\b/);
      expect(text).toMatch(/\bLargo\s*15\b/);
      expect(text).toContain("Lista de bloqueo");
      expect(text).toContain("Preset");
      expect(text).toContain("Modo estricto");
      expect(text).toContain("No podrás detener ni pausar hasta que termine");
      expect(text).toMatch(/Terminar[ií]a a las 14:10/);
      expect(text).toMatch(/\b2\s*h\s*10\s*min\b/);
      const ring = readableText(ringOf(shell, TimerRing));
      expect(ring).toContain("25:00");
      expect(ring).toMatch(/\bEnfoque\b/);
      expect(nameOf(startButton(shell, "es"))).toMatch(/^Iniciar enfoque$/i);
      blocklistSelect(shell, "es");
      strictSwitch(shell, "es");
      const preset = valueOf(presetSelect(shell, "es"));
      expect(preset).toMatch(/\bCl[aá]sico\b/);
      expect(showsPreset(preset, CLASSIC, "es")).toBe(true);
    });
  });

  it("the_page_reads_in_english", async () => {
    freezeClock(NOON);
    serveService({ defaultPreset: CLASSIC });
    const TimerRing = await loadTimerRing();
    const shell = await mountShell({ locale: "en" });

    await eventually(() => {
      const text = pageText(shell);
      expect(text).toContain("Timer");
      expect(text).toMatch(/\bCycle 1 of 4\b/i);
      expect(text).toMatch(/\bFocus\s*25\b/i);
      expect(text).toMatch(/\bStrict mode\b/i);
      expect(readableText(ringOf(shell, TimerRing))).toMatch(/\bFocus\b/);
      expect(nameOf(startButton(shell, "en"))).toMatch(/\bstart\b/i);
      blocklistSelect(shell, "en");
      strictSwitch(shell, "en");
      const preset = valueOf(presetSelect(shell, "en"));
      expect(preset).toMatch(/\bClassic\b/);
      expect(showsPreset(preset, CLASSIC, "en")).toBe(true);
      for (const spanish of ["Temporizador", "Modo estricto", "Iniciar"]) {
        expect(text, "no Spanish text in English").not.toContain(spanish);
      }
    });
  });

  it("the_presets_are_named_in_spanish", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell({ locale: "es" });
    await settle();

    const texts = await optionTexts(presetSelect(shell, "es"));

    expect(
      texts.filter(
        (text) =>
          /\bCl[aá]sico\b/.test(text) && showsPreset(text, CLASSIC, "es"),
      ),
      `"Clásico · 25 / 5 / 15 · 4 ciclos"; got ${JSON.stringify(texts)}`,
    ).toHaveLength(1);
    const own = texts.filter((text) => showsPreset(text, CUSTOM, "es"));
    expect(own).toHaveLength(1);
    expect(
      own[0],
      "the default preset is labeled as the user's, in Spanish",
    ).toMatch(/predetermin|por defecto|\btu\b|\btuyo\b/i);
  });

  it("a_failed_start_says_the_service_is_unavailable_in_spanish", async () => {
    serveService();
    tauri.on("startsession", () =>
      Promise.reject({ code: "service_unavailable" }),
    );
    const shell = await mountShell({ locale: "es" });
    await eventually(() => {
      expect(enabledStartButtons(shell, "es")).toHaveLength(1);
    });
    const before = snapshotText();

    startButton(shell, "es").click();

    await eventually(() => {
      expect(enabledStartButtons(shell, "es")).toHaveLength(1);
      const message = textAddedSince(before);
      expect(message).toMatch(/servicio/i);
      expect(message).not.toMatch(/service_unavailable|\[object|undefined/);
    });
  });

  it("changing_the_language_translates_the_page", async () => {
    serveService({ defaultPreset: CLASSIC });
    const shell = await mountShell({ locale: "en" });
    await eventually(() => {
      startButton(shell, "en");
    });

    await switchTo(shell, "es");

    await eventually(() => {
      startButton(shell, "es");
      strictSwitch(shell, "es");
      expect(pageText(shell)).toContain("Modo estricto");
      expect(valueOf(presetSelect(shell, "es"))).toMatch(/\bciclos\b/i);
    });

    await switchTo(shell, "en");

    await eventually(() => {
      startButton(shell, "en");
      expect(valueOf(presetSelect(shell, "en"))).toMatch(/\bcycles\b/i);
    });
  });

  it("the_page_shows_no_missing_translation", async () => {
    for (const locale of ["en", "es"] as const) {
      for (const blocklists of [[WORK], []]) {
        tauri.reset();
        serveService({ blocklists });
        const shell = await mountShell({ locale });
        await settle();
        const text = pageText(shell);
        expect(text, `${locale}: the page shows its text`).not.toBe("");
        expect(
          text,
          `${locale}: no message key is shown instead of its text`,
        ).not.toMatch(/\b[a-z]+\.[a-z][a-zA-Z]+\b/);
        cleanupShell();
      }
    }

    const logged = [...warn.mock.calls, ...error.mock.calls].map((args) =>
      args.map(String).join(" "),
    );
    expect(
      logged.filter((message) => /i18n|translat|missing/i.test(message)),
      "vue-i18n warns when a message is missing",
    ).toEqual([]);
  });
});

describe("the Timer page's accessibility (T-3.4)", () => {
  it("every_control_on_the_page_has_an_accessible_name", async () => {
    serveService();
    const shell = await mountShell();
    await eventually(() => {
      startButton(shell);
    });

    const controls = controlsIn(mainArea(shell));
    expect(controls.length).toBeGreaterThanOrEqual(4);
    for (const control of controls) {
      expect(
        nameOf(control),
        `${control.outerHTML.slice(0, 120)} should have a name a screen reader announces`,
      ).not.toBe("");
    }
  });

  it("the_controls_are_reachable_with_tab_in_a_sensible_order", async () => {
    serveService();
    const shell = await mountShell();
    await eventually(() => {
      expect(enabledStartButtons(shell)).toHaveLength(1);
    });

    const blocklist = blocklistSelect(shell);
    const preset = presetSelect(shell);
    const strict = strictSwitch(shell);
    const start = startButton(shell);
    for (const [what, control] of [
      ["the blocklist select", blocklist],
      ["the preset select", preset],
      ["the strict switch", strict],
      ["Start", start],
    ] as const) {
      expect(control.tabIndex, `${what} is in the tab order`).toBe(0);
      control.focus();
      expect(document.activeElement, `${what} takes keyboard focus`).toBe(
        control,
      );
    }
    for (const earlier of [blocklist, preset, strict]) {
      expect(
        inDocumentOrder(earlier, start),
        "Start comes after the choices it starts with",
      ).toBe(true);
    }
  });

  it("a_preset_can_be_chosen_with_the_keyboard_alone", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();
    await settle();

    // `choose` opens the select with Enter and picks the option with Enter.
    await choose(presetSelect(shell), /\bclassic\b/i);

    await eventually(() => {
      expect(showsPreset(valueOf(presetSelect(shell)), CLASSIC)).toBe(true);
    });
  });
});
