// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * The check for new versions (T-6.20, ADR-0045): asks GitHub for the
 * published releases and picks the newest one that is newer than this app.
 *
 * The answer is untrusted: it is read up to a limit, only tags that are
 * versions are used, nothing else in it is kept, and no address comes from
 * it. The request carries nothing about the user.
 */

/** The list of releases, pre-releases included, newest first. */
const RELEASES_API =
  "https://api.github.com/repos/CornelioDev/keitora/releases?per_page=10";

/** The most of an answer that is read, in bytes. */
export const MAX_ANSWER_BYTES = 2 * 1024 * 1024;

/** The longest version that is accepted, and so shown. */
const MAX_VERSION_LENGTH = 64;

/** How long an answer may take, in milliseconds. */
const TIMEOUT_MS = 30_000;

/** `MAJOR.MINOR.PATCH`, with no leading zeros, and an optional pre-release. */
const VERSION =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?$/;

/** A version's parts, as SemVer orders them. */
interface Version {
  core: string[];
  pre: string[];
}

function parse(version: string): Version | null {
  if (version.length > MAX_VERSION_LENGTH) return null;
  const match = VERSION.exec(version);
  if (match === null) return null;
  return {
    core: [match[1], match[2], match[3]],
    pre: match[4]?.split(".") ?? [],
  };
}

/** Whether `value` is a version this module accepts. */
export function isVersion(value: unknown): value is string {
  return typeof value === "string" && parse(value) !== null;
}

/** Orders two identifiers: numbers by value, and below any text. */
function compareIdentifiers(a: string, b: string): number {
  const numberA = /^\d+$/.test(a);
  const numberB = /^\d+$/.test(b);
  if (numberA !== numberB) return numberA ? -1 : 1;
  // With no leading zeros, the longer number is the greater one.
  if (numberA && a.length !== b.length) return a.length - b.length;
  if (a === b) return 0;
  return a < b ? -1 : 1;
}

function compare(a: Version, b: Version): number {
  for (let i = 0; i < a.core.length; i += 1) {
    const order = compareIdentifiers(a.core[i], b.core[i]);
    if (order !== 0) return order;
  }
  // A release comes after its own pre-releases.
  if (a.pre.length === 0 || b.pre.length === 0) {
    return b.pre.length - a.pre.length;
  }
  for (let i = 0; i < Math.min(a.pre.length, b.pre.length); i += 1) {
    const order = compareIdentifiers(a.pre[i], b.pre[i]);
    if (order !== 0) return order;
  }
  return a.pre.length - b.pre.length;
}

/** Whether `version` comes after `other`; false if either isn't a version. */
export function isNewer(version: string, other: string): boolean {
  const a = parse(version);
  const b = parse(other);
  return a !== null && b !== null && compare(a, b) > 0;
}

/**
 * The newest version among the releases of `answer` that is newer than
 * `running`, or null. Drafts and tags other than `v<version>` are ignored,
 * as is anything that isn't a release.
 */
export function newestRelease(answer: unknown, running: string): string | null {
  if (!Array.isArray(answer)) return null;
  let newest: string | null = null;
  for (const release of answer as unknown[]) {
    if (typeof release !== "object" || release === null) continue;
    const { tag_name: tag, draft } = release as Record<string, unknown>;
    if (draft === true || typeof tag !== "string" || !tag.startsWith("v")) {
      continue;
    }
    const version = tag.slice(1);
    if (isNewer(version, newest ?? running)) newest = version;
  }
  return newest;
}

/** The answer's text, or an error once it is longer than the limit. */
async function readBounded(response: Response): Promise<string> {
  const reader = response.body?.getReader();
  if (reader === undefined) return "";
  const decoder = new TextDecoder();
  let text = "";
  let bytes = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return text + decoder.decode();
    bytes += value.byteLength;
    if (bytes > MAX_ANSWER_BYTES) {
      await reader.cancel();
      throw new Error("the list of releases is too long");
    }
    text += decoder.decode(value, { stream: true });
  }
}

/**
 * Asks GitHub for the releases and resolves with the newest version newer
 * than `running`, or null if there is none.
 *
 * Rejects if the request fails, or its answer isn't a successful, bounded,
 * JSON one.
 */
export async function fetchNewestRelease(
  running: string,
): Promise<string | null> {
  const response = await fetch(RELEASES_API, {
    method: "GET",
    credentials: "omit",
    referrerPolicy: "no-referrer",
    headers: {
      Accept: "application/vnd.github+json",
      "X-GitHub-Api-Version": "2022-11-28",
    },
    signal: AbortSignal.timeout(TIMEOUT_MS),
  });
  if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
  return newestRelease(JSON.parse(await readBounded(response)), running);
}
