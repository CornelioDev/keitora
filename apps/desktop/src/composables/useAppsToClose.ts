// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  onScopeDispose,
  readonly,
  ref,
  shallowReadonly,
  shallowRef,
} from "vue";

import { listAppsToClose } from "@/services/ipc";

/** How long an answer may take before the session goes on without it. */
export const APPS_TO_CLOSE_LIMIT_MS = 2_000;

/**
 * The names the service answers, or none if it fails or takes longer than
 * {@link APPS_TO_CLOSE_LIMIT_MS}: the warning is a notice, and never keeps
 * a session from starting.
 */
async function namesInTime(blocklistId: string): Promise<string[]> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const limit = new Promise<string[]>((resolve) => {
    timer = setTimeout(() => resolve([]), APPS_TO_CLOSE_LIMIT_MS);
  });
  try {
    return await Promise.race([listAppsToClose(blocklistId), limit]);
  } catch {
    return [];
  } finally {
    clearTimeout(timer);
  }
}

/**
 * Which open apps a session with a blocklist would close at once
 * (`list_apps_to_close`), read afresh by each `ask()`: nothing is cached, as
 * the user may close them meanwhile. An `ask()` replaces the one before,
 * whose answer is dropped, and `stop()` drops the current one.
 */
export function useAppsToClose() {
  /** The apps' names, in the service's order; none until they are read. */
  const names = shallowRef<string[]>([]);
  /** Whether an answer is awaited. */
  const asking = ref(false);

  /** Counts the questions, so that only the latest one's answer is used. */
  let generation = 0;

  /**
   * Asks about a blocklist, and resolves once `names` holds the answer, or
   * nothing if it couldn't be read in time. Resolves to whether the answer
   * still counts: `false` if another `ask()` or a `stop()` came first.
   */
  async function ask(blocklistId: string): Promise<boolean> {
    generation += 1;
    const mine = generation;
    names.value = [];
    asking.value = true;
    const answer = await namesInTime(blocklistId);
    if (mine !== generation) return false;
    names.value = answer;
    asking.value = false;
    return true;
  }

  function stop(): void {
    generation += 1;
    asking.value = false;
  }

  onScopeDispose(stop);

  return { names: shallowReadonly(names), asking: readonly(asking), ask, stop };
}
