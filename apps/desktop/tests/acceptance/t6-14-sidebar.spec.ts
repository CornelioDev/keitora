// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.14: "Sidebar: Keitora's own logo, and one line
// for the browsers" (docs/roadmap.md). Test depth: standard. Each browser's
// row in Settings stays covered by t4-6-extension-status.spec.ts and
// t4-7-brave-status.spec.ts.
//
//  - AC-1 the sidebar shows Keitora's icon from docs/assets/brand/ instead
//    of a padlock
//      the_sidebar_shows_keitora_s_own_icon_instead_of_a_padlock
//      the_built_app_ships_the_icon_in_a_form_its_csp_lets_it_show
//  - AC-2 one line sums up the extension in every browser
//      one_line_counts_the_browsers_where_the_extension_is_active
//      with_none_active_the_line_says_so_without_naming_a_browser
//      the_line_reads_unknown_while_the_statuses_are_not_known
//      the_line_reads_in_spanish_with_no_missing_translation
//  - AC-3 a browser without site access still stands out
//      a_browser_without_site_access_has_a_line_of_its_own
//
// Contract (QA's choices; the rest is the developer's):
//
// - The icon is one of the three SVG drawings of docs/assets/brand/, as an
//   `<img>` or inline `<svg>`, decorative (`alt=""` or `aria-hidden`), since
//   the name is next to it.
// - The app's CSP (`default-src 'self'`, src-tauri/tauri.conf.json) stays
//   as it is, so the build must not turn the icon into a `data:` URI, which
//   Vite does by default with files under 4 kB.
// - The summary's texts are SUMMARY in support/t4-6-extension-status.ts.
// - A browser is named in the sidebar only if it has no site access.

import { focusManager } from "@tanstack/vue-query";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  cleanupShell,
  mountShell,
  sidebarOf,
  type Shell,
} from "./support/t3-3-shell";
import { readableText, serveService, settle } from "./support/t3-4-timer";
import {
  BROWSERS,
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

const appRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

/** The start of every shape of the three drawings in docs/assets/brand/. */
const SHAPES = ["icon", "icon-small", "icon-16"].flatMap((name) => {
  const file = resolve(appRoot, `../../docs/assets/brand/keitora-${name}.svg`);
  return [...readFileSync(file, "utf8").matchAll(/\sd="([^"]{20,})"/g)].map(
    (match) => (match[1] ?? "").slice(0, 20),
  );
});

const drawsTheBrand = (text: string) =>
  SHAPES.some((shape) => text.includes(shape));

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

async function start(
  chrome: string,
  edge: string,
  brave = "inactive",
  locale: Locale = "en",
): Promise<Shell> {
  serveService();
  serveStatuses(chrome, edge, brave);
  const shell = await mountShell({ locale });
  await settle();
  return shell;
}

async function change(chrome: string, edge: string, brave: string) {
  serveStatuses(chrome, edge, brave);
  tauri.emit({
    type: "extension_status_changed",
    browsers: [
      { browser: "chrome", status: chrome },
      { browser: "edge", status: edge },
      { browser: "brave", status: brave },
    ],
  });
  await settle();
}

/** The sidebar reads `summary`, once, and names only the `named` browsers. */
async function expectSidebar(
  shell: Shell,
  summary: RegExp,
  named: (keyof typeof BROWSERS)[] = [],
): Promise<void> {
  await eventually(() => {
    const text = readableText(sidebarOf(shell));
    const all = new RegExp(summary.source, "gi");
    expect(text.match(all)?.length ?? 0, `${summary} once in: ${text}`).toBe(1);
    for (const [browser, pattern] of Object.entries(BROWSERS)) {
      expect(pattern.test(text), `is ${browser} named in: ${text}`).toBe(
        (named as string[]).includes(browser),
      );
    }
  });
}

