// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * The edits the Blocklists page makes to a list. The protocol replaces a
 * list as a whole (`upsert_blocklist`), so every edit here returns a new,
 * complete list with only the intended change, and leaves the one it was
 * given untouched. The service validates every list it is sent.
 */

import type { Blocklist, BlocklistSummary, Target } from "@/services/types";

/** Longest blocklist id the service accepts, in bytes (MAX_ID_LEN). */
export const MAX_ID_BYTES = 64;

/** Longest blocklist name the service accepts, in bytes (MAX_NAME_LEN). */
export const MAX_NAME_BYTES = 256;

/**
 * The colors a new list gets, in order: the app's focus, break and strict
 * colors (`--primary`, `--break` and `--strict` of the light theme,
 * docs/ui-stack.md, "Design tokens").
 */
export const LIST_COLORS = ["#E5484D", "#12A594", "#F5A524"] as const;

/** A site target. */
export type SiteTarget = Extract<Target, { kind: "site" }>;

/** An application target. */
export type AppTarget = Extract<Target, { kind: "app" }>;

/** The site targets of a list, in its order. */
export function sitesOf(list: Blocklist): SiteTarget[] {
  return list.targets.filter(
    (target): target is SiteTarget => target.kind === "site",
  );
}

/** The application targets of a list, in its order. */
export function appsOf(list: Blocklist): AppTarget[] {
  return list.targets.filter(
    (target): target is AppTarget => target.kind === "app",
  );
}

/** A new, empty list. */
export function emptyList(summary: BlocklistSummary): Blocklist {
  return {
    id: summary.id,
    name: summary.name,
    color: summary.color,
    targets: [],
    exceptions: [],
    block_during_breaks: false,
  };
}

/** The list with a new name. */
export function renamed(list: Blocklist, name: string): Blocklist {
  return { ...copyOf(list), name };
}

/** The list with a site target added at the end. */
export function withSite(list: Blocklist, pattern: string): Blocklist {
  const copy = copyOf(list);
  copy.targets.push({ kind: "site", pattern });
  return copy;
}

/** The list with application targets added at the end, in order. */
export function withApps(
  list: Blocklist,
  apps: readonly AppTarget[],
): Blocklist {
  const copy = copyOf(list);
  for (const app of apps) copy.targets.push({ ...app, ids: { ...app.ids } });
  return copy;
}

/** The list without `target` (the same object, from `list.targets`). */
export function withoutTarget(list: Blocklist, target: Target): Blocklist {
  const index = list.targets.indexOf(target);
  const copy = copyOf(list);
  if (index !== -1) copy.targets.splice(index, 1);
  return copy;
}

/** The list with an exception added at the end. */
export function withException(list: Blocklist, pattern: string): Blocklist {
  const copy = copyOf(list);
  copy.exceptions.push(pattern);
  return copy;
}

/** The list without the exception at `index`. */
export function withoutException(list: Blocklist, index: number): Blocklist {
  const copy = copyOf(list);
  copy.exceptions.splice(index, 1);
  return copy;
}

/** The list with "keep blocking during breaks" set to `on`. */
export function withBreaks(list: Blocklist, on: boolean): Blocklist {
  return { ...copyOf(list), block_during_breaks: on };
}

/** How many ids {@link newListId} draws before it gives up. */
const ID_ATTEMPTS = 8;

/**
 * A new list id: a random UUID (ASCII letters, digits and `-`, 36 bytes,
 * within {@link MAX_ID_BYTES}) that no list in `taken` has. `random` is
 * for tests; it defaults to the webview's `crypto`. Throws if it draws
 * only taken ids, which random UUIDs never do.
 */
export function newListId(
  taken: readonly string[],
  random: () => string = randomUuid,
): string {
  for (let attempt = 0; attempt < ID_ATTEMPTS; attempt += 1) {
    const id = random();
    if (!taken.includes(id)) return id;
  }
  throw new Error("blocklists: no free id");
}

/**
 * The color of a new list: the first of {@link LIST_COLORS} no list in
 * `existing` uses (in any letter case), or else the next one in turn.
 */
export function newListColor(existing: readonly string[]): string {
  const used = new Set(existing.map((color) => color.toLowerCase()));
  const free = LIST_COLORS.find((color) => !used.has(color.toLowerCase()));
  return free ?? LIST_COLORS[existing.length % LIST_COLORS.length];
}

/** Why a list name can't be used, for the form's message. */
export type NameProblem = "empty" | "tooLong" | "invalid";

/** Category Cc: the control characters the service refuses in a name. */
const CONTROL = /\p{Cc}/u;

/**
 * What is wrong with a list name the user typed, or `null` if the service
 * should accept it once trimmed: blank, longer than {@link MAX_NAME_BYTES},
 * or with a control character.
 */
export function nameProblem(input: string): NameProblem | null {
  const name = input.trim();
  if (name === "") return "empty";
  if (utf8Length(name) > MAX_NAME_BYTES) return "tooLong";
  if (CONTROL.test(name)) return "invalid";
  return null;
}

/** The number of bytes `text` takes in UTF-8, as the service counts. */
export function utf8Length(text: string): number {
  return new TextEncoder().encode(text).length;
}

/**
 * The message key, under `blocklists.errors`, for why an edit failed: the
 * service's error (`{ code, ... }`, see `ServiceError`) or anything else.
 */
export function editErrorKey(error: unknown): string {
  const { code, kind } = (
    typeof error === "object" && error !== null ? error : {}
  ) as { code?: unknown; kind?: unknown };
  switch (code) {
    case "strict_session_locked":
      return "locked";
    case "service_unavailable":
      return "serviceUnavailable";
    case "not_found":
      return "notFound";
    case "validation":
      switch (kind) {
        case "not_a_site_pattern":
          return "notASitePattern";
        case "too_many":
          return "tooMany";
        case "too_long":
          return "tooLong";
        default:
          return "refused";
      }
    default:
      return "other";
  }
}

/** A deep copy of a list, so that an edit never changes the cached one. */
function copyOf(list: Blocklist): Blocklist {
  return {
    ...list,
    targets: list.targets.map((target) =>
      target.kind === "site"
        ? { ...target }
        : { ...target, ids: { ...target.ids } },
    ),
    exceptions: [...list.exceptions],
  };
}

/** A version 4 UUID from the webview's `crypto`. */
function randomUuid(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  // `randomUUID` needs a secure context; build the same from random bytes.
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  const hex = [...bytes].map((byte, index) => {
    let value = byte;
    if (index === 6) value = (byte & 0x0f) | 0x40;
    if (index === 8) value = (byte & 0x3f) | 0x80;
    return value.toString(16).padStart(2, "0");
  });
  return [
    hex.slice(0, 4),
    hex.slice(4, 6),
    hex.slice(6, 8),
    hex.slice(8, 10),
    hex.slice(10, 16),
  ]
    .map((group) => group.join(""))
    .join("-");
}
