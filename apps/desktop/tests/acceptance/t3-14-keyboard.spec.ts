// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.14, "Accessibility pass", keyboard use and focus
// of every screen. Test depth: standard. Target: WCAG 2.2 AA (AGENTS.md),
// 2.1.1 (keyboard), 2.4.3 (focus order). The shell's own controls (title
// bar, sidebar) are covered by t3-3-a11y.spec.ts and not repeated here.
//
//  - A3 the main action of a screen can be done with the keyboard alone and
//    Tab follows the visual order, top to bottom and left to right
//      the_idle_timer_can_be_started_with_the_keyboard_in_visual_order
//      the_active_timer_buttons_are_reachable_in_order_even_when_locked
//      the_blocklists_page_tab_order_follows_the_page
//      the_settings_page_tab_order_follows_the_fields_and_ends_at_save
//      the_history_range_buttons_are_reachable_with_the_keyboard
//  - A3 opening a dialog moves the focus into it, Escape closes it and the
//    focus goes back to what opened it
//      the_strict_confirmation_takes_focus_and_gives_it_back_on_escape
//      the_add_application_dialog_takes_focus_and_gives_it_back_on_escape
//      the_new_list_dialog_takes_focus_and_gives_it_back_on_escape
//
// Decisions (QA): jsdom has no Tab key and no native activation, so "what Tab
// reaches" is the focusable elements in document order that a browser would
// stop at (support/t3-14-screens.ts, `tabbableIn`), and "activating" is
// focusing a control and clicking it. A positive `tabindex` anywhere breaks
// the order and fails. The visual order is the one of the MVP mockups
// (docs/assets/mockups): the page's header first, then its columns from left
// to right.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell, mainArea, type Shell } from "./support/t3-3-shell";
import {
  blocklistSelect,
  choose,
  controlsNamed,
  nameOf,
  presetSelect,
  startButton,
  strictSwitch,
} from "./support/t3-4-timer";
import { BUTTONS, buttonsNamed } from "./support/t3-5-session";
import {
  expectFocusCycle,
  openAddApplication,
  openBlocklists,
  openHistory,
  openSettings,
  openTimerActive,
  openTimerIdle,
  readyForStrict,
  tabbableIn,
  expectEscapeReturnsFocus,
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

/** The index of each element among what Tab reaches in the main area. */
function tabOrder(shell: Shell, elements: HTMLElement[]): number[] {
  const order = tabbableIn(mainArea(shell));
  return elements.map((element) => {
    const index = order.indexOf(element);
    expect(index, `${nameOf(element)} is reached with Tab`).toBeGreaterThan(-1);
    return index;
  });
}

function expectInOrder(shell: Shell, elements: HTMLElement[]): void {
  const indexes = tabOrder(shell, elements);
  expect(
    indexes,
    `Tab reaches ${elements.map(nameOf).join(", ")} in this order`,
  ).toEqual([...indexes].sort((a, b) => a - b));
}

function expectNoPositiveTabindex(): void {
  for (const element of document.querySelectorAll("[tabindex]")) {
    expect(
      Number(element.getAttribute("tabindex")),
      "a positive tabindex overrides the visual order",
    ).toBeLessThanOrEqual(0);
  }
}

describe("the Timer page with the keyboard (T-3.14, A3)", () => {
  it("the_idle_timer_can_be_started_with_the_keyboard_in_visual_order", async () => {
    const shell = await openTimerIdle();
    const blocklist = blocklistSelect(shell);
    const preset = presetSelect(shell);
    const strict = strictSwitch(shell);
    const start = startButton(shell);

    expectInOrder(shell, [blocklist, preset, strict, start]);
    expectNoPositiveTabindex();

    // Choosing from a select is done with Enter (the `choose` helper).
    await choose(blocklist, /\bSocial\b/);
    start.focus();
    expect(document.activeElement, "Start takes the focus").toBe(start);
    start.click();

    await eventually(() => {
      expect(tauri.argsOf("startsession")).toEqual([
        expect.objectContaining({
          blocklistId: "social",
          lock: { kind: "none" },
        }),
      ]);
    });
  });

  it("the_active_timer_buttons_are_reachable_in_order_even_when_locked", async () => {
    const shell = await openTimerActive(true);
    const pause = buttonsNamed(shell, BUTTONS.en.pause)[0];
    const stop = buttonsNamed(shell, BUTTONS.en.stop)[0];

    // In a strict session they are `aria-disabled`, not `disabled`: Tab
    // still reaches them, and they explain why they do nothing.
    expectInOrder(shell, [pause, stop]);
    for (const locked of [pause, stop]) {
      expect(
        locked.hasAttribute("disabled"),
        `${nameOf(locked)} stays in Tab`,
      ).toBe(false);
      expect(locked.getAttribute("aria-disabled")).toBe("true");
      expect(locked.getAttribute("aria-describedby")).not.toBeNull();
    }
    expectNoPositiveTabindex();
  });
});

describe("the Blocklists page with the keyboard (T-3.14, A3)", () => {
  it("the_blocklists_page_tab_order_follows_the_page", async () => {
    const shell = await openBlocklists();
    const main = mainArea(shell);
    const newList = controlsNamed(main, "button", /\bnew list\b/i)[0];
    const workList = controlsNamed(main, "button", /^Work\b/)[0];
    const actions = controlsNamed(main, "button", /\bactions for work\b/i)[0];
    // The tab list takes the focus once, as a roving group: its active tab,
    // or the list itself.
    const tabStop = tabbableIn(main).find(
      (element) => element.closest('[role="tablist"]') !== null,
    );
    expect(tabStop, "Tab reaches the tabs").toBeDefined();

    // The header's button, the list of lists, then the open list's menu and
    // its tabs (the others take the arrow keys).
    expectInOrder(shell, [newList, workList, actions, tabStop as HTMLElement]);
    expectNoPositiveTabindex();
  });

  it("the_new_list_dialog_takes_focus_and_gives_it_back_on_escape", async () => {
    const shell = await openBlocklists();
    const newList = controlsNamed(
      mainArea(shell),
      "button",
      /\bnew list\b/i,
    )[0];

    await expectFocusCycle(newList, "New list");
  });

  it("the_add_application_dialog_takes_focus_and_gives_it_back_on_escape", async () => {
    const { trigger } = await openAddApplication();

    // The helper opened it from the keyboard-focused button.
    await expectEscapeReturnsFocus(trigger, "Add application");
  });
});

describe("the Settings and History pages with the keyboard (T-3.14, A3)", () => {
  it("the_settings_page_tab_order_follows_the_fields_and_ends_at_save", async () => {
    const shell = await openSettings();
    const main = mainArea(shell);
    const fields = [
      ...main.querySelectorAll<HTMLInputElement>('input[type="number"]'),
    ];
    const save = controlsNamed(main, "button", /\bsave\b/i)[0];
    expect(fields, "the four preset fields").toHaveLength(4);
    const switches = [...main.querySelectorAll<HTMLElement>('[role="switch"]')];

    // Focus, cycles, short break, long break: the rows of the card, left to
    // right; then Save; then the switches and selects of the cards below.
    expectInOrder(shell, [...fields, save, ...switches]);
    expectNoPositiveTabindex();
  });

  it("the_history_range_buttons_are_reachable_with_the_keyboard", async () => {
    const shell = await openHistory();
    const ranges = [
      ...mainArea(shell).querySelectorAll<HTMLElement>("[aria-pressed]"),
    ];
    expect(ranges.length, "one button per range").toBeGreaterThan(1);

    expectInOrder(shell, ranges);
    const other = ranges.find(
      (range) => range.getAttribute("aria-pressed") !== "true",
    );
    (other as HTMLElement).focus();
    (other as HTMLElement).click();
    await eventually(() => {
      expect((other as HTMLElement).getAttribute("aria-pressed")).toBe("true");
    });
  });
});

describe("the strict confirmation with the keyboard (T-3.14, A3)", () => {
  it("the_strict_confirmation_takes_focus_and_gives_it_back_on_escape", async () => {
    const shell = await readyForStrict();

    await expectFocusCycle(startButton(shell), "Start with strict mode on");
    // Escape cancelled it: nothing was sent.
    expect(tauri.count("startsession")).toBe(0);
  });
});
