// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * Helpers shared by the T-3.4 acceptance tests: the Timer page at rest
 * ("**Timer** page (idle): `TimerRing`, preset select, blocklist select,
 * strict switch, Start").
 *
 * The page is started inside the real app shell (support/t3-3-shell.ts), with
 * the Tauri boundary faked by support/t3-2-tauri-fake.ts, so the tests see
 * what a person sees: roles, accessible names, text and the IPC commands the
 * page sends. They do not depend on how the page is built, except for what
 * docs/ui-stack.md names: `src/components/TimerRing.vue`.
 *
 * Controls are found the way assistive technology finds them:
 *
 * - a select is a `combobox` (shadcn-vue's `Select`, or a native `<select>`)
 *   named by its label (`<label for>`, `aria-labelledby` or `aria-label`);
 * - the strict switch is a `switch` named the same way;
 * - Start is a button named by its text or `aria-label`.
 *
 * A select is opened with the keyboard (Enter on it), and an option is chosen
 * with Enter too, so every test that picks an option also proves the select
 * works without a mouse.
 */

import { flushPromises } from "@vue/test-utils";
import { expect } from "vitest";
import type { Component } from "vue";

import type { Locale } from "@/i18n";

import {
  IDLE_STATE,
  PRESET,
  SOCIAL_LIST,
  WORK_LIST,
  eventually,
  tauri,
} from "./t3-2-tauri-fake";
import { mainArea, type Shell } from "./t3-3-shell";

// --- Data the fake service answers with --------------------------------------

/** The durations, in minutes, and the cycles of a session. */
export interface Preset {
  focus_min: number;
  short_break_min: number;
  long_break_min: number;
  cycles: number;
}

/** A blocklist as `list_blocklists` returns it. */
export interface Summary {
  id: string;
  name: string;
  color: string;
}

/** The classic pomodoro: 25 / 5 / 15, 4 cycles (the mockup's preset). */
export const CLASSIC: Preset = PRESET;

/**
 * A default preset that matches no built-in one, with a total length (2 h
 * 55 min) other than the classic one's (2 h 10 min).
 */
export const CUSTOM: Preset = {
  focus_min: 45,
  short_break_min: 10,
  long_break_min: 20,
  cycles: 3,
};

/** The longest preset the service accepts (`PomodoroPreset::new`). */
export const LONGEST: Preset = {
  focus_min: 120,
  short_break_min: 30,
  long_break_min: 60,
  cycles: 8,
};

/** The ranges `PomodoroPreset::new` accepts (keitora-core, T-1.3). */
export const PRESET_RANGES = {
  focus_min: [1, 120],
  short_break_min: [1, 30],
  long_break_min: [1, 60],
  cycles: [1, 8],
} as const;

export const WORK: Summary = WORK_LIST;
export const SOCIAL: Summary = SOCIAL_LIST;

/** Sessions that are running, in every phase and lock a session can have. */
export const RUNNING_STATES = {
  focus: {
    phase: "focus",
    cycle: 1,
    remaining_ms: 1_200_000,
    paused: false,
    lock: { kind: "none" },
    blocklist_id: "work",
  },
  "strict focus": {
    phase: "focus",
    cycle: 2,
    remaining_ms: 600_000,
    paused: false,
    lock: { kind: "until_timer_ends" },
    blocklist_id: "work",
  },
  "paused focus": {
    phase: "focus",
    cycle: 1,
    remaining_ms: 900_000,
    paused: true,
    lock: { kind: "none" },
    blocklist_id: "work",
  },
  "short break": {
    phase: "short_break",
    cycle: 1,
    remaining_ms: 300_000,
    paused: false,
    lock: { kind: "none" },
    blocklist_id: "work",
  },
  "long break": {
    phase: "long_break",
    cycle: 4,
    remaining_ms: 900_000,
    paused: false,
    lock: { kind: "random_text", len: 20 },
    blocklist_id: "social",
  },
} as const;

/** What the fake service answers; each part has a default. */
export interface ServiceSetup {
  /** `get_state`; no session by default. */
  state?: unknown;
  /** The default preset of `get_settings`; the classic one by default. */
  defaultPreset?: Preset;
  /** `list_blocklists`; Work and Social by default. */
  blocklists?: Summary[];
}

/**
 * Makes the fake service answer the page's commands. `start_session`
 * succeeds; a test that needs it to fail or wait registers its own handler.
 * The history and the block events are empty (the idle Timer page shows
 * today's totals since T-3.10). Launch at login (T-3.13, a local command
 * that never reaches the service) reads off, and changing it succeeds. No
 * browser's extension is active (T-4.6's `get_extension_status`), and no
 * open app would be closed (T-6.18's `list_apps_to_close`), so Start starts
 * at once.
 */
export function serveService(setup: ServiceSetup = {}): void {
  const state = setup.state ?? IDLE_STATE;
  const defaultPreset = setup.defaultPreset ?? CLASSIC;
  const lists = setup.blocklists ?? [WORK, SOCIAL];
  tauri.on("getstate", () => state);
  tauri.on("getsettings", () => ({ default_preset: defaultPreset }));
  tauri.on("listblocklists", () => ({ items: lists, next_offset: null }));
  tauri.on("startsession", () => null);
  tauri.on("listappstoclose", () => []);
  tauri.on("gethistory", () => ({ items: [], next_offset: null }));
  tauri.on("getblockevents", () => ({ items: [], next_offset: null }));
  tauri.on("getlaunchatlogin", () => false);
  tauri.on("setlaunchatlogin", () => null);
  tauri.on("getextensionstatus", () => [
    { browser: "chrome", status: "inactive" },
    { browser: "edge", status: "inactive" },
    { browser: "brave", status: "inactive" },
  ]);
}

/** Lets the page load what it asked the service for. */
export async function settle(): Promise<void> {
  for (let round = 0; round < 5; round += 1) {
    await flushPromises();
  }
}

// --- Reading the page --------------------------------------------------------

/** Collapses whitespace, and the spaces around `:` (`25 : 00` → `25:00`). */
export function tidy(text: string): string {
  return text
    .replace(/\s+/g, " ")
    .replace(/\s*:\s*/g, ":")
    .trim();
}

/** Whether an element is hidden from people, up to (not including) `root`. */
function isHidden(element: Element, root?: Element): boolean {
  let current: Element | null = element;
  while (current !== null && current !== root) {
    if (current.getAttribute("aria-hidden") === "true") return true;
    if (current.hasAttribute("hidden")) return true;
    if (current instanceof HTMLElement && current.style.display === "none") {
      return true;
    }
    current = current.parentElement;
  }
  return false;
}

/**
 * The text a person reads or a screen reader announces in `root`: its text,
 * plus the `aria-label`s, minus anything hidden (`aria-hidden`, `hidden`,
 * `display: none`). With `outsideSvg`, text inside an `<svg>` is left out,
 * to check that something is not only drawn.
 */
export function readableText(
  root: Element,
  options: { outsideSvg?: boolean } = {},
): string {
  const parts: string[] = [];
  const walk = (node: Node): void => {
    if (node.nodeType === Node.TEXT_NODE) {
      parts.push(node.textContent ?? "");
      return;
    }
    if (!(node instanceof Element)) return;
    if (isHidden(node, node.parentElement ?? undefined)) return;
    if (["SCRIPT", "STYLE", "TEMPLATE"].includes(node.tagName)) return;
    if (options.outsideSvg === true && node.tagName.toLowerCase() === "svg") {
      return;
    }
    parts.push(" ");
    const label = node.getAttribute("aria-label");
    if (label !== null && label.trim() !== "") parts.push(label, " ");
    for (const child of [...node.childNodes]) walk(child);
    parts.push(" ");
  };
  walk(root);
  return tidy(parts.join(""));
}

/** The readable text of the Timer page (the main area of the shell). */
export function pageText(shell: Shell): string {
  return readableText(mainArea(shell));
}

/** Every non-empty text node in the document, tidied. */
function textNodes(): string[] {
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const texts: string[] = [];
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    const text = tidy(node.textContent ?? "");
    if (text !== "") texts.push(text);
  }
  return texts;
}

/** A record of the text in the document, to see later what appeared. */
export function snapshotText(): Set<string> {
  return new Set(textNodes());
}

/** The text in the document that was not there at `before`. */
export function textAddedSince(before: Set<string>): string {
  return textNodes()
    .filter((text) => !before.has(text))
    .join(" ");
}

// --- Finding controls --------------------------------------------------------

const CONTROL_SELECTOR = [
  "button",
  "a[href]",
  "input",
  "select",
  "textarea",
  '[role="button"]',
  '[role="link"]',
  '[role="combobox"]',
  '[role="switch"]',
  '[role="checkbox"]',
  '[role="radio"]',
  '[role="tab"]',
  '[role="slider"]',
  "[tabindex]",
].join(", ");

const NATIVE_CONTROLS = ["BUTTON", "A", "INPUT", "SELECT", "TEXTAREA"];

/**
 * Every control a person can reach in `root`: native controls and elements
 * with a widget role, minus those hidden from people (such as the hidden
 * native `<select>` reka-ui adds for forms) and plain elements made focusable
 * only from script (`tabindex="-1"`).
 */
export function controlsIn(root: Element): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(CONTROL_SELECTOR)].filter(
    (element) =>
      !isHidden(element) &&
      !(
        element.getAttribute("tabindex") === "-1" &&
        !NATIVE_CONTROLS.includes(element.tagName) &&
        element.getAttribute("role") === null
      ),
  );
}

