// SPDX-License-Identifier: MIT OR Apache-2.0

import { computed, onScopeDispose, ref, watch } from "vue";

import { fetchNewestRelease, isNewer } from "@/lib/updates";
import { getAppVersion } from "@/services/ipc";
import { usePreferencesStore } from "@/stores/preferences";

/** How long after a successful check the releases are asked for again. */
const CHECK_EVERY_MS = 24 * 60 * 60 * 1000;

/**
 * How long after a first failed check it is tried again. The wait doubles with
 * each further failure, up to {@link CHECK_EVERY_MS}. It is short because the
 * app can start with Windows, before the network is up.
 */
const FIRST_RETRY_MS = 5 * 60 * 1000;

/**
 * Checks for new versions while the user's answer is yes (T-6.20,
 * ADR-0045): at once, then once a day, sooner after a failure. Without that
 * answer it makes no request. A failed check says nothing and keeps what the
 * last one found.
 *
 * Call it from one component that lives as long as the app.
 */
export function useUpdateCheck() {
  const preferences = usePreferencesStore();
  /** The newest version found that is newer than the app's. */
  const newest = ref<string | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** The wait before trying again, if the next check fails. */
  let retryMs = FIRST_RETRY_MS;
  /** Goes up when the check is turned on or off, to drop late answers. */
  let generation = 0;

  async function check(): Promise<void> {
    const asked = generation;
    let found: string | null;
    try {
      found = await fetchNewestRelease(await getAppVersion());
    } catch {
      // No connection, or an unexpected answer: try again, later each time.
      if (asked !== generation) return;
      schedule(retryMs);
      retryMs = Math.min(retryMs * 2, CHECK_EVERY_MS);
      return;
    }
    if (asked !== generation) return;
    newest.value = found;
    retryMs = FIRST_RETRY_MS;
    schedule(CHECK_EVERY_MS);
  }

  function schedule(delayMs: number): void {
    timer = setTimeout(() => void check(), delayMs);
  }

  function stop(): void {
    generation += 1;
    clearTimeout(timer);
    retryMs = FIRST_RETRY_MS;
    newest.value = null;
  }

  watch(
    () => preferences.updateCheck,
    (answer) => {
      stop();
      if (answer !== "on") return;
      void check();
    },
    { immediate: true },
  );
  onScopeDispose(stop);

  /** The version to announce: none once it, or a later one, is dismissed. */
  const version = computed(() => {
    const found = newest.value;
    const dismissed = preferences.dismissedVersion;
    if (found === null) return null;
    return dismissed === null || isNewer(found, dismissed) ? found : null;
  });

  return { version };
}
