// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.6, "Strict-session confirmation (`AlertDialog`)
// with summary and end time". Test depth: standard. Criteria from the
// task's brief (numbered as there), the MVP mockup
// docs/assets/mockups/02-strict-confirmation.png and issue #198 (the end
// time is an estimate: pauses and sleep don't count):
//
//  - AC-1 with strict on, Start is usable (no "not yet" guard) and opens an
//    alert dialog instead of starting; opening it sends nothing
//      with_strict_on_start_is_usable_and_opens_a_confirmation_instead_of_starting
//  - AC-2 the dialog says what can't be undone: the cycles, no stop, pause
//    or edit of the chosen blocklist (named), and that closing the app or
//    restarting the PC doesn't end the session
//      the_confirmation_names_the_cycles_the_chosen_blocklist_and_what_cant_be_undone
//  - AC-3 summary: the end time as an estimate, the total length (as the
//    idle page computes it) and "N sites · M apps" from get_blocklist; if
//    the blocklist can't be read, the dialog still works with no counts
//      the_confirmation_shows_the_approximate_end_the_total_length_and_what_gets_blocked
//      the_confirmation_still_works_without_counts_when_the_blocklist_cant_be_loaded
//  - AC-4 an acknowledgment checkbox, unchecked on every opening; the
//    confirm action can't start the session until it is checked
//      the_session_cannot_start_until_the_acknowledgment_is_checked
//      the_acknowledgment_is_unchecked_every_time_the_dialog_opens
//  - AC-5 confirming sends one start_session with the chosen blocklist, the
//    preset's four fields and `until_timer_ends`; a double activation sends
//    one; success closes the dialog; a failure shows the translated start
//    error and is not retried on its own
//      confirming_sends_one_strict_start_session_and_closes_the_dialog
//      a_double_confirmation_sends_one_request
//      a_failed_strict_start_shows_the_start_error_and_is_not_retried
//  - AC-6 Cancel and Escape close the dialog, send nothing, keep strict on
//      cancel_and_escape_close_the_dialog_send_nothing_and_keep_strict_on
//  - AC-7 with strict off, Start sends `lock: none` at once, with no dialog
//      with_strict_off_start_sends_no_lock_without_a_dialog
//  - AC-8 en and es, Spanish "a la 1:05", accessible name, description and
//    focus inside the dialog
//      the_confirmation_reads_in_spanish_with_no_missing_translation
//      the_spanish_end_time_takes_la_at_one_oclock
//      the_dialog_has_a_name_and_a_description_and_takes_focus
//
// Not covered here: closing the dialog by clicking outside it (AC-6) needs
// real pointer events, which jsdom doesn't give overlays; it is checked in
// the running app. The mockup's "Browsers without the extension" row is out
// of scope (F4).
//
// The dialog is the one visible element with role `alertdialog`, wherever
// it is rendered (a portal puts it outside <main>). A disabled control is
// `disabled` or `aria-disabled="true"`.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  cleanupShell,
  mainArea,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  CLASSIC,
  CUSTOM,
  blocklistSelect,
  choose,
  controlsIn,
  controlsNamed,
  cyclesPattern,
  enabledStartButtons,
  isDisabled,
  isOn,
  labelOf,
  readableText,
  serveService,
  settle,
  snapshotText,
  startButton,
  strictSwitch,
  textAddedSince,
  tidy,
  type Preset,
} from "./support/t3-4-timer";
import { NOW, freezeClock } from "./support/t3-5-session";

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

/** What each blocklist blocks: Work 2 sites · 1 app, Social 7 sites · 3 apps. */
const TARGETS: Record<string, unknown[]> = {
  work: [
    { kind: "site", pattern: "youtube.com" },
    { kind: "site", pattern: "*.reddit.com" },
    { kind: "app", name: "Discord", ids: { windows_exe: "Discord.exe" } },
  ],
  social: [
    ...[
      "facebook.com",
      "*.instagram.com",
      "x.com",
      "tiktok.com",
      "*.reddit.com",
      "linkedin.com",
      "news.ycombinator.com",
    ].map((pattern) => ({ kind: "site", pattern })),
    ...["Discord", "Slack", "Telegram"].map((name) => ({
      kind: "app",
      name,
      ids: { windows_exe: `${name}.exe` },
    })),
  ],
};

