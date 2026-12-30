// SPDX-License-Identifier: MIT OR Apache-2.0

// The contract between the popup and the service worker to add the current
// site to a blocklist (T-6.17, ADR-0043). The popup asks, and the worker
// answers once, maybe later:
//
//   { type: "keitora:blocklists" }                      -> { type, lists }
//   { type: "keitora:check-site", blocklistId, site }   -> { type, result }
//   { type: "keitora:add-site", blocklistId, site }     -> { type, result }
//
// `lists` is every blocklist, as `{ id, name }`, or `null` if they couldn't
// all be read. `site` is a bare host, never an address. A check changes
// nothing; the service decides an addition, whatever the check said.
//
// The popup treats the answers as untrusted: it reads them field by field.

import { isRecord } from "../block-page/block-state";

/** Asks for the blocklists the user can choose from. */
export const BLOCKLISTS = "keitora:blocklists";

/** Asks whether a site can be added to a blocklist. */
export const CHECK_SITE = "keitora:check-site";

/** Asks to add a site to a blocklist. */
export const ADD_SITE = "keitora:add-site";

/** A blocklist, as the popup offers it. */
export interface BlocklistName {
  /** Its id. */
  id: string;
  /** The name the user gave it: text, never markup. */
  name: string;
}

/** What comes of a check or an addition. */
export type SiteResult =
  /** Only of a check: nothing the extension knows of stops it. */
  | "can_add"
  /** Only of an addition: the site is in the blocklist now. */
  | "added"
  /** The blocklist's sites already cover it; an exception may keep it open. */
  | "already"
  /** An exception of the blocklist would keep the site open. */
  | "excepted"
  /** The blocklist takes no more sites or apps. */
  | "full"
  /** A strict session is running: no blocklist can be changed. */
  | "strict"
  /** The blocklist is gone. */
  | "not_found"
  /** The site can't be in a blocklist. */
  | "invalid"
  /** Keitora didn't answer, or not with something the extension knows. */
  | "failed";

/** A question about one site and one blocklist. */
export type SiteQuestion = typeof CHECK_SITE | typeof ADD_SITE;

/** The results both questions can have. */
const REASONS: readonly unknown[] = [
  "already",
  "excepted",
  "full",
  "strict",
  "not_found",
  "invalid",
  "failed",
] satisfies SiteResult[];

/**
 * Reads the blocklists of an answer, or `null` if they couldn't be read or
 * the answer does not follow the contract.
 */
export function parseBlocklistNames(answer: unknown): BlocklistName[] | null {
  if (!isRecord(answer) || answer.type !== BLOCKLISTS) {
    return null;
  }
  if (!Array.isArray(answer.lists)) {
    return null;
  }
  const lists: BlocklistName[] = [];
  for (const list of answer.lists as unknown[]) {
    if (
      !isRecord(list) ||
      typeof list.id !== "string" ||
      typeof list.name !== "string"
    ) {
      return null;
    }
    lists.push({ id: list.id, name: list.name });
  }
  return lists;
}

/**
 * Reads the result of an answer to `question`; one that does not follow the
 * contract is `failed`.
 */
export function parseSiteResult(
  answer: unknown,
  question: SiteQuestion,
): SiteResult {
  if (!isRecord(answer) || answer.type !== question) {
    return "failed";
  }
  const { result } = answer;
  const success = question === CHECK_SITE ? "can_add" : "added";
  return result === success || REASONS.includes(result)
    ? (result as SiteResult)
    : "failed";
}
