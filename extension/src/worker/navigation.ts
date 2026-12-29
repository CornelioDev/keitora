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
//
// One sweep is not enough, so the guard repeats it every
// `SWEEP_INTERVAL_MS` while it enforces a list, judging each tab by the
// address it is on by then. `tabs.update` resolves even when the page's
// `beforeunload` prompt makes the user stay; the browser rejects it while
// the user drags a tab ("Tabs cannot be edited right now"); and
// `tabs.query` can fail. A tab already on the block page, or on an address
// the list lets through, is left alone. The guard keeps a single timer: a
// new list restarts it, `null` stops it. It is a plain `setInterval`, with
// no `alarms` permission, since the open native messaging port keeps the
// worker alive while a session is followed.
//
// The guard also remembers the last address each tab was blocked on, so that
// the block page can open it again once nothing blocks it (T-6.13). It keeps
// them in memory only, forgets a tab's when its top frame goes to an address
// that is not blocked, and drops those of closed tabs in each sweep.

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

/** How long the guard waits between two sweeps of the open tabs. */
export const SWEEP_INTERVAL_MS = 10_000;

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
  /** Repeats the sweep while a list is enforced, `null` otherwise. */
  private timer: ReturnType<typeof setInterval> | null = null;
  /** The last address blocked in each tab's top frame, by tab id. */
  private readonly lastBlocked = new Map<number, string>();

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
   * the one enforced also sends the open tabs it blocks to the block page,
   * now and every {@link SWEEP_INTERVAL_MS} until another list arrives.
   */
  enforce(list: NavigationList | null): void {
    if (list === this.list) {
      return;
    }
    this.list = list;
    this.matcher = list === null ? null : new SiteMatcher(list);
    this.generation += 1;
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
    if (list !== null) {
      const generation = this.generation;
      void this.sweep(generation);
      this.timer = setInterval(() => {
        void this.sweep(generation);
      }, SWEEP_INTERVAL_MS);
    }
  }

  /**
   * The last address blocked in the top frame of the tab `tabId`, whole but
   * for its user info; `undefined` if none is known, or if the tab has since
   * been where nothing blocks.
   */
  blockedAddress(tabId: number): string | undefined {
    return this.lastBlocked.get(tabId);
  }

  private judge({ tabId, frameId, url }: NavigationDetails): void {
    if (frameId === 0 && !this.sendAwayIfBlocked(tabId, url)) {
      // Only web pages get here ({@link WEB_PAGES}), so not the block page.
      this.lastBlocked.delete(tabId);
    }
  }

  /**
   * Sends every open tab the list of `generation` blocks to the block page,
   * unless a newer list arrived meanwhile, and forgets the tabs that closed.
   * Nothing it meets throws out of it; the next repeat tries again whatever
   * failed.
   */
  private async sweep(generation: number): Promise<void> {
    // Taken before the query: a tab opened after its answer is not closed.
    const remembered = [...this.lastBlocked.keys()];
    let tabs: Tab[];
    try {
      tabs = await this.api.tabs.query({});
    } catch (error) {
      // The next repeat goes through the tabs again.
      console.warn("Keitora: the open tabs could not be listed", error);
      return;
    }
    if (generation !== this.generation) {
      return;
    }
    const open = new Set(tabs.map((tab) => tab.id));
    for (const tabId of remembered) {
      if (!open.has(tabId)) {
        this.lastBlocked.delete(tabId);
      }
    }
    for (const tab of tabs) {
      // Without host access to its page, a tab's address is not given; the
      // block page's own tabs are not http(s), so the matcher passes them.
      if (tab.id !== undefined && tab.url !== undefined) {
        this.sendAwayIfBlocked(tab.id, tab.url);
      }
    }
  }

  /**
   * Sends the tab `tabId` to the block page if the list blocks `url`, and
   * remembers the address; returns whether the list blocks it.
   */
  private sendAwayIfBlocked(tabId: number, url: string): boolean {
    if (this.matcher?.isBlocked(url) !== true) {
      return false;
    }
    // `isBlocked` only blocks an http(s) address, so this parses.
    const blocked = new URL(url);
    const address = blockPageAddress(this.blockPageUrl, blocked);
    blocked.username = "";
    blocked.password = "";
    this.lastBlocked.set(tabId, blocked.href);
    try {
      this.api.tabs.update(tabId, { url: address }).catch((error: unknown) => {
        // The tab is gone, or the browser cannot edit it right now: the next
        // sweep tries again if it is still there.
        console.warn("Keitora: a blocked tab could not be redirected", error);
      });
    } catch (error) {
      console.warn("Keitora: a blocked tab could not be redirected", error);
    }
    return true;
  }
}
