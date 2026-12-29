// SPDX-License-Identifier: MIT OR Apache-2.0

// What T-6.11's tests share: a copy of the parts of the repository that
// packaging uses, in a temporary folder, so that a test can break them and
// leaves `extension/dist` and `target/` alone; and a reader of zip files.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, relative } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { crc32, inflateRawSync } from "node:zlib";

/** The real repository. */
export const REPOSITORY = fileURLToPath(
  new URL("../../../..", import.meta.url),
);

/** The one folder at the top of the package. */
export const TOP = "keitora-extension/";

export interface BetaKey {
  key: string;
  id: string;
}

/** The committed key and id of the beta's extension. */
export function committedBetaKey(): BetaKey {
  const path = join(REPOSITORY, "extension", "beta-key.json");
  return JSON.parse(readFileSync(path, "utf-8")) as BetaKey;
}

/**
 * The id a browser gives an unpacked extension whose manifest has `key`: the
 * first 16 bytes of the SHA-256 of the key, with each hex digit as a letter
 * from a to p.
 */
export function idOfKey(key: string): string {
  const digest = createHash("sha256").update(Buffer.from(key, "base64"));
  return [...digest.digest("hex").slice(0, 32)]
    .map((digit) => String.fromCharCode(97 + parseInt(digit, 16)))
    .join("");
}

/** The contents of every file under `folder`, by its path with `/`. */
export function filesOf(folder: string): Map<string, Buffer> {
  const files = readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => join(entry.parentPath, entry.name));
  return new Map(
    files.map((path) => [
      relative(folder, path).replaceAll("\\", "/"),
      readFileSync(path),
    ]),
  );
}

/**
 * Copies every file under `from` to `to`. `cpSync` with `recursive` fails
 * in Node.js 22 on Windows, or ends it with no message, if a path isn't ASCII.
 */
function copyFolder(from: string, to: string): void {
  for (const [path, data] of filesOf(from)) {
    mkdirSync(dirname(join(to, path)), { recursive: true });
    writeFileSync(join(to, path), data);
  }
}

// ---------------------------------------------------------------------------
// The copy of the repository
// ---------------------------------------------------------------------------

export interface Result {
  status: number | null;
  /** What it printed, in both streams. */
  output: string;
}

/** What one run of scripts/build-msi.mjs was given. */
export interface MsiCall {
  args: string[];
  chrome?: string;
  edge?: string;
}

export class RepositoryCopy {
  private readonly folder = mkdtempSync(join(tmpdir(), "keitora-t6-11-"));
  readonly root = join(this.folder, "repository");
  readonly extension = join(this.root, "extension");
  readonly dist = join(this.extension, "dist");

  /** `builtDist` is a build of the extension. */
  constructor(private readonly builtDist: string) {
    mkdirSync(join(this.root, "apps", "desktop"), { recursive: true });
    for (const folder of ["scripts", "extension/src"]) {
      copyFolder(join(REPOSITORY, folder), join(this.root, folder));
    }
    for (const file of [
      "justfile",
      "extension/package.json",
      "extension/beta-key.json",
    ]) {
      // A missing file is for the program under test to complain about.
      if (existsSync(join(REPOSITORY, file))) {
        copyFileSync(join(REPOSITORY, file), join(this.root, file));
      }
    }
    copyFolder(builtDist, this.dist);
  }

  remove(): void {
    rmSync(this.folder, { recursive: true, force: true });
  }

  /** Changes a JSON file of `extension/`. */
  edit(path: string, change: Record<string, unknown>): void {
    const file = join(this.extension, path);
    const value = JSON.parse(readFileSync(file, "utf-8")) as object;
    writeFileSync(file, JSON.stringify({ ...value, ...change }, null, 2));
  }

  /** Runs `node scripts/package-extension.mjs`. */
  package(env: Record<string, string> = {}): Result {
    const script = join(this.root, "scripts", "package-extension.mjs");
    return this.run(process.execPath, [script], env);
  }

  /** The names of the files in `target/extension`. */
  packages(): string[] {
    const folder = join(this.root, "target", "extension");
    return existsSync(folder) ? [...filesOf(folder).keys()] : [];
  }

  /** The only file in `target/extension`. */
  zip(): Buffer {
    const [name, ...others] = this.packages();
    if (name === undefined || others.length > 0) {
      throw new Error(`Not one package: ${this.packages().join(", ")}`);
    }
    return readFileSync(join(this.root, "target", "extension", name));
  }

