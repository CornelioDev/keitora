// SPDX-License-Identifier: MIT OR Apache-2.0

import { useQueryClient } from "@tanstack/vue-query";
import { readonly, ref } from "vue";

import {
  pauseSession,
  resumeSession,
  skipBreak,
  stopSession,
} from "@/services/ipc";

import { queryKeys } from "./queryKeys";
import { errorCode } from "./useStartSession";

/** What a person can ask of a running session. */
export type SessionAction = "pause" | "resume" | "stop" | "skip";

const COMMANDS: Record<SessionAction, () => Promise<void>> = {
  pause: pauseSession,
  resume: resumeSession,
  // No text: a `random_text` lock's stop flow doesn't exist yet.
  stop: () => stopSession(),
  skip: skipBreak,
};

/**
 * Sends the requests that change a running session, one at a time: `run`
 * sends nothing while another request is pending. The service answers a
 * change with a `state_changed` event, which updates the page; a refusal
 * leaves its code in `error` (until the next request) and reads the state
 * again, since the page may have shown an outdated one.
 *
 * Whether a request is allowed is the service's decision: a strict session
 * refuses them all. The page also disables them, but only as a courtesy.
 */
export function useSessionControls() {
  const queryClient = useQueryClient();
  const pending = ref<SessionAction | null>(null);
  const error = ref<string | null>(null);

  async function run(action: SessionAction): Promise<void> {
    // Set before the first `await`, so a second press in the same tick is
    // refused too.
    if (pending.value !== null) return;
    pending.value = action;
    error.value = null;
    try {
      await COMMANDS[action]();
    } catch (failure) {
      error.value = errorCode(failure);
      await queryClient.invalidateQueries({ queryKey: queryKeys.engineState });
    } finally {
      pending.value = null;
    }
  }

  return { run, pending: readonly(pending), error: readonly(error) };
}
