// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.5, "**Active session** page: remaining time,
// phase, cycle, `StrictLockBanner`, disabled Stop with explanation, blocks
// this session". Test depth: standard. Criteria from the task's brief
// (numbered as there), docs/architecture.md ("Session state") and the MVP
// mockup docs/assets/mockups/03-active-session.png:
//
//  - AC-1 the `/timer` route's TimerPage shows the active view whenever the
//    service's phase isn't `idle`, and the idle controls again when it is
//      the_timer_route_shows_the_running_session_instead_of_the_idle_controls
//  - AC-2 the phase's remaining time (a local 1 s countdown, not while
//    paused, never below 00:00, replaced by the service's value on every
//    `state_changed`), the phase, "cycle c of N" (N = preset.cycles) and
//    the next phase with its length
//      the_page_shows_the_phase_time_phase_cycle_of_total_and_next_phase
//      the_phase_time_counts_down_and_takes_the_services_value_on_every_state_change
//      a_paused_session_does_not_count_down
//      the_count_stops_at_00_00_and_asks_the_service_for_the_new_phase (+AC-3)
//  - AC-3 while a session runs, state and block events are fetched again
//    periodically (within 30 s) and when the count reaches 00:00
//      while_a_session_runs_the_page_reads_the_state_and_attempts_again
//  - AC-4 strict (`until_timer_ends`): StrictLockBanner with the estimated
//    end ("about …", from session_remaining_ms); Pause, Stop and Skip shown
//    but disabled, pointing at visible explanation text, sending nothing;
//    whether Stop works depends only on the service's lock
//      a_strict_session_shows_the_lock_banner_with_the_estimated_end
//      in_a_strict_session_pause_stop_and_skip_are_disabled_explained_and_send_nothing
//      whether_stop_works_follows_only_the_services_lock
//  - AC-5 no lock: Pause, Resume, Stop (no confirmation) and Skip break send
//    their one request per press; a refusal shows a translated error and
//    the state is read again. `random_text`: Pause works, Stop is disabled
//    with a visible "not available yet" text, no banner
//      pause_resume_and_stop_send_one_request_each_without_confirmation
//      skip_break_sends_skip_break_during_a_break
//      a_second_press_while_the_first_is_pending_sends_nothing
//      a_refused_request_shows_a_translated_error_and_reads_the_state_again
//      a_random_text_session_can_be_paused_but_not_stopped_yet
//  - AC-6 "Blocking now": the session blocklist's targets (get_blocklist),
//    the first N then "+K more"; "This session": attempts since the start
//    (at_unix_ms >= started_at_unix_ms), newest first, with a count, label
//    and local time, new ones added live on `target_blocked`; all as text
//      blocking_now_lists_the_session_blocklists_targets
//      a_long_blocklist_shows_its_first_targets_then_how_many_more
//      this_session_lists_attempts_since_it_started_newest_first
//      a_new_attempt_appears_first_as_it_happens
//      targets_and_attempts_are_shown_as_text_not_markup
//  - AC-7 a running state without preset / started_at / session_remaining,
//    or with session_remaining_ms < remaining_ms, still shows the phase time
//    and hides the total cycles and the estimated end, without unlocking
//      a_state_without_the_session_fields_still_shows_the_phase_time
//      a_session_time_shorter_than_the_phase_time_shows_no_estimated_end
//
// AC-8 (both languages, contrast) is in t3-5-i18n-contrast.spec.ts.
//
// Decisions (QA): the English wording is "Cycle 2 of 4", "Next: Short break
// · 5 min", "about 1:30 PM", "+17 more" and "3 attempts"/"3 blocked
// attempts" (patterns, not exact strings); "Skip" names the skip-break
// button; a disabled control is `disabled` or `aria-disabled="true"`.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { IDLE_STATE, tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  cleanupShell,
  loadPage,
  mainArea,
  mountShell,
} from "./support/t3-3-shell";
import {
  controlsNamed,
  enabledStartButtons,
  isDisabled,
  readableText,
  snapshotText,
  strictSwitch,
  textAddedSince,
} from "./support/t3-4-timer";
import {
  BUTTONS,
  EARLIER_EVENT,
  FREE_BREAK,
  FREE_FOCUS,
  RANDOM_TEXT_FOCUS,
  SESSION_EVENTS,
  STRICT_FOCUS,
  WORK_TARGETS,
  at,
  bannersOf,
  buttonsNamed,
  expectExplainedDisabled,
  freezeClock,
  loadStrictLockBanner,
  passTime,
  screenText,
  serveSession,
  sessionCommandsSent,
  settle,
  theButton,
  timeOfDay,
  useFakeClock,
  waitFor,
  type BlockEvent,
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

const IDLE = {
  ...IDLE_STATE,
  preset: null,
  started_at_unix_ms: null,
  session_remaining_ms: null,
};
const EN = BUTTONS.en;
/** A time of day as English writes it, `1:30 PM`. */
const CLOCK_TIME = /\b\d{1,2}:\d{2}\s*[AP]M\b/i;

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.useRealTimers();
  vi.clearAllMocks();
});

