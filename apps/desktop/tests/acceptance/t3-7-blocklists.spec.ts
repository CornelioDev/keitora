// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.7, "**Blocklists** page: list of lists; detail
// with Sites / Apps / Exceptions tabs; add-site form (VeeValidate + Zod, same
// rules as T-1.4); editing locked while in use by a strict session". Test
// depth: standard. Criteria from the task's brief (numbered as there) and the
// MVP mockups docs/assets/mockups/04-blocklists-*.png:
//
//  - AC-1 every blocklist with its name and "N sites · M apps" counted from
//    get_blocklist; selecting one shows its detail; an empty state
//      the_page_lists_every_blocklist_with_its_site_and_app_counts
//      selecting_a_blocklist_shows_its_detail
//      with_no_blocklists_the_page_says_so_and_offers_a_new_list
//  - AC-2 New list asks for a name and creates an empty list with a valid,
//    unique id, then selects it; rename and delete through the "…" menu,
//    delete only after a confirmation
//      new_list_creates_an_empty_list_with_a_valid_unique_id_and_selects_it
//      rename_from_the_menu_sends_the_list_with_only_its_name_changed
//      delete_from_the_menu_asks_first_then_deletes_the_list
//  - AC-3 tabs with counts; site rows with their kind and a remove button;
//    app rows with name and executable; exceptions with explanation, add
//    and remove; the breaks switch; each edit is one upsert of the whole
//    list, changed only as intended
//      the_sites_tab_shows_each_pattern_with_its_kind_and_removes_one
//      the_apps_tab_shows_each_app_with_its_executable_and_removes_one
//      the_exceptions_tab_explains_adds_and_removes_exceptions
//      the_breaks_switch_sends_the_list_with_block_during_breaks_flipped
//  - AC-4 the add-site form accepts the T-1.4 fixture's valid patterns,
//    rejects junk inline with nothing sent, and shows the service's
//    validation error if it still refuses
//      the_add_site_form_sends_valid_patterns_from_the_t1_4_fixture
//      the_add_site_form_rejects_junk_inline_and_sends_nothing
//      a_pattern_the_service_refuses_shows_its_error_and_leaves_the_list_unchanged
//  - AC-5 strict lock: every edit control unavailable, explained with the
//    estimated end, nothing sent, viewing still works; a running state with
//    `lock: null` counts, in any phase; editing returns when the session
//    ends; a `strict_session_locked` answer shows its translated error
//      in_a_strict_session_every_edit_control_is_unavailable_and_explained
//      a_running_state_without_a_lock_kind_locks_editing_during_a_break_too
//      editing_returns_when_the_strict_session_ends
//      a_strict_session_locked_answer_shows_a_translated_error
//  - AC-6 en/es, accessible names (remove buttons name their item), tabs
//    reachable by keyboard
//      the_page_reads_in_spanish_with_no_missing_translation
//      every_control_has_a_name_and_the_tabs_work_from_the_keyboard
//
// Not covered here: pointer-only behavior of menus, dialogs and tabs, which
// jsdom doesn't reproduce; it is checked in the running app. The "Add
// application" button and dialog are T-3.8.
//
// Decisions (QA): a list is selected by clicking its entry (any element
// whose text has its name and its counts); the "…" menu is the control with
// `aria-haspopup="menu"`; New list and Rename ask in a dialog with one text
// field; delete confirms in an alert dialog. A control is unavailable when
// it is absent, `disabled`, `aria-disabled="true"` or a read-only field.
// Target and exception order may change; nothing else may.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Blocklist_Serialize } from "@/services/bindings";

import { IDLE_STATE, eventually, tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell, mainArea, mountShell } from "./support/t3-3-shell";
import type { Shell } from "./support/t3-3-shell";
import {
  SOCIAL,
  WORK,
  controlsIn,
  controlsNamed,
  isDisabled,
  nameOf,
  readableText,
  serveService,
  settle,
  snapshotText,
  textAddedSince,
} from "./support/t3-4-timer";
import {
  STRICT_FOCUS,
  at,
  freezeClock,
  screenText,
  timeOfDay,
} from "./support/t3-5-session";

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

type Detail = Blocklist_Serialize;

