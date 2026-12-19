// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  escapeRegex,
  exceptionPathRegex,
  pathPrefix,
  segmentCount,
  targetPathRegex,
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
  return all.map((path) => `https://example.com${path}?q=/shorts`);
}

const URLS = corpus();

describe("targetPathRegex", () => {
  it.each(["/shorts", "/x/shorts", "/shorts/x"])(
    "blocks every path the core blocks for %j",
    (rule) => {
      const regex = targetPathRegex(rule);
      const missed = URLS.filter(
        (url) => coreTargetCovers(rule, url) && !matches(regex, url),
      );

      expect(missed).toEqual([]);
    },
  );

  it.each(["/shorts", "/x/shorts", "/shorts/x"])(
    "blocks more than the core for %j only around dot segments or parameters",
    (rule) => {
      const regex = targetPathRegex(rule);
      const extra = URLS.filter(
        (url) => matches(regex, url) && !coreTargetCovers(rule, url),
      );

      for (const url of extra) {
        expect(new URL(url).pathname, url).toMatch(/\.|%2e|;|%3b/i);
      }
    },
  );

  it("matches the characters of a path, not a pattern", () => {
    const regex = targetPathRegex(normalizePath("/c++/(a|b)/v1.0"));

    expect(matches(regex, "https://e.com/c++/(a|b)/v1.0/z")).toBe(true);
    expect(matches(regex, "https://e.com/c%2B%2B/%28a|b%29/v1%2E0")).toBe(true);
    expect(matches(regex, "https://e.com/ccc/a/v1x0")).toBe(false);
  });
});

describe("exceptionPathRegex", () => {
  it.each([
    ["/shorts", true],
    ["/shorts", false],
    ["/x/shorts", true],
    ["/shorts/x", false],
  ] as const)(
    "exempts no path the core does not, for %j (encoded forms: %j)",
    (rule, encodedForms) => {
      const regex = exceptionPathRegex(rule, encodedForms);
      const extra = URLS.filter(
        (url) => matches(regex, url) && !coreExceptionCovers(rule, url),
      );

      expect(extra).toEqual([]);
    },
  );

  it("exempts the encoded forms of its letters only when asked to", () => {
    const url = "https://e.com/%73HORTS/x";

    expect(matches(exceptionPathRegex("/shorts", true), url)).toBe(true);
    expect(matches(exceptionPathRegex("/shorts", false), url)).toBe(false);
    expect(
      matches(exceptionPathRegex("/shorts", false), "https://e.com/Shorts"),
    ).toBe(true);
  });
});

describe("helpers", () => {
  it("shortens a path by whole segments", () => {
    expect(segmentCount("/a/b/c")).toBe(3);
    expect(pathPrefix("/a/b/c", 2)).toBe("/a/b");
  });

  it("escapes every RE2 operator", () => {
    const text = "\\^$.|?*+()[]{}";

    expect(new RegExp(`^${escapeRegex(text)}$`).test(text)).toBe(true);
  });
});
