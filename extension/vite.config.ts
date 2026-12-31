// SPDX-License-Identifier: MIT OR Apache-2.0

import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath, URL } from "node:url";

import { defineConfig, type Plugin } from "vite";

import { manifestVersion } from "./src/manifest-version";

const srcDir = new URL("./src/", import.meta.url);
const packageJson = new URL("./package.json", import.meta.url);

/**
 * The messages of every locale, relative to src/. They keep the same paths in
 * dist/, because the browser looks for `_locales/<locale>/messages.json` at the
 * root of the extension.
 */
function localeFiles(): string[] {
  const locales = readdirSync(new URL("_locales/", srcDir));
  return locales.map((locale) => `_locales/${locale}/messages.json`);
}

/** The folders of the extension's pages: the block page and the popup. */
const PAGES = ["block-page", "popup"];

/**
 * The markup and stylesheets of the extension's pages, relative to src/. They
 * are plain files that need no bundling, and they keep their paths in dist/,
 * so that a page's own `./block-page.js` and `./block-page.css` resolve there
 * as they do in src/. The manifest names `block-page/index.html` and
 * `popup/index.html` the same way.
 */
function pageFiles(): string[] {
  return PAGES.flatMap((page) =>
    readdirSync(new URL(`${page}/`, srcDir))
      .filter((name) => name === "index.html" || name.endsWith(".css"))
      .map((name) => `${page}/${name}`),
  );
}

/**
 * The names in `names` that `just icons` gives the icons it draws. Anything
 * else that ends up in src/icons/, such as a file the system or an editor
 * leaves there, does not ship (#337).
 */
export function iconNames(names: string[]): string[] {
  return names.filter((name) => /^icon-\d+\.png$/.test(name));
}

/** The icons the manifest names, relative to src/. */
function iconFiles(): string[] {
  const names = iconNames(readdirSync(new URL("icons/", srcDir)));
  return names.map((name) => `icons/${name}`);
}

/**
 * Writes the manifest into the build output, also at the root, with the version
 * from package.json, which release-please keeps up to date. The `version` in
 * src/manifest.json is only there for the unit tests and never ships.
 */
function manifestWithProjectVersion(): string {
  const { version } = JSON.parse(readFileSync(packageJson, "utf-8")) as {
    version: string;
  };
  const manifest = JSON.parse(
    readFileSync(new URL("manifest.json", srcDir), "utf-8"),
  ) as Record<string, unknown>;

  return `${JSON.stringify({ ...manifest, version: manifestVersion(version) }, null, 2)}\n`;
}

/** Copies the files the browser reads directly into the build output. */
function copyStaticFiles(): Plugin {
  return {
    name: "keitora:copy-static-files",
    buildStart() {
      this.addWatchFile(fileURLToPath(packageJson));
      this.addWatchFile(fileURLToPath(new URL("manifest.json", srcDir)));
      this.emitFile({
        type: "asset",
        fileName: "manifest.json",
        source: manifestWithProjectVersion(),
      });

      for (const fileName of [
        ...localeFiles(),
        ...pageFiles(),
        ...iconFiles(),
      ]) {
        const path = new URL(fileName, srcDir);
        this.addWatchFile(fileURLToPath(path));
        this.emitFile({
          type: "asset",
          fileName,
          // As bytes: decoding the icons as text would corrupt them.
          source: readFileSync(path),
        });
      }
    },
  };
}

// https://vite.dev/config/
export default defineConfig({
  plugins: [copyStaticFiles()],

  // Everything the extension ships is listed in this file: there is no
  // public/ directory copied in as well.
  publicDir: false,

  build: {
    rolldownOptions: {
      // An extension has no index.html: each entry point is a script that
      // the manifest or an extension page names. Add new ones here. The key
      // is the path the entry gets in dist/, without the extension.
      input: {
        "service-worker": fileURLToPath(new URL("service-worker.ts", srcDir)),
        "block-page/block-page": fileURLToPath(
          new URL("block-page/block-page.ts", srcDir),
        ),
        "popup/popup": fileURLToPath(new URL("popup/popup.ts", srcDir)),
      },
      output: {
        // The manifest needs a fixed file name, so no content hash.
        entryFileNames: "[name].js",
        // Code that more than one entry imports, such as the block page's
        // state checks that the service worker also runs, goes to one file
        // per module here, also without a hash, so that the build's files
        // stay the same from one build to the next.
        chunkFileNames: "shared/[name].js",
      },
    },
  },
});
