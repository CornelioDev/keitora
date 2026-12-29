// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Packages the built extension for the beta, which people load unpacked. Run it through its
// recipe, which builds the extension first:
//
//     just package-extension
//
// It writes target/extension/keitora-extension-<version>.zip, with everything in one folder,
// keitora-extension/. The only change to the build is the `key` of extension/beta-key.json,
// added to the manifest in the zip: browsers derive an unpacked extension's id from it, so the
// id is the same on every computer and the MSI's native messaging manifests can allow it
// (ADR-0039). extension/dist stays without it, as that build is also for the stores.
//
// The same build always gives the same bytes: the files are sorted, with a fixed date, and
// stored without compression, whose output could change with the version of Node.js.
//
// Exit codes: 0 when done, 1 when something is wrong, which it says. No zip is left then, not
// even an earlier one.
//
// Node.js runs the TypeScript import below by itself since 22.18, with a warning that this is
// experimental.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { crc32 } from "node:zlib";

import { manifestVersion } from "../extension/src/manifest-version.ts";

const REPOSITORY_ROOT = fileURLToPath(new URL("..", import.meta.url));
const EXTENSION = join(REPOSITORY_ROOT, "extension");
const DIST = join(EXTENSION, "dist");
const OUTPUT = join(REPOSITORY_ROOT, "target", "extension");

/** The one folder at the top of the zip. */
const TOP = "keitora-extension/";

/** 1 January 1980, the first date a zip can hold, in its MS-DOS format. */
const DOS_DATE = 0x0021;

function readJson(path) {
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } catch (error) {
    throw new Error(`Can't read ${relative(REPOSITORY_ROOT, path)}: ${error.message}`);
  }
}

/**
 * The id browsers give an unpacked extension with this `key`: the first 16 bytes of the key's
 * SHA-256, with each hexadecimal digit as a letter from a to p.
 */
function extensionId(key) {
  const hash = createHash("sha256").update(Buffer.from(key, "base64")).digest("hex");
  return hash.slice(0, 32).replace(/./g, (digit) => "abcdefghijklmnop"[parseInt(digit, 16)]);
}

/** The key of extension/beta-key.json; throws if the id next to it isn't the key's. */
function betaKey() {
  const { key, id } = readJson(join(EXTENSION, "beta-key.json"));
  const expected = extensionId(String(key));
  if (id !== expected) {
    throw new Error(`extension/beta-key.json has the id ${id}, but its key gives ${expected}.`);
  }
  return key;
}

/** The manifest of the build, for the project's `version`; throws if it is another one's. */
function builtManifest(version) {
  const path = join(DIST, "manifest.json");
  if (!existsSync(path)) {
    throw new Error("There is no build in extension/dist. Run `pnpm --dir extension build`.");
  }
  const manifest = readJson(path);
  if ("key" in manifest) {
    throw new Error("extension/dist/manifest.json already has a key, which the stores' build must not.");
  }
  const expected = manifestVersion(version);
  if (manifest.version !== expected) {
    throw new Error(
      `extension/dist is version ${manifest.version}, but ${version} in extension/package.json` +
        ` needs ${expected}. Build the extension again.`,
    );
  }
  return manifest;
}

/** A zip with `files`, a list of `[name, contents]`, in that order and uncompressed. */
function zip(files) {
  const entries = [];
  const directory = [];
  let offset = 0;
  for (const [name, data] of files) {
    const nameBytes = Buffer.from(name, "utf8");
    // The fields that both of the entry's headers share.
    const fields = Buffer.alloc(26);
    fields.writeUInt16LE(20, 0); // Version needed to read it: 2.0
    fields.writeUInt16LE(0x0800, 2); // Names are UTF-8
    fields.writeUInt16LE(0, 4); // Method: stored
    fields.writeUInt16LE(0, 6); // Time: midnight
    fields.writeUInt16LE(DOS_DATE, 8);
    fields.writeUInt32LE(crc32(data), 10);
    fields.writeUInt32LE(data.length, 14); // Compressed size
    fields.writeUInt32LE(data.length, 18); // Size
    fields.writeUInt16LE(nameBytes.length, 22); // The extra field's length, at 24, is 0

    const local = Buffer.concat([Buffer.from("PK\x03\x04", "latin1"), fields, nameBytes, data]);
    entries.push(local);

    const madeBy = Buffer.from([20, 0]); // Version 2.0, MS-DOS
    const rest = Buffer.alloc(14); // No comment, disk 0, no attributes
    rest.writeUInt32LE(offset, 10);
    directory.push(Buffer.from("PK\x01\x02", "latin1"), madeBy, fields, rest, nameBytes);
    offset += local.length;
  }

  const list = Buffer.concat(directory);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", "latin1");
  end.writeUInt16LE(files.length, 8);
  end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(list.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...entries, list, end]);
}

/** Packages the build and returns the zip's path. */
function build() {
  // Nothing from an earlier run can pass for this one if it fails.
  rmSync(OUTPUT, { recursive: true, force: true });

  const { version } = readJson(join(EXTENSION, "package.json"));
  const manifest = { ...builtManifest(version), key: betaKey() };
  const files = readdirSync(DIST, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => relative(DIST, join(entry.parentPath, entry.name)).replaceAll("\\", "/"))
    .sort()
    .map((path) => [
      TOP + path,
      path === "manifest.json"
        ? Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`)
        : readFileSync(join(DIST, path)),
    ]);

  const output = join(OUTPUT, `keitora-extension-${version}.zip`);
  mkdirSync(OUTPUT, { recursive: true });
  writeFileSync(output, zip(files));
  return output;
}

try {
  console.log(`Packaged ${build()}`);
} catch (error) {
  console.error(`Can't package the extension: ${error.message}`);
  process.exitCode = 1;
}
