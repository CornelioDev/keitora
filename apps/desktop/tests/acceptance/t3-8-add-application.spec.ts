// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.8, the **Add application** dialog of the
// Blocklists page: a `Command` search over T-2.8's `list_installed_apps`,
// plus "Browse for .exe…" (`pick_executable`, whose binding and permissions
// are in t3-8-pick-executable.spec.ts). Test depth: standard. Criteria from
// the task's brief (numbered as there) and the mockup
// docs/assets/mockups/05-add-application.png:
//
//  - AC-1 the Apps tab has an "Add application" button that opens the
//    dialog; unavailable while a strict session is active
//      the_apps_tab_add_application_button_opens_the_dialog
//      in_a_strict_session_add_application_is_unavailable
//  - AC-2 every page of list_installed_apps (following next_offset, a bounded
//    number of pages), in "Running" and "Installed" groups, each row with a
//    letter avatar, name and executable; names are text, never HTML; search
//    by name or executable ignoring case; loading, error with retry and
//    no-results states
//      the_dialog_lists_every_page_in_running_and_installed_groups
//      the_dialog_stops_after_a_bounded_number_of_pages
//      the_search_filters_by_name_or_executable_ignoring_case
//      the_dialog_shows_loading_then_a_translated_error_with_retry
//  - AC-3 an app already in the list (same path ignoring case, or same
//    executable ignoring case when the existing target has no path) is
//    ticked, not selectable, "Already in the list"; an item without a path
//    is never added by its file name alone (known risk)
//      apps_already_in_the_list_are_ticked_and_not_selectable
//      an_app_without_a_path_is_never_added_by_file_name_alone
//  - AC-4 several ticked apps, "Add N" unavailable with none; one
//    upsert_blocklist with the whole list plus one target per ticked row;
//    closes and shows them on success; on failure a translated error, the
//    dialog stays open with its selection; one save in flight; Cancel and
//    Escape send nothing
//      add_n_sends_one_upsert_with_every_ticked_app_and_closes
//      a_failed_save_keeps_the_dialog_open_with_its_selection
//      only_one_save_is_in_flight
//      cancel_and_escape_send_nothing
//  - AC-5 Browse: null changes nothing; a chosen path becomes a ticked row
//    added with the others; a path that isn't a local drive path to an
//    `.exe`, or is over MAX_APP_ID_LEN, shows a translated error and adds
//    nothing; a path already in the list shows "Already in the list"
//      browsing_cancelled_changes_nothing
//      a_browsed_exe_is_a_ticked_row_added_with_the_others
//      a_browsed_path_that_is_not_a_local_exe_or_too_long_is_refused
//      a_browsed_path_already_in_the_list_is_shown_as_such
//  - AC-6 en/es through vue-i18n; every control reachable with a name
//      the_dialog_reads_in_spanish_with_no_missing_translation
//      every_control_of_the_dialog_has_a_name_and_takes_focus
//
// Decisions (QA): an app's "checkbox" is the control in its row with role
// `checkbox` (or a native one) named after the app; if the rows have none,
// the row's `option` (a multi-select listbox) stands for it. Ticked means
// `aria-checked`, `checked`, `data-state="checked"` or `aria-selected`. The
// primary button is the dialog's one button whose name starts with "Add"
// ("Agregar"). A control is unavailable when `disabled`, `aria-disabled`
// or `data-disabled`. Targets may be sent in any order. The page bound is
// at most 100 requests (100 per page is the protocol's MAX_PAGE_LIMIT).
// Pointer-only and visual details (avatar colors, scrolling) are checked in
// the running app.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type {
  Blocklist_Serialize,
  InstalledApp_Serialize,
} from "@/services/bindings";

import { IDLE_STATE, eventually, tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell, mainArea, mountShell } from "./support/t3-3-shell";
import type { Shell } from "./support/t3-3-shell";
import {
  WORK,
  controlsIn,
  controlsNamed,
  isDisabled,
  nameOf,
  readableText,
  serveService,
  settle,
  tidy,
} from "./support/t3-4-timer";
import { STRICT_FOCUS, screenText } from "./support/t3-5-session";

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
type App = InstalledApp_Serialize;

