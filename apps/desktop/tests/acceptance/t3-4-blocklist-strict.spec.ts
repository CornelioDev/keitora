// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.4, "**Timer** page (idle): `TimerRing`, preset
// select, blocklist select, strict switch, Start": the blocklist select and
// the strict switch. Criteria from the task line, the MVP mockup
// docs/assets/mockups/01-timer-idle.png and the scope decisions taken for
// this task (numbered as in the task's brief):
//
//  - AC-6 the blocklist select lists every blocklist from list_blocklists
//    (its name, with its color); the chosen id lives in the `ui` store
//    (`selectedBlocklistId`). Decided here: when nothing was chosen yet, the
//    first list is chosen; a choice made earlier stays while it exists. When
//    no list is chosen, or the chosen one no longer exists after a reload,
//    Start is not available and the page explains why, without switching to
//    another list on its own; with no blocklists at all, the page says so
//    and offers a way to the Blocklists screen
//      the_blocklist_select_lists_every_blocklist_by_name
//      every_blocklist_option_shows_its_color
//      a_blocklist_name_is_shown_as_text_not_markup
//      the_first_blocklist_is_chosen_when_none_was_chosen_before
//      choosing_a_blocklist_stores_it_in_the_ui_store
//      a_blocklist_chosen_earlier_stays_chosen_when_the_page_opens_again
//      start_is_unavailable_with_an_explanation_when_the_chosen_blocklist_is_deleted
//      a_remembered_blocklist_that_no_longer_exists_is_not_replaced_silently
//      with_no_blocklists_the_page_says_so_and_offers_the_blocklists_screen
//  - AC-7 the strict switch is bound to the `ui` store's `strictRequested`,
//    off by default, with the mockup's title and explanation, and labeled
//    for assistive technology
//      the_strict_switch_is_off_by_default
//      the_strict_switch_shows_its_title_and_explanation
//      toggling_the_strict_switch_updates_the_ui_store
//      the_strict_switch_follows_the_ui_store
//
// "Start is not available" means no Start button a person can press: it is
// absent, or disabled (`disabled` or `aria-disabled="true"`), and pressing it
// sends nothing.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useUiStore } from "@/stores/ui";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  cleanupShell,
  mainArea,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  NAMES,
  SOCIAL,
  WORK,
  blocklistSelect,
  choose,
  closeOptions,
  controlsNamed,
  enabledStartButtons,
  isOn,
  openOptions,
  optionTexts,
  pageText,
  serveService,
  settle,
  strictSwitch,
  tidy,
  valueOf,
} from "./support/t3-4-timer";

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

/** Text that tells the user to choose a blocklist before starting. */
const CHOOSE_A_LIST = /\b(choose|select|pick)\b[^.]*list/i;

/** Text that says there are no blocklists yet. */
const NO_LISTS =
  /\bno\b[^.]*block\s*lists?|\b(any|first)\b[^.]*block\s*lists?|block\s*lists?[^.]*\b(yet|first)\b/i;

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.clearAllMocks();
});

/** A color as the DOM writes it back (`#3366ff` → `rgb(51, 102, 255)`). */
function cssColor(value: string): string {
  const probe = document.createElement("span");
  probe.style.color = value;
  return probe.style.color;
}

/** Whether something inside `option` is painted in `color` (a swatch). */
function showsColor(option: Element, color: string): boolean {
  const wanted = cssColor(color);
  return [...option.querySelectorAll("*")].some((element) => {
    const style = element instanceof HTMLElement ? element.style : undefined;
    const painted = [
      style?.backgroundColor,
      style?.background,
      style?.color,
      style?.borderColor,
      element.getAttribute("fill") ?? undefined,
    ];
    return painted.some(
      (value) =>
        value !== undefined &&
        value !== "" &&
        (cssColor(value) === wanted || value.includes(wanted)),
    );
  });
}

/** Presses every Start button on the page, enabled or not. */
async function pressEveryStart(shell: Shell): Promise<void> {
  for (const button of controlsNamed(
    mainArea(shell),
    "button",
    NAMES.en.start,
  )) {
    button.click();
  }
  await settle();
}

