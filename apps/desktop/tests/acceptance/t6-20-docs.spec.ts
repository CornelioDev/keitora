// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * @vitest-environment node
 */

// Acceptance test for T-6.20: the user guide, the threat model, the
// architecture and ADR-0045 say what the check for new versions sends
// (docs/roadmap.md). Whether what they say is right is for validation.
//
//      the_user_guide_tells_about_the_check_for_new_versions
//      the_threat_model_the_architecture_and_adr_0045_name_the_destination

import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

const docs = fileURLToPath(new URL("../../../../docs/", import.meta.url));

function read(...path: string[]): string {
  return readFileSync(join(docs, ...path), "utf8");
}

describe("documents (T-6.20)", () => {
  it("the_user_guide_tells_about_the_check_for_new_versions", () => {
    const guide = read("user-guide.md");

    expect(guide).toMatch(/check(s|ing)?\s+for\s+new\s+versions/i);
    expect(guide).toMatch(/GitHub/);
  });

  it("the_threat_model_the_architecture_and_adr_0045_name_the_destination", () => {
    const adr = readdirSync(join(docs, "adr")).filter((name) =>
      /^0045-.*\.md$/.test(name),
    );
    expect(adr, "docs/adr/0045-*.md").toHaveLength(1);

    for (const path of [
      ["threat-model.md"],
      ["architecture.md"],
      ["adr", adr[0]],
    ]) {
      expect(read(...path), path.join("/")).toContain("api.github.com");
    }
  });
});
