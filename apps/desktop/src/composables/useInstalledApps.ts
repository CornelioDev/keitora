// SPDX-License-Identifier: MIT OR Apache-2.0

import { onScopeDispose, ref, shallowRef } from "vue";

import { listInstalledApps } from "@/services/ipc";
import type { InstalledApp } from "@/services/types";

/** The most items the protocol returns in one page (MAX_PAGE_LIMIT). */
const PAGE_LIMIT = 100;

/**
 * The most pages read for one list. The service holds a few hundred apps
 * at most; this keeps a service that always claims one more page from
 * making the dialog ask forever.
 */
export const MAX_APP_PAGES = 100;

/**
 * Reads the pages of `list_installed_apps` one after the other, following
 * `next_offset`, and returns every item. It stops, keeping what it has, at
 * the last page, after {@link MAX_APP_PAGES} pages, at a page that doesn't
 * move forward or is empty, or once `wanted()` turns false.
 */
export async function listAllInstalledApps(
  wanted: () => boolean = () => true,
): Promise<InstalledApp[]> {
  const all: InstalledApp[] = [];
  let offset = 0;
  for (let pages = 0; pages < MAX_APP_PAGES && wanted(); pages += 1) {
    const page = await listInstalledApps({ offset, limit: PAGE_LIMIT });
    all.push(...page.items);
    const next = page.next_offset;
    if (
      next === null ||
      !Number.isSafeInteger(next) ||
      next <= offset ||
      page.items.length === 0
    ) {
      break;
    }
    offset = next;
  }
  return all;
}

/**
 * The applications the Add application dialog offers, read afresh by each
 * `load()`: the service lists what runs now, so nothing is cached. A
 * `load()` replaces the one before, whose answer is dropped; `stop()`
 * drops the current one, such as when the dialog closes. There is no
 * automatic retry: the dialog offers one.
 */
export function useInstalledApps() {
  /** Whether nothing was asked yet, the list is on its way, failed or read. */
  const status = ref<"idle" | "pending" | "error" | "success">("idle");
  /** The apps, in the service's order, once read. */
  const apps = shallowRef<InstalledApp[]>([]);

  /** Counts the loads, so that only the latest one's answer is used. */
  let generation = 0;

  async function load(): Promise<void> {
    generation += 1;
    const mine = generation;
    const current = () => mine === generation;
    status.value = "pending";
    apps.value = [];
    try {
      const all = await listAllInstalledApps(current);
      if (current()) {
        apps.value = all;
        status.value = "success";
      }
    } catch {
      if (current()) status.value = "error";
    }
  }

  function stop(): void {
    generation += 1;
    status.value = "idle";
    apps.value = [];
  }

  onScopeDispose(() => {
    generation += 1;
  });

  return { status, apps, load, stop };
}
