// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.4, "**Timer** page (idle): `TimerRing`, preset
// select, blocklist select, strict switch, Start": when the page offers
// Start, and what Start sends. Criteria from the task line, AGENTS.md (no
// request carries a time; the UI is untrusted), docs/architecture.md ("IPC
// protocol": `StartSession { blocklist_id, preset, lock }`) and the scope
// decisions taken for this task (numbered as in the task's brief):
//
//  - AC-1 the idle controls (ring, selects, strict switch, Start) are shown
//    when the session's phase is `idle`; while a session runs, in any phase,
//    paused or not, or while its state is unknown, Start is never offered
//      the_idle_controls_are_shown_when_no_session_is_running
//      start_is_not_offered_while_a_session_is_running
//      start_is_not_offered_while_the_session_state_is_unknown
//      start_is_offered_again_when_the_session_ends
//      start_is_withdrawn_when_a_session_starts_elsewhere
//  - AC-8 with strict off, Start sends start_session once with
//    `{ blocklistId, preset, lock: { kind: "none" } }` and nothing else (no
//    time), then the page shows the new state; a second press while the
//    first is pending sends nothing; a failure shows a translated message
//    that tells `service_unavailable` from other errors, and the page stays
//    usable. With strict on, T-3.4 sends no start_session at all: a strict
//    start needs the confirmation of T-3.6, which doesn't exist yet
//      start_sends_one_start_session_with_the_blocklist_preset_and_no_lock
//      start_sends_the_default_preset_unchanged
//      start_sends_the_preset_and_blocklist_chosen_in_the_selects
//      start_cannot_be_sent_twice_while_pending
//      after_starting_the_page_shows_the_new_session_state
//      a_failed_start_because_the_service_is_unavailable_says_so
//      other_start_failures_show_a_different_message
//      the_page_stays_usable_after_a_failed_start
//      with_strict_on_start_sends_no_start_session
//
// "Start is offered" means a Start button a person can press: present and
// neither `disabled` nor `aria-disabled="true"`. A failure message may be a
// toast (shadcn-vue's Sonner) or text on the page: the tests look for the
// text that appears anywhere in the document.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  FOCUS_STATE,
  IDLE_STATE,
  eventually,
  tauri,
} from "./support/t3-2-tauri-fake";
import {
  cleanupShell,
  mainArea,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  CLASSIC,
  CUSTOM,
  NAMES,
  RUNNING_STATES,
  blocklistSelect,
  choose,
  controlsNamed,
  enabledStartButtons,
  isDisabled,
  presetSelect,
  serveService,
  settle,
  snapshotText,
  startButton,
  strictSwitch,
  textAddedSince,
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

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.clearAllMocks();
});