/**
 * The label of a control: what its `aria-labelledby` points at, its
 * `aria-label`, a `<label for>` pointing at it, or a `<label>` around it.
 * Not its own text: a select's text is its value, not its name.
 */
export function labelOf(element: Element): string {
  const doc = element.ownerDocument;
  const labelledBy = (element.getAttribute("aria-labelledby") ?? "")
    .split(/\s+/)
    .filter((id) => id !== "")
    .map((id) => doc.getElementById(id)?.textContent ?? "")
    .join(" ");
  if (tidy(labelledBy) !== "") return tidy(labelledBy);
  const ariaLabel = element.getAttribute("aria-label") ?? "";
  if (tidy(ariaLabel) !== "") return tidy(ariaLabel);
  if (element.id !== "") {
    const forIt = [...doc.querySelectorAll("label")]
      .filter((label) => label.htmlFor === element.id)
      .map((label) => label.textContent ?? "")
      .join(" ");
    if (tidy(forIt) !== "") return tidy(forIt);
  }
  return tidy(element.closest("label")?.textContent ?? "");
}

/** The accessible name of a control: its label, else its text or title. */
export function nameOf(element: Element): string {
  const label = labelOf(element);
  if (label !== "") return label;
  const text = readableText(element);
  if (text !== "") return text;
  return tidy(element.getAttribute("title") ?? "");
}