/** The dialog's controls, in each language. */
const DIALOG = {
  en: {
    confirm: /\bstart\b.*\bstrict\b|\bstrict\b.*\bstart\b/i,
    cancel: /\bcancel\b/i,
    acknowledge: /\bunderstand\b/i,
  },
  es: {
    confirm: /\biniciar\b.*\bestricta\b/i,
    cancel: /\bcancelar\b/i,
    acknowledge: /\bentiendo\b/i,
  },
} as const satisfies Record<Locale, Record<string, RegExp>>;

/** Words that make a time read as an estimate. */
const APPROXIMATE = {
  en: /\b(?:about|around|approx\w*|roughly|estimated)\b|~|≈/i,
  es: /\b(?:hacia|sobre|alrededor|aproximad\w*|estimad\w*)\b|~|≈/i,
} as const satisfies Record<Locale, RegExp>;

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.useRealTimers();
  vi.clearAllMocks();
});

/** Serves the page, with get_blocklist answering each list's targets. */
function serve(defaultPreset: Preset = CLASSIC): void {
  serveService({ defaultPreset });
  tauri.on("getblocklist", (args) => {
    const id = typeof args?.id === "string" ? args.id : "";
    return {
      id,
      name: id === "social" ? "Social" : "Work",
      color: "#3366ff",
      targets: TARGETS[id] ?? [],
      // Exceptions are not blocked, so they are not counted.
      exceptions: ["music.youtube.com", "old.reddit.com"],
      block_during_breaks: false,
    };
  });
}

/** Mounts the page, turns strict on and waits until Start can be pressed. */
async function strictReady(locale: Locale = "en"): Promise<Shell> {
  const shell = await mountShell({ locale });
  await eventually(() => {
    expect(enabledStartButtons(shell, locale)).toHaveLength(1);
  });
  strictSwitch(shell, locale).click();
  await settle();
  await eventually(() => {
    expect(isOn(strictSwitch(shell, locale))).toBe(true);
  });
  return shell;
}

/** The open alert dialogs. */
function openDialogs(): HTMLElement[] {
  return [
    ...document.querySelectorAll<HTMLElement>('[role="alertdialog"]'),
  ].filter(
    (dialog) =>
      dialog.getAttribute("data-state") !== "closed" &&
      readableText(dialog) !== "",
  );
}

/** Presses Start and waits for the one confirmation dialog. */
async function openConfirmation(
  shell: Shell,
  locale: Locale = "en",
): Promise<HTMLElement> {
  startButton(shell, locale).click();
  let dialog: HTMLElement | undefined;
  await eventually(() => {
    const open = openDialogs();
    expect(open, "Start opens one alert dialog").toHaveLength(1);
    dialog = open[0];
  });
  await settle();
  return dialog as HTMLElement;
}

function inDialog(dialog: HTMLElement, name: RegExp): HTMLElement {
  const found = controlsNamed(dialog, "button", name);
  expect(found, `the dialog has one button named ${String(name)}`).toHaveLength(
    1,
  );
  return found[0];
}

function checkbox(dialog: HTMLElement, locale: Locale = "en"): HTMLElement {
  const found = controlsIn(dialog).filter(
    (control) =>
      control.getAttribute("role") === "checkbox" ||
      (control instanceof HTMLInputElement && control.type === "checkbox"),
  );
  expect(found, "the dialog has one checkbox").toHaveLength(1);
  expect(labelOf(found[0])).toMatch(DIALOG[locale].acknowledge);
  return found[0];
}

/** Checks the acknowledgment box and confirms. */
async function acknowledgeAndConfirm(dialog: HTMLElement): Promise<void> {
  checkbox(dialog).click();
  await settle();
  await eventually(() => {
    expect(isOn(checkbox(dialog))).toBe(true);
    expect(isDisabled(inDialog(dialog, DIALOG.en.confirm))).toBe(false);
  });
  inDialog(dialog, DIALOG.en.confirm).click();
  await settle();
}

