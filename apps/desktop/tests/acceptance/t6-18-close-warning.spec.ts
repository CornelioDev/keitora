// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.18, "Warning before a session closes open apps",
// interface part. Test depth: standard. What the service answers is tested
// in crates/keitora-service/tests/acceptance_t6_18.rs, and the command in
// src-tauri/tests/acceptance_t6_18.rs.
//
//  - W1 without strict mode, Start asks which open apps the session would
//    close; if any, an alert dialog lists them and says they will be closed
//    without saving, and only its confirmation starts the session, once
//      start_lists_the_open_apps_and_starts_only_once_confirmed
//  - W2 Cancel and Escape close it and send nothing
//      cancel_and_escape_send_nothing
//  - W3 with none open, the session starts with no dialog
//      with_no_open_app_the_session_starts_without_a_dialog
//  - W4 the warning never keeps a session from starting: if the list can't
//    be read, or isn't read within 2 seconds, it starts as before, and an
//    answer that comes later changes nothing
//      a_list_that_cannot_be_read_starts_the_session_without_a_dialog
//      a_list_not_read_in_two_seconds_starts_the_session_and_a_late_one_changes_nothing
//  - W5 while it asks, pressing Start again does nothing
//      pressing_start_again_while_it_asks_does_nothing
//  - W6 a session that starts elsewhere closes the dialog, for good
//      a_session_started_elsewhere_closes_the_warning
//  - W7 with strict mode there is no second dialog: its confirmation shows
//    the names and the same notice; while they load, or if they can't be
//    read, it works as before without the notice
//      the_strict_confirmation_lists_the_open_apps
//      the_strict_confirmation_works_while_the_list_loads_and_when_it_fails
//  - W8 both languages
//      the_warning_reads_in_spanish
//
// A dialog is an open element with role `alertdialog`, wherever it is
// rendered.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { IDLE_STATE, tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell, mountShell, type Shell } from "./support/t3-3-shell";
import {
  CLASSIC,
  RUNNING_STATES,
  controlsIn,
  controlsNamed,
  enabledStartButtons,
  isDisabled,
  labelOf,
  readableText,
  serveService,
  settle,
  startButton,
  strictSwitch,
} from "./support/t3-4-timer";
import { passTime, useFakeClock, waitFor } from "./support/t3-5-session";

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

/** What the fake service says a session would close. */
const OPEN_APPS = ["Discord", "Editor de Ñandú"];

const TEXTS = {
  en: {
    title: "These apps will be closed",
    unsaved: /without saving/i,
    confirm: /^Start and close them$/,
    cancel: /^Cancel$/,
  },
  es: {
    title: "Estas aplicaciones se cerrarán",
    unsaved: /sin guardar/i,
    confirm: /^Iniciar y cerrarlas$/,
    cancel: /^Cancelar$/,
  },
} as const satisfies Record<Locale, Record<string, string | RegExp>>;

/** The one `start_session` a press of Start sends, without strict mode. */
const FREE_START = {
  blocklistId: "work",
  preset: CLASSIC,
  lock: { kind: "none" },
};

beforeEach(() => {
  tauri.reset();
  serveService();
  tauri.on("listappstoclose", () => OPEN_APPS);
});

afterEach(() => {
  cleanupShell();
  vi.useRealTimers();
  vi.clearAllMocks();
});

/** Mounts the Timer page and waits until Start can be pressed. */
async function ready(locale: Locale = "en"): Promise<Shell> {
  const shell = await mountShell({ locale });
  await waitFor(() => {
    expect(enabledStartButtons(shell, locale)).toHaveLength(1);
  });
  return shell;
}

function openDialogs(): HTMLElement[] {
  return [
    ...document.querySelectorAll<HTMLElement>('[role="alertdialog"]'),
  ].filter(
    (dialog) =>
      dialog.getAttribute("data-state") !== "closed" &&
      readableText(dialog) !== "",
  );
}

/** Presses Start and waits for the one dialog it opens. */
async function pressStart(
  shell: Shell,
  locale: Locale = "en",
): Promise<HTMLElement> {
  startButton(shell, locale).click();
  await waitFor(() => {
    expect(openDialogs(), "Start opens one alert dialog").toHaveLength(1);
  });
  await settle();
  return openDialogs()[0];
}

