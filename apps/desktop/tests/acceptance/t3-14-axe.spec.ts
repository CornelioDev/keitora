// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.14, "Accessibility pass", automated checks with
// `axe-core`. Test depth: standard. Target: WCAG 2.2 AA (AGENTS.md).
//
//  - A1 every screen has no axe violations, in English and in Spanish; each
//    run covers the whole body, so it includes the app shell (title bar and
//    sidebar) and any dialog a portal renders
//      the_idle_timer_page_has_no_axe_violations
//      the_active_timer_page_has_no_axe_violations
//      the_strict_active_timer_page_has_no_axe_violations
//      the_blocklists_page_has_no_axe_violations
//      the_add_application_dialog_has_no_axe_violations
//      the_settings_page_has_no_axe_violations
//      the_history_page_has_no_axe_violations
//      the_strict_confirmation_dialog_has_no_axe_violations
//
// jsdom computes no colors or sizes, so the layout-dependent rules are off
// (see support/t3-14-axe.ts): `color-contrast` is covered from the design
// tokens by t3-14-contrast.spec.ts. Until `axe-core` is installed as a
// devDependency of apps/desktop, these tests fail on the missing module.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell } from "./support/t3-3-shell";
import { axeViolations } from "./support/t3-14-axe";
import {
  LOCALES,
  openAddApplication,
  openBlocklists,
  openHistory,
  openSettings,
  openStrictConfirmation,
  openTimerActive,
  openTimerIdle,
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

/** Opens a screen in each language and expects axe to find nothing. */
async function expectNoViolations(
  screen: string,
  open: (locale: Locale) => Promise<unknown>,
): Promise<void> {
  for (const locale of LOCALES) {
    tauri.reset();
    await open(locale);
    expect(await axeViolations(), `${screen} (${locale})`).toEqual([]);
    cleanupShell();
  }
}

describe("axe-core finds no violations on any screen (T-3.14, A1)", () => {
  it("the_idle_timer_page_has_no_axe_violations", async () => {
    await expectNoViolations("the idle Timer page", (locale) =>
      openTimerIdle({ locale }),
    );
  });

  it("the_active_timer_page_has_no_axe_violations", async () => {
    await expectNoViolations("the active Timer page", (locale) =>
      openTimerActive(false, { locale }),
    );
  });

  it("the_strict_active_timer_page_has_no_axe_violations", async () => {
    await expectNoViolations("the strict active Timer page", (locale) =>
      openTimerActive(true, { locale }),
    );
  });

  it("the_blocklists_page_has_no_axe_violations", async () => {
    await expectNoViolations("the Blocklists page", (locale) =>
      openBlocklists({ locale }),
    );
  });

  it("the_add_application_dialog_has_no_axe_violations", async () => {
    await expectNoViolations("the Add application dialog", (locale) =>
      openAddApplication({ locale }),
    );
  });

  it("the_settings_page_has_no_axe_violations", async () => {
    await expectNoViolations("the Settings page", (locale) =>
      openSettings({ locale }),
    );
  });

  it("the_history_page_has_no_axe_violations", async () => {
    await expectNoViolations("the History page", (locale) =>
      openHistory({ locale }),
    );
  });

  it("the_strict_confirmation_dialog_has_no_axe_violations", async () => {
    await expectNoViolations("the strict confirmation dialog", (locale) =>
      openStrictConfirmation({ locale }),
    );
  });
});
