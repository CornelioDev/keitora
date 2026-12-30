// SPDX-License-Identifier: MIT OR Apache-2.0

// Whom the worker answers: the block page's channel and the popup's both
// check a message's sender here.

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
