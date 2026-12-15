// SPDX-License-Identifier: MIT OR Apache-2.0

import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { computed, toValue, type MaybeRefOrGetter } from "vue";

import {
  RANGE_DAYS,
  attemptsIn,
  lastDays,
  mostAttempted,
  sumSessions,
  type AttemptCount,
  type DaysRange,
  type SessionTotals,
} from "@/lib/history";
import { getBlockEvents, getHistory } from "@/services/ipc";
import type { Page, PageRequest } from "@/services/types";

import { queryKeys } from "./queryKeys";
import { useServiceEvents } from "./useServiceEvents";

/** How many targets "Most attempted" lists. */
export const MOST_ATTEMPTED = 5;

/** The most items the protocol returns in one page. */
const PAGE_LIMIT = 100;

/**
 * The most pages read for one list. It only guards against a list that
 * never ends: the store keeps at most 100,000 block events and 10,000
 * sessions, so 1,000 pages of 100 hold all of them.
 */
const MAX_PAGES = 1000;

/**
 * Reads a list page by page, following `next_offset`, until the last page,
 * a page with an item for which `isPast` holds (the lists come newest first,
 * so nothing after it is wanted), or {@link MAX_PAGES} pages. Stops between
 * pages once `signal` is aborted, when vue-query no longer wants the result.
 */
async function readPages<T>(
  read: (page: PageRequest) => Promise<Page<T>>,
  isPast: (item: T) => boolean,
  signal: AbortSignal | undefined,
): Promise<T[]> {
  const items: T[] = [];
  let offset = 0;
  for (let pages = 0; pages < MAX_PAGES; pages += 1) {
    signal?.throwIfAborted();
    const page = await read({ offset, limit: PAGE_LIMIT });
    items.push(...page.items);
    const next = page.next_offset;
    if (
      page.items.some(isPast) ||
      next === null ||
      !Number.isSafeInteger(next) ||
      next <= offset
    ) {
      break;
    }
    offset = next;
  }
  return items;
}

/** The sessions of a range, added up by local day. */
export interface HistorySessions extends SessionTotals {
  /** Local midnight of each day of the range, oldest first. */
  days: number[];
}

/**
 * Every session of `range`, added up by the local day it started on, from
 * local midnight of the range's first day. All of `get_history`'s pages are
 * read: where the service starts a range isn't the app's business.
 */
async function loadSessions(
  range: DaysRange,
  signal: AbortSignal | undefined,
): Promise<HistorySessions> {
  const days = lastDays(new Date(), RANGE_DAYS[range]);
  const entries = await readPages(
    (page) => getHistory(range, page),
    () => false,
    signal,
  );
  return { days: days.starts, ...sumSessions(entries, days) };
}

/** The blocked attempts of a range. */
export interface HistoryAttempts {
  /** How many attempts were blocked. */
  total: number;
  /** The targets blocked most often, most first. */
  top: AttemptCount[];
}

/**
 * The block events of `range`. The service lists them newest first, so
 * reading stops at the first page with one from before the range.
 */
async function loadAttempts(
  range: DaysRange,
  signal: AbortSignal | undefined,
): Promise<HistoryAttempts> {
  const days = lastDays(new Date(), RANGE_DAYS[range]);
  const first = days.starts[0] ?? days.end;
  const events = await readPages(
    getBlockEvents,
    (event) => event.at_unix_ms < first,
    signal,
  );
  const inRange = attemptsIn(events, days);
  return { total: inRange.length, top: mostAttempted(inRange, MOST_ATTEMPTED) };
}

/**
 * The pomodoros and focus time of `range`, in total and per day. Read again
 * when a session ends, which adds it to the history.
 */
export function useHistorySessions(range: MaybeRefOrGetter<DaysRange>) {
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: computed(() => queryKeys.history(toValue(range))),
    queryFn: ({ queryKey, signal }) => loadSessions(queryKey[1], signal),
  });

  useServiceEvents((event) => {
    const ended =
      event.type === "session_ended" ||
      (event.type === "state_changed" && event.state.phase === "idle");
    if (ended) {
      void queryClient.invalidateQueries({ queryKey: ["history"] });
    }
  });

  return query;
}

/**
 * The blocked attempts of `range`: how many, and the targets blocked most
 * often. Read again when the service reports a new attempt.
 */
export function useHistoryAttempts(range: MaybeRefOrGetter<DaysRange>) {
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: computed(() => queryKeys.historyAttempts(toValue(range))),
    queryFn: ({ queryKey, signal }) => loadAttempts(queryKey[1], signal),
  });

  useServiceEvents((event) => {
    if (event.type === "target_blocked") {
      void queryClient.invalidateQueries({ queryKey: ["history-attempts"] });
    }
  });

  return query;
}