/** Work: 3 sites (one of each kind) · 2 apps, one exception. */
const WORK_DETAIL: Detail = {
  ...WORK,
  targets: [
    { kind: "site", pattern: "youtube.com" },
    { kind: "site", pattern: "*.twitch.tv" },
    { kind: "site", pattern: "news.ycombinator.com/item" },
    { kind: "app", name: "Discord", ids: { windows_exe: "Discord.exe" } },
    { kind: "app", name: "Steam", ids: { windows_exe: "steam.exe" } },
  ],
  exceptions: ["kids.twitch.tv"],
  block_during_breaks: false,
};

/** Social: 4 sites · 1 app, no exceptions. */
const SOCIAL_DETAIL: Detail = {
  ...SOCIAL,
  targets: [
    ...["facebook.com", "*.instagram.com", "x.com", "tiktok.com"].map(
      (pattern) => ({ kind: "site" as const, pattern }),
    ),
    { kind: "app", name: "Telegram", ids: { windows_exe: "Telegram.exe" } },
  ],
  exceptions: [],
  block_during_breaks: true,
};

/** pattern_validation of T-1.4's shared fixture (keitora-core). */
const FIXTURE = JSON.parse(
  readFileSync(
    join(
      dirname(fileURLToPath(import.meta.url)),
      "../../../../crates/keitora-core/tests/acceptance/site_matcher.json",
    ),
    "utf8",
  ),
) as {
  pattern_validation: { valid: string[]; invalid: { pattern: string }[] };
};

const MINUTE = 60_000;

/**
 * Waits until `check` passes, polling in real time with the page settling
 * in between: it also works while only `Date` is faked.
 */
async function until(check: () => void): Promise<void> {
  await eventually(check);
  await settle();
}

/** A fake service that keeps the blocklists it is sent. */
function serveBlocklists(lists: Detail[] = [WORK_DETAIL, SOCIAL_DETAIL]) {
  const store = new Map(lists.map((list) => [list.id, copy(list)]));
  const service = { store, state: IDLE_STATE as unknown };
  serveService({ state: IDLE_STATE });
  tauri.on("getstate", () => service.state);
  tauri.on("listblocklists", () => ({
    items: [...store.values()].map(({ id, name, color }) => ({
      id,
      name,
      color,
    })),
    next_offset: null,
  }));
  tauri.on("getblocklist", (args) => {
    const found = store.get(String(args?.id));
    return found === undefined
      ? Promise.reject({ code: "not_found" })
      : copy(found);
  });
  tauri.on("upsertblocklist", (args) => {
    const list = copy(args?.blocklist as Detail);
    store.set(list.id, list);
    return null;
  });
  tauri.on("deleteblocklist", (args) => {
    store.delete(String(args?.id));
    return null;
  });
  tauri.on("getblockevents", () => ({ items: [], next_offset: null }));
  return service;
}

function copy<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

/** A blocklist with its targets and exceptions in a fixed order. */
function canon(list: unknown): Detail {
  const detail = copy(list as Detail);
  detail.targets.sort((a, b) =>
    JSON.stringify(a).localeCompare(JSON.stringify(b)),
  );
  detail.exceptions.sort();
  return detail;
}

/** The blocklists sent with upsert_blocklist, in order. */
function upserts(): unknown[] {
  return tauri.argsOf("upsertblocklist").map((args) => args?.blocklist);
}

/** Expects exactly one more upsert since `before`, equal to `expected`. */
async function expectOneUpsert(before: number, expected: Detail) {
  await until(() => {
    expect(upserts()).toHaveLength(before + 1);
  });
  expect(
    canon(upserts()[before]),
    "the whole list, changed as intended",
  ).toEqual(canon(expected));
}

