// SPDX-License-Identifier: MIT OR Apache-2.0

// Reads a blocklist's site pattern the way keitora-core does
// (crates/keitora-core/src/site.rs, "Patterns"): an optional `*.`, a host and
// an optional path. The host goes through the browser's own URL parser, which
// applies the same WHATWG and IDNA rules as the core's, so letter case,
// Unicode, full-width characters and the forms of an IPv4 address make no
// difference. A pattern the core could not use is `null` here too, and so is
// a domain the worker cannot hand to `declarativeNetRequest` safely.

/** keitora-core's `MAX_PATTERN_LEN`, in UTF-8 bytes. */
export const MAX_PATTERN_BYTES = 512;

/** The host of a pattern, canonical, as the browser writes hosts. */
export type SiteHost =
  /** A domain in lowercase ASCII (punycode), without a trailing dot. */
  | { kind: "domain"; name: string }
  /** An IPv4 address in dotted decimal. */
  | { kind: "ipv4"; address: string }
  /** An IPv6 address, compressed, in brackets: `[::1]`. */
  | { kind: "ipv6"; address: string };

/** A usable pattern. */
export interface SitePattern {
  /** What it covers: a domain with its subdomains, or one IP address. */
  host: SiteHost;
  /**
   * The path below which it applies, as the URL parser resolves it, without
   * a trailing `/`; empty when it covers the whole host. T-4.2 applies only
   * patterns without one; T-4.3 handles the others.
   */
  path: string;
}

/**
 * Whether a character is one no pattern may hold (keitora-core's
 * `is_forbidden`): a control character, a bidirectional control, a line or
 * paragraph separator, or the byte order mark. The URL parser would silently
 * drop tabs and newlines, so they must be refused before it.
 */
function isForbidden(char: string): boolean {
  const code = char.codePointAt(0) ?? 0;
  return (
    code < 0x20 ||
    (code >= 0x7f && code <= 0x9f) ||
    code === 0x200e ||
    code === 0x200f ||
    (code >= 0x202a && code <= 0x202e) ||
    (code >= 0x2066 && code <= 0x2069) ||
    code === 0x2028 ||
    code === 0x2029 ||
    code === 0xfeff
  );
}

/**
 * The labels the worker accepts in a domain: letters, digits, `-` and `_`,
 * which covers punycode. WHATWG allows a few more symbols in a host, which no
 * real domain uses; `declarativeNetRequest` refuses a whole update over one
 * domain it rejects, so the worker skips such a pattern instead.
 */
const LABEL = /^[a-z0-9_-]+$/;

/** A dotted-decimal IPv4 address, which WHATWG makes of every IPv4 form. */
const IPV4 = /^\d{1,3}(\.\d{1,3}){3}$/;

/** An IPv4-mapped IPv6 address as WHATWG writes it: `[::ffff:7f00:1]`. */
const IPV4_MAPPED = /^\[::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})\]$/;

/**
 * Reads a pattern, or returns `null` if keitora-core could not use it (no
 * host, an invalid host, a port, user info, an empty label, a `*` other than
 * a leading `*.`, a query or a fragment), if it is longer than
 * {@link MAX_PATTERN_BYTES}, or if it holds a forbidden character.
 */
export function readSitePattern(pattern: string): SitePattern | null {
  if (
    new TextEncoder().encode(pattern).length > MAX_PATTERN_BYTES ||
    [...pattern].some(isForbidden)
  ) {
    return null;
  }
  const text = pattern.trim();
  // WHATWG treats `\` like `/` in http(s) addresses, so both end the host.
  const slash = text.search(/[/\\]/);
  const hostText = slash < 0 ? text : text.slice(0, slash);
  const pathText = slash < 0 ? "" : text.slice(slash);
  const host = readHost(
    hostText.startsWith("*.") ? hostText.slice(2) : hostText,
  );
  const path = readPath(pathText);
  if (host === null || path === null) {
    return null;
  }
  return { host, path };
}

function readHost(text: string): SiteHost | null {
  if (text === "") {
    return null;
  }
  const bracketed = /^\[[^\]]*\]$/.test(text);
  // A port, user info, a query or a fragment: the URL parser would read them
  // apart from the host (and drop a default port), the core refuses them.
  if (!bracketed && /[:@?#]/.test(text)) {
    return null;
  }
  let url: URL;
  try {
    url = new URL(`http://${text}/`);
  } catch {
    return null;
  }
  if (
    url.username !== "" ||
    url.password !== "" ||
    url.port !== "" ||
    url.pathname !== "/" ||
    url.search !== "" ||
    url.hash !== ""
  ) {
    return null;
  }
  const name = url.hostname;
  if (name.startsWith("[")) {
    const mapped = IPV4_MAPPED.exec(name);
    if (mapped !== null) {
      const high = Number.parseInt(mapped[1] ?? "", 16);
      const low = Number.parseInt(mapped[2] ?? "", 16);
      return {
        kind: "ipv4",
        address: [high >> 8, high & 0xff, low >> 8, low & 0xff].join("."),
      };
    }
    return { kind: "ipv6", address: name };
  }
  if (IPV4.test(name)) {
    return { kind: "ipv4", address: name };
  }
  const domain = name.endsWith(".") ? name.slice(0, -1) : name;
  if (!domain.split(".").every((label) => LABEL.test(label))) {
    return null;
  }
  return { kind: "domain", name: domain };
}

/**
 * The path of a pattern as the URL parser resolves it (`.` and `..`, `\` as
 * `/`), without one trailing `/`, or `null` if it has a query or a fragment.
 */
function readPath(text: string): string | null {
  if (text === "") {
    return "";
  }
  if (/[?#]/.test(text)) {
    return null;
  }
  // The path starts with a separator, so it cannot change the host. The
  // `.invalid` top-level domain is reserved, and nothing is looked up.
  let path: string;
  try {
    path = new URL(`https://pattern.invalid${text}`).pathname;
  } catch {
    return null;
  }
  return path.endsWith("/") ? path.slice(0, -1) : path;
}
