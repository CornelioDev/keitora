// SPDX-License-Identifier: MIT OR Apache-2.0

import { useQueryClient } from "@tanstack/vue-query";
import { readonly, ref } from "vue";

import { startSession } from "@/services/ipc";
import type { StartSessionRequest } from "@/services/types";

import { queryKeys } from "./queryKeys";

/**
 * The `code` of a failed command (`ServiceError`), or `unknown` when what it
 * rejected with has none.
 */
export function errorCode(error: unknown): string {
  if (typeof error === "object" && error !== null && "code" in error) {
    const { code } = error;
    if (typeof code === "string" && code !== "") return code;
  }
  return "unknown";
}

/**
 * Starts sessions, one request at a time. `start` sends `start_session`
 * unless a request is already pending, then fetches the session's state
 * again, since the service sends no event for the start it was asked for.
 * While the request (and that fetch) runs, `pending` is true; if it fails,
 * `error` holds the error's code until the next attempt.
 */
export function useStartSession() {
  const queryClient = useQueryClient();
  const pending = ref(false);
  const error = ref<string | null>(null);

  async function start(request: StartSessionRequest): Promise<void> {
    // Set before the first `await`, so a second press in the same tick is
    // refused too.
    if (pending.value) return;
    pending.value = true;
    error.value = null;
    try {
      await startSession(request);
      await queryClient.invalidateQueries({ queryKey: queryKeys.engineState });
    } catch (failure) {
      error.value = errorCode(failure);
    } finally {
      pending.value = false;
    }
  }

  return { start, pending: readonly(pending), error: readonly(error) };
}
