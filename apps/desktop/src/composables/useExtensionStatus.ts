// SPDX-License-Identifier: MIT OR Apache-2.0

import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { computed, watch, type ComputedRef } from "vue";

import { getExtensionStatus } from "@/services/ipc";
import type { Browser, BrowserStatus, ExtensionState } from "@/services/types";

import { queryKeys } from "./queryKeys";
import { useServiceEvents } from "./useServiceEvents";
import { useServiceStatus } from "./useServiceStatus";

/** The browsers the extension supports, in the order the app lists them. */
export const BROWSERS: readonly Browser[] = ["chrome", "edge", "brave"];

/**
 * What the app shows of a browser's extension: the service's status, or
 * `unknown` while the service can't be reached or hasn't answered.
 */
export type ShownExtensionState = ExtensionState | "unknown";

/** One browser and what the app shows of its extension. */
export interface ExtensionRow {
  browser: Browser;
  status: ShownExtensionState;
}

/** The message key, under `extension.status`, of each status. */
export const EXTENSION_STATUS_KEY: Readonly<
  Record<ShownExtensionState, string>
> = {
  active: "active",
  no_site_access: "noSiteAccess",
  inactive: "inactive",
  unknown: "unknown",
};

/**
 * In how many browsers the extension is active, for the sidebar's summary
 * (T-6.14), or `undefined` while no browser's status is known.
 */
export function countActiveBrowsers(
  rows: readonly ExtensionRow[],
): number | undefined {
  if (rows.every((row) => row.status === "unknown")) {
    return undefined;
  }
  return rows.filter((row) => row.status === "active").length;
}

/**
 * Each supported browser's extension status (T-4.6), read with
 * `get_extension_status` and kept current by `extension_status_changed`.
 * It is read again when the service answers again after it couldn't be
 * reached, and every status reads `unknown` meanwhile.
 */
export function useExtensionStatus(): ComputedRef<ExtensionRow[]> {
  const queryClient = useQueryClient();
  const serviceStatus = useServiceStatus();
  const query = useQuery({
    queryKey: queryKeys.extensionStatus,
    queryFn: getExtensionStatus,
  });

  useServiceEvents((event) => {
    if (event.type === "extension_status_changed") {
      queryClient.setQueryData<BrowserStatus[]>(
        queryKeys.extensionStatus,
        event.browsers,
      );
    }
  });

  watch(serviceStatus, (status, before) => {
    if (status === "running" && before === "notConnected") {
      void queryClient.invalidateQueries({
        queryKey: queryKeys.extensionStatus,
      });
    }
  });

  return computed(() => {
    const known =
      serviceStatus.value !== "notConnected" && !query.isError.value
        ? query.data.value
        : undefined;
    return BROWSERS.map((browser) => ({
      browser,
      status:
        known?.find((entry) => entry.browser === browser)?.status ?? "unknown",
    }));
  });
}
