// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.14, "Accessibility pass", contrast in both
// themes. Test depth: standard. Target: WCAG 2.2 AA (AGENTS.md).
//
//  - A2 text reaches 4.5:1 (1.4.3) and the boundaries of controls and the
//    focus ring reach 3:1 (1.4.11), in the light and the dark theme
//      the_focus_ring_reaches_3_to_1_on_every_surface_in_both_themes
//      the_borders_of_form_controls_reach_3_to_1_in_both_themes
//      text_on_every_screen_reaches_4_5_to_1_in_the_light_theme
//      text_on_every_screen_reaches_4_5_to_1_in_the_dark_theme
//
// How the text is checked (support/t3-14-contrast.ts): jsdom computes no
// colors, so the color of each piece of text and of the surface under it
// comes from its Tailwind classes and src/styles/tokens.css. A tinted
// surface (`bg-strict/10`) must also hold over `--background`. Known
// failures this encodes: the muted text of the idle Timer page's strict box
// is about 4.3:1 on a tinted light surface (T-3.5 carry-over), and the
// inactive range buttons of History are muted text on `--muted` (4.40:1 in
// the light theme). Fix them in the pages or the tokens: t0-9 fixes
// `--muted-foreground`, `--background`, `--card` and `--border`, but not
// `--muted`, `--input` or `--ring`. The real-app run in the WebView is the
// orchestrator's.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { contrast, type Theme } from "./support/built-css";
import { tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell } from "./support/t3-3-shell";
import { lowContrastText, token } from "./support/t3-14-contrast";
import {
  openAddApplication,
  openBlocklists,
  openHistory,
  openSettings,
  openStrictConfirmation,
  openTimerActive,
  openTimerIdle,
  type OpenOptions,
} from "./support/t3-14-screens";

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

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.clearAllMocks();
});

const THEMES: Theme[] = ["light", "dark"];
const SURFACES = ["--background", "--card", "--popover"];

describe("non-text contrast of the tokens (T-3.14, A2)", () => {
  it.each(THEMES)(
    "the_focus_ring_reaches_3_to_1_on_every_surface_in_both_themes (%s)",
    (theme) => {
      for (const surface of SURFACES) {
        const ratio = contrast(token("--ring", theme), token(surface, theme));
        expect(
          ratio,
          `--ring on ${surface} (${theme}) is ${ratio.toFixed(2)}:1`,
        ).toBeGreaterThanOrEqual(3);
      }
    },
  );

  it.each(THEMES)(
    "the_borders_of_form_controls_reach_3_to_1_in_both_themes (%s)",
    (theme) => {
      // `--input` draws the border of inputs and selects, and the track of
      // an unchecked switch: how a person finds the control.
      for (const surface of SURFACES) {
        const ratio = contrast(token("--input", theme), token(surface, theme));
        expect(
          ratio,
          `--input on ${surface} (${theme}) is ${ratio.toFixed(2)}:1`,
        ).toBeGreaterThanOrEqual(3);
      }
    },
  );
});

/** Every screen and dialog of the app, as a function that opens it. */
const SCREENS: [string, (options: OpenOptions) => Promise<unknown>][] = [
  ["the idle Timer page", (options) => openTimerIdle(options)],
  ["the strict active Timer page", (options) => openTimerActive(true, options)],
  ["the Blocklists page", (options) => openBlocklists(options)],
  ["the Add application dialog", (options) => openAddApplication(options)],
  ["the Settings page", (options) => openSettings(options)],
  ["the History page", (options) => openHistory(options)],
  [
    "the strict confirmation dialog",
    (options) => openStrictConfirmation(options),
  ],
];

describe("text contrast on every screen (T-3.14, A2)", () => {
  it.each(THEMES)(
    "text_on_every_screen_reaches_4_5_to_1_in_the_%s_theme",
    async (theme) => {
      const failures: string[] = [];
      for (const [screen, open] of SCREENS) {
        tauri.reset();
        await open({ prefersDark: theme === "dark" });
        for (const failure of lowContrastText(document.body, theme)) {
          failures.push(`${screen}: ${failure}`);
        }
        cleanupShell();
      }
      expect(failures).toEqual([]);
    },
  );
});
