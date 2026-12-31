// SPDX-License-Identifier: MIT OR Apache-2.0

// The `chrome` APIs the popup uses: the extension's pages' own
// (src/block-page/page.ts), and what tells it which site the tab is on.

import { isRecord } from "../block-page/block-state";
import { type ChromeApi, chromeApi } from "../block-page/page";

/** The `chrome` APIs the popup uses, which is as little as it needs. */
export interface PopupApi extends ChromeApi {
  runtime: ChromeApi["runtime"] & {
    /** The address of a file of the extension. */
    getURL(path: string): string;
  };
  /**
   * `chrome.tabs`, which needs no permission: a tab's `url` is there only
   * where the extension has host access to its page.
   */
  tabs: {
    query(queryInfo: {
      active: true;
      currentWindow: true;
    }): Promise<{ url?: unknown }[]>;
  };
}

/** The `chrome` APIs, or `null` when the popup runs outside an extension. */
export function popupApi(): PopupApi | null {
  const api = chromeApi();
  if (api === null) {
    return null;
  }
  const { runtime, tabs } = api as { runtime: object; tabs?: unknown };
  if (
    !("getURL" in runtime && typeof runtime.getURL === "function") ||
    !isRecord(tabs) ||
    typeof tabs.query !== "function"
  ) {
    return null;
  }
  // The two members the pages don't share were just checked.
  return api as PopupApi;
}
