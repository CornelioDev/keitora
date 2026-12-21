// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  AMBIGUOUS_PATH,
  ANY_CLIMB,
  EMPTY_SEGMENT,
  ENCODED_CHARACTER,
  climbRegex,
  encodedSeparatorRegex,
  escapeRegex,
  exceptionPathRegex,
  loosePathRegex,
  pathPrefix,
  pathRegex,
  plainPathRegex,
  segments,
} from "./path-regex";
import { isAmbiguousPath, normalizePath } from "./patterns";
import { coversPath, lenientReadings } from "./site-matcher";

// keitora-core's path comparison, as site-matcher.ts follows it, judges the
// regexes on paths the shared fixture does not list.

function coreTargetCovers(rule: string, url: string): boolean {
  const path = normalizePath(new URL(url).pathname);
  return isAmbiguousPath(path)
    ? lenientReadings(path).some((reading) => coversPath(rule, reading))
    : coversPath(rule, path);
}

function coreExceptionCovers(rule: string, url: string): boolean {
  const path = normalizePath(new URL(url).pathname);
  return !isAmbiguousPath(path) && coversPath(rule, path);
}

/** Whether a path regex matches `url`, as a rule on its host would. */
function matches(pathRegex: string, url: string): boolean {
  return new RegExp(`^https?://[^/?#]*${pathRegex}`, "i").test(
    new URL(url).href,
  );
}

/**
 * Every path of one to three segments made of these pieces, after the first
 * `/`: names, dot segments, parameters and encoded letters, joined by the
 * separators servers may read as `/`.
 */
function corpus(): string[] {
  const segments = [
    "shorts",
    "x",
    "..",
    ".",
    "",
    ";x",
    "..;x",
    "%2e%2E",
    "shortsfoo",
    "%73HORTS",
  ];
  const separators = ["/", "%2F", "%5c"];
  let paths = segments.map((segment) => `/${segment}`);
  const all = [...paths];
  for (let more = 0; more < 2; more += 1) {
    paths = paths.flatMap((path) =>
      separators.flatMap((separator) =>
        segments.map((segment) => `${path}${separator}${segment}`),
      ),
    );
    all.push(...paths);
  }
  // The browser hands the query and the fragment to the rules too.
  return all.flatMap((path) => [
    `https://example.com${path}?q=/shorts`,
    `https://example.com${path}#/shorts//%73`,
  ]);
}

const URLS = corpus();

/** The regexes of the precise rules for a target with the path `rule`. */
function preciseRegexes(rule: string): string[] {
  return [
    pathRegex(rule),
    encodedSeparatorRegex(rule, false),
    climbRegex(segments(rule).at(-1) ?? "", true),
    ENCODED_CHARACTER,
    EMPTY_SEGMENT,
  ];
}

/** The regexes of the compact rules for a target with the path `rule`. */
function compactRegexes(rule: string): string[] {
  return [loosePathRegex(rule), ENCODED_CHARACTER, EMPTY_SEGMENT, ANY_CLIMB];
}

/** The regexes of the fallback for a target whose path is too long. */
function fallbackRegexes(rule: string): string[] {
  return [
    plainPathRegex(rule),
    ENCODED_CHARACTER,
    EMPTY_SEGMENT,
    AMBIGUOUS_PATH,
  ];
}

function blocks(regexes: readonly string[], url: string): boolean {
  return regexes.some((regex) => matches(regex, url));
}

const RULES = ["/shorts", "/x/shorts", "/shorts/x"];