/** Work: one site and three apps, two of them without a path. */
const WORK_DETAIL: Detail = {
  ...WORK,
  targets: [
    { kind: "site", pattern: "youtube.com" },
    { kind: "app", name: "Discord", ids: { windows_exe: "Discord.exe" } },
    { kind: "app", name: "Steam", ids: { windows_exe: "steam.exe" } },
    {
      kind: "app",
      name: "Jot",
      ids: { windows_exe: "jot.exe", windows_path: "C:\\Tools\\Jot\\jot.exe" },
    },
  ],
  exceptions: [],
  block_during_breaks: false,
};

function app(name: string, path: string | null, running = false): App {
  const exe =
    path === null ? `${name.toLowerCase()}.exe` : path.split("\\").pop();
  return { name, windows_exe: exe ?? null, path, running };
}

const TELEGRAM = app(
  "Telegram Desktop",
  "C:\\Users\\ana\\AppData\\Roaming\\Telegram Desktop\\Telegram.exe",
  true,
);
const ROBLOX = app(
  "Roblox",
  "C:\\Users\\ana\\AppData\\Local\\Roblox\\Versions\\v1\\RobloxPlayerBeta.exe",
);
const RIOT = app(
  "Riot Client",
  "C:\\Riot Games\\Riot Client\\RiotClientServices.exe",
);
/** Discord.exe is in Work by file name, with no path there. */
const DISCORD = app(
  "Discord",
  "C:\\Users\\ana\\AppData\\Local\\Discord\\app-1.0\\discord.exe",
  true,
);
/** Jot is in Work by this path, in another case. */
const JOT = app("Jot", "c:\\tools\\JOT\\Jot.exe");
/** Same file name as Work's Jot, another path: not in the list. */
const POCKET = app("Pocket Notebook", "D:\\Portable\\jot.exe");
/** No path: never added by its file name alone. */
const LEGACY = app("Legacy Tool", null);
/** A Start Menu shortcut's name is user-controlled text. */
const PAINT = app('Paint <img src="x">', "C:\\Tools\\Paint\\paint.exe");

/** What the service lists, in its order: running first, then by name. */
const INSTALLED: App[] = [
  app(
    "Battle.net",
    "C:\\Program Files (x86)\\Battle.net\\Battle.net.exe",
    true,
  ),
  DISCORD,
  TELEGRAM,
  JOT,
  LEGACY,
  app(
    "Minecraft Launcher",
    "C:\\XboxGames\\Minecraft Launcher\\Content\\MinecraftLauncher.exe",
  ),
  PAINT,
  POCKET,
  RIOT,
  ROBLOX,
];

/** The target a listed app becomes: its name, file name and path. */
function appTarget(item: App): Detail["targets"][number] {
  expect(item.windows_exe, "a test app has a file name").not.toBeNull();
  expect(item.path, "a test app has a path").not.toBeNull();
  return {
    kind: "app",
    name: item.name,
    ids: {
      windows_exe: item.windows_exe as string,
      windows_path: item.path as string,
    },
  };
}