/** Whether a control is disabled: natively, or with `aria-disabled`. */
export function isDisabled(element: Element): boolean {
  return (
    element.hasAttribute("disabled") ||
    element.getAttribute("aria-disabled") === "true"
  );
}

/** The kinds of control the page has. */
export type ControlKind = "combobox" | "switch" | "button" | "action";

function isKind(element: HTMLElement, kind: ControlKind): boolean {
  const role = element.getAttribute("role");
  const isButton =
    role === "button" ||
    (element.tagName === "BUTTON" && (role === null || role === "button"));
  switch (kind) {
    case "combobox":
      return role === "combobox" || (element.tagName === "SELECT" && !role);
    case "switch":
      return role === "switch";
    case "button":
      return isButton;
    case "action":
      return (
        isButton ||
        role === "link" ||
        (element.tagName === "A" && element.hasAttribute("href"))
      );
  }
}

/**
 * The controls of a kind in `root` whose name matches. Selects and switches
 * are matched by their label; buttons and links by their full name.
 */
export function controlsNamed(
  root: Element,
  kind: ControlKind,
  name: RegExp,
): HTMLElement[] {
  return controlsIn(root).filter(
    (element) =>
      isKind(element, kind) &&
      name.test(
        kind === "combobox" || kind === "switch"
          ? labelOf(element)
          : nameOf(element),
      ),
  );
}

/** The one control of a kind in `root` whose name matches. */
export function theControl(
  root: Element,
  kind: ControlKind,
  name: RegExp,
  what: string,
): HTMLElement {
  const found = controlsNamed(root, kind, name);
  expect(
    found.length,
    `the Timer page should have one ${what}: a ${kind} named ${String(name)}`,
  ).toBe(1);
  return found[0];
}

