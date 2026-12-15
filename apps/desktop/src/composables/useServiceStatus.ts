// SPDX-License-Identifier: MIT OR Apache-2.0

import { computed, type ComputedRef } from "vue";

import { useEngineState } from "./useEngineState";

/**
 * Whether the blocking service answers: `checking` until the first answer,
 * `running` while its last answer arrived, and `notConnected` once the last
 * request failed (the service is stopped, or doesn't answer as the app's
 * service).
 */
export type ServiceStatus = "checking" | "running" | "notConnected";

/**
 * The blocking service's status, read from the session's state
 * (`get_state`): the one request the app always makes, so the status needs
 * no request of its own and changes whenever that state is read again.
 */
export function useServiceStatus(): ComputedRef<ServiceStatus> {
  const { status } = useEngineState();
  return computed(() => {
    switch (status.value) {
      case "pending":
        return "checking";
      case "error":
        return "notConnected";
      default:
        return "running";
    }
  });
}

/**
 * The color of the dot shown before a status's text: the break color while
 * the service runs, as in the mockup (docs/assets/mockups/07-settings.png).
 * The dot only repeats the text, so it is hidden from screen readers.
 */
export const SERVICE_STATUS_DOT: Readonly<Record<ServiceStatus, string>> = {
  checking: "bg-muted-foreground",
  running: "bg-break",
  notConnected: "bg-destructive",
};