const ESTIMATE = /\b(?:about|around|approx\w*|roughly|estimated)\b|~|≈/i;
/** An error shown as a code, a message key or an object, not as words. */
const RAW =
  /\[object|undefined|not_a_site_pattern|strict_session_locked|until_timer_ends|blocklist\.targets|\bblocklists?\.[a-z]/i;

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// --- Reading and using the page ---------------------------------------------

const CLICKABLE =
  'button, a[href], [role="button"], [role="option"], [role="radio"], [role="link"], [role="treeitem"], [tabindex]';

/** The entry of a list in the list of lists: its name and its counts. */
function listEntries(shell: Shell, name: string): HTMLElement[] {
  const matching = [
    ...mainArea(shell).querySelectorAll<HTMLElement>(CLICKABLE),
  ].filter((element) => {
    const text = readableText(element);
    return (
      !["tab", "tabpanel"].includes(element.getAttribute("role") ?? "") &&
      text.includes(name) &&
      /\b(sites?|sitios?)\b/i.test(text)
    );
  });
  // The innermost ones: not a list box or a scroll area around the entry.
  return matching.filter(
    (element) =>
      !matching.some((other) => other !== element && element.contains(other)),
  );
}

/** The text of the one entry of a list. */
function entryText(shell: Shell, name: string): string {
  const entries = listEntries(shell, name);
  expect(
    entries.length,
    `one entry for the list ${name}, with its counts`,
  ).toBe(1);
  return readableText(entries[0]);
}

function tabs(shell: Shell): HTMLElement[] {
  return [...mainArea(shell).querySelectorAll<HTMLElement>('[role="tab"]')];
}

function tabNamed(shell: Shell, name: RegExp): HTMLElement {
  const found = tabs(shell).filter((tab) => name.test(nameOf(tab)));
  expect(found.length, `one tab named ${String(name)}`).toBe(1);
  return found[0];
}

function press(target: Element, key: string): void {
  for (const type of ["keydown", "keyup"]) {
    target.dispatchEvent(
      new KeyboardEvent(type, { key, bubbles: true, cancelable: true }),
    );
  }
}

/** The tab panel shown now. */
function panel(shell: Shell): HTMLElement {
  const shown = [
    ...mainArea(shell).querySelectorAll<HTMLElement>('[role="tabpanel"]'),
  ].filter(
    (element) =>
      element.getAttribute("data-state") !== "inactive" &&
      !element.hidden &&
      readableText(element) !== "",
  );
  expect(shown.length, "one tab panel is shown").toBe(1);
  return shown[0];
}

/** Opens a tab with the keyboard and returns its panel. */
async function openTab(shell: Shell, name: RegExp): Promise<HTMLElement> {
  const tab = tabNamed(shell, name);
  tab.focus();
  press(tab, "Enter");
  await until(() => {
    expect(tabNamed(shell, name).getAttribute("aria-selected")).toBe("true");
  });
  return panel(shell);
}

/** Mounts the page and selects a list, waiting for its detail. */
async function openList(detail: Detail, locale: "en" | "es" = "en") {
  const shell = await mountShell({ path: "/blocklists", locale });
  await until(() => {
    expect(
      listEntries(shell, detail.name),
      `the list of lists has one entry for ${detail.name}, with its counts`,
    ).toHaveLength(1);
  });
  listEntries(shell, detail.name)[0].click();
  const sites = detail.targets.filter((t) => t.kind === "site").length;
  await until(() => {
    expect(tabs(shell).map(nameOf).join(" | ")).toMatch(
      new RegExp(`\\b(sites|sitios)\\W*${sites}\\b`, "i"),
    );
    expect(screenText(shell)).toContain(detail.name);
  });
  return shell;
}

/** The remove button of an item, named after it. */
function removeButtons(root: Element, item: string): HTMLElement[] {
  return controlsNamed(root, "button", /\b(remove|delete)\b/i).filter(
    (button) => nameOf(button).includes(item),
  );
}

function removeButton(root: Element, item: string): HTMLElement {
  const found = removeButtons(root, item);
  expect(found.length, `one remove button named after ${item}`).toBe(1);
  return found[0];
}

/** The row an item is in: the nearest box around its remove button. */
function rowOf(root: Element, item: string): string {
  const button = removeButton(root, item);
  const own = button.textContent ?? "";
  let row: HTMLElement | null = button.parentElement;
  while (
    row !== null &&
    !(row.textContent ?? "").replace(own, "").includes(item)
  ) {
    row = row.parentElement;
  }
  return readableText(row as HTMLElement);
}

/** The one text field in `root`. */
function textField(root: Element): HTMLInputElement {
  const fields = [...root.querySelectorAll<HTMLInputElement>("input")].filter(
    (input) =>
      !["hidden", "checkbox", "radio", "color"].includes(input.type) &&
      input.getAttribute("aria-hidden") !== "true",
  );
  expect(fields.length, "one text field").toBe(1);
  return fields[0];
}

async function typeInto(input: HTMLInputElement, value: string): Promise<void> {
  input.focus();
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
}

/** Types into the panel's field and presses its Add button. */
async function addIn(root: HTMLElement, value: string): Promise<void> {
  await typeInto(textField(root), value);
  const add = controlsNamed(root, "button", /\badd\b/i);
  expect(add.length, "one Add button").toBe(1);
  add[0].click();
  await settle();
}

/** The open dialogs (a portal puts them outside <main>). */
function dialogs(): HTMLElement[] {
  return [
    ...document.querySelectorAll<HTMLElement>(
      '[role="dialog"], [role="alertdialog"]',
    ),
  ].filter((dialog) => dialog.getAttribute("data-state") !== "closed");
}

/** Presses the one button of a dialog whose name matches. */
async function pressIn(dialog: HTMLElement, name: RegExp): Promise<void> {
  const found = controlsNamed(dialog, "button", name);
  expect(found.length, `one button named ${String(name)} in the dialog`).toBe(
    1,
  );
  found[0].click();
  await settle();
}

async function theDialog(): Promise<HTMLElement> {
  await until(() => {
    expect(dialogs()).toHaveLength(1);
  });
  return dialogs()[0];
}

/** Opens the detail's "…" menu with the keyboard; returns its items. */
async function openMenu(shell: Shell): Promise<HTMLElement[]> {
  const triggers = [
    ...mainArea(shell).querySelectorAll<HTMLElement>('[aria-haspopup="menu"]'),
  ];
  expect(triggers.length, "one '…' menu in the detail").toBe(1);
  triggers[0].focus();
  press(triggers[0], "Enter");
  let items: HTMLElement[] = [];
  await until(() => {
    items = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')];
    expect(items.length).toBeGreaterThan(0);
  });
  return items;
}

async function chooseInMenu(shell: Shell, name: RegExp): Promise<void> {
  const item = (await openMenu(shell)).find((it) => name.test(nameOf(it)));
  expect(item, `the menu has ${String(name)}`).toBeDefined();
  (item as HTMLElement).click();
  await settle();
}

function newListButton(shell: Shell): HTMLElement {
  const found = controlsNamed(mainArea(shell), "button", /\bnew list\b/i);
  expect(found.length, "one New list button").toBe(1);
  return found[0];
}

function breaksSwitch(shell: Shell): HTMLElement {
  const found = controlsIn(mainArea(shell)).filter(
    (element) =>
      element.getAttribute("role") === "switch" &&
      /\bbreaks?\b|\bdescansos?\b/i.test(nameOf(element)),
  );
  expect(found.length, "one 'Keep blocking during breaks' switch").toBe(1);
  return found[0];
}

/** Whether a control can't be used. */
function unavailable(element: HTMLElement): boolean {
  return (
    isDisabled(element) ||
    element.hasAttribute("data-disabled") ||
    (element instanceof HTMLInputElement && element.readOnly)
  );
}

// --- AC-1 --------------------------------------------------------------------

describe("the list of lists (T-3.7, AC-1)", () => {
  it("the_page_lists_every_blocklist_with_its_site_and_app_counts", async () => {
    serveBlocklists();
    const shell = await mountShell({ path: "/blocklists" });

    await until(() => {
      expect(entryText(shell, "Work")).toMatch(/\b3 sites\W+2 apps\b/i);
      expect(entryText(shell, "Social")).toMatch(/\b4 sites\W+1 apps?\b/i);
    });
    expect(tauri.argsOf("getblocklist").map((a) => a?.id)).toEqual(
      expect.arrayContaining(["work", "social"]),
    );
  });

  it("selecting_a_blocklist_shows_its_detail", async () => {
    serveBlocklists();
    const shell = await openList(SOCIAL_DETAIL);

    expect(tabs(shell).map(nameOf).join(" | ")).toMatch(/\bapps\W*1\b/i);
    for (const pattern of ["facebook.com", "*.instagram.com", "tiktok.com"]) {
      expect(readableText(panel(shell))).toContain(pattern);
    }
    expect(readableText(panel(shell))).not.toContain("youtube.com");
  });

  it("with_no_blocklists_the_page_says_so_and_offers_a_new_list", async () => {
    serveBlocklists([]);
    const shell = await mountShell({ path: "/blocklists" });

    await until(() => {
      expect(tauri.count("listblocklists")).toBeGreaterThan(0);
      expect(screenText(shell)).toMatch(/\b(no|any|none|empty|yet)\b/i);
    });
    expect(tabs(shell)).toEqual([]);
    expect(unavailable(newListButton(shell))).toBe(false);
  });
});

// --- AC-2 --------------------------------------------------------------------

describe("creating, renaming and deleting lists (T-3.7, AC-2)", () => {
  it("new_list_creates_an_empty_list_with_a_valid_unique_id_and_selects_it", async () => {
    serveBlocklists();
    const shell = await openList(WORK_DETAIL);
    newListButton(shell).click();
    const dialog = await theDialog();
    const create = /\b(create|save|add|ok)\b/i;

    await pressIn(dialog, create);
    expect(upserts(), "no list without a name").toHaveLength(0);

    await typeInto(textField(dialog), "Reading");
    await pressIn(dialog, create);
    await until(() => {
      expect(upserts()).toHaveLength(1);
    });
    const sent = upserts()[0] as Detail;
    expect(sent.id).toMatch(/^[A-Za-z0-9-]{1,64}$/);
    expect(["work", "social"]).not.toContain(sent.id);
    expect(sent.color).toMatch(/^#[0-9a-fA-F]{6}$/);
    expect(sent).toEqual({
      id: sent.id,
      name: "Reading",
      color: sent.color,
      targets: [],
      exceptions: [],
      block_during_breaks: false,
    });
    await until(() => {
      expect(tabs(shell).map(nameOf).join(" | ")).toMatch(/\bsites\W*0\b/i);
      expect(screenText(shell)).toContain("Reading");
    });
  });

  it("rename_from_the_menu_sends_the_list_with_only_its_name_changed", async () => {
    serveBlocklists();
    const shell = await openList(WORK_DETAIL);

    await chooseInMenu(shell, /\brename\b/i);
    const dialog = await theDialog();
    await typeInto(textField(dialog), "Deep work");
    await pressIn(dialog, /\b(save|rename|ok)\b/i);

    await expectOneUpsert(0, { ...WORK_DETAIL, name: "Deep work" });
    await until(() => {
      expect(listEntries(shell, "Deep work")).toHaveLength(1);
    });
  });

  it("delete_from_the_menu_asks_first_then_deletes_the_list", async () => {
    const service = serveBlocklists();
    const shell = await openList(WORK_DETAIL);

    await chooseInMenu(shell, /\bdelete\b/i);
    const dialog = await theDialog();
    expect(dialog.getAttribute("role")).toBe("alertdialog");
    expect(tauri.count("deleteblocklist"), "nothing before confirming").toBe(0);

    await pressIn(dialog, /\bdelete\b/i);

    await until(() => {
      expect(tauri.argsOf("deleteblocklist")).toEqual([{ id: "work" }]);
      expect(listEntries(shell, "Work")).toEqual([]);
    });
    expect([...service.store.keys()]).toEqual(["social"]);
    expect(upserts()).toHaveLength(0);
  });
});

// --- AC-3 --------------------------------------------------------------------

describe("the detail's tabs (T-3.7, AC-3)", () => {
  it("the_sites_tab_shows_each_pattern_with_its_kind_and_removes_one", async () => {
    serveBlocklists();
    const shell = await openList(WORK_DETAIL);
    const names = tabs(shell).map(nameOf).join(" | ");
    expect(names).toMatch(/\bsites\W*3\b/i);
    expect(names).toMatch(/\bapps\W*2\b/i);
    expect(names).toMatch(/\bexceptions\W*1\b/i);

    const sites = await openTab(shell, /\bsites\b/i);
    const kinds = /\b(domain|subdomains|path)\b/gi;
    for (const [pattern, kind] of [
      ["youtube.com", "domain"],
      ["*.twitch.tv", "subdomains"],
      ["news.ycombinator.com/item", "path"],
    ] as const) {
      const found = (rowOf(sites, pattern).match(kinds) ?? []).map((k) =>
        k.toLowerCase(),
      );
      expect(found, `${pattern} is shown as ${kind}`).toEqual([kind]);
    }

    removeButton(sites, "*.twitch.tv").click();
    await expectOneUpsert(0, {
      ...WORK_DETAIL,
      targets: WORK_DETAIL.targets.filter(
        (t) => !(t.kind === "site" && t.pattern === "*.twitch.tv"),
      ),
    });
  });

  it("the_apps_tab_shows_each_app_with_its_executable_and_removes_one", async () => {
    serveBlocklists();
    const shell = await openList(WORK_DETAIL);
    const apps = await openTab(shell, /\bapps\b/i);

    expect(rowOf(apps, "Discord")).toContain("Discord.exe");
    expect(rowOf(apps, "Steam")).toContain("steam.exe");

    removeButton(apps, "Discord").click();
    await expectOneUpsert(0, {
      ...WORK_DETAIL,
      targets: WORK_DETAIL.targets.filter(
        (t) => !(t.kind === "app" && t.name === "Discord"),
      ),
    });
  });

  it("the_exceptions_tab_explains_adds_and_removes_exceptions", async () => {
    serveBlocklists();
    const shell = await openList(WORK_DETAIL);
    let exceptions = await openTab(shell, /\bexceptions\b/i);
    expect(readableText(exceptions)).toMatch(/\ballowed\b/i);
    expect(readableText(exceptions)).toContain("kids.twitch.tv");

    await addIn(exceptions, "reddit com");
    await until(() => {
      expect(textField(exceptions).getAttribute("aria-invalid")).toBe("true");
    });
    expect(upserts(), "an invalid exception is not sent").toHaveLength(0);

    await addIn(exceptions, "music.youtube.com");
    const added = {
      ...WORK_DETAIL,
      exceptions: ["kids.twitch.tv", "music.youtube.com"],
    };
    await expectOneUpsert(0, added);
    await until(() => {
      exceptions = panel(shell);
      expect(removeButtons(exceptions, "music.youtube.com")).toHaveLength(1);
    });

    removeButton(exceptions, "kids.twitch.tv").click();
    await expectOneUpsert(1, { ...added, exceptions: ["music.youtube.com"] });
  });

  it("the_breaks_switch_sends_the_list_with_block_during_breaks_flipped", async () => {
    serveBlocklists();
    const shell = await openList(WORK_DETAIL);

    breaksSwitch(shell).click();

    await expectOneUpsert(0, { ...WORK_DETAIL, block_during_breaks: true });
  });
});

// --- AC-4 --------------------------------------------------------------------

describe("the add-site form (T-3.7, AC-4)", () => {
  const valid = [
    "old.reddit.com/r/rust",
    "*.bücher.de",
    "Reddit.COM",
    "127.0.0.1",
    "[::1]",
  ];
  const junk = [
    "",
    "  ",
    "reddit com",
    "https://",
    `${"a".repeat(509)}.com`, // 513 bytes, over MAX_PATTERN_LEN
    "youtube.com", // already in the list
  ];

  it("the_add_site_form_sends_valid_patterns_from_the_t1_4_fixture", async () => {
    for (const pattern of valid) {
      expect(FIXTURE.pattern_validation.valid).toContain(pattern);
    }
    const service = serveBlocklists();
    const shell = await openList(WORK_DETAIL);

    for (const [index, pattern] of valid.entries()) {
      const before = service.store.get("work") as Detail;
      await addIn(panel(shell), pattern);
      await expectOneUpsert(index, {
        ...before,
        targets: [...before.targets, { kind: "site", pattern }],
      });
      // The page reads the list again before the next one is added.
      await until(() => {
        expect(tabs(shell).map(nameOf).join(" | ")).toMatch(
          new RegExp(`\\bsites\\W*${4 + index}\\b`, "i"),
        );
      });
    }
  });

  it("the_add_site_form_rejects_junk_inline_and_sends_nothing", async () => {
    const invalid = FIXTURE.pattern_validation.invalid.map((c) => c.pattern);
    for (const pattern of ["", "  ", "reddit com"]) {
      expect(invalid).toContain(pattern);
    }
    serveBlocklists();
    const shell = await openList(WORK_DETAIL);

    for (const pattern of junk) {
      await addIn(panel(shell), pattern);
      await until(() => {
        const field = textField(panel(shell));
        expect(field.getAttribute("aria-invalid"), `"${pattern}"`).toBe("true");
        const message = (field.getAttribute("aria-describedby") ?? "")
          .split(/\s+/)
          .map((id) => document.getElementById(id))
          .filter((el): el is HTMLElement => el !== null)
          .map((el) => readableText(el))
          .join(" ");
        expect(message, `an inline error for "${pattern}"`).not.toBe("");
        expect(screenText(shell)).toContain(message);
        expect(message).not.toMatch(/invalid input|too (big|small)|expected/i);
      });
      expect(upserts(), `"${pattern}" is not sent`).toHaveLength(0);
    }
  });

  it("a_pattern_the_service_refuses_shows_its_error_and_leaves_the_list_unchanged", async () => {
    const service = serveBlocklists();
    tauri.on("upsertblocklist", () =>
      Promise.reject({
        code: "validation",
        field: "blocklist.targets[5].pattern",
        kind: "not_a_site_pattern",
      }),
    );
    const shell = await openList(WORK_DETAIL);
    const before = snapshotText();

    await addIn(panel(shell), "example.org");

    await until(() => {
      expect(upserts()).toHaveLength(1);
      const message = textAddedSince(before);
      expect(message).not.toBe("");
      expect(message).not.toMatch(RAW);
    });
    await settle();
    expect(removeButtons(panel(shell), "example.org")).toEqual([]);
    expect(tabs(shell).map(nameOf).join(" | ")).toMatch(/\bsites\W*3\b/i);
    expect(service.store.get("work")).toEqual(WORK_DETAIL);
  });
});

// --- AC-5 --------------------------------------------------------------------

/** Every edit control in view, and the menu's items; all must be unusable. */
async function expectNoEditing(shell: Shell): Promise<void> {
  const main = mainArea(shell);
  const controls = [
    ...controlsNamed(main, "button", /\b(new list|remove|delete|add)\b/i),
    ...controlsIn(main).filter((el) => el.getAttribute("role") === "switch"),
    ...[...main.querySelectorAll<HTMLInputElement>("input")].filter(
      (input) => !["hidden", "checkbox"].includes(input.type),
    ),
  ];
  for (const control of controls) {
    expect(unavailable(control), `${nameOf(control)} is unavailable`).toBe(
      true,
    );
    if (control instanceof HTMLInputElement) {
      await typeInto(control, "blocked.example");
    }
    control.click();
  }
  const trigger = main.querySelector<HTMLElement>('[aria-haspopup="menu"]');
  if (trigger !== null && !unavailable(trigger)) {
    for (const item of await openMenu(shell)) {
      if (/\b(rename|delete)\b/i.test(nameOf(item))) {
        expect(unavailable(item), `${nameOf(item)} is unavailable`).toBe(true);
        item.click();
      }
    }
    press(document.activeElement ?? document.body, "Escape");
  }
  await settle();
  expect(dialogs(), "no dialog to create, rename or delete").toEqual([]);
  expect(tauri.count("upsertblocklist"), "no upsert_blocklist").toBe(0);
  expect(tauri.count("deleteblocklist"), "no delete_blocklist").toBe(0);
}

describe("the strict lock (T-3.7, AC-5)", () => {
  it("in_a_strict_session_every_edit_control_is_unavailable_and_explained", async () => {
    freezeClock();
    const service = serveBlocklists();
    service.state = STRICT_FOCUS;
    const shell = await openList(SOCIAL_DETAIL);
    await until(() => {
      const text = screenText(shell);
      expect(text).toMatch(/\bstrict\b/i);
      // 12:00 plus the session's 90 minutes, as an estimate.
      expect(text).toContain(timeOfDay(at(90)));
      expect(text).toMatch(ESTIMATE);
    });

    expect(readableText(panel(shell)), "viewing still works").toContain(
      "facebook.com",
    );
    await expectNoEditing(shell);
    listEntries(shell, "Work")[0].click();
    await until(() => {
      expect(tabs(shell).map(nameOf).join(" | ")).toMatch(
        /\bexceptions\W*1\b/i,
      );
    });
    for (const tab of [/\bsites\b/i, /\bapps\b/i, /\bexceptions\b/i]) {
      const shown = await openTab(shell, tab);
      expect(readableText(shown)).not.toBe("");
      await expectNoEditing(shell);
    }
    expect(readableText(panel(shell))).toContain("kids.twitch.tv");
  });

  it("a_running_state_without_a_lock_kind_locks_editing_during_a_break_too", async () => {
    const service = serveBlocklists();
    service.state = {
      ...STRICT_FOCUS,
      phase: "short_break",
      remaining_ms: 5 * MINUTE,
      session_remaining_ms: 75 * MINUTE,
      lock: null,
    };
    const shell = await openList(WORK_DETAIL);
    await until(() => {
      expect(screenText(shell)).toMatch(/\bstrict\b/i);
    });

    await expectNoEditing(shell);
  });

  it("editing_returns_when_the_strict_session_ends", async () => {
    const service = serveBlocklists();
    service.state = STRICT_FOCUS;
    const shell = await openList(WORK_DETAIL);
    await until(() => {
      expect(unavailable(breaksSwitch(shell))).toBe(true);
    });

    service.state = IDLE_STATE;
    tauri.emit({ type: "state_changed", state: IDLE_STATE });
    tauri.emit({ type: "session_ended" });
    await until(() => {
      expect(unavailable(breaksSwitch(shell))).toBe(false);
      expect(unavailable(newListButton(shell))).toBe(false);
    });

    await addIn(panel(shell), "reddit.com");
    await expectOneUpsert(0, {
      ...WORK_DETAIL,
      targets: [
        ...WORK_DETAIL.targets,
        { kind: "site", pattern: "reddit.com" },
      ],
    });
  });

  it("a_strict_session_locked_answer_shows_a_translated_error", async () => {
    const service = serveBlocklists();
    tauri.on("upsertblocklist", () =>
      Promise.reject({
        code: "strict_session_locked",
        reason: "until_timer_ends",
      }),
    );
    const shell = await openList(WORK_DETAIL);
    const before = snapshotText();

    breaksSwitch(shell).click();

    await until(() => {
      expect(upserts()).toHaveLength(1);
      const message = textAddedSince(before);
      expect(message).not.toBe("");
      expect(message).not.toMatch(RAW);
    });
    expect(service.store.get("work")).toEqual(WORK_DETAIL);
  });
});

// --- AC-6 --------------------------------------------------------------------

describe("language and accessibility (T-3.7, AC-6)", () => {
  it("the_page_reads_in_spanish_with_no_missing_translation", async () => {
    const warn = vi.spyOn(console, "warn");
    serveBlocklists();
    const shell = await openList(WORK_DETAIL, "es");

    await until(() => {
      const text = screenText(shell);
      expect(text).toMatch(/\blistas de bloqueo\b/i);
      expect(entryText(shell, "Work")).toMatch(/\b3 sitios\W+2 apps\b/i);
      const names = tabs(shell).map(nameOf).join(" | ");
      expect(names).toMatch(/\bsitios\W*3\b/i);
      expect(names).toMatch(/\bapps\W*2\b/i);
      expect(names).toMatch(/\bexcepciones\W*1\b/i);
      expect(text).toMatch(/\bdominio\b/i);
      expect(text).toMatch(/\bsubdominios\b/i);
      expect(text).toMatch(/\bdescansos\b/i);
      expect(text, "no English").not.toMatch(
        /\b(sites|domain|subdomains|exceptions|breaks|new list|remove)\b/i,
      );
    });
    expect(
      controlsNamed(mainArea(shell), "button", /\bnueva lista\b/i),
    ).toHaveLength(1);
    expect(removeButtons(panel(shell), "youtube.com")).toEqual([]);
    expect(
      controlsNamed(panel(shell), "button", /youtube\.com/).length,
      "the remove button is named in Spanish, after its item",
    ).toBe(1);
    const missing = warn.mock.calls.filter((call) =>
      /not found|fall\s*back/i.test(call.map(String).join(" ")),
    );
    expect(missing, "no missing translation").toEqual([]);
  });

  it("every_control_has_a_name_and_the_tabs_work_from_the_keyboard", async () => {
    serveBlocklists();
    const shell = await openList(WORK_DETAIL);

    for (const tab of [/\bsites\b/i, /\bapps\b/i, /\bexceptions\b/i]) {
      await openTab(shell, tab);
      for (const control of controlsIn(mainArea(shell))) {
        expect(nameOf(control), control.outerHTML.slice(0, 120)).not.toBe("");
      }
    }
    const sites = await openTab(shell, /\bsites\b/i);
    for (const pattern of ["youtube.com", "*.twitch.tv"]) {
      removeButton(sites, pattern);
    }

    const selected = tabNamed(shell, /\bsites\b/i);
    expect(selected.tabIndex, "the selected tab is in the tab order").toBe(0);
    selected.focus();
    press(selected, "ArrowRight");
    await until(() => {
      expect(document.activeElement).toBe(tabNamed(shell, /\bapps\b/i));
    });
    press(document.activeElement as Element, "Enter");
    await until(() => {
      expect(readableText(panel(shell))).toContain("Discord.exe");
    });
  });
});