function emitState(state: unknown): void {
  tauri.emit({ type: "state_changed", state });
}

async function mountSession(): Promise<Awaited<ReturnType<typeof mountShell>>> {
  const shell = await mountShell({ path: "/timer" });
  await waitFor(() => {
    expect(buttonsNamed(shell, EN.stop)).toHaveLength(1);
  });
  return shell;
}

describe("the active view on the Timer route (T-3.5, AC-1)", () => {
  it("the_timer_route_shows_the_running_session_instead_of_the_idle_controls", async () => {
    serveSession();
    const TimerPage = await loadPage(NAV_ITEMS[0]);
    const shell = await mountSession();

    expect(shell.router.currentRoute.value.path).toBe("/timer");
    expect(shell.wrapper.findComponent(TimerPage).exists()).toBe(true);
    expect(screenText(shell)).toContain("15:00");
    expect(controlsNamed(mainArea(shell), "button", /\bstart\b/i)).toEqual([]);

    emitState(IDLE);
    await waitFor(() => {
      expect(enabledStartButtons(shell)).toHaveLength(1);
      expect(buttonsNamed(shell, EN.stop)).toEqual([]);
    });

    emitState(FREE_FOCUS);
    await waitFor(() => {
      expect(buttonsNamed(shell, EN.stop)).toHaveLength(1);
      expect(enabledStartButtons(shell)).toEqual([]);
    });
  });
});

describe("time, phase and cycle (T-3.5, AC-2)", () => {
  it("the_page_shows_the_phase_time_phase_cycle_of_total_and_next_phase", async () => {
    freezeClock();
    serveSession();
    const shell = await mountSession();

    let text = screenText(shell);
    expect(text).toContain("15:00");
    expect(text).toMatch(/\bFocus\b/);
    expect(text).toMatch(/\bcycle 2 of 4\b/i);
    expect(text).toMatch(/\bnext\W+short break\W+5\s*min\b/i);

    emitState({ ...STRICT_FOCUS, cycle: 4, session_remaining_ms: 1_800_000 });
    await waitFor(() => {
      text = screenText(shell);
      expect(text).toMatch(/\bcycle 4 of 4\b/i);
      expect(text).toMatch(/\bnext\W+long break\W+15\s*min\b/i);
    });

    emitState(FREE_BREAK);
    await waitFor(() => {
      text = screenText(shell);
      expect(text).toContain("05:00");
      expect(text).toMatch(/\bshort break\b/i);
      expect(text).toMatch(/\bnext\W+focus\W+25\s*min\b/i);
    });
  });

  it("the_phase_time_counts_down_and_takes_the_services_value_on_every_state_change", async () => {
    useFakeClock();
    serveSession();
    const shell = await mountSession();
    expect(screenText(shell)).toContain("15:00");

    await passTime(3_000);
    expect(screenText(shell)).toContain("14:57");

    // The same value as before: the local count still gives way to it.
    emitState(STRICT_FOCUS);
    await waitFor(() => {
      expect(screenText(shell)).toContain("15:00");
      expect(screenText(shell)).not.toContain("14:57");
    });
  });

  it("a_paused_session_does_not_count_down", async () => {
    useFakeClock();
    serveSession({ state: { ...FREE_FOCUS, paused: true } });
    const shell = await mountShell({ path: "/timer" });
    await waitFor(() => {
      expect(screenText(shell)).toContain("15:00");
    });

    await passTime(5_000);

    expect(screenText(shell)).toContain("15:00");
    expect(screenText(shell)).not.toContain("14:55");
  });

  it("the_count_stops_at_00_00_and_asks_the_service_for_the_new_phase", async () => {
    useFakeClock();
    let answer: (state: unknown) => void = () => {};
    let calls = 0;
    serveSession();
    tauri.on("getstate", () => {
      calls += 1;
      if (calls === 1) return { ...STRICT_FOCUS, remaining_ms: 2_000 };
      return new Promise((resolve) => {
        answer = resolve;
      });
    });
    const shell = await mountSession();
    expect(screenText(shell)).toContain("00:02");

    await passTime(5_000);

    expect(screenText(shell)).toContain("00:00");
    expect(screenText(shell)).not.toMatch(/-\s*\d+:\d{2}/);
    expect(calls, "reaching 00:00 reads the state again").toBeGreaterThan(1);

    answer({ ...FREE_BREAK, lock: STRICT_FOCUS.lock });
    await waitFor(() => {
      expect(screenText(shell)).toContain("05:00");
    });
  });
});

