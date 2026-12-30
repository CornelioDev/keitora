// SPDX-License-Identifier: MIT OR Apache-2.0

// The popup's colours, read from its stylesheet: the block page's tokens, text
// that meets WCAG 2.2 AA (4.5:1) on what is behind it, and controls whose
// border and focus ring do (3:1).

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { contrast, resolve, themes } from "../../tests/support/contrast";

const here = dirname(fileURLToPath(import.meta.url));
const popup = themes(readFileSync(join(here, "popup.css"), "utf-8"));
const blockPage = themes(
  readFileSync(join(here, "../block-page/block-page.css"), "utf-8"),
);

describe.each(["light", "dark"] as const)("the popup's %s theme", (theme) => {
  it("uses the block page's tokens", () => {
    // The block page has no button, so it has no text on `--primary`.
    const { "--primary-foreground": onPrimary, ...shared } = popup[theme];

    expect(blockPage[theme]).toMatchObject(shared);
    expect(onPrimary).toBe("#18181b");
  });

  it.each([
    // The text of the popup, and of the choice of a blocklist.
    ["--foreground", "--background", 4.5],
    ["--muted-foreground", "--background", 4.5],
    ["--foreground", "--card", 4.5],
    // The button's text, and the button itself.
    ["--primary-foreground", "--primary", 4.5],
    ["--primary", "--background", 3],
    // The border of the choice, from both sides. The focus ring is the text's
    // colour on the background.
    ["--muted-foreground", "--card", 3],
  ])("has enough contrast for %s on %s", (front, back, least) => {
    const tokens = popup[theme];

    const ratio = contrast(
      resolve(tokens, `var(${front})`),
      resolve(tokens, `var(${back})`),
    );

    expect(ratio).toBeGreaterThanOrEqual(least);
  });
});
