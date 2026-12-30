// SPDX-License-Identifier: MIT OR Apache-2.0

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { createAppI18n, type Locale } from "@/i18n";
import { createAppRouter } from "@/router";
import { useUiStore } from "@/stores/ui";

import TimerPage from "./TimerPage.vue";

// The service, at rest: no session, the classic preset as the default, and
// two blocklists. Starting a session fails, as with the service stopped, and
// no open app would be closed unless a test says so.
const hoisted = vi.hoisted(() => ({
  listAppsToClose: vi.fn(),
  startSession: vi.fn(),
}));
vi.mock("@/services/ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/services/ipc")>()),
  getState: () =>
    Promise.resolve({
      phase: "idle",
      cycle: 0,
      remaining_ms: 0,
      paused: false,
      lock: null,
      blocklist_id: null,
      preset: null,
      started_at_unix_ms: null,
      session_remaining_ms: null,
    }),
  getSettings: () =>
    Promise.resolve({
      default_preset: {
        focus_min: 25,
        short_break_min: 5,
        long_break_min: 15,
        cycles: 4,
      },
    }),
  listBlocklists: () =>
    Promise.resolve({
      items: [
        { id: "work", name: "Work", color: "#3366ff" },
        { id: "social", name: "Social", color: "#ff3366" },
      ],
      next_offset: null,
    }),
  getBlocklist: () => Promise.reject({ code: "internal" }),
  listAppsToClose: hoisted.listAppsToClose,
  startSession: hoisted.startSession,
  onServiceEvent: () => Promise.resolve(() => {}),
}));

let wrapper: VueWrapper | undefined;

/** Mounts the page in the document, since the open lists render in <body>. */
async function mountPage(locale: Locale = "en"): Promise<HTMLElement> {
  const host = document.createElement("div");
  document.body.appendChild(host);
  wrapper = mount(TimerPage, {
    attachTo: host,
    global: {
      plugins: [
        createAppI18n(locale),
        createPinia(),
        [VueQueryPlugin, { queryClient: new QueryClient() }],
        createAppRouter(),
      ],
    },
  });
  for (let round = 0; round < 5; round += 1) await flushPromises();
  return host;
}

/** The select labelled `name`. */
function combobox(host: HTMLElement, name: string): HTMLElement {
  const found = [...host.querySelectorAll<HTMLElement>("[role=combobox]")].find(
    (element) => {
      const label = document.getElementById(
        element.getAttribute("aria-labelledby") ?? "",
      );
      return label?.textContent?.trim() === name;
    },
  );
  expect(found, `the ${name} select`).toBeDefined();
  return found as HTMLElement;
}

/** A press of the left mouse button on `element`: down, up, then click. */
async function mouseClick(element: HTMLElement): Promise<void> {
  const init = { bubbles: true, cancelable: true, button: 0 };
  element.dispatchEvent(
    new PointerEvent("pointerdown", { ...init, pointerType: "mouse" }),
  );
  element.dispatchEvent(new MouseEvent("mousedown", init));
  await flushPromises();
  element.dispatchEvent(
    new PointerEvent("pointerup", { ...init, pointerType: "mouse" }),
  );
  element.dispatchEvent(new MouseEvent("mouseup", init));
  element.dispatchEvent(new MouseEvent("click", { ...init, detail: 1 }));
  for (let round = 0; round < 3; round += 1) await flushPromises();
}

/** The open list of options. */
function openListbox(): HTMLElement {
  const listbox = document.querySelector<HTMLElement>("[role=listbox]");
  expect(listbox, "an open list of options").not.toBeNull();
  return listbox as HTMLElement;
}

/** Adds `value` as `target[key]` if jsdom lacks it. */
function defineIfMissing(target: object, key: string, value: unknown): void {
  if (!(key in target)) {
    Object.defineProperty(target, key, {
      configurable: true,
      writable: true,
      value,
    });
  }
}

beforeEach(() => {
  hoisted.listAppsToClose.mockReset().mockResolvedValue([]);
  hoisted.startSession
    .mockReset()
    .mockRejectedValue({ code: "service_unavailable" });
  // Browser APIs that reka-ui's select uses and jsdom lacks.
  defineIfMissing(
    globalThis,
    "ResizeObserver",
    class {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    },
  );
  defineIfMissing(Element.prototype, "scrollIntoView", () => {});
  defineIfMissing(Element.prototype, "hasPointerCapture", () => false);
  defineIfMissing(Element.prototype, "releasePointerCapture", () => {});
});

afterEach(() => {
  vi.useRealTimers();
  wrapper?.unmount();
  wrapper = undefined;
  document.body.innerHTML = "";
  document.body.removeAttribute("style");
});

