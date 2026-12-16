// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.13, frontend half: the "Launch at login" switch
// in Settings → Behavior. Test depth: standard. Windows is the source of
// truth (the `HKCU\…\Run` entry), which Rust reads and writes through two
// local commands that never reach the service: `get_launch_at_login`
// (resolves with a boolean) and `set_launch_at_login` (args `{ enabled }`).
// What they do is in src-tauri/tests/acceptance_t3_13.rs; their bindings
// are in the amended t3-1-bindings.spec.ts; the capability stays as it is
// (t3-1-permissions.spec.ts: no `autostart:*` permission).
//
//  - LS-1 the switch is labeled and described (aria-labelledby,
//    aria-describedby), reachable with the keyboard, and shows what
//    `get_launch_at_login` says; turning it off calls `set_launch_at_login`
//    once with `{ enabled: false }`, and nothing is kept in the webview's
//    storage or sent to the service
//      the_switch_shows_what_windows_has_and_turning_it_off_asks_rust_once
//  - LS-2 when the change fails, a translated message is announced
//    (role="alert") and the switch shows the real value again (in Spanish,
//    which also checks the label's translation)
//      a_failed_change_shows_a_translated_error_and_the_switch_goes_back
//  - LS-3 strict mode doesn't lock it: during a strict session it can be
//    used and its change is sent
//      the_switch_works_during_a_strict_session
//  - LS-4 the interface uses no plugin's JavaScript API for it: no
//    `@tauri-apps/plugin-autostart` or `plugin-single-instance` import or
//    dependency, no `plugin:autostart|…` command
//      the_interface_uses_no_autostart_or_single_instance_plugin_api
//
// Contract (QA's choices; the rest is the developer's):
//
// - The switch is a `switch` on the Settings page whose label reads like
//   "Launch at login" (en: "launch", "start" or "open", then "login",
//   "log in", "sign-in", "startup" or "Windows"; es: "iniciar", "abrir" or
//   "arrancar", then "inicio de sesión", "iniciar sesión" or "Windows").
// - Rust's failure is `{ code: "launch_at_login_failed" }`.

import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Locale } from "@/i18n";

import { eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  cleanupShell,
  goTo,
  mainArea,
  mountShell,
  type Shell,
} from "./support/t3-3-shell";
import {
  RUNNING_STATES,
  controlsNamed,
  isDisabled,
  isOn,
  serveService,
  settle,
  snapshotText,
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

const SETTINGS_PAGE = NAV_ITEMS[3];

const appRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const SWITCH_LABEL = {
  en: /\b(launch|start|open)\b.*\b(log ?in|sign[- ]in|startup|windows)\b/i,
  es: /\b(iniciar|abrir|arrancar)\b.*\b(inicio de sesión|iniciar sesión|windows)\b/i,
} as const satisfies Record<Locale, RegExp>;

/** A message key shown instead of its translation, e.g. `settings.x.y`. */
const MESSAGE_KEY = /\b[a-z]\w*\.[a-z]\w*\.\w+/i;

/** The Settings page's launch-at-login switch. */
function loginSwitch(shell: Shell, locale: Locale = "en"): HTMLElement {
  const found = controlsNamed(mainArea(shell), "switch", SWITCH_LABEL[locale]);
  expect(
    found.length,
    `the Settings page has one switch labeled ${String(SWITCH_LABEL[locale])}`,
  ).toBe(1);
  return found[0];
}

/** Starts the app in `locale` and opens the Settings page. */
async function openSettings(locale: Locale = "en"): Promise<Shell> {
  const shell = await mountShell({ locale });
  await goTo(shell, SETTINGS_PAGE);
  await settle();
  return shell;
}

beforeEach(() => {
  tauri.reset();
  localStorage.clear();
});

afterEach(() => {
  cleanupShell();
  localStorage.clear();
  vi.restoreAllMocks();
});

/** The fake app: the service, the tray and the notifications answer. */
function serveApp(state?: unknown): void {
  serveService(state === undefined ? {} : { state });
  tauri.on("settraytexts", () => null);
  tauri.on("setnotificationtexts", () => null);
  tauri.on("updatesettings", () => null);
}

describe("launch at login (T-3.13)", () => {
  it("the_switch_shows_what_windows_has_and_turning_it_off_asks_rust_once", async () => {
    serveApp();
    tauri.on("getlaunchatlogin", () => true);
    const shell = await openSettings();

    const toggle = loginSwitch(shell);
    await eventually(() => {
      expect(isOn(loginSwitch(shell)), "on, as Windows has it").toBe(true);
    });
    expect(isDisabled(toggle), "it can be used").toBe(false);
    expect(
      toggle.getAttribute("tabindex"),
      "it is reachable with the keyboard",
    ).not.toBe("-1");
    expect(toggle.getAttribute("aria-labelledby"), "labelled").toBeTruthy();
    const described = (toggle.getAttribute("aria-describedby") ?? "")
      .split(/\s+/)
      .filter((id) => id !== "")
      .map((id) => document.getElementById(id)?.textContent?.trim() ?? "")
      .join(" ");
    expect(described, "described by a visible text").not.toBe("");
    expect(described, "translated, not a message key").not.toMatch(MESSAGE_KEY);
    const stored = localStorage.length;

    loginSwitch(shell).click();
    await settle();

    await eventually(() => {
      expect(tauri.argsOf("setlaunchatlogin"), "asked once").toEqual([
        { enabled: false },
      ]);
    });
    expect(isOn(loginSwitch(shell)), "now off").toBe(false);
    expect(localStorage.length, "nothing kept in the webview").toBe(stored);
    expect(tauri.count("updatesettings"), "nothing sent to the service").toBe(
      0,
    );
  });

  it("a_failed_change_shows_a_translated_error_and_the_switch_goes_back", async () => {
    serveApp();
    tauri.on("getlaunchatlogin", () => false);
    tauri.on("setlaunchatlogin", () => {
      throw { code: "launch_at_login_failed" };
    });
    const shell = await openSettings("es");
    expect(isOn(loginSwitch(shell, "es")), "off, as Windows has it").toBe(
      false,
    );
    const before = snapshotText();

    loginSwitch(shell, "es").click();
    await settle();

    await eventually(() => {
      expect(tauri.count("setlaunchatlogin"), "asked once").toBe(1);
      expect(isOn(loginSwitch(shell, "es")), "back to what Windows has").toBe(
        false,
      );
      const alerts = [
        ...mainArea(shell).querySelectorAll<HTMLElement>('[role="alert"]'),
      ]
        .map((alert) => alert.textContent?.trim() ?? "")
        .filter((text) => text !== "");
      expect(alerts.length, "the failure is announced").toBeGreaterThan(0);
    });
    const message = textAddedSince(before);
    expect(message, "a message appeared").not.toBe("");
    expect(message, "translated, not a message key").not.toMatch(MESSAGE_KEY);
    expect(message, "in Spanish, not the code").not.toMatch(
      /launch_at_login_failed/,
    );
  });

  it("the_switch_works_during_a_strict_session", async () => {
    serveApp(RUNNING_STATES["strict focus"]);
    tauri.on("getlaunchatlogin", () => false);
    const shell = await openSettings();

    const toggle = loginSwitch(shell);
    expect(isDisabled(toggle), "strict mode doesn't lock it").toBe(false);
    toggle.click();
    await settle();

    await eventually(() => {
      expect(tauri.argsOf("setlaunchatlogin")).toEqual([{ enabled: true }]);
    });
    expect(isOn(loginSwitch(shell)), "now on").toBe(true);
  });

  it("the_interface_uses_no_autostart_or_single_instance_plugin_api", () => {
    const pkg = JSON.parse(
      readFileSync(join(appRoot, "package.json"), "utf8"),
    ) as Record<string, Record<string, string> | undefined>;
    const deps = Object.keys({
      ...pkg.dependencies,
      ...pkg.devDependencies,
    });
    expect(deps, "no plugin package").not.toContain(
      "@tauri-apps/plugin-autostart",
    );
    expect(deps, "no plugin package").not.toContain(
      "@tauri-apps/plugin-single-instance",
    );

    const sources: string[] = [];
    const walk = (dir: string): void => {
      for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) walk(path);
        else if (/\.(ts|vue|js)$/.test(name)) sources.push(path);
      }
    };
    walk(join(appRoot, "src"));
    for (const path of sources) {
      expect(
        readFileSync(path, "utf8"),
        `${path} uses no plugin API for launch at login or single instance`,
      ).not.toMatch(
        /@tauri-apps\/plugin-(autostart|single-instance)|plugin:(autostart|single-instance)\|/,
      );
    }
  });
});
