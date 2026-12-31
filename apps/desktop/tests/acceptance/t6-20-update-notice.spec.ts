// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.20, "Opt-in notice of new versions", interface
// part (docs/roadmap.md). Test depth: critical. The command that opens the
// releases page is tested in src-tauri/tests/acceptance_t6_20.rs, the CSP and
// the capability in t3-1-permissions.spec.ts, the binding in
// t3-1-bindings.spec.ts, and the documents in t6-20-docs.spec.ts.
//
//  - U1 the app asks once; until the answer is yes it makes no request
//      it_asks_once_and_makes_no_request_until_the_answer_is_yes
//      answering_no_is_kept_and_nothing_is_ever_requested
//      a_stored_answer_that_is_not_one_counts_as_never_asked
//  - U2 Settings changes the answer
//      settings_turns_the_check_on_and_off
//      an_answer_that_arrives_after_turning_it_off_shows_nothing
//  - U3 with it on, the published releases are asked for when the app starts
//    and once a day, with no identifier, cookie or referrer
//      answering_yes_asks_github_at_once_with_nothing_about_the_user
//      it_asks_again_on_each_start_and_once_a_day
//      a_failed_check_is_retried_with_a_growing_delay_until_one_succeeds
//      turning_the_check_off_cancels_a_pending_retry
//  - U4 a newer version, pre-releases included, is named, saying to update
//    both the app and the extension
//      the_notice_names_the_newest_newer_version
//      nothing_is_shown_when_no_published_version_is_newer
//  - U5 it offers to open the releases page; nothing in the answer is used as
//    an address
//      open_releases_page_is_asked_with_no_address_and_the_answer_gives_none
//      a_page_that_cannot_be_opened_leaves_the_notice
//  - U6 the notice can be dismissed until a newer version exists
//      a_dismissed_notice_comes_back_only_for_a_newer_version
//  - U7 no connection, or an unexpected answer, shows nothing and breaks
//    nothing
//      a_failed_or_unexpected_answer_shows_nothing
//      a_version_that_cannot_be_read_shows_nothing
//      an_enormous_version_is_not_shown
//  - U8 English and Spanish; keyboard reachable, not a dialog, announced
//      the_question_the_switch_and_the_notice_read_in_spanish
//      (the other tests find real buttons in named regions)
//
// Contract (QA's choices; the rest is the developer's):
//
// - The question is a region (`<section>` or `role="region"`) labeled
//   "Check for new versions" (es: "Buscar versiones nuevas") with the buttons
//   "Yes, check" ("Sí, buscar") and "No, thanks" ("No, gracias"). It is part
//   of the page, not a dialog, and is shown on any screen until answered.
// - The notice is a region labeled "New version available" (es: "Nueva
//   versión disponible") with the buttons "Open releases page" ("Abrir la
//   página de versiones") and "Dismiss" ("Descartar"), inside a live region.
// - Settings has a switch labeled "Check for new versions" (es: "Buscar
//   versiones nuevas").
// - The answer is stored under the `localStorage` key `keitora.updateCheck`,
//   as "on" or "off"; missing or anything else means never asked.
// - The version comes from `getVersion` of `@tauri-apps/api/app`, the request
//   is `fetch`, and the page is opened by the generated command
//   `openReleasesPage` (`open_releases_page`), with no argument.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  cleanupShell,
  goTo,
  mainHeading,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  controlsNamed,
  isOn,
  readableText,
  serveService,
  settle,
} from "./support/t3-4-timer";
import { passTime, useFakeClock } from "./support/t3-5-session";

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

const app = vi.hoisted(() => ({
  getVersion: vi.fn(async (): Promise<string> => "0.1.0"),
}));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: app.getVersion }));

const SETTINGS_PAGE = NAV_ITEMS[3];
const KEY = "keitora.updateCheck";
const RELEASES_API =
  "https://api.github.com/repos/CornelioDev/keitora/releases";
const MINUTE = 60 * 1000;
const HOUR = 60 * MINUTE;

const TEXTS = {
  en: {
    question: /^check for new versions\b/i,
    yes: /^yes, check$/i,
    no: /^no, thanks$/i,
    notice: /^new version available$/i,
    open: /^open releases page$/i,
    dismiss: /^dismiss$/i,
    setting: /^check for new versions\b/i,
    app: /\bapp\b/i,
    extension: /\bextension\b/i,
  },
  es: {
    question: /^buscar versiones nuevas/i,
    yes: /^sí, buscar$/i,
    no: /^no, gracias$/i,
    notice: /^nueva versión disponible$/i,
    open: /^abrir la página de versiones$/i,
    dismiss: /^descartar$/i,
    setting: /^buscar versiones nuevas/i,
    app: /aplicación/i,
    extension: /extensión/i,
  },
} as const satisfies Record<Locale, Record<string, RegExp>>;

