// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

import { build } from "vite";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { iconNames } from "../vite.config";

import { manifestVersion } from "./manifest-version";

const root = fileURLToPath(new URL("..", import.meta.url));

describe("iconNames", () => {
  it("takes only the icons Keitora draws", () => {
    expect(
      iconNames([
        "Thumbs.db",
        "desktop.ini",
        "icon-128.png",
        "icon-128.png.bak",
        "icon-16 (1).png",
        "icon-16.png",
        "icon-.png",
        "icon-48.svg",
        "my-icon-32.png",
      ]),
    ).toEqual(["icon-128.png", "icon-16.png"]);
  });
});

// Builds with the real vite.config.ts, into a temporary directory so that the
// test leaves dist/ alone.
describe("the build output", () => {
  let outDir: string;

  beforeAll(async () => {
    outDir = mkdtempSync(join(tmpdir(), "keitora-extension-build-"));
    await build({
      root,
      logLevel: "silent",
      build: { outDir, emptyOutDir: true },
    });
  });

  afterAll(() => {
    rmSync(outDir, { recursive: true, force: true });
  });

  it("contains exactly the files the browser needs", () => {
    const files = readdirSync(outDir, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isFile())
      .map((entry) =>
        relative(outDir, join(entry.parentPath, entry.name)).replaceAll(
          "\\",
          "/",
        ),
      )
      .sort();

    expect(files).toEqual([
      "_locales/en/messages.json",
      "_locales/es/messages.json",
      "block-page/block-page.css",
      "block-page/block-page.js",
      "block-page/index.html",
      "icons/icon-128.png",
      "icons/icon-16.png",
      "icons/icon-32.png",
      "icons/icon-48.png",
      "manifest.json",
      "popup/index.html",
      "popup/popup.css",
      "popup/popup.js",
      "service-worker.js",
      // What the pages and the service worker share (T-4.2, T-6.16).
      "shared/block-state.js",
      "shared/page.js",
      "shared/session-state.js",
    ]);
  });

  it("changes only the manifest's version, and its service worker exists", () => {
    const source = JSON.parse(
      readFileSync(new URL("manifest.json", import.meta.url), "utf-8"),
    ) as Record<string, unknown>;
    const { version: projectVersion } = JSON.parse(
      readFileSync(new URL("../package.json", import.meta.url), "utf-8"),
    ) as { version: string };
    const built = JSON.parse(
      readFileSync(join(outDir, "manifest.json"), "utf-8"),
    ) as { background: { service_worker: string } };

    expect(built).toEqual({
      ...source,
      version: manifestVersion(projectVersion),
    });
    expect(existsSync(join(outDir, built.background.service_worker))).toBe(
      true,
    );
  });
});
