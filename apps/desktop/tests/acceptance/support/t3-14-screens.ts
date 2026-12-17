// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * Helpers shared by the T-3.14 acceptance tests (the accessibility pass):
 * one function per screen state the pass looks at, each starting the real
 * app shell (support/t3-3-shell.ts) over the fake service of the earlier
 * tasks (support/t3-4-timer.ts, support/t3-5-session.ts), plus the keyboard
 * helpers the tests share: what Tab reaches, Escape, and which dialogs are
 * open.
 *
 * The specs that use this file mock the Tauri modules themselves, as every
 * other acceptance spec does (`vi.mock` is per file).
 */

import { expect } from "vitest";

import type { Locale } from "@/i18n";

import { IDLE_STATE, eventually, tauri } from "./t3-2-tauri-fake";
import { mainArea, mountShell, type Shell } from "./t3-3-shell";
import {
  WORK,
  controlsNamed,
  enabledStartButtons,
  isOn,
  nameOf,
  readableText,
  serveService,
  settle,
  startButton,
  strictSwitch,
} from "./t3-4-timer";
import {
  BUTTONS,
  FREE_FOCUS,
  STRICT_FOCUS,
  buttonsNamed,
  serveSession,
} from "./t3-5-session";

/** The two languages of the app. */
export const LOCALES: readonly Locale[] = ["en", "es"];

/** How a screen is started: its language, and the theme the OS asks for. */
export interface OpenOptions {
  locale?: Locale;
  prefersDark?: boolean;
}

/** What the fake service says Work blocks. */
const WORK_DETAIL = {
  ...WORK,
  targets: [
    { kind: "site", pattern: "youtube.com" },
    { kind: "site", pattern: "*.reddit.com" },
    { kind: "app", name: "Discord", ids: { windows_exe: "Discord.exe" } },
  ],
  exceptions: ["music.youtube.com"],
  block_during_breaks: false,
};

/** The apps the fake service lists. */
const INSTALLED_APPS = [
  {
    name: "Telegram Desktop",
    windows_exe: "Telegram.exe",
    path: "C:\\Users\\ana\\AppData\\Roaming\\Telegram Desktop\\Telegram.exe",
    running: true,
  },
  {
    name: "Roblox",
    windows_exe: "RobloxPlayerBeta.exe",
    path: "C:\\Users\\ana\\AppData\\Local\\Roblox\\RobloxPlayerBeta.exe",
    running: false,
  },
];

/** The blocklist, installed apps and file picker the fake service answers. */
function serveDetails(): void {
  tauri.on("getblocklist", (args) => ({
    ...WORK_DETAIL,
    id: typeof args?.id === "string" ? args.id : WORK.id,
  }));
  tauri.on("listinstalledapps", () => ({
    items: INSTALLED_APPS,
    next_offset: null,
  }));
  tauri.on("pickexecutable", () => null);
  tauri.on("upsertblocklist", () => null);
}

// --- The screens -----------------------------------------------------------------

/** The Timer page at rest, ready to start. */
export async function openTimerIdle(options: OpenOptions = {}): Promise<Shell> {
  const locale = options.locale ?? "en";
  serveService();
  serveDetails();
  const shell = await mountShell({ ...options, path: "/timer" });
  await eventually(() => {
    expect(enabledStartButtons(shell, locale)).toHaveLength(1);
  });
  return shell;
}

/** The Timer page while a session runs, strict or not. */
export async function openTimerActive(
  strict: boolean,
  options: OpenOptions = {},
): Promise<Shell> {
  const locale = options.locale ?? "en";
  serveSession({ state: strict ? STRICT_FOCUS : FREE_FOCUS });
  const shell = await mountShell({ ...options, path: "/timer" });
  await eventually(() => {
    expect(buttonsNamed(shell, BUTTONS[locale].stop)).toHaveLength(1);
  });
  await settle();
  return shell;
}

/** The Blocklists page with Work selected, on its first tab. */
export async function openBlocklists(
  options: OpenOptions = {},
): Promise<Shell> {
  serveService({ state: IDLE_STATE, blocklists: [WORK] });
  serveDetails();
  const shell = await mountShell({ ...options, path: "/blocklists" });
  await eventually(() => {
    expect(readableText(mainArea(shell))).toContain("Work");
    expect(mainArea(shell).querySelectorAll('[role="tab"]')).toHaveLength(3);
  });
  await settle();
  return shell;
}

