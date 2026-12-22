// SPDX-License-Identifier: MIT OR Apache-2.0

// The pieces of regular expression that make `declarativeNetRequest` compare
// a request's path the way keitora-core does (crates/keitora-core/src/site.rs,
// "Path" and "Paths a server may read differently").
//
// Chrome caps each regex at 2 KB of compiled RE2 memory, which in practice
// is about 120 characters of these expressions, so the core's comparison is
// split into several short regexes, each one rule (rules.ts). Each piece here
// follows the start of an address (its scheme and host); every regex is used
// with `isUrlFilterCaseSensitive: false`, so letter case never matters.
//
// What the browser does first: it resolves `.` and `..` segments, also
// `%2E`, before the rules see the URL, but leaves every other encoded
// character as it is (`%73horts`, `%2F`), and the fragment in the URL: a
// `#` ends a path, like a `?`. A path is given here normalized
// (patterns.ts, `normalizePath`) and without its trailing `/`.
//
// A target errs toward blocking: where these regexes cannot follow the core
// exactly, they block more, never less, within what the core's tests pin. An
// exception errs the same way, so it exempts less, never more.

/** Any separator a lenient reading accepts: `/`, `%2F` or `%5C`. */
const SEP = "(?:/|%2f|%5c)";

/**
 * Between two segments of a target's path: a `/`, or what a lenient reading
 * drops or reads as one: parameters (`;…`, `%3B…`) or an encoded separator
 * (`%2F`, `%5C`), with or without a `/` after them. Any other encoded
 * character takes the place of parameters too, which blocks more than the
 * core; such a path is blocked anyway (`ENCODED_CHARACTER`) unless the
 * character is outside ASCII.
 */
const BETWEEN = "(?:[;%][^/?#]*/?|/)";

/**
 * Where a target's path may end: a `/`, the query, the fragment, parameters,
 * the end. The browser hands the fragment to the rules too, and it is never
 * part of the path.
 */
const END = "(?:[/?#;]|%3b|$)";

/** Like {@link END}, and also before any encoded character. */
const LOOSE_END = "(?:[/?#;%]|$)";

/**
 * What may follow an encoded separator right after a target's path: anything
 * but a `..` segment, which, read with that separator as a `/`, would climb
 * out of the path again (`/shorts%2F..%2Fwatch`, which the core does not
 * block). A `..` ends where a `/`, `%2F`, `%5C`, the query, the fragment
 * or the end follows it; anything else, an other encoded byte included
 * (`..%20`), makes a longer segment, which climbs nowhere. To keep this
 * short, a `..` before `%5C` counts as going on too, which blocks more.
 */
const NOT_CLIMBING = "(?:\\.?(?:$|[^.])|\\.\\.(?:[^/?#%]|%[^2]|%2[^f]))";

/**
 * A path with a percent-encoded unreserved character (a letter, a digit,
 * `-`, `.`, `_` or `~`), which the core decodes and the browser does not.
 * Following each such spelling of a target's path takes a regex too long
 * for Chrome, so the rules block every such path of the target's hosts.
 */
export const ENCODED_CHARACTER =
  "/[^?#]*%(?:3[0-9]|[46][1-9a-f]|[57][0-9a]|2[de]|5f|7e)";

/**
 * A path with an empty or `.` segment that the browser left: a separator
 * followed by another or by parameters, perhaps after a `.` (`//`, `/%2F`,
 * `/;x`, `/.%2F`). A lenient reading removes such segments, so a target's
 * path may follow anywhere; the rules block every such path of the target's
 * hosts.
 */
export const EMPTY_SEGMENT = `(?:/[^?#]*)?${SEP}(?:\\.|%2e)?(?:/|%2f|%5c|;|%3b)`;

/**
 * A path with a `..` the browser did not resolve, next to an encoded
 * separator or before parameters, which a lenient reading resolves: what a
 * target's {@link climbRegex} falls back to, for all of its hosts.
 */
