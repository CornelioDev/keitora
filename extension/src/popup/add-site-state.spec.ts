// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  ADD_SITE,
  BLOCKLISTS,
  CHECK_SITE,
  parseBlocklistNames,
  parseSiteResult,
} from "./add-site-state";

describe("parseSiteResult", () => {
  it("takes from each question only the results it can have", () => {
    const check = (result: unknown) =>
      parseSiteResult({ type: CHECK_SITE, result }, CHECK_SITE);
    const add = (result: unknown) =>
      parseSiteResult({ type: ADD_SITE, result }, ADD_SITE);

    expect(check("can_add")).toBe("can_add");
    expect(check("added")).toBe("failed");
    expect(add("added")).toBe("added");
    // It would offer the button again after an addition.
    expect(add("can_add")).toBe("failed");
    expect([check("strict"), add("strict")]).toEqual(["strict", "strict"]);
  });

  it("refuses the answer to another question", () => {
    const answer = { type: CHECK_SITE, result: "already" };

    expect(parseSiteResult(answer, CHECK_SITE)).toBe("already");
    expect(parseSiteResult(answer, ADD_SITE)).toBe("failed");
  });
});

describe("parseBlocklistNames", () => {
  it("keeps only the id and the name", () => {
    const lists = [{ id: "work", name: "Work", color: "#336699" }];

    expect(parseBlocklistNames({ type: BLOCKLISTS, lists })).toEqual([
      { id: "work", name: "Work" },
    ]);
  });

  it("refuses every list if one is malformed", () => {
    for (const bad of [null, { id: "play" }, { id: 7, name: "Play" }]) {
      const lists = [{ id: "work", name: "Work" }, bad];
      expect(parseBlocklistNames({ type: BLOCKLISTS, lists })).toBe(null);
    }
    expect(parseBlocklistNames({ type: "zq", lists: [] })).toBe(null);
  });
});
