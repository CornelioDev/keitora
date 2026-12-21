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
import { normalizePath } from "./patterns";

// keitora-core's path comparison (crates/keitora-core/src/site.rs), ported
// here to judge the regexes against it on paths the shared fixture does not
// list.

function isAmbiguous(path: string): boolean {
  return /\/\/|%2f|%5c|%3b|;/.test(path);
}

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

function resolveDotSegments(path: string): string {
  const segments: string[] = [];
  const parts = path.replace(/^\//, "").split("/");
  parts.forEach((segment, at) => {
    if (segment === "." || segment === "..") {
      if (segment === "..") {
        segments.pop();
      }
      if (at === parts.length - 1) {
        segments.push("");
      }
    } else {
      segments.push(segment);
    }
  });
  return segments.map((segment) => `/${segment}`).join("");
}

function lenientReadings(path: string): string[] {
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

function covers(rule: string, path: string): boolean {
  return path.startsWith(rule) && [undefined, "/"].includes(path[rule.length]);
}

function coreTargetCovers(rule: string, url: string): boolean {
  const path = normalizePath(new URL(url).pathname);
  return isAmbiguous(path)
    ? lenientReadings(path).some((reading) => covers(rule, reading))
    : covers(rule, path);
}

function coreExceptionCovers(rule: string, url: string): boolean {
  const path = normalizePath(new URL(url).pathname);
  return !isAmbiguous(path) && covers(rule, path);
}

/** Whether a path regex matches `url`, as a rule on its host would. */
function matches(pathRegex: string, url: string): boolean {
  return new RegExp(`^https?://[^/?]*${pathRegex}`, "i").test(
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
  return all.map((path) => `https://example.com${path}?q=/shorts`);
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
  it.each(RULES)("exempts no path the core does not, for %j", (rule) => {
    const regex = exceptionPathRegex(rule);
    const extra = URLS.filter(
      (url) => matches(regex, url) && !coreExceptionCovers(rule, url),
    );

    expect(extra).toEqual([]);
  });

  it("exempts the path and below it, in any letter case", () => {
    const regex = exceptionPathRegex("/feed");

    expect(matches(regex, "https://e.com/Feed/x/?a=%2F;")).toBe(true);
    expect(matches(regex, "https://e.com/feedback")).toBe(false);
    expect(matches(regex, "https://e.com/feed/%41")).toBe(false);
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