describe("reading the session again (T-3.5, AC-3)", () => {
  it("while_a_session_runs_the_page_reads_the_state_and_attempts_again", async () => {
    useFakeClock();
    let state: unknown = STRICT_FOCUS;
    let events: BlockEvent[] = [...SESSION_EVENTS];
    serveSession({ state: () => state, events: () => events });
    const shell = await mountSession();
    const statesBefore = tauri.count("getstate");
    const eventsBefore = tauri.count("getblockevents");

    // A phase change and an attempt whose events were lost while the
    // subscription reconnected.
    state = { ...FREE_BREAK, lock: STRICT_FOCUS.lock };
    events = [
      { at_unix_ms: at(0.25), kind: "site", target: "lost.example" },
      ...SESSION_EVENTS,
    ];
    await passTime(30_000);

    expect(tauri.count("getstate")).toBeGreaterThan(statesBefore);
    expect(tauri.count("getblockevents")).toBeGreaterThan(eventsBefore);
    const text = screenText(shell);
    expect(text).toMatch(/\bnext\W+focus\W+25\s*min\b/i);
    expect(text).toContain("lost.example");
  });
});

describe("a strict session (T-3.5, AC-4)", () => {
  it("a_strict_session_shows_the_lock_banner_with_the_estimated_end", async () => {
    freezeClock();
    serveSession();
    const StrictLockBanner = await loadStrictLockBanner();
    const shell = await mountSession();

    const banners = bannersOf(shell, StrictLockBanner);
    expect(banners, "one StrictLockBanner on the page").toHaveLength(1);
    const banner = readableText(banners[0]);
    expect(banner).toMatch(/\bstrict\b/i);
    // 12:00 plus 90 minutes of active time: an estimate.
    expect(banner).toContain(`about ${timeOfDay(at(90))}`);
  });

  it("in_a_strict_session_pause_stop_and_skip_are_disabled_explained_and_send_nothing", async () => {
    serveSession();
    const shell = await mountSession();

    for (const [what, name] of [
      ["Pause", EN.pause],
      ["Stop", EN.stop],
    ] as const) {
      const button = theButton(shell, name);
      expectExplainedDisabled(shell, button, what);
      button.click();
    }
    await settle();
    expect(sessionCommandsSent()).toBe(0);

    emitState({ ...FREE_BREAK, lock: STRICT_FOCUS.lock });
    await waitFor(() => {
      expect(buttonsNamed(shell, EN.skip)).toHaveLength(1);
    });
    const skip = theButton(shell, EN.skip);
    expectExplainedDisabled(shell, skip, "Skip break");
    skip.click();
    await settle();
    expect(sessionCommandsSent()).toBe(0);
  });

  it("whether_stop_works_follows_only_the_services_lock", async () => {
    serveSession({ state: IDLE });
    const shell = await mountShell({ path: "/timer" });
    await waitFor(() => {
      strictSwitch(shell);
    });
    strictSwitch(shell).click();
    await waitFor(() => {
      expect(strictSwitch(shell).getAttribute("aria-checked")).toBe("true");
    });

    // The strict switch is on, but the session the service runs has no lock.
    emitState(FREE_FOCUS);
    await waitFor(() => {
      expect(buttonsNamed(shell, EN.stop)).toHaveLength(1);
    });
    const stop = theButton(shell, EN.stop);
    expect(isDisabled(stop)).toBe(false);
    stop.click();
    await waitFor(() => {
      expect(tauri.count("stopsession")).toBe(1);
    });
  });
});

