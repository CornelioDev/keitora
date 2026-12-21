// SPDX-License-Identifier: MIT OR Apache-2.0

// The navigation listener: it sends a tab to the block page when the tab's
// top frame reaches an address the enforced blocklist blocks, as the
// `declarativeNetRequest` rules do for requests (rules.ts). It catches what
// no request rule sees: a page a site's own service worker serves, an
// address changed with `history.pushState`, a fragment change. Frames stay
// with the rules.
//
// It listens from the start, as Chrome needs to wake the worker for an event,
// but acts only while the worker enforces a list: the worker hands it the
// list with `enforce`, or `null` when nothing is blocked.

import type { NavigationDetails, NavigationFilter, WorkerApi } from "./api";
import { SiteMatcher } from "./site-matcher";

/** The addresses the listener is told of: web pages, never the block page. */
const WEB_PAGES: NavigationFilter = {
  url: [{ schemes: ["http", "https"] }],
};

/** The parts of a blocklist the listener enforces. */
export interface NavigationList {
  /** The patterns of its site targets, unchecked. */
  sitePatterns: readonly string[];
  /** Its exceptions, unchecked. */
  exceptions: readonly string[];
}

/** Judges top-frame navigations and sends blocked tabs to the block page. */
export class NavigationGuard {
  /** The list enforced, `null` while nothing is blocked. */
  private list: NavigationList | null = null;
  /** Decides for {@link list}. */
  private matcher: SiteMatcher | null = null;

  /**
   * Starts listening to `api.webNavigation`.
   *
   * @param blockPageUrl the block page's full address, from `runtime.getURL`.
   */
  constructor(
    private readonly api: Pick<WorkerApi, "webNavigation" | "tabs">,
    private readonly blockPageUrl: string,
  ) {
    const navigation = api.webNavigation;
    for (const event of [
      navigation.onBeforeNavigate,
      navigation.onCommitted,
      navigation.onHistoryStateUpdated,
      navigation.onReferenceFragmentUpdated,
    ]) {
      event.addListener((details) => {
        this.judge(details);
      }, WEB_PAGES);
    }
  }

  /** Enforces `list` from now on, or nothing with `null`. */
  enforce(list: NavigationList | null): void {
    if (list !== this.list) {
      this.list = list;
      this.matcher = list === null ? null : new SiteMatcher(list);
    }
  }

  private judge(details: NavigationDetails): void {
    if (
      details.frameId !== 0 ||
      this.matcher?.isBlocked(details.url) !== true
    ) {
      return;
    }
    // `isBlocked` only blocks an http(s) address, so this parses.
    const address = new URL(details.url);
    const site = `${address.protocol}//${address.host}`;
    const url = `${this.blockPageUrl}?url=${encodeURIComponent(site)}`;
    try {
      this.api.tabs.update(details.tabId, { url }).catch((error: unknown) => {
        // The tab is gone, most likely: there is nothing left to block.
        console.warn("Keitora: a blocked tab could not be redirected", error);
      });
    } catch (error) {
      console.warn("Keitora: a blocked tab could not be redirected", error);
    }
  }
}
