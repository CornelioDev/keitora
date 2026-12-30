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
//  - AC-2 the sidebar's footer, under the service status, shows the
//    extension's status: one summary line, and a row for each browser
//    without site access (T-6.14 replaced the row per browser)
//      the_sidebar_sums_up_the_extension_in_one_line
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
// - Since T-6.14 the sidebar has rows only for browsers without site
//   access, under one summary line (t6-14-sidebar.spec.ts).
// - A row is an element whose text names one browser ("Chrome", "Edge",
//   such as "Google Chrome" and "Microsoft Edge" in the mockup) and its
//   status, and no other browser (Brave since T-4.7).
// - The rows, statuses and texts are in support/t4-6-extension-status.ts,
//   shared with t4-7-brave-status.spec.ts. The statuses read, in English and
//   Spanish: `active` "Extension active" /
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

  it("the_sidebar_sums_up_the_extension_in_one_line", async () => {
    serveService();
    serveStatuses("inactive", "active");
    const shell = await mountShell();
    await settle();

    await eventually(() => {
      expect(readableText(sidebarOf(shell))).toMatch(SUMMARY.en.active(1));
    });
  });

  it("a_status_change_from_the_service_updates_both_places", async () => {
    serveService();
    serveStatuses("active", "active");
    const shell = await openSettings();
    await eventually(() => {
      expectRow(mainArea(shell), "chrome", "active");
      expect(readableText(sidebarOf(shell))).toMatch(SUMMARY.en.active(2));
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
      }
      expectRow(mainArea(shell), "edge", "inactive");
      expect(readableText(sidebarOf(shell))).toMatch(SUMMARY.en.none);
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
      expectRow(mainArea(shell), "chrome", "unknown");
      expectRow(mainArea(shell), "edge", "unknown");
      expect(readableText(sidebarOf(shell))).toMatch(SUMMARY.en.unknown);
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
      expect(readableText(sidebarOf(shell))).toMatch(SUMMARY.es.active(1));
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
