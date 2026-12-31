// SPDX-License-Identifier: MIT OR Apache-2.0

// The matcher's own choices; the shared fixture of T-1.4 checks it through
// the navigation listener (tests/acceptance/t4-3-fixture.spec.ts).

import { describe, expect, it } from "vitest";

import { SiteMatcher, coversPath, lenientReadings } from "./site-matcher";

function blocks(
  sitePatterns: string[],
  url: string,
  exceptions: string[] = [],
): boolean {
  return new SiteMatcher({ sitePatterns, exceptions }).isBlocked(url);
}

describe("SiteMatcher", () => {
  it("blocks http(s) pages only", () => {
    expect(blocks(["reddit.com"], "https://old.reddit.com/r")).toBe(true);
    expect(blocks(["reddit.com"], "ftp://reddit.com/")).toBe(false);
    expect(blocks(["reddit.com"], "not a url")).toBe(false);
    expect(blocks(["reddit.com"], "https://notreddit.com/")).toBe(false);
  });

  it("ignores trailing dots, and a host made only of them", () => {
    expect(blocks(["reddit.com"], "https://reddit.com../")).toBe(true);
    expect(blocks(["reddit.com"], "https://.../")).toBe(false);
  });

  it("takes an IPv4-mapped address for its IPv4 address", () => {
    expect(blocks(["127.0.0.1"], "http://[::ffff:7f00:1]:80/")).toBe(true);
    expect(blocks(["[::1]"], "http://[::1]/x")).toBe(true);
    expect(blocks(["[::1]"], "http://0.0.0.1/")).toBe(false);
  });

  it("covers the bare domain of a www. target, never of an exception", () => {
    expect(blocks(["www.e.com"], "https://e.com./x")).toBe(true);
    expect(blocks(["www.e.com"], "https://old.e.com/")).toBe(false);
    expect(blocks(["www.e.com/a"], "https://e.com/a/b")).toBe(true);
    expect(blocks(["www.e.com/a"], "https://e.com/b")).toBe(false);
    expect(blocks(["www.example"], "https://example/")).toBe(false);
    expect(blocks(["e.com"], "https://e.com/", ["www.e.com"])).toBe(true);
  });

  it("compares the path, never the fragment", () => {
    expect(blocks(["e.com/shorts"], "https://e.com/shorts#x")).toBe(true);
    expect(blocks(["e.com/shorts"], "https://e.com/watch#/shorts")).toBe(false);
    expect(blocks(["e.com/shorts"], "https://e.com/feed%2F..%2Fshorts")).toBe(
      true,
    );
  });

  it("lets exceptions win, except a path one on an ambiguous path", () => {
    expect(blocks(["e.com"], "https://e.com/feed/x", ["e.com/feed"])).toBe(
      false,
    );
    expect(blocks(["e.com"], "https://e.com/feed;x", ["e.com/feed"])).toBe(
      true,
    );
    expect(blocks(["e.com"], "https://a.e.com//x", ["a.e.com"])).toBe(false);
  });
});

describe("helpers", () => {
  it("covers a path by whole segments", () => {
    expect(coversPath("/a", "/a")).toBe(true);
    expect(coversPath("/a", "/a/b")).toBe(true);
    expect(coversPath("/a", "/ab")).toBe(false);
  });

  it("reads an ambiguous path in eight ways, the path itself first", () => {
    const readings = lenientReadings("/a%2f..;x//b");

    expect(readings).toHaveLength(8);
    expect(readings[0]).toBe("/a%2f..;x//b");
    expect(readings).toContain("/b");
  });
});
