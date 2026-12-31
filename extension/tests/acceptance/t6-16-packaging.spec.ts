// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.16, "Timer in the extension" (docs/roadmap.md): the
// popup ships, and it needs nothing new from the browser. The permissions and
// the web accessible resources, which must not name the popup, are pinned in
// t4-2-manifest.spec.ts.
//
//  - AC-2 the icon opens the popup
//      the_icon_opens_the_popup
//      the_build_ships_the_popup_with_everything_it_loads
//  - AC-3 no new browser permission
//      the_icon_opens_the_popup (the `action` key needs none)

import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { build } from "vite";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

const root = fileURLToPath(new URL("../..", import.meta.url));

describe("the popup's packaging", () => {
  let outDir: string;

  beforeAll(async () => {
    outDir = mkdtempSync(join(tmpdir(), "keitora-popup-"));
    await build({
      root,
      logLevel: "silent",
      build: { outDir, emptyOutDir: true },
    });
  }, 120_000);

  afterAll(() => {
    rmSync(outDir, { recursive: true, force: true });
  });

  function built(file: string): string {
    return readFileSync(join(outDir, file), "utf-8");
  }

  it("the_icon_opens_the_popup", () => {
    const manifest = JSON.parse(built("manifest.json")) as {
      icons: Record<string, string>;
      action?: Record<string, unknown>;
    };

    expect(manifest.action).toMatchObject({
      default_popup: "popup/index.html",
      default_title: "__MSG_extensionName__",
    });
    const icons = manifest.action?.default_icon as Record<string, string>;
    expect(Object.keys(icons ?? {})).not.toEqual([]);
    for (const icon of Object.values(icons)) {
      expect(Object.values(manifest.icons)).toContain(icon);
    }
  });

  it("the_build_ships_the_popup_with_everything_it_loads", () => {
    const html = built("popup/index.html");

    expect(html).not.toMatch(/<script(?![^>]*\ssrc=)/i);
    expect(html).not.toMatch(/\b(src|href)\s*=\s*["']https?:/i);
    for (const file of ["popup/popup.js", "popup/popup.css"]) {
      expect(existsSync(join(outDir, file)), file).toBe(true);
      expect(html).toContain(file.replace("popup/", ""));
    }
  });
});