describe("the blocklist select (T-3.4)", () => {
  it("the_blocklist_select_lists_every_blocklist_by_name", async () => {
    serveService({ blocklists: [WORK, SOCIAL] });
    const shell = await mountShell();
    await settle();

    const texts = await optionTexts(blocklistSelect(shell));

    expect(texts, "one option per blocklist").toHaveLength(2);
    expect(texts.filter((text) => /\bWork\b/.test(text))).toHaveLength(1);
    expect(texts.filter((text) => /\bSocial\b/.test(text))).toHaveLength(1);
  });

  it("every_blocklist_option_shows_its_color", async () => {
    serveService({ blocklists: [WORK, SOCIAL] });
    const shell = await mountShell();
    await settle();
    const select = blocklistSelect(shell);

    const options = await openOptions(select);

    for (const list of [WORK, SOCIAL]) {
      const option = options.find((candidate) =>
        tidy(candidate.textContent ?? "").includes(list.name),
      );
      expect(option, `the option for ${list.name}`).toBeDefined();
      expect(
        showsColor(option as HTMLElement, list.color),
        `the option for ${list.name} should show a swatch of ${list.color}`,
      ).toBe(true);
    }
    await closeOptions(select);
  });

  it("a_blocklist_name_is_shown_as_text_not_markup", async () => {
    const name = '<img src="x" data-injected="yes">Deep <b>work</b>';
    serveService({
      blocklists: [{ id: "deep", name, color: "#123456" }, WORK],
    });
    const shell = await mountShell();
    await settle();
    const select = blocklistSelect(shell);

    const options = await openOptions(select);

    expect(
      options.some((option) => (option.textContent ?? "").includes(name)),
      "the name is shown exactly as written",
    ).toBe(true);
    expect(
      document.querySelector("[data-injected]"),
      "a name is never inserted as HTML",
    ).toBeNull();
    await closeOptions(select);
    expect(document.querySelector("[data-injected]")).toBeNull();
  });

  it("the_first_blocklist_is_chosen_when_none_was_chosen_before", async () => {
    serveService({ blocklists: [WORK, SOCIAL] });
    const shell = await mountShell();

    await eventually(() => {
      expect(useUiStore().selectedBlocklistId).toBe("work");
      expect(valueOf(blocklistSelect(shell))).toMatch(/\bWork\b/);
      expect(enabledStartButtons(shell)).toHaveLength(1);
    });
  });

  it("choosing_a_blocklist_stores_it_in_the_ui_store", async () => {
    serveService({ blocklists: [WORK, SOCIAL] });
    const shell = await mountShell();
    await eventually(() => {
      expect(useUiStore().selectedBlocklistId).toBe("work");
    });

    await choose(blocklistSelect(shell), /\bSocial\b/);

    await eventually(() => {
      expect(useUiStore().selectedBlocklistId).toBe("social");
      expect(valueOf(blocklistSelect(shell))).toMatch(/\bSocial\b/);
    });
  });

  it("a_blocklist_chosen_earlier_stays_chosen_when_the_page_opens_again", async () => {
    serveService({ blocklists: [WORK, SOCIAL] });
    const shell = await mountShell({ path: "/settings" });
    useUiStore().selectBlocklist("social");

    await shell.router.push("/timer");
    await settle();

    await eventually(() => {
      expect(useUiStore().selectedBlocklistId).toBe("social");
      expect(valueOf(blocklistSelect(shell))).toMatch(/\bSocial\b/);
    });
  });

  it("start_is_unavailable_with_an_explanation_when_the_chosen_blocklist_is_deleted", async () => {
    serveService({ blocklists: [WORK, SOCIAL] });
    const shell = await mountShell();
    await eventually(() => {
      expect(enabledStartButtons(shell)).toHaveLength(1);
    });
    await choose(blocklistSelect(shell), /\bSocial\b/);
    await eventually(() => {
      expect(useUiStore().selectedBlocklistId).toBe("social");
    });

    // Social is deleted elsewhere; the service says so and the list reloads.
    tauri.on("listblocklists", () => ({ items: [WORK], next_offset: null }));
    tauri.emit({ type: "blocklist_changed", id: "social" });

    await eventually(() => {
      expect(
        enabledStartButtons(shell),
        "Start can't be pressed without an existing blocklist",
      ).toEqual([]);
      expect(
        pageText(shell),
        "the page explains that a blocklist must be chosen",
      ).toMatch(CHOOSE_A_LIST);
    });
    expect(
      useUiStore().selectedBlocklistId,
      "the page must not switch to another list on its own",
    ).not.toBe("work");
    await pressEveryStart(shell);
    expect(tauri.count("startsession")).toBe(0);

    await choose(blocklistSelect(shell), /\bWork\b/);

    await eventually(() => {
      expect(useUiStore().selectedBlocklistId).toBe("work");
      expect(enabledStartButtons(shell)).toHaveLength(1);
    });
  });

  it("a_remembered_blocklist_that_no_longer_exists_is_not_replaced_silently", async () => {
    serveService({ blocklists: [WORK, SOCIAL] });
    const shell = await mountShell({ path: "/settings" });
    useUiStore().selectBlocklist("deleted-list");

    await shell.router.push("/timer");
    await settle();

    await eventually(() => {
      expect(pageText(shell)).toMatch(CHOOSE_A_LIST);
      expect(enabledStartButtons(shell)).toEqual([]);
    });
    expect(["work", "social"]).not.toContain(useUiStore().selectedBlocklistId);
    await pressEveryStart(shell);
    expect(tauri.count("startsession")).toBe(0);
  });

  it("with_no_blocklists_the_page_says_so_and_offers_the_blocklists_screen", async () => {
    serveService({ blocklists: [] });
    const shell = await mountShell();

    await eventually(() => {
      expect(pageText(shell), "the page says there are no blocklists").toMatch(
        NO_LISTS,
      );
    });
    expect(enabledStartButtons(shell)).toEqual([]);
    await pressEveryStart(shell);
    expect(tauri.count("startsession")).toBe(0);

    const ways = controlsNamed(
      mainArea(shell),
      "action",
      NAMES.en.blocklistsScreen,
    ).filter((element) => !NAMES.en.start.test(element.textContent ?? ""));
    expect(
      ways.length,
      "a button or link on the page leads to the Blocklists screen",
    ).toBeGreaterThan(0);
    ways[0].click();
    await settle();

    expect(shell.router.currentRoute.value.name).toBe("blocklists");
  });
});