/** A release as GitHub's API describes it, with addresses of an attacker. */
function release(tag: unknown, extra: Record<string, unknown> = {}): unknown {
  return {
    tag_name: tag,
    name: "Visit evil.example now",
    body: "[click](https://evil.example/body)",
    html_url: "https://evil.example/release",
    url: "https://evil.example/api",
    draft: false,
    prerelease: typeof tag === "string" && tag.includes("-"),
    ...extra,
  };
}

const fetchSpy =
  vi.fn<(input: RequestInfo | URL, init?: RequestInit) => Promise<Response>>();

/** Makes GitHub answer `body` to every request from now on. */
function answer(body: unknown, status = 200): void {
  const text = typeof body === "string" ? body : JSON.stringify(body);
  fetchSpy.mockImplementation(async () => new Response(text, { status }));
}

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
  serveService();
  tauri.on("settraytexts", () => null);
  tauri.on("setnotificationtexts", () => null);
  tauri.on("openreleasespage", () => null);
  app.getVersion.mockReset();
  app.getVersion.mockResolvedValue("0.1.0");
  fetchSpy.mockReset();
  answer([release("v0.2.0")]);
  vi.stubGlobal("fetch", fetchSpy);
});

afterEach(() => {
  cleanupShell();
  localStorage.clear();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Lets requests, their answers and the page settle. */
async function quiet(): Promise<void> {
  for (let round = 0; round < 10; round += 1) {
    await settle();
    if (!vi.isFakeTimers()) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
  }
}

async function start(locale: Locale = "en"): Promise<Shell> {
  const shell = await mountShell({ locale });
  await quiet();
  return shell;
}

/** Closes the app and opens it again, keeping what it stored. */
async function restart(locale: Locale = "en"): Promise<Shell> {
  cleanupShell();
  return start(locale);
}

/** The regions of the page whose label matches. */
function regions(name: RegExp): HTMLElement[] {
  return [
    ...document.querySelectorAll<HTMLElement>('section, [role="region"]'),
  ].filter((element) => {
    const labelledBy = (element.getAttribute("aria-labelledby") ?? "")
      .split(/\s+/)
      .map((id) => document.getElementById(id)?.textContent ?? "")
      .join(" ");
    const label = labelledBy.trim() || element.getAttribute("aria-label");
    return name.test((label ?? "").replace(/\s+/g, " ").trim());
  });
}

function question(locale: Locale = "en"): HTMLElement[] {
  return regions(TEXTS[locale].question);
}

function notice(locale: Locale = "en"): HTMLElement[] {
  return regions(TEXTS[locale].notice);
}

/** The one notice shown, and what it says. */
function theNotice(locale: Locale = "en"): HTMLElement {
  const found = notice(locale);
  expect(found, "one notice of a new version").toHaveLength(1);
  return found[0];
}

async function press(root: HTMLElement, name: RegExp): Promise<void> {
  const found = controlsNamed(root, "button", name);
  expect(found, `one button named ${String(name)}`).toHaveLength(1);
  found[0].click();
  await quiet();
}

async function reply(yes: boolean, locale: Locale = "en"): Promise<void> {
  const found = question(locale);
  expect(found, "the app asks whether it may check").toHaveLength(1);
  await press(found[0], yes ? TEXTS[locale].yes : TEXTS[locale].no);
}

function settingSwitch(shell: Shell, locale: Locale = "en"): HTMLElement {
  const found = controlsNamed(
    shell.host.querySelector("main") as HTMLElement,
    "switch",
    TEXTS[locale].setting,
  );
  expect(found, "Settings has the switch").toHaveLength(1);
  return found[0];
}

describe("asking first (T-6.20)", () => {
  it("it_asks_once_and_makes_no_request_until_the_answer_is_yes", async () => {
    useFakeClock();
    const shell = await start();

    expect(question()).toHaveLength(1);
    expect(
      document.querySelector('[role="dialog"], [role="alertdialog"]'),
      "the question does not block the app",
    ).toBeNull();
    expect(controlsNamed(question()[0], "button", TEXTS.en.no)).toHaveLength(1);

    await goTo(shell, SETTINGS_PAGE);
    await passTime(72 * HOUR);

    expect(question(), "still asking").toHaveLength(1);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(notice()).toHaveLength(0);
  });

  it("answering_no_is_kept_and_nothing_is_ever_requested", async () => {
    useFakeClock();
    await start();

    await reply(false);
    expect(question()).toHaveLength(0);
    expect(localStorage.getItem(KEY)).toBe("off");

    await restart();
    await passTime(72 * HOUR);

    expect(question(), "asked only once").toHaveLength(0);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it.each(["", "true", "yes", "ON"])(
    "a_stored_answer_that_is_not_one_counts_as_never_asked: %j",
    async (stored) => {
      localStorage.setItem(KEY, stored);
      await start();

      expect(question()).toHaveLength(1);
      expect(fetchSpy).not.toHaveBeenCalled();
    },
  );
});

describe("Settings (T-6.20)", () => {
  it("settings_turns_the_check_on_and_off", async () => {
    useFakeClock();
    const shell = await start();
    await goTo(shell, SETTINGS_PAGE);
    await quiet();
    expect(isOn(settingSwitch(shell)), "off before any answer").toBe(false);

    settingSwitch(shell).click();
    await quiet();

    expect(isOn(settingSwitch(shell))).toBe(true);
    expect(localStorage.getItem(KEY)).toBe("on");
    expect(question(), "Settings answers the question").toHaveLength(0);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(notice()).toHaveLength(1);

    settingSwitch(shell).click();
    await quiet();
    await passTime(72 * HOUR);

    expect(isOn(settingSwitch(shell))).toBe(false);
    expect(localStorage.getItem(KEY)).toBe("off");
    expect(notice(), "the notice goes with the check").toHaveLength(0);
    expect(fetchSpy, "no more requests").toHaveBeenCalledTimes(1);
  });

  it("an_answer_that_arrives_after_turning_it_off_shows_nothing", async () => {
    let arrive: (response: Response) => void = () => {};
    fetchSpy.mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          arrive = resolve;
        }),
    );
    localStorage.setItem(KEY, "on");
    const shell = await start();
    await goTo(shell, SETTINGS_PAGE);
    await quiet();

    settingSwitch(shell).click();
    await quiet();
    arrive(new Response(JSON.stringify([release("v0.2.0")])));
    await quiet();

    expect(notice()).toHaveLength(0);
  });
});

describe("the request (T-6.20)", () => {
  it("answering_yes_asks_github_at_once_with_nothing_about_the_user", async () => {
    await start();

    await reply(true);

    expect(localStorage.getItem(KEY)).toBe("on");
    expect(question()).toHaveLength(0);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [input, init] = fetchSpy.mock.calls[0];
    expect(typeof input === "string" || input instanceof URL).toBe(true);
    const url = new URL(String(input));
    expect(url.origin + url.pathname, "the list, with pre-releases").toBe(
      RELEASES_API,
    );
    expect(
      [...url.searchParams.keys()].filter((name) => name !== "per_page"),
      "nothing in the address but the page size",
    ).toEqual([]);
    expect(init?.credentials, "no cookie").toBe("omit");
    expect(init?.referrerPolicy, "no referrer").toBe("no-referrer");
    expect(init?.method ?? "GET").toBe("GET");
    expect(init?.body ?? null).toBeNull();
    const headers = [...new Headers(init?.headers).keys()];
    expect(
      headers.filter(
        (name) => !["accept", "x-github-api-version"].includes(name),
      ),
      "no header that could identify the user",
    ).toEqual([]);
  });

  it("it_asks_again_on_each_start_and_once_a_day", async () => {
    useFakeClock();
    localStorage.setItem(KEY, "on");
    const shell = await start();
    expect(question()).toHaveLength(0);
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    await goTo(shell, SETTINGS_PAGE);
    await goTo(shell, NAV_ITEMS[0]);
    await passTime(23 * HOUR);
    expect(fetchSpy, "not before a day").toHaveBeenCalledTimes(1);

    await passTime(3 * HOUR);
    expect(fetchSpy, "once after a day").toHaveBeenCalledTimes(2);

    await passTime(24 * HOUR);
    expect(fetchSpy, "and the next day").toHaveBeenCalledTimes(3);

    await restart();
    expect(fetchSpy, "when the app starts").toHaveBeenCalledTimes(4);
  });
});

describe("a failed check (T-6.20)", () => {
  beforeEach(() => {
    useFakeClock();
    localStorage.setItem(KEY, "on");
  });

  it.each([
    ["no connection", null, 0],
    ["an error status", [], 503],
    ["an unexpected answer", "<html>Sign in to the Wi-Fi</html>", 200],
  ])(
    "a_failed_check_is_retried_with_a_growing_delay_until_one_succeeds: %s",
    async (_, body, status) => {
      const fail = () => {
        if (body === null) {
          fetchSpy.mockRejectedValue(new TypeError("Failed to fetch"));
        } else {
          answer(body, status);
        }
      };
      fail();
      await start();
      let requests = 1;
      expect(fetchSpy).toHaveBeenCalledTimes(requests);

      // Where the clock is, past the last request.
      let past = 0;
      /** The next request comes `minutes` after the last one, not before. */
      const nextAfter = async (minutes: number): Promise<void> => {
        await passTime((minutes - 1) * MINUTE - past);
        expect(fetchSpy, `not before ${minutes} min`).toHaveBeenCalledTimes(
          requests,
        );
        await passTime(2 * MINUTE);
        requests += 1;
        past = MINUTE;
        expect(fetchSpy, `after ${minutes} min`).toHaveBeenCalledTimes(
          requests,
        );
      };

      // Doubling from 5 minutes, and never more than a day.
      for (const minutes of [5, 10, 20, 40, 80, 160, 320, 640, 1280]) {
        await nextAfter(minutes);
      }
      await nextAfter(24 * 60);
      expect(notice(), "failures show nothing").toHaveLength(0);
      expect(document.querySelector('[role="alert"]')).toBeNull();

      answer([release("v0.2.0")]);
      await nextAfter(24 * 60);
      expect(notice()).toHaveLength(1);

      // A success goes back to once a day, and the delays start over.
      fail();
      await nextAfter(24 * 60);
      await nextAfter(5);
    },
  );

  it("turning_the_check_off_cancels_a_pending_retry", async () => {
    fetchSpy.mockRejectedValue(new TypeError("Failed to fetch"));
    const shell = await start();
    await goTo(shell, SETTINGS_PAGE);
    await quiet();

    settingSwitch(shell).click();
    await quiet();
    await passTime(72 * HOUR);

    expect(fetchSpy).toHaveBeenCalledTimes(1);
  });
});

describe("the notice (T-6.20)", () => {
  beforeEach(() => {
    localStorage.setItem(KEY, "on");
  });

  it.each([
    ["0.1.0-beta.1", [release("v0.1.0-beta.2")], "0.1.0-beta.2"],
    ["0.1.0-beta.9", [release("v0.1.0-beta.10")], "0.1.0-beta.10"],
    ["0.1.0-beta.3", [release("v0.1.0")], "0.1.0"],
    [
      "0.1.0",
      [release("v0.2.0"), release("v0.10.0"), release("v0.9.0")],
      "0.10.0",
    ],
    ["0.1.0", [release("v0.9.0", { draft: true }), release("v0.2.0")], "0.2.0"],
  ])(
    "the_notice_names_the_newest_newer_version: %s",
    async (running, releases, newest) => {
      app.getVersion.mockResolvedValue(running);
      answer(releases);

      await start();

      const shown = theNotice();
      const text = readableText(shown);
      expect(text).toMatch(
        new RegExp(`(?<![\\d.])${newest.replace(/\./g, "\\.")}(?![\\w-])`),
      );
      expect(text, "update the app").toMatch(TEXTS.en.app);
      expect(text, "and the extension").toMatch(TEXTS.en.extension);
      expect(
        shown.closest('[aria-live="polite"], [role="status"]'),
        "announced to a screen reader",
      ).not.toBeNull();
      expect(controlsNamed(shown, "button", TEXTS.en.dismiss)).toHaveLength(1);
    },
  );

  it.each([
    ["the same version", "0.1.0", [release("v0.1.0")]],
    ["only older ones", "0.1.0-beta.10", [release("v0.1.0-beta.9")]],
    ["a pre-release of this one", "0.1.0", [release("v0.1.0-beta.9")]],
    ["a draft", "0.1.0", [release("v9.0.0", { draft: true })]],
    [
      "tags that are not versions",
      "0.1.0",
      [
        release("latest"),
        release("v9"),
        release("v9.9"),
        release("v09.0.0"),
        release("v9.0.0 <b>evil</b>"),
      ],
    ],
    ["no release", "0.1.0", []],
  ])(
    "nothing_is_shown_when_no_published_version_is_newer: %s",
    async (_, running, releases) => {
      app.getVersion.mockResolvedValue(running);
      answer(releases);

      await start();

      expect(fetchSpy).toHaveBeenCalledTimes(1);
      expect(notice()).toHaveLength(0);
    },
  );

  it("open_releases_page_is_asked_with_no_address_and_the_answer_gives_none", async () => {
    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    await start();

    expect(document.body.innerHTML).not.toMatch(/evil/i);
    await press(theNotice(), TEXTS.en.open);

    expect(tauri.count("openreleasespage")).toBe(1);
    expect(tauri.argsOf("openreleasespage")[0] ?? {}).toEqual({});
    expect(opened).not.toHaveBeenCalled();
    expect(document.body.innerHTML).not.toMatch(/evil/i);
  });

  it("a_page_that_cannot_be_opened_leaves_the_notice", async () => {
    tauri.on("openreleasespage", () => Promise.reject(new Error("no browser")));
    await start();

    await press(theNotice(), TEXTS.en.open);

    expect(tauri.count("openreleasespage")).toBe(1);
    expect(notice()).toHaveLength(1);
  });

  it("a_dismissed_notice_comes_back_only_for_a_newer_version", async () => {
    useFakeClock();
    await start();

    await press(theNotice(), TEXTS.en.dismiss);
    expect(notice()).toHaveLength(0);

    await passTime(25 * HOUR);
    expect(notice(), "the next check keeps it dismissed").toHaveLength(0);
    await restart();
    expect(notice(), "and so does the next start").toHaveLength(0);

    answer([release("v0.3.0"), release("v0.2.0")]);
    await passTime(25 * HOUR);
    expect(readableText(theNotice())).toContain("0.3.0");
  });
});

describe("failures (T-6.20)", () => {
  beforeEach(() => {
    localStorage.setItem(KEY, "on");
  });

  /** The app still works, and says nothing about the check. */
  async function expectSilence(): Promise<void> {
    const shell = await start();
    expect(notice()).toHaveLength(0);
    expect(document.querySelector('[role="alert"]')).toBeNull();
    expect(mainHeading(shell)).not.toBe("");
    await goTo(shell, SETTINGS_PAGE);
    expect(mainHeading(shell)).toBe("Settings");
  }

  it.each([
    ["no connection", null, 0],
    ["the rate limit", { message: "API rate limit exceeded" }, 403],
    ["an error status with a list", [release("v0.2.0")], 500],
    ["a page that is not JSON", "<html>Sign in to the Wi-Fi</html>", 200],
    ["not a list", { tag_name: "v0.2.0" }, 200],
    ["null", "null", 200],
    [
      "a list of other things",
      [null, 7, "v0.2.0", {}, { tag_name: 2 }, []],
      200,
    ],
  ])(
    "a_failed_or_unexpected_answer_shows_nothing: %s",
    async (_, body, status) => {
      if (body === null) {
        fetchSpy.mockRejectedValue(new TypeError("Failed to fetch"));
      } else {
        answer(body, status);
      }

      await expectSilence();
      expect(fetchSpy).toHaveBeenCalled();
    },
  );

  it("a_version_that_cannot_be_read_shows_nothing", async () => {
    app.getVersion.mockRejectedValue(new Error("not allowed"));

    await expectSilence();
  });

  it("an_enormous_version_is_not_shown", async () => {
    answer([release(`v9.0.0-${"a".repeat(100_000)}`)]);

    await start();

    expect(document.body.textContent).not.toContain("a".repeat(200));
    expect(document.body.innerHTML).not.toContain("a".repeat(200));
  });
});

describe("Spanish (T-6.20)", () => {
  it("the_question_the_switch_and_the_notice_read_in_spanish", async () => {
    const shell = await start("es");
    await reply(true, "es");

    const text = readableText(theNotice("es"));
    expect(text).toContain("0.2.0");
    expect(text).toMatch(TEXTS.es.app);
    expect(text).toMatch(TEXTS.es.extension);
    expect(
      controlsNamed(theNotice("es"), "button", TEXTS.es.open),
    ).toHaveLength(1);
    expect(
      controlsNamed(theNotice("es"), "button", TEXTS.es.dismiss),
    ).toHaveLength(1);

    await goTo(shell, SETTINGS_PAGE);
    await quiet();
    expect(isOn(settingSwitch(shell, "es"))).toBe(true);
  });
});
