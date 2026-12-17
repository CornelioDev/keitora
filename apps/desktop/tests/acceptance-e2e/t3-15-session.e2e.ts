// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * T-3.15 acceptance tests: the desktop app, built and run for real, driven
 * through WebDriver (WebdriverIO + `tauri-driver` + msedgedriver) against a
 * real `keitora-service --console`. Nothing here is mocked.
 *
 * Criteria covered:
 * - "start a session from the UI, see the active-session screen":
 *   - `starts_a_non_strict_session_and_shows_the_active_session` (also opens
 *     both Selects with a real click, the regression jsdom missed: a Select
 *     list that opened off-screen and froze the window, and a Stop that
 *     works outside strict mode)
 * - "confirm Stop is disabled in strict mode":
 *   - `starts_a_strict_session_after_confirming_and_keeps_stop_disabled`
 * - Set-up the two tests above rely on, in the real UI:
 *   - `creates_a_sites_only_blocklist_from_the_blocklists_page`
 *
 * CONTRACT with the e2e infrastructure (the developer provides it; these
 * specs need no product, Tauri-config, capability or CSP change):
 * - Run it with `pnpm --dir apps/desktop test:e2e`, or `just e2e` from the
 *   repository root. The WebdriverIO config is `apps/desktop/wdio.conf.ts`
 *   (specs: every `.e2e.ts` file in `tests/acceptance-e2e/`, framework: Mocha, one
 *   `chromium`-style `tauri:options` capability pointing at the built
 *   `keitora-desktop.exe`, Mocha timeout of at least 120 s per test).
 * - Before the run, the harness builds the app (a debug build, which
 *   embeds `dist/`), starts `tauri-driver` with msedgedriver, and starts
 *   `keitora-service --console --data-dir <fresh temp folder>`, so the
 *   service has default settings, no blocklists and no session. After the
 *   run it stops all three. `\\.\pipe\keitora` must be free, and no other
 *   Keitora instance may run (the app is single-instance).
 * - The UI is in English: set the WebView2 browser argument
 *   `--accept-lang=en-US` in the capability (the texts below are those of
 *   `src/locales/en.json`).
 * - The window has its default size (960 x 640); specs never resize it.
 * - One app session serves the whole file. The tests run in this order and
 *   build on each other: the blocklist of the first is used by the others,
 *   and the strict session of the last is left running (the service and its
 *   data folder are thrown away after the run).
 * - The strict session uses a blocklist with sites only, so the service
 *   never ends a real process.
 */

import { $, $$, browser, expect } from "@wdio/globals";

type El = Awaited<ReturnType<typeof $>>;

const LIST_NAME = "E2E sites";
const SITE = "example.com";
const SHORT_PRESET = "Short";

// --- Helpers ----------------------------------------------------------------

/** The sidebar's link to a screen, clicked as a person would. */
async function goTo(screen: "Timer" | "Blocklists"): Promise<void> {
  const link = await $("nav[aria-label='Main']").$(`a=${screen}`);
  await link.waitForClickable();
  await link.click();
  await $(`h1=${screen}`).waitForDisplayed();
}

/** The control a visible label points at (`for` for inputs). */
async function inputLabelled(scope: El, label: string): Promise<El> {
  const id = await scope.$(`label=${label}`).getAttribute("for");
  return $(`[id="${id}"]`);
}

/** The Select trigger whose `aria-labelledby` is the label `label`. */
async function selectTrigger(label: string): Promise<El> {
  const id = await $(`span=${label}`).getAttribute("id");
  return $(`[aria-labelledby="${id}"][role="combobox"]`);
}

/** Whether the middle of `el` is inside the window. */
async function insideWindow(el: El): Promise<boolean> {
  return browser.execute(
    (node: Element) => {
      const box = node.getBoundingClientRect();
      const x = box.left + box.width / 2;
      const y = box.top + box.height / 2;
      return x >= 0 && y >= 0 && x <= innerWidth && y <= innerHeight;
    },
    el as unknown as Element,
  );
}

/**
 * Opens a Select with a real click, checks that its list opened inside the
 * window (a list outside it froze the window once), and picks an option.
 */
async function choose(label: string, optionText: string): Promise<void> {
  const trigger = await selectTrigger(label);
  await trigger.click();
  const listbox = await $("[role='listbox']");
  await listbox.waitForDisplayed({ timeout: 5_000 });
  let option: El | undefined;
  for (const candidate of await $$("[role='option']")) {
    if ((await candidate.getText()).includes(optionText)) option = candidate;
  }
  expect(option).toBeDefined();
  expect(await insideWindow(option as El)).toBe(true);
  await (option as El).click();
  await listbox.waitForDisplayed({ reverse: true, timeout: 5_000 });
  expect(await trigger.getText()).toContain(optionText);
}

