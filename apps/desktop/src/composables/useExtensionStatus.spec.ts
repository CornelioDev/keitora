// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  BROWSERS,
  countActiveBrowsers,
  type ShownExtensionState,
} from "./useExtensionStatus";

/** One row per browser, with the given statuses in the app's order. */
const rows = (...statuses: ShownExtensionState[]) =>
  BROWSERS.map((browser, index) => ({
    browser,
    status: statuses[index] ?? "unknown",
  }));

describe("countActiveBrowsers", () => {
  it("counts only the browsers where the extension is active", () => {
    expect(countActiveBrowsers(rows("active", "active", "active"))).toBe(3);
    expect(
      countActiveBrowsers(rows("active", "no_site_access", "inactive")),
    ).toBe(1);
  });

  it("is zero, not unknown, when no browser has it active", () => {
    expect(
      countActiveBrowsers(rows("inactive", "inactive", "no_site_access")),
    ).toBe(0);
  });

  it("is unknown only while every browser's status is", () => {
    expect(countActiveBrowsers(rows())).toBeUndefined();
    expect(countActiveBrowsers(rows("inactive", "active"))).toBe(1);
  });
});
