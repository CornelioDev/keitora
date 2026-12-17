// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.14, "Accessibility pass", what a screen reader
// announces. Test depth: standard. Target: WCAG 2.2 AA (AGENTS.md), 4.1.2
// (name, role, value) and 4.1.3 (status messages). Known carry-overs from
// the reviews of T-3.4 to T-3.13:
//
//  - A4 the strict confirmation's confirm button is `aria-disabled` until
//    the acknowledgment is checked; it points (`aria-describedby`) at text
//    that says why
//      the_strict_confirm_button_says_why_it_is_unavailable
//  - A4 after a failed strict start, one error is announced, not two (the
//    dialog's and the page's behind it)
//      a_failed_strict_start_shows_one_alert_not_two
//  - A4 no component carries hard-coded English for a screen reader: the
//    generated dialog, sheet and sidebar components had "Close" and
//    "Toggle Sidebar". Translated through vue-i18n, or removed
//      no_component_has_a_hard_coded_screen_reader_label
//  - A4 every control of every screen has a name, and in Spanish none of the
//    names is English (icon-only buttons included)
//      every_control_has_a_name_and_the_spanish_ones_are_spanish
//
// Not covered here: the language of the document (t0-10-i18n-app.spec.ts)
// and the shell's own names (t3-3-a11y.spec.ts).

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell } from "./support/t3-3-shell";
import {
  controlsIn,
  controlsNamed,
  nameOf,
  settle,
  tidy,
} from "./support/t3-4-timer";
import {
  LOCALES,
  alerts,
  hiddenFromPeople,
  openAddApplication,
  openBlocklists,
  openHistory,
  openSettings,
  openStrictConfirmation,
  openTimerActive,
  openTimerIdle,
} from "./support/t3-14-screens";

vi.mock("@tauri-apps/api/core", async () => {
  const { tauri: fake } = await import("./support/t3-2-tauri-fake");
  return { invoke: fake.invoke };
});
vi.mock("@tauri-apps/api/event", async () => {
  const { tauri: fake } = await import("./support/t3-2-tauri-fake");
  return { listen: fake.listen };
});
vi.mock("@tauri-apps/api/window", async () => {
  const { appWindow } = await import("./support/t3-3-shell");
  return { getCurrentWindow: () => appWindow };
});
vi.mock("@tauri-apps/api/webviewWindow", async () => {
  const { appWindow } = await import("./support/t3-3-shell");
  return { getCurrentWebviewWindow: () => appWindow };
});

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.clearAllMocks();
});

/** The confirmation's controls, in each language. */
const DIALOG = {
  en: { confirm: /\bstrict\b/i, acknowledge: /\bunderstand\b/i },
  es: { confirm: /\bestricta\b/i, acknowledge: /\bentiendo\b/i },
} as const satisfies Record<Locale, Record<string, RegExp>>;

describe("the strict confirmation's announcements (T-3.14, A4)", () => {
  it.each(LOCALES)(
    "the_strict_confirm_button_says_why_it_is_unavailable (%s)",
    async (locale) => {
      const { dialog } = await openStrictConfirmation({ locale });
      const found = controlsNamed(dialog, "button", DIALOG[locale].confirm);
      expect(found, "one confirm button").toHaveLength(1);
      const confirm = found[0];

      expect(confirm.getAttribute("aria-disabled")).toBe("true");
      const ids = (confirm.getAttribute("aria-describedby") ?? "")
        .split(/\s+/)
        .filter((id) => id !== "");
      expect(
        ids,
        "an unavailable button points at what explains it (aria-describedby)",
      ).not.toEqual([]);
      const described = ids
        .map((id) => {
          const target = document.getElementById(id);
          expect(target, `aria-describedby points at #${id}`).not.toBeNull();
          return tidy(target?.textContent ?? "");
        })
        .join(" ");
      expect(
        described,
        "the explanation is the acknowledgment the person has to check",
      ).toMatch(DIALOG[locale].acknowledge);
    },
  );

  it("a_failed_strict_start_shows_one_alert_not_two", async () => {
    const { dialog } = await openStrictConfirmation();
    tauri.on("startsession", () =>
      Promise.reject({ code: "service_unavailable" }),
    );
    const confirm = () => controlsNamed(dialog, "button", /\bstrict\b/i)[0];
    const [checkbox] = controlsIn(dialog).filter(
      (control) => control.getAttribute("role") === "checkbox",
    );
    checkbox.click();
    await eventually(() => {
      expect(confirm().getAttribute("aria-disabled")).toBeNull();
    });

    confirm().click();
    await eventually(() => {
      expect(tauri.count("startsession")).toBe(1);
      expect(alerts()).not.toEqual([]);
    });
    await settle();

    const announced = alerts().map((alert) => tidy(alert.textContent ?? ""));
    expect(
      announced,
      "the failure is announced once, in one live region",
    ).toHaveLength(1);
    expect(announced[0]).toMatch(/service/i);
  });
});