  /**
   * Runs `just beta` from a copy with no build of the extension, without
   * building programs or an MSI: `cargo` and `dotnet` do nothing, `pnpm` only
   * "builds" the extension, by copying the build, and scripts/build-msi.mjs
   * is recorded instead of run. `env` is the caller's environment.
   */
  justBeta(env: Record<string, string>): Result & { msi: MsiCall[] } {
    const bin = join(this.folder, "bin");
    const record = join(this.folder, "record.jsonl");
    const recorder = join(this.folder, "recorder.mjs");
    rmSync(this.dist, { recursive: true, force: true });
    mkdirSync(bin);
    writeFileSync(record, "");
    writeFileSync(join(bin, "cargo.cmd"), "@exit /b 0\r\n");
    writeFileSync(join(bin, "dotnet.cmd"), "@exit /b 0\r\n");
    writeFileSync(join(bin, "pnpm.cmd"), '@node "%~dp0pnpm.mjs" %*\r\n');
    writeFileSync(
      join(bin, "pnpm.mjs"),
      `import { copyFileSync, mkdirSync, readdirSync } from "node:fs";
      import { dirname, join } from "node:path";
      const { KEITORA_T611_BUILT: from, KEITORA_T611_DIST: to } = process.env;
      const where = [process.cwd(), ...process.argv.slice(2)];
      const extension = where.some((path) => /(^|[\\\\/])extension[\\\\/]?$/.test(path));
      if (extension && process.argv.includes("build")) {
        for (const path of readdirSync(from, { recursive: true })) {
          if (!/\\.\\w+$/.test(path)) continue;
          mkdirSync(dirname(join(to, path)), { recursive: true });
          copyFileSync(join(from, path), join(to, path));
        }
      }`,
    );
    // Loaded by every Node.js process of the recipe, before its script.
    writeFileSync(
      recorder,
      `import { appendFileSync } from "node:fs";
      if (/build-msi\\.mjs$/.test(process.argv[1] ?? "")) {
        const call = {
          args: process.argv.slice(2),
          chrome: process.env.KEITORA_CHROME_EXTENSION_ID,
          edge: process.env.KEITORA_EDGE_EXTENSION_ID,
        };
        appendFileSync(process.env.KEITORA_T611_RECORD, JSON.stringify(call) + "\\n");
        process.exit(0);
      }`,
    );
    const result = this.run("just", ["beta"], {
      ...env,
      PATH: [bin, process.env.PATH ?? ""].join(delimiter),
      NODE_OPTIONS: `--import=${pathToFileURL(recorder).href}`,
      KEITORA_T611_RECORD: record,
      KEITORA_T611_BUILT: this.builtDist,
      KEITORA_T611_DIST: this.dist,
    });
    const msi = readFileSync(record, "utf-8")
      .split("\n")
      .filter((line) => line !== "")
      .map((line) => JSON.parse(line) as MsiCall);
    return { ...result, msi };
  }

  private run(
    program: string,
    args: string[],
    env: Record<string, string>,
  ): Result {
    // Windows ignores the case of names, so `Path` must not stay next to `PATH`.
    const inherited = Object.entries(process.env).filter(
      ([name]) => !(name.toUpperCase() in env),
    );
    const result = spawnSync(program, args, {
      cwd: this.root,
      encoding: "utf8",
      env: { ...Object.fromEntries(inherited), ...env },
      timeout: 60_000,
    });
    if (result.error) {
      throw new Error(`Couldn't run ${program}, which must be on PATH`, {
        cause: result.error,
      });
    }
    return { status: result.status, output: result.stdout + result.stderr };
  }
}

// ---------------------------------------------------------------------------
// Zip files
// ---------------------------------------------------------------------------

/**
 * The files of a zip, in order, as `[name, contents]`. It throws on anything
 * that could make two programs read different files from it: names that differ
 * between its two lists, a comment, bytes after the list, or a wrong checksum.
 */
export function readZip(zip: Buffer): [string, Buffer][] {
  const end = zip.length - 22;
  if (end < 0 || zip.readUInt32LE(end) !== 0x06054b50) {
    throw new Error("Not a zip, or one with a comment");
  }
  const files: [string, Buffer][] = [];
  let at = zip.readUInt32LE(end + 16);
  for (let left = zip.readUInt16LE(end + 10); left > 0; left -= 1) {
    const local = zip.readUInt32LE(at + 42);
    if (
      zip.readUInt32LE(at) !== 0x02014b50 ||
      zip.readUInt32LE(local) !== 0x04034b50
    ) {
      throw new Error("A broken entry");
    }
    const nameEnd = at + 46 + zip.readUInt16LE(at + 28);
    const name = zip.toString("utf8", at + 46, nameEnd);
    const localNameEnd = local + 30 + zip.readUInt16LE(local + 26);
    if (zip.toString("utf8", local + 30, localNameEnd) !== name) {
      throw new Error(`Two names for ${name}`);
    }
    const start = localNameEnd + zip.readUInt16LE(local + 28);
    const stored = zip.subarray(start, start + zip.readUInt32LE(at + 20));
    const method = zip.readUInt16LE(at + 10);
    if (method !== 0 && method !== 8) {
      throw new Error(`${name} uses the method ${String(method)}`);
    }
    const data = method === 8 ? inflateRawSync(stored) : stored;
    if (
      data.length !== zip.readUInt32LE(at + 24) ||
      crc32(data) !== zip.readUInt32LE(at + 16)
    ) {
      throw new Error(`${name} is damaged`);
    }
    files.push([name, data]);
    at = nameEnd + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32);
  }
  if (at !== end) {
    throw new Error("Bytes after the list of files");
  }
  return files;
}