/** The names of the page's controls in each language (MVP mockup, es). */
export const NAMES = {
  en: {
    preset: /preset/i,
    blocklist: /block\s*list/i,
    strict: /strict/i,
    start: /\bstart\b/i,
    blocklistsScreen: /block\s*lists?/i,
  },
  es: {
    preset: /preset/i,
    blocklist: /lista de bloqueo/i,
    strict: /modo estricto/i,
    start: /\biniciar\b/i,
    blocklistsScreen: /listas? de bloqueo/i,
  },
} as const satisfies Record<Locale, Record<string, RegExp>>;

export function presetSelect(shell: Shell, locale: Locale = "en"): HTMLElement {
  return theControl(
    mainArea(shell),
    "combobox",
    NAMES[locale].preset,
    "preset select",
  );
}

export function blocklistSelect(
  shell: Shell,
  locale: Locale = "en",
): HTMLElement {
  return theControl(
    mainArea(shell),
    "combobox",
    NAMES[locale].blocklist,
    "blocklist select",
  );
}

export function strictSwitch(shell: Shell, locale: Locale = "en"): HTMLElement {
  return theControl(
    mainArea(shell),
    "switch",
    NAMES[locale].strict,
    "strict mode switch",
  );
}

export function startButton(shell: Shell, locale: Locale = "en"): HTMLElement {
  return theControl(
    mainArea(shell),
    "button",
    NAMES[locale].start,
    "Start button",
  );
}

/** The Start buttons a person could press now (present and not disabled). */
export function enabledStartButtons(
  shell: Shell,
  locale: Locale = "en",
): HTMLElement[] {
  return controlsNamed(mainArea(shell), "button", NAMES[locale].start).filter(
    (button) => !isDisabled(button),
  );
}

/** Whether a switch is on. */
export function isOn(element: Element): boolean {
  if (element instanceof HTMLInputElement) return element.checked;
  return element.getAttribute("aria-checked") === "true";
}

// --- Using selects -----------------------------------------------------------

function press(target: Element, key: string): void {
  target.dispatchEvent(
    new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }),
  );
  target.dispatchEvent(
    new KeyboardEvent("keyup", { key, bubbles: true, cancelable: true }),
  );
}

function openListbox(): HTMLElement | null {
  const listboxes = [
    ...document.querySelectorAll<HTMLElement>('[role="listbox"]'),
  ];
  return listboxes.at(-1) ?? null;
}

/** A select's control text: its current value. */
export function valueOf(select: HTMLElement): string {
  if (select instanceof HTMLSelectElement) {
    return tidy(select.selectedOptions[0]?.textContent ?? "");
  }
  return readableText(select);
}

/** Opens a select with the keyboard and returns its options. */
export async function openOptions(select: HTMLElement): Promise<HTMLElement[]> {
  if (select instanceof HTMLSelectElement) return [...select.options];
  select.focus();
  press(select, "Enter");
  await flushPromises();
  let options: HTMLElement[] = [];
  await eventually(() => {
    const listbox = openListbox();
    expect(
      listbox,
      "Enter on a select should open its list of options (role=listbox)",
    ).not.toBeNull();
    options = [
      ...(listbox as HTMLElement).querySelectorAll<HTMLElement>(
        '[role="option"]',
      ),
    ];
    expect(
      options.length,
      "the open select should list options (role=option)",
    ).toBeGreaterThan(0);
  });
  return options;
}

/** Closes an open select with Escape, as a keyboard user would. */
export async function closeOptions(select: HTMLElement): Promise<void> {
  if (select instanceof HTMLSelectElement) return;
  press(document.activeElement ?? document.body, "Escape");
  await flushPromises();
  await eventually(() => {
    expect(openListbox(), "Escape should close the select").toBeNull();
  });
  await settle();
}

/** The text of every option of a select, which is left closed. */
export async function optionTexts(select: HTMLElement): Promise<string[]> {
  const options = await openOptions(select);
  const texts = options.map((option) => tidy(option.textContent ?? ""));
  await closeOptions(select);
  return texts;
}