const RAW =
  /\[object|undefined|_[a-z]+_|service_unavailable|too_long|not_a_drive_path|\b[a-z]+\.[a-z]+\.[a-z]+\b/;

function copy<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

/**
 * A fake service that keeps the blocklists it is sent and lists `apps`
 * three at a time, whatever limit is asked for, so that every page must be
 * followed. Browse answers `null` until a test says otherwise.
 */
function serveApps(apps: App[] = INSTALLED) {
  const store = new Map([[WORK_DETAIL.id, copy(WORK_DETAIL)]]);
  const service = { store, state: IDLE_STATE as unknown };
  serveService({ state: IDLE_STATE, blocklists: [WORK] });
  tauri.on("getstate", () => service.state);
  tauri.on("listblocklists", () => ({
    items: [...store.values()].map(({ id, name, color }) => ({
      id,
      name,
      color,
    })),
    next_offset: null,
  }));
  tauri.on("getblocklist", (args) => copy(store.get(String(args?.id))));
  tauri.on("upsertblocklist", (args) => {
    const list = copy(args?.blocklist as Detail);
    store.set(list.id, list);
    return null;
  });
  tauri.on("getblockevents", () => ({ items: [], next_offset: null }));
  tauri.on("listinstalledapps", (args) => {
    const { offset, limit } = args?.page as { offset: number; limit: number };
    const end = Math.min(offset + Math.min(limit, 3), apps.length);
    return {
      items: apps.slice(offset, end),
      next_offset: end < apps.length ? end : null,
    };
  });
  tauri.on("pickexecutable", () => null);
  return service;
}

function upserts(): Detail[] {
  return tauri
    .argsOf("upsertblocklist")
    .map((args) => copy(args?.blocklist as Detail));
}

/** A blocklist with its targets in a fixed order. */
function canon(list: Detail): Detail {
  const detail = copy(list);
  const key = (target: Detail["targets"][number]): string =>
    target.kind === "site"
      ? `site ${target.pattern}`
      : `app ${target.name} ${target.ids.windows_path ?? ""}`;
  detail.targets.sort((a, b) => key(a).localeCompare(key(b)));
  return detail;
}

async function until(check: () => void): Promise<void> {
  await eventually(check);
  await settle();
}

function press(target: Element, key: string): void {
  for (const type of ["keydown", "keyup"]) {
    target.dispatchEvent(
      new KeyboardEvent(type, { key, bubbles: true, cancelable: true }),
    );
  }
}

function unavailable(element: HTMLElement): boolean {
  return isDisabled(element) || element.hasAttribute("data-disabled");
}

// --- The page ----------------------------------------------------------------

/** The Work list's Apps tab panel, with the page mounted. */
async function openApps(
  locale: "en" | "es" = "en",
): Promise<{ shell: Shell; apps: HTMLElement }> {
  const shell = await mountShell({ path: "/blocklists", locale });
  await until(() => {
    expect(screenText(shell)).toContain("Work");
    expect(mainArea(shell).querySelectorAll('[role="tab"]').length).toBe(3);
  });
  const tab = [
    ...mainArea(shell).querySelectorAll<HTMLElement>('[role="tab"]'),
  ].find((element) => /\bapps\b/i.test(nameOf(element)));
  expect(tab, "an Apps tab").toBeDefined();
  (tab as HTMLElement).focus();
  press(tab as HTMLElement, "Enter");
  let apps: HTMLElement | undefined;
  await until(() => {
    apps = [
      ...mainArea(shell).querySelectorAll<HTMLElement>('[role="tabpanel"]'),
    ].find(
      (panel) =>
        panel.getAttribute("data-state") !== "inactive" &&
        readableText(panel).includes("Discord"),
    );
    expect(apps, "the Apps tab is shown").toBeDefined();
  });
  return { shell, apps: apps as HTMLElement };
}

function addApplicationButton(
  apps: HTMLElement,
  locale: "en" | "es" = "en",
): HTMLElement {
  const name =
    locale === "en" ? /\badd application\b/i : /\bagregar aplicaci[oó]n\b/i;
  const found = controlsNamed(apps, "button", name);
  expect(found.length, `one button named ${String(name)}`).toBe(1);
  return found[0];
}

function dialogs(): HTMLElement[] {
  return [
    ...document.querySelectorAll<HTMLElement>(
      '[role="dialog"], [role="alertdialog"]',
    ),
  ].filter((dialog) => dialog.getAttribute("data-state") !== "closed");
}

async function theDialog(): Promise<HTMLElement> {
  await until(() => {
    expect(dialogs()).toHaveLength(1);
  });
  return dialogs()[0];
}

/** Opens the dialog and waits for the service's apps. */
async function openDialog(
  apps: HTMLElement,
  locale: "en" | "es" = "en",
): Promise<HTMLElement> {
  addApplicationButton(apps, locale).click();
  await settle();
  const dialog = await theDialog();
  await until(() => {
    expect(readableText(dialog)).toContain(ROBLOX.name);
  });
  return dialog;
}

// --- The dialog ----------------------------------------------------------------

function toggles(root: HTMLElement): HTMLElement[] {
  const controls = controlsIn(root);
  const boxes = controls.filter(
    (el) =>
      el.getAttribute("role") === "checkbox" ||
      (el instanceof HTMLInputElement && el.type === "checkbox"),
  );
  return boxes.length > 0
    ? boxes
    : controls.filter((el) => el.getAttribute("role") === "option");
}

function togglesNamed(dialog: HTMLElement, name: string): HTMLElement[] {
  return toggles(dialog).filter((toggle) => nameOf(toggle).includes(name));
}

/** The checkbox of the app named `name`. */
function toggleOf(dialog: HTMLElement, name: string): HTMLElement {
  const found = togglesNamed(dialog, name);
  expect(found.length, `one checkbox named after ${name}`).toBe(1);
  return found[0];
}

function isTicked(toggle: HTMLElement): boolean {
  return (
    toggle.getAttribute("aria-checked") === "true" ||
    toggle.getAttribute("data-state") === "checked" ||
    toggle.getAttribute("aria-selected") === "true" ||
    (toggle instanceof HTMLInputElement && toggle.checked)
  );
}

/** The ticked rows that can still be unticked: those to add. */
function chosen(dialog: HTMLElement): HTMLElement[] {
  return toggles(dialog).filter((t) => isTicked(t) && !unavailable(t));
}

/** The row of an app: the nearest box around its checkbox with its .exe. */
function rowOf(dialog: HTMLElement, name: string, exe: string): HTMLElement {
  let row: HTMLElement | null = toggleOf(dialog, name);
  while (row !== null && !(row.textContent ?? "").includes(exe)) {
    row = row.parentElement;
  }
  expect(row, `the row of ${name} shows ${exe}`).not.toBeNull();
  return row as HTMLElement;
}

async function tick(dialog: HTMLElement, name: string): Promise<void> {
  toggleOf(dialog, name).click();
  await until(() => {
    expect(isTicked(toggleOf(dialog, name)), `${name} is ticked`).toBe(true);
  });
}

function addButton(
  dialog: HTMLElement,
  locale: "en" | "es" = "en",
): HTMLElement {
  const found = controlsNamed(
    dialog,
    "button",
    locale === "en" ? /^add\b/i : /^agregar\b/i,
  ).filter((button) => !/applica|aplicaci/i.test(nameOf(button)));
  expect(found.length, "one Add N button").toBe(1);
  return found[0];
}

function button(dialog: HTMLElement, name: RegExp): HTMLElement {
  const found = controlsNamed(dialog, "button", name);
  expect(found.length, `one button named ${String(name)}`).toBe(1);
  return found[0];
}

function searchField(dialog: HTMLElement): HTMLInputElement {
  const fields = controlsIn(dialog).filter(
    (el): el is HTMLInputElement =>
      el instanceof HTMLInputElement &&
      !["checkbox", "hidden", "radio"].includes(el.type),
  );
  expect(fields.length, "one search field").toBe(1);
  return fields[0];
}

async function search(dialog: HTMLElement, text: string): Promise<void> {
  const field = searchField(dialog);
  field.focus();
  field.value = text;
  field.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
}

/** The text nodes inside `root`, tidied. */
function textsIn(root: HTMLElement): string[] {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const texts: string[] = [];
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    const text = tidy(node.textContent ?? "");
    if (text !== "") texts.push(text);
  }
  return texts;
}

