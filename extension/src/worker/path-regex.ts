// SPDX-License-Identifier: MIT OR Apache-2.0

// The regular expressions that make `declarativeNetRequest` compare a
// request's path the way keitora-core does (crates/keitora-core/src/site.rs,
// "Path" and "Paths a server may read differently").
//
// Chrome matches a rule's `regexFilter` (RE2, no lookaround) against the
// request's whole URL, as its parser canonicalized it: `.` and `..` resolved,
// no fragment. Every regex here is used with `isUrlFilterCaseSensitive: false`,
// so letter case never matters. A path is given normalized
// (patterns.ts, `normalizePath`) and without its trailing `/`.
//
// A target errs toward blocking: where a regex cannot follow the core
// exactly, it blocks more, never less, within what the core's tests pin. An
// exception errs the same way, so it exempts less, never more.

/** Any separator a lenient reading accepts: `/`, `%2F` or `%5C`. */
const SEP = "(?:/|%2f|%5c)";

/** A dot, plain or encoded. */
const DOT = "(?:\\.|%2e)";

/** The parameters a lenient reading drops from a segment: `;…` or `%3B…`. */
const PARAMS = "(?:(?:;|%3b)[^/?]*)?";

/**
 * What a lenient reading may skip after a separator: empty segments (merged
 * slashes) and `.` or `..` segments, each with any parameters. Skipping a
 * `..` blocks more than the core, which would climb out with it.
 */
const SKIPPED = `(?:${DOT}{0,2}${PARAMS}${SEP})*`;

/** A `%` that does not start `%2E`. */
const NOT_ENCODED_DOT = "%(?:$|[^2]|2(?:$|[^eE]))";

/** What may follow `..` without making it a segment of its own. */
const NOT_SEGMENT_END = "(?:[^/?%]|%(?:$|[^25]|2(?:$|[^fF])|5(?:$|[^cC])))";

/**
 * What may follow an encoded separator right after a target's path: anything
 * but a `..` segment. Read as a `/`, that separator would start a `..` that
 * climbs out of the path again, as in `/shorts%2F..%2Fwatch`, which the core
 * does not block.
 */
const NOT_DOT_DOT = `(?:$|[^.%]|${NOT_ENCODED_DOT}|${DOT}(?:$|[^.%]|${NOT_ENCODED_DOT}|${DOT}${NOT_SEGMENT_END}))`;

/** Where a target's path may end: the end of a segment, in any reading. */
const TARGET_END = `${PARAMS}(?:$|[/?]|(?:%2f|%5c)${NOT_DOT_DOT})`;

/**
 * A character that leaves an exception's path unambiguous: anything but `/`,
 * `?`, `;` and `%`, or a percent-encoded byte other than `%2F`, `%5C` and
 * `%3B`.
 */
const SAFE =
  "(?:[^/?%;]|%(?:[0146-9a-f][0-9a-f]|2[0-9a-e]|3[0-9ac-f]|5[0-9abd-f]))";

/** The rest of a URL after an exception's path, when it applies. */
const EXCEPTION_END = `(?:/${SAFE}+)*/?(?:\\?.*)?$`;

/** An unreserved character (RFC 3986), which may arrive percent-encoded. */
const UNRESERVED = /^[A-Za-z0-9._~-]$/;

/** One character of a normalized path, or an encoded byte (`%c3`). */
const TOKEN = /%[0-9a-f]{2}|./gs;

/** Escapes the characters RE2 reads as operators. */
export function escapeRegex(text: string): string {
  return text.replace(/[\\^$.|?*+()[\]{}]/g, "\\$&");
}

/** The two hexadecimal digits of a character code: `%2e` for `.`. */
function encoded(char: string): string {
  return `%${char.charCodeAt(0).toString(16).padStart(2, "0")}`;
}

/**
 * How a character of a normalized path may appear in a URL. An encoded byte
 * matches itself, in either case. An unreserved character also matches its
 * percent-encoded form (both letter cases' forms, for a letter), which the
 * core decodes. With `lenient`, any other ASCII character matches its
 * encoded form too, which blocks more than the core but stays safe where a
 * browser encodes a character that the URL parser left alone.
 */
function charRegex(token: string, lenient: boolean): string {
  if (token.length > 1) {
    return token;
  }
  const literal = escapeRegex(token);
  if (/[a-z]/.test(token)) {
    const lower = encoded(token);
    const upper = encoded(token.toUpperCase());
    // `a` is %61 and `A` is %41: one class covers both first digits.
    return `(?:${literal}|%[${upper.charAt(1)}${lower.charAt(1)}]${lower.charAt(2)})`;
  }
  if (UNRESERVED.test(token) || (lenient && token.charCodeAt(0) < 0x80)) {
    return `(?:${literal}|${encoded(token)})`;
  }
  return literal;
}

/** The regex of one path segment, character by character. */
function segmentRegex(segment: string, lenient: boolean): string {
  return (segment.match(TOKEN) ?? [])
    .map((token) => charRegex(token, lenient))
    .join("");
}

/** The segments of a normalized path without its leading `/`. */
function segments(path: string): string[] {
  return path.slice(1).split("/");
}

/**
 * The part of a target's regex that follows the host: it matches the URL's
 * path (and query) when some lenient reading of it is `path` or continues it
 * after a `/`. Two ways lead there: the path starts with `path`, merged
 * slashes, `.` segments and parameters aside; or a `..` segment that the
 * readings make (from `%2F` or a parameter) is followed, later, by the last
 * segment of `path`, which blocks more than the core but never less.
 *
 * @param path a normalized path, starting with `/`, without a trailing `/`.
 */
export function targetPathRegex(path: string): string {
  const parts = segments(path).map((segment) => segmentRegex(segment, true));
  const fromStart = `/${SKIPPED}${parts.join(`${PARAMS}${SEP}${SKIPPED}`)}`;
  const last = parts.at(-1) ?? "";
  const afterClimb = `/(?:[^?]*${SEP})?${DOT}${DOT}${PARAMS}${SEP}(?:[^?]*${SEP})?${last}`;
  return `(?:${fromStart}|${afterClimb})${TARGET_END}.*`;
}

/**
 * The part of an exception's regex that follows the host: it matches the
 * URL's path (and query) when the path is `path` or continues it after a
 * `/`, and holds no `//`, `%2F`, `%5C`, `%3B` or `;`, as the core requires.
 *
 * @param path a normalized path, starting with `/`, without a trailing `/`,
 *   that is not ambiguous itself.
 * @param encodedForms whether unreserved characters may also arrive
 *   percent-encoded; without, the regex is shorter and exempts less.
 */
export function exceptionPathRegex(
  path: string,
  encodedForms: boolean,
): string {
  const exact = segments(path)
    .map((segment) =>
      encodedForms ? segmentRegex(segment, false) : escapeRegex(segment),
    )
    .join("/");
  return `/${exact}${EXCEPTION_END}`;
}

/**
 * Shortens a normalized path to its first `count` segments: what a target
 * falls back to when its whole path makes a regex the browser refuses.
 */
export function pathPrefix(path: string, count: number): string {
  return `/${segments(path).slice(0, count).join("/")}`;
}

/** The number of segments of a normalized path. */
export function segmentCount(path: string): number {
  return segments(path).length;
}
