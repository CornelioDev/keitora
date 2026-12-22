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
//
// The rules and the listener only see what loads from now on, so each time
// the worker hands it a new list, the guard also goes through every open tab
// (`tabs.query({})`) and sends the ones that list blocks to the block page:
// the pages open when a focus starts, or when the worker starts again in the
// middle of one. It sends them there with `tabs.update` rather than reloading
// them, since a page a site's own service worker serves escapes the rules.

import type {
  NavigationDetails,
  NavigationFilter,
  Tab,
  WorkerApi,
} from "./api";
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

/**
 * The block page address for the blocked http(s) address `url`, naming its
 * scheme and host (with any port) unencoded, never its user info, path, query
 * or fragment: `<block page>?url=https://reddit.com`. It is the address the
 * request rules redirect to (`?url=\1\2` in rules.ts), so that the block page
 * reads one form whoever sent the tab there.
 */
export function blockPageAddress(blockPageUrl: string, url: URL): string {
  return `${blockPageUrl}?url=${url.protocol}//${url.host}`;
}

/** Judges top-frame navigations and sends blocked tabs to the block page. */
export class NavigationGuard {
  /** The list enforced, `null` while nothing is blocked. */
  private list: NavigationList | null = null;
  /** Decides for {@link list}. */
  private matcher: SiteMatcher | null = null;
  /**
   * Counts the lists handed to {@link enforce}; a sweep of open tabs stops
   * once a newer one arrives, which sweeps on its own if it blocks anything.
   */
  private generation = 0;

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

  /**
   * Enforces `list` from now on, or nothing with `null`. A list other than
   * the one enforced also sends the open tabs it blocks to the block page.
   */
  enforce(list: NavigationList | null): void {
    if (list === this.list) {
      return;
    }
    this.list = list;
    this.matcher = list === null ? null : new SiteMatcher(list);
    this.generation += 1;
    if (list !== null) {
      void this.sweep(this.generation);
    }
  }

  private judge(details: NavigationDetails): void {
    if (details.frameId === 0) {
      this.sendAwayIfBlocked(details.tabId, details.url);
    }
  }

  /**
   * Sends every open tab the list of `generation` blocks to the block page,
   * unless a newer list arrived meanwhile. Nothing it meets throws out of it.
   */
  private async sweep(generation: number): Promise<void> {
    let tabs: Tab[];
    try {
      tabs = await this.api.tabs.query({});
    } catch (error) {
      // The next list handed over goes through the tabs again.
      console.warn("Keitora: the open tabs could not be listed", error);
      return;
    }
    if (generation !== this.generation) {
      return;
    }
    for (const tab of tabs) {
      // Without host access to its page, a tab's address is not given; the
      // block page's own tabs are not http(s), so the matcher passes them.
      if (tab.id !== undefined && tab.url !== undefined) {
        this.sendAwayIfBlocked(tab.id, tab.url);
      }
    }
  }

  /** Sends the tab `tabId` to the block page if the list blocks `url`. */
  private sendAwayIfBlocked(tabId: number, url: string): void {
    if (this.matcher?.isBlocked(url) !== true) {
      return;
    }
    // `isBlocked` only blocks an http(s) address, so this parses.
    const address = blockPageAddress(this.blockPageUrl, new URL(url));
    try {
      this.api.tabs.update(tabId, { url: address }).catch((error: unknown) => {
        // The tab is gone, most likely: there is nothing left to block.
        console.warn("Keitora: a blocked tab could not be redirected", error);
      });
    } catch (error) {
      console.warn("Keitora: a blocked tab could not be redirected", error);
    }
  }
}