/** Activates the Apps tab of Work (with the keyboard) and returns its panel. */
export async function openAppsTab(shell: Shell): Promise<HTMLElement> {
  const tab = [
    ...mainArea(shell).querySelectorAll<HTMLElement>('[role="tab"]'),
  ].find((element) => /\b(apps|aplicaciones)\b/i.test(nameOf(element)));
  expect(tab, "an Apps tab").toBeDefined();
  (tab as HTMLElement).focus();
  pressKey(tab as HTMLElement, "Enter");
  let panel: HTMLElement | undefined;
  await eventually(() => {
    panel = [
      ...mainArea(shell).querySelectorAll<HTMLElement>('[role="tabpanel"]'),
    ].find(
      (candidate) =>
        candidate.getAttribute("data-state") !== "inactive" &&
        readableText(candidate).includes("Discord"),
    );
    expect(panel, "the Apps tab is shown").toBeDefined();
  });
  await settle();
  return panel as HTMLElement;
}

/** The "Add application" button of the Apps tab. */
export function addApplicationButton(panel: HTMLElement): HTMLElement {
  const found = controlsNamed(
    panel,
    "button",
    /\badd application\b|\bagregar aplicaci[oó]n\b/i,
  );
  expect(found, "one Add application button").toHaveLength(1);
  return found[0];
}

/** Opens the Add application dialog and waits for the listed apps. */
export async function openAddApplication(
  options: OpenOptions = {},
): Promise<{ shell: Shell; dialog: HTMLElement; trigger: HTMLElement }> {
  const shell = await openBlocklists(options);
  const trigger = addApplicationButton(await openAppsTab(shell));
  trigger.focus();
  trigger.click();
  const dialog = await theDialog();
  await eventually(() => {
    expect(readableText(dialog)).toContain("Roblox");
  });
  await settle();
  return { shell, dialog, trigger };
}

/** The Settings page, with the default preset loaded. */
export async function openSettings(options: OpenOptions = {}): Promise<Shell> {
  serveService();
  const shell = await mountShell({ ...options, path: "/settings" });
  await eventually(() => {
    expect(mainArea(shell).querySelectorAll("input").length).toBeGreaterThan(3);
  });
  await settle();
  return shell;
}

/** The History page, with a few sessions and block attempts to show. */
export async function openHistory(options: OpenOptions = {}): Promise<Shell> {
  serveService();
  const hour = 3_600_000;
  const session = (hoursAgo: number, focusMin: number) => ({
    started_at_unix_ms: Date.now() - hoursAgo * hour,
    blocklist_id: "work",
    preset: {
      focus_min: 25,
      short_break_min: 5,
      long_break_min: 15,
      cycles: 4,
    },
    lock: { kind: "none" },
    outcome: "completed",
    focus_ms: focusMin * 60_000,
  });
  tauri.on("gethistory", () => ({
    items: [session(1, 50), session(26, 25), session(50, 75)],
    next_offset: null,
  }));
  tauri.on("getblockevents", () => ({
    items: [
      { at_unix_ms: Date.now() - hour, kind: "site", target: "youtube.com" },
      { at_unix_ms: Date.now() - 2 * hour, kind: "app", target: "Discord" },
      {
        at_unix_ms: Date.now() - 3 * hour,
        kind: "site",
        target: "youtube.com",
      },
    ],
    next_offset: null,
  }));
  const shell = await mountShell({ ...options, path: "/history" });
  await eventually(() => {
    expect(mainArea(shell).querySelector('[aria-busy="true"]')).toBeNull();
    expect(readableText(mainArea(shell))).toContain("youtube.com");
  });
  await settle();
  return shell;
}

/** The Timer page with strict mode on, ready to open the confirmation. */
export async function readyForStrict(
  options: OpenOptions = {},
): Promise<Shell> {
  const locale = options.locale ?? "en";
  const shell = await openTimerIdle(options);
  strictSwitch(shell, locale).click();
  await settle();
  await eventually(() => {
    expect(isOn(strictSwitch(shell, locale))).toBe(true);
  });
  return shell;
}

