// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.6, desktop app part: "The desktop app shows each
// browser's extension status in Settings and in the sidebar (from T-3.9)"
// (docs/roadmap.md). Test depth: standard. Visual reference: the
// "Navegadores" card and the sidebar footer of
// docs/assets/mockups/07-settings.png. The IPC client's side (the
// `get_extension_status` command and the event) is in
// src-tauri/tests/acceptance_t4_6.rs.
//
//  - AC-1 a "Browser extension" section of the Settings page shows one row
//    per browser, Chrome and Edge, each with its status
//      the_settings_page_shows_each_browser_s_extension_status
//  - AC-2 the sidebar's footer, under the service status, shows the same
//    rows
//      the_sidebar_shows_each_browser_s_extension_status
//  - AC-3 `extension_status_changed` keeps both current
//      a_status_change_from_the_service_updates_both_places
//  - AC-4 while the service can't be reached, each status reads unknown
//      each_status_reads_unknown_while_the_service_is_unreachable
//  - AC-5 every text through vue-i18n, in English and Spanish
//      the_extension_status_reads_in_spanish_with_no_missing_translation
//
// Contract (QA's choices; the rest is the developer's):
//
// - The statuses come from `get_extension_status`, which resolves with
//   `[{ browser: "chrome" | "edge", status }]`, and from the service event
//   `{ type: "extension_status_changed", browsers }`.
// - A row is an element whose text names one browser ("Chrome", "Edge",
//   such as "Google Chrome" and "Microsoft Edge" in the mockup) and its
//   status, and not the other browser.
// - The statuses read, in English and Spanish: `active` "Extension active" /
//   "Extensión activa" (the mockup's), `no_site_access` "No site access" /
//   "Sin acceso a sitios", `inactive` "Extension inactive" (or "not
//   active") / "Extensión inactiva" (or "no activa"), and unknown "Unknown"
//   / "Desconocido".
// - The Settings section is headed "Browser extension" (es: "Extensión del
//   navegador", or the mockup's "Navegadores").

import { focusManager } from "@tanstack/vue-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  cleanupShell,
  goTo,
  mainArea,
  mountShell,
  sidebarOf,
  type Shell,
} from "./support/t3-3-shell";
import { readableText, serveService, settle } from "./support/t3-4-timer";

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

type Status = "active" | "no_site_access" | "inactive" | "unknown";

const STATUS: Record<Locale, Record<Status, RegExp>> = {
  en: {
    active: /\bextension active\b/i,
    no_site_access: /\bno site access\b/i,
    inactive: /\bextension (inactive|not active)\b/i,
    unknown: /\bunknown\b/i,
  },
  es: {
    active: /\bextensión activa\b/i,
    no_site_access: /\bsin acceso a (los )?sitios\b/i,
    inactive: /\bextensión (inactiva|no activa)\b/i,
    unknown: /\bdesconocido\b/i,
  },
};

const SECTION: Record<Locale, RegExp> = {
  en: /\bbrowser extension\b/i,
  es: /\bextensión del navegador\b|\bnavegadores\b/i,
};

const BROWSERS = { chrome: /\bchrome\b/i, edge: /\bedge\b/i } as const;

type BrowserName = keyof typeof BROWSERS;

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

/** The service answers `get_extension_status` with these statuses. */
function serveStatuses(chrome: string, edge: string): void {
  tauri.on("getextensionstatus", () => [
    { browser: "chrome", status: chrome },
    { browser: "edge", status: edge },
  ]);
}

/**
 * The text of the row of `browser` in `root`: the shortest element whose
 * text names that browser and a status, and not the other browser.
 */