function textAddedIn(root: HTMLElement, before: string[]): string {
  return textsIn(root)
    .filter((text) => !before.includes(text))
    .join(" ");
}

/** The innermost element of `root` whose whole text matches `text`. */
function labelled(root: HTMLElement, text: RegExp): HTMLElement {
  const found = [...root.querySelectorAll<HTMLElement>("*")].filter(
    (el) => text.test(tidy(el.textContent ?? "")) && el.children.length === 0,
  );
  expect(found.length, `one ${String(text)} heading`).toBe(1);
  return found[0];
}

function isBefore(a: Element, b: Element): boolean {
  return (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) > 0;
}

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// --- AC-1 --------------------------------------------------------------------

describe("the Add application button (T-3.8, AC-1)", () => {
  it("the_apps_tab_add_application_button_opens_the_dialog", async () => {
    serveApps();
    const { apps } = await openApps();
    expect(unavailable(addApplicationButton(apps))).toBe(false);

    const dialog = await openDialog(apps);

    expect(readableText(dialog)).toMatch(/\badd application\b/i);
    expect(tauri.count("listinstalledapps")).toBeGreaterThan(0);
  });

  it("in_a_strict_session_add_application_is_unavailable", async () => {
    const service = serveApps();
    service.state = STRICT_FOCUS;
    const { shell, apps } = await openApps();
    await until(() => {
      expect(screenText(shell)).toMatch(/\bstrict\b/i);
      expect(unavailable(addApplicationButton(apps))).toBe(true);
    });

    addApplicationButton(apps).click();
    await settle();

    expect(dialogs()).toEqual([]);
    expect(tauri.count("pickexecutable")).toBe(0);
    expect(tauri.count("upsertblocklist")).toBe(0);
  });
});

