// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.4, "**Timer** page (idle): `TimerRing`, preset
// select, blocklist select, strict switch, Start": the ring, the presets, the
// phase summary, the cycle badge and the estimated end. Criteria from the
// task line, docs/ui-stack.md (`TimerRing.vue`: SVG `stroke-dasharray`), the
// MVP mockup docs/assets/mockups/01-timer-idle.png and the scope decisions
// taken for this task (numbered as in the task's brief):
//
//  - AC-2 TimerRing (src/components/TimerRing.vue) shows, at rest, the
//    chosen preset's focus length as mm:ss (120 min reads 120:00) and the
//    phase label, as text assistive technology reads, drawn with an SVG
//    circle's stroke
//      the_timer_page_shows_the_timer_ring_component
//      the_ring_shows_the_default_presets_focus_length_and_the_focus_phase
//      the_ring_shows_a_120_minute_focus_as_120_00
//      the_ring_time_and_phase_are_text_not_only_a_drawing
//      the_ring_draws_its_progress_with_the_stroke_of_an_svg_circle
//  - AC-3 the preset select offers the user's default preset (get_settings),
//    chosen at first and labeled as theirs, plus built-in presets defined in
//    the frontend, at least "Classic 25/5/15 · 4 cycles"; each option shows
//    its name, focus / short / long and cycles; every built-in preset is in
//    the ranges of `PomodoroPreset::new`; a default equal to a built-in one
//    is listed once; choosing a preset updates the ring and the summary and
//    never saves settings (that is T-3.9)
//      the_preset_select_starts_on_the_users_default_preset
//      the_default_preset_is_labeled_as_the_users_own
//      the_preset_select_offers_the_classic_built_in_preset
//      every_preset_option_shows_its_name_durations_and_cycles
//      every_built_in_preset_is_within_the_ranges_the_service_accepts
//      a_default_equal_to_a_built_in_preset_is_listed_once
//      choosing_a_preset_updates_the_ring_summary_badge_and_end_time
//      choosing_a_preset_never_saves_settings
//  - AC-4 a read-only summary of the three durations (Focus 25 · Break 5 ·
//    Long 15) and a "Cycle 1 of N" badge, N being the preset's cycles
//      the_summary_shows_the_focus_break_and_long_break_lengths
//      the_summary_is_read_only
//      the_badge_shows_cycle_1_of_the_presets_cycles
//  - AC-5 the estimated end: now + cycles × focus + (cycles − 1) × short +
//    long, as a time of day for the locale, with the total length
//      the_estimated_end_is_now_plus_every_phase_of_the_session
//      the_estimated_end_of_the_longest_session_falls_on_the_next_day
//
// The Spanish wording of the mockup ("Terminaría a las 14:10", "Clásico",
// "Ciclo 1 de 4") is checked in t3-4-i18n-a11y.spec.ts.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import { cleanupShell, mainArea, mountShell } from "./support/t3-3-shell";
import {
  CLASSIC,
  CUSTOM,
  LONGEST,
  PRESET_RANGES,
  choose,
  controlsIn,
  loadTimerRing,
  minutesAndSeconds,
  nameOf,
  optionTexts,
  pageText,
  parsePreset,
  presetSelect,
  readableText,
  ringOf,
  serveService,
  settle,
  showsPreset,
  valueOf,
  type Preset,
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

/** 12:00 local time, the "now" of the estimated-end tests. */
const NOON = new Date(2026, 11, 11, 12, 0, 0);

beforeEach(() => {
  tauri.reset();
});

afterEach(() => {
  cleanupShell();
  vi.useRealTimers();
  vi.clearAllMocks();
});

/** Freezes the wall clock the page may read for display, at `now`. */
function freezeClock(now: Date): void {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(now);
}

describe("the timer ring (T-3.4)", () => {
  it("the_timer_page_shows_the_timer_ring_component", async () => {
    serveService();
    const TimerRing = await loadTimerRing();
    const shell = await mountShell();
    await settle();

    ringOf(shell, TimerRing);
  });

  it("the_ring_shows_the_default_presets_focus_length_and_the_focus_phase", async () => {
    serveService({ defaultPreset: CUSTOM });
    const TimerRing = await loadTimerRing();
    const shell = await mountShell();

    await eventually(() => {
      const text = readableText(ringOf(shell, TimerRing));
      expect(text, "the default preset's focus is 45 min").toContain("45:00");
      expect(text, "at rest the ring names the coming phase").toMatch(
        /\bFocus\b/,
      );
    });
  });

  it("the_ring_shows_a_120_minute_focus_as_120_00", async () => {
    serveService({ defaultPreset: LONGEST });
    const TimerRing = await loadTimerRing();
    const shell = await mountShell();

    await eventually(() => {
      expect(readableText(ringOf(shell, TimerRing))).toContain(
        minutesAndSeconds(120),
      );
    });
  });

  it("the_ring_time_and_phase_are_text_not_only_a_drawing", async () => {
    serveService({ defaultPreset: CUSTOM });
    const TimerRing = await loadTimerRing();
    const shell = await mountShell();

    await eventually(() => {
      const text = readableText(ringOf(shell, TimerRing), {
        outsideSvg: true,
      });
      expect(
        text,
        "the time is HTML text (or an aria-label), not only SVG drawing",
      ).toContain("45:00");
      expect(text).toMatch(/\bFocus\b/);
    });
  });

  it("the_ring_draws_its_progress_with_the_stroke_of_an_svg_circle", async () => {
    serveService();
    const TimerRing = await loadTimerRing();
    const shell = await mountShell();
    await settle();

    const ring = ringOf(shell, TimerRing);
    const circles = [...ring.querySelectorAll("svg circle")];
    expect(circles.length, "the ring is an SVG circle").toBeGreaterThan(0);
    const stroked = circles.filter(
      (circle) =>
        circle.hasAttribute("stroke-dasharray") ||
        /stroke-dasharray/.test(circle.getAttribute("style") ?? ""),
    );
    expect(
      stroked.length,
      "its progress is drawn with stroke-dasharray (docs/ui-stack.md), as an attribute or inline style",
    ).toBeGreaterThan(0);
  });
});

describe("the preset select (T-3.4)", () => {
  it("the_preset_select_starts_on_the_users_default_preset", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();

    await eventually(() => {
      const value = valueOf(presetSelect(shell));
      expect(
        showsPreset(value, CUSTOM),
        `the select should show the default preset 45 / 10 / 20 · 3 cycles, not "${value}"`,
      ).toBe(true);
    });
  });

  it("the_default_preset_is_labeled_as_the_users_own", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();
    await settle();

    const texts = await optionTexts(presetSelect(shell));

    const own = texts.filter((text) => showsPreset(text, CUSTOM));
    expect(own, "the default preset is offered once").toHaveLength(1);
    expect(
      own[0],
      'it is labeled as the user\'s default ("Default", "Your preset")',
    ).toMatch(/\b(default|your)\b/i);
  });

  it("the_preset_select_offers_the_classic_built_in_preset", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();
    await settle();

    const texts = await optionTexts(presetSelect(shell));

    expect(
      texts.filter(
        (text) => /\bclassic\b/i.test(text) && showsPreset(text, CLASSIC),
      ),
      `"Classic · 25 / 5 / 15 · 4 cycles" should be offered; got ${JSON.stringify(texts)}`,
    ).toHaveLength(1);
  });

  it("every_preset_option_shows_its_name_durations_and_cycles", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();
    await settle();

    const texts = await optionTexts(presetSelect(shell));

    expect(
      texts.length,
      "the default plus at least one built-in preset",
    ).toBeGreaterThanOrEqual(2);
    for (const text of texts) {
      expect(
        parsePreset(text),
        `"${text}" should show focus / short / long and the cycles`,
      ).not.toBeNull();
      const name = text
        .replace(/\d+|cycles?|ciclos?/gi, "")
        .replace(/[^\p{L}]/gu, "");
      expect(
        name.length,
        `"${text}" should show the preset's name`,
      ).toBeGreaterThanOrEqual(3);
    }
  });

  it("every_built_in_preset_is_within_the_ranges_the_service_accepts", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();
    await settle();

    const texts = await optionTexts(presetSelect(shell));

    for (const text of texts) {
      const preset = parsePreset(text);
      expect(preset, `"${text}"`).not.toBeNull();
      const fields = Object.keys(PRESET_RANGES) as (keyof Preset)[];
      for (const field of fields) {
        const [min, max] = PRESET_RANGES[field];
        const value = (preset as Preset)[field];
        expect(
          value >= min && value <= max,
          `"${text}": ${field} = ${value} should be ${min} to ${max} (PomodoroPreset::new)`,
        ).toBe(true);
      }
    }
  });

  it("a_default_equal_to_a_built_in_preset_is_listed_once", async () => {
    serveService({ defaultPreset: CLASSIC });
    const shell = await mountShell();
    await settle();

    await eventually(() => {
      expect(showsPreset(valueOf(presetSelect(shell)), CLASSIC)).toBe(true);
    });
    const texts = await optionTexts(presetSelect(shell));

    expect(
      texts.filter((text) => showsPreset(text, CLASSIC)),
      `25 / 5 / 15 · 4 cycles should be offered once; got ${JSON.stringify(texts)}`,
    ).toHaveLength(1);
  });

  it("choosing_a_preset_updates_the_ring_summary_badge_and_end_time", async () => {
    freezeClock(NOON);
    serveService({ defaultPreset: CUSTOM });
    const TimerRing = await loadTimerRing();
    const shell = await mountShell();
    await eventually(() => {
      expect(readableText(ringOf(shell, TimerRing))).toContain("45:00");
    });

    await choose(presetSelect(shell), /\bclassic\b/i);

    await eventually(() => {
      expect(showsPreset(valueOf(presetSelect(shell)), CLASSIC)).toBe(true);
      expect(readableText(ringOf(shell, TimerRing))).toContain("25:00");
      const text = pageText(shell);
      expect(text).toMatch(/\bFocus\s*25\b/i);
      expect(text).toMatch(/\bBreak\s*5\b/i);
      expect(text).toMatch(/\bLong(\s*break)?\s*15\b/i);
      expect(text).toMatch(/\bCycle\s*1\s*of\s*4\b/i);
      expect(text, "4 × 25 + 3 × 5 + 15 = 130 min").toMatch(
        /\b2\s*h\s*10\s*min\b/,
      );
      expect(text, "12:00 + 2 h 10 min").toMatch(/\b(2:10\s*PM|14:10)\b/i);
    });
  });

  it("choosing_a_preset_never_saves_settings", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();
    await settle();

    await choose(presetSelect(shell), /\bclassic\b/i);
    await settle();

    expect(
      tauri.count("updatesettings"),
      "saving the default preset belongs to the Settings page (T-3.9)",
    ).toBe(0);
  });
});

