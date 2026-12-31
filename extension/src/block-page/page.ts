// SPDX-License-Identifier: MIT OR Apache-2.0

// What the extension's pages, the block page and the popup, share: how they
// reach `chrome` and how they write to their own markup.

import { type Phase, isRecord } from "./block-state";

/** The message that names each phase. */
export const PHASE_KEYS: Record<Phase, string> = {
  focus: "blockPagePhaseFocus",
  short_break: "blockPagePhaseShortBreak",
  long_break: "blockPagePhaseLongBreak",
};

/** The `chrome` APIs the pages use, which is as little as they need. */
export interface ChromeApi {
  runtime: {
    /** The extension's own ID, which its service worker's messages carry. */
    id: string;
    sendMessage(message: unknown): Promise<unknown>;
    onMessage: {
      addListener(listener: (message: unknown, sender: unknown) => void): void;
    };
  };
  i18n: {
    getMessage(key: string, substitutions: string[]): string;
    getUILanguage(): string;
  };
}

/**
 * The `chrome` APIs, or `null` when the page runs outside an extension. It can
 * show nothing useful then, because even its own text comes from `chrome.i18n`.
 */
export function chromeApi(): ChromeApi | null {
  const candidate = (globalThis as { chrome?: unknown }).chrome;
  if (!isRecord(candidate)) {
    return null;
  }
  const { runtime, i18n } = candidate;
  if (!isRecord(runtime) || !isRecord(i18n)) {
    return null;
  }
  const { onMessage } = runtime;
  if (
    typeof runtime.id !== "string" ||
    typeof runtime.sendMessage !== "function" ||
    !isRecord(onMessage) ||
    typeof onMessage.addListener !== "function" ||
    typeof i18n.getMessage !== "function" ||
    typeof i18n.getUILanguage !== "function"
  ) {
    return null;
  }
  // The shape was just checked member by member. The cast is needed because
  // the extension declares no ambient browser types, so `chrome` is `unknown`.
  return candidate as unknown as ChromeApi;
}

/**
 * Writes a slot's text. Data from outside arrives as text, never as markup.
 * The same text is not written again, so that a screen reader announces a
 * live region only when it changes.
 */
export function fill(id: string, text: string): void {
  const slot = document.getElementById(id);
  if (slot !== null && slot.textContent !== text) {
    slot.textContent = text;
  }
}

/** Shows or hides a part of the page. */
export function show(id: string, visible: boolean): void {
  document.getElementById(id)?.toggleAttribute("hidden", !visible);
}

/**
 * Runs `start` once the page's markup is there. A module script runs after
 * the document is parsed, so that is normally at once; the check keeps it
 * correct if it is ever loaded another way.
 */
export function whenReady(start: () => void): void {
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", start, { once: true });
  } else {
    start();
  }
}