/** The commands sent since `from` that are not reads. */
function writesSince(from: number): string[] {
  return tauri.calls
    .slice(from)
    .map((call) => call.command)
    .filter((command) => !/^(?:get|list)_/.test(command));
}

function pressEscape(): void {
  const target = document.activeElement ?? document.body;
  for (const type of ["keydown", "keyup"]) {
    target.dispatchEvent(
      new KeyboardEvent(type, {
        key: "Escape",
        bubbles: true,
        cancelable: true,
      }),
    );
  }
}

/** Checks that `time` shows in `text` with a word that makes it approximate. */
function expectApproximate(text: string, time: RegExp, locale: Locale): void {
  const match = time.exec(text);
  expect(match, `the end time ${String(time)} is shown in: ${text}`).not.toBe(
    null,
  );
  const index = (match as RegExpExecArray).index;
  const around = text.slice(Math.max(0, index - 40), index + 20);
  expect(around, "the end time reads as an estimate (#198)").toMatch(
    APPROXIMATE[locale],
  );
}

describe("opening the confirmation (T-3.6)", () => {
  it("with_strict_on_start_is_usable_and_opens_a_confirmation_instead_of_starting", async () => {
    serve();
    const shell = await strictReady();

    expect(isDisabled(startButton(shell)), "Start is usable in strict").toBe(
      false,
    );
    expect(readableText(mainArea(shell))).not.toMatch(
      /isn't available yet|not available yet|turn strict mode off/i,
    );
    const before = tauri.calls.length;

    await openConfirmation(shell);

    expect(tauri.count("startsession")).toBe(0);
    expect(writesSince(before), "opening the dialog sends nothing").toEqual([]);
  });

  it("the_confirmation_names_the_cycles_the_chosen_blocklist_and_what_cant_be_undone", async () => {
    serve();
    const shell = await strictReady();
    await choose(blocklistSelect(shell), /\bSocial\b/);

    const text = readableText(await openConfirmation(shell));

    expect(text).toMatch(cyclesPattern(CLASSIC.cycles));
    for (const word of [/\bstop\b/i, /\bpause\b/i, /\bedit\b/i]) {
      expect(text, `says it can't ${String(word)}`).toMatch(word);
    }
    expect(text, "names the chosen blocklist").toContain("Social");
    expect(text).not.toContain("Work");
    expect(text, "closing the app doesn't end it").toMatch(
      /\bclos(?:e|ing)\b/i,
    );
    expect(text, "restarting the PC doesn't end it").toMatch(/\brestart/i);
  });
});

describe("the summary (T-3.6)", () => {
  it("the_confirmation_shows_the_approximate_end_the_total_length_and_what_gets_blocked", async () => {
    freezeClock(NOW);
    serve();
    const shell = await strictReady();
    await choose(blocklistSelect(shell), /\bSocial\b/);
    const dialog = await openConfirmation(shell);

    await eventually(() => {
      const text = readableText(dialog);
      // 12:00 + 4 × 25 + 3 × 5 + 15 = 130 min, as on the idle page.
      expectApproximate(text, /\b2:10\s*PM\b/i, "en");
      expect(text).toMatch(/\b2\s*h\s*10\s*min\b/);
      expect(text, "7 sites; exceptions don't count").toMatch(/\b7\s*sites\b/i);
      expect(text).toMatch(/\b3\s*apps\b/i);
    });
    expect(tauri.argsOf("getblocklist")).toContainEqual({ id: "social" });
  });

  it("the_confirmation_still_works_without_counts_when_the_blocklist_cant_be_loaded", async () => {
    freezeClock(NOW);
    serve();
    tauri.on("getblocklist", () => Promise.reject({ code: "internal" }));
    const shell = await strictReady();
    const dialog = await openConfirmation(shell);

    await eventually(() => {
      expect(tauri.count("getblocklist")).toBeGreaterThan(0);
    });
    await settle();
    const text = readableText(dialog);
    expectApproximate(text, /\b2:10\s*PM\b/i, "en");
    expect(text).toMatch(/\b2\s*h\s*10\s*min\b/);
    expect(text, "no made-up count").not.toMatch(/\b\d+\s*(?:sites?|apps?)\b/i);

    await acknowledgeAndConfirm(dialog);
    await eventually(() => {
      expect(tauri.argsOf("startsession")).toEqual([
        {
          blocklistId: "work",
          preset: CLASSIC,
          lock: { kind: "until_timer_ends" },
        },
      ]);
    });
  });
});