describe("the phase summary and the cycle badge (T-3.4)", () => {
  it("the_summary_shows_the_focus_break_and_long_break_lengths", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();

    await eventually(() => {
      const text = pageText(shell);
      expect(text).toMatch(/\bFocus\s*45\b/i);
      expect(text).toMatch(/\bBreak\s*10\b/i);
      expect(text).toMatch(/\bLong(\s*break)?\s*20\b/i);
    });
  });

  it("the_summary_is_read_only", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();
    await eventually(() => {
      expect(pageText(shell)).toMatch(/\bBreak\s*10\b/i);
    });

    const interactive = controlsIn(mainArea(shell));
    expect(
      interactive
        .filter((element) =>
          /\b(focus|break|long)\b\s*\d/i.test(nameOf(element)),
        )
        .map((element) => nameOf(element)),
      "the summary of durations is text, not buttons or tabs",
    ).toEqual([]);
    expect(
      interactive
        .filter((element) =>
          ["tab", "radio"].includes(element.getAttribute("role") ?? ""),
        )
        .map((element) => nameOf(element)),
      "no tabs or radio buttons pick a phase at rest",
    ).toEqual([]);
  });

  it("the_badge_shows_cycle_1_of_the_presets_cycles", async () => {
    serveService({ defaultPreset: CUSTOM });
    const shell = await mountShell();

    await eventually(() => {
      expect(pageText(shell)).toMatch(/\bCycle\s*1\s*of\s*3\b/i);
    });
  });
});

describe("the estimated end (T-3.4)", () => {
  it("the_estimated_end_is_now_plus_every_phase_of_the_session", async () => {
    freezeClock(NOON);
    serveService({ defaultPreset: CLASSIC });
    const shell = await mountShell();

    await eventually(() => {
      const text = pageText(shell);
      expect(
        text,
        "the total is 4 × 25 + 3 × 5 + 15 = 130 min, long break included",
      ).toMatch(/\b2\s*h\s*10\s*min\b/);
      expect(text, "12:00 + 130 min is 14:10").toMatch(
        /\b(2:10\s*PM|14:10)\b/i,
      );
    });
  });

  it("the_estimated_end_of_the_longest_session_falls_on_the_next_day", async () => {
    freezeClock(NOON);
    serveService({ defaultPreset: LONGEST });
    const shell = await mountShell();

    await eventually(() => {
      const text = pageText(shell);
      expect(
        text,
        "8 × 120 + 7 × 30 + 60 = 1230 min, which is 20 h 30 min",
      ).toMatch(/\b20\s*h\s*30\s*min\b/);
      expect(text, "12:00 + 20 h 30 min is 08:30 the next day").toMatch(
        /\b(0?8:30\s*AM|08:30)\b/i,
      );
    });
  });
});
