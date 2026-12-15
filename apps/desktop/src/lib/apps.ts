// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * The applications of the Add application dialog (T-3.8): which ones a
 * blocklist already has, the app a file chosen with "Browse for .exe…"
 * becomes, and the target each one is added as.
 *
 * The checks here mirror the service's (`keitora_core::model`) so that the
 * dialog can say at once what is wrong; the service stays the authority and
 * validates every list it is sent.
 */

import type { AppTarget } from "@/lib/blocklist";
import { MAX_NAME_BYTES, utf8Length } from "@/lib/blocklist";

/** Longest application path or file name the service accepts, in bytes (MAX_APP_ID_LEN). */
export const MAX_APP_ID_BYTES = 1024;

/** An application the dialog can add: a name, its file name and its full path. */
export interface PickedApp {
  /** The name shown, and stored in the target. */
  name: string;
  /** The file name, such as `steam.exe`. */
  exe: string;
  /** The full path, such as `C:\Games\Steam\steam.exe`. */
  path: string;
}

/** Why a chosen file can't be added. */
export type PathProblem = "notADrivePath" | "notAnExe" | "tooLong" | "invalid";

/** What a chosen path becomes: an app, or why it can't be one. */
export type BrowsedApp =
  { ok: true; app: PickedApp } | { ok: false; problem: PathProblem };

/**
 * Characters the service refuses in any text: category Cc, the line and
 * paragraph separators, the byte order mark and the bidirectional controls
 * (`is_forbidden` in keitora-core).
 */
const FORBIDDEN =
  /[\p{Cc}\u2028\u2029\uFEFF\u200E\u200F\u202A-\u202E\u2066-\u2069]/u;

/** A full path that starts with a drive, such as `C:\`, as the service requires. */
const DRIVE_PATH = /^[A-Za-z]:\\/;

/** The extension of a program, any case. */
const EXE = /\.exe$/i;

/** The key that tells two paths or file names apart: Windows ignores case. */
export function pathKey(path: string): string {
  return path.toLowerCase();
}

/** The file name at the end of a path: the text after its last separator. */
export function fileNameOf(path: string): string {
  return path.slice(
    Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/")) + 1,
  );
}

/**
 * Whether the app targets `apps` already cover the program at `path`: one
 * with the same path, ignoring case, or, for a target without a path, one
 * with the same file name, ignoring case.
 */
export function isInList(
  apps: readonly AppTarget[],
  path: string,
  exe: string,
): boolean {
  return apps.some(({ ids }) => {
    const targetPath = ids.windows_path ?? null;
    if (targetPath !== null) return pathKey(targetPath) === pathKey(path);
    const targetExe = ids.windows_exe ?? null;
    return targetExe !== null && pathKey(targetExe) === pathKey(exe);
  });
}

/**
 * The app a path chosen with "Browse for .exe…" becomes, or why it can't
 * be added: it must be a full path on a drive (`C:\…`, never a network
 * path), to a file whose name ends in `.exe`, at most
 * {@link MAX_APP_ID_BYTES} long, with no character the service refuses.
 * Its name is the file name without `.exe`, cut to {@link MAX_NAME_BYTES}.
 */
export function browsedApp(path: string): BrowsedApp {
  const exe = fileNameOf(path);
  if (!DRIVE_PATH.test(path)) return { ok: false, problem: "notADrivePath" };
  if (!EXE.test(exe)) return { ok: false, problem: "notAnExe" };
  if (utf8Length(path) > MAX_APP_ID_BYTES) {
    return { ok: false, problem: "tooLong" };
  }
  if (FORBIDDEN.test(path)) return { ok: false, problem: "invalid" };
  const stem = exe.replace(EXE, "");
  const name = cutToBytes(stem === "" ? exe : stem, MAX_NAME_BYTES);
  return { ok: true, app: { name, exe, path } };
}

/** The target an app is added as: its name, file name and path. */
export function appTargetOf(app: PickedApp): AppTarget {
  return {
    kind: "app",
    name: app.name,
    ids: { windows_exe: app.exe, windows_path: app.path },
  };
}

/**
 * The letter of an app's avatar: the first letter or digit of its name,
 * else of its file name, in upper case; `?` if neither has one.
 */
export function avatarLetter(name: string, exe = ""): string {
  const letter = /[\p{L}\p{N}]/u.exec(name) ?? /[\p{L}\p{N}]/u.exec(exe);
  return letter === null ? "?" : letter[0].toLocaleUpperCase();
}

/**
 * `text` cut to at most `max` bytes of UTF-8, on a character boundary (a
 * code point is never split), as the service cuts a long app name.
 */
export function cutToBytes(text: string, max: number): string {
  let bytes = 0;
  let cut = "";
  for (const char of text) {
    bytes += utf8Length(char);
    if (bytes > max) break;
    cut += char;
  }
  return cut;
}
