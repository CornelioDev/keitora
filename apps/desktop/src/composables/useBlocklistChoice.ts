// SPDX-License-Identifier: MIT OR Apache-2.0

import { computed, watch } from "vue";

import type { BlocklistSummary } from "@/services/types";
import { useUiStore } from "@/stores/ui";

import { useBlocklists } from "./useBlocklists";

/**
 * Where the choice of a blocklist for the next session stands:
 *
 * - `loading`: the blocklists have not arrived yet;
 * - `error`: they could not be read;
 * - `empty`: the user has no blocklists;
 * - `missing`: none is chosen, or the chosen one no longer exists;
 * - `ready`: the chosen blocklist exists.
 */
export type BlocklistChoiceStatus =
  "loading" | "error" | "empty" | "missing" | "ready";

/**
 * The blocklists the Timer page offers, and the one chosen for the next
 * session, kept in the `ui` store so that it survives moving between
 * screens.
 *
 * When nothing was chosen yet, the first blocklist is chosen once the list
 * arrives. A choice that no longer exists (the list was deleted) is kept, not
 * replaced by another list on its own: the page asks the user to choose
 * instead, so a session never starts with a blocklist they did not pick.
 */
export function useBlocklistChoice() {
  const blocklists = useBlocklists();
  const ui = useUiStore();

  watch(
    () => blocklists.data.value,
    (lists) => {
      const first = lists?.[0];
      if (first !== undefined && ui.selectedBlocklistId === null) {
        ui.selectBlocklist(first.id);
      }
    },
    { immediate: true },
  );

  /** Every blocklist, or an empty list until they arrive. */
  const lists = computed<BlocklistSummary[]>(() => blocklists.data.value ?? []);

  /** The chosen blocklist, if it exists. */
  const selected = computed<BlocklistSummary | undefined>(() =>
    lists.value.find((list) => list.id === ui.selectedBlocklistId),
  );

  const status = computed<BlocklistChoiceStatus>(() => {
    if (blocklists.data.value === undefined) {
      return blocklists.isError.value ? "error" : "loading";
    }
    if (lists.value.length === 0) return "empty";
    return selected.value === undefined ? "missing" : "ready";
  });

  /** Chooses the blocklist with this id for the next session. */
  function select(id: string): void {
    ui.selectBlocklist(id);
  }

  return { lists, selected, status, select };
}