/** Presses Start with strict on and waits for the confirmation dialog. */
export async function openStrictConfirmation(
  options: OpenOptions = {},
): Promise<{ shell: Shell; dialog: HTMLElement; start: HTMLElement }> {
  const shell = await readyForStrict(options);
  const start = startButton(shell, options.locale ?? "en");
  start.focus();
  start.click();
  const dialog = await theDialog();
  await settle();
  return { shell, dialog, start };
}

// --- Dialogs ---------------------------------------------------------------------

/** The open dialogs and alert dialogs, wherever they are rendered. */
export function visibleDialogs(): HTMLElement[] {
  return [
    ...document.querySelectorAll<HTMLElement>(
      '[role="dialog"], [role="alertdialog"]',
    ),
  ].filter(
    (dialog) =>
      dialog.getAttribute("data-state") !== "closed" &&
      readableText(dialog) !== "",
  );
}

/** Waits for exactly one open dialog and returns it. */
export async function theDialog(): Promise<HTMLElement> {
  await eventually(() => {
    expect(visibleDialogs()).toHaveLength(1);
  });
  return visibleDialogs()[0];
}

/** The `[role=alert]` elements in the document that say something. */
export function alerts(): HTMLElement[] {
  return [...document.querySelectorAll<HTMLElement>('[role="alert"]')].filter(
    (alert) => (alert.textContent ?? "").trim() !== "",
  );
}

// --- The keyboard ----------------------------------------------------------------

/** Presses and releases a key on an element. */
export function pressKey(target: Element, key: string): void {
  for (const type of ["keydown", "keyup"]) {
    target.dispatchEvent(
      new KeyboardEvent(type, { key, bubbles: true, cancelable: true }),
    );
  }
}

/** Escape, on whatever has the focus. */
export function pressEscape(): void {
  pressKey(document.activeElement ?? document.body, "Escape");
}

/** Whether an element, or an ancestor, is hidden from people. */
export function hiddenFromPeople(element: Element): boolean {
  for (let node: Element | null = element; node !== null;) {
    if (node.getAttribute("aria-hidden") === "true") return true;
    if (node.hasAttribute("hidden") || node.hasAttribute("inert")) return true;
    if (node instanceof HTMLElement && node.style.display === "none") {
      return true;
    }
    node = node.parentElement;
  }
  return false;
}

/**
 * What Tab reaches in `root`, in the order it does: the focusable elements
 * in document order, minus the disabled ones, those taken out of the tab
 * order with a negative `tabindex` and those hidden from people. An
 * `aria-disabled` control stays in, as it does for a browser.
 */
export function tabbableIn(root: Element): HTMLElement[] {
  return [
    ...root.querySelectorAll<HTMLElement>(
      "a[href], button, input, select, textarea, [tabindex]",
    ),
  ].filter((element) => {
    if (element.hasAttribute("disabled")) return false;
    const tabindex = element.getAttribute("tabindex");
    if (tabindex !== null && Number(tabindex) < 0) return false;
    if (element instanceof HTMLInputElement && element.type === "hidden") {
      return false;
    }
    return !hiddenFromPeople(element);
  });
}

/**
 * Opens a dialog from its trigger with the keyboard's help (focus, then
 * activate) and checks the dialog's focus: it moves in on opening, Escape
 * closes the dialog, and the focus goes back to the trigger.
 */
export async function expectFocusCycle(
  trigger: HTMLElement,
  what: string,
): Promise<void> {
  trigger.focus();
  trigger.click();
  const dialog = await theDialog();
  await eventually(() => {
    expect(
      dialog.contains(document.activeElement),
      `${what}: focus moves into the dialog when it opens`,
    ).toBe(true);
  });
  await expectEscapeReturnsFocus(trigger, what);
}

/** With a dialog open: Escape closes it, and the focus goes back to `trigger`. */
export async function expectEscapeReturnsFocus(
  trigger: HTMLElement,
  what: string,
): Promise<void> {
  pressEscape();
  await eventually(() => {
    expect(visibleDialogs(), `${what}: Escape closes the dialog`).toHaveLength(
      0,
    );
  });
  await eventually(() => {
    expect(
      document.activeElement,
      `${what}: focus goes back to what opened the dialog`,
    ).toBe(trigger);
  });
}
