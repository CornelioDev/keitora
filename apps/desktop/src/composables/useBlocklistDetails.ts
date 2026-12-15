// SPDX-License-Identifier: MIT OR Apache-2.0

import { useQueries } from "@tanstack/vue-query";
import { computed, type Ref } from "vue";

import { getBlocklist } from "@/services/ipc";
import type { Blocklist } from "@/services/types";

import { queryKeys } from "./queryKeys";

/** What is known of one blocklist's targets. */
export interface BlocklistDetail {
  /** The list with its targets, once read. */
  data: Blocklist | undefined;
  /** Whether it is still being read, was read, or couldn't be. */
  status: "pending" | "success" | "error";
}

/**
 * Every blocklist in `ids`, with its targets, read with `get_blocklist`:
 * the Blocklists page counts each list's sites and apps from them, and
 * shows the selected one. They share the cache of `queryKeys.blocklist`,
 * which `useBlocklists` refreshes after every change.
 */
export function useBlocklistDetails(ids: Ref<readonly string[]>) {
  const results = useQueries({
    queries: computed(() =>
      ids.value.map((id) => ({
        queryKey: queryKeys.blocklist(id),
        queryFn: () => getBlocklist(id),
      })),
    ),
  });

  /** Each id's detail. */
  return computed(() => {
    const details = new Map<string, BlocklistDetail>();
    ids.value.forEach((id, index) => {
      const result = results.value[index];
      if (result !== undefined) {
        details.set(id, { data: result.data, status: result.status });
      }
    });
    return details;
  });
}
