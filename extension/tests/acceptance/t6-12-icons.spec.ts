// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.12, app and extension icons (docs/roadmap.md). Test
// depth: standard. The app's icons are checked here too, so that one PNG
// reader serves both.
//
//  - AC-1 the app's icons are Keitora's, and icon.ico is as Tauri needs it
//      no_icon_of_the_app_is_still_the_default_of_tauri
//      the_icons_the_bundle_names_exist_and_show_the_tomato
//      the_ico_has_every_size_readable_and_32_pixels_first
//  - AC-2 the MSI uses that icon
//      the_msi_uses_the_icon_of_the_app
//  - AC-3 the built extension declares its icons
//      the_built_extension_declares_png_icons_of_the_right_sizes
//
// AC-4 (the icons stand out on light and dark taskbars) is checked by eye.

import { createHash } from "node:crypto";
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { inflateSync } from "node:zlib";

import { build } from "vite";
import { describe, expect, it } from "vitest";

const repository = fileURLToPath(new URL("../../..", import.meta.url));
const tauri = join(repository, "apps", "desktop", "src-tauri");
const icons = join(tauri, "icons");

/** SHA-256, shortened, of each icon of Tauri's template, as first committed. */
const TAURI_DEFAULTS = [
  "1f3689f6374b0553",
  "69194785eef43239",
  "d151f11e325f7502",
  "fd8658ff0e2c177c",
  "c348fcf2d2f2f971",
  "d46dc2bc568f911b",
  "80d93a5257c89ea5",
  "c3ce70e22ec2ed3e",
  "624dd93ddb1f0d69",
  "f9eca6f00dba41cf",
  "66a6b51da8962a94",
  "fe8da53273722bb6",
  "5412fce324344999",
  "3dc10493b7de48a6",
  "e38ca88e1d5490f3",
  "b5d93c8ec365c08b",
];

interface Image {
  width: number;
  height: number;
  /** Red, green, blue and alpha of each pixel. */
  pixels: [number, number, number, number][];
}

/** Reads an 8-bit RGB or RGBA PNG without interlacing. */
function readPng(file: Buffer): Image {
  expect(file.subarray(0, 8).toString("hex")).toBe("89504e470d0a1a0a");
  const width = file.readUInt32BE(16);
  const height = file.readUInt32BE(20);
  const [depth, colour, , , interlace] = file.subarray(24, 29);
  expect([depth, interlace], "8 bits, no interlacing").toEqual([8, 0]);
  expect([2, 6], "RGB or RGBA").toContain(colour);
  const channels = colour === 6 ? 4 : 3;

  const data: Buffer[] = [];
  for (let at = 8; at < file.length; at += 12 + file.readUInt32BE(at)) {
    if (file.toString("latin1", at + 4, at + 8) === "IDAT") {
      data.push(file.subarray(at + 8, at + 8 + file.readUInt32BE(at)));
    }
  }
  const raw = inflateSync(Buffer.concat(data));
  const stride = width * channels;
  expect(raw.length).toBe(height * (stride + 1));

  const bytes = Buffer.alloc(height * stride);
  for (let i = 0; i < bytes.length; i += 1) {
    const row = Math.floor(i / stride);
    const x = i % stride;
    const filter = raw[row * (stride + 1)];
    const a = x >= channels ? (bytes[i - channels] ?? 0) : 0;
    const b = row > 0 ? (bytes[i - stride] ?? 0) : 0;
    const c =
      row > 0 && x >= channels ? (bytes[i - stride - channels] ?? 0) : 0;
    const p = a + b - c;
    const [pa, pb, pc] = [Math.abs(p - a), Math.abs(p - b), Math.abs(p - c)];
    const paeth = pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
    const predicted = [0, a, b, (a + b) >> 1, paeth][filter ?? 0] ?? 0;
    bytes[i] = (raw[row * (stride + 1) + 1 + x] ?? 0) + predicted;
  }

  const pixels: Image["pixels"] = [];
  for (let at = 0; at < bytes.length; at += channels) {
    const [r = 0, g = 0, b = 0, alpha = 255] = bytes.subarray(
      at,
      at + channels,
    );
    pixels.push([r, g, b, alpha]);
  }
  return { width, height, pixels };
}