/** Chooses the option whose text matches, with the keyboard. */
export async function choose(
  select: HTMLElement,
  option: RegExp,
): Promise<void> {
  if (select instanceof HTMLSelectElement) {
    const match = [...select.options].find((candidate) =>
      option.test(tidy(candidate.textContent ?? "")),
    );
    expect(match, `the select should offer ${String(option)}`).toBeDefined();
    select.value = (match as HTMLOptionElement).value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    return;
  }
  const options = await openOptions(select);
  const match = options.find((candidate) =>
    option.test(tidy(candidate.textContent ?? "")),
  );
  expect(
    match,
    `the select should offer ${String(option)}; it offers ${JSON.stringify(
      options.map((candidate) => tidy(candidate.textContent ?? "")),
    )}`,
  ).toBeDefined();
  const target = match as HTMLElement;
  target.focus();
  press(target, "Enter");
  await flushPromises();
  await eventually(() => {
    expect(openListbox(), "choosing an option should close the select").toBe(
      null,
    );
  });
  await settle();
}

// --- Presets as the page writes them -----------------------------------------

/** `25 / 5 / 15` with any spacing, for a preset. */
export function durationsPattern(preset: Preset): RegExp {
  return new RegExp(
    `\\b${preset.focus_min}\\s*/\\s*${preset.short_break_min}\\s*/\\s*${preset.long_break_min}\\b`,
  );
}

/** `4 cycles` (en) or `4 ciclos` (es), singular too. */
export function cyclesPattern(cycles: number, locale: Locale = "en"): RegExp {
  return locale === "en"
    ? new RegExp(`\\b${cycles}\\s*cycles?\\b`, "i")
    : new RegExp(`\\b${cycles}\\s*ciclos?\\b`, "i");
}

/** Whether an option's text shows a preset's durations and cycles. */
export function showsPreset(
  text: string,
  preset: Preset,
  locale: Locale = "en",
): boolean {
  return (
    durationsPattern(preset).test(text) &&
    cyclesPattern(preset.cycles, locale).test(text)
  );
}

/** Reads `focus / short / long` and the cycles back from an option. */
export function parsePreset(text: string): Preset | null {
  const durations = /(\d+)\s*\/\s*(\d+)\s*\/\s*(\d+)/.exec(text);
  const cycles = /(\d+)\s*(?:cycles?|ciclos?)\b/i.exec(text);
  if (durations === null || cycles === null) return null;
  return {
    focus_min: Number(durations[1]),
    short_break_min: Number(durations[2]),
    long_break_min: Number(durations[3]),
    cycles: Number(cycles[1]),
  };
}

// --- The TimerRing component -------------------------------------------------

// import.meta.glob resolves from this file, in tests/acceptance/support/.
const ringModules = import.meta.glob<{ default: Component }>(
  "../../../src/components/TimerRing.vue",
);

/** src/components/TimerRing.vue (docs/ui-stack.md, "Custom components"). */
export async function loadTimerRing(): Promise<Component> {
  const load = ringModules["../../../src/components/TimerRing.vue"];
  expect(
    load,
    "src/components/TimerRing.vue should exist (docs/ui-stack.md, 'Custom components')",
  ).toBeDefined();
  return (await (load as () => Promise<{ default: Component }>)()).default;
}

/** The element the page's TimerRing renders, inside the main area. */
export function ringOf(shell: Shell, timerRing: Component): HTMLElement {
  const ring = shell.wrapper.findComponent(timerRing);
  expect(
    ring.exists(),
    "the Timer page should show the TimerRing component",
  ).toBe(true);
  const element: unknown = ring.element;
  expect(
    element instanceof HTMLElement || element instanceof SVGElement,
    "TimerRing should render one root element",
  ).toBe(true);
  const root = element as HTMLElement;
  expect(
    mainArea(shell).contains(root),
    "the ring is part of the Timer page, in the main area",
  ).toBe(true);
  return root;
}

/** `mm:ss` for a whole number of minutes: 25 → `25:00`, 120 → `120:00`. */
export function minutesAndSeconds(minutes: number): string {
  return `${String(minutes).padStart(2, "0")}:00`;
}