describe("a session without a strict lock (T-3.5, AC-5)", () => {
  it("pause_resume_and_stop_send_one_request_each_without_confirmation", async () => {
    serveSession({ state: FREE_FOCUS });
    const shell = await mountSession();

    theButton(shell, EN.pause).click();
    await waitFor(() => {
      expect(tauri.count("pausesession")).toBe(1);
    });

    emitState({ ...FREE_FOCUS, paused: true });
    await waitFor(() => {
      expect(buttonsNamed(shell, EN.resume)).toHaveLength(1);
    });
    theButton(shell, EN.resume).click();
    await waitFor(() => {
      expect(tauri.count("resumesession")).toBe(1);
    });

    theButton(shell, EN.stop).click();
    await waitFor(() => {
      expect(tauri.count("stopsession")).toBe(1);
    });
    expect(tauri.argsOf("stopsession")[0]?.text ?? null).toBeNull();
    expect(
      document.querySelector('[role="alertdialog"], [role="dialog"]'),
      "Stop asks for no confirmation",
    ).toBeNull();
    expect(tauri.count("pausesession")).toBe(1);
    expect(tauri.count("resumesession")).toBe(1);
  });

  it("skip_break_sends_skip_break_during_a_break", async () => {
    serveSession({ state: FREE_BREAK });
    const shell = await mountSession();

    theButton(shell, EN.skip).click();

    await waitFor(() => {
      expect(tauri.count("skipbreak")).toBe(1);
    });
    expect(sessionCommandsSent()).toBe(1);
  });

  it("a_second_press_while_the_first_is_pending_sends_nothing", async () => {
    serveSession({ state: FREE_FOCUS });
    tauri.on("pausesession", () => new Promise(() => {}));
    const shell = await mountSession();

    const pause = theButton(shell, EN.pause);
    pause.click();
    await settle();
    for (const button of buttonsNamed(shell, EN.pause)) button.click();
    await settle();

    expect(tauri.count("pausesession")).toBe(1);
  });

  it("a_refused_request_shows_a_translated_error_and_reads_the_state_again", async () => {
    serveSession({ state: FREE_FOCUS });
    tauri.on("pausesession", () => Promise.reject({ code: "invalid_state" }));
    const shell = await mountSession();
    const statesBefore = tauri.count("getstate");
    const before = snapshotText();

    theButton(shell, EN.pause).click();

    await waitFor(() => {
      const message = textAddedSince(before);
      expect(message).not.toBe("");
      expect(message).not.toMatch(/invalid_state|\[object|undefined/);
      expect(tauri.count("getstate")).toBeGreaterThan(statesBefore);
    });
  });

  it("a_random_text_session_can_be_paused_but_not_stopped_yet", async () => {
    serveSession({ state: RANDOM_TEXT_FOCUS });
    const StrictLockBanner = await loadStrictLockBanner();
    const shell = await mountSession();

    expect(bannersOf(shell, StrictLockBanner)).toEqual([]);
    const stop = theButton(shell, EN.stop);
    expect(expectExplainedDisabled(shell, stop, "Stop")).toMatch(
      /\bnot\b.*\b(available|yet)\b/i,
    );
    stop.click();
    await settle();
    expect(tauri.count("stopsession")).toBe(0);

    theButton(shell, EN.pause).click();
    await waitFor(() => {
      expect(tauri.count("pausesession")).toBe(1);
    });
  });
});

describe("what the session blocks (T-3.5, AC-6)", () => {
  it("blocking_now_lists_the_session_blocklists_targets", async () => {
    serveSession({ events: [] });
    const shell = await mountSession();

    await waitFor(() => {
      const text = screenText(shell);
      for (const label of ["youtube.com", "*.reddit.com", "Discord"]) {
        expect(text).toContain(label);
      }
      expect(text).not.toMatch(/\+\s*\d+\s*more/i);
    });
    expect(tauri.argsOf("getblocklist").map((args) => args?.id)).toContain(
      STRICT_FOCUS.blocklist_id,
    );
  });

  it("a_long_blocklist_shows_its_first_targets_then_how_many_more", async () => {
    const labels = Array.from(
      { length: 20 },
      (_, i) => `site-${String(i + 1).padStart(2, "0")}.example`,
    );
    serveSession({
      events: [],
      targets: labels.map((pattern) => ({ kind: "site", pattern })),
    });
    const shell = await mountSession();

    await waitFor(() => {
      const text = screenText(shell);
      const shown = labels.filter((label) => text.includes(label));
      expect(shown.length).toBeGreaterThan(0);
      expect(shown, "the first targets, in order").toEqual(
        labels.slice(0, shown.length),
      );
      expect(text).toMatch(
        new RegExp(`\\+\\s*${labels.length - shown.length}\\s*more\\b`, "i"),
      );
    });
  });

  it("this_session_lists_attempts_since_it_started_newest_first", async () => {
    freezeClock();
    serveSession();
    const shell = await mountSession();

    await waitFor(() => {
      const text = screenText(shell);
      expect(text).toMatch(/\b3\b[^\d.]{0,20}attempts?\b/i);
      expect(text, "an attempt from before the session").not.toContain(
        EARLIER_EVENT.target,
      );
      let last = -1;
      for (const event of SESSION_EVENTS) {
        const where = text.indexOf(event.target);
        expect(where, `${event.target}, newest first`).toBeGreaterThan(last);
        expect(
          text.indexOf(timeOfDay(event.at_unix_ms), where),
        ).toBeGreaterThan(where);
        last = where;
      }
    });
  });

  it("a_new_attempt_appears_first_as_it_happens", async () => {
    serveSession();
    const shell = await mountSession();
    await waitFor(() => {
      expect(screenText(shell)).toContain("Steam");
    });

    tauri.emit({
      type: "target_blocked",
      event: { at_unix_ms: at(0), kind: "site", target: "news.example" },
    });

    await waitFor(() => {
      const text = screenText(shell);
      expect(text).toMatch(/\b4\b[^\d.]{0,20}attempts?\b/i);
      expect(text.indexOf("news.example")).toBeGreaterThan(-1);
      expect(text.indexOf("news.example")).toBeLessThan(text.indexOf("Steam"));
    });
  });

  it("targets_and_attempts_are_shown_as_text_not_markup", async () => {
    const markup = '<img src="x" data-injected="yes">evil<b>.example</b>';
    serveSession({
      targets: [{ kind: "site", pattern: markup }, ...WORK_TARGETS],
      events: [{ at_unix_ms: at(-1), kind: "app", target: markup }],
    });
    const shell = await mountSession();

    await waitFor(() => {
      const text = mainArea(shell).textContent ?? "";
      expect(text.split(markup).length - 1).toBe(2);
    });
    expect(document.querySelector("[data-injected]")).toBeNull();
  });
});

describe("a state with missing or odd session fields (T-3.5, AC-7)", () => {
  it("a_state_without_the_session_fields_still_shows_the_phase_time", async () => {
    const errors = vi.spyOn(console, "error");
    serveSession({
      events: [],
      state: {
        ...STRICT_FOCUS,
        preset: null,
        started_at_unix_ms: null,
        session_remaining_ms: null,
      },
    });
    const shell = await mountSession();

    const text = screenText(shell);
    expect(text).toContain("15:00");
    expect(text).toMatch(/\bFocus\b/);
    expect(text).toMatch(/\bcycle 2\b/i);
    expect(text, "no total cycles without a preset").not.toMatch(
      /\bcycle 2 of\b/i,
    );
    expect(text, "no estimated end").not.toMatch(CLOCK_TIME);
    // Missing fields never unlock a strict session.
    for (const name of [EN.pause, EN.stop]) {
      expect(isDisabled(theButton(shell, name))).toBe(true);
    }
    expect(errors).not.toHaveBeenCalled();
    errors.mockRestore();
  });

  it("a_session_time_shorter_than_the_phase_time_shows_no_estimated_end", async () => {
    serveSession({
      events: [],
      state: { ...STRICT_FOCUS, session_remaining_ms: 60_000 },
    });
    const shell = await mountSession();

    const text = screenText(shell);
    expect(text).toContain("15:00");
    expect(text).toMatch(/\bcycle 2 of 4\b/i);
    expect(text, "no estimated end").not.toMatch(CLOCK_TIME);
  });
});
