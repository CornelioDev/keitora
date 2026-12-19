// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  MAX_PATTERN_BYTES,
  isAmbiguousPath,
  normalizePath,
  readSitePattern,
} from "./patterns";

describe("readSitePattern", () => {
  it.each([
    ["reddit.com", "reddit.com"],
    ["  Reddit.COM  ", "reddit.com"],
    ["*.reddit.com", "reddit.com"],
    ["reddit.com.", "reddit.com"],
    ["bücher.example", "xn--bcher-kva.example"],
    ["ｅｘａｍｐｌｅ.net", "example.net"],
    ["under_score.example", "under_score.example"],
  ])("reads the domain of %j", (pattern, name) => {
    expect(readSitePattern(pattern)).toEqual({
      host: { kind: "domain", name },
      path: "",
    });
  });

  it.each([
    ["127.0.0.1", "127.0.0.1"],
    ["2130706433", "127.0.0.1"],
    ["0x7f.1", "127.0.0.1"],
    ["[::ffff:127.0.0.1]", "127.0.0.1"],
  ])("reads the IPv4 address of %j", (pattern, address) => {
    expect(readSitePattern(pattern)?.host).toEqual({ kind: "ipv4", address });
  });

  it("reads an IPv6 address in its compressed form", () => {
    expect(readSitePattern("[0:0:0:0:0:0:0:1]")?.host).toEqual({
      kind: "ipv6",
      address: "[::1]",
    });
  });

  it.each([
    ["reddit.com/", ""],
    ["reddit.com/a/..", ""],
    ["youtube.com/shorts", "/shorts"],
    ["youtube.com/shorts/", "/shorts"],
    ["youtube.com\\shorts", "/shorts"],
    ["youtube.com/Shorts", "/shorts"],
    ["youtube.com/%73horts/", "/shorts"],
    ["youtube.com/feed/%2e%2E/shorts", "/shorts"],
    ["wikipedia.org/wiki/Café", "/wiki/caf%c3%a9"],
  ])("reads the path of %j", (pattern, path) => {
    expect(readSitePattern(pattern)?.path).toBe(path);
  });

  it.each([
    "",
    "   ",
    "*",
    "*.",
    ".",
    "/shorts",
    "https://reddit.com",
    "reddit.com:443",
    "reddit.com:",
    "user@reddit.com",
    ".reddit.com",
    "reddit..com",
    "reddit.com..",
    "red dit.com",
    "reddit.com?x=1",
    "reddit.com/a?x=1",
    "reddit.com/a#top",
    "*.*.reddit.com",
    "red.*.com",
    "red!dit.com",
    "[::1",
    "[::1]:80",
    "red\tdit.com",
    "reddit.com\n",
    "reddit\u202e.com",
  ])("refuses %j", (pattern) => {
    expect(readSitePattern(pattern)).toBe(null);
  });

  it("refuses a pattern longer than the core's limit, in bytes", () => {
    const fits = `${"a".repeat(60)}.${"b".repeat(60)}.example/${"p".repeat(MAX_PATTERN_BYTES - 130)}`;
    expect(new TextEncoder().encode(fits).length).toBe(MAX_PATTERN_BYTES);

    expect(readSitePattern(fits)).not.toBe(null);
    expect(readSitePattern(`${fits}p`)).toBe(null);
    // Multi-byte characters count as their UTF-8 length.
    expect(readSitePattern(`ü${fits.slice(2)}`)).not.toBe(null);
    expect(readSitePattern(`ü${fits.slice(1)}`)).toBe(null);
  });
});

describe("normalizePath", () => {
  it.each([
    ["/Shorts", "/shorts"],
    ["/%73horts", "/shorts"],
    ["/%7E%2D%2e%5F%30", "/~-._0"],
    ["/a%2Fb%3B%C3%A9", "/a%2fb%3b%c3%a9"],
    ["/100%", "/100%"],
    ["/%2541", "/%2541"],
  ])("normalizes %j like the core", (path, normalized) => {
    expect(normalizePath(path)).toBe(normalized);
  });
});

describe("isAmbiguousPath", () => {
  it.each(["//a", "/a//b", "/a%2fb", "/a%5cb", "/a;b", "/a%3bb"])(
    "finds %j ambiguous",
    (path) => {
      expect(isAmbiguousPath(path)).toBe(true);
    },
  );

  it.each(["", "/", "/a/b/", "/a%252fb", "/caf%c3%a9"])(
    "finds %j plain",
    (path) => {
      expect(isAmbiguousPath(path)).toBe(false);
    },
  );
});
