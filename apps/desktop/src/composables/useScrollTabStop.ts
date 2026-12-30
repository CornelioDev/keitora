// SPDX-License-Identifier: MIT OR Apache-2.0

import { useResizeObserver } from "@vueuse/core";
import { ref, type Ref } from "vue";

/**
 * The `tabindex` of a scroll container with nothing focusable in it: `0`
 * while its content doesn't fit, so that the keyboard can reach and scroll
 * it, and `undefined` while it fits, so that it isn't an empty tab stop.
 *
 * The webview makes such containers focusable on its own, but the focus
 * trap of a dialog doesn't see that and skips them.
 *
 * The container must be sized by its content up to its limit, so that its
 * own size changes when it starts or stops scrolling.
 */
export function useScrollTabStop(
  container: Readonly<Ref<HTMLElement | null>>,
): Readonly<Ref<0 | undefined>> {
  const tabStop = ref<0 | undefined>();
  useResizeObserver(container, ([entry]) => {
    if (entry === undefined) return;
    const { scrollHeight, clientHeight } = entry.target;
    tabStop.value = scrollHeight > clientHeight ? 0 : undefined;
  });
  return tabStop;
}
