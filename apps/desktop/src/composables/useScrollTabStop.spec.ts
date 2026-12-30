// SPDX-License-Identifier: MIT OR Apache-2.0

import { mount } from "@vue/test-utils";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { defineComponent, h, nextTick, ref } from "vue";

import { useScrollTabStop } from "./useScrollTabStop";

/** Reports a new size of the observed container, as the webview would. */
let resized: (scrollHeight: number, clientHeight: number) => void;

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: (entries: { target: object }[]) => void) {
        resized = (scrollHeight, clientHeight) => {
          callback([{ target: { scrollHeight, clientHeight } }]);
        };
      }
      observe(): void {}
      disconnect(): void {}
    },
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

it("is a tab stop only while its content doesn't fit", async () => {
  const wrapper = mount(
    defineComponent(() => {
      const container = ref<HTMLElement | null>(null);
      const tabStop = useScrollTabStop(container);
      return () => h("div", { ref: container, tabindex: tabStop.value });
    }),
  );
  await nextTick();
  expect(wrapper.attributes("tabindex")).toBeUndefined();

  resized(400, 300);
  await nextTick();
  expect(wrapper.attributes("tabindex")).toBe("0");

  resized(300, 300);
  await nextTick();
  expect(wrapper.attributes("tabindex")).toBeUndefined();
  wrapper.unmount();
});