describe("Keitora's logo in the sidebar (T-6.14)", () => {
  it("the_sidebar_shows_keitora_s_own_icon_instead_of_a_padlock", async () => {
    const sidebar = sidebarOf(await start("active", "active"));

    expect(sidebar.querySelector('svg[class*="lucide-lock"]')).toBeNull();
    const logos = [...sidebar.querySelectorAll("img, svg")].filter(
      (element) => {
        if (element.tagName !== "IMG") return drawsTheBrand(element.innerHTML);
        const src = element.getAttribute("src") ?? "";
        return (
          /keitora-icon/.test(src) || drawsTheBrand(decodeURIComponent(src))
        );
      },
    );
    expect(logos.length, "one Keitora icon in the sidebar").toBe(1);
    const [logo] = logos as [Element];
    expect(logo.closest("nav")).toBeNull();
    expect(
      logo.getAttribute("alt") === "" ||
        logo.closest('[aria-hidden="true"]') !== null,
      "the icon is decorative: the name is next to it",
    ).toBe(true);
  });

  it("the_built_app_ships_the_icon_in_a_form_its_csp_lets_it_show", () => {
    const outDir = mkdtempSync(join(tmpdir(), "keitora-t6-14-build-"));
    try {
      // Vite's `build()` rather than the `vite build` command, which refuses
      // to run while another test's build of the project is running.
      const script = `import("vite").then((vite) => vite.build({ logLevel: "error", build: { outDir: ${JSON.stringify(outDir)}, emptyOutDir: true } }))`;
      const env = Object.fromEntries(
        Object.entries(process.env).filter(
          ([key]) => !/^(NODE_ENV$|VITEST|TEST$)/.test(key),
        ),
      );
      const result = spawnSync(process.execPath, ["-e", script], {
        cwd: appRoot,
        env,
        encoding: "utf8",
      });
      expect(result.status, `${result.stdout}\n${result.stderr}`).toBe(0);

      const built = readdirSync(outDir, {
        withFileTypes: true,
        recursive: true,
      })
        .filter(
          (entry) =>
            entry.isFile() && /\.(m?js|css|html|svg)$/.test(entry.name),
        )
        .map((entry) =>
          readFileSync(join(entry.parentPath, entry.name), "utf8"),
        );
      expect(
        built.some(drawsTheBrand),
        "the build carries the drawing, as a file or as markup",
      ).toBe(true);
      expect(built.filter((text) => text.includes("data:image/svg"))).toEqual(
        [],
      );
    } finally {
      rmSync(outDir, { recursive: true, force: true });
    }
  }, 180_000);
});

describe("one line for the browsers in the sidebar (T-6.14)", () => {
  it("one_line_counts_the_browsers_where_the_extension_is_active", async () => {
    const shell = await start("active", "active", "inactive");
    await expectSidebar(shell, SUMMARY.en.active(2));

    await change("inactive", "active", "inactive");
    await expectSidebar(shell, SUMMARY.en.active(1));
  });

  it("with_none_active_the_line_says_so_without_naming_a_browser", async () => {
    const shell = await start("inactive", "inactive", "inactive");
    await expectSidebar(shell, SUMMARY.en.none);
  });

  it("a_browser_without_site_access_has_a_line_of_its_own", async () => {
    const shell = await start("active", "no_site_access");
    await expectSidebar(shell, SUMMARY.en.active(1), ["edge"]);
    expectRow(sidebarOf(shell), "edge", "no_site_access");

    await change("no_site_access", "no_site_access", "inactive");
    await expectSidebar(shell, SUMMARY.en.none, ["chrome", "edge"]);
    expectRow(sidebarOf(shell), "chrome", "no_site_access");
    expectRow(sidebarOf(shell), "edge", "no_site_access");

    await change("active", "active", "inactive");
    await expectSidebar(shell, SUMMARY.en.active(2));
  });

  it("the_line_reads_unknown_while_the_statuses_are_not_known", async () => {
    // Not answered yet, then the service can't be reached.
    serveService();
    tauri.on("getextensionstatus", () => new Promise(() => {}));
    const waiting = await mountShell();
    await settle();
    await expectSidebar(waiting, SUMMARY.en.unknown);
    cleanupShell();

    tauri.reset();
    serveService();
    for (const command of ["getstate", "getextensionstatus"]) {
      tauri.on(command, () => {
        throw { code: "service_unavailable" };
      });
    }
    const unreachable = await mountShell();
    await settle();
    await expectSidebar(unreachable, SUMMARY.en.unknown);
  });

  it("the_line_reads_in_spanish_with_no_missing_translation", async () => {
    const warn = vi.spyOn(console, "warn");
    const error = vi.spyOn(console, "error");
    const shell = await start("active", "active", "inactive", "es");
    await expectSidebar(shell, SUMMARY.es.active(2));

    await change("active", "no_site_access", "inactive");
    await expectSidebar(shell, SUMMARY.es.active(1), ["edge"]);
    expectRow(sidebarOf(shell), "edge", "no_site_access", "es");

    await change("inactive", "inactive", "inactive");
    await expectSidebar(shell, SUMMARY.es.none);

    const logged = [...warn.mock.calls, ...error.mock.calls].map((args) =>
      args.map(String).join(" "),
    );
    expect(
      logged.filter((message) => /i18n|translat|missing/i.test(message)),
      "vue-i18n warns when a message is missing",
    ).toEqual([]);
  });
});
