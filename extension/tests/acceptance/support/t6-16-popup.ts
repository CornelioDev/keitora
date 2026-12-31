// SPDX-License-Identifier: MIT OR Apache-2.0

// Support for the acceptance tests of the popup (T-6.16, T-6.17): a loader
// that runs the real popup against the pages' stand-in for `chrome`
// (t4-4-block-page.ts), and what a person sees of it.

import { vi } from "vitest";

import { type ChromeFake, NOW, loadExtensionPage } from "./t4-4-block-page";

/** Message type of the popup's question for the session, and of its answer. */
export const SESSION = "keitora:session";

/** Opens the popup afresh, at the same instant every time. */
export async function openPopup(chrome: ChromeFake): Promise<void> {
  vi.clearAllTimers();
  vi.setSystemTime(NOW);
  chrome.sent.length = 0;
  await loadExtensionPage(
    chrome,
    "popup/index.html",
    "",
    () => import("../../../src/popup/popup"),
  );
}

/** The text a person sees: what is in no hidden element. */
export function visible(): string {
  const body = document.body.cloneNode(true) as HTMLElement;
  for (const element of body.querySelectorAll("[hidden], script")) {
    element.remove();
  }
  return (body.textContent ?? "").replace(/\s+/g, " ").trim();
}