async function bodyText(): Promise<string> {
  return $("body").getText();
}

async function start(): Promise<El> {
  const button = await $("button=Start focus");
  await button.waitForDisplayed();
  await browser.waitUntil(
    async () => (await button.getAttribute("aria-disabled")) === null,
    { timeoutMsg: "Start stayed unavailable (blocklist not chosen?)" },
  );
  return button;
}

// --- Specs ------------------------------------------------------------------

describe("T-3.15 desktop end-to-end", () => {
  before(async () => {
    // The app is up and has found the service.
    await $("h1=Timer").waitForDisplayed({ timeout: 60_000 });
    await $("span*=Service running").waitForDisplayed({ timeout: 60_000 });
  });

  it("creates_a_sites_only_blocklist_from_the_blocklists_page", async () => {
    await goTo("Blocklists");
    await $("button*=New list").click();
    const dialog = await $("[role='dialog']");
    await dialog.waitForDisplayed();
    await (await inputLabelled(dialog, "Name")).setValue(LIST_NAME);
    await dialog.$("button=Create list").click();
    await dialog.waitForDisplayed({ reverse: true });

    const main = await $("main");
    const field = await inputLabelled(main, "Site to block");
    await field.setValue(SITE);
    await main.$("button=Add").click();
    await browser.waitUntil(async () => (await bodyText()).includes("1 site"), {
      timeoutMsg: `${SITE} was not added to ${LIST_NAME}`,
    });
    const text = await bodyText();
    expect(text).toContain(LIST_NAME);
    expect(text).toContain(SITE);
    expect(text).toMatch(/1 site\s*·\s*0 apps/);
  });

  it("starts_a_non_strict_session_and_shows_the_active_session", async () => {
    await goTo("Timer");
    await choose("Blocklist", LIST_NAME);
    await choose("Preset", SHORT_PRESET);
    expect(await bodyText()).toContain("15 / 3 / 10");

    await (await start()).click();

    // The active-session screen: time left, phase and cycle, controls.
    const stop = await $("button=Stop");
    await stop.waitForDisplayed({ timeout: 30_000 });
    const text = await bodyText();
    expect(text).toMatch(/\b1[45]:\d{2}\b/);
    expect(text).toMatch(/Focus\s*·\s*cycle 1 of 4/);
    expect(text).toContain(SITE);
    expect(text).not.toContain("Strict mode on.");
    expect(await stop.getAttribute("aria-disabled")).toBeNull();

    // Outside strict mode, Stop works and the idle screen comes back.
    await stop.click();
    await $("button=Start focus").waitForDisplayed({ timeout: 30_000 });
  });

  it("starts_a_strict_session_after_confirming_and_keeps_stop_disabled", async () => {
    await goTo("Timer");
    await choose("Blocklist", LIST_NAME);
    const strictSwitch = await $("[role='switch']");
    await strictSwitch.click();
    expect(await strictSwitch.getAttribute("aria-checked")).toBe("true");

    await (await start()).click();
    const dialog = await $("[role='alertdialog']");
    await dialog.waitForDisplayed();
    const summary = await dialog.getText();
    expect(summary).toContain("Start a strict session?");
    expect(summary).toMatch(/1 site\s*·\s*0 apps/);

    // Confirming needs the acknowledgment first.
    const confirm = await dialog.$("button=Start strict session");
    expect(await confirm.getAttribute("aria-disabled")).toBe("true");
    await confirm.click();
    expect(await dialog.isDisplayed()).toBe(true);
    await dialog.$("[role='checkbox']").click();
    expect(await confirm.getAttribute("aria-disabled")).toBeNull();
    await confirm.click();

    // The strict session runs, and what would end it is out of reach.
    await $("span*=Strict mode on.").waitForDisplayed({ timeout: 30_000 });
    const stop = await $("button=Stop");
    const pause = await $("button=Pause");
    for (const control of [stop, pause]) {
      expect(await control.getAttribute("aria-disabled")).toBe("true");
    }
    const hintId = await stop.getAttribute("aria-describedby");
    expect(await $(`[id="${hintId}"]`).getText()).toMatch(
      /Available when the session ends/,
    );
    expect(await bodyText()).toMatch(/can.t be stopped until it ends/);

    // Pressing them, for real, changes nothing.
    await stop.click();
    await pause.click();
    await browser.pause(1_000);
    expect(await $("span*=Strict mode on.").isDisplayed()).toBe(true);
    expect(await $("button=Stop").isDisplayed()).toBe(true);
    expect(await $("button=Resume").isExisting()).toBe(false);
    expect(await $("[role='alert']").isExisting()).toBe(false);
  });
});