function button(dialog: HTMLElement, name: RegExp): HTMLElement {
  const found = controlsNamed(dialog, "button", name);
  expect(found, `the dialog has one button ${String(name)}`).toHaveLength(1);
  return found[0];
}

/** Checks that `dialog` names the open apps and says nothing is saved. */
function expectNotice(dialog: HTMLElement, locale: Locale = "en"): void {
  const text = readableText(dialog);
  for (const name of OPEN_APPS) expect(text).toContain(name);
  expect(text).toMatch(TEXTS[locale].unsaved);
}

function pressEscape(): void {
  (document.activeElement ?? document.body).dispatchEvent(
    new KeyboardEvent("keydown", {
      key: "Escape",
      bubbles: true,
      cancelable: true,
    }),
  );
}

/** Makes `list_apps_to_close` wait until the returned function answers it. */
function holdList(): (names: string[]) => void {
  let release: (names: string[]) => void = () => {};
  tauri.on(
    "listappstoclose",
    () =>
      new Promise<string[]>((resolve) => {
        release = resolve;
      }),
  );
  return (names) => release(names);
}

describe("starting without strict mode (T-6.18)", () => {
  it("start_lists_the_open_apps_and_starts_only_once_confirmed", async () => {
    const shell = await ready();
    const dialog = await pressStart(shell);

    expect(labelOf(dialog)).toBe(TEXTS.en.title);
    expectNotice(dialog);
    expect(tauri.argsOf("listappstoclose")).toEqual([{ blocklistId: "work" }]);
    expect(tauri.count("startsession"), "nothing is sent yet").toBe(0);

    const confirm = button(dialog, TEXTS.en.confirm);
    confirm.click();
    confirm.click();
    await waitFor(() => {
      expect(tauri.argsOf("startsession")).toEqual([FREE_START]);
      expect(openDialogs(), "the dialog closes").toEqual([]);
    });
  });

  it("cancel_and_escape_send_nothing", async () => {
    const shell = await ready();

    for (const how of ["Cancel", "Escape"] as const) {
      const dialog = await pressStart(shell);
      if (how === "Cancel") button(dialog, TEXTS.en.cancel).click();
      else pressEscape();
      await waitFor(() => {
        expect(openDialogs(), `${how} closes the dialog`).toEqual([]);
        expect(enabledStartButtons(shell), "Start can be pressed").toHaveLength(
          1,
        );
      });
    }
    await settle();
    expect(tauri.count("startsession")).toBe(0);
  });

  it("with_no_open_app_the_session_starts_without_a_dialog", async () => {
    tauri.on("listappstoclose", () => []);
    const shell = await ready();
    startButton(shell).click();

    await waitFor(() => {
      expect(tauri.argsOf("startsession")).toEqual([FREE_START]);
    });
    expect(tauri.count("listappstoclose"), "it asked first").toBe(1);
    expect(openDialogs()).toEqual([]);
  });

  it("a_list_that_cannot_be_read_starts_the_session_without_a_dialog", async () => {
    tauri.on("listappstoclose", () => Promise.reject({ code: "internal" }));
    const shell = await ready();
    startButton(shell).click();

    await waitFor(() => {
      expect(tauri.argsOf("startsession")).toEqual([FREE_START]);
    });
    await settle();
    expect(tauri.count("listappstoclose"), "it asked first").toBe(1);
    expect(openDialogs()).toEqual([]);
    expect(
      document.querySelectorAll('[role="alert"]'),
      "the session started, so no error shows",
    ).toHaveLength(0);
  });

  it("a_list_not_read_in_two_seconds_starts_the_session_and_a_late_one_changes_nothing", async () => {
    useFakeClock();
    const answer = holdList();
    const shell = await ready();
    startButton(shell).click();

    await passTime(1_500);
    expect(tauri.count("listappstoclose")).toBe(1);
    expect(tauri.count("startsession"), "it still waits").toBe(0);
    await passTime(1_000);
    expect(tauri.argsOf("startsession")).toEqual([FREE_START]);

    answer(OPEN_APPS);
    await passTime(1_000);
    expect(openDialogs(), "a late answer opens nothing").toEqual([]);
    expect(tauri.count("startsession"), "and starts nothing").toBe(1);
  });

  it("pressing_start_again_while_it_asks_does_nothing", async () => {
    const answer = holdList();
    const shell = await ready();
    startButton(shell).click();
    startButton(shell).click();
    await settle();
    startButton(shell).click();
    await settle();
    expect(tauri.count("listappstoclose"), "it asks once").toBe(1);
    expect(tauri.count("startsession")).toBe(0);

    answer([]);
    await waitFor(() => {
      expect(tauri.count("startsession")).toBe(1);
    });
    await settle();
    expect(tauri.count("startsession"), "and starts once").toBe(1);
  });

  it("a_session_started_elsewhere_closes_the_warning", async () => {
    const shell = await ready();
    await pressStart(shell);

    for (const state of [RUNNING_STATES.focus, IDLE_STATE]) {
      tauri.on("getstate", () => state);
      tauri.emit({ type: "state_changed", state });
      await waitFor(() => {
        expect(openDialogs(), `while ${state.phase}`).toEqual([]);
        expect(enabledStartButtons(shell)).toHaveLength(
          state.phase === "idle" ? 1 : 0,
        );
      });
    }
    await settle();
    expect(openDialogs(), "it doesn't come back afterwards").toEqual([]);
    expect(tauri.count("startsession")).toBe(0);
  });
});

