// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.9, the **Settings** page: the choices kept in
// the app survive a restart. Test depth: standard. Criteria from the task's
// brief (numbered as there); the page itself is in t3-9-settings.spec.ts,
// whose contract for finding the controls applies here too.
//
//  - AC-2 "Strict mode by default" is still on after a restart
//      strict_by_default_survives_a_restart
//  - AC-3 the language chosen is kept; System goes back to Windows' language
//      the_language_survives_a_restart_and_system_goes_back_to_windows
//  - AC-4 the theme chosen is kept, over the OS's
//      the_theme_survives_a_restart
//
// How the tests restart the app: they start it as index.html does, by
// running src/main.ts on a `<div id="app">` with a fresh module registry
// (as t0-10-i18n-app.spec.ts does), and restart it by unmounting it,
// resetting the document as a reload would (`<html>` without classes, with
// `lang="en"`) and running src/main.ts again. Only the webview's storage
// survives a restart. Windows asks for English (jsdom's `en-US`) and a light
// theme. The Tauri boundary is the fake of support/t3-2-tauri-fake.ts, reached
// through `globalThis` so that it stays the same one across module resets.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { App } from "vue";
import type { Router } from "vue-router";

import { IDLE_STATE, eventually, tauri } from "./support/t3-2-tauri-fake";
import {
  appWindow,
  installBrowserApis,
  setPrefersDark,
} from "./support/t3-3-shell";
import {
  CLASSIC,
  WORK,
  choose,
  controlsIn,
  controlsNamed,
  isOn,
  labelOf,
  nameOf,
  readableText,
  settle,
} from "./support/t3-4-timer";

interface Shared {
  __t39: { tauri: typeof tauri; appWindow: typeof appWindow };
}

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args?: Record<string, unknown>) =>
    (globalThis as unknown as Shared).__t39.tauri.invoke(command, args),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (
    event: string,
    callback: Parameters<typeof tauri.listen>[1],
  ): ReturnType<typeof tauri.listen> =>
    (globalThis as unknown as Shared).__t39.tauri.listen(event, callback),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => (globalThis as unknown as Shared).__t39.appWindow,
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () =>
    (globalThis as unknown as Shared).__t39.appWindow,
}));

(globalThis as unknown as Shared).__t39 = { tauri, appWindow };

let app: App | undefined;

beforeEach(() => {
  tauri.reset();
  tauri.on("getstate", () => IDLE_STATE);
  tauri.on("getsettings", () => ({ default_preset: CLASSIC }));
  tauri.on("listblocklists", () => ({ items: [WORK], next_offset: null }));
  localStorage.clear();
  installBrowserApis();
  setPrefersDark(false);
});

afterEach(() => {
  app?.unmount();
  app = undefined;
  localStorage.clear();
  document.body.innerHTML = "";
  document.documentElement.className = "";
  vi.unstubAllEnvs();
});

/** Starts the app (again) as index.html does, keeping only web storage. */
async function restart(): Promise<void> {
  app?.unmount();
  app = undefined;
  document.documentElement.className = "";
  document.documentElement.lang = "en";
  document.body.innerHTML = '<div id="app"></div>';
  vi.resetModules();
  vi.stubEnv("DEV", false);
  await import("../../src/main.ts");
  await settle();
  const container = document.querySelector("#app") as
    (Element & { __vue_app__?: App }) | null;
  app = container?.__vue_app__;
  expect(app, "src/main.ts mounts the app on #app").toBeDefined();
}

async function goTo(name: string): Promise<void> {
  const router = app?.config.globalProperties.$router as Router;
  await router.push({ name });
  await settle();
}

function main(): HTMLElement {
  const element = document.querySelector<HTMLElement>("main");
  expect(element, "the app renders a <main>").not.toBeNull();
  return element as HTMLElement;
}

function heading(): string {
  return readableText(main().querySelector("h1") ?? main());
}

function theSwitch(name: RegExp): HTMLElement {
  const found = controlsNamed(main(), "switch", name);
  expect(found, `one switch named ${String(name)}`).toHaveLength(1);
  return found[0];
}

/** Picks an option of the select or radio group whose label matches. */
async function pick(group: RegExp, option: RegExp): Promise<void> {
  const selects = controlsNamed(main(), "combobox", group);
  const groups = [
    ...main().querySelectorAll<HTMLElement>('[role="radiogroup"]'),
  ].filter((element) => group.test(labelOf(element)));
  expect(
    [...selects, ...groups],
    `one select or radio group named ${String(group)}`,
  ).toHaveLength(1);
  if (selects.length === 1) {
    await choose(selects[0], option);
    return;
  }
  const radio = controlsIn(groups[0]).find(
    (r) =>
      (r.getAttribute("role") === "radio" ||
        (r as HTMLInputElement).type === "radio") &&
      option.test(nameOf(r)),
  );
  expect(radio, `the group offers ${String(option)}`).toBeDefined();
  (radio as HTMLElement).click();
  await settle();
}

describe("choices kept across a restart (T-3.9)", () => {
  it("strict_by_default_survives_a_restart", async () => {
    await restart();
    await goTo("settings");
    theSwitch(/\bstrict mode by default\b/i).click();
    await settle();
    expect(isOn(theSwitch(/\bstrict mode by default\b/i))).toBe(true);

    await restart();
    await goTo("timer");

    await eventually(() => {
      expect(isOn(theSwitch(/\bstrict\b/i)), "strict starts on").toBe(true);
    });
    await goTo("settings");
    expect(isOn(theSwitch(/\bstrict mode by default\b/i))).toBe(true);
  });

  it("the_language_survives_a_restart_and_system_goes_back_to_windows", async () => {
    await restart();
    await goTo("settings");
    await pick(/\blanguage\b/i, /^español\b/i);
    expect(heading()).toBe("Ajustes");

    await restart();
    await goTo("settings");
    expect(heading(), "Spanish after the restart").toBe("Ajustes");

    await pick(/\bidioma\b/i, /^sistema\b/i);
    await restart();
    await goTo("settings");
    expect(heading(), "System is Windows' English again").toBe("Settings");
  });

  it("the_theme_survives_a_restart", async () => {
    await restart();
    await goTo("settings");
    expect(document.documentElement.classList.contains("dark")).toBe(false);
    await pick(/\btheme\b/i, /^dark\b/i);
    expect(document.documentElement.classList.contains("dark")).toBe(true);

    await restart();

    expect(
      document.documentElement.classList.contains("dark"),
      "Dark over the light OS after the restart",
    ).toBe(true);
  });
});
