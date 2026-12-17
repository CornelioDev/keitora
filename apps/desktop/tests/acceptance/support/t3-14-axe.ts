// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * An axe-core run over what is mounted in the document, for the T-3.14
 * acceptance tests. `axe-core` is a devDependency of apps/desktop.
 *
 * The run checks WCAG 2.0, 2.1 and 2.2 level A and AA rules, on the whole
 * body, so it covers the shell (title bar, sidebar), the page and any dialog
 * a portal renders outside the page. Page-level rules (document title,
 * `<html lang>`, a main landmark) don't run: they belong to index.html and
 * src/main.ts, not to the components, and axe applies them only to a whole
 * document.
 *
 * jsdom has no layout, so the rules that need one are off: `color-contrast`
 * and its enhanced variant (colors are checked from the design tokens in
 * t3-14-contrast.spec.ts, and in the real app by the orchestrator),
 * `link-in-text-block`, `target-size` and `scrollable-region-focusable`.
 */

import axe from "axe-core";

/** The rules jsdom can't judge, because it computes no colors or sizes. */
export const LAYOUT_RULES_OFF = [
  "color-contrast",
  "color-contrast-enhanced",
  "link-in-text-block",
  "target-size",
  "scrollable-region-focusable",
] as const;

/** One line per violation: the rule, what it says and where. */
export async function axeViolations(): Promise<string[]> {
  const results = await axe.run(document.body, {
    runOnly: {
      type: "tag",
      values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"],
    },
    rules: Object.fromEntries(
      LAYOUT_RULES_OFF.map((id) => [id, { enabled: false }]),
    ),
  });
  return results.violations.map(
    (violation) =>
      `${violation.id} (${violation.impact ?? "?"}): ${violation.help} -> ` +
      violation.nodes.map((node) => node.target.join(" ")).join(" | "),
  );
}