describe("the regexes of a target", () => {
  it.each(RULES)("block every path the core blocks for %j", (rule) => {
    for (const regexes of [
      preciseRegexes(rule),
      fallbackRegexes(rule),
      compactRegexes(rule),
    ]) {
      const missed = URLS.filter(
        (url) => coreTargetCovers(rule, url) && !blocks(regexes, url),
      );

      expect(missed).toEqual([]);
    }
  });

  it.each(RULES)(
    "block more than the core for %j only around what a lenient reading changes",
    (rule) => {
      const regexes = preciseRegexes(rule);
      const extra = URLS.filter(
        (url) => blocks(regexes, url) && !coreTargetCovers(rule, url),
      );

      for (const url of extra) {
        expect(new URL(url).pathname, url).toMatch(/%|;|\/\/|\.\./);
      }
    },
  );

  it("follow the core on the shared fixture's lenient paths", () => {
    const regexes = preciseRegexes("/shorts");
    const blocked = (path: string) =>
      blocks(regexes, `https://youtube.com${path}`);

    expect(blocked("/feed%2F..%2Fshorts/abc")).toBe(true);
    expect(blocked("/feed/..;/shorts/abc")).toBe(true);
    expect(blocked("/shorts%2Fabc")).toBe(true);
    expect(blocked("/shorts%2F..%2Fwatch")).toBe(false);
    expect(blocked("/shortsfoo%2Fabc")).toBe(false);
    expect(blocked("/watch;shorts")).toBe(false);
    expect(blocked("/shorts%2F..%20")).toBe(true);
    expect(blocked("/shorts%5C..%2Ax")).toBe(true);
  });

  it("take the fragment for the end of the path", () => {
    const regexes = [
      ...preciseRegexes("/shorts"),
      ...fallbackRegexes("/shorts"),
      ...compactRegexes("/shorts"),
    ];
    const blocked = (path: string) =>
      blocks(regexes, `https://youtube.com${path}`);

    expect(blocked("/shorts#x")).toBe(true);
    expect(blocked("/shorts#")).toBe(true);
    expect(blocked("/watch#//")).toBe(false);
    expect(blocked("/watch#%41")).toBe(false);
    expect(blocked("/watch#/shorts")).toBe(false);
    expect(blocked("/watch#..%2Fshorts")).toBe(false);
  });

  it("match the characters of a path, not a pattern", () => {
    const regex = pathRegex(normalizePath("/c++/(a|b)/v1.0"));

    expect(matches(regex, "https://e.com/c++/(a|b)/v1.0/z")).toBe(true);
    expect(matches(regex, "https://e.com/c++;x/(a|b)%2Fv1.0")).toBe(true);
    expect(matches(regex, "https://e.com/ccc/a/v1x0")).toBe(false);
    expect(matches(regex, "https://e.com/c++(a|b)/v1.0")).toBe(false);
  });

  it("climb into a start of a segment without its end", () => {
    const regex = climbRegex("sho", false);

    expect(matches(regex, "https://e.com/a%2F..%2Fshorts")).toBe(true);
    expect(matches(regex, "https://e.com/a%2F..%2Fwatch")).toBe(false);
  });
});

describe("exceptionPathRegex", () => {
  it.each([...RULES, "/"])(
    "exempts no path the core does not, for %j",
    (rule) => {
      const regex = exceptionPathRegex(rule);
      const extra = URLS.filter(
        (url) => matches(regex, url) && !coreExceptionCovers(rule, url),
      );

      expect(extra).toEqual([]);
    },
  );

  it("exempts the path and below it, in any letter case", () => {
    const regex = exceptionPathRegex("/feed");

    expect(matches(regex, "https://e.com/Feed/x/?a=%2F;")).toBe(true);
    expect(matches(regex, "https://e.com/feedback")).toBe(false);
    expect(matches(regex, "https://e.com/feed/%41")).toBe(false);
    expect(matches(regex, "https://e.com/feed/x#a//%41")).toBe(true);
  });

  it("exempts the root page alone for the path `/`", () => {
    const regex = exceptionPathRegex("/");

    expect(matches(regex, "https://e.com/?x=1")).toBe(true);
    expect(matches(regex, "https://e.com/#a")).toBe(true);
    expect(matches(regex, "https://e.com/watch")).toBe(false);
    expect(matches(regex, "https://e.com//shorts")).toBe(false);
  });
});

describe("helpers", () => {
  it("shortens a path by whole segments", () => {
    expect(segments("/a/b/c")).toEqual(["a", "b", "c"]);
    expect(pathPrefix("/a/b/c", 2)).toBe("/a/b");
  });

  it("escapes every RE2 operator", () => {
    const text = "\\^$.|?*+()[]{}";

    expect(new RegExp(`^${escapeRegex(text)}$`).test(text)).toBe(true);
  });
});