describe("TimerPage selects, with the mouse", () => {
  // An open list that reka-ui could not place stays outside the window,
  // where it can't be clicked, while the rest of the window ignores the
  // mouse: it happened when a trigger had no SelectValue.
  it.each(["Preset", "Blocklist"])(
    "places the open %s list over its trigger",
    async (name) => {
      const host = await mountPage();

      await mouseClick(combobox(host, name));

      const placed = openListbox().parentElement as HTMLElement;
      expect(placed.style.position).toBe("fixed");
      expect(placed.style.top !== "" || placed.style.bottom !== "").toBe(true);
      expect(placed.style.left !== "" || placed.style.right !== "").toBe(true);
    },
  );

  // While a list is open, reka-ui makes the rest of the window ignore the
  // mouse (`pointer-events: none` on <body>); choosing must undo that.
  it("chooses a preset and gives the window back the mouse", async () => {
    const host = await mountPage();

    await mouseClick(combobox(host, "Preset"));
    expect(document.body.style.pointerEvents).toBe("none");
    const short = [
      ...openListbox().querySelectorAll<HTMLElement>("[role=option]"),
    ].find((option) => option.textContent?.includes("Short"));
    expect(short, "the Short option").toBeDefined();
    await mouseClick(short as HTMLElement);

    expect(document.querySelector("[role=listbox]")).toBeNull();
    expect(document.body.style.pointerEvents).toBe("");
    expect(host.textContent).toContain("Focus 15");
    expect(combobox(host, "Preset").textContent).toContain("Short");
  });
});

describe("TimerPage end time", () => {
  // Spanish says "a la 1:05" but "a las 14:10": the hour is the plural count.
  it("takes the singular article at one o'clock in Spanish", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 11, 14, 22, 55, 0));

    const host = await mountPage("es");

    expect(host.textContent).toMatch(/Terminaría a la 1:05\b/);
  });
});

/** The open alert dialog. */
function dialog(): HTMLElement {
  const found = document.querySelector<HTMLElement>("[role=alertdialog]");
  expect(found, "an open alert dialog").not.toBeNull();
  return found as HTMLElement;
}

function buttonIn(root: HTMLElement, text: string): HTMLElement {
  const found = [...root.querySelectorAll<HTMLElement>("button")].find(
    (button) => button.textContent?.trim() === text,
  );
  expect(found, `the ${text} button`).toBeDefined();
  return found as HTMLElement;
}

async function press(element: HTMLElement): Promise<void> {
  element.click();
  for (let round = 0; round < 5; round += 1) await flushPromises();
}

describe("TimerPage strict confirmation", () => {
  // A failed start shows its error in the dialog; opening the dialog again
  // starts afresh, without the old error.
  it("shows a failed start's error until the dialog opens again", async () => {
    const host = await mountPage();
    await press(
      host.querySelector<HTMLElement>("[role=switch]") as HTMLElement,
    );
    await press(buttonIn(host, "Start focus"));

    await press(
      dialog().querySelector<HTMLElement>("[role=checkbox]") as HTMLElement,
    );
    await press(buttonIn(dialog(), "Start strict session"));
    expect(dialog().querySelector("[role=alert]")?.textContent).toContain(
      "service isn't running",
    );

    await press(buttonIn(dialog(), "Cancel"));
    expect(document.querySelector("[role=alertdialog]")).toBeNull();
    await press(buttonIn(host, "Start focus"));
    expect(dialog().querySelector("[role=alert]")).toBeNull();
  });
});

describe("TimerPage warning before closing apps", () => {
  const CLASSIC = {
    focus_min: 25,
    short_break_min: 5,
    long_break_min: 15,
    cycles: 4,
  };

  it("starts exactly what the warning was about, and shows why it failed", async () => {
    hoisted.listAppsToClose.mockResolvedValue(["Zoom"]);
    const host = await mountPage();
    await press(buttonIn(host, "Start focus"));

    // The choice changes behind the open warning.
    useUiStore().selectBlocklist("social");
    await flushPromises();
    await press(buttonIn(dialog(), "Start and close them"));

    expect(hoisted.startSession).toHaveBeenCalledExactlyOnceWith({
      blocklist_id: "work",
      preset: CLASSIC,
      lock: { kind: "none" },
    });
    const alerts = document.querySelectorAll("[role=alert]");
    expect(alerts, "the error is announced once").toHaveLength(1);
    expect(dialog().contains(alerts[0])).toBe(true);
  });

  it.each([
    ["another blocklist", () => useUiStore().selectBlocklist("social")],
    ["strict mode", () => useUiStore().setStrictRequested(true)],
  ])("does nothing if %s was chosen while it asked", async (_, change) => {
    for (const names of [["Zoom"], []]) {
      let answer: (names: string[]) => void = () => {};
      hoisted.listAppsToClose.mockReturnValue(
        new Promise<string[]>((resolve) => {
          answer = resolve;
        }),
      );
      const host = await mountPage();
      await press(buttonIn(host, "Start focus"));

      change();
      answer(names);
      for (let round = 0; round < 5; round += 1) await flushPromises();

      expect(document.querySelector("[role=alertdialog]")).toBeNull();
      expect(hoisted.startSession).not.toHaveBeenCalled();
      wrapper?.unmount();
      document.body.innerHTML = "";
    }
  });
});
