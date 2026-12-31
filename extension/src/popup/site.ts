// SPDX-License-Identifier: MIT OR Apache-2.0

// Which site the popup offers to add: the host of the tab's address, and
// nothing else of it.

import { MAX_HOST_LENGTH, blockedSite } from "../block-page/block-state";

/** A category under a country code, where others register, such as `co.uk`. */
const COUNTRY_CATEGORY =
  /^(?:ac|co|com|edu|go|gob|gouv|gov|govt|gub|gv|mil|net|nom|or|org)\.[a-z]{2}$/;

/** Other domains under which others have their sites; not a complete list. */
const SHARED_DOMAINS = [
  "admin.ch",
  "blogspot.com",
  "gc.ca",
  "github.io",
  "gitlab.io",
  "nhs.uk",
  "pages.dev",
  "police.uk",
];

/**
 * The site of a tab's address: its host as the browser writes it (an
 * international name in punycode), without the port, trailing dots or a
 * leading `www.`, since a blocklist covers a domain with its subdomains. The
 * `www.` stays if what follows has no dot, such as `www.example`, or is a
 * domain others have their sites under, such as `www.gov.uk`: blocking
 * `gov.uk` would block them all. On the extension's own block page it is the
 * site that was blocked.
 *
 * `null` for anything that isn't the address of a website.
 *
 * @param address what the browser says of the tab, if it says anything.
 * @param blockPage the address of the extension's block page.
 */
export function siteOf(address: unknown, blockPage: string): string | null {
  let url = parse(address);
  if (url !== null && url.href.split(/[?#]/)[0] === blockPage) {
    url = parse(blockedSite(url.search));
  }
  if (url === null || !["http:", "https:"].includes(url.protocol)) {
    return null;
  }
  let host = url.hostname.replace(/\.+$/, "");
  if (host.startsWith("www.")) {
    const rest = host.slice("www.".length);
    if (rest.includes(".") && !isShared(rest)) {
      host = rest;
    }
  }
  return host === "" || host.length > MAX_HOST_LENGTH ? null : host;
}

function isShared(domain: string): boolean {
  return COUNTRY_CATEGORY.test(domain) || SHARED_DOMAINS.includes(domain);
}

function parse(address: unknown): URL | null {
  if (typeof address !== "string") {
    return null;
  }
  try {
    return new URL(address);
  } catch {
    return null;
  }
}
