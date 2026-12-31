// SPDX-License-Identifier: MIT OR Apache-2.0

import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, describe, expect, it } from "vitest";

import { createAppI18n } from "@/i18n";

import CloseAppsDialog from "./CloseAppsDialog.vue";

let wrapper: VueWrapper | undefined;

afterEach(() => {
  wrapper?.unmount();
  wrapper = undefined;
  document.body.innerHTML = "";
});

async function openDialog(
  props: { pending?: boolean; error?: string | null } = {},
): Promise<HTMLElement> {
  const host = document.createElement("div");
  document.body.appendChild(host);
  wrapper = mount(CloseAppsDialog, {
    attachTo: host,
    props: {
      open: true,
      names: ["Zoom", "Discord"],
      pending: false,
      error: null,
      ...props,
    },
    global: { plugins: [createAppI18n("en")] },
  });
  for (let round = 0; round < 5; round += 1) await flushPromises();
  const dialog = document.querySelector<HTMLElement>("[role=alertdialog]");
  expect(dialog, "an open alert dialog").not.toBeNull();
  return dialog as HTMLElement;
}

function button(dialog: HTMLElement, name: string): HTMLElement {
  const found = [...dialog.querySelectorAll("button")].find(
    (candidate) => candidate.textContent?.trim() === name,
  );
  expect(found, `the ${name} button`).toBeDefined();
  return found as HTMLElement;
}

describe("CloseAppsDialog", () => {
  it("lists the apps in order and focuses Cancel", async () => {
    const dialog = await openDialog();

    const items = [...dialog.querySelectorAll("li")];
    expect(items.map((item) => item.textContent?.trim())).toEqual([
      "Zoom",
      "Discord",
    ]);
    expect(document.activeElement).toBe(button(dialog, "Cancel"));
  });

  it("only asks to start, and leaves closing to the page", async () => {
    const dialog = await openDialog();

    button(dialog, "Start and close them").click();

    expect(wrapper?.emitted("confirm")).toHaveLength(1);
    expect(wrapper?.emitted("update:open")).toBeUndefined();
  });

  it("can't be confirmed again while the session starts", async () => {
    const dialog = await openDialog({ pending: true });

    const confirm = button(dialog, "Start and close them");
    confirm.click();

    expect(confirm.getAttribute("aria-disabled")).toBe("true");
    expect(wrapper?.emitted("confirm")).toBeUndefined();
  });

  it("announces why the session didn't start", async () => {
    const dialog = await openDialog({ error: "It didn't start." });

    expect(dialog.querySelector("[role=alert]")?.textContent).toContain(
      "It didn't start.",
    );
  });
});
