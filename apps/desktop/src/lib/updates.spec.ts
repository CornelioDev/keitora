// SPDX-License-Identifier: MIT OR Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";

import {
  fetchNewestRelease,
  isNewer,
  isVersion,
  MAX_ANSWER_BYTES,
  newestRelease,
} from "./updates";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("isNewer", () => {
  it("orders versions as SemVer does", () => {
    // The example of SemVer's section 11, then numbers of several digits.
    const ordered = [
      "1.0.0-alpha",
      "1.0.0-alpha.1",
      "1.0.0-alpha.beta",
      "1.0.0-beta",
      "1.0.0-beta.2",
      "1.0.0-beta.11",
      "1.0.0-rc.1",
      "1.0.0",
      "1.0.9",
      "1.0.10",
      "1.9.0",
      "10.0.0",
    ];
    ordered.forEach((version, i) => {
      ordered.forEach((other, j) => {
        expect(isNewer(version, other), `${version} > ${other}`).toBe(i > j);
      });
    });
  });

  it("is false for what isn't a version", () => {
    for (const bad of ["", "1.0", "01.0.0", "1.0.0-01", "1.0.0 ", "v1.0.0"]) {
      expect(isVersion(bad), bad).toBe(false);
      expect(isNewer("9.0.0", bad), bad).toBe(false);
      expect(isNewer(bad, "0.0.0"), bad).toBe(false);
    }
    expect(isVersion(`1.0.0-${"a".repeat(64)}`)).toBe(false);
  });
});

describe("newestRelease", () => {
  it("needs a version to compare with", () => {
    expect(newestRelease([{ tag_name: "v1.0.0" }], "unknown")).toBeNull();
  });
});

describe("fetchNewestRelease", () => {
  it("gives up on an answer longer than the limit", async () => {
    const release = JSON.stringify([{ tag_name: "v9.0.0" }]);
    const answer = release + " ".repeat(MAX_ANSWER_BYTES);
    vi.stubGlobal("fetch", async () => new Response(answer));

    await expect(fetchNewestRelease("0.1.0")).rejects.toThrow("too long");
  });
});