export const ANY_CLIMB = "/[^?#]*(?:(?:%2f|%5c)\\.\\.|\\.\\.(?:;|%3b|%2f|%5c))";

/**
 * A path a server may read in more than one way: with a `;` or an encoded
 * `/`, `\` or `;` (empty segments are {@link EMPTY_SEGMENT}). What a target
 * whose path is too long for {@link pathRegex} falls back to, for all of its
 * hosts, next to {@link plainPathRegex}: it blocks every such path there.
 */
export const AMBIGUOUS_PATH = "/[^?#]*(?:;|%2f|%5c|%3b)";

/** Escapes the characters RE2 reads as operators. */
export function escapeRegex(text: string): string {
  return text.replace(/[\\^$.|?*+()[\]{}]/g, "\\$&");
}

/** The segments of a normalized path, without its leading `/`. */
export function segments(path: string): string[] {
  return path.slice(1).split("/");
}

/** A target's path, its segments joined as any lenient reading joins them. */
function lenientPath(path: string): string {
  return `/${segments(path).map(escapeRegex).join(BETWEEN)}`;
}

/**
 * The path `path` or a path below it, as read plainly or with parameters
 * dropped, or with encoded separators between its segments.
 */
export function pathRegex(path: string): string {
  return `${lenientPath(path)}${END}`;
}

/**
 * The path `path` or a path below it, as read plainly: its segments joined
 * by `/` only. Shorter than {@link pathRegex}, for long paths.
 */
export function plainPathRegex(path: string): string {
  return `${escapeRegex(path)}${END}`;
}

/**
 * Like {@link pathRegex}, and also when an encoded character follows the
 * path, which takes in {@link encodedSeparatorRegex} at the cost of blocking
 * the `..` that climbs out again.
 */
export function loosePathRegex(path: string): string {
  return `${lenientPath(path)}${LOOSE_END}`;
}

/**
 * The path `path` followed by an encoded separator (`/shorts%2Fabc`), which
 * a lenient reading takes for a `/`; with `alsoClimbingOut`, also when a `..`
 * follows, which then climbs out again.
 */
export function encodedSeparatorRegex(
  path: string,
  alsoClimbingOut: boolean,
): string {
  return `${lenientPath(path)}(?:%2f|%5c)${alsoClimbingOut ? "" : NOT_CLIMBING}`;
}

/**
 * A `..` the browser left (next to an encoded separator or parameters)
 * followed, later in the path, by the segment `segment`
 * (`/feed%2F..%2Fshorts`), which a lenient reading may climb into. It blocks
 * more than the core, which would also need the rest of the path to match.
 *
 * @param whole whether `segment` must end there; without, it is a prefix.
 */
export function climbRegex(segment: string, whole: boolean): string {
  return `/[^?#]*\\.\\.(?:[;%][^/?#]*)?${SEP}(?:[^?#]*${SEP})?${escapeRegex(segment)}${whole ? LOOSE_END : ""}`;
}

/**
 * The path `path` or a path below it, as an exception covers it: plainly,
 * and only if nothing in the path is ambiguous (no `//`, `;`, `%2F`, `%5C`
 * or `%3B`), then any query and fragment. Anything percent-encoded after
 * `path` makes it not apply, which exempts less than the core. The path `/`
 * covers `/` alone: any path below it starts with `//`.
 *
 * @param path a normalized path that is not ambiguous itself.
 */
export function exceptionPathRegex(path: string): string {
  const below = path === "/" ? "" : "(?:/[^/?#%;]+)*/?";
  return `${escapeRegex(path)}${below}(?:[?#].*)?$`;
}

/**
 * Shortens a normalized path to its first `count` segments: what a target
 * falls back to when its whole path makes regexes the browser refuses.
 */
export function pathPrefix(path: string, count: number): string {
  return `/${segments(path).slice(0, count).join("/")}`;
}
