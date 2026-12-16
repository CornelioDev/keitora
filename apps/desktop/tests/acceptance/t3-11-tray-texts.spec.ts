// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.11, frontend half: the interface gives the tray
// its texts. Test depth: standard. The tray is built in Rust, which has no
// translations, so the interface sends every text it shows, through vue-i18n,
// with the local command `set_tray_texts` (args `{ texts }`): when the app
// starts, and again whenever the language changes. What Rust does with them
// is in src-tauri/tests/acceptance_t3_11.rs; the command's binding is in the
// amended t3-1-bindings.spec.ts; the capability stays as it is
// (t3-1-permissions.spec.ts: no tray, menu or window-show permission).
//
//  - TT-1 on startup, the app sends the tray's texts in its language: the
//    menu labels, the phase names, and the tooltip templates with the
//    literal placeholders `{phase}` and `{time}` for Rust to fill
//      the_app_sends_the_tray_texts_in_english_when_it_starts
//  - TT-2 when the language changes, it sends them again in the new language
//      the_app_sends_the_tray_texts_again_in_spanish_when_the_language_changes
//  - TT-3 if the tray refuses them, the app goes on working
//      the_app_keeps_working_when_the_tray_refuses_its_texts
//
// Contract (QA's choices; the rest is the developer's):
//
// - `texts` has the string fields `open`, `stop`, `quit` (menu labels),
//   `focus`, `short_break`, `long_break` (phase names), `tooltip`,
//   `tooltip_paused` (templates) and `tooltip_idle`. The English labels are
//   "Open Keitora", "Stop session" and "Quit Keitora", the phases "Focus",
//   "Short break" and "Long break"; in Spanish the labels start "Abrir",
//   "Detener", and "Salir" or "Cerrar", the phases "Enfoque", "Descanso
//   corto" and "Descanso largo" (MVP mockups).
// - The texts are sent from the app's component tree (src/App.vue or what
//   it renders), as the shell harness mounts App.vue the way src/main.ts
//   does, and they follow the active vue-i18n locale.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell, mainHeading, mountShell } from "./support/t3-3-shell";
import { serveService, settle } from "./support/t3-4-timer";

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

const FIELDS = [
  "open",
  "stop",
  "quit",
  "focus",
  "short_break",
  "long_break",
  "tooltip",
  "tooltip_paused",
  "tooltip_idle",
] as const;

type TrayTexts = Record<(typeof FIELDS)[number], string>;

const EXPECTED = {
  en: {
    open: /^open keitora$/i,
    stop: /^stop session$/i,
    quit: /^quit keitora$/i,
    focus: /^focus$/i,
    short_break: /^short break$/i,
    long_break: /^long break$/i,
  },
  es: {
    open: /^abrir\b.*\bkeitora\b/i,
    stop: /^detener\b/i,
    quit: /^(salir|cerrar)\b/i,
    focus: /^enfoque$/i,
    short_break: /^descanso corto$/i,
    long_break: /^descanso largo$/i,
  },
} as const;

/** The `texts` of every `set_tray_texts` call so far, in order. */
function sentTexts(): TrayTexts[] {
  return tauri.argsOf("settraytexts").map((args) => args?.texts as TrayTexts);
}

/** Checks that `texts` is a full set of tray texts in `locale`. */
function expectTrayTexts(
  texts: TrayTexts | undefined,
  locale: keyof typeof EXPECTED,
): void {
  expect(texts, "set_tray_texts was called with { texts }").toBeDefined();
  for (const field of FIELDS) {
    const text = texts?.[field];
    expect(typeof text, `texts.${field} is a string`).toBe("string");
    expect(text, `texts.${field} is translated, not a message key`).not.toMatch(
      /^[\w-]+(\.[\w-]+)+$/,
    );
    expect(text?.trim(), `texts.${field} isn't empty`).not.toBe("");
  }
  for (const [field, pattern] of Object.entries(EXPECTED[locale])) {
    expect(
      texts?.[field as keyof TrayTexts],
      `texts.${field} (${locale})`,
    ).toMatch(pattern);
  }
  for (const field of ["tooltip", "tooltip_paused"] as const) {
    expect(texts?.[field], `texts.${field} keeps {phase} for Rust`).toContain(
      "{phase}",
    );
    expect(texts?.[field], `texts.${field} keeps {time} for Rust`).toContain(
      "{time}",
    );
  }
  expect(texts?.tooltip_paused, "the paused text differs").not.toBe(
    texts?.tooltip,
  );
}

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
});

afterEach(() => {
  cleanupShell();
  localStorage.clear();
  vi.restoreAllMocks();
});

describe("the tray's texts (T-3.11)", () => {
  it("the_app_sends_the_tray_texts_in_english_when_it_starts", async () => {
    serveService();
    tauri.on("settraytexts", () => null);

    await mountShell({ locale: "en" });
    await settle();

    await eventually(() => {
      expect(sentTexts().length, "set_tray_texts on startup").toBeGreaterThan(
        0,
      );
    });
    expectTrayTexts(sentTexts().at(-1), "en");
  });

  it("the_app_sends_the_tray_texts_again_in_spanish_when_the_language_changes", async () => {
    serveService();
    tauri.on("settraytexts", () => null);
    const shell = await mountShell({ locale: "en" });
    await settle();
    await eventually(() => {
      expect(sentTexts().length).toBeGreaterThan(0);
    });
    const before = sentTexts().length;

    shell.i18n.global.locale.value = "es";
    await settle();

    await eventually(() => {
      expect(
        sentTexts().length,
        "set_tray_texts again after the language changed",
      ).toBeGreaterThan(before);
    });
    expectTrayTexts(sentTexts().at(-1), "es");
  });

  it("the_app_keeps_working_when_the_tray_refuses_its_texts", async () => {
    serveService();
    tauri.on("settraytexts", () => {
      throw { code: "validation", field: "texts.tooltip", kind: "invalid" };
    });

    const shell = await mountShell({ locale: "en" });
    await settle();

    await eventually(() => {
      expect(tauri.count("settraytexts")).toBeGreaterThan(0);
    });
    await settle();
    expect(mainHeading(shell), "the Timer screen still shows").toBe("Timer");
  });
});