describe("hard-coded labels (T-3.14, A4)", () => {
  const src = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "src");

  function vueFiles(dir: string): string[] {
    return readdirSync(dir, { withFileTypes: true, recursive: true })
      .filter(
        (entry) =>
          entry.isFile() &&
          entry.name.endsWith(".vue") &&
          !join(entry.parentPath, entry.name).includes(`${join(src, "dev")}`),
      )
      .map((entry) => join(entry.parentPath, entry.name));
  }

  it("no_component_has_a_hard_coded_screen_reader_label", () => {
    // `<span class="sr-only">Close</span>`, `aria-label="Toggle Sidebar"`
    // and `title="..."`, in a component of the app (not the dev-only
    // gallery). Bound attributes (`:aria-label="t(...)"`) and text from
    // `{{ }}` don't match.
    const offenders: string[] = [];
    for (const file of vueFiles(src)) {
      const text = readFileSync(file, "utf8");
      const where = relative(src, file).split("\\").join("/");
      for (const match of text.matchAll(
        /<[A-Za-z][^<>]*\bclass="[^"]*\bsr-only\b[^"]*"[^<>]*>\s*([A-Za-z][^<>{}]*)</g,
      )) {
        offenders.push(`${where}: sr-only text "${tidy(match[1] ?? "")}"`);
      }
      for (const match of text.matchAll(
        /(?<![:\w-])(aria-label|title|aria-description)="([^"]*[A-Za-z][^"]*)"/g,
      )) {
        offenders.push(`${where}: ${match[1] ?? ""}="${match[2] ?? ""}"`);
      }
    }
    expect(offenders, "use vue-i18n (t()) or remove the label").toEqual([]);
  });
});

/** Words a Spanish name must not contain: the English ones the app uses. */
const ENGLISH_NAME =
  /\b(close|open|menu|actions?|rename|delete|remove|minimi[sz]e|maximi[sz]e|restore|toggle|search|add|cancel|edit|back|start|stop|pause|resume|skip|save|settings|history|timer|blocklists?|strict|days|try again|browse)\b/i;

/** What a person operates, as opposed to elements that only hold focus. */
const INTERACTIVE =
  'button, a[href], input, select, textarea, [role="button"], [role="link"], [role="combobox"], [role="switch"], [role="checkbox"], [role="radio"], [role="tab"], [role="menuitem"]';

describe("names of controls (T-3.14, A4)", () => {
  it("every_control_has_a_name_and_the_spanish_ones_are_spanish", async () => {
    const screens: [string, () => Promise<unknown>][] = [
      ["the idle Timer page", () => openTimerIdle({ locale: "es" })],
      ["the strict Timer page", () => openTimerActive(true, { locale: "es" })],
      ["the Blocklists page", () => openBlocklists({ locale: "es" })],
      [
        "the Add application dialog",
        () => openAddApplication({ locale: "es" }),
      ],
      ["the Settings page", () => openSettings({ locale: "es" })],
      ["the History page", () => openHistory({ locale: "es" })],
      [
        "the strict confirmation",
        () => openStrictConfirmation({ locale: "es" }),
      ],
    ];
    const problems: string[] = [];
    for (const [screen, open] of screens) {
      tauri.reset();
      await open();
      for (const control of controlsIn(document.body)) {
        if (hiddenFromPeople(control) || !control.matches(INTERACTIVE))
          continue;
        // The apps' and blocklists' own names (Discord, Work) are data.
        const name = nameOf(control);
        const what = `${screen}: <${control.tagName.toLowerCase()} ${
          control.getAttribute("role") ?? ""
        }>`;
        if (name === "") {
          problems.push(`${what} has no name`);
        } else if (ENGLISH_NAME.test(name)) {
          problems.push(`${what} is named "${name}", in English`);
        }
      }
      cleanupShell();
    }
    expect(problems).toEqual([]);
  });
});
