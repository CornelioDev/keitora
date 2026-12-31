// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import { siteOf } from "./site";

const BLOCK_PAGE = "chrome-extension://abc/block-page/index.html";

describe("siteOf", () => {
  it("takes the blocked site only from the block page itself", () => {
    const query = "?url=https%3A%2F%2Fwww.news.example%2Flive#top";

    expect(siteOf(`${BLOCK_PAGE}${query}`, BLOCK_PAGE)).toBe("news.example");
    expect(siteOf(`${BLOCK_PAGE}/x${query}`, BLOCK_PAGE)).toBe(null);
    // A site that takes the same parameter is itself the site.
    expect(siteOf(`https://evil.example/${query}`, BLOCK_PAGE)).toBe(
      "evil.example",
    );
  });

  it("names no site for a host that DNS couldn't hold or that has no name", () => {
    const long = `${"a.".repeat(130)}example`;

    expect(siteOf(`https://${long}/`, BLOCK_PAGE)).toBe(null);
    expect(siteOf("https://./", BLOCK_PAGE)).toBe(null);
  });

  it("names no site for what is not an address", () => {
    for (const address of [undefined, null, 7, "", "news.example"]) {
      expect(siteOf(address, BLOCK_PAGE)).toBe(null);
    }
  });
});