/** Starts the page and waits until Start can be pressed. */
async function readyToStart(): Promise<Shell> {
  const shell = await mountShell();
  await eventually(() => {
    expect(enabledStartButtons(shell)).toHaveLength(1);
  });
  return shell;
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

/**
 * Starts the page, makes start_session fail with `code`, presses Start and
 * returns the text that appeared once the page is ready again.
 */
async function failStart(
  code: string,
): Promise<{ shell: Shell; message: string }> {
  serveService();
  tauri.on("startsession", () => Promise.reject({ code }));
  const shell = await readyToStart();
  const before = snapshotText();

  startButton(shell).click();

  let message = "";
  await eventually(() => {
    expect(tauri.count("startsession")).toBe(1);
    expect(
      enabledStartButtons(shell),
      "Start can be pressed again after a failure",
    ).toHaveLength(1);
    message = textAddedSince(before);
    expect(message, `a failed start (${code}) should say so`).not.toBe("");
  });
  return { shell, message };
}

describe("when Start is offered (T-3.4)", () => {
  it("the_idle_controls_are_shown_when_no_session_is_running", async () => {
    serveService({ state: IDLE_STATE });
    const shell = await mountShell();

    await eventually(() => {
      presetSelect(shell);
      blocklistSelect(shell);
      strictSwitch(shell);
      expect(isDisabled(startButton(shell))).toBe(false);
    });
  });

  it("start_is_not_offered_while_a_session_is_running", async () => {
    for (const [name, state] of Object.entries(RUNNING_STATES)) {
      tauri.reset();
      serveService({ state });
      const shell = await mountShell();
      await settle();
      expect(tauri.count("getstate"), name).toBeGreaterThan(0);

      expect(
        enabledStartButtons(shell),
        `no Start while a session runs (${name})`,
      ).toEqual([]);
      await pressEveryStart(shell);
      expect(tauri.count("startsession"), name).toBe(0);
      cleanupShell();
    }
  });

  it("start_is_not_offered_while_the_session_state_is_unknown", async () => {
    serveService();
    tauri.on("getstate", () => new Promise<never>(() => {}));
    const loading = await mountShell();
    await settle();

    expect(
      enabledStartButtons(loading),
      "no Start before the service has said no session runs",
    ).toEqual([]);
    cleanupShell();

    tauri.reset();
    serveService();
    tauri.on("getstate", () => Promise.reject({ code: "service_unavailable" }));
    const failed = await mountShell();
    await settle();

    expect(
      enabledStartButtons(failed),
      "no Start when the state could not be read",
    ).toEqual([]);
    await pressEveryStart(failed);
    expect(tauri.count("startsession")).toBe(0);
  });

  it("start_is_offered_again_when_the_session_ends", async () => {
    serveService({ state: FOCUS_STATE });
    const shell = await mountShell();
    await settle();
    expect(enabledStartButtons(shell)).toEqual([]);

    tauri.on("getstate", () => IDLE_STATE);
    tauri.emit({ type: "state_changed", state: IDLE_STATE });

    await eventually(() => {
      expect(enabledStartButtons(shell)).toHaveLength(1);
      presetSelect(shell);
    });
  });

  it("start_is_withdrawn_when_a_session_starts_elsewhere", async () => {
    serveService();
    const shell = await readyToStart();

    // The tray (T-3.11) or another window could start a session.
    tauri.on("getstate", () => RUNNING_STATES.focus);
    tauri.emit({ type: "state_changed", state: RUNNING_STATES.focus });

    await eventually(() => {
      expect(enabledStartButtons(shell)).toEqual([]);
    });
  });
});

describe("what Start sends (T-3.4)", () => {
  it("start_sends_one_start_session_with_the_blocklist_preset_and_no_lock", async () => {
    serveService({ defaultPreset: CLASSIC });
    const shell = await readyToStart();

    startButton(shell).click();
    await settle();

    await eventually(() => {
      expect(tauri.count("startsession")).toBe(1);
    });
    expect(
      tauri.argsOf("startsession")[0],
      "exactly these arguments: no time, no other field",
    ).toEqual({
      blocklistId: "work",
      preset: CLASSIC,
      lock: { kind: "none" },
    });
    expect(tauri.count("updatesettings")).toBe(0);
  });

  it("start_sends_the_default_preset_unchanged", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await readyToStart();

    startButton(shell).click();
    await settle();

    await eventually(() => {
      expect(tauri.argsOf("startsession")).toEqual([
        { blocklistId: "work", preset: CUSTOM, lock: { kind: "none" } },
      ]);
    });
  });

  it("start_sends_the_preset_and_blocklist_chosen_in_the_selects", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await readyToStart();
    await choose(presetSelect(shell), /\bclassic\b/i);
    await choose(blocklistSelect(shell), /\bSocial\b/);

    startButton(shell).click();
    await settle();

    await eventually(() => {
      expect(tauri.argsOf("startsession")).toEqual([
        { blocklistId: "social", preset: CLASSIC, lock: { kind: "none" } },
      ]);
    });
  });

  it("start_cannot_be_sent_twice_while_pending", async () => {
    serveService();
    let release: (value: null) => void = () => {};
    tauri.on(
      "startsession",
      () =>
        new Promise<null>((resolve) => {
          release = resolve;
        }),
    );
    const shell = await readyToStart();
    const button = startButton(shell);

    button.click();
    await settle();

    expect(
      enabledStartButtons(shell),
      "Start is disabled while the request is pending",
    ).toEqual([]);
    button.click();
    button.click();
    await pressEveryStart(shell);
    expect(tauri.count("startsession")).toBe(1);

    release(null);
    await settle();
    expect(tauri.count("startsession")).toBe(1);
  });

  it("after_starting_the_page_shows_the_new_session_state", async () => {
    serveService();
    tauri.on("startsession", () => {
      // The service has started the session; no event is sent, so the page
      // must ask for the state itself.
      tauri.on("getstate", () => RUNNING_STATES.focus);
      return null;
    });
    const shell = await readyToStart();
    const reads = tauri.count("getstate");

    startButton(shell).click();

    await eventually(() => {
      expect(tauri.count("getstate")).toBeGreaterThan(reads);
      expect(
        enabledStartButtons(shell),
        "the running session replaces the idle page",
      ).toEqual([]);
    });
  });

  it("a_failed_start_because_the_service_is_unavailable_says_so", async () => {
    const { message } = await failStart("service_unavailable");

    expect(message, "the message is about the service").toMatch(/service/i);
    expect(
      message,
      "the message is translated text, not the error code",
    ).not.toMatch(/service_unavailable|\[object|undefined|\{/);
  });

  it("other_start_failures_show_a_different_message", async () => {
    const unavailable = (await failStart("service_unavailable")).message;
    cleanupShell();
    tauri.reset();

    const internal = (await failStart("internal")).message;

    expect(internal).not.toMatch(/\[object|undefined|\{/);
    expect(
      internal,
      "an error of the service reads differently from an unavailable service",
    ).not.toBe(unavailable);
  });

  it("the_page_stays_usable_after_a_failed_start", async () => {
    const { shell } = await failStart("service_unavailable");
    tauri.on("startsession", () => null);

    startButton(shell).click();
    await settle();

    await eventually(() => {
      expect(tauri.count("startsession")).toBe(2);
    });
    expect(tauri.argsOf("startsession")[1]).toEqual({
      blocklistId: "work",
      preset: CLASSIC,
      lock: { kind: "none" },
    });
  });

  it("with_strict_on_start_sends_no_start_session", async () => {
    serveService();
    const shell = await readyToStart();

    strictSwitch(shell).click();
    await settle();
    await pressEveryStart(shell);
    await new Promise((resolve) => setTimeout(resolve, 50));
    await settle();

    expect(
      tauri.count("startsession"),
      "a strict session can't be undone, so it waits for the confirmation of T-3.6",
    ).toBe(0);

    strictSwitch(shell).click();
    await settle();
    await eventually(() => {
      expect(enabledStartButtons(shell)).toHaveLength(1);
    });
    startButton(shell).click();
    await settle();

    await eventually(() => {
      expect(tauri.argsOf("startsession")).toEqual([
        { blocklistId: "work", preset: CLASSIC, lock: { kind: "none" } },
      ]);
    });
  });
});
