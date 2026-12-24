// SPDX-License-Identifier: MIT OR Apache-2.0

// Filling the Settings page's Timer fields the way a person does, for
// acceptance tests after T-3.9 (t3-9-settings.spec.ts keeps its own copy of
// these few lines; later specs import them from here).

import { expect } from "vitest";

import { mainArea, type Shell } from "./t3-3-shell";
import { controlsIn, labelOf, settle } from "./t3-4-timer";

/** The one text or number field of the Settings page whose label matches. */
export function settingsField(shell: Shell, label: RegExp): HTMLInputElement {
  const found = controlsIn(mainArea(shell)).filter(
    (control) =>
      control instanceof HTMLInputElement &&
      ["text", "number", ""].includes(control.type) &&
      label.test(labelOf(control)),
  );
  expect(
    found,
    `the Settings page has one field labeled ${String(label)}`,
  ).toHaveLength(1);
  return found[0] as HTMLInputElement;
}

/** Types `value` into a field the way a person would, then leaves it. */
export async function typeInto(
  input: HTMLInputElement,
  value: string,
): Promise<void> {
  input.focus();
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new Event("change", { bubbles: true }));
  input.blur();
  await settle();
}
