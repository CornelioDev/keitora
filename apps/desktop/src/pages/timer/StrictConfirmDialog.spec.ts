// SPDX-License-Identifier: MIT OR Apache-2.0

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { createAppI18n } from "@/i18n";

import StrictConfirmDialog from "./StrictConfirmDialog.vue";

const hoisted = vi.hoisted(() => ({ listAppsToClose: vi.fn() }));
vi.mock("@/services/ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/services/ipc")>()),
  getBlocklist: () => Promise.reject({ code: "internal" }),
  listAppsToClose: hoisted.listAppsToClose,
  onServiceEvent: () => Promise.resolve(() => {}),
}));

const CLASSIC = {
  focus_min: 25,
  short_break_min: 5,
  long_break_min: 15,
  cycles: 4,
};
const WORK = { id: "work", name: "Work", color: "#3366ff" };

let wrapper: VueWrapper | undefined;

beforeEach(() => {
  hoisted.listAppsToClose.mockReset().mockResolvedValue([]);
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = undefined;
  document.body.innerHTML = "";
});

async function settle(): Promise<void> {
  for (let round = 0; round < 5; round += 1) await flushPromises();
}

/** Opens the dialog and checks its acknowledgment. */
async function openAcknowledged(): Promise<VueWrapper> {
  const host = document.createElement("div");
  document.body.appendChild(host);
  wrapper = mount(StrictConfirmDialog, {
    attachTo: host,
    props: {
      open: true,
      blocklist: WORK,
      preset: CLASSIC,
      endsAt: new Date(2026, 11, 14, 14, 10),
      pending: false,
      error: null,
    },
    global: {
      plugins: [
        createAppI18n("en"),
        [VueQueryPlugin, { queryClient: new QueryClient() }],
      ],
    },
  });
  await settle();
  checkbox().click();
  await settle();
  expect(checkbox().getAttribute("aria-checked")).toBe("true");
  return wrapper;
}

function checkbox(): HTMLElement {
  const found = document.querySelector<HTMLElement>('[role="checkbox"]');
  expect(found).not.toBeNull();
  return found as HTMLElement;
}

describe("StrictConfirmDialog", () => {
  it.each([
    ["another blocklist", { blocklist: { ...WORK, id: "social" } }],
    ["a renamed blocklist", { blocklist: { ...WORK, name: "Deep work" } }],
    ["another preset", { preset: { ...CLASSIC, cycles: 2 } }],
  ])("asks for the acknowledgment again for %s", async (_, change) => {
    const dialog = await openAcknowledged();

    await dialog.setProps(change);
    await settle();

    expect(checkbox().getAttribute("aria-checked")).toBe("false");
  });

  it("keeps the acknowledgment when nothing it sums up changes", async () => {
    const dialog = await openAcknowledged();

    await dialog.setProps({ blocklist: { ...WORK }, preset: { ...CLASSIC } });
    await settle();

    expect(checkbox().getAttribute("aria-checked")).toBe("true");
  });

  it("asks which open apps close once per opening, and for another blocklist", async () => {
    hoisted.listAppsToClose.mockResolvedValue(["Zoom"]);
    const dialog = await openAcknowledged();
    expect(document.body.textContent).toContain("Zoom");
    await dialog.setProps({ endsAt: new Date(2026, 11, 14, 14, 11) });
    await settle();
    expect(hoisted.listAppsToClose.mock.calls).toEqual([["work"]]);

    hoisted.listAppsToClose.mockResolvedValue([]);
    await dialog.setProps({ blocklist: { ...WORK, id: "social" } });
    await settle();
    expect(document.body.textContent).not.toContain("Zoom");
    await dialog.setProps({ open: false });
    await dialog.setProps({ open: true });
    await settle();
    expect(hoisted.listAppsToClose.mock.calls).toEqual([
      ["work"],
      ["social"],
      ["social"],
    ]);
  });

  it("stops pointing the confirm button at the acknowledgment once checked", async () => {
    await openAcknowledged();

    const confirm = [...document.querySelectorAll("button")].find((button) =>
      /start strict/i.test(button.textContent ?? ""),
    );
    expect(confirm).toBeDefined();
    expect(confirm?.getAttribute("aria-disabled")).toBeNull();
    expect(confirm?.hasAttribute("aria-describedby")).toBe(false);
  });
});
