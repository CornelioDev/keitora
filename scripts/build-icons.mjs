// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Draws the icons of the desktop app and the extension from the SVG files in
// docs/assets/brand. Run it through its recipe, which installs the Tauri CLI first, and
// commit what it changes:
//
//     just icons
//
// `tauri icon` turns the SVG files into PNG files. It can write an .ico too, but from one
// drawing, and small sizes have drawings of their own, so this script puts it together.

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const REPOSITORY_ROOT = fileURLToPath(new URL("..", import.meta.url));
const BRAND = join(REPOSITORY_ROOT, "docs", "assets", "brand");
const DESKTOP = join(REPOSITORY_ROOT, "apps", "desktop");
const APP_ICONS = join(DESKTOP, "src-tauri", "icons");
const EXTENSION_ICONS = join(REPOSITORY_ROOT, "extension", "src", "icons");

/** The sizes in pixels that each drawing is for. */
const DRAWINGS = {
  "keitora-icon-16.svg": [16],
  "keitora-icon-small.svg": [24, 32],
  "keitora-icon.svg": [48, 128, 256],
};

/** The images of icon.ico. Tauri shows the first one in the window and the tray. */
const ICO_SIZES = [32, 16, 24, 48, 256];

const EXTENSION_SIZES = [16, 32, 48, 128];

/** An .ico with `images`, a list of `{ size, png }`, in that order. */
function ico(images) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(1, 2); // Type: icon
  header.writeUInt16LE(images.length, 4);

  let offset = header.length + images.length * 16;
  const entries = images.map(({ size, png }) => {
    const entry = Buffer.alloc(16);
    entry.writeUInt8(size % 256, 0); // Width and height: 0 means 256
    entry.writeUInt8(size % 256, 1);
    entry.writeUInt16LE(1, 4); // Color planes
    entry.writeUInt16LE(32, 6); // Bits per pixel
    entry.writeUInt32LE(png.length, 8);
    entry.writeUInt32LE(offset, 12);
    offset += png.length;
    return entry;
  });
  return Buffer.concat([header, ...entries, ...images.map(({ png }) => png)]);
}

const work = mkdtempSync(join(tmpdir(), "keitora-icons-"));
try {
  const tauri = join(DESKTOP, "node_modules", "@tauri-apps", "cli", "tauri.js");
  for (const [drawing, sizes] of Object.entries(DRAWINGS)) {
    const png = sizes.flatMap((size) => ["--png", String(size)]);
    execFileSync(process.execPath, [tauri, "icon", join(BRAND, drawing), "--output", work, ...png], {
      cwd: DESKTOP,
      stdio: "inherit",
    });
  }
  const drawn = (size) => join(work, `${size}x${size}.png`);

  mkdirSync(APP_ICONS, { recursive: true });
  copyFileSync(drawn(32), join(APP_ICONS, "32x32.png"));
  copyFileSync(drawn(128), join(APP_ICONS, "128x128.png"));
  copyFileSync(drawn(256), join(APP_ICONS, "128x128@2x.png"));
  const images = ICO_SIZES.map((size) => ({ size, png: readFileSync(drawn(size)) }));
  writeFileSync(join(APP_ICONS, "icon.ico"), ico(images));

  mkdirSync(EXTENSION_ICONS, { recursive: true });
  for (const size of EXTENSION_SIZES) {
    copyFileSync(drawn(size), join(EXTENSION_ICONS, `icon-${size}.png`));
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}