/** Checks the strict confirmation's box, confirms, and checks what is sent. */
async function confirmStrict(dialog: HTMLElement): Promise<void> {
  const box = controlsIn(dialog).find(
    (control) => control.getAttribute("role") === "checkbox",
  );
  expect(box, "the strict confirmation has its checkbox").toBeDefined();
  box?.click();
  const name = /^Start strict session$/;
  await waitFor(() => {
    expect(isDisabled(button(dialog, name))).toBe(false);
  });
  button(dialog, name).click();
  await waitFor(() => {
    expect(tauri.argsOf("startsession")).toEqual([
      { ...FREE_START, lock: { kind: "until_timer_ends" } },
    ]);
    expect(openDialogs(), "no other dialog follows").toEqual([]);
  });
}

describe("starting in strict mode (T-6.18)", () => {
  it("the_strict_confirmation_lists_the_open_apps", async () => {
    const shell = await ready();
    strictSwitch(shell).click();
    await settle();
    const dialog = await pressStart(shell);

    await waitFor(() => {
      expectNotice(dialog);
    });
    expect(tauri.argsOf("listappstoclose")).toEqual([{ blocklistId: "work" }]);
    await confirmStrict(dialog);
  });

  it("the_strict_confirmation_works_while_the_list_loads_and_when_it_fails", async () => {
    for (const list of [
      () => new Promise<string[]>(() => {}),
      () => Promise.reject({ code: "internal" }),
    ]) {
      tauri.reset();
      serveService();
      tauri.on("listappstoclose", list);
      const shell = await ready();
      strictSwitch(shell).click();
      await settle();
      const dialog = await pressStart(shell);

      await waitFor(() => {
        expect(tauri.count("listappstoclose"), "it asked").toBeGreaterThan(0);
      });
      expect(readableText(dialog), "no notice").not.toMatch(TEXTS.en.unsaved);
      await confirmStrict(dialog);
      cleanupShell();
    }
  });
});

describe("language (T-6.18)", () => {
  it("the_warning_reads_in_spanish", async () => {
    const shell = await ready("es");
    const dialog = await pressStart(shell, "es");

    expect(labelOf(dialog)).toBe(TEXTS.es.title);
    expectNotice(dialog, "es");
    button(dialog, TEXTS.es.cancel);
    button(dialog, TEXTS.es.confirm);

    expect(readableText(dialog), "no English and no message key").not.toMatch(
      /\b(?:apps will|without|saving|start|cancel)\b|\b[a-z]+\.[a-z][a-zA-Z]+\b/i,
    );
  });
});
