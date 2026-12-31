// SPDX-License-Identifier: MIT OR Apache-2.0

// Whether a blocklist blocks an address, decided as keitora-core's
// `SiteMatcher` decides it (crates/keitora-core/src/site.rs), for the
// navigation listener (navigation.ts), which judges addresses that no
// `declarativeNetRequest` rule sees. The shared fixture of T-1.4 is its
// check, through the listener.
//
// - Only `http` and `https` addresses can be blocked. The host is the one
//   the browser's URL parser gives (WHATWG, IDNA), without trailing dots, and
//   an IPv4-mapped IPv6 address counts as its IPv4 address. Only the host and
//   the path count: never the port, user info, query or fragment.
// - A target with a path matches if the path, or any lenient reading of an
//   ambiguous path (`lenientReadings`), is its path or below it.
// - A target `www.x` also covers `x` itself, if `x` has a dot, and no other
//   subdomain of it. An exception is literal.
// - An exception wins over every target. One with a path never applies to an
//   ambiguous path.
//
// Patterns are read by patterns.ts, as for the rules, so a pattern the rules
// skip is skipped here too.

import {
  type SiteHost,
  bareDomain,
  isAmbiguousPath,
  normalizePath,
  readSitePattern,
} from "./patterns";

/** An IPv4-mapped IPv6 address as WHATWG writes it: `[::ffff:7f00:1]`. */
const IPV4_MAPPED = /^\[::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})\]$/;

/** A dotted-decimal IPv4 address, which WHATWG makes of every IPv4 form. */
const IPV4 = /^\d{1,3}(\.\d{1,3}){3}$/;

/** A usable pattern of the list. */
interface Rule {
  host: SiteHost;
  /** Normalized, without a trailing `/`; empty for the whole host. */
  path: string;
}

/** An address, reduced to what the matcher compares. */
interface Page {
  host: SiteHost;
  /** Normalized by `normalizePath`. */
  path: string;
}

/** Decides which addresses a blocklist blocks, as keitora-core does. */
export class SiteMatcher {
  private readonly targets: Rule[];
  private readonly exceptions: Rule[];

  /**
   * Reads the site patterns and exceptions of a list; a pattern that cannot
   * be used matches nothing.
   */
  constructor(list: {
    sitePatterns: readonly string[];
    exceptions: readonly string[];
  }) {
    this.targets = readRules(list.sitePatterns);
    this.exceptions = readRules(list.exceptions);
  }

  /**
   * Whether the list blocks `url`: some target matches it and no exception
   * does. Text that is not an http(s) address is never blocked.
   */
  isBlocked(url: string): boolean {
    const page = readPage(url);
    if (page === null) {
      return false;
    }
    const ambiguous = isAmbiguousPath(page.path);
    const readings = ambiguous ? lenientReadings(page.path) : [page.path];
    const blocked = this.targets.some(
      (rule) =>
        targetCoversHost(rule.host, page.host) &&
        readings.some((reading) => coversPath(rule.path, reading)),
    );
    return (
      blocked &&
      !this.exceptions.some(
        (rule) =>
          coversHost(rule.host, page.host) &&
          (rule.path === "" ||
            (!ambiguous && coversPath(rule.path, page.path))),
      )
    );
  }
}

function readRules(patterns: readonly string[]): Rule[] {
  const rules: Rule[] = [];
  for (const pattern of patterns) {
    const site = readSitePattern(pattern);
    if (site !== null) {
      rules.push(site);
    }
  }
  return rules;
}

/** Reads an http(s) address, or returns `null` for anything else. */
function readPage(url: string): Page | null {
  let address: URL;
  try {
    address = new URL(url);
  } catch {
    return null;
  }
  if (address.protocol !== "http:" && address.protocol !== "https:") {
    return null;
  }
  const host = pageHost(address.hostname);
  return host === null ? null : { host, path: normalizePath(address.pathname) };
}

/**
 * The host of an address as the matcher compares it, or `null` for a host
 * made only of dots.
 */
function pageHost(name: string): SiteHost | null {
  if (name.startsWith("[")) {
    const mapped = IPV4_MAPPED.exec(name);
    if (mapped === null) {
      return { kind: "ipv6", address: name };
    }
    const high = Number.parseInt(mapped[1] ?? "", 16);
    const low = Number.parseInt(mapped[2] ?? "", 16);
    return {
      kind: "ipv4",
      address: [high >> 8, high & 0xff, low >> 8, low & 0xff].join("."),
    };
  }
  if (IPV4.test(name)) {
    return { kind: "ipv4", address: name };
  }
  const domain = name.replace(/\.+$/, "");
  return domain === "" ? null : { kind: "domain", name: domain };
}

/**
 * Whether a target's host covers a page's: like {@link coversHost}, and also
 * its bare domain, exactly.
 */
function targetCoversHost(rule: SiteHost, page: SiteHost): boolean {
  return (
    coversHost(rule, page) ||
    (page.kind === "domain" && page.name === bareDomain(rule))
  );
}

/**
 * Whether a pattern's host covers a page's: the same host or, for a domain,
 * a subdomain of it, by whole labels. An IP address covers only itself.
 */
function coversHost(rule: SiteHost, page: SiteHost): boolean {
  if (rule.kind === "domain") {
    return (
      page.kind === "domain" &&
      (page.name === rule.name || page.name.endsWith(`.${rule.name}`))
    );
  }
  return page.kind === rule.kind && page.address === rule.address;
}

/** Whether `path` is the pattern's path `rule` or continues it after a `/`. */
export function coversPath(rule: string, path: string): boolean {
  if (!path.startsWith(rule)) {
    return false;
  }
  const next = path.charAt(rule.length);
  return next === "" || next === "/";
}

/**
 * The eight lenient readings of a normalized path, as keitora-core's
 * `lenient_readings`: every combination of reading `%2f` and `%5c` as `/`,
 * dropping `;` parameters and collapsing repeated slashes, in that order,
 * each then with `.` and `..` resolved. The first is the path itself.
 */
export function lenientReadings(path: string): string[] {
  const readings: string[] = [];
  for (const decode of [false, true]) {
    for (const strip of [false, true]) {
      for (const collapse of [false, true]) {
        let reading = path;
        if (decode) {
          reading = reading.replaceAll("%2f", "/").replaceAll("%5c", "/");
        }
        if (strip) {
          reading = stripParameters(reading);
        }
        if (collapse) {
          reading = reading.replace(/\/+/g, "/");
        }
        readings.push(resolveDotSegments(reading));
      }
    }
  }
  return readings;
}

/** Removes from each segment a `;` or `%3b` and everything after it. */
function stripParameters(path: string): string {
  let stripped = "";
  let inParameters = false;
  for (const char of path.replaceAll("%3b", ";")) {
    if (char === "/") {
      inParameters = false;
    } else if (char === ";") {
      inParameters = true;
    }
    if (!inParameters) {
      stripped += char;
    }
  }
  return stripped;
}

/**
 * Resolves `.` and `..` segments as WHATWG does: a `..` removes the segment
 * before it, and either one at the end leaves a trailing `/`.
 */
function resolveDotSegments(path: string): string {
  const kept: string[] = [];
  const parts = (path.startsWith("/") ? path.slice(1) : path).split("/");
  parts.forEach((segment, at) => {
    if (segment === "." || segment === "..") {
      if (segment === "..") {
        kept.pop();
      }
      if (at === parts.length - 1) {
        kept.push("");
      }
    } else {
      kept.push(segment);
    }
  });
  return kept.map((segment) => `/${segment}`).join("");
}
