// SPDX-License-Identifier: MIT OR Apache-2.0

import { computed, onScopeDispose, ref, watch } from "vue";

import { fetchNewestRelease, isNewer } from "@/lib/updates";
import { getAppVersion } from "@/services/ipc";
import { usePreferencesStore } from "@/stores/preferences";

/** How often the releases are asked for while the app runs. */
const CHECK_EVERY_MS = 24 * 60 * 60 * 1000;

/**
 * Checks for new versions while the user's answer is yes (T-6.20,
 * ADR-0045): at once, then once a day. Without that answer it makes no
 * request. A failed check says nothing and keeps what the last one found.
 *
 * Call it from one component that lives as long as the app.
 */
export function useUpdateCheck() {
  const preferences = usePreferencesStore();
  /** The newest version found that is newer than the app's. */
  const newest = ref<string | null>(null);
  let timer: ReturnType<typeof setInterval> | undefined;
  /** Goes up when the check is turned on or off, to drop late answers. */
  let generation = 0;

  async function check(): Promise<void> {
    const asked = generation;
    try {
      const found = await fetchNewestRelease(await getAppVersion());
      if (asked === generation) newest.value = found;
    } catch {
      // No connection, or an unexpected answer: try again tomorrow.
    }
  }

  function stop(): void {
    generation += 1;
    clearInterval(timer);
    newest.value = null;
  }

  watch(
    () => preferences.updateCheck,
    (answer) => {
      stop();
      if (answer !== "on") return;
      void check();
      timer = setInterval(() => void check(), CHECK_EVERY_MS);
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
