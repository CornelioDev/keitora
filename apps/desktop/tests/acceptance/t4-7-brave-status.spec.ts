// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.7, desktop app part: Brave, which runs the
// extension (it reads Chrome's native messaging hosts), is a third supported
// browser (decision D7), so the Settings page shows its extension status as a
// third row, like Chrome's and Edge's (T-4.6), and the sidebar counts it in
// its summary line, with a row of its own only without site access (T-6.14).
// Test depth: standard. The rows, statuses and their texts are T-4.6's, in
// support/t4-6-extension-status.ts.
//
//  - B1 the Settings page's browser extension section and the sidebar show
//    Brave's status: a row in Settings, and in the sidebar as above
//      settings_and_the_sidebar_show_brave_s_extension_status
//  - B2 `extension_status_changed` keeps Brave's row current, and it
//    reads in Spanish with no missing translation
//      a_change_of_brave_s_status_shows_in_spanish_with_no_missing_translation
//
// Contract (QA's choices; the rest is the developer's):
//
// - `get_extension_status` resolves with Chrome, Edge, then Brave
//   (`{ browser: "brave", status }`), and the service event carries the same
//   list.
// - Brave's row names "Brave" and no other browser.

import { focusManager } from "@tanstack/vue-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  cleanupShell,
  goTo,
  mainArea,
  mountShell,
  sidebarOf,
} from "./support/t3-3-shell";
import { readableText, serveService, settle } from "./support/t3-4-timer";
import {
  SECTION,
  SUMMARY,
  expectRow,
  serveStatuses,
} from "./support/t4-6-extension-status";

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

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
});

afterEach(() => {
  cleanupShell();
  focusManager.setFocused(undefined);
  localStorage.clear();
  vi.restoreAllMocks();
});

describe("Brave's extension status (T-4.7)", () => {
  it("settings_and_the_sidebar_show_brave_s_extension_status", async () => {
    serveService();
    serveStatuses("inactive", "active", "no_site_access");
    const shell = await mountShell();
    await goTo(shell, SETTINGS_PAGE);
    await settle();

    await eventually(() => {
      const page = mainArea(shell);
      expect(readableText(page)).toMatch(SECTION.en);
      expectRow(page, "brave", "no_site_access");
      expectRow(page, "chrome", "inactive");
      expectRow(page, "edge", "active");
      const sidebar = sidebarOf(shell);
      expectRow(sidebar, "brave", "no_site_access");
      expect(readableText(sidebar)).toMatch(SUMMARY.en.active(1));
    });
  });

  it("a_change_of_brave_s_status_shows_in_spanish_with_no_missing_translation", async () => {
    const warn = vi.spyOn(console, "warn");
    const error = vi.spyOn(console, "error");
    serveService();
    serveStatuses("inactive", "active", "inactive");
    const shell = await mountShell({ locale: "es" });
    await goTo(shell, SETTINGS_PAGE);
    await settle();
    await eventually(() => {
      expectRow(mainArea(shell), "brave", "inactive", "es");
      expect(readableText(sidebarOf(shell))).toMatch(SUMMARY.es.active(1));
    });

    // The user turns the extension on in Brave.
    serveStatuses("inactive", "active", "active");
    tauri.emit({
      type: "extension_status_changed",
      browsers: [
        { browser: "chrome", status: "inactive" },
        { browser: "edge", status: "active" },
        { browser: "brave", status: "active" },
      ],
    });
    await settle();

    await eventually(() => {
      expectRow(mainArea(shell), "brave", "active", "es");
      expectRow(mainArea(shell), "edge", "active", "es");
      expect(readableText(sidebarOf(shell))).toMatch(SUMMARY.es.active(2));
    });
    const logged = [...warn.mock.calls, ...error.mock.calls].map((args) =>
      args.map(String).join(" "),
    );
    expect(
      logged.filter((message) => /i18n|translat|missing/i.test(message)),
      "vue-i18n warns when a message is missing",
    ).toEqual([]);
  });
});