describe("the acknowledgment (T-3.6)", () => {
  it("the_session_cannot_start_until_the_acknowledgment_is_checked", async () => {
    serve();
    const shell = await strictReady();
    const dialog = await openConfirmation(shell);

    expect(isOn(checkbox(dialog))).toBe(false);
    const confirm = inDialog(dialog, DIALOG.en.confirm);
    expect(isDisabled(confirm), "confirm waits for the box").toBe(true);
    confirm.click();
    await settle();
    expect(tauri.count("startsession")).toBe(0);

    await acknowledgeAndConfirm(dialog);
    await eventually(() => {
      expect(tauri.count("startsession")).toBe(1);
    });
  });

  it("the_acknowledgment_is_unchecked_every_time_the_dialog_opens", async () => {
    serve();
    const shell = await strictReady();
    const first = await openConfirmation(shell);
    checkbox(first).click();
    await eventually(() => {
      expect(isOn(checkbox(first))).toBe(true);
    });

    inDialog(first, DIALOG.en.cancel).click();
    await eventually(() => {
      expect(openDialogs()).toEqual([]);
      expect(enabledStartButtons(shell)).toHaveLength(1);
    });

    const second = await openConfirmation(shell);
    expect(isOn(checkbox(second)), "unchecked again").toBe(false);
    expect(isDisabled(inDialog(second, DIALOG.en.confirm))).toBe(true);
  });
});

