// SPDX-License-Identifier: MIT OR Apache-2.0

import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { computed, onScopeDispose, toValue, type MaybeRefOrGetter } from "vue";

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
 * How long, after reading the attempts again, before the next new attempt
 * makes them read again. A blocked program that restarts every half second
 * then costs one read every few seconds, not one per attempt.
 */
export const ATTEMPTS_REFRESH_GAP_MS = 3000;

/**
 * Runs `run` when asked, one run at a time and at most once per `gapMs`
 * after the last run ended. Asking while a run or its gap is under way
 * runs it once more at the end of the gap, so the last request is always
 * served; any number of requests in between make that one run.
 */
function coalesce(run: () => Promise<unknown>, gapMs: number) {
  let busy = false;
  let pending = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let disposed = false;

  async function start(): Promise<void> {
    busy = true;
    pending = false;
    try {
      await run();
    } catch {
      // The query shows its own error; the next request tries again.
    }
    if (disposed) return;
    timer = setTimeout(() => {
      timer = undefined;
      if (pending && !disposed) void start();
      else busy = false;
    }, gapMs);
  }

  return {
    request(): void {
      if (disposed) return;
      if (busy) pending = true;
      else void start();
    },
    dispose(): void {
      disposed = true;
      if (timer !== undefined) clearTimeout(timer);
    },
  };
}

/**
 * The blocked attempts of `range`: how many, and the targets blocked most
 * often. Read again when the service reports a new attempt, at most once
 * per {@link ATTEMPTS_REFRESH_GAP_MS}, with the last attempt always counted.
 * A read under way is never cancelled for a new one.
 */
export function useHistoryAttempts(range: MaybeRefOrGetter<DaysRange>) {
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: computed(() => queryKeys.historyAttempts(toValue(range))),
    queryFn: ({ queryKey, signal }) => loadAttempts(queryKey[1], signal),
  });

  const filter = { queryKey: ["history-attempts"] };
  const refresh = coalesce(async () => {
    // A read already under way may have passed the newest attempt, so it is
    // awaited, not cancelled, and followed by a read of our own.
    const joined = queryClient.isFetching(filter) > 0;
    await queryClient.invalidateQueries(filter, { cancelRefetch: false });
    if (joined) {
      await queryClient.invalidateQueries(filter, { cancelRefetch: false });
    }
  }, ATTEMPTS_REFRESH_GAP_MS);
  onScopeDispose(refresh.dispose);

  useServiceEvents((event) => {
    if (event.type === "target_blocked") refresh.request();
  });

  return query;
}
