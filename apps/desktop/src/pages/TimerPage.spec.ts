// SPDX-License-Identifier: MIT OR Apache-2.0

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { createAppI18n } from "@/i18n";
import { createAppRouter } from "@/router";

import TimerPage from "./TimerPage.vue";

// The service, at rest: no session, the classic preset as the default, and
// two blocklists.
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
  onServiceEvent: () => Promise.resolve(() => {}),
}));

let wrapper: VueWrapper | undefined;

/** Mounts the page in the document, since the open lists render in <body>. */
async function mountPage(): Promise<HTMLElement> {
  const host = document.createElement("div");
  document.body.appendChild(host);
  wrapper = mount(TimerPage, {
    attachTo: host,
    global: {
      plugins: [
        createAppI18n("en"),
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
