// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * Contrast from the design tokens, for the T-3.14 acceptance tests. jsdom
 * computes no colors, so the colors a person sees are worked out from the
 * Tailwind classes of the mounted elements and the tokens of
 * src/styles/tokens.css (support/built-css.ts parses them).
 *
 * What it understands, which is what the app's components use: `text-<token>`
 * and `bg-<token>` with an optional opacity (`bg-strict/10`), plain or with
 * the `dark:` and `aria-pressed:` variants that apply to the element. Every
 * other class, and every other variant (hover, focus, data-*), is ignored.
 * Text with no color class takes `--foreground`, the page's color; a surface
 * with no `bg-*` class lets the one behind it show, down to `--background`.
 *
 * A tinted surface (`bg-strict/10`) is a color over whatever lies behind it,
 * so it is checked over that surface and also over `--background`: text must
 * stay readable if the tint moves to another surface.
 *
 * Left out, as WCAG 1.4.3 leaves them out or jsdom can't see them: text of
 * disabled controls, hidden text, text inside `<svg>` and the visually
 * hidden labels (`sr-only`).
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  composite,
  contrast,
  customProperty,
  parseColor,
  parseStylesheet,
  toHex,
  type Rgba,
  type Theme,
} from "./built-css";
import { hiddenFromPeople } from "./t3-14-screens";

/** src/styles/tokens.css, parsed. */
export const TOKENS = parseStylesheet(
  readFileSync(
    join(
      dirname(fileURLToPath(import.meta.url)),
      "..",
      "..",
      "..",
      "src",
      "styles",
      "tokens.css",
    ),
    "utf8",
  ),
);

/** The color of a token in a theme, as the stylesheet sets it. */
export function token(name: string, theme: Theme): Rgba {
  const value = customProperty([TOKENS], theme, name);
  if (value === undefined) throw new Error(`${name} is not set in tokens.css`);
  return parseColor(value);
}

/** The color a utility's name (`muted-foreground`, `strict/10`) stands for. */
function utilityColor(name: string, theme: Theme): Rgba | undefined {
  const [base = "", opacity] = name.split("/");
  if (!/^[a-z][a-z0-9-]*$/.test(base)) return undefined;
  try {
    const color = token(`--${base}`, theme);
    return opacity === undefined
      ? color
      : { ...color, a: Number(opacity) / 100 };
  } catch {
    return undefined;
  }
}

/** The variants of a class that are in effect for an element. */
function applies(variants: string[], element: Element, theme: Theme): boolean {
  return variants.every(
    (variant) =>
      (variant === "dark" && theme === "dark") ||
      (variant === "aria-pressed" &&
        element.getAttribute("aria-pressed") === "true"),
  );
}

/** The color the element's own classes give a property (`text` or `bg`). */
function ownColor(
  element: Element,
  property: "text" | "bg",
  theme: Theme,
): Rgba | undefined {
  let found: Rgba | undefined;
  let foundVariants = -1;
  for (const className of (element.getAttribute("class") ?? "").split(/\s+/)) {
    if (className === "" || className.includes("[")) continue;
    const parts = className.split(":");
    const utility = parts.pop() ?? "";
    if (!utility.startsWith(`${property}-`)) continue;
    if (!applies(parts, element, theme)) continue;
    const color = utilityColor(utility.slice(property.length + 1), theme);
    // A class with variants beats a plain one.
    if (color !== undefined && parts.length >= foundVariants) {
      found = color;
      foundVariants = parts.length;
    }
  }
  return found;
}

/** The colors the background of an element can have, worst cases included. */
function surfaces(element: Element, theme: Theme): Rgba[] {
  const page = token("--background", theme);
  const tints: Rgba[] = [];
  let opaque: Rgba | undefined;
  for (let node: Element | null = element; node !== null;) {
    const color = ownColor(node, "bg", theme);
    if (color !== undefined) {
      if (color.a >= 0.999) {
        opaque = color;
        break;
      }
      tints.push(color);
    }
    node = node.parentElement;
  }
  const bases = [opaque ?? page];
  if (tints.length > 0 && opaque !== undefined) bases.push(page);
  return bases.map((base) =>
    tints.reduceRight((under, tint) => composite(tint, under), base),
  );
}

/** The element's text color, from its own or the nearest ancestor's classes. */
function textColor(element: Element, theme: Theme): Rgba {
  for (let node: Element | null = element; node !== null;) {
    const color = ownColor(node, "text", theme);
    if (color !== undefined) return color;
    node = node.parentElement;
  }
  return token("--foreground", theme);
}

function exempt(element: Element): boolean {
  return (
    hiddenFromPeople(element) ||
    element.closest(
      'svg, .sr-only, [aria-disabled="true"], [disabled], [data-disabled], script, style, template',
    ) !== null
  );
}

/**
 * The text in `root` that has less than 4.5:1 against its background, one
 * line each: the text, its color, the surface and the ratio.
 */
export function lowContrastText(root: Element, theme: Theme): string[] {
  const found = new Set<string>();
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    const text = (node.textContent ?? "").replace(/\s+/g, " ").trim();
    const element = node.parentElement;
    if (text === "" || element === null || exempt(element)) continue;
    for (const surface of surfaces(element, theme)) {
      const ink = textColor(element, theme);
      const ratio = contrast(composite(ink, surface), surface);
      if (ratio < 4.5) {
        found.add(
          `"${text.slice(0, 40)}" in <${element.tagName.toLowerCase()} class="${(element.getAttribute("class") ?? "").slice(0, 60)}"> ` +
            `${toHex(composite(ink, surface))} on ${toHex(surface)} is ${ratio.toFixed(2)}:1 (${theme})`,
        );
      }
    }
  }
  return [...found];
}