function rowText(
  root: HTMLElement,
  browser: BrowserName,
  locale: Locale,
): string {
  const other = browser === "chrome" ? BROWSERS.edge : BROWSERS.chrome;
  const anyStatus = Object.values(STATUS[locale]);
  const rows = [root, ...root.querySelectorAll<HTMLElement>("*")]
    .map((element) => readableText(element))
    .filter(
      (text) =>
        BROWSERS[browser].test(text) &&
        !other.test(text) &&
        anyStatus.some((status) => status.test(text)),
    )
    .sort((a, b) => a.length - b.length);
  expect(
    rows.length,
    `a row names ${browser} and its status, apart from the other browser: ${readableText(root)}`,
  ).toBeGreaterThan(0);
  return rows[0] ?? "";
}

/** Checks that `browser`'s row in `root` reads `status`, and no other. */
function expectRow(
  root: HTMLElement,
  browser: BrowserName,
  status: Status,
  locale: Locale = "en",
): void {
  const text = rowText(root, browser, locale);
  for (const [name, pattern] of Object.entries(STATUS[locale])) {
    expect(pattern.test(text), `${browser}: "${text}" reads ${name}?`).toBe(
      name === status,
    );
  }
}

async function openSettings(locale: Locale = "en"): Promise<Shell> {
  const shell = await mountShell({ locale });
  await goTo(shell, SETTINGS_PAGE);
  await settle();
  return shell;
}

describe("each browser's extension status (T-4.6)", () => {
  it("the_settings_page_shows_each_browser_s_extension_status", async () => {
    serveService();
    serveStatuses("active", "no_site_access");
    const shell = await openSettings();

    await eventually(() => {
      const page = mainArea(shell);
      expect(readableText(page)).toMatch(SECTION.en);
      expectRow(page, "chrome", "active");
      expectRow(page, "edge", "no_site_access");
    });
  });

  it("the_sidebar_shows_each_browser_s_extension_status", async () => {
    serveService();
    serveStatuses("inactive", "active");
    const shell = await mountShell();
    await settle();

    await eventually(() => {
      const sidebar = sidebarOf(shell);
      expectRow(sidebar, "chrome", "inactive");
      expectRow(sidebar, "edge", "active");
    });
  });

  it("a_status_change_from_the_service_updates_both_places", async () => {
    serveService();
    serveStatuses("active", "active");
    const shell = await openSettings();
    await eventually(() => {
      expectRow(mainArea(shell), "chrome", "active");
      expectRow(sidebarOf(shell), "chrome", "active");
    });

    // The user withholds Chrome's site access; Edge's extension goes away.
    serveStatuses("no_site_access", "inactive");
    tauri.emit({
      type: "extension_status_changed",
      browsers: [
        { browser: "chrome", status: "no_site_access" },
        { browser: "edge", status: "inactive" },
      ],
    });
    await settle();

    await eventually(() => {
      for (const root of [mainArea(shell), sidebarOf(shell)]) {
        expectRow(root, "chrome", "no_site_access");
        expectRow(root, "edge", "inactive");
      }
    });
  });

  it("each_status_reads_unknown_while_the_service_is_unreachable", async () => {
    serveService();
    for (const command of [
      "getstate",
      "getsettings",
      "listblocklists",
      "getextensionstatus",
    ]) {
      tauri.on(command, () => {
        throw { code: "service_unavailable" };
      });
    }
    const shell = await openSettings();

    await eventually(() => {
      for (const root of [mainArea(shell), sidebarOf(shell)]) {
        expectRow(root, "chrome", "unknown");
        expectRow(root, "edge", "unknown");
      }
    });
  });

  it("the_extension_status_reads_in_spanish_with_no_missing_translation", async () => {
    const warn = vi.spyOn(console, "warn");
    const error = vi.spyOn(console, "error");
    serveService();
    serveStatuses("active", "no_site_access");
    const shell = await openSettings("es");

    await eventually(() => {
      const page = mainArea(shell);
      expect(readableText(page)).toMatch(SECTION.es);
      expectRow(page, "chrome", "active", "es");
      expectRow(page, "edge", "no_site_access", "es");
      expectRow(sidebarOf(shell), "chrome", "active", "es");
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
