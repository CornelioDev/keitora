// SPDX-License-Identifier: MIT OR Apache-2.0

// Contrast of the strict notice's text, computed from the stylesheet itself:
// the token values of each theme, the tint of the notice's background and the
// colour of its text. WCAG 2.2 AA asks 4.5:1 for text of normal size, and the
// notice's text is 15 px, regular weight.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import {
  type Rgb,
  type Tokens,
  contrast,
  resolve,
  themes,
} from "../../tests/support/contrast";

const css = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), "block-page.css"),
  "utf-8",
);

/** The declarations of the `.strict` rule. */
function strictRule(): string {
  const body = /\n\.strict\s*\{([^}]*)\}/.exec(css)?.[1];
  expect(body, "no .strict rule").toBeDefined();
  return body ?? "";
}

/**
 * The notice's background as the reader sees it: `--strict` at the rule's
 * tint, over the page's `--background`, on which the notice sits.
 */
function strictBackground(tokens: Tokens): Rgb {
  // Anchored on `background`: the border is a stronger tint of the same colour.
  const tint =
    /(?:^|[;\s])background\s*:\s*color-mix\(in srgb, var\(--strict\) (\d+)%, transparent\)/.exec(
      strictRule(),
    )?.[1];
  expect(
    tint,
    "the notice's background is not a tint of --strict",
  ).toBeDefined();
  const share = Number(tint) / 100;
  const strict = resolve(tokens, "var(--strict)");
  const page = resolve(tokens, "var(--background)");
  return [0, 1, 2].map((i) => share * strict[i] + (1 - share) * page[i]) as Rgb;
}

/** The colour of the notice's text, as the rule declares it. */
function strictText(tokens: Tokens): Rgb {
  const colour = /(?:^|[;\s])color\s*:\s*([^;]+);/.exec(strictRule())?.[1];
  expect(colour, "the notice declares no text colour").toBeDefined();
  return resolve(tokens, colour ?? "");
}

describe("the strict notice's contrast", () => {
  it.each(["light", "dark"] as const)(
    "meets WCAG AA for its text in the %s theme",
    (theme) => {
      const tokens = themes(css)[theme];

      const ratio = contrast(strictText(tokens), strictBackground(tokens));

      expect(ratio, `${theme}: ${ratio.toFixed(2)}:1`).toBeGreaterThanOrEqual(
        4.5,
      );
    },
  );

  // Why the light theme does not write the text in --strict: the check above
  // would let a change back to it through only if this one failed too.
  it("would fail with --strict as the text colour of the light theme", () => {
    const tokens = themes(css).light;

    const ratio = contrast(
      resolve(tokens, "var(--strict)"),
      strictBackground(tokens),
    );

    expect(ratio).toBeLessThan(4.5);
  });

  it("matches the WCAG reference values", () => {
    expect(contrast([0, 0, 0], [255, 255, 255])).toBeCloseTo(21, 5);
    expect(contrast([118, 118, 118], [255, 255, 255])).toBeCloseTo(4.54, 2);
  });
});
