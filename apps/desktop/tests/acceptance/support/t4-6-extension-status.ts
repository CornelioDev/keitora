// SPDX-License-Identifier: MIT OR Apache-2.0

// What the extension status specs share (T-4.6, and T-4.7, which adds
// Brave): the texts each status reads, the service's answer to
// `get_extension_status`, finding one browser's row on a page, and the
// sidebar's one summary line (T-6.14).
//
// A row is an element whose text names one browser ("Chrome", "Edge",
// "Brave", such as "Google Chrome" and "Microsoft Edge" in the mockup) and
// its status, and no other browser.

import { expect } from "vitest";

import type { Locale } from "@/i18n";

import { tauri } from "./t3-2-tauri-fake";
import { readableText } from "./t3-4-timer";

export type Status = "active" | "no_site_access" | "inactive" | "unknown";

export const STATUS: Record<Locale, Record<Status, RegExp>> = {
  en: {
    active: /\bextension active\b/i,
    no_site_access: /\bno site access\b/i,
    inactive: /\bextension (inactive|not active)\b/i,
    unknown: /\bunknown\b/i,
  },
  es: {
    active: /\bextensión activa\b/i,
    no_site_access: /\bsin acceso a (los )?sitios\b/i,
    inactive: /\bextensión (inactiva|no activa)\b/i,
    unknown: /\bdesconocido\b/i,
  },
};

/**
 * The sidebar's line that sums up every browser (T-6.14): how many have the
 * extension active, none, or that it isn't known.
 */
export const SUMMARY: Record<
  Locale,
  { active: (count: number) => RegExp; none: RegExp; unknown: RegExp }
> = {
  en: {
    active: (count) =>
      new RegExp(
        `\\bextension active in ${count} browser${count === 1 ? "" : "s"}\\b`,
        "i",
      ),
    none: /\bextension not active in any browser\b/i,
    unknown: /\bextension status unknown\b/i,
  },
  es: {
    active: (count) =>
      new RegExp(
        `\\bextensión activa en ${count} ${count === 1 ? "navegador" : "navegadores"}\\b`,
        "i",
      ),
    none: /\bextensión no activa en ningún navegador\b/i,
    unknown: /\bestado de la extensión desconocido\b/i,
  },
};

export const SECTION: Record<Locale, RegExp> = {
  en: /\bbrowser extension\b/i,
  es: /\bextensión del navegador\b|\bnavegadores\b/i,
};

export const BROWSERS = {
  chrome: /\bchrome\b/i,
  edge: /\bedge\b/i,
  brave: /\bbrave\b/i,
} as const;

export type BrowserName = keyof typeof BROWSERS;

/**
 * The service answers `get_extension_status` with these statuses, in the
 * service's order: Chrome, Edge, then Brave.
 */
export function serveStatuses(
  chrome: string,
  edge: string,
  brave = "inactive",
): void {
  tauri.on("getextensionstatus", () => [
    { browser: "chrome", status: chrome },
    { browser: "edge", status: edge },
    { browser: "brave", status: brave },
  ]);
}

/**
 * The text of the row of `browser` in `root`: the shortest element whose
 * text names that browser and a status, and no other browser.
 */
export function rowText(
  root: HTMLElement,
  browser: BrowserName,
  locale: Locale,
): string {
  const others = (Object.keys(BROWSERS) as BrowserName[])
    .filter((name) => name !== browser)
    .map((name) => BROWSERS[name]);
  const anyStatus = Object.values(STATUS[locale]);
  const rows = [root, ...root.querySelectorAll<HTMLElement>("*")]
    .map((element) => readableText(element))
    .filter(
      (text) =>
        BROWSERS[browser].test(text) &&
        !others.some((other) => other.test(text)) &&
        anyStatus.some((status) => status.test(text)),
    )
    .sort((a, b) => a.length - b.length);
  expect(
    rows.length,
    `a row names ${browser} and its status, apart from the other browsers: ${readableText(root)}`,
  ).toBeGreaterThan(0);
  return rows[0] ?? "";
}

/** Checks that `browser`'s row in `root` reads `status`, and no other. */
export function expectRow(
  root: HTMLElement,
  browser: BrowserName,
  status: Status,
  locale: Locale = "en",
): void {
  const text = rowText(root, browser, locale);
  for (const [name, pattern] of Object.entries(STATUS[locale])) {
    expect(pattern.test(text), `${browser}: "${text}" reads ${name}?`).toBe(
      name === status,
    );
  }
}
