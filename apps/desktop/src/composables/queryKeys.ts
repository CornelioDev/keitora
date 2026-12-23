// SPDX-License-Identifier: MIT OR Apache-2.0

// The vue-query keys of the service's data, shared by the composables that
// read it and the ones that invalidate it.

import type { DaysRange } from "@/lib/history";

export const queryKeys = {
  engineState: ["engine-state"] as const,
  blocklists: ["blocklists"] as const,
  /** One blocklist with its targets; `["blocklist"]` matches them all. */
  blocklist: (id: string) => ["blocklist", id] as const,
  /** Block events since a session started; `["block-events"]` matches all. */
  blockEvents: (since: number) => ["block-events", since] as const,
  /** Sessions of a range of days; `["history"]` matches every range. */
  history: (range: DaysRange) => ["history", range] as const,
  /** Block events of a range of days; `["history-attempts"]` matches all. */
  historyAttempts: (range: DaysRange) => ["history-attempts", range] as const,
  settings: ["settings"] as const,
  extensionStatus: ["extension-status"] as const,
};
