// SPDX-License-Identifier: MIT OR Apache-2.0

import { defineStore } from "pinia";
import { ref, watch } from "vue";

import { usePreferencesStore } from "./preferences";

/**
 * What the user picked on the Timer page. UI state only: session, blocklist
 * and settings data come from the service through vue-query, and this store
 * never talks to it.
 *
 * The strict switch starts as "Strict mode by default" says (Settings), and
 * follows that choice when it changes. Starting a strict session still asks
 * for confirmation either way.
 */
export const useUiStore = defineStore("ui", () => {
  const preferences = usePreferencesStore();

  /** The blocklist chosen for the next session, if any. */
  const selectedBlocklistId = ref<string | null>(null);
  /** Whether the next session should be started strict. */
  const strictRequested = ref(preferences.strictByDefault);

  watch(
    () => preferences.strictByDefault,
    (value) => {
      strictRequested.value = value;
    },
  );

  function selectBlocklist(id: string | null): void {
    selectedBlocklistId.value = id;
  }

  function setStrictRequested(value: boolean): void {
    strictRequested.value = value;
  }

  return {
    selectedBlocklistId,
    strictRequested,
    selectBlocklist,
    setStrictRequested,
  };
});
