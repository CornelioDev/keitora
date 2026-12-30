// SPDX-License-Identifier: MIT OR Apache-2.0

// Whom the worker answers: every channel checks a message's sender here.

import type { MessageSender, WorkerApi } from "./api";

/**
 * Whether a sender is a page of this extension: its id, and an address in the
 * extension's own origin, which a content script would not have.
 */
export function isOwnPage(
  sender: MessageSender,
  runtime: Pick<WorkerApi["runtime"], "id" | "getURL">,
): boolean {
  return (
    sender.id === runtime.id &&
    typeof sender.url === "string" &&
    sender.url.startsWith(runtime.getURL(""))
  );
}

/** The popup's path in the extension (manifest.json, `action`). */
const POPUP_PATH = "/popup/index.html";

/**
 * Whether a sender is the popup, and no other page of the extension: a site
 * can frame the block page, but not the popup, which is not a web accessible
 * resource.
 */
export function isPopup(
  sender: MessageSender,
  runtime: Pick<WorkerApi["runtime"], "id" | "getURL">,
): boolean {
  return (
    isOwnPage(sender, runtime) &&
    // The address starts with the extension's own origin, so it parses.
    new URL(sender.url ?? runtime.getURL("")).pathname === POPUP_PATH
  );
}
