// SPDX-License-Identifier: MIT OR Apache-2.0

import { useQueryClient } from "@tanstack/vue-query";
import { computed } from "vue";

import { isStrictSession } from "@/lib/session";

import { queryKeys } from "./queryKeys";
import { useCountdown } from "./useCountdown";
import { useEngineState } from "./useEngineState";

/**
 * Whether a strict session runs now, so that nothing it locks can be
 * edited, and when it should end (an estimate, for display only; `null`
 * when unknown). It follows the service's state; a state not read yet
 * locks nothing, since the service refuses a locked edit anyway.
 */
export function useStrictLock() {
  const queryClient = useQueryClient();
  const { data: state, dataUpdatedAt } = useEngineState();

  const locked = computed(
    () => state.value !== undefined && isStrictSession(state.value),
  );

  // When the phase's count runs out, the session may have ended: read it.
  const { endsAt } = useCountdown(state, dataUpdatedAt, () => {
    void queryClient.invalidateQueries({ queryKey: queryKeys.engineState });
  });

  return { locked, endsAt };
}
