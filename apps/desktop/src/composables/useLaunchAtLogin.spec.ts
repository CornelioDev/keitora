// SPDX-License-Identifier: MIT OR Apache-2.0

import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { defineComponent, h } from "vue";

const hoisted = vi.hoisted(() => ({
  getLaunchAtLogin: vi.fn<() => Promise<boolean>>(),
  setLaunchAtLogin: vi.fn<(enabled: boolean) => Promise<void>>(),
}));
vi.mock("@/services/ipc", () => ({
  getLaunchAtLogin: hoisted.getLaunchAtLogin,
  setLaunchAtLogin: hoisted.setLaunchAtLogin,
}));

import { useLaunchAtLogin, type LaunchAtLogin } from "./useLaunchAtLogin";

const FAILED = { code: "launch_at_login_failed" };

async function mountComposable(): Promise<LaunchAtLogin> {
  let state: LaunchAtLogin | undefined;
  mount(
    defineComponent({
      setup() {
        state = useLaunchAtLogin();
        return () => h("div");
      },
    }),
  );
  await flushPromises();
  if (state === undefined) throw new Error("the composable ran");
  return state;
}

beforeEach(() => {
  hoisted.getLaunchAtLogin.mockReset();
  hoisted.setLaunchAtLogin.mockReset();
});

describe("useLaunchAtLogin", () => {
  it("reads what Windows has when mounted", async () => {
    hoisted.getLaunchAtLogin.mockResolvedValue(true);
    const state = await mountComposable();

    expect(state.enabled.value).toBe(true);
    expect(state.failure.value).toBeNull();
  });

  it("stays unknown and says so when the read fails", async () => {
    hoisted.getLaunchAtLogin.mockRejectedValue(FAILED);
    const state = await mountComposable();

    expect(state.enabled.value).toBeNull();
    expect(state.failure.value).toBe("read");
  });

  it("shows a change at once and keeps it when Windows takes it", async () => {
    hoisted.getLaunchAtLogin.mockResolvedValue(false);
    hoisted.setLaunchAtLogin.mockResolvedValue(undefined);
    const state = await mountComposable();

    const change = state.setEnabled(true);
    expect(state.enabled.value, "shown at once").toBe(true);
    expect(state.changing.value).toBe(true);
    await change;

    expect(hoisted.setLaunchAtLogin).toHaveBeenCalledExactlyOnceWith(true);
    expect(state.enabled.value).toBe(true);
    expect(state.changing.value).toBe(false);
    expect(state.failure.value).toBeNull();
  });

  it("goes back to what Windows has when a change fails", async () => {
    hoisted.getLaunchAtLogin.mockResolvedValue(false);
    hoisted.setLaunchAtLogin.mockRejectedValue(FAILED);
    const state = await mountComposable();

    await state.setEnabled(true);

    expect(state.enabled.value).toBe(false);
    expect(state.failure.value).toBe("change");
    expect(hoisted.getLaunchAtLogin).toHaveBeenCalledTimes(2);
  });

  it("keeps the earlier value when neither the change nor the read works", async () => {
    hoisted.getLaunchAtLogin.mockResolvedValueOnce(true);
    hoisted.getLaunchAtLogin.mockRejectedValue(FAILED);
    hoisted.setLaunchAtLogin.mockRejectedValue(FAILED);
    const state = await mountComposable();

    await state.setEnabled(false);

    expect(state.enabled.value).toBe(true);
    expect(state.failure.value, "the change's failure is the one shown").toBe(
      "change",
    );
  });

  it("ignores another change while one is on its way", async () => {
    hoisted.getLaunchAtLogin.mockResolvedValue(false);
    let finish: () => void = () => undefined;
    hoisted.setLaunchAtLogin.mockReturnValue(
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
    );
    const state = await mountComposable();

    const first = state.setEnabled(true);
    await state.setEnabled(false);
    finish();
    await first;

    expect(hoisted.setLaunchAtLogin).toHaveBeenCalledExactlyOnceWith(true);
    expect(state.enabled.value).toBe(true);
  });
});
