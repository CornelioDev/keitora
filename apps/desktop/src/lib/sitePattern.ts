// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * Site patterns as the blocklist forms check them before anything is sent:
 * the rules of `SitePattern::check` in `keitora-core` (T-1.4), close enough
 * to catch what a person mistypes. They are a courtesy: the service checks
 * every pattern again, and its answer wins.
 *
 * A pattern is an optional `*.`, a host and an optional path starting with
 * `/`: `reddit.com`, `*.reddit.com`, `youtube.com/shorts`, `127.0.0.1`,
 * `[::1]`. Hosts are read by the webview's own URL parser (the WHATWG URL
 * Standard, as the service's `url` crate), so Unicode names (`bücher.de`)
 * are valid. Letter case is kept as typed; the service normalizes it.
 */

/** Longest pattern the service accepts, in bytes of UTF-8 (MAX_PATTERN_LEN). */
export const MAX_PATTERN_BYTES = 512;

/** Why a pattern can't be used, for the form's message. */
export type PatternProblem =
  /** Nothing but whitespace. */
  | "empty"
  /** Longer than {@link MAX_PATTERN_BYTES}. */
  | "tooLong"
  /** Whitespace inside the pattern. */
  | "spaces"
  /** Starts with a scheme, such as `https://`. */
  | "scheme"
  /** Anything else the service would refuse (see `patternProblem`). */
  | "invalid";

/** How much of a site a pattern covers, as the pattern's rows show it. */
export type SiteKind = "domain" | "subdomains" | "path";

/**
 * The control characters no pattern may hold (`is_forbidden` in
 * keitora-core): category Cc, bidirectional controls, line and paragraph
 * separators and the byte order mark.
 */
const FORBIDDEN =
  /[\p{Cc}\u200E\u200F\u202A-\u202E\u2066-\u2069\u2028\u2029\uFEFF]/u;
const SCHEME = /^[a-z][a-z\d+.-]*:\/\//i;

/**
 * What is wrong with a pattern the user typed, or `null` if the service
 * should accept it. Whitespace around it is ignored, as the service does.
 *
 * Besides the problems named by {@link PatternProblem}, it is `"invalid"`
 * for: a host with a port, user info or a `*` other than a leading `*.`;
 * an IPv6 address without brackets; an empty label (`.reddit.com`,
 * `reddit..com`, more than one trailing dot); no host at all (`*.`,
 * `/shorts`); a host the URL parser rejects; and a path with a query (`?`)
 * or a fragment (`#`).
 */
export function patternProblem(input: string): PatternProblem | null {
  const text = input.trim();
  if (text === "") return "empty";
  if (new TextEncoder().encode(text).length > MAX_PATTERN_BYTES) {
    return "tooLong";
  }
  if (/\s/u.test(text)) return "spaces";
  if (FORBIDDEN.test(text)) return "invalid";
  if (SCHEME.test(text)) return "scheme";

  const { host, path } = splitPattern(text);
  if (path.includes("?") || path.includes("#")) return "invalid";
  const name = host.startsWith("*.") ? host.slice(2) : host;
  if (name === "" || name.includes("*") || name.includes("@")) {
    return "invalid";
  }
  const bracketed = name.startsWith("[") && name.endsWith("]");
  if (!bracketed && name.includes(":")) return "invalid";

  let hostname: string;
  try {
    hostname = new URL(`https://${name}/`).hostname;
  } catch {
    return "invalid";
  }
  if (!bracketed) {
    const labels = (
      hostname.endsWith(".") ? hostname.slice(0, -1) : hostname
    ).split(".");
    if (labels.some((label) => label === "")) return "invalid";
  }
  return null;
}

/**
 * Whether a pattern covers a domain and its subdomains, the subdomains of
 * a `*.` domain, or only a path of a site. For display only: to the
 * service, `reddit.com` and `*.reddit.com` block the same pages.
 */
export function siteKind(pattern: string): SiteKind {
  const { host, path } = splitPattern(pattern.trim());
  if (path !== "" && path !== "/") return "path";
  return host.startsWith("*.") ? "subdomains" : "domain";
}

/**
 * Whether two patterns are the same text, ignoring whitespace around them
 * and letter case: the form refuses a pattern its list already has.
 */
export function samePattern(a: string, b: string): boolean {
  return a.trim().toLowerCase() === b.trim().toLowerCase();
}

/** A pattern's host, and its path from the first `/` or `\` on. */
function splitPattern(text: string): { host: string; path: string } {
  const cut = text.search(/[/\\]/);
  return cut === -1
    ? { host: text, path: "" }
    : { host: text.slice(0, cut), path: text.slice(cut) };
}