/** Reads one image of an .ico: a PNG, or a 32-bit bitmap. */
function readIcoImage(data: Buffer): Image {
  if (data.readUInt32BE(0) === 0x89504e47) {
    return readPng(data);
  }
  expect(data.readUInt32LE(0), "bitmap header").toBe(40);
  expect(data.readUInt16LE(14), "bits per pixel").toBe(32);
  const width = data.readInt32LE(4);
  // The height counts the transparency mask too.
  const height = data.readInt32LE(8) / 2;
  expect(data.length).toBeGreaterThanOrEqual(40 + width * height * 4);
  const pixels: Image["pixels"] = [];
  for (let i = 0; i < width * height; i += 1) {
    const [b = 0, g = 0, r = 0, alpha = 0] = data.subarray(40 + i * 4);
    pixels.push([r, g, b, alpha]);
  }
  return { width, height, pixels };
}

/** Whether the tomato's red, #D7261E, covers at least 5 % of the image. */
function showsTheTomato({ pixels }: Image): boolean {
  const red = pixels.filter(
    ([r, g, b, alpha]) =>
      alpha > 250 &&
      Math.abs(r - 0xd7) <= 6 &&
      Math.abs(g - 0x26) <= 6 &&
      Math.abs(b - 0x1e) <= 6,
  );
  return red.length >= pixels.length * 0.05;
}

describe("the app's icons", () => {
  it("no_icon_of_the_app_is_still_the_default_of_tauri", () => {
    const left = readdirSync(icons, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isFile())
      .filter((entry) => {
        const file = readFileSync(join(entry.parentPath, entry.name));
        const hash = createHash("sha256").update(file).digest("hex");
        return TAURI_DEFAULTS.includes(hash.slice(0, 16));
      })
      .map((entry) => entry.name);

    expect(left).toEqual([]);
  });

  it("the_icons_the_bundle_names_exist_and_show_the_tomato", () => {
    const config = JSON.parse(
      readFileSync(join(tauri, "tauri.conf.json"), "utf-8"),
    ) as { bundle: { icon: string[] } };
    const named = config.bundle.icon;

    expect(named).toContain("icons/icon.ico");
    for (const name of named) {
      expect(existsSync(join(tauri, name)), name).toBe(true);
      if (name.endsWith(".png")) {
        const image = readPng(readFileSync(join(tauri, name)));
        expect(showsTheTomato(image), name).toBe(true);
      }
    }
  });

  it("the_ico_has_every_size_readable_and_32_pixels_first", () => {
    const file = readFileSync(join(icons, "icon.ico"));
    expect([file.readUInt16LE(0), file.readUInt16LE(2)]).toEqual([0, 1]);

    const sizes = Array.from({ length: file.readUInt16LE(4) }, (_, index) => {
      const entry = 6 + index * 16;
      // A width or height of 0 means 256.
      const size = file.readUInt8(entry) || 256;
      expect(file.readUInt8(entry + 1) || 256).toBe(size);
      const length = file.readUInt32LE(entry + 8);
      const offset = file.readUInt32LE(entry + 12);
      expect(offset + length).toBeLessThanOrEqual(file.length);
      const image = readIcoImage(file.subarray(offset, offset + length));
      expect([image.width, image.height]).toEqual([size, size]);
      expect(showsTheTomato(image), `${String(size)} px`).toBe(true);
      return size;
    });

    expect(sizes).toEqual(expect.arrayContaining([16, 24, 32, 48, 256]));
    // Tauri takes the first image for the window and the tray.
    expect(sizes[0]).toBe(32);
  });

  it("the_msi_uses_the_icon_of_the_app", () => {
    const wxs = readFileSync(
      join(repository, "installer", "keitora.wxs"),
      "utf-8",
    );

    expect(wxs).toMatch(/<Icon [^>]*src-tauri\\icons\\icon\.ico"/);
  });
});

describe("the extension's icons", () => {
  it("the_built_extension_declares_png_icons_of_the_right_sizes", async () => {
    const outDir = mkdtempSync(join(tmpdir(), "keitora-t6-12-"));
    try {
      await build({
        root: join(repository, "extension"),
        logLevel: "silent",
        build: { outDir, emptyOutDir: true },
      });
      const { icons: declared = {} } = JSON.parse(
        readFileSync(join(outDir, "manifest.json"), "utf-8"),
      ) as { icons?: Record<string, string> };

      expect(Object.keys(declared)).toEqual(
        expect.arrayContaining(["16", "32", "48", "128"]),
      );
      for (const [size, path] of Object.entries(declared)) {
        expect(existsSync(join(outDir, path)), path).toBe(true);
        const image = readPng(readFileSync(join(outDir, path)));
        expect([image.width, image.height], path).toEqual([+size, +size]);
        expect(showsTheTomato(image), path).toBe(true);
      }
    } finally {
      rmSync(outDir, { recursive: true, force: true });
    }
  }, 120_000);
});