describe("the strict switch (T-3.4)", () => {
  it("the_strict_switch_is_off_by_default", async () => {
    serveService();
    const shell = await mountShell();
    await settle();

    expect(isOn(strictSwitch(shell))).toBe(false);
    expect(useUiStore().strictRequested).toBe(false);
  });

  it("the_strict_switch_shows_its_title_and_explanation", async () => {
    serveService();
    const shell = await mountShell();
    await settle();

    strictSwitch(shell);
    const text = pageText(shell);
    expect(text, "the title, as in the mockup").toMatch(/\bstrict mode\b/i);
    expect(
      text,
      "the explanation: the session can't be stopped or paused until it ends",
    ).toMatch(/\bstop\b[^.]*\bpause\b|\bpause\b[^.]*\bstop\b/i);
  });

  it("toggling_the_strict_switch_updates_the_ui_store", async () => {
    serveService();
    const shell = await mountShell();
    await settle();

    strictSwitch(shell).click();
    await settle();

    expect(isOn(strictSwitch(shell))).toBe(true);
    expect(useUiStore().strictRequested).toBe(true);

    strictSwitch(shell).click();
    await settle();

    expect(isOn(strictSwitch(shell))).toBe(false);
    expect(useUiStore().strictRequested).toBe(false);
  });

  it("the_strict_switch_follows_the_ui_store", async () => {
    serveService();
    const shell = await mountShell();
    await settle();

    useUiStore().setStrictRequested(true);
    await settle();

    expect(isOn(strictSwitch(shell))).toBe(true);
  });
});
