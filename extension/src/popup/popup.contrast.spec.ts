// SPDX-License-Identifier: MIT OR Apache-2.0

// The popup's colours, read from its stylesheet: the block page's tokens, and
// text that meets WCAG 2.2 AA (4.5:1) on the popup's background.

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
    expect(blockPage[theme]).toMatchObject(popup[theme]);
  });

  it.each(["--foreground", "--muted-foreground"])(
    "meets WCAG AA for text in %s",
    (token) => {
      const tokens = popup[theme];

      const ratio = contrast(
        resolve(tokens, `var(${token})`),
        resolve(tokens, "var(--background)"),
      );

      expect(ratio).toBeGreaterThanOrEqual(4.5);
    },
  );
});