// --- AC-2 --------------------------------------------------------------------

describe("the list of apps (T-3.8, AC-2)", () => {
  it("the_dialog_lists_every_page_in_running_and_installed_groups", async () => {
    serveApps();
    const { apps } = await openApps();
    const dialog = await openDialog(apps);

    const pages = tauri.argsOf("listinstalledapps").map((args) => args?.page);
    const offsets = pages.map((page) => (page as { offset: number }).offset);
    expect(offsets.slice(0, 4), "each page from next_offset").toEqual([
      0, 3, 6, 9,
    ]);
    expect(new Set(offsets)).toEqual(new Set([0, 3, 6, 9]));
    for (const page of pages) {
      const { limit } = page as { limit: number };
      expect(limit).toBeGreaterThanOrEqual(1);
      expect(limit, "MAX_PAGE_LIMIT").toBeLessThanOrEqual(100);
    }

    const running = labelled(dialog, /^running$/i);
    const installed = labelled(dialog, /^installed$/i);
    for (const item of INSTALLED.filter((it) => it.path !== null)) {
      const row = rowOf(dialog, item.name, item.windows_exe ?? "");
      const group = item.running ? running : installed;
      const next = item.running ? installed : null;
      expect(
        isBefore(group, row) && (next === null || isBefore(row, next)),
        `${item.name} is under ${item.running ? "Running" : "Installed"}`,
      ).toBe(true);
    }
    const telegram = rowOf(dialog, TELEGRAM.name, "Telegram.exe");
    expect(
      [...telegram.querySelectorAll("*")].some(
        (el) => tidy(el.textContent ?? "") === "T",
      ),
      "a letter avatar",
    ).toBe(true);
    expect(
      readableText(rowOf(dialog, ROBLOX.name, "RobloxPlayerBeta.exe")),
    ).toContain("RobloxPlayerBeta.exe");

    expect(readableText(dialog), "a name is shown as text").toContain(
      'Paint <img src="x">',
    );
    expect(document.querySelector('img[src="x"]')).toBeNull();
  });

  it("the_dialog_stops_after_a_bounded_number_of_pages", async () => {
    serveApps();
    tauri.on("listinstalledapps", (args) => {
      const { offset } = args?.page as { offset: number };
      return {
        items: [app(`Tool ${offset}`, `C:\\Tools\\tool${offset}.exe`)],
        next_offset: offset + 1,
      };
    });
    const { apps } = await openApps();
    addApplicationButton(apps).click();
    await theDialog();

    let last = -1;
    for (let i = 0; i < 40 && tauri.count("listinstalledapps") !== last; i++) {
      last = tauri.count("listinstalledapps");
      await settle();
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    expect(tauri.count("listinstalledapps"), "the requests stopped").toBe(last);
    expect(last).toBeLessThanOrEqual(100);
  });

  it("the_search_filters_by_name_or_executable_ignoring_case", async () => {
    serveApps();
    const { apps } = await openApps();
    const dialog = await openDialog(apps);

    await search(dialog, "TELEGRAM");
    await until(() => {
      expect(togglesNamed(dialog, TELEGRAM.name)).toHaveLength(1);
      expect(togglesNamed(dialog, ROBLOX.name)).toHaveLength(0);
    });

    await search(dialog, "riotclientSERVICES");
    await until(() => {
      expect(togglesNamed(dialog, RIOT.name)).toHaveLength(1);
      expect(togglesNamed(dialog, TELEGRAM.name)).toHaveLength(0);
    });

    await search(dialog, "zzz-nothing");
    await until(() => {
      expect(toggles(dialog)).toEqual([]);
      expect(readableText(dialog)).toMatch(/\b(no|nothing)\b/i);
    });
  });

  it("the_dialog_shows_loading_then_a_translated_error_with_retry", async () => {
    serveApps();
    let fail: (error: unknown) => void = () => {};
    tauri.on(
      "listinstalledapps",
      () =>
        new Promise((_, reject) => {
          fail = reject;
        }),
    );
    const { apps } = await openApps();
    addApplicationButton(apps).click();
    const dialog = await theDialog();
    await until(() => {
      expect(
        /\bloading\b/i.test(readableText(dialog)) ||
          dialog.querySelector('[aria-busy="true"]') !== null,
        "a loading state",
      ).toBe(true);
    });
    const before = textsIn(dialog);

    fail({ code: "service_unavailable" });
    await until(() => {
      const message = textAddedIn(dialog, before);
      expect(message).not.toBe("");
      expect(message).not.toMatch(RAW);
    });

    serveApps();
    button(dialog, /\b(retry|try again)\b/i).click();
    await until(() => {
      expect(togglesNamed(dialog, ROBLOX.name)).toHaveLength(1);
    });
  });
});

// --- AC-3 --------------------------------------------------------------------

describe("apps already in the list (T-3.8, AC-3)", () => {
  it("apps_already_in_the_list_are_ticked_and_not_selectable", async () => {
    serveApps();
    const { apps } = await openApps();
    const dialog = await openDialog(apps);

    for (const [item, why] of [
      [DISCORD, "same file name, the list's target has no path"],
      [JOT, "same path, ignoring case"],
    ] as const) {
      const toggle = toggleOf(dialog, item.name);
      expect(isTicked(toggle), `${item.name} is ticked: ${why}`).toBe(true);
      expect(unavailable(toggle), `${item.name} can't be chosen`).toBe(true);
      expect(
        readableText(rowOf(dialog, item.name, item.windows_exe ?? "")),
      ).toMatch(/\balready in the list\b/i);
      toggle.click();
    }
    const pocket = toggleOf(dialog, POCKET.name);
    expect(
      isTicked(pocket) || unavailable(pocket),
      "same file name as Jot but another path: not in the list",
    ).toBe(false);
    await settle();
    expect(chosen(dialog)).toEqual([]);
    expect(unavailable(addButton(dialog))).toBe(true);
  });

  it("an_app_without_a_path_is_never_added_by_file_name_alone", async () => {
    serveApps();
    const { apps } = await openApps();
    const dialog = await openDialog(apps);

    for (const toggle of togglesNamed(dialog, LEGACY.name)) {
      expect(unavailable(toggle), "a row without a path is disabled").toBe(
        true,
      );
      toggle.click();
    }
    await tick(dialog, TELEGRAM.name);
    addButton(dialog).click();

    await until(() => {
      expect(upserts()).toHaveLength(1);
    });
    expect(JSON.stringify(upserts()[0])).not.toMatch(/legacy/i);
  });
});

// --- AC-4 --------------------------------------------------------------------

describe("adding the ticked apps (T-3.8, AC-4)", () => {
  it("add_n_sends_one_upsert_with_every_ticked_app_and_closes", async () => {
    const service = serveApps();
    const { shell, apps } = await openApps();
    const dialog = await openDialog(apps);
    expect(unavailable(addButton(dialog)), "nothing ticked yet").toBe(true);

    await tick(dialog, TELEGRAM.name);
    expect(nameOf(addButton(dialog))).toMatch(/\badd 1\b/i);
    await tick(dialog, ROBLOX.name);
    expect(nameOf(addButton(dialog))).toMatch(/\badd 2\b/i);
    expect(unavailable(addButton(dialog))).toBe(false);
    addButton(dialog).click();

    await until(() => {
      expect(dialogs(), "the dialog closes").toEqual([]);
      expect(screenText(shell)).toContain(TELEGRAM.name);
      expect(screenText(shell)).toContain("RobloxPlayerBeta.exe");
    });
    expect(upserts()).toHaveLength(1);
    expect(canon(upserts()[0])).toEqual(
      canon({
        ...WORK_DETAIL,
        targets: [
          ...WORK_DETAIL.targets,
          appTarget(TELEGRAM),
          appTarget(ROBLOX),
        ],
      }),
    );
    expect(service.store.get("work")?.targets).toHaveLength(6);
  });

  it("a_failed_save_keeps_the_dialog_open_with_its_selection", async () => {
    const service = serveApps();
    tauri.on("upsertblocklist", () =>
      Promise.reject({ code: "service_unavailable" }),
    );
    const { apps } = await openApps();
    const dialog = await openDialog(apps);
    await tick(dialog, TELEGRAM.name);
    await tick(dialog, ROBLOX.name);
    const before = textsIn(dialog);

    addButton(dialog).click();

    await until(() => {
      expect(upserts()).toHaveLength(1);
      const message = textAddedIn(dialog, before);
      expect(message, "an error in the dialog").not.toBe("");
      expect(message).not.toMatch(RAW);
    });
    expect(dialogs(), "the dialog stays open").toHaveLength(1);
    expect(isTicked(toggleOf(dialog, TELEGRAM.name))).toBe(true);
    expect(isTicked(toggleOf(dialog, ROBLOX.name))).toBe(true);
    expect(service.store.get("work")).toEqual(WORK_DETAIL);

    serveApps();
    addButton(dialog).click();
    await until(() => {
      expect(dialogs()).toEqual([]);
    });
    expect(upserts()).toHaveLength(2);
  });

  it("only_one_save_is_in_flight", async () => {
    serveApps();
    let finish: () => void = () => {};
    tauri.on(
      "upsertblocklist",
      () =>
        new Promise((resolve) => {
          finish = () => resolve(null);
        }),
    );
    const { apps } = await openApps();
    const dialog = await openDialog(apps);
    await tick(dialog, TELEGRAM.name);

    addButton(dialog).click();
    await until(() => {
      expect(upserts()).toHaveLength(1);
      expect(unavailable(addButton(dialog)), "unavailable while saving").toBe(
        true,
      );
    });
    addButton(dialog).click();
    press(addButton(dialog), "Enter");
    await settle();
    expect(upserts(), "no second save while one is in flight").toHaveLength(1);

    finish();
    await until(() => {
      expect(dialogs()).toEqual([]);
    });
    expect(upserts()).toHaveLength(1);
  });

  it("cancel_and_escape_send_nothing", async () => {
    serveApps();
    const { apps } = await openApps();

    let dialog = await openDialog(apps);
    await tick(dialog, TELEGRAM.name);
    button(dialog, /\bcancel\b/i).click();
    await until(() => {
      expect(dialogs()).toEqual([]);
    });

    dialog = await openDialog(apps);
    await tick(dialog, ROBLOX.name);
    press(document.activeElement ?? dialog, "Escape");
    await until(() => {
      expect(dialogs()).toEqual([]);
    });

    expect(tauri.count("upsertblocklist")).toBe(0);
  });
});

// --- AC-5 --------------------------------------------------------------------

describe("Browse for .exe (T-3.8, AC-5)", () => {
  it("browsing_cancelled_changes_nothing", async () => {
    serveApps();
    const { apps } = await openApps();
    const dialog = await openDialog(apps);
    const before = readableText(dialog);

    button(dialog, /\bbrowse\b/i).click();

    await until(() => {
      expect(tauri.count("pickexecutable")).toBe(1);
    });
    expect(readableText(dialog)).toBe(before);
    expect(chosen(dialog)).toEqual([]);
    expect(unavailable(addButton(dialog))).toBe(true);
  });

  it("a_browsed_exe_is_a_ticked_row_added_with_the_others", async () => {
    serveApps();
    const path = "D:\\Games\\Hollow Knight\\hollow_knight.EXE";
    tauri.on("pickexecutable", () => path);
    const { apps } = await openApps();
    const dialog = await openDialog(apps);
    await tick(dialog, TELEGRAM.name);

    button(dialog, /\bbrowse\b/i).click();

    await until(() => {
      const toggle = toggleOf(dialog, "hollow_knight");
      expect(isTicked(toggle) && !unavailable(toggle)).toBe(true);
      expect(nameOf(addButton(dialog))).toMatch(/\badd 2\b/i);
    });
    expect(
      readableText(rowOf(dialog, "hollow_knight", "hollow_knight.EXE")),
    ).toContain("hollow_knight.EXE");
    addButton(dialog).click();
    await until(() => {
      expect(upserts()).toHaveLength(1);
    });
    expect(canon(upserts()[0])).toEqual(
      canon({
        ...WORK_DETAIL,
        targets: [
          ...WORK_DETAIL.targets,
          appTarget(TELEGRAM),
          {
            kind: "app",
            name: "hollow_knight",
            ids: { windows_exe: "hollow_knight.EXE", windows_path: path },
          },
        ],
      }),
    );
  });

  it("a_browsed_path_that_is_not_a_local_exe_or_too_long_is_refused", async () => {
    serveApps();
    const { apps } = await openApps();
    const dialog = await openDialog(apps);
    const before = textsIn(dialog);
    // 615 characters but 1,215 bytes of UTF-8: over MAX_APP_ID_LEN (1,024).
    const long = `C:\\${`${"é".repeat(120)}\\`.repeat(5)}jeu.exe`;

    for (const path of [
      "\\\\server\\share\\tool.exe",
      "C:\\Tools\\readme.txt",
      long,
    ]) {
      tauri.on("pickexecutable", () => path);
      button(dialog, /\bbrowse\b/i).click();
      await until(() => {
        const message = textAddedIn(dialog, before);
        expect(message, `an error for ${path.slice(0, 40)}`).not.toBe("");
        expect(message).not.toMatch(RAW);
      });
      expect(chosen(dialog), "nothing to add").toEqual([]);
      expect(unavailable(addButton(dialog))).toBe(true);
    }
    expect(tauri.count("upsertblocklist")).toBe(0);
  });

  it("a_browsed_path_already_in_the_list_is_shown_as_such", async () => {
    serveApps();
    // steam.exe is in Work by file name, with no path.
    tauri.on("pickexecutable", () => "E:\\Games\\Steam\\STEAM.EXE");
    const { apps } = await openApps();
    const dialog = await openDialog(apps);
    const already = (): number =>
      textsIn(dialog).filter((text) => /\balready in the list\b/i.test(text))
        .length;
    const before = already();

    button(dialog, /\bbrowse\b/i).click();

    await until(() => {
      expect(tauri.count("pickexecutable")).toBe(1);
      expect(already(), "one more 'Already in the list'").toBeGreaterThan(
        before,
      );
    });
    expect(chosen(dialog)).toEqual([]);
    expect(unavailable(addButton(dialog))).toBe(true);
  });
});

// --- AC-6 --------------------------------------------------------------------

describe("language and accessibility (T-3.8, AC-6)", () => {
  it("the_dialog_reads_in_spanish_with_no_missing_translation", async () => {
    const warn = vi.spyOn(console, "warn");
    serveApps();
    const { apps } = await openApps("es");
    const dialog = await openDialog(apps, "es");
    await tick(dialog, TELEGRAM.name);
    await tick(dialog, ROBLOX.name);

    const text = readableText(dialog);
    expect(text).toMatch(/\bagregar aplicaci[oó]n\b/i);
    labelled(dialog, /^en ejecuci[oó]n$/i);
    labelled(dialog, /^instaladas$/i);
    expect(text).toMatch(/\bya en la lista\b/i);
    button(dialog, /\bexaminar\b/i);
    button(dialog, /\bcancelar\b/i);
    expect(nameOf(addButton(dialog, "es"))).toMatch(/\bagregar 2\b/i);
    expect(text, "no English").not.toMatch(
      /\b(add|running|installed|already|browse|cancel|search)\b/i,
    );
    const missing = warn.mock.calls.filter((call) =>
      /not found|fall\s*back/i.test(call.map(String).join(" ")),
    );
    expect(missing, "no missing translation").toEqual([]);
  });

  it("every_control_of_the_dialog_has_a_name_and_takes_focus", async () => {
    serveApps();
    const { apps } = await openApps();
    const dialog = await openDialog(apps);

    expect(
      dialog.contains(document.activeElement),
      "focus moves into the dialog",
    ).toBe(true);
    for (const control of controlsIn(dialog)) {
      expect(nameOf(control), control.outerHTML.slice(0, 120)).not.toBe("");
    }
    expect(nameOf(searchField(dialog))).toMatch(/\bsearch\b/i);
    for (const item of INSTALLED.filter((it) => it.path !== null)) {
      const toggle = toggleOf(dialog, item.name);
      expect(
        toggle.tabIndex >= 0 || toggle.closest('[role="listbox"]') !== null,
        `${item.name} can be reached from the keyboard`,
      ).toBe(true);
    }
    for (const name of [/\bbrowse\b/i, /\bcancel\b/i]) {
      expect(button(dialog, name).tabIndex).toBeGreaterThanOrEqual(0);
    }
  });
});
