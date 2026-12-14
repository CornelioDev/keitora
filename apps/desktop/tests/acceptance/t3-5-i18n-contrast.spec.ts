// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.5, "**Active session** page", criterion AC-8:
// the page in English and Spanish with no hard-coded text, Spanish end times
// with the right article ("a la 1:05" / "hacia la 1:05", but "a las 13:05"),
// and phase colors used as text at 4.5:1 or more in both themes, through
// text tokens. Test depth: standard.
//
//  - AC-8 i18n en + es, as the Spanish mockup reads
//      the_page_reads_in_spanish_as_in_the_mockup
//      spanish_end_times_take_la_at_one_oclock_and_las_otherwise
//      the_page_shows_no_missing_translation
//  - AC-8 contrast of the phase colors as text
//      the_phase_text_tokens_reach_4_5_to_1_in_both_themes
//      no_text_on_the_page_uses_a_phase_color_below_4_5_to_1
//
// Decisions (QA): the text tokens are `--primary-text` (focus),
// `--break-text` and `--strict-text`, declared in src/styles/tokens.css for
// both themes, each at 4.5:1 or more on `--background` and on `--card`.
// The fill tokens (`text-primary`, `text-break`, `text-strict`, which reach
// only 3.75, 2.94 and 1.95:1 on the light background) may color icons and
// borders, or text under `dark:` only, but never text in both themes. That
// en.json and es.json have the same keys is checked by
// t0-10-locale-files.spec.ts, raw text in templates by
// t0-10-raw-text-lint.spec.ts.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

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

import {
  contrast,
  customProperty,
  parseColor,
  parseStylesheet,
  toHex,
  type Theme,
} from "./support/built-css";
import { tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell, mainArea, mountShell } from "./support/t3-3-shell";
import { readableText } from "./support/t3-4-timer";
import {
  BUTTONS,
  FREE_BREAK,
  RANDOM_TEXT_FOCUS,
  STRICT_FOCUS,
  at,
  buttonsNamed,
  freezeClock,
  screenText,
  serveSession,
  settle,
  waitFor,
} from "./support/t3-5-session";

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

describe("the active session in both languages (T-3.5, AC-8)", () => {
  it("the_page_reads_in_spanish_as_in_the_mockup", async () => {
    freezeClock();
    serveSession();
    const shell = await mountShell({ path: "/timer", locale: "es" });

    await waitFor(() => {
      const text = screenText(shell);
      expect(text).toMatch(/\bmodo estricto\b/i);
      // 12:00 plus 90 minutes of active time, as an estimate.
      expect(text).toMatch(/\bhacia las 13:30\b/);
      expect(text).toContain("15:00");
      expect(text).toMatch(/\bEnfoque\b/);
      expect(text).toMatch(/\bciclo 2 de 4\b/i);
      expect(text).toMatch(/\bdespués\W+descanso corto\W+5\s*min\b/i);
      expect(text).toMatch(/\bbloqueando ahora\b/i);
      expect(text).toMatch(/\ben esta sesión\b/i);
      expect(text).toMatch(/\b3\b[^\d.]{0,20}intentos?\b/i);
      expect(buttonsNamed(shell, BUTTONS.es.pause)).toHaveLength(1);
      expect(buttonsNamed(shell, BUTTONS.es.stop)).toHaveLength(1);
      expect(text, "no English text in Spanish").not.toMatch(
        /\b(Focus|Pause|Stop|Next|cycle|about|attempts?)\b/,
      );
    });
  });

  it("spanish_end_times_take_la_at_one_oclock_and_las_otherwise", async () => {
    const midnight = new Date(2026, 11, 14, 0, 0, 0);
    freezeClock(midnight);
    serveSession({
      events: [],
      state: { ...STRICT_FOCUS, session_remaining_ms: 65 * 60_000 },
    });
    const shell = await mountShell({ path: "/timer", locale: "es" });

    await waitFor(() => {
      const text = screenText(shell);
      expect(text).toMatch(/\b(?:a|hacia) la 1:05\b/);
      expect(text).not.toMatch(/\blas 1:05\b/);
    });

    tauri.emit({
      type: "state_changed",
      state: { ...STRICT_FOCUS, session_remaining_ms: (13 * 60 + 5) * 60_000 },
    });

    await waitFor(() => {
      const text = screenText(shell);
      expect(text).toMatch(/\b(?:a|hacia) las 13:05\b/);
      expect(text).not.toMatch(/\bla 13:05\b/);
    });
  });

  it("the_page_shows_no_missing_translation", async () => {
    // No dotted names in the data, so a dotted word is a message key.
    const apps = [
      { kind: "app", name: "Discord", ids: { windows_exe: "Discord.exe" } },
    ];
    const events = [{ at_unix_ms: at(-5), kind: "app" as const, target: "X" }];
    for (const locale of ["en", "es"] as const) {
      for (const state of [
        STRICT_FOCUS,
        { ...FREE_BREAK, paused: true },
        RANDOM_TEXT_FOCUS,
      ]) {
        tauri.reset();
        serveSession({ state, targets: apps, events });
        const shell = await mountShell({ path: "/timer", locale });
        await settle();
        await flushPromises();
        const text = screenText(shell);
        expect(text, `${locale}: the page shows its text`).toContain(
          state.phase === "focus" ? "15:00" : "05:00",
        );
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

describe("phase colors as text (T-3.5, AC-8)", () => {
  const tokens = parseStylesheet(
    readFileSync(
      join(
        dirname(fileURLToPath(import.meta.url)),
        "..",
        "..",
        "src",
        "styles",
        "tokens.css",
      ),
      "utf8",
    ),
  );

  it.each(["light", "dark"] as const)(
    "the_phase_text_tokens_reach_4_5_to_1_in_both_themes (%s)",
    (theme: Theme) => {
      for (const text of ["--primary-text", "--break-text", "--strict-text"]) {
        const value = customProperty([tokens], theme, text);
        expect(
          value,
          `${text} should be set in tokens.css (${theme})`,
        ).toBeDefined();
        const color = parseColor(value ?? "");
        for (const surface of ["--background", "--card"]) {
          const under = parseColor(
            customProperty([tokens], theme, surface) ?? "",
          );
          const ratio = contrast(color, under);
          expect(
            ratio,
            `${text} ${toHex(color)} on ${surface} ${toHex(under)} (${theme}) is ${ratio.toFixed(2)}:1`,
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
    },
  );

  it("no_text_on_the_page_uses_a_phase_color_below_4_5_to_1", async () => {
    // A fill color as a text color, in every theme (no `dark:` variant).
    const weak =
      /^(?:(?!dark:)[\w-]+:)*text-(?:primary|break|strict)(?:\/\d+)?$/;
    for (const state of [STRICT_FOCUS, FREE_BREAK]) {
      tauri.reset();
      serveSession({ state });
      const shell = await mountShell({ path: "/timer", prefersDark: false });
      await waitFor(() => {
        expect(buttonsNamed(shell, BUTTONS.en.stop)).toHaveLength(1);
      });
      const offending = [...mainArea(shell).querySelectorAll("[class]")]
        .filter((element) =>
          (element.getAttribute("class") ?? "")
            .split(/\s+/)
            .some((token) => weak.test(token)),
        )
        .filter((element) => readableText(element, { outsideSvg: true }) !== "")
        .map((element) => element.outerHTML.slice(0, 120));
      expect(offending, `${state.phase}: text in a fill color`).toEqual([]);
      cleanupShell();
    }
  });
});