describe("confirming (T-3.6)", () => {
  it("confirming_sends_one_strict_start_session_and_closes_the_dialog", async () => {
    serve(CUSTOM);
    const shell = await strictReady();
    await choose(blocklistSelect(shell), /\bSocial\b/);
    const dialog = await openConfirmation(shell);

    await acknowledgeAndConfirm(dialog);

    await eventually(() => {
      expect(openDialogs(), "success closes the dialog").toEqual([]);
    });
    expect(tauri.argsOf("startsession")).toEqual([
      {
        blocklistId: "social",
        preset: CUSTOM,
        lock: { kind: "until_timer_ends" },
      },
    ]);
  });

  it("a_double_confirmation_sends_one_request", async () => {
    serve();
    let release: (value: null) => void = () => {};
    tauri.on(
      "startsession",
      () =>
        new Promise<null>((resolve) => {
          release = resolve;
        }),
    );
    const shell = await strictReady();
    const dialog = await openConfirmation(shell);
    checkbox(dialog).click();
    await eventually(() => {
      expect(isDisabled(inDialog(dialog, DIALOG.en.confirm))).toBe(false);
    });

    const confirm = inDialog(dialog, DIALOG.en.confirm);
    confirm.click();
    confirm.click();
    await settle();
    for (const open of openDialogs()) {
      for (const again of controlsNamed(open, "button", DIALOG.en.confirm)) {
        again.click();
      }
    }
    await settle();
    expect(tauri.count("startsession")).toBe(1);

    release(null);
    await eventually(() => {
      expect(openDialogs()).toEqual([]);
    });
    expect(tauri.count("startsession")).toBe(1);
  });

  it("a_failed_strict_start_shows_the_start_error_and_is_not_retried", async () => {
    serve();
    tauri.on("startsession", () =>
      Promise.reject({ code: "service_unavailable" }),
    );
    const shell = await strictReady();
    const dialog = await openConfirmation(shell);
    const before = snapshotText();

    await acknowledgeAndConfirm(dialog);

    let message = "";
    await eventually(() => {
      message = textAddedSince(before);
      expect(message, "a failed start says so").toMatch(/service/i);
    });
    expect(message, "translated text, not the code").not.toMatch(
      /service_unavailable|\[object|undefined|\{/,
    );
    await new Promise((resolve) => setTimeout(resolve, 100));
    await settle();
    expect(tauri.count("startsession"), "no automatic retry").toBe(1);
  });
});

describe("cancelling, and starting without strict (T-3.6)", () => {
  it("cancel_and_escape_close_the_dialog_send_nothing_and_keep_strict_on", async () => {
    serve();
    const shell = await strictReady();
    const before = tauri.calls.length;

    for (const how of ["Cancel", "Escape"] as const) {
      const dialog = await openConfirmation(shell);
      checkbox(dialog).click();
      await settle();
      if (how === "Cancel") inDialog(dialog, DIALOG.en.cancel).click();
      else pressEscape();

      await eventually(() => {
        expect(openDialogs(), `${how} closes the dialog`).toEqual([]);
        expect(isOn(strictSwitch(shell)), `strict stays on (${how})`).toBe(
          true,
        );
      });
    }
    await settle();
    expect(writesSince(before), "nothing was sent").toEqual([]);
  });

  it("with_strict_off_start_sends_no_lock_without_a_dialog", async () => {
    serve();
    const shell = await mountShell();
    await eventually(() => {
      expect(enabledStartButtons(shell)).toHaveLength(1);
    });

    startButton(shell).click();

    await eventually(() => {
      expect(tauri.argsOf("startsession")).toEqual([
        { blocklistId: "work", preset: CLASSIC, lock: { kind: "none" } },
      ]);
    });
    expect(openDialogs(), "no confirmation without strict").toEqual([]);
  });
});

describe("language and accessibility (T-3.6)", () => {
  it("the_confirmation_reads_in_spanish_with_no_missing_translation", async () => {
    freezeClock(NOW);
    serve();
    const shell = await strictReady("es");
    const dialog = await openConfirmation(shell, "es");

    await eventually(() => {
      const text = readableText(dialog);
      expect(text).toMatch(cyclesPattern(CLASSIC.cycles, "es"));
      for (const word of [/\bdetener\b/i, /\bpausar\b/i, /\beditar\b/i]) {
        expect(text).toMatch(word);
      }
      expect(text).toContain("Work");
      expect(text).toMatch(/\bcerrar\b/i);
      expect(text).toMatch(/\breiniciar\b/i);
      expectApproximate(text, /\blas 14:10\b/, "es");
      expect(text).toMatch(/\b2\s*h\s*10\s*min\b/);
      expect(text).toMatch(/\b2\s*sitios\s*·\s*1\s*apps?\b/i);
      expect(text, "no English").not.toMatch(
        /\b(?:cycles?|stop|pause|about|sites|cancel|understand)\b/i,
      );
      expect(text, "no message key").not.toMatch(/\b[a-z]+\.[a-z][a-zA-Z]+\b/);
    });
    inDialog(dialog, DIALOG.es.confirm);
    inDialog(dialog, DIALOG.es.cancel);
    checkbox(dialog, "es");
  });

  it("the_spanish_end_time_takes_la_at_one_oclock", async () => {
    // 22:55 + 130 min is 1:05 the next day.
    freezeClock(new Date(2026, 11, 14, 22, 55, 0));
    serve();
    const shell = await strictReady("es");
    const dialog = await openConfirmation(shell, "es");

    await eventually(() => {
      const text = readableText(dialog);
      expect(text).toMatch(/\bla 1:05\b/);
      expect(text).not.toMatch(/\blas 1:05\b/);
    });
  });

  it("the_dialog_has_a_name_and_a_description_and_takes_focus", async () => {
    serve();
    const shell = await strictReady();
    const dialog = await openConfirmation(shell);

    expect(labelOf(dialog), "the dialog's name").toMatch(/\bstrict\b/i);
    const described = (dialog.getAttribute("aria-describedby") ?? "")
      .split(/\s+/)
      .filter((id) => id !== "")
      .map((id) => tidy(document.getElementById(id)?.textContent ?? ""))
      .join(" ");
    expect(described, "the dialog's description").not.toBe("");
    await eventually(() => {
      expect(
        dialog.contains(document.activeElement),
        "focus moves into the dialog",
      ).toBe(true);
    });
  });
});
