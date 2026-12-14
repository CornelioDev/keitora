// SPDX-License-Identifier: MIT OR Apache-2.0

import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { computed, type Ref } from "vue";

import { getBlockEvents, getBlocklist } from "@/services/ipc";
import type { BlockEvent } from "@/services/types";

import { queryKeys } from "./queryKeys";
import { useServiceEvents } from "./useServiceEvents";

/** The most items the protocol returns in one page. */
const PAGE_LIMIT = 100;
/** The most pages read, so a long history can't make the page wait. */
const MAX_PAGES = 10;

/**
 * The block events at or after `since`, newest first. The service lists
 * them newest first, so reading stops at the first older one, at the last
 * page, or after {@link MAX_PAGES} pages.
 */
async function eventsSince(since: number): Promise<BlockEvent[]> {
  const found: BlockEvent[] = [];
  let offset = 0;
  for (let pages = 0; pages < MAX_PAGES; pages += 1) {
    const page = await getBlockEvents({ offset, limit: PAGE_LIMIT });
    const recent = page.items.filter((event) => event.at_unix_ms >= since);
    found.push(...recent);
    const next = page.next_offset;
    if (
      recent.length < page.items.length ||
      next === null ||
      !Number.isSafeInteger(next) ||
      next <= offset
    ) {
      break;
    }
    offset = next;
  }
  return newestFirst(found);
}

function newestFirst(events: BlockEvent[]): BlockEvent[] {
  return [...events].sort((a, b) => b.at_unix_ms - a.at_unix_ms);
}

/**
 * The blocklist a session uses, or would use, with its targets: the running
 * session's, or the one the strict confirmation sums up. Nothing is read
 * while `id` is `null`. Read again when the service says it changed.
 */
export function useSessionBlocklist(id: Ref<string | null>) {
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: computed(() => queryKeys.blocklist(id.value ?? "")),
    queryFn: () => getBlocklist(id.value ?? ""),
    enabled: computed(() => id.value !== null),
  });

  useServiceEvents((event) => {
    if (event.type === "blocklist_changed" && event.id === id.value) {
      void queryClient.invalidateQueries({
        queryKey: queryKeys.blocklist(event.id),
      });
    }
  });

  return query;
}

/**
 * What was blocked since a session started (`since`, the service's
 * `started_at_unix_ms`), newest first. A `target_blocked` event adds its
 * attempt at once; reading the list again replaces it with the service's.
 * Nothing is read while the start is unknown.
 */
export function useSessionAttempts(since: Ref<number | null>) {
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: computed(() => queryKeys.blockEvents(since.value ?? 0)),
    queryFn: () => eventsSince(since.value ?? 0),
    enabled: computed(() => since.value !== null),
  });

  useServiceEvents((event) => {
    const start = since.value;
    if (event.type !== "target_blocked" || start === null) return;
    if (event.event.at_unix_ms < start) return;
    queryClient.setQueryData<BlockEvent[]>(
      queryKeys.blockEvents(start),
      (events) => newestFirst([event.event, ...(events ?? [])]),
    );
  });

  return query;
}
