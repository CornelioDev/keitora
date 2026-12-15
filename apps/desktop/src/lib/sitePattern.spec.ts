// SPDX-License-Identifier: MIT OR Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import {
  MAX_PATTERN_BYTES,
  patternProblem,
  samePattern,
  siteKind,
} from "./sitePattern";

/** `pattern_validation` of T-1.4's shared fixture, in keitora-core. */
const FIXTURE = (
  JSON.parse(
    readFileSync(
      join(
        dirname(fileURLToPath(import.meta.url)),
        "../../../../crates/keitora-core/tests/acceptance/site_matcher.json",
      ),
      "utf8",
    ),
  ) as {
    pattern_validation: {
      valid: string[];
      invalid: { pattern: string; reason: string }[];
    };
  }
).pattern_validation;

describe("patternProblem", () => {
  it.each(FIXTURE.valid)("accepts the fixture's valid %j", (pattern) => {
    expect(patternProblem(pattern)).toBeNull();
  });

  it.each(FIXTURE.invalid.map(({ pattern, reason }) => [pattern, reason]))(
    "rejects the fixture's invalid %j (%s)",
    (pattern) => {
      expect(patternProblem(pattern)).not.toBeNull();
    },
  );

  it("names the problems a person can fix", () => {
    expect(patternProblem("")).toBe("empty");
    expect(patternProblem(" \u3000 ")).toBe("empty");
    expect(patternProblem("reddit com")).toBe("spaces");
    expect(patternProblem("reddit\tcom")).toBe("spaces");
    expect(patternProblem("https://")).toBe("scheme");
    expect(patternProblem("http://reddit.com/r/rust")).toBe("scheme");
    expect(patternProblem("youtube.com:443")).toBe("invalid");
    expect(patternProblem("reddit\u202E.com")).toBe("invalid");
  });

  it("measures the length in bytes of UTF-8, as the service does", () => {
    const longest = `${"a".repeat(MAX_PATTERN_BYTES - 4)}.com`;
    expect(patternProblem(longest)).not.toBe("tooLong");
    expect(patternProblem(`${"a".repeat(509)}.com`)).toBe("tooLong");
    // 171 × "ü" (2 bytes each) is 342 bytes, plus 171 "a": 513.
    expect(patternProblem(`${"üa".repeat(171)}`)).toBe("tooLong");
  });

  it("ignores whitespace around the pattern", () => {
    expect(patternProblem("  reddit.com  ")).toBeNull();
  });
});

describe("siteKind", () => {
  it("tells a domain, its subdomains and a path apart", () => {
    expect(siteKind("youtube.com")).toBe("domain");
    expect(siteKind("youtube.com/")).toBe("domain");
    expect(siteKind("127.0.0.1")).toBe("domain");
    expect(siteKind("*.twitch.tv")).toBe("subdomains");
    expect(siteKind("news.ycombinator.com/item")).toBe("path");
    expect(siteKind("*.reddit.com/r/rust")).toBe("path");
    expect(siteKind("youtube.com\\shorts")).toBe("path");
  });
});

describe("samePattern", () => {
  it("ignores letter case and surrounding whitespace", () => {
    expect(samePattern("YouTube.com ", "youtube.com")).toBe(true);
    expect(samePattern("youtube.com", "youtube.com/shorts")).toBe(false);
  });
});
