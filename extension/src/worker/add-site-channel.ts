// SPDX-License-Identifier: MIT OR Apache-2.0

// The worker's side of the contract that adds the current site to a blocklist
// (T-6.17, ADR-0043, src/popup/add-site-state.ts).
//
// - It answers only the popup, which no site can frame. The block page, which
//   any site can, gets no answer and causes no request.
// - A message is read field by field, and a malformed one never reaches the
//   host. Of a well-formed one, only the blocklist's id and one bare host do.
// - The service decides an addition: the worker sends it once, whatever it
//   knows of the list, and never again on its own.
// - What can't be read whole is `failed`, or `null` for the lists: half of
//   the data would look like all of it.

import { isRecord } from "../block-page/block-state";
import {
  ADD_SITE,
  BLOCKLISTS,
  type BlocklistName,
  CHECK_SITE,
  type SiteResult,
} from "../popup/add-site-state";

import type { WorkerApi } from "./api";
import { isPopup } from "./own-page";
import { isBareHost } from "./patterns";
import {
  MAX_TARGETS,
  type Payload,
  type RequestPayload,
  isId,
  parseBlocklistPage,
  parseWholeBlocklist,
} from "./protocol";
import { SiteMatcher } from "./site-matcher";

/** The most blocklists in a page (keitora-ipc's `MAX_PAGE_LIMIT`). */
const PAGE_LIMIT = 100;

/** Enough pages for every list the service stores (`MAX_BLOCKLISTS`, 1000). */
const MAX_PAGES = 10;

/** What the channel needs of the worker. */
export interface AddSiteSource {
  /** Sends a request once; `null` if no answer came. It never rejects. */
  request(payload: RequestPayload): Promise<Payload | null>;
  /** Whether the last state from the service is of a strict session. */
  isStrict(): boolean;
}

/** Answers the popup's questions about the blocklists and the site. */
export function answerAddSite(
  runtime: WorkerApi["runtime"],
  source: AddSiteSource,
): void {
  runtime.onMessage.addListener((message, sender, sendResponse) => {
    if (!isRecord(message) || !isPopup(sender, runtime)) {
      return undefined;
    }
    const { type } = message;
    if (type === BLOCKLISTS) {
      void readLists(source).then((lists) => {
        sendResponse({ type, lists });
      });
    } else if (type === CHECK_SITE || type === ADD_SITE) {
      const act = type === CHECK_SITE ? checkSite : addSite;
      void answerSite(message, source, act).then((result) => {
        sendResponse({ type, result });
      });
    } else {
      return undefined;
    }
    // Keeps the message open until the answer is there.
    return true;
  });
}

/** Every blocklist, or `null` if any page of them can't be read. */
async function readLists(
  source: AddSiteSource,
): Promise<BlocklistName[] | null> {
  const lists: BlocklistName[] = [];
  let offset = 0;
  for (let pages = 0; pages < MAX_PAGES; pages += 1) {
    const page = parseBlocklistPage(
      await source.request({
        type: "list_blocklists",
        page: { offset, limit: PAGE_LIMIT },
      }),
    );
    if (page === null) {
      return null;
    }
    lists.push(...page.items);
    if (page.nextOffset === null) {
      return lists;
    }
    if (page.nextOffset <= offset) {
      return null;
    }
    offset = page.nextOffset;
  }
  return null;
}

/** Reads the blocklist and the site of a message, and acts on them. */
async function answerSite(
  message: Record<string, unknown>,
  source: AddSiteSource,
  act: typeof checkSite,
): Promise<SiteResult> {
  const { blocklistId, site } = message;
  return isId(blocklistId) && isBareHost(site)
    ? act(source, blocklistId, site)
    : "invalid";
}

/**
 * Whether the blocklist can take the site, as the service would decide it
 * now (`add_site` in keitora-service's engine.rs), so that the popup can say
 * why not beforehand.
 */
async function checkSite(
  source: AddSiteSource,
  id: string,
  site: string,
): Promise<SiteResult> {
  if (source.isStrict()) {
    return "strict";
  }
  const answer = await source.request({ type: "get_blocklist", id });
  if (answer?.type !== "blocklist") {
    return refusal(answer);
  }
  const list = parseWholeBlocklist(answer.blocklist, id);
  if (list === null) {
    return "failed";
  }
  const { sitePatterns, exceptions, targetCount } = list;
  const home = `http://${site}/`;
  if (new SiteMatcher({ sitePatterns, exceptions: [] }).isBlocked(home)) {
    return "already";
  }
  if (!new SiteMatcher({ sitePatterns: [site], exceptions }).isBlocked(home)) {
    return "excepted";
  }
  return targetCount >= MAX_TARGETS ? "full" : "can_add";
}

/** Asks the service, once, to add the site to the blocklist. */
async function addSite(
  source: AddSiteSource,
  id: string,
  site: string,
): Promise<SiteResult> {
  const answer = await source.request({
    type: "add_site",
    blocklist_id: id,
    site,
  });
  if (answer?.type === "site_added") {
    if (answer.already_blocked === false) {
      return "added";
    }
    return answer.already_blocked === true ? "already" : "failed";
  }
  return refusal(answer);
}

/** What an answer that isn't the expected one tells the user. */
function refusal(answer: Payload | null): SiteResult {
  if (answer?.type !== "error" || !isRecord(answer.error)) {
    return "failed";
  }
  const { code, field, kind } = answer.error;
  if (code === "strict_session_locked") {
    return "strict";
  }
  if (code === "not_found") {
    return "not_found";
  }
  if (code === "validation" && field === "site") {
    if (kind === "invalid") {
      return "excepted";
    }
    return kind === "too_many" ? "full" : "invalid";
  }
  // Among others, a host or a service older than the extension.
  return "failed";
}
